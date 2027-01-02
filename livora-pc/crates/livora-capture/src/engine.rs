//! PC Game Streaming & Recording Engine (`PcStreamEngine`).
//! Runs a single hardware-encoded FFmpeg pipeline with loopback TCP audio fed
//! directly from Livora's real WASAPI Loopback + Mic mixer (`cpal`).

use crate::config::ProcessPriority;
use crate::encoder::{build_ffmpeg_args, redact_line_secrets, redact_stream_secrets, StreamJobSpec};
use parking_lot::RwLock;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tracing::{info, warn};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
const ABOVE_NORMAL_PRIORITY_CLASS: u32 = 0x0000_8000;
#[cfg(windows)]
const HIGH_PRIORITY_CLASS: u32 = 0x0000_0080;

const MAX_LOG_LINES: usize = 200;

#[derive(Debug, Clone, Default)]
pub struct PcStreamStats {
    pub is_running: bool,
    pub is_streaming: bool,
    pub is_recording: bool,
    pub encoder_id: String,
    pub fps: f32,
    pub bitrate_kbps: f32,
    pub dropped_frames: u64,
    pub uptime_secs: u64,
    pub last_status: String,
    pub record_path: Option<PathBuf>,
}

struct LoopbackPcmSender {
    port: u16,
    stop_flag: Arc<AtomicBool>,
    tx: Option<mpsc::SyncSender<Vec<u8>>>,
    thread: Option<JoinHandle<()>>,
}

impl LoopbackPcmSender {
    fn start() -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop_flag);
        let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(24);
        let accepted = Arc::new(AtomicBool::new(false));
        let accepted_c = Arc::clone(&accepted);

        let thread = std::thread::Builder::new()
            .name(format!("livora-pc-audio-{port}"))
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
                accepted_c.store(true, Ordering::Release);
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_nodelay(true);
                while !stop_thread.load(Ordering::Relaxed) {
                    match rx.recv_timeout(Duration::from_millis(50)) {
                        Ok(chunk) => {
                            if stream.write_all(&chunk).is_err() {
                                break;
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => continue,
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
            })?;

        Ok(Self {
            port,
            stop_flag,
            tx: Some(tx),
            thread: Some(thread),
        })
    }

    fn endpoint(&self) -> String {
        format!("tcp://127.0.0.1:{}", self.port)
    }

    fn send(&self, pcm_s16le: &[u8]) {
        if let Some(ref tx) = self.tx {
            let _ = tx.try_send(pcm_s16le.to_vec());
        }
    }

    fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        self.tx.take();
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
    }
}

impl Drop for LoopbackPcmSender {
    fn drop(&mut self) {
        self.stop();
    }
}

pub type SharedPcmSender = Arc<parking_lot::Mutex<Option<mpsc::SyncSender<Vec<u8>>>>>;

pub struct PcStreamEngine {
    child: Option<Child>,
    audio_sender: Option<LoopbackPcmSender>,
    audio_tx_slot: SharedPcmSender,
    stderr_thread: Option<JoinHandle<()>>,
    stats: Arc<RwLock<PcStreamStats>>,
    logs: Arc<RwLock<VecDeque<String>>>,
    started_at: Option<Instant>,
    active_replay_dir: Option<PathBuf>,
}

impl PcStreamEngine {
    pub fn new() -> Self {
        Self {
            child: None,
            audio_sender: None,
            audio_tx_slot: Arc::new(parking_lot::Mutex::new(None)),
            stderr_thread: None,
            stats: Arc::new(RwLock::new(PcStreamStats::default())),
            logs: Arc::new(RwLock::new(VecDeque::with_capacity(MAX_LOG_LINES))),
            started_at: None,
            active_replay_dir: None,
        }
    }

    pub fn active_replay_dir(&self) -> Option<&PathBuf> {
        self.active_replay_dir.as_ref()
    }

    pub fn recent_logs(&self) -> Vec<String> {
        self.logs.read().iter().cloned().collect()
    }

    pub fn clear_logs(&self) {
        self.logs.write().clear();
    }

