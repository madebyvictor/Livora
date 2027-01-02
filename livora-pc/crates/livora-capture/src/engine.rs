//! PC Game Streaming & Recording Engine (`PcStreamEngine`).
//! Runs a hardware-encoded FFmpeg pipeline with:
//! - Loopback TCP audio fed directly from Livora's WASAPI Loopback + Mic mixer (`cpal`).
//! - Optional live-switchable raw BGRA TCP video pipe (`ReusableBgraCapturer` using
//!   `PrintWindow` + DWM fallback) so Single Window avoids `gdigrab` black title bars,
//!   `error 8` memory failures, and window-close freezes while supporting 0 ms live switching.
//! - Unified, timestamped, redacted app + FFmpeg log buffer backed by rotating `pc_studio.log`.
//! - Full live telemetry (`fps`, `speed`, `q`, `frame`, `dup`, `drop`, `size_mb`, `capture_fps`).

use crate::config::{CaptureSourceKind, ProcessPriority, RecordFormat};
use crate::encoder::{build_ffmpeg_args, redact_line_secrets, redact_stream_secrets, StreamJobSpec};
use crate::win32_sys::{fill_oled_slate_bgra, local_time_hms, MonitorInfo, RawCaptureOutcome, ReusableBgraCapturer};
use parking_lot::{Mutex, RwLock};
use std::collections::VecDeque;
use std::io::Write;
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tracing::{info, warn};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
#[link(name = "winmm")]
extern "system" {
    fn timeBeginPeriod(u_period: u32) -> u32;
    fn timeEndPeriod(u_period: u32) -> u32;
}

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
const ABOVE_NORMAL_PRIORITY_CLASS: u32 = 0x0000_8000;
#[cfg(windows)]
const HIGH_PRIORITY_CLASS: u32 = 0x0000_0080;

const MAX_LOG_LINES: usize = 600;
const MAX_LOG_FILE_BYTES: u64 = 5 * 1024 * 1024;
const AUDIO_QUEUE_CAP: usize = 32;

#[cfg(windows)]
struct TimerPeriodGuard;
#[cfg(windows)]
impl TimerPeriodGuard {
    fn new() -> Self {
        unsafe { timeBeginPeriod(1); }
        Self
    }
}
#[cfg(windows)]
impl Drop for TimerPeriodGuard {
    fn drop(&mut self) {
        unsafe { timeEndPeriod(1); }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogSource {
    App,
    Ffmpeg,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Info,
    Warn,
    Error,
    Ffmpeg,
}

impl LogLevel {
    pub fn tag(self) -> &'static str {
        match self {
            Self::Info => "INFO",
            Self::Warn => "WARN",
            Self::Error => "FAIL",
            Self::Ffmpeg => "FFMPEG",
        }
    }
}

#[derive(Debug, Clone)]
pub struct LogEntry {
    pub time_hms: String,
    pub source: LogSource,
    pub level: LogLevel,
    pub text: String,
}

impl LogEntry {
    pub fn formatted(&self) -> String {
        format!("[{}] [{}] {}", self.time_hms, self.level.tag(), self.text)
    }
}

#[derive(Debug, Clone)]
pub enum LiveVideoTarget {
    Window { hwnd: isize, title: String },
    Display { monitor: MonitorInfo },
}

impl LiveVideoTarget {
    pub fn label(&self) -> String {
        match self {
            Self::Window { title, .. } => format!("Window: {title}"),
            Self::Display { monitor } => monitor.label(),
        }
    }

