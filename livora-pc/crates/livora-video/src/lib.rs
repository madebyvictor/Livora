//! Hardware-accelerated H.264/HEVC Annex-B decoder returning NV12 planes.
//!
//! M1 ships `FfmpegNv12Decoder`, which probes `-hwaccel d3d11va` first on Windows
//! and falls back transparently to software decode if hardware acceleration is
//! unavailable for the stream format, always reporting the true active backend.
//!
//! The `VideoDecoder` trait keeps the interface open for a native MSVC
//! `IMFDXGIDeviceManager` + D3D11 zero-copy decoder drop-in for M2 Spout2 / M4 VirtCam.

use parking_lot::Mutex;
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Instant;
use thiserror::Error;
use tracing::{info, warn};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecoderBackend {
    D3d11va,
    Software,
}

impl DecoderBackend {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::D3d11va => "D3D11VA",
            Self::Software => "SW",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoCodec {
    H264,
    Hevc,
}

impl VideoCodec {
    pub fn from_mime(mime: &str) -> Self {
        if mime.eq_ignore_ascii_case("video/hevc") || mime.eq_ignore_ascii_case("video/h265") {
            Self::Hevc
        } else {
            Self::H264
        }
    }

    pub fn ffmpeg_format(self) -> &'static str {
        match self {
            Self::H264 => "h264",
            Self::Hevc => "hevc",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::H264 => "H.264",
            Self::Hevc => "HEVC",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Nv12Frame {
    pub width: u32,
    pub height: u32,
    pub y: Vec<u8>,
    pub uv: Vec<u8>,
    pub pts_us: u64,
    pub decode_ms: f32,
    pub backend: DecoderBackend,
}

#[derive(Debug, Error)]
pub enum VideoError {
    #[error("ffmpeg not found or failed to spawn: {0}")]
    Spawn(String),
    #[error("decoder stdin closed")]
    Closed,
    #[error("invalid frame dimensions: {0}x{1}")]
    InvalidDimensions(u32, u32),
}

pub type FrameCallback = Arc<dyn Fn(Nv12Frame) + Send + Sync>;

/// Probe whether `ffmpeg` is available on PATH.
pub fn ffmpeg_available() -> bool {
    let mut cmd = Command::new("ffmpeg");
    cmd.arg("-version")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd.status().map(|s| s.success()).unwrap_or(false)
}

/// Low-latency Annex-B -> NV12 decoder backed by `ffmpeg` (`d3d11va` or `SW`).
pub struct FfmpegNv12Decoder {
    codec: VideoCodec,
    width: u32,
    height: u32,
    backend: DecoderBackend,
    stdin: Option<ChildStdin>,
    child: Option<Child>,
    timestamps: Arc<Mutex<VecDeque<(u64, Instant)>>>,
    stop_flag: Arc<AtomicBool>,
    reader_thread: Option<JoinHandle<()>>,
    stderr_thread: Option<JoinHandle<()>>,
    codec_config: Option<Vec<u8>>,
    initial_keyframe: Option<Vec<u8>>,
    saw_first_frame: Arc<AtomicBool>,
    fallback_attempted: bool,
    on_frame: FrameCallback,
}

impl FfmpegNv12Decoder {
    pub fn start(
        codec: VideoCodec,
        width: u32,
        height: u32,
        prefer_hw: bool,
        on_frame: FrameCallback,
    ) -> Result<Self, VideoError> {
        if width == 0 || height == 0 || (width % 2 != 0) || (height % 2 != 0) {
            return Err(VideoError::InvalidDimensions(width, height));
        }

        let backend = if prefer_hw {
            DecoderBackend::D3d11va
        } else {
            DecoderBackend::Software
        };

        let mut dec = Self {
            codec,
            width,
            height,
            backend,
            stdin: None,
            child: None,
            timestamps: Arc::new(Mutex::new(VecDeque::with_capacity(64))),
            stop_flag: Arc::new(AtomicBool::new(false)),
            reader_thread: None,
            stderr_thread: None,
            codec_config: None,
            initial_keyframe: None,
            saw_first_frame: Arc::new(AtomicBool::new(false)),
            fallback_attempted: !prefer_hw,
            on_frame,
        };
        dec.spawn_process(backend)?;
        Ok(dec)
    }

    pub fn backend(&self) -> DecoderBackend {
        self.backend
    }

    pub fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn set_codec_config(&mut self, data: Vec<u8>) {
        self.codec_config = Some(data.clone());
        let _ = self.write_bytes(&data);
    }

    pub fn push_frame(&mut self, data: &[u8], pts_us: u64, is_keyframe: bool) -> Result<(), VideoError> {
        let mut wrote_config_on_fallback = false;
        // If D3D11VA exited before producing a single frame, transparently retry on SW
        // and replay both SPS/PPS and cached initial IDR so video starts cleanly.
        if !self.saw_first_frame.load(Ordering::Relaxed)
            && !self.fallback_attempted
            && self.process_exited()
        {
            warn!("[WARN] D3D11VA decoder exited before first frame; falling back to SW decode");
            self.fallback_attempted = true;
            self.stop_process();
            self.backend = DecoderBackend::Software;
            self.spawn_process(DecoderBackend::Software)?;
            if let Some(cfg) = self.codec_config.clone() {
                let _ = self.write_bytes(&cfg);
                wrote_config_on_fallback = true;
            }
            if !is_keyframe {
                if let Some(kf) = self.initial_keyframe.clone() {
                    let _ = self.write_bytes(&kf);
                }
            }
        }

        if is_keyframe && !self.saw_first_frame.load(Ordering::Relaxed) {
            self.initial_keyframe = Some(data.to_vec());
        }

        if is_keyframe && !wrote_config_on_fallback {
            if let Some(cfg) = self.codec_config.clone() {
                // Only prepend config if keyframe doesn't already start with SPS/VPS.
                if !starts_with_param_set(self.codec, data) {
                    let _ = self.write_bytes(&cfg);
                }
            }
        }

        {
            let mut ts = self.timestamps.lock();
            while ts.len() >= 8 {
                ts.pop_front();
            }
            ts.push_back((pts_us, Instant::now()));
        }

        self.write_bytes(data)
    }

    fn write_bytes(&mut self, bytes: &[u8]) -> Result<(), VideoError> {
        let stdin = self.stdin.as_mut().ok_or(VideoError::Closed)?;
        stdin.write_all(bytes).map_err(|_| VideoError::Closed)?;
        stdin.flush().map_err(|_| VideoError::Closed)?;
        Ok(())
    }

    fn process_exited(&mut self) -> bool {
        if let Some(child) = self.child.as_mut() {
            matches!(child.try_wait(), Ok(Some(_)))
        } else {
            true
        }
    }

    fn spawn_process(&mut self, backend: DecoderBackend) -> Result<(), VideoError> {
        let mut cmd = Command::new("ffmpeg");
        cmd.args([
            "-hide_banner",
            "-loglevel",
            "warning",
            // Note: do NOT pass `-fflags nobuffer` here -- FFmpeg 9.1 drops all frames
            // on raw Annex-B pipes when `nobuffer` is set.
            "-flags",
            "low_delay",
            "-probesize",
            "262144",
            "-analyzeduration",
            "0",
        ]);

        let thread_count = if backend == DecoderBackend::D3d11va {
            cmd.args(["-hwaccel", "d3d11va"]);
            "1"
        } else {
            "0" // multi-threaded SW fallback so 1080p60/120 & HEVC keep up
        };

        let size_arg = format!("{}x{}", self.width, self.height);
        cmd.args([
            "-f",
            self.codec.ffmpeg_format(),
            "-threads",
            thread_count,
            "-i",
            "pipe:0",
            "-an",
            "-sn",
            "-fps_mode",
            "passthrough",
            // Enforce exact output dimensions so a stale/rotated frame can never
            // desync rawvideo NV12 stride (zero-cost no-op when dimensions already match).
            "-s",
            &size_arg,
            "-sws_flags",
            "fast_bilinear",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "nv12",
            "-flush_packets",
            "1",
            "pipe:1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let mut child = cmd
            .spawn()
            .map_err(|e| VideoError::Spawn(e.to_string()))?;

        let stdin = child.stdin.take();
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| VideoError::Spawn("missing stdout pipe".to_string()))?;
        let stderr = child.stderr.take();

        self.stop_flag = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&self.stop_flag);
        let saw_first = Arc::clone(&self.saw_first_frame);
        let timestamps = Arc::clone(&self.timestamps);
        let on_frame = Arc::clone(&self.on_frame);
        let width = self.width;
        let height = self.height;
        let y_len = (width as usize) * (height as usize);
        let uv_len = y_len / 2;

        let reader = std::thread::Builder::new()
            .name("livora-video-read".to_string())
            .spawn(move || {
                let mut y_buf = vec![0u8; y_len];
                let mut uv_buf = vec![0u8; uv_len];
                while !stop_flag.load(Ordering::Relaxed) {
                    if stdout.read_exact(&mut y_buf).is_err() {
                        break;
                    }
                    if stdout.read_exact(&mut uv_buf).is_err() {
                        break;
                    }
                    saw_first.store(true, Ordering::Relaxed);
                    let (pts_us, decode_ms) = {
                        let mut ts = timestamps.lock();
                        if let Some((pts, submitted_at)) = ts.pop_front() {
                            (pts, submitted_at.elapsed().as_secs_f32() * 1000.0)
                        } else {
                            (0, 0.0)
                        }
                    };
                    on_frame(Nv12Frame {
                        width,
                        height,
                        y: y_buf.clone(),
                        uv: uv_buf.clone(),
                        pts_us,
                        decode_ms,
                        backend,
                    });
                }
            })
            .map_err(|e| VideoError::Spawn(e.to_string()))?;

        let stderr_thread = stderr.and_then(|mut err_pipe| {
            std::thread::Builder::new()
                .name("livora-video-err".to_string())
                .spawn(move || {
                    let mut buf = [0u8; 4096];
                    while let Ok(n) = err_pipe.read(&mut buf) {
                        if n == 0 {
                            break;
                        }
                        let msg = String::from_utf8_lossy(&buf[..n]);
                        for line in msg.lines() {
                            let trimmed = line.trim();
                            if !trimmed.is_empty() {
                                warn!("[WARN] ffmpeg: {trimmed}");
                            }
                        }
                    }
                })
                .ok()
        });

        info!(
            "[INFO] Video decoder started ({} {}x{}, backend={})",
            self.codec.as_str(),
            self.width,
            self.height,
            backend.as_str()
        );

        self.stdin = stdin;
        self.child = Some(child);
        self.reader_thread = Some(reader);
        self.stderr_thread = stderr_thread;
        Ok(())
    }

    fn stop_process(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        self.stdin.take();
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(h) = self.reader_thread.take() {
            let _ = h.join();
        }
        if let Some(h) = self.stderr_thread.take() {
            let _ = h.join();
        }
        self.timestamps.lock().clear();
    }
}

impl Drop for FfmpegNv12Decoder {
    fn drop(&mut self) {
        self.stop_process();
    }
}

fn starts_with_param_set(codec: VideoCodec, data: &[u8]) -> bool {
    let nal_header = if data.starts_with(&[0, 0, 0, 1]) && data.len() > 4 {
        data[4]
    } else if data.starts_with(&[0, 0, 1]) && data.len() > 3 {
        data[3]
    } else {
        return false;
    };
    match codec {
        VideoCodec::H264 => {
            let nal_type = nal_header & 0x1F;
            nal_type == 7 || nal_type == 8 // SPS or PPS
        }
        VideoCodec::Hevc => {
            let nal_type = (nal_header >> 1) & 0x3F;
            nal_type == 32 || nal_type == 33 || nal_type == 34 // VPS, SPS, or PPS
        }
    }
}

/// Extract actual coded `(width, height)` from either H.264 or HEVC Annex-B SPS NAL units.
pub fn parse_video_sps_dimensions(codec: VideoCodec, data: &[u8]) -> Option<(u32, u32)> {
    match codec {
        VideoCodec::H264 => parse_h264_sps_dimensions(data),
        VideoCodec::Hevc => parse_hevc_sps_dimensions(data),
    }
}

/// Extract actual coded `(width, height)` from an H.264 Annex-B SPS NAL unit.
/// Returns `None` for non-SPS buffers or malformed bitstreams.
pub fn parse_h264_sps_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    let mut i = 0;
    while i + 4 < data.len() {
        let sc_len = if data[i..].starts_with(&[0, 0, 0, 1]) {
            4
        } else if data[i..].starts_with(&[0, 0, 1]) {
            3
        } else {
            i += 1;
            continue;
        };
        let nal_start = i + sc_len;
        if nal_start >= data.len() {
            break;
        }
        let nal_type = data[nal_start] & 0x1F;
        let mut nal_end = nal_start + 1;
        while nal_end + 3 <= data.len() {
            if data[nal_end..].starts_with(&[0, 0, 0, 1])
                || data[nal_end..].starts_with(&[0, 0, 1])
            {
                break;
            }
            nal_end += 1;
        }
        if nal_end + 3 > data.len() {
            nal_end = data.len();
        }
        if nal_type == 7 {
            let rbsp = strip_emulation_prevention(&data[nal_start + 1..nal_end]);
            if let Some(dims) = decode_sps_rbsp(&rbsp) {
                return Some(dims);
            }
        }
        i = nal_end;
    }
    None
}

fn strip_emulation_prevention(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len());
    let mut zeros = 0u32;
    for &b in raw {
        if zeros >= 2 && b == 0x03 {
            zeros = 0;
            continue;
        }
        out.push(b);
        if b == 0x00 {
            zeros += 1;
        } else {
            zeros = 0;
        }
    }
    out
}

struct BitReader<'a> {
    bytes: &'a [u8],
    bit_pos: usize,
}