    fn log_file_path() -> PathBuf {
        if let Ok(appdata) = std::env::var("APPDATA") {
            PathBuf::from(appdata).join("Livora").join("pc_studio.log")
        } else {
            PathBuf::from("pc_studio.log")
        }
    }

    fn reset_log_file() {
        let p = Self::log_file_path();
        if let Some(parent) = p.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(&p, "");
    }

    fn push_log(logs: &Arc<RwLock<VecDeque<String>>>, line: String) {
        let mut guard = logs.write();
        if guard.len() >= MAX_LOG_LINES {
            guard.pop_front();
        }
        guard.push_back(line.clone());
        drop(guard);
        let p = Self::log_file_path();
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
            let _ = writeln!(f, "{line}");
        }
    }

    /// Thread-safe handle allowing `PcAudioCapture` to push PCM directly to the active encode.
    pub fn audio_tx_slot(&self) -> SharedPcmSender {
        Arc::clone(&self.audio_tx_slot)
    }

    pub fn is_running(&mut self) -> bool {
        if let Some(child) = self.child.as_mut() {
            match child.try_wait() {
                Ok(None) => return true,
                Ok(Some(status)) => {
                    let mut st = self.stats.write();
                    st.is_running = false;
                    st.is_streaming = false;
                    st.is_recording = false;
                    if st.last_status.starts_with("Live") || st.last_status.starts_with("Recording") {
                        st.last_status = if status.success() {
                            "Stopped cleanly".to_string()
                        } else {
                            format!("Exited ({status})")
                        };
                    }
                    self.child = None;
                    self.started_at = None;
                    st.fps = 0.0;
                    st.bitrate_kbps = 0.0;
                    drop(st);
                    *self.audio_tx_slot.lock() = None;
                    if let Some(mut sender) = self.audio_sender.take() {
                        sender.stop();
                    }
                    if let Some(h) = self.stderr_thread.take() {
                        let _ = h.join();
                    }
                }
                Err(_) => return false,
            }
        }
        false
    }

    pub fn start(&mut self, mut spec: StreamJobSpec, include_audio: bool) -> Result<(), String> {
        self.stop();
        if spec.stream_endpoints.is_empty() && spec.record_path.is_none() {
            return Err("Enable a stream destination or recording first".to_string());
        }
        if let Some(ref rec) = spec.record_path {
            if let Some(parent) = rec.parent() {
                std::fs::create_dir_all(parent).map_err(|e| format!("Cannot create folder: {e}"))?;
            }
        }
        if let Some(ref seg_dir) = spec.replay_segment_dir {
            std::fs::create_dir_all(seg_dir).map_err(|e| format!("Cannot create replay folder: {e}"))?;
            // Clear stale segments from previous sessions so different codecs/resolutions never mix in concat.
            if let Ok(entries) = std::fs::read_dir(seg_dir) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.extension().and_then(|s| s.to_str()) == Some("mkv") {
                        let _ = std::fs::remove_file(p);
                    }
                }
            }
        }

        let mut audio_sender = if include_audio {
            let s = LoopbackPcmSender::start().map_err(|e| format!("Audio pipe failed: {e}"))?;
            spec.audio_tcp_endpoint = Some(s.endpoint());
            Some(s)
        } else {
            spec.audio_tcp_endpoint = None;
            None
        };

        let args = build_ffmpeg_args(&spec);
        let safe_cmd = redact_stream_secrets(&args);
        Self::reset_log_file();
        info!("[INFO] Starting PC Studio encode: encoder={}", spec.encoder_id);
        Self::push_log(&self.logs, format!("[INFO] ffmpeg {safe_cmd}"));

        let mut cmd = Command::new("ffmpeg");
        cmd.args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());

        #[cfg(windows)]
        {
            const NORMAL_PRIORITY_CLASS: u32 = 0x0000_0020;
            let prio = match spec.process_priority {
                ProcessPriority::Normal => NORMAL_PRIORITY_CLASS,
                ProcessPriority::AboveNormal => ABOVE_NORMAL_PRIORITY_CLASS,
                ProcessPriority::High => HIGH_PRIORITY_CLASS,
            };
            cmd.creation_flags(CREATE_NO_WINDOW | prio);
        }

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                if let Some(mut s) = audio_sender.take() {
                    s.stop();
                }
                *self.audio_tx_slot.lock() = None;
                return Err(format!("ffmpeg launch failed (is ffmpeg installed?): {e}"));
            }
        };

        // Publish audio sender ONLY after ffmpeg spawns cleanly so zero stale PCM piles up.
        if let Some(ref s) = audio_sender {
            *self.audio_tx_slot.lock() = s.tx.clone();
        } else {
            *self.audio_tx_slot.lock() = None;
        }

        let is_streaming = !spec.stream_endpoints.is_empty();
        let is_recording = spec.record_path.is_some();
        let status_label = match (is_streaming, is_recording) {
            (true, true) => "Live + Recording",
            (true, false) => "Live",
            (false, true) => "Recording",
            (false, false) => "Idle",
        };

        {
            let mut st = self.stats.write();
            *st = PcStreamStats {
                is_running: true,
                is_streaming,
                is_recording,
                encoder_id: spec.encoder_id.clone(),
                fps: 0.0,
                bitrate_kbps: 0.0,
                dropped_frames: 0,
                uptime_secs: 0,
                last_status: status_label.to_string(),
                record_path: spec.record_path.clone(),
            };
        }

        let stats_arc = Arc::clone(&self.stats);
        let logs_arc = Arc::clone(&self.logs);
        let stderr_thread = child.stderr.take().and_then(|err_pipe| {
            std::thread::Builder::new()
                .name("livora-pc-stats".to_string())
                .spawn(move || {
                    use std::io::Read;
                    let mut reader = BufReader::new(err_pipe);
                    let mut chunk = [0u8; 2048];
                    let mut line_buf = String::new();
                    while let Ok(n) = reader.read(&mut chunk) {
                        if n == 0 {
                            break;
                        }
                        let text = String::from_utf8_lossy(&chunk[..n]);
                        for ch in text.chars() {
                            if ch == '\r' || ch == '\n' {
                                let trimmed = line_buf.trim();
                                if !trimmed.is_empty() {
                                    if trimmed.contains("fps=") && trimmed.contains("bitrate=") {
                                        let mut st = stats_arc.write();
                                        if let Some(fps) = parse_kv_f32(trimmed, "fps=") {
                                            st.fps = fps;
                                        }
                                        if let Some(br) = parse_bitrate_kbps(trimmed) {
                                            st.bitrate_kbps = br;
                                        }
                                        if let Some(drop) = parse_kv_u64(trimmed, "drop=") {
                                            st.dropped_frames = drop;
                                        }
                                    } else {
                                        let safe_line = redact_line_secrets(trimmed);
                                        Self::push_log(&logs_arc, safe_line.chars().take(240).collect());
                                        if safe_line.contains("Failed to capture image (error 8)") {
                                            warn!("[WARN] ffmpeg-pc: {safe_line}");
                                            stats_arc.write().last_status =
                                                "GDI capture error 8 -- switch to Entire Screen (DXGI)".to_string();
                                        } else if safe_line.contains("Error")
                                            || safe_line.contains("Connection refused")
                                            || safe_line.contains("No NVENC")
                                            || safe_line.contains("Conversion failed")
                                            || safe_line.contains("Could not open")
                                            || safe_line.contains("Failed to")
                                        {
                                            warn!("[WARN] ffmpeg-pc: {safe_line}");
                                            stats_arc.write().last_status = safe_line.chars().take(120).collect();
                                        }
                                    }
                                }
                                line_buf.clear();
                            } else if line_buf.len() < 1024 {
                                line_buf.push(ch);
                            }
                        }
                    }
                })
                .ok()
        });

        self.child = Some(child);
        self.audio_sender = audio_sender;
        self.stderr_thread = stderr_thread;
        self.started_at = Some(Instant::now());
        self.active_replay_dir = spec.replay_segment_dir.clone();
        Ok(())
    }

    /// Push mixed 48 kHz stereo PCM-16LE bytes from WASAPI Loopback + Mic capture.
    pub fn push_audio_pcm(&self, pcm_s16le: &[u8]) {
        if let Some(ref sender) = self.audio_sender {
            sender.send(pcm_s16le);
        }
    }

    pub fn stats(&mut self) -> PcStreamStats {
        let running = self.is_running();
        let mut st = self.stats.read().clone();
        st.is_running = running;
        st.uptime_secs = if running {
            self.started_at.map(|t| t.elapsed().as_secs()).unwrap_or(0)
        } else {
            0
        };
        st
    }

    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            // Ask ffmpeg nicely with 'q' on stdin so MP4 moov atoms finalize cleanly.
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(b"q\n");
                let _ = stdin.flush();
            }
            let deadline = Instant::now() + Duration::from_secs(6);
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(25));
                    }
                    _ => {
                        let _ = child.kill();
                        let _ = child.wait();
                        break;
                    }
                }
            }
        }
        *self.audio_tx_slot.lock() = None;
        if let Some(mut sender) = self.audio_sender.take() {
            sender.stop();
        }
        if let Some(h) = self.stderr_thread.take() {
            let _ = h.join();
        }
        self.started_at = None;
        self.active_replay_dir = None;
        let mut st = self.stats.write();
        st.is_running = false;
        st.is_streaming = false;
        st.is_recording = false;
        st.fps = 0.0;
        st.bitrate_kbps = 0.0;
    }
}