    pub fn kind(&self) -> CaptureSourceKind {
        match self {
            Self::Window { .. } => CaptureSourceKind::Window,
            Self::Display { .. } => CaptureSourceKind::Display,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ActiveSourceMeta {
    pub source_kind: CaptureSourceKind,
    pub monitor_idx: usize,
    pub window_hwnd: isize,
    pub use_dxgi: bool,
    pub capture_backend: String,
    pub source_label: String,
    pub target_fps: u32,
    pub target_bitrate_kbps: u32,
    pub rate_control_label: String,
}

impl Default for ActiveSourceMeta {
    fn default() -> Self {
        Self {
            source_kind: CaptureSourceKind::Display,
            monitor_idx: 0,
            window_hwnd: 0,
            use_dxgi: false,
            capture_backend: "Idle".to_string(),
            source_label: "None".to_string(),
            target_fps: 60,
            target_bitrate_kbps: 0,
            rate_control_label: String::new(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct PcStreamStats {
    pub is_running: bool,
    pub is_streaming: bool,
    pub is_recording: bool,
    pub ffmpeg_pid: Option<u32>,
    pub encoder_id: String,
    pub capture_backend: String,
    pub active_source_label: String,
    pub active_source_kind: Option<CaptureSourceKind>,
    pub active_monitor_idx: usize,
    pub active_window_hwnd: isize,
    pub active_use_dxgi: bool,
    pub live_switch_available: bool,
    pub target_fps: u32,
    pub target_bitrate_kbps: u32,
    pub rate_control_label: String,
    pub endpoint_redacted: String,
    pub frame_count: u64,
    pub fps: f32,
    pub capture_fps: f32,
    pub speed_x: f32,
    pub quantizer: f32,
    pub bitrate_kbps: f32,
    pub total_size_mb: f32,
    pub out_time: String,
    pub dup_frames: u64,
    pub dropped_frames: u64,
    pub window_alive: bool,
    pub source_fallback_active: bool,
    pub audio_dropped_chunks: u64,
    pub audio_queue_len: usize,
    pub video_pipe_alive: bool,
    pub audio_pipe_alive: bool,
    pub pipe_error: String,
    pub last_progress_age_secs: f32,
    pub uptime_secs: u64,
    pub last_status: String,
    pub last_error: String,
    pub record_path: Option<PathBuf>,
}

/// Resilient blocking TCP write that survives slow FFmpeg startup/RTMPS TLS
/// handshakes (multiple seconds of backpressure) without silently killing the
/// sender thread on a transient `TimedOut`/`WouldBlock`.
fn write_all_resilient(
    stream: &mut std::net::TcpStream,
    mut buf: &[u8],
    stop_flag: &AtomicBool,
    max_stall: Duration,
) -> std::io::Result<()> {
    let mut stall_start: Option<Instant> = None;
    while !buf.is_empty() {
        if stop_flag.load(Ordering::Relaxed) {
            return Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "stopped"));
        }
        match stream.write(buf) {
            Ok(0) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::WriteZero,
                    "pipe closed",
                ));
            }
            Ok(n) => {
                buf = &buf[n..];
                stall_start = None;
            }
            Err(e)
                if e.kind() == std::io::ErrorKind::Interrupted
                    || e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                let start = *stall_start.get_or_insert_with(Instant::now);
                if start.elapsed() >= max_stall {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        format!("receiver stalled for {}s", max_stall.as_secs()),
                    ));
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

struct LoopbackPcmSender {
    port: u16,
    stop_flag: Arc<AtomicBool>,
    tx: Option<mpsc::SyncSender<Vec<u8>>>,
    dropped: Arc<AtomicU64>,
    queued: Arc<AtomicU64>,
    thread: Option<JoinHandle<()>>,
}

impl LoopbackPcmSender {
    fn start(
        dropped: Arc<AtomicU64>,
        queued: Arc<AtomicU64>,
        stats_arc: Arc<RwLock<PcStreamStats>>,
        logs_arc: Arc<RwLock<VecDeque<LogEntry>>>,
    ) -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop_flag);
        let queued_thread = Arc::clone(&queued);
        let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(AUDIO_QUEUE_CAP);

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
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_nodelay(true);
                let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
                stats_arc.write().audio_pipe_alive = true;
                while !stop_thread.load(Ordering::Relaxed) {
                    match rx.recv_timeout(Duration::from_millis(50)) {
                        Ok(chunk) => {
                            queued_thread
                                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                                    Some(v.saturating_sub(1))
                                })
                                .ok();
                            if let Err(err) = write_all_resilient(
                                &mut stream,
                                &chunk,
                                &stop_thread,
                                Duration::from_secs(30),
                            ) {
                                if !stop_thread.load(Ordering::Relaxed) {
                                    let msg = format!("Audio pipe closed: {err}");
                                    let mut st = stats_arc.write();
                                    st.audio_pipe_alive = false;
                                    if st.pipe_error.is_empty() {
                                        st.pipe_error = msg.clone();
                                    }
                                    PcStreamEngine::push_entry(&logs_arc, LogLevel::Error, msg);
                                }
                                break;
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => continue,
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
                stats_arc.write().audio_pipe_alive = false;
            })?;

        Ok(Self {
            port,
            stop_flag,
            tx: Some(tx),
            dropped,
            queued,
            thread: Some(thread),
        })
    }

    fn endpoint(&self) -> String {
        format!("tcp://127.0.0.1:{}", self.port)
    }

    fn send(&self, pcm_s16le: &[u8]) {
        if let Some(ref tx) = self.tx {
            self.queued.fetch_add(1, Ordering::Relaxed);
            if tx.try_send(pcm_s16le.to_vec()).is_err() {
                self.queued
                    .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| Some(v.saturating_sub(1)))
                    .ok();
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        self.tx.take();
        self.queued.store(0, Ordering::Relaxed);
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

struct LiveTargetState {
    target: LiveVideoTarget,
    generation: u64,
}

struct SharedFrameSlot {
    buf: Vec<u8>,
    seq: u64,
}

/// Decoupled OBS-style live video pipe:
/// - Capture thread runs `PrintWindow`/`BitBlt` at its natural speed and swaps
///   completed BGRA frames into a shared double-buffered slot (zero per-frame alloc).
/// - Output pacing thread runs at strict 1.000x wall-clock `fps` so video never
///   falls behind the 48 kHz audio clock (no YouTube buffering or FLV DTS drift),
///   surviving slow FFmpeg/RTMPS startup handshakes without timing out.
struct RawVideoSender {
    port: u16,
    stop_flag: Arc<AtomicBool>,
    target_slot: Arc<Mutex<LiveTargetState>>,
    cap_thread: Option<JoinHandle<()>>,
    out_thread: Option<JoinHandle<()>>,
}

impl RawVideoSender {
    fn start(
        initial_target: LiveVideoTarget,
        width: u32,
        height: u32,
        fps: u32,
        draw_cursor: bool,
        stats_arc: Arc<RwLock<PcStreamStats>>,
        logs_arc: Arc<RwLock<VecDeque<LogEntry>>>,
    ) -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let stop_flag = Arc::new(AtomicBool::new(false));
        let target_slot = Arc::new(Mutex::new(LiveTargetState {
            target: initial_target,
            generation: 1,
        }));
        let w = width.max(2) & !1;
        let h = height.max(2) & !1;
        let frame_bytes = (w as usize) * (h as usize) * 4;
        let target_fps = fps.clamp(15, 240);

        let mut initial_buf = vec![0u8; frame_bytes];
        fill_oled_slate_bgra(&mut initial_buf, w, h, "STARTING STREAM");
        let shared_frame = Arc::new(Mutex::new(SharedFrameSlot {
            buf: initial_buf,
            seq: 0,
        }));

        // 1) Capture thread: never blocked by TCP/RTMPS backpressure.
        let stop_cap = Arc::clone(&stop_flag);
        let target_cap = Arc::clone(&target_slot);
        let frame_cap = Arc::clone(&shared_frame);
        let stats_cap = Arc::clone(&stats_arc);
        let logs_cap = Arc::clone(&logs_arc);
        let cap_thread = std::thread::Builder::new()
            .name(format!("livora-pc-vcap-{port}"))
            .spawn(move || {
                #[cfg(windows)]
                let _timer_guard = TimerPeriodGuard::new();

                let mut capturer = ReusableBgraCapturer::new(w, h);
                let frame_ns = (1_000_000_000u64) / (target_fps as u64);
                let min_interval = Duration::from_nanos(frame_ns);
                let mut target = target_cap.lock().target.clone();
                let mut last_gen = 0u64;
                let mut last_good_ok = false;
                let mut current_slate: Option<&'static str> = None;
                let mut logged_outcome: Option<&'static str> = None;
                let mut cap_frames = 0u32;
                let mut fps_window_start = Instant::now();
                let mut prev_win_alive = true;
                let mut prev_fallback = false;

                while !stop_cap.load(Ordering::Relaxed) {
                    let iter_start = Instant::now();
                    let changed_target = {
                        let g = target_cap.lock();
                        if g.generation != last_gen {
                            Some((g.target.clone(), g.generation))
                        } else {
                            None
                        }
                    };
                    if let Some((next_target, generation)) = changed_target {
                        target = next_target;
                        last_gen = generation;
                        last_good_ok = false;
                        current_slate = None;
                        logged_outcome = None;
                        let mut st = stats_cap.write();
                        st.active_source_kind = Some(target.kind());
                        st.active_source_label = target.label();
                        match target {
                            LiveVideoTarget::Window { hwnd, .. } => {
                                st.active_window_hwnd = hwnd;
                                st.active_use_dxgi = false;
                            }
                            LiveVideoTarget::Display { ref monitor } => {
                                st.active_monitor_idx = monitor.index;
                                st.active_window_hwnd = 0;
                                st.active_use_dxgi = false;
                            }
                        }
                    }

                    let (win_alive, fallback_active, should_publish) = match target {
                        LiveVideoTarget::Window { hwnd, ref title } => {
                            let outcome = capturer.capture_window_into(hwnd, w, h, draw_cursor);
                            match outcome {
                                RawCaptureOutcome::Frame => {
                                    last_good_ok = true;
                                    current_slate = None;
                                    logged_outcome = None;
                                    (true, false, true)
                                }
                                RawCaptureOutcome::Minimized => {
                                    if logged_outcome != Some("min") {
                                        logged_outcome = Some("min");
                                        PcStreamEngine::push_entry(
                                            &logs_cap,
                                            LogLevel::Info,
                                            format!("Captured window minimized ('{title}') -- holding frame"),
                                        );
                                    }
                                    let changed = !last_good_ok && current_slate != Some("WINDOW MINIMIZED");
                                    if changed {
                                        fill_oled_slate_bgra(&mut capturer.bgra, w, h, "WINDOW MINIMIZED");
                                        current_slate = Some("WINDOW MINIMIZED");
                                    }
                                    (true, true, changed)
                                }
                                RawCaptureOutcome::WindowClosed => {
                                    if logged_outcome != Some("closed") {
                                        logged_outcome = Some("closed");
                                        PcStreamEngine::push_entry(
                                            &logs_cap,
                                            LogLevel::Warn,
                                            format!("Captured window closed ('{title}') -- streaming OLED fallback slate"),
                                        );
                                    }
                                    let changed = current_slate != Some("SOURCE CLOSED");
                                    if changed {
                                        fill_oled_slate_bgra(&mut capturer.bgra, w, h, "SOURCE CLOSED");
                                        current_slate = Some("SOURCE CLOSED");
                                    }
                                    (false, true, changed)
                                }
                                RawCaptureOutcome::Failed => {
                                    if logged_outcome != Some("fail") {
                                        logged_outcome = Some("fail");
                                        PcStreamEngine::push_entry(
                                            &logs_cap,
                                            LogLevel::Warn,
                                            format!("Window capture failed ('{title}') -- holding fallback"),
                                        );
                                    }
                                    let changed = !last_good_ok && current_slate != Some("CAPTURE LOST");
                                    if changed {
                                        fill_oled_slate_bgra(&mut capturer.bgra, w, h, "CAPTURE LOST");
                                        current_slate = Some("CAPTURE LOST");
                                    }
                                    (true, true, changed)
                                }
                            }
                        }
                        LiveVideoTarget::Display { ref monitor } => {
                            let outcome = capturer.capture_region_into(
                                monitor.x,
                                monitor.y,
                                monitor.width as i32,
                                monitor.height as i32,
                                w,
                                h,
                                draw_cursor,
                            );
                            if outcome == RawCaptureOutcome::Frame {
                                last_good_ok = true;
                                current_slate = None;
                                logged_outcome = None;
                                (true, false, true)
                            } else {
                                let changed = !last_good_ok && current_slate != Some("CAPTURE LOST");
                                if changed {
                                    fill_oled_slate_bgra(&mut capturer.bgra, w, h, "CAPTURE LOST");
                                    current_slate = Some("CAPTURE LOST");
                                }
                                (true, true, changed)
                            }
                        }
                    };

                    if should_publish && capturer.bgra.len() == frame_bytes {
                        let mut slot = frame_cap.lock();
                        std::mem::swap(&mut slot.buf, &mut capturer.bgra);
                        slot.seq = slot.seq.wrapping_add(1);
                        cap_frames += 1;
                    }

                    let elapsed_win = fps_window_start.elapsed().as_secs_f32();
                    if elapsed_win >= 0.5 || win_alive != prev_win_alive || fallback_active != prev_fallback {
                        let mut st = stats_cap.write();
                        if elapsed_win >= 0.5 {
                            st.capture_fps = (cap_frames as f32) / elapsed_win;
                            cap_frames = 0;
                            fps_window_start = Instant::now();
                        }
                        st.window_alive = win_alive;
                        st.source_fallback_active = fallback_active;
                        prev_win_alive = win_alive;
                        prev_fallback = fallback_active;
                    }

                    let spent = iter_start.elapsed();
                    let sleep_for = if fallback_active {
                        Duration::from_millis(80)
                    } else if spent < min_interval {
                        min_interval - spent
                    } else {
                        Duration::from_millis(1)
                    };
                    if sleep_for > Duration::from_millis(2) {
                        std::thread::sleep(sleep_for);
                    } else {
                        std::thread::yield_now();
                    }
                }
            })?;

        // 2) Constant-rate wall-clock pacing thread: feeds FFmpeg exactly `target_fps`
        //    even when a captured window renders slowly, is minimized, or closes.
        let stop_out = Arc::clone(&stop_flag);
        let frame_out = Arc::clone(&shared_frame);
        let out_thread = std::thread::Builder::new()
            .name(format!("livora-pc-vout-{port}"))
            .spawn(move || {
                let mut stream = loop {
                    if stop_out.load(Ordering::Relaxed) {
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
                let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
                stats_arc.write().video_pipe_alive = true;

                // Wait briefly for the first real captured frame so streams don't open on the slate.
                let wait_until = Instant::now() + Duration::from_millis(250);
                while Instant::now() < wait_until && !stop_out.load(Ordering::Relaxed) {
                    if frame_out.lock().seq > 0 {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(8));
                }

                #[cfg(windows)]
                let _timer_guard = TimerPeriodGuard::new();

                let frame_ns = (1_000_000_000u64) / (target_fps as u64);
                let interval = Duration::from_nanos(frame_ns);
                let mut next_tick = Instant::now() + interval;
                let mut send_buf = vec![0u8; frame_bytes];
                let mut last_seq = u64::MAX;

                while !stop_out.load(Ordering::Relaxed) {
                    {
                        let mut slot = frame_out.lock();
                        if slot.seq != last_seq && slot.buf.len() == frame_bytes {
                            std::mem::swap(&mut send_buf, &mut slot.buf);
                            last_seq = slot.seq;
                        }
                    }

                    if let Err(err) = write_all_resilient(
                        &mut stream,
                        &send_buf,
                        &stop_out,
                        Duration::from_secs(30),
                    ) {
                        if !stop_out.load(Ordering::Relaxed) {
                            let msg = format!("Video pipe closed: {err}");
                            let mut st = stats_arc.write();
                            st.video_pipe_alive = false;
                            if st.pipe_error.is_empty() {
                                st.pipe_error = msg.clone();
                            }
                            PcStreamEngine::push_entry(&logs_arc, LogLevel::Error, msg);
                        }
                        break;
                    }

                    let now = Instant::now();
                    if next_tick > now {
                        let rem = next_tick - now;
                        if rem > Duration::from_millis(2) {
                            std::thread::sleep(rem - Duration::from_millis(1));
                        }
                        while Instant::now() < next_tick && !stop_out.load(Ordering::Relaxed) {
                            std::hint::spin_loop();
                        }
                    }
                    next_tick += interval;
                    let after = Instant::now();
                    if after > next_tick + interval * 2 {
                        next_tick = after + interval;
                    }
                }
                stats_arc.write().video_pipe_alive = false;
            })?;

        Ok(Self {
            port,
            stop_flag,
            target_slot,
            cap_thread: Some(cap_thread),
            out_thread: Some(out_thread),
        })
    }

    fn endpoint(&self) -> String {
        format!("tcp://127.0.0.1:{}", self.port)
    }

    fn switch_target(&self, next: LiveVideoTarget) {
        let mut g = self.target_slot.lock();
        g.target = next;
        g.generation = g.generation.wrapping_add(1);
    }

    fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(h) = self.cap_thread.take() {
            let _ = h.join();
        }
        if let Some(h) = self.out_thread.take() {
            let _ = h.join();
        }
    }
}

impl Drop for RawVideoSender {
    fn drop(&mut self) {
        self.stop();
    }
}

struct LogFileWriter {
    file: Option<std::fs::File>,
    bytes_written: u64,
}

impl LogFileWriter {
    fn write_line(&mut self, line: &str) {
        if self.bytes_written >= MAX_LOG_FILE_BYTES {
            self.file = None;
            let p = PcStreamEngine::log_file_path();
            let prev = p.with_extension("log.prev");
            let _ = std::fs::remove_file(&prev);
            let _ = std::fs::rename(&p, &prev);
            self.bytes_written = 0;
        }
        if self.file.is_none() {
            let p = PcStreamEngine::log_file_path();
            if let Some(parent) = p.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            self.bytes_written = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            self.file = std::fs::OpenOptions::new().create(true).append(true).open(p).ok();
        }
        if let Some(ref mut f) = self.file {
            if writeln!(f, "{line}").is_ok() {
                self.bytes_written += (line.len() + 1) as u64;
            }
        }
    }
}

pub type SharedPcmSender = Arc<Mutex<Option<mpsc::SyncSender<Vec<u8>>>>>;

pub struct PcStreamEngine {
    child: Option<Child>,
    video_sender: Option<RawVideoSender>,
    audio_sender: Option<LoopbackPcmSender>,
    audio_tx_slot: SharedPcmSender,
    audio_dropped_slot: Arc<AtomicU64>,
    audio_queued_slot: Arc<AtomicU64>,
    stderr_thread: Option<JoinHandle<()>>,
    stats: Arc<RwLock<PcStreamStats>>,
    last_progress_at: Arc<RwLock<Option<Instant>>>,
    logs: Arc<RwLock<VecDeque<LogEntry>>>,
    started_at: Option<Instant>,
    active_replay_dir: Option<PathBuf>,
    active_record_format: Option<RecordFormat>,
}

fn log_writer() -> &'static Mutex<LogFileWriter> {
    static WRITER: std::sync::OnceLock<Mutex<LogFileWriter>> = std::sync::OnceLock::new();
    WRITER.get_or_init(|| {
        Mutex::new(LogFileWriter {
            file: None,
            bytes_written: 0,
        })
    })
}

impl PcStreamEngine {
    pub fn new() -> Self {
        Self {
            child: None,
            video_sender: None,
            audio_sender: None,
            audio_tx_slot: Arc::new(Mutex::new(None)),
            audio_dropped_slot: Arc::new(AtomicU64::new(0)),
            audio_queued_slot: Arc::new(AtomicU64::new(0)),
            stderr_thread: None,
            stats: Arc::new(RwLock::new(PcStreamStats::default())),
            last_progress_at: Arc::new(RwLock::new(None)),
            logs: Arc::new(RwLock::new(VecDeque::with_capacity(MAX_LOG_LINES))),
            started_at: None,
            active_replay_dir: None,
            active_record_format: None,
        }
    }

    pub fn log_file_path() -> PathBuf {
        if let Ok(appdata) = std::env::var("APPDATA") {
            PathBuf::from(appdata).join("Livora").join("pc_studio.log")
        } else {
            PathBuf::from("pc_studio.log")
        }
    }

    pub fn active_replay_dir(&self) -> Option<&PathBuf> {
        self.active_replay_dir.as_ref()
    }

    pub fn recent_logs(&self) -> Vec<LogEntry> {
        self.logs.read().iter().cloned().collect()
    }

    pub fn recent_log_lines(&self) -> Vec<String> {
        self.logs.read().iter().map(|e| e.formatted()).collect()
    }

    pub fn clear_logs(&self) {
        self.logs.write().clear();
    }

    pub fn log_event(&self, level: LogLevel, msg: impl AsRef<str>) {
        Self::push_entry(&self.logs, level, msg.as_ref().to_string());
    }

    fn rotate_log_if_large() {
        let p = Self::log_file_path();
        if let Ok(meta) = std::fs::metadata(&p) {
            if meta.len() >= MAX_LOG_FILE_BYTES {
                let prev = p.with_extension("log.prev");
                let _ = std::fs::remove_file(&prev);
                let _ = std::fs::rename(&p, &prev);
            }
        }
    }

    fn push_entry(logs: &Arc<RwLock<VecDeque<LogEntry>>>, level: LogLevel, raw_text: String) {
        let src = if level == LogLevel::Ffmpeg { LogSource::Ffmpeg } else { LogSource::App };
        Self::push_entry_with_source(logs, src, level, raw_text);
    }

    fn push_entry_with_source(
        logs: &Arc<RwLock<VecDeque<LogEntry>>>,
        source: LogSource,
        level: LogLevel,
        raw_text: String,
    ) {
        let safe = redact_line_secrets(&raw_text);
        let entry = LogEntry {
            time_hms: local_time_hms(),
            source,
            level,
            text: safe,
        };
        let line = entry.formatted();
        {
            let mut guard = logs.write();
            if guard.len() >= MAX_LOG_LINES {
                guard.pop_front();
            }
            guard.push_back(entry);
        }
        // Persistent buffered file writer with mid-session rotation and zero per-line open/close churn.
        log_writer().lock().write_line(&line);
    }

    /// Thread-safe handles allowing `PcAudioCapture` to push PCM directly to the active encode.
    pub fn audio_tx_slot(&self) -> SharedPcmSender {
        Arc::clone(&self.audio_tx_slot)
    }

    pub fn audio_dropped_slot(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.audio_dropped_slot)
    }

    pub fn audio_queued_slot(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.audio_queued_slot)
    }

    pub fn is_live_switch_active(&self) -> bool {
        self.video_sender.is_some()
    }

    /// Switch the active live source in 0 ms (no RTMP reconnect) when running on `RawVideoSender`.
    /// Returns `false` if running on FFmpeg-internal `ddagrab` / `gdigrab`.
    pub fn switch_live_source(&self, target: LiveVideoTarget) -> bool {
        if let Some(ref vs) = self.video_sender {
            let lbl = target.label();
            vs.switch_target(target);
            Self::push_entry(&self.logs, LogLevel::Info, format!("Live source switched (0ms) -> {lbl}"));
            true
        } else {
            false
        }
    }

    fn cleanup_after_exit(&mut self, exit_status: Option<String>) {
        self.child = None;
        self.started_at = None;
        self.active_replay_dir = None;
        self.active_record_format = None;
        *self.last_progress_at.write() = None;
        *self.audio_tx_slot.lock() = None;
        if let Some(mut vs) = self.video_sender.take() {
            vs.stop();
        }
        if let Some(mut sender) = self.audio_sender.take() {
            sender.stop();
        }
        if let Some(h) = self.stderr_thread.take() {
            let _ = h.join();
        }
        {
            let mut st = self.stats.write();
            st.is_running = false;
            st.is_streaming = false;
            st.is_recording = false;
            st.ffmpeg_pid = None;
            st.live_switch_available = false;
            st.video_pipe_alive = false;
            st.audio_pipe_alive = false;
            st.fps = 0.0;
            st.capture_fps = 0.0;
            st.bitrate_kbps = 0.0;
            st.speed_x = 0.0;
            if let Some(ref s) = exit_status {
                if st.last_status.starts_with("Live") || st.last_status.starts_with("Recording") {
                    st.last_status = s.clone();
                }
            }
        }
        if let Some(s) = exit_status {
            Self::push_entry(&self.logs, LogLevel::Info, format!("=== SESSION EXITED ({s}) ==="));
        }
    }

    pub fn is_running(&mut self) -> bool {
        let exit_msg = if let Some(child) = self.child.as_mut() {
            match child.try_wait() {
                Ok(None) => return true,
                Ok(Some(status)) => Some(if status.success() {
                    "Stopped cleanly".to_string()
                } else {
                    format!("Exited ({status})")
                }),
                Err(e) => Some(format!("Process wait error: {e}")),
            }
        } else {
            return false;
        };
        if let Some(msg) = exit_msg {
            self.cleanup_after_exit(Some(msg));
        }
        false
    }

    pub fn start(&mut self, spec: StreamJobSpec, include_audio: bool) -> Result<(), String> {
        self.start_with_video_source(spec, include_audio, None, ActiveSourceMeta::default())
    }

    pub fn start_with_video_source(
        &mut self,
        mut spec: StreamJobSpec,
        include_audio: bool,
        live_video: Option<(LiveVideoTarget, u32, u32)>,
        meta: ActiveSourceMeta,
    ) -> Result<(), String> {
        self.stop();
        if spec.stream_endpoints.is_empty() && spec.record_path.is_none() {
            return Err("Enable a stream destination or recording first".to_string());
        }
        if let Some(ref rec) = spec.record_path {
            if let Some(parent) = rec.parent() {
                std::fs::create_dir_all(parent).map_err(|e| format!("Cannot create folder: {e}"))?;
            }
        }
        if let Some((_, _, ref vpath)) = spec.vertical_output {
            if let Some(parent) = vpath.parent() {
                std::fs::create_dir_all(parent).map_err(|e| format!("Cannot create vertical folder: {e}"))?;
            }
        }
        if let Some(ref seg_dir) = spec.replay_segment_dir {
            std::fs::create_dir_all(seg_dir).map_err(|e| format!("Cannot create replay folder: {e}"))?;
            if let Ok(entries) = std::fs::read_dir(seg_dir) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                    if p.extension().and_then(|s| s.to_str()) == Some("mkv")
                        || (name.starts_with("concat_list") && name.ends_with(".txt"))
                    {
                        let _ = std::fs::remove_file(p);
                    }
                }
            }
        }

        self.audio_dropped_slot.store(0, Ordering::Relaxed);
        self.audio_queued_slot.store(0, Ordering::Relaxed);

        let mut video_sender = if let Some((target, cw, ch)) = live_video {
            let s = RawVideoSender::start(
                target,
                cw,
                ch,
                spec.fps,
                spec.capture_cursor,
                Arc::clone(&self.stats),
                Arc::clone(&self.logs),
            )
            .map_err(|e| format!("Video pipe failed: {e}"))?;
            spec.video_tcp_endpoint = Some((s.endpoint(), cw.max(2) & !1, ch.max(2) & !1));
            Some(s)
        } else {
            spec.video_tcp_endpoint = None;
            None
        };

        let mut audio_sender = if include_audio {
            let s = LoopbackPcmSender::start(
                Arc::clone(&self.audio_dropped_slot),
                Arc::clone(&self.audio_queued_slot),
                Arc::clone(&self.stats),
                Arc::clone(&self.logs),
            )
            .map_err(|e| {
                if let Some(mut vs) = video_sender.take() {
                    vs.stop();
                }
                format!("Audio pipe failed: {e}")
            })?;
            spec.audio_tcp_endpoint = Some(s.endpoint());
            Some(s)
        } else {
            spec.audio_tcp_endpoint = None;
            None
        };

        let args = build_ffmpeg_args(&spec);
        let safe_cmd = redact_stream_secrets(&args);
        Self::rotate_log_if_large();
        info!("[INFO] Starting PC Studio encode: encoder={}, backend={}", spec.encoder_id, meta.capture_backend);
        Self::push_entry(
            &self.logs,
            LogLevel::Info,
            format!("=== SESSION START | {} | {} | {} ===", meta.capture_backend, meta.source_label, spec.encoder_id),
        );
        Self::push_entry(&self.logs, LogLevel::Info, format!("ffmpeg {safe_cmd}"));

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
                if let Some(mut vs) = video_sender.take() {
                    vs.stop();
                }
                if let Some(mut s) = audio_sender.take() {
                    s.stop();
                }
                *self.audio_tx_slot.lock() = None;
                let msg = format!("ffmpeg launch failed (is ffmpeg installed?): {e}");
                Self::push_entry(&self.logs, LogLevel::Error, msg.clone());
                return Err(msg);
            }
        };

