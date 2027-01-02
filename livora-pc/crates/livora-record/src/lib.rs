//! M3 recording, 60-second instant replay buffer, and zero-reencode multistream fan-out.
//!
//! Video always uses `-c:v copy` (0% video re-encoding CPU on the Windows PC).
//! Game and Mic 48 kHz PCM-16LE tracks are mixed respecting live gain/mute controls
//! and muxed as 192 kbps AAC-LC stereo into MP4 recordings, replay clips, and
//! RTMP/RTMPS/SRT multistream targets.

use livora_video::VideoCodec;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::io::Write;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static UNIQUE_FILE_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_stamp() -> String {
    let seq = UNIQUE_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{}_{}_{}", std::process::id(), unix_secs_now(), seq)
}
use thiserror::Error;
use tracing::{info, warn};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const MIX_SAMPLE_RATE: u32 = 48_000;
pub const MIX_CHANNELS: u16 = 2;
const AUDIO_QUEUE_CAP: usize = 256;
const MAX_AUDIO_REPLAY_BYTES: usize = 24 * 1024 * 1024; // ~2+ min of 48kHz stereo PCM-16LE

#[derive(Debug, Error)]
pub enum RecordError {
    #[error("ffmpeg spawn failed: {0}")]
    Spawn(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("replay buffer has no keyframes yet")]
    EmptyReplay,
    #[error("target already running")]
    AlreadyRunning,
    #[error("invalid stream target url")]
    InvalidUrl,
}

#[derive(Debug, Clone)]
pub struct EncodedVideoPacket {
    pub data: Vec<u8>,
    pub pts_us: u64,
    pub is_keyframe: bool,
}

#[derive(Debug, Clone)]
pub struct MixedAudioChunk {
    pub pcm_s16le: Vec<u8>,
    pub pts_us: u64,
}

/// Converts mono or stereo PCM-16LE samples into stereo `f32` normalized to `[-1.0, 1.0]`.
fn pcm_to_stereo_f32(raw: &[u8], channels: u16) -> Vec<f32> {
    if channels == 1 {
        let mut out = Vec::with_capacity((raw.len() / 2) * 2);
        for chunk in raw.chunks_exact(2) {
            let s = i16::from_le_bytes([chunk[0], chunk[1]]) as f32 / 32768.0;
            out.push(s);
            out.push(s);
        }
        out
    } else {
        let mut out = Vec::with_capacity(raw.len() / 2);
        for chunk in raw.chunks_exact(2) {
            out.push(i16::from_le_bytes([chunk[0], chunk[1]]) as f32 / 32768.0);
        }
        out
    }
}

/// Lightweight dual-track PCM-16LE stereo mixer used exclusively for recording,
/// instant replay, and multistreaming outputs (does not touch live WASAPI playback).
pub struct RecordingAudioMixer {
    pending_game: VecDeque<f32>,
    pending_mic: VecDeque<f32>,
}

impl RecordingAudioMixer {
    pub fn new() -> Self {
        Self {
            pending_game: VecDeque::with_capacity(4800),
            pending_mic: VecDeque::with_capacity(4800),
        }
    }

    pub fn push_game(&mut self, raw: &[u8], channels: u16, gain: f32, muted: bool) {
        let eff_gain = if muted { 0.0 } else { gain.clamp(0.0, 2.0) };
        let samples = pcm_to_stereo_f32(raw, channels);
        for s in samples {
            if self.pending_game.len() >= 96_000 {
                // Always drop an aligned L/R stereo pair so channels never swap.
                let _ = self.pending_game.pop_front();
                let _ = self.pending_game.pop_front();
            }
            self.pending_game.push_back(s * eff_gain);
        }
    }

    pub fn push_mic(&mut self, raw: &[u8], channels: u16, gain: f32, muted: bool) {
        let eff_gain = if muted { 0.0 } else { gain.clamp(0.0, 2.0) };
        let samples = pcm_to_stereo_f32(raw, channels);
        for s in samples {
            if self.pending_mic.len() >= 96_000 {
                let _ = self.pending_mic.pop_front();
                let _ = self.pending_mic.pop_front();
            }
            self.pending_mic.push_back(s * eff_gain);
        }
    }

