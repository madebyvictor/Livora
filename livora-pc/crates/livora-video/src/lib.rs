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
            "65536",
            "-analyzeduration",
            "0",
        ]);

        if backend == DecoderBackend::D3d11va {
            cmd.args(["-hwaccel", "d3d11va"]);
        }

        let size_arg = format!("{}x{}", self.width, self.height);
        cmd.args([
            "-f",
            self.codec.ffmpeg_format(),
            "-threads",
            "1",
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