impl<'a> BitReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, bit_pos: 0 }
    }

    fn read_bit(&mut self) -> Option<u32> {
        let byte_idx = self.bit_pos / 8;
        if byte_idx >= self.bytes.len() {
            return None;
        }
        let shift = 7 - (self.bit_pos % 8);
        self.bit_pos += 1;
        Some(((self.bytes[byte_idx] >> shift) & 1) as u32)
    }

    fn read_bits(&mut self, n: usize) -> Option<u32> {
        let mut v = 0u32;
        for _ in 0..n {
            v = (v << 1) | self.read_bit()?;
        }
        Some(v)
    }

    fn skip_bits(&mut self, n: usize) -> Option<()> {
        if self.bit_pos + n > self.bytes.len() * 8 {
            return None;
        }
        self.bit_pos += n;
        Some(())
    }

    fn read_ue(&mut self) -> Option<u32> {
        let mut zeros = 0usize;
        while self.read_bit()? == 0 {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        if zeros == 0 {
            return Some(0);
        }
        let suffix = self.read_bits(zeros)?;
        Some(((1u32 << zeros) - 1).checked_add(suffix)?)
    }

    fn read_se(&mut self) -> Option<i32> {
        let code = self.read_ue()?;
        let val = i32::try_from(code.checked_add(1)? / 2).ok()?;
        Some(if code % 2 == 1 { val } else { val.checked_neg()? })
    }
}