    /// Drain mixed 48 kHz stereo PCM-16LE bytes ready to write into recording/replay/multistream.
    /// Aligns Game + Mic when both are active, or drains whichever track is arriving solo.
    pub fn drain_mixed_s16le(&mut self) -> Option<Vec<u8>> {
        let mut count = if !self.pending_game.is_empty() && !self.pending_mic.is_empty() {
            // Avoid letting a sparse/stalled mic trap Game audio beyond ~200 ms (19_200 samples @ 48k stereo).
            let n = if self.pending_game.len() >= 19_200 && self.pending_mic.len() < 1920 {
                self.pending_game.len()
            } else {
                self.pending_game.len().min(self.pending_mic.len())
            };
            n & !1 // keep L/R frame aligned
        } else if self.pending_game.len() >= 3840 && self.pending_mic.is_empty() {
            // Game-only fallback (~40ms)
            self.pending_game.len() & !1
        } else if self.pending_mic.len() >= 3840 && self.pending_game.is_empty() {
            // Mic-only fallback (~40ms)
            self.pending_mic.len() & !1
        } else {
            0
        };
        if count < 2 {
            count = 0;
        }

        if count == 0 {
            return None;
        }

        let mut out = Vec::with_capacity(count * 2);
        for _ in 0..count {
            let g = self.pending_game.pop_front().unwrap_or(0.0);
            let m = self.pending_mic.pop_front().unwrap_or(0.0);
            let x = g + m;
            // C1-smooth soft limiter above 0.95 (no hard clipping when game + mic peak together).
            let sum = if x > 0.95 {
                0.95 + ((x - 0.95) / 0.05).tanh() * 0.05
            } else if x < -0.95 {
                -0.95 + ((x + 0.95) / 0.05).tanh() * 0.05
            } else {
                x
            };
            let sample = (sum * 32767.0) as i16;
            out.extend_from_slice(&sample.to_le_bytes());
        }
        Some(out)
    }

    pub fn clear(&mut self) {
        self.pending_game.clear();
        self.pending_mic.clear();
    }
}

impl Default for RecordingAudioMixer {
    fn default() -> Self {
        Self::new()
    }
}

/// Loopback TCP audio sender feeding raw 48 kHz stereo PCM-16LE directly into `ffmpeg`.
/// Avoids Windows named-pipe FFI and prevents stdin pipe deadlocks against video.
struct LivePcmSink {
    port: u16,
    stop_flag: Arc<AtomicBool>,
    tx: Option<mpsc::SyncSender<Vec<u8>>>,
    thread: Option<JoinHandle<()>>,
}