        let pid = child.id();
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
        let endpoint_redacted = if spec.stream_endpoints.is_empty() {
            "Local Recording Only".to_string()
        } else {
            spec.stream_endpoints
                .iter()
                .map(|u| redact_line_secrets(u))
                .collect::<Vec<_>>()
                .join(" | ")
        };

        *self.last_progress_at.write() = Some(Instant::now());
        {
            let mut st = self.stats.write();
            *st = PcStreamStats {
                is_running: true,
                is_streaming,
                is_recording,
                ffmpeg_pid: Some(pid),
                encoder_id: spec.encoder_id.clone(),
                capture_backend: meta.capture_backend,
                active_source_label: meta.source_label,
                active_source_kind: Some(meta.source_kind),
                active_monitor_idx: meta.monitor_idx,
                active_window_hwnd: meta.window_hwnd,
                active_use_dxgi: meta.use_dxgi,
                live_switch_available: video_sender.is_some(),
                target_fps: meta.target_fps,
                target_bitrate_kbps: meta.target_bitrate_kbps,
                rate_control_label: meta.rate_control_label,
                endpoint_redacted,
                window_alive: true,
                video_pipe_alive: video_sender.is_some(),
                audio_pipe_alive: audio_sender.is_some(),
                last_status: status_label.to_string(),
                record_path: spec.record_path.clone(),
                ..PcStreamStats::default()
            };
        }