impl Default for PcStreamEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for PcStreamEngine {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn save_replay_from_segments(
    seg_dir: &std::path::Path,
    out_path: &std::path::Path,
    exclude_active_newest: bool,
) -> Result<PathBuf, String> {
    let mut segs: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(seg_dir)
        .map_err(|e| format!("Replay folder missing: {e}"))?
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()) == Some("mkv") {
                let m = e.metadata().ok()?;
                if m.len() > 1024 {
                    let t = m.modified().unwrap_or(std::time::UNIX_EPOCH);
                    return Some((t, p));
                }
            }
            None
        })
        .collect();
    if segs.is_empty() {
        return Err("No replay segments buffered yet -- start Live/Record with Replay ON".into());
    }
    segs.sort_by_key(|(t, _)| *t);
    // While FFmpeg is actively writing, skip the newest open MKV segment so concat never reads a half-written file.
    if exclude_active_newest {
        segs.pop();
        if segs.is_empty() {
            return Err("Buffering first 10s segment -- try again in a few seconds".into());
        }
    }
    let list_file = seg_dir.join("concat_list.txt");
    let mut body = String::new();
    for (_, p) in &segs {
        let escaped = p.to_string_lossy().replace('\\', "/").replace('\'', "'\\''");
        body.push_str(&format!("file '{escaped}'\n"));
    }
    std::fs::write(&list_file, body).map_err(|e| format!("Cannot write concat list: {e}"))?;
    if let Some(parent) = out_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-hide_banner", "-loglevel", "error", "-y",
        "-f", "concat", "-safe", "0",
        "-i", &list_file.to_string_lossy(),
        "-c", "copy",
        &out_path.to_string_lossy(),
    ]);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let status = cmd.status().map_err(|e| format!("ffmpeg concat failed: {e}"))?;
    let _ = std::fs::remove_file(&list_file);
    if status.success() {
        Ok(out_path.to_path_buf())
    } else {
        Err(format!("ffmpeg replay export failed ({status})"))
    }
}

fn parse_kv_f32(line: &str, key: &str) -> Option<f32> {
    let idx = line.find(key)?;
    let rest = line[idx + key.len()..].trim_start();
    let end = rest
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(rest.len());
    rest[..end].parse::<f32>().ok()
}

fn parse_kv_u64(line: &str, key: &str) -> Option<u64> {
    let idx = line.find(key)?;
    let rest = line[idx + key.len()..].trim_start();
    let end = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
    rest[..end].parse::<u64>().ok()
}

fn parse_bitrate_kbps(line: &str) -> Option<f32> {
    let idx = line.find("bitrate=")?;
    let rest = line[idx + 8..].trim_start();
    if rest.starts_with("N/A") {
        return Some(0.0);
    }
    let end = rest
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(rest.len());
    let val = rest[..end].parse::<f32>().ok()?;
    let unit = rest[end..].trim_start();
    if unit.starts_with("Mbits") {
        Some(val * 1000.0)
    } else {
        Some(val)
    }
}