impl LivePcmSink {
    fn start() -> Result<Self, RecordError> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop_flag);
        let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(AUDIO_QUEUE_CAP);

        let thread = std::thread::Builder::new()
            .name(format!("livora-pcm-sink-{port}"))
            .spawn(move || {
                let mut stream = loop {
                    if stop_thread.load(Ordering::Relaxed) {
                        return;
                    }
                    match listener.accept() {
                        Ok((s, _)) => break s,
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        Err(_) => return,
                    }
                };
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_nodelay(true);
                while let Ok(chunk) = rx.recv() {
                    if stop_thread.load(Ordering::Relaxed) {
                        break;
                    }
                    if stream.write_all(&chunk).is_err() {
                        break;
                    }
                }
            })
            .ok();

        Ok(Self {
            port,
            stop_flag,
            tx: Some(tx),
            thread,
        })
    }

    fn endpoint(&self) -> String {
        format!("tcp://127.0.0.1:{}", self.port)
    }

    fn send(&self, pcm_s16le: &[u8]) {
        if let Some(tx) = &self.tx {
            let _ = tx.try_send(pcm_s16le.to_vec());
        }
    }

    fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        self.tx.take();
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for LivePcmSink {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Keyframe-aligned encoded ring buffer holding the last `window_secs` (default 60s)
/// of Annex-B video + synchronized mixed 48 kHz stereo PCM-16LE audio.
pub struct EncodedReplayBuffer {
    window_us: u64,
    max_bytes: usize,
    codec: VideoCodec,
    config_nal: Option<Vec<u8>>,
    packets: VecDeque<EncodedVideoPacket>,
    audio_chunks: VecDeque<MixedAudioChunk>,
    total_bytes: usize,
    total_audio_bytes: usize,
    clips_saved: u64,
}

impl EncodedReplayBuffer {
    pub fn new(window_secs: u64, max_bytes: usize) -> Self {
        Self {
            window_us: window_secs * 1_000_000,
            max_bytes,
            codec: VideoCodec::H264,
            config_nal: None,
            packets: VecDeque::with_capacity(2048),
            audio_chunks: VecDeque::with_capacity(2048),
            total_bytes: 0,
            total_audio_bytes: 0,
            clips_saved: 0,
        }
    }

    pub fn set_codec(&mut self, codec: VideoCodec) {
        self.codec = codec;
    }

    pub fn set_config(&mut self, config: Vec<u8>) {
        self.config_nal = Some(config);
    }

    pub fn push(&mut self, data: Vec<u8>, pts_us: u64, is_keyframe: bool) {
        self.total_bytes += data.len();
        self.packets.push_back(EncodedVideoPacket {
            data,
            pts_us,
            is_keyframe,
        });

        let newest_pts = pts_us;
        while let Some(front) = self.packets.front() {
            let too_old = newest_pts.saturating_sub(front.pts_us) > self.window_us;
            let too_big = self.total_bytes > self.max_bytes;
            if too_old || too_big {
                if let Some(removed) = self.packets.pop_front() {
                    self.total_bytes = self.total_bytes.saturating_sub(removed.data.len());
                }
            } else {
                break;
            }
        }
    }

    pub fn push_audio(&mut self, pcm_s16le: Vec<u8>, pts_us: u64) {
        if pcm_s16le.is_empty() {
            return;
        }
        self.total_audio_bytes += pcm_s16le.len();
        self.audio_chunks.push_back(MixedAudioChunk { pcm_s16le, pts_us });

        let newest_pts = pts_us;
        while let Some(front) = self.audio_chunks.front() {
            let too_old = newest_pts.saturating_sub(front.pts_us) > self.window_us + 2_000_000;
            let too_big = self.total_audio_bytes > MAX_AUDIO_REPLAY_BYTES;
            if too_old || too_big {
                if let Some(removed) = self.audio_chunks.pop_front() {
                    self.total_audio_bytes =
                        self.total_audio_bytes.saturating_sub(removed.pcm_s16le.len());
                }
            } else {
                break;
            }
        }
    }

    pub fn clear(&mut self) {
        self.packets.clear();
        self.audio_chunks.clear();
        self.total_bytes = 0;
        self.total_audio_bytes = 0;
        self.config_nal = None;
    }

    pub fn buffered_seconds(&self) -> f32 {
        match (self.packets.front(), self.packets.back()) {
            (Some(a), Some(b)) => b.pts_us.saturating_sub(a.pts_us) as f32 / 1_000_000.0,
            _ => 0.0,
        }
    }

    pub fn buffered_bytes(&self) -> usize {
        self.total_bytes
    }

    pub fn clips_saved(&self) -> u64 {
        self.clips_saved
    }

    /// Snapshot starting from the earliest keyframe in the buffer (never broken P-frames).
    pub fn snapshot_from_keyframe(&self) -> Option<(VideoCodec, Option<Vec<u8>>, Vec<u8>)> {
        let (codec, cfg, raw, _) = self.snapshot_with_audio()?;
        Some((codec, cfg, raw))
    }

    /// Snapshot keyframe-aligned Annex-B video + aligned mixed stereo PCM-16LE audio.
    pub fn snapshot_with_audio(&self) -> Option<(VideoCodec, Option<Vec<u8>>, Vec<u8>, Vec<u8>)> {
        let start_idx = self.packets.iter().position(|p| p.is_keyframe)?;
        let start_pts = self.packets[start_idx].pts_us;

        let mut raw_video = Vec::with_capacity(self.total_bytes);
        if let Some(cfg) = &self.config_nal {
            raw_video.extend_from_slice(cfg);
        }
        for pkt in self.packets.iter().skip(start_idx) {
            raw_video.extend_from_slice(&pkt.data);
        }

        let mut raw_audio = Vec::new();
        for chunk in &self.audio_chunks {
            if chunk.pts_us >= start_pts {
                raw_audio.extend_from_slice(&chunk.pcm_s16le);
            }
        }
        // Fallback: if timestamps came from different clocks, include buffered audio when video started at 0.
        if raw_audio.is_empty() && !self.audio_chunks.is_empty() && start_pts == 0 {
            for chunk in &self.audio_chunks {
                raw_audio.extend_from_slice(&chunk.pcm_s16le);
            }
        }

        Some((self.codec, self.config_nal.clone(), raw_video, raw_audio))
    }

    pub fn record_clip_saved(&mut self) {
        self.clips_saved += 1;
    }

    /// Remux the buffered keyframe-aligned Annex-B video (0% video re-encode) +
    /// optional mixed Game/Mic audio (AAC-LC 192 kbps) to a playable MP4.
    pub fn export_clip_mp4(&mut self, output_dir: &Path, fps: u32) -> Result<PathBuf, RecordError> {
        let (codec, _cfg, raw_video, raw_audio) =
            self.snapshot_with_audio().ok_or(RecordError::EmptyReplay)?;
        let out_path = export_snapshot_to_mp4(codec, fps, &raw_video, &raw_audio, output_dir)?;
        self.clips_saved += 1;
        Ok(out_path)
    }
}

/// Live 0% CPU video remux MP4 recorder with mixed Game+Mic AAC-LC audio.
pub struct Mp4Recorder {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    audio_sink: Option<LivePcmSink>,
    output_path: Option<PathBuf>,
    bytes_written: u64,
}

impl Mp4Recorder {
    pub fn new() -> Self {
        Self {
            child: None,
            stdin: None,
            audio_sink: None,
            output_path: None,
            bytes_written: 0,
        }
    }

    pub fn is_recording(&self) -> bool {
        self.child.is_some()
    }

    pub fn current_path(&self) -> Option<&Path> {
        self.output_path.as_deref()
    }

    pub fn bytes_written(&self) -> u64 {
        self.bytes_written
    }

    pub fn start(&mut self, output_dir: &Path, codec: VideoCodec, fps: u32) -> Result<PathBuf, RecordError> {
        self.start_with_audio(output_dir, codec, fps, true)
    }

    pub fn start_with_audio(
        &mut self,
        output_dir: &Path,
        codec: VideoCodec,
        fps: u32,
        include_audio: bool,
    ) -> Result<PathBuf, RecordError> {
        if self.is_recording() {
            return Err(RecordError::AlreadyRunning);
        }
        std::fs::create_dir_all(output_dir)?;
        let out_path = output_dir.join(format!("livora_record_{}.mp4", unique_stamp()));

        let audio_sink = if include_audio {
            Some(LivePcmSink::start()?)
        } else {
            None
        };

        let mut cmd = Command::new("ffmpeg");
        cmd.args([
            "-hide_banner",
            "-loglevel",
            "warning",
            "-y",
            "-fflags",
            "+genpts",
            "-r",
            &fps.max(1).to_string(),
            "-f",
            codec.ffmpeg_format(),
            "-i",
            "pipe:0",
        ]);

        if let Some(ref sink) = audio_sink {
            cmd.args([
                "-f",
                "s16le",
                "-ar",
                &MIX_SAMPLE_RATE.to_string(),
                "-ac",
                &MIX_CHANNELS.to_string(),
                "-i",
                &sink.endpoint(),
                "-map",
                "0:v:0",
                "-map",
                "1:a:0",
                "-c:v",
                "copy",
                "-c:a",
                "aac",
                "-b:a",
                "192k",
            ]);
        } else {
            cmd.args(["-c:v", "copy"]);
        }

        cmd.args(["-movflags", "+faststart", out_path.to_string_lossy().as_ref()])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let mut child = cmd
            .spawn()
            .map_err(|e| RecordError::Spawn(e.to_string()))?;
        let Some(stdin) = child.stdin.take() else {
            let _ = child.kill();
            let _ = child.wait();
            if let Some(mut sink) = audio_sink {
                sink.stop();
            }
            return Err(RecordError::Spawn("missing ffmpeg stdin pipe".to_string()));
        };

        info!(
            "[INFO] MP4 recorder started (0% video re-encode, audio={}): {}",
            audio_sink.is_some(),
            out_path.display()
        );
        self.child = Some(child);
        self.stdin = Some(stdin);
        self.audio_sink = audio_sink;
        self.output_path = Some(out_path.clone());
        self.bytes_written = 0;
        Ok(out_path)
    }

    pub fn write_video(&mut self, data: &[u8]) {
        if let Some(stdin) = self.stdin.as_mut() {
            if stdin.write_all(data).is_ok() {
                self.bytes_written += data.len() as u64;
            } else {
                warn!("[WARN] MP4 recorder pipe write failed; stopping recorder");
                self.stop();
            }
        }
    }

    pub fn write_audio(&mut self, pcm_s16le: &[u8]) {
        if let Some(sink) = &self.audio_sink {
            sink.send(pcm_s16le);
        }
    }

    pub fn stop(&mut self) -> Option<PathBuf> {
        // Signal audio stop flag FIRST (non-blocking), drop video stdin so ffmpeg gets EOF,
        // wait/kill ffmpeg so its TCP socket closes cleanly, and ONLY THEN join LivePcmSink
        // (joining before killing can deadlock if ffmpeg stalled with a full TCP receive buffer!).
        drop(self.stdin.take());
        if let Some(sink) = &self.audio_sink {
            sink.stop_flag.store(true, Ordering::Relaxed);
        }
        if let Some(mut child) = self.child.take() {
            // Allow 20s for multi-GB MP4 (+faststart moov relocation) before terminating.
            let deadline = std::time::Instant::now() + Duration::from_secs(20);
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) if std::time::Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(25));
                    }
                    _ => {
                        warn!("[WARN] MP4 recorder finalize timed out; terminating ffmpeg");
                        let _ = child.kill();
                        let _ = child.wait();
                        break;
                    }
                }
            }
        }
        if let Some(mut sink) = self.audio_sink.take() {
            sink.stop();
        }
        let path = self.output_path.take();
        if let Some(ref p) = path {
            info!("[INFO] MP4 recording finalized: {}", p.display());
        }
        path
    }
}