        let stats_arc = Arc::clone(&self.stats);
        let logs_arc = Arc::clone(&self.logs);
        let last_prog_arc = Arc::clone(&self.last_progress_at);
        let stderr_thread = child.stderr.take().and_then(|mut err_pipe| {
            std::thread::Builder::new()
                .name("livora-pc-stats".to_string())
                .spawn(move || {
                    use std::io::Read;
                    let mut chunk = [0u8; 4096];
                    // Buffer raw bytes until CR/LF so multi-byte UTF-8 never splits mid-character.
                    let mut line_bytes: Vec<u8> = Vec::with_capacity(512);
                    let handle_line = |raw: &[u8]| {
                        let decoded = String::from_utf8_lossy(raw);
                        let trimmed = decoded.trim();
                        if trimmed.is_empty() {
                            return;
                        }
                        if trimmed.starts_with("frame=") && trimmed.contains("fps=") && trimmed.contains("bitrate=") {
                            *last_prog_arc.write() = Some(Instant::now());
                            let mut st = stats_arc.write();
                            if let Some(fc) = parse_kv_u64(trimmed, "frame=") {
                                st.frame_count = fc;
                            }
                            if let Some(fps) = parse_kv_f32(trimmed, "fps=") {
                                st.fps = fps;
                            }
                            if let Some(q) = parse_kv_f32(trimmed, "q=") {
                                st.quantizer = q;
                            }
                            if let Some(mb) = parse_size_mb(trimmed) {
                                st.total_size_mb = mb;
                            }
                            if let Some(t) = parse_time_str(trimmed) {
                                st.out_time = t;
                            }
                            if let Some(br) = parse_bitrate_kbps(trimmed) {
                                st.bitrate_kbps = br;
                            }
                            if let Some(dup) = parse_kv_u64(trimmed, "dup=") {
                                st.dup_frames = dup;
                            }
                            if let Some(drop) = parse_kv_u64(trimmed, "drop=") {
                                st.dropped_frames = drop;
                            }
                            if let Some(spd) = parse_speed_x(trimmed) {
                                st.speed_x = spd;
                            }
                        } else {
                            let safe_line = redact_line_secrets(trimmed);
                            let low = safe_line.to_ascii_lowercase();
                            let is_err = low.contains("error")
                                || low.contains("connection refused")
                                || low.contains("no nvenc")
                                || low.contains("conversion failed")
                                || low.contains("could not open")
                                || low.contains("failed to")
                                || low.contains("invalid argument")
                                || low.contains("broken pipe")
                                || low.contains("no space left")
                                || low.contains("permission denied")
                                || low.contains("cannot load nvcuda")
                                || (low.contains("tls") && low.contains("fail"))
                                || low.contains("403")
                                || low.contains("401");
                            let lvl = if safe_line.contains("Failed to capture image (error 8)") {
                                LogLevel::Error
                            } else if is_err {
                                LogLevel::Error
                            } else {
                                LogLevel::Ffmpeg
                            };
                            Self::push_entry_with_source(
                                &logs_arc,
                                LogSource::Ffmpeg,
                                lvl,
                                safe_line.chars().take(512).collect(),
                            );
                            if safe_line.contains("Failed to capture image (error 8)") {
                                warn!("[WARN] ffmpeg-pc: {safe_line}");
                                let msg = "GDI capture error 8 -- switch to Entire Screen (DXGI) or PrintWindow".to_string();
                                let mut st = stats_arc.write();
                                st.last_status = msg.clone();
                                st.last_error = msg;
                            } else if is_err {
                                warn!("[WARN] ffmpeg-pc: {safe_line}");
                                let short: String = safe_line.chars().take(160).collect();
                                let mut st = stats_arc.write();
                                st.last_status = short.clone();
                                st.last_error = short;
                            }
                        }
                    };
                    while let Ok(n) = err_pipe.read(&mut chunk) {
                        if n == 0 {
                            break;
                        }
                        for &b in &chunk[..n] {
                            if b == b'\r' || b == b'\n' {
                                handle_line(&line_bytes);
                                line_bytes.clear();
                            } else if line_bytes.len() < 2048 {
                                line_bytes.push(b);
                            }
                        }
                    }
                    if !line_bytes.is_empty() {
                        handle_line(&line_bytes);
                    }
                })
                .ok()
        });