fn decode_sps_rbsp(rbsp: &[u8]) -> Option<(u32, u32)> {
    let mut r = BitReader::new(rbsp);
    let profile_idc = r.read_bits(8)?;
    r.skip_bits(8)?; // constraint flags + reserved
    r.skip_bits(8)?; // level_idc
    r.read_ue()?; // seq_parameter_set_id

    let mut chroma_format_idc = 1u32;
    if matches!(
        profile_idc,
        100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135
    ) {
        chroma_format_idc = r.read_ue()?;
        if chroma_format_idc == 3 {
            r.skip_bits(1)?; // separate_colour_plane_flag
        }
        r.read_ue()?; // bit_depth_luma_minus8
        r.read_ue()?; // bit_depth_chroma_minus8
        r.skip_bits(1)?; // qpprime_y_zero_transform_bypass_flag
        if r.read_bit()? == 1 {
            let count = if chroma_format_idc != 3 { 8 } else { 12 };
            for i in 0..count {
                if r.read_bit()? == 1 {
                    let size = if i < 6 { 16 } else { 64 };
                    let mut last_scale = 8i32;
                    let mut next_scale = 8i32;
                    for _ in 0..size {
                        if next_scale != 0 {
                            let delta = r.read_se()?;
                            next_scale = (last_scale + delta + 256) % 256;
                        }
                        last_scale = if next_scale == 0 {
                            last_scale
                        } else {
                            next_scale
                        };
                    }
                }
            }
        }
    }

    r.read_ue()?; // log2_max_frame_num_minus4
    let pic_order_cnt_type = r.read_ue()?;
    if pic_order_cnt_type == 0 {
        r.read_ue()?; // log2_max_pic_order_cnt_lsb_minus4
    } else if pic_order_cnt_type == 1 {
        r.skip_bits(1)?; // delta_pic_order_always_zero_flag
        r.read_se()?; // offset_for_non_ref_pic
        r.read_se()?; // offset_for_top_to_bottom_field
        let num_ref = r.read_ue()?;
        if num_ref > 256 {
            return None;
        }
        for _ in 0..num_ref {
            r.read_se()?;
        }
    }

    r.read_ue()?; // max_num_ref_frames
    r.skip_bits(1)?; // gaps_in_frame_num_value_allowed_flag
    let pic_width_in_mbs_minus1 = r.read_ue()?;
    let pic_height_in_map_units_minus1 = r.read_ue()?;
    let frame_mbs_only_flag = r.read_bit()?;
    if frame_mbs_only_flag == 0 {
        r.skip_bits(1)?; // mb_adaptive_frame_field_flag
    }
    r.skip_bits(1)?; // direct_8x8_inference_flag

    let mut width = pic_width_in_mbs_minus1.checked_add(1)?.checked_mul(16)?;
    let mut height = pic_height_in_map_units_minus1
        .checked_add(1)?
        .checked_mul(16)?
        .checked_mul(2u32.checked_sub(frame_mbs_only_flag)?)?;

    if r.read_bit()? == 1 {
        let crop_left = r.read_ue()?;
        let crop_right = r.read_ue()?;
        let crop_top = r.read_ue()?;
        let crop_bottom = r.read_ue()?;
        let (sub_w, sub_h) = match chroma_format_idc {
            0 => (1u32, 2 - frame_mbs_only_flag),
            1 => (2u32, 2 * (2 - frame_mbs_only_flag)),
            2 => (2u32, 2 - frame_mbs_only_flag),
            3 => (1u32, 2 - frame_mbs_only_flag),
            _ => return None,
        };
        width = width.checked_sub(crop_left.checked_add(crop_right)?.checked_mul(sub_w)?)?;
        height = height.checked_sub(crop_top.checked_add(crop_bottom)?.checked_mul(sub_h)?)?;
    }

    if width == 0 || height == 0 || width > 8192 || height > 8192 {
        return None;
    }
    // Round down to even for NV12.
    Some((width & !1, height & !1))
}