impl Default for Mp4Recorder {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Mp4Recorder {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct StreamTarget {
    pub id: u64,
    pub name: String,
    pub url: String,
    pub stream_key: String,
    pub enabled: bool,
}

impl std::fmt::Debug for StreamTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StreamTarget")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("url", &self.url)
            .field("stream_key", &if self.stream_key.is_empty() { "" } else { "[REDACTED]" })
            .field("enabled", &self.enabled)
            .finish()
    }
}

impl StreamTarget {
    pub fn full_endpoint(&self) -> String {
        let base = self.url.trim().trim_end_matches('/');
        let key = self.stream_key.trim();
        if key.is_empty() {
            base.to_string()
        } else {
            format!("{base}/{key}")
        }
    }
}

#[derive(Debug, Clone)]
pub struct TargetStatus {
    pub id: u64,
    pub name: String,
    pub live: bool,
    pub bytes_sent: u64,
    pub message: String,
}

struct ActiveTarget {
    id: u64,
    name: String,
    child: Child,
    stdin: ChildStdin,
    audio_sink: Option<LivePcmSink>,
    bytes_sent: u64,
}

/// Concurrent 0% CPU video fan-out to RTMP / RTMPS / SRT targets with mixed Game+Mic AAC audio.
pub struct MultistreamEngine {
    targets: Vec<ActiveTarget>,
    statuses: Arc<Mutex<Vec<TargetStatus>>>,
}