        self.child = Some(child);
        self.video_sender = video_sender;
        self.audio_sender = audio_sender;
        self.stderr_thread = stderr_thread;
        self.started_at = Some(Instant::now());
        self.active_replay_dir = spec.replay_segment_dir.clone();
        self.active_record_format = if spec.record_path.is_some() {
            Some(spec.record_format)
        } else {
            None
        };
        Ok(())
    }

    pub fn push_audio_pcm(&self, pcm_s16le: &[u8]) {
        if let Some(ref sender) = self.audio_sender {
            sender.send(pcm_s16le);
        }
    }

    pub fn stats(&mut self) -> PcStreamStats {
        let running = self.is_running();
        let mut st = self.stats.read().clone();
        st.is_running = running;
        st.audio_dropped_chunks = self.audio_dropped_slot.load(Ordering::Relaxed);
        st.audio_queue_len = self.audio_queued_slot.load(Ordering::Relaxed) as usize;
        st.last_progress_age_secs = if running {
            self.last_progress_at
                .read()
                .map(|t| t.elapsed().as_secs_f32())
                .unwrap_or(0.0)
        } else {
            0.0
        };
        st.uptime_secs = if running {
            self.started_at.map(|t| t.elapsed().as_secs()).unwrap_or(0)
        } else {
            0
        };
        st
    }

    pub fn stop(&mut self) {
        let had_child = self.child.is_some();
        // Signal sender threads BEFORE sending `q\n` to ffmpeg so normal shutdown
        // never logs false `[FAIL] Audio/Video pipe closed: os error 10054`.
        if let Some(ref vs) = self.video_sender {
            vs.stop_flag.store(true, Ordering::Relaxed);
        }
        if let Some(ref aus) = self.audio_sender {
            aus.stop_flag.store(true, Ordering::Relaxed);
        }
        // Allow longer grace finalize timeout when MP4/MOV (+faststart moov relocation) is active.
        let grace_secs = match self.active_record_format {
            Some(RecordFormat::Mp4 | RecordFormat::Mov) => 20,
            _ => 6,
        };
        if let Some(mut child) = self.child.take() {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(b"q\n");
                let _ = stdin.flush();
            }
            let deadline = Instant::now() + Duration::from_secs(grace_secs);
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
        self.cleanup_after_exit(None);
        if had_child {
            Self::push_entry(&self.logs, LogLevel::Info, "=== SESSION STOPPED ===".to_string());
        }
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
    if exclude_active_newest {
        segs.pop();
        if segs.is_empty() {
            return Err("Buffering first 10s segment -- try again in a few seconds".into());
        }
    }
    static LIST_SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = LIST_SEQ.fetch_add(1, Ordering::Relaxed);
    let list_file = seg_dir.join(format!("concat_list_{}_{seq}.txt", std::process::id()));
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
    let output = cmd.output().map_err(|e| format!("ffmpeg concat failed: {e}"))?;
    let _ = std::fs::remove_file(&list_file);
    if output.status.success() {
        Ok(out_path.to_path_buf())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail: String = stderr.trim().chars().take(180).collect();
        if detail.is_empty() {
            Err(format!("ffmpeg replay export failed ({})", output.status))
        } else {
            Err(format!("Replay export failed: {detail}"))
        }
    }
}