/// Extract actual coded `(width, height)` from an HEVC (H.265) Annex-B SPS NAL unit (type 33).
pub fn parse_hevc_sps_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    let mut i = 0;
    while i + 5 < data.len() {
        let sc_len = if data[i..].starts_with(&[0, 0, 0, 1]) {
            4
        } else if data[i..].starts_with(&[0, 0, 1]) {
            3
        } else {
            i += 1;
            continue;
        };
        let nal_start = i + sc_len;
        if nal_start + 2 >= data.len() {
            break;
        }
        let nal_type = (data[nal_start] >> 1) & 0x3F;
        let mut nal_end = nal_start + 2;
        while nal_end + 3 <= data.len() {
            if data[nal_end..].starts_with(&[0, 0, 0, 1])
                || data[nal_end..].starts_with(&[0, 0, 1])
            {
                break;
            }
            nal_end += 1;
        }
        if nal_end + 3 > data.len() {
            nal_end = data.len();
        }
        if nal_type == 33 {
            let rbsp = strip_emulation_prevention(&data[nal_start + 2..nal_end]);
            if let Some(dims) = decode_hevc_sps_rbsp(&rbsp) {
                return Some(dims);
            }
        }
        i = nal_end;
    }
    None
}

fn decode_hevc_sps_rbsp(rbsp: &[u8]) -> Option<(u32, u32)> {
    let mut r = BitReader::new(rbsp);
    r.skip_bits(4)?; // sps_video_parameter_set_id
    let max_sub_layers_minus1 = r.read_bits(3)? as usize;
    r.skip_bits(1)?; // sps_temporal_id_nesting_flag

    // profile_tier_level(1, max_sub_layers_minus1)
    r.skip_bits(2)?; // general_profile_space
    r.skip_bits(1)?; // general_tier_flag
    r.skip_bits(5)?; // general_profile_idc
    r.skip_bits(32)?; // general_profile_compatibility_flag[32]
    r.skip_bits(48)?; // constraint flags + reserved
    r.skip_bits(8)?; // general_level_idc

    let mut sub_layer_profile_present = [false; 8];
    let mut sub_layer_level_present = [false; 8];
    for i in 0..max_sub_layers_minus1.min(8) {
        sub_layer_profile_present[i] = r.read_bit()? == 1;
        sub_layer_level_present[i] = r.read_bit()? == 1;
    }
    if max_sub_layers_minus1 > 0 {
        for _ in max_sub_layers_minus1..8 {
            r.skip_bits(2)?;
        }
    }
    for i in 0..max_sub_layers_minus1.min(8) {
        if sub_layer_profile_present[i] {
            r.skip_bits(88)?;
        }
        if sub_layer_level_present[i] {
            r.skip_bits(8)?;
        }
    }

    r.read_ue()?; // sps_seq_parameter_set_id
    let chroma_format_idc = r.read_ue()?;
    if chroma_format_idc == 3 {
        r.skip_bits(1)?; // separate_colour_plane_flag
    }
    let mut width = r.read_ue()?;
    let mut height = r.read_ue()?;

    if r.read_bit()? == 1 {
        let conf_win_left = r.read_ue()?;
        let conf_win_right = r.read_ue()?;
        let conf_win_top = r.read_ue()?;
        let conf_win_bottom = r.read_ue()?;
        let (sub_w, sub_h) = match chroma_format_idc {
            0 => (1u32, 1u32),
            1 => (2u32, 2u32),
            2 => (2u32, 1u32),
            3 => (1u32, 1u32),
            _ => return None,
        };
        width = width.checked_sub(conf_win_left.checked_add(conf_win_right)?.checked_mul(sub_w)?)?;
        height = height.checked_sub(conf_win_top.checked_add(conf_win_bottom)?.checked_mul(sub_h)?)?;
    }

    if width == 0 || height == 0 || width > 8192 || height > 8192 {
        return None;
    }
    Some((width & !1, height & !1))
}