impl MultistreamEngine {
    pub fn new() -> Self {
        Self {
            targets: Vec::new(),
            statuses: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn start_targets(&mut self, targets: &[StreamTarget], codec: VideoCodec, fps: u32) {
        self.start_targets_with_audio(targets, codec, fps, true);
    }

    pub fn start_targets_with_audio(
        &mut self,
        targets: &[StreamTarget],
        codec: VideoCodec,
        fps: u32,
        include_audio: bool,
    ) {
        self.stop_all();
        let mut status_list = Vec::new();
        for t in targets.iter().filter(|t| t.enabled) {
            let endpoint = t.full_endpoint();
            if endpoint.is_empty() {
                status_list.push(TargetStatus {
                    id: t.id,
                    name: t.name.clone(),
                    live: false,
                    bytes_sent: 0,
                    message: "Empty endpoint URL".to_string(),
                });
                continue;
            }

            let out_fmt = if endpoint.starts_with("srt://") {
                "mpegts"
            } else {
                "flv"
            };

            let audio_sink = if include_audio {
                LivePcmSink::start().ok()
            } else {
                None
            };

            let mut cmd = Command::new("ffmpeg");
            cmd.args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-fflags",
                "+genpts",
                "-r",
                &fps.max(1).to_string(),
                "-f",
                codec.ffmpeg_format(),
                "-i",
                "pipe:0",
            ]);

            if let Some(ref sink) = audio_sink {
                cmd.args([
                    "-f",
                    "s16le",
                    "-ar",
                    &MIX_SAMPLE_RATE.to_string(),
                    "-ac",
                    &MIX_CHANNELS.to_string(),
                    "-i",
                    &sink.endpoint(),
                    "-map",
                    "0:v:0",
                    "-map",
                    "1:a:0",
                    "-c:v",
                    "copy",
                    "-c:a",
                    "aac",
                    "-b:a",
                    "192k",
                    "-f",
                    out_fmt,
                    &endpoint,
                ]);
            } else {
                cmd.args(["-c:v", "copy", "-f", out_fmt, &endpoint]);
            }

            cmd.stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null());

            #[cfg(windows)]
            cmd.creation_flags(CREATE_NO_WINDOW);

            match cmd.spawn() {
                Ok(mut child) => {
                    if let Some(stdin) = child.stdin.take() {
                        let has_audio = audio_sink.is_some();
                        info!(
                            "[INFO] Multistream target started: {} ({out_fmt}, -c:v copy, audio={has_audio})",
                            t.name
                        );
                        self.targets.push(ActiveTarget {
                            id: t.id,
                            name: t.name.clone(),
                            child,
                            stdin,
                            audio_sink,
                            bytes_sent: 0,
                        });
                        status_list.push(TargetStatus {
                            id: t.id,
                            name: t.name.clone(),
                            live: true,
                            bytes_sent: 0,
                            message: if has_audio {
                                "Live (-c:v copy + AAC)".to_string()
                            } else {
                                "Live (-c:v copy)".to_string()
                            },
                        });
                    } else {
                        let _ = child.kill();
                        let _ = child.wait();
                        if let Some(mut sink) = audio_sink {
                            sink.stop();
                        }
                        status_list.push(TargetStatus {
                            id: t.id,
                            name: t.name.clone(),
                            live: false,
                            bytes_sent: 0,
                            message: "Error: missing ffmpeg stdin pipe".to_string(),
                        });
                    }
                }
                Err(e) => {
                    warn!("[WARN] Failed to start target '{}': {e}", t.name);
                    status_list.push(TargetStatus {
                        id: t.id,
                        name: t.name.clone(),
                        live: false,
                        bytes_sent: 0,
                        message: format!("Error: {e}"),
                    });
                }
            }
        }
        *self.statuses.lock() = status_list;
    }

    pub fn write_video(&mut self, data: &[u8]) {
        if self.targets.is_empty() {
            return;
        }
        let mut dead_indices = Vec::new();
        {
            let mut statuses = self.statuses.lock();
            for (idx, t) in self.targets.iter_mut().enumerate() {
                if t.stdin.write_all(data).is_ok() {
                    t.bytes_sent += data.len() as u64;
                    if let Some(st) = statuses.iter_mut().find(|s| s.id == t.id) {
                        st.bytes_sent = t.bytes_sent;
                    }
                } else {
                    dead_indices.push(idx);
                    if let Some(st) = statuses.iter_mut().find(|s| s.id == t.id) {
                        st.live = false;
                        st.message = "Disconnected".to_string();
                    }
                }
            }
        }
        // Reap dead targets OUTSIDE statuses mutex so UI/telemetry polling never stalls.
        for idx in dead_indices.into_iter().rev() {
            let mut dead = self.targets.remove(idx);
            drop(dead.stdin);
            if let Some(sink) = &dead.audio_sink {
                sink.stop_flag.store(true, Ordering::Relaxed);
            }
            let _ = dead.child.kill();
            let _ = dead.child.wait();
            if let Some(mut sink) = dead.audio_sink.take() {
                sink.stop();
            }
        }
    }

    pub fn write_audio(&mut self, pcm_s16le: &[u8]) {
        for t in &self.targets {
            if let Some(sink) = &t.audio_sink {
                sink.send(pcm_s16le);
            }
        }
    }

    pub fn is_active(&self) -> bool {
        !self.targets.is_empty()
    }

    pub fn statuses(&self) -> Vec<TargetStatus> {
        self.statuses.lock().clone()
    }

    pub fn stop_all(&mut self) {
        for mut t in self.targets.drain(..) {
            drop(t.stdin);
            if let Some(sink) = &t.audio_sink {
                sink.stop_flag.store(true, Ordering::Relaxed);
            }
            let _ = t.child.kill();
            let _ = t.child.wait();
            if let Some(mut sink) = t.audio_sink.take() {
                sink.stop();
            }
            info!("[INFO] Multistream target stopped: {}", t.name);
        }
        self.statuses.lock().clear();
    }
}