pub(crate) fn parse_kv_f32(line: &str, key: &str) -> Option<f32> {
    let idx = line.find(key)?;
    let rest = line[idx + key.len()..].trim_start();
    let mut end = 0usize;
    for (i, c) in rest.char_indices() {
        if i == 0 && c == '-' {
            end = i + c.len_utf8();
        } else if c.is_ascii_digit() || c == '.' {
            end = i + c.len_utf8();
        } else {
            break;
        }
    }
    if end == 0 {
        return None;
    }
    rest[..end].parse::<f32>().ok()
}

pub(crate) fn parse_kv_u64(line: &str, key: &str) -> Option<u64> {
    let idx = line.find(key)?;
    let rest = line[idx + key.len()..].trim_start();
    let end = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
    rest[..end].parse::<u64>().ok()
}

fn parse_speed_x(line: &str) -> Option<f32> {
    let idx = line.find("speed=")?;
    let rest = line[idx + 6..].trim_start();
    if rest.starts_with("N/A") {
        return Some(0.0);
    }
    let end = rest
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(rest.len());
    rest[..end].parse::<f32>().ok()
}

pub(crate) fn parse_size_mb(line: &str) -> Option<f32> {
    let idx = line.find("size=")?;
    let rest = line[idx + 5..].trim_start();
    if rest.starts_with("N/A") {
        return Some(0.0);
    }
    let end = rest
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(rest.len());
    let val = rest[..end].parse::<f32>().ok()?;
    let unit = rest[end..].trim_start();
    if unit.starts_with("GiB") || unit.starts_with("GB") {
        Some(val * 1024.0)
    } else if unit.starts_with("MiB") || unit.starts_with("MB") {
        Some(val)
    } else if unit.starts_with("KiB") || unit.starts_with("kB") || unit.starts_with("KB") {
        Some(val / 1024.0)
    } else {
        Some(val / (1024.0 * 1024.0))
    }
}

fn parse_time_str(line: &str) -> Option<String> {
    let idx = line.find("time=")?;
    let rest = line[idx + 5..].trim_start();
    let end = rest
        .find(|c: char| c.is_whitespace())
        .unwrap_or(rest.len());
    let token = &rest[..end];
    if token.is_empty() || token == "N/A" {
        None
    } else {
        Some(token.to_string())
    }
}

pub(crate) fn parse_bitrate_kbps(line: &str) -> Option<f32> {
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
    } else if unit.starts_with("bits/") {
        Some(val / 1000.0)
    } else {
        Some(val)
    }
}