impl Default for MultistreamEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for MultistreamEngine {
    fn drop(&mut self) {
        self.stop_all();
    }
}

pub fn default_recordings_dir() -> PathBuf {
    if let Ok(profile) = std::env::var("USERPROFILE") {
        PathBuf::from(profile).join("Videos").join("Livora")
    } else {
        PathBuf::from("LivoraRecordings")
    }
}

fn unix_secs_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Export an owned replay snapshot to MP4 without holding the replay buffer lock.
pub fn export_snapshot_to_mp4(
    codec: VideoCodec,
    fps: u32,
    raw_video: &[u8],
    raw_audio: &[u8],
    output_dir: &Path,
) -> Result<PathBuf, RecordError> {
    std::fs::create_dir_all(output_dir)?;
    let out_path = output_dir.join(format!("livora_replay_{}.mp4", unique_stamp()));
    let audio_opt = if raw_audio.is_empty() {
        None
    } else {
        Some(raw_audio)
    };
    remux_annexb_to_mp4(codec, fps.max(1), raw_video, audio_opt, &out_path)?;
    info!(
        "[INFO] Saved instant replay clip ({}): {}",
        if audio_opt.is_some() { "video+audio" } else { "video-only" },
        out_path.display()
    );
    Ok(out_path)
}

fn remux_annexb_to_mp4(
    codec: VideoCodec,
    fps: u32,
    raw_annexb: &[u8],
    raw_pcm_s16le: Option<&[u8]>,
    out_path: &Path,
) -> Result<(), RecordError> {
    let temp_pcm_path = if let Some(pcm) = raw_pcm_s16le {
        let p = std::env::temp_dir().join(format!("livora_replay_audio_{}.pcm", unique_stamp()));
        std::fs::write(&p, pcm)?;
        Some(p)
    } else {
        None
    };

    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-fflags",
        "+genpts",
        "-r",
        &fps.to_string(),
        "-f",
        codec.ffmpeg_format(),
        "-i",
        "pipe:0",
    ]);

    if let Some(ref pcm_path) = temp_pcm_path {
        cmd.args([
            "-f",
            "s16le",
            "-ar",
            &MIX_SAMPLE_RATE.to_string(),
            "-ac",
            &MIX_CHANNELS.to_string(),
            "-i",
            pcm_path.to_string_lossy().as_ref(),
            "-map",
            "0:v:0",
            "-map",
            "1:a:0",
            "-c:v",
            "copy",
            "-c:a",
            "aac",
            "-b:a",
            "192k",
            "-shortest",
        ]);
    } else {
        cmd.args(["-c:v", "copy"]);
    }

    cmd.args(["-movflags", "+faststart", out_path.to_string_lossy().as_ref()])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            if let Some(p) = temp_pcm_path {
                let _ = std::fs::remove_file(p);
            }
            return Err(RecordError::Spawn(e.to_string()));
        }
    };

    let stderr_handle = child.stderr.take().map(|mut err_pipe| {
        std::thread::spawn(move || {
            use std::io::Read;
            let mut buf = Vec::new();
            let _ = err_pipe.read_to_end(&mut buf);
            buf
        })
    });
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(raw_annexb);
    }
    let status = child.wait();
    let stderr_bytes = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    if let Some(p) = temp_pcm_path {
        let _ = std::fs::remove_file(p);
    }
    let status = status?;
    if !status.success() {
        let err = String::from_utf8_lossy(&stderr_bytes);
        return Err(RecordError::Spawn(format!("ffmpeg remux failed: {}", err.trim())));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_buffer_trims_to_keyframe() {
        let mut rb = EncodedReplayBuffer::new(60, 1024 * 1024);
        rb.set_config(vec![0, 0, 0, 1, 0x67, 0x42]);
        rb.push(vec![1, 1, 1], 0, false); // leading P-frame should be skipped
        rb.push(vec![2, 2, 2], 1_000_000, true);
        rb.push(vec![3, 3, 3], 2_000_000, false);

        let (_c, _cfg, bytes) = rb.snapshot_from_keyframe().expect("should find keyframe");
        assert_eq!(bytes, vec![0, 0, 0, 1, 0x67, 0x42, 2, 2, 2, 3, 3, 3]);
        assert!((rb.buffered_seconds() - 2.0).abs() < 0.01);
    }

    #[test]
    fn stereo_mixer_combines_game_and_mic_with_clamping() {
        let mut mixer = RecordingAudioMixer::new();
        // Game stereo: +20000, +20000
        let game = [20_000i16.to_le_bytes(), 20_000i16.to_le_bytes()].concat();
        // Mic mono: +20000 -> duplicated to stereo -> +20000 + 20000 soft-limits smoothly just under 32767
        let mic = 20_000i16.to_le_bytes();
        mixer.push_game(&game, 2, 1.0, false);
        mixer.push_mic(&mic, 1, 1.0, false);

        let mixed = mixer.drain_mixed_s16le().expect("should mix aligned frames");
        assert_eq!(mixed.len(), 4);
        let l = i16::from_le_bytes([mixed[0], mixed[1]]);
        let r = i16::from_le_bytes([mixed[2], mixed[3]]);
        assert!(l >= 32_750 && l <= 32_767, "expected soft-limited peak, got {l}");
        assert_eq!(l, r);
    }

    #[test]
    fn replay_buffer_exports_real_mp4_with_audio_when_ffmpeg_present() {
        if !livora_video::ffmpeg_available() {
            return;
        }
        let mut cmd = Command::new("ffmpeg");
        cmd.args([
            "-hide_banner", "-loglevel", "error",
            "-f", "lavfi", "-i", "testsrc=size=320x240:rate=30:duration=1",
            "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p",
            "-f", "h264", "pipe:1",
        ])
        .stdout(Stdio::piped());
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);
        let out = cmd.output().expect("ffmpeg should run");
        assert!(!out.stdout.is_empty());

        let mut rb = EncodedReplayBuffer::new(60, 16 * 1024 * 1024);
        rb.push(out.stdout, 0, true);
        // 1 second of 48kHz stereo silence PCM
        rb.push_audio(vec![0u8; 48_000 * 2 * 2], 0);

        let tmp = std::env::temp_dir().join("livora_record_unit_test");
        let mp4 = rb.export_clip_mp4(&tmp, 30).expect("remux with audio should succeed");
        let meta = std::fs::metadata(&mp4).expect("mp4 file should exist");
        assert!(meta.len() > 1024);
        let _ = std::fs::remove_file(&mp4);
        let _ = std::fs::remove_dir(&tmp);
    }
}
