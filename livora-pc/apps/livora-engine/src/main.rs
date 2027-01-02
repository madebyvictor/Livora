//! Headless `livora-engine` micro-service daemon (v0.2.0).
//!
//! Owns capture, WASAPI audio DSP, encoder subprocess, replay export, and
//! telemetry independently of any GUI so thin clients (`livora-desktop`,
//! Game Mode HUD, Android Touch Deck, CLI) can attach, detach, or restart
//! without interrupting a live broadcast.
//!
//! Default bind: loopback-only `127.0.0.1:19874` with constant-time session
//! token verification (`LIVORA_ENGINE_TOKEN` or `%APPDATA%\Livora\engine.token`).
//! Pass `--bind 0.0.0.0:19874` only on trusted LANs for Android Touch Deck.

use livora_audio::{PcAudioCapture, PcAudioControls};
use livora_capture::{
    default_pc_recordings_dir, enumerate_monitors, enumerate_windows, probe_encoders,
    sample_system_metrics, save_replay_from_segments, ActiveSourceMeta, CaptureSourceKind,
    EncoderProbeResult, LiveVideoTarget, LogLevel, LogSource, PcStreamEngine, RateControl,
    StreamJobSpec, StudioConfig, CURRENT_WINDOWS_VERSION,
};
use livora_ipc::{
    constant_time_eq, read_frame, write_frame, AudioBus, ClientRequest, EngineCommand,
    EngineHealthSnapshot, EngineReply, EngineResponse, EngineStateSnapshot, IpcLogLine,
    SceneSummary, DEFAULT_IPC_BIND, IPC_PROTOCOL_VERSION,
};
use parking_lot::Mutex;
use std::io::ErrorKind;
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tracing::{info, warn};

enum AudioWorkerCmd {
    Start {
        controls: Arc<PcAudioControls>,
        enable_desktop: bool,
        desktop_device: String,
        enable_mic: bool,
        mic_device: String,
        mic_high_pass: bool,
        tx_slot: livora_capture::SharedPcmSender,
        dropped_slot: Arc<std::sync::atomic::AtomicU64>,
        queued_slot: Arc<std::sync::atomic::AtomicU64>,
    },
    Stop,
}

/// Keeps `!Send` `cpal::Stream` (`PcAudioCapture`) pinned to one dedicated OS
/// thread so `EngineRuntime` remains safely `Send` without any `unsafe` blocks.
struct AudioWorkerHandle {
    tx: mpsc::Sender<AudioWorkerCmd>,
    active: bool,
}

impl AudioWorkerHandle {
    fn spawn() -> Self {
        let (tx, rx) = mpsc::channel::<AudioWorkerCmd>();
        let _ = std::thread::Builder::new()
            .name("livora-engine-audio".to_string())
            .spawn(move || {
                let mut capture: Option<PcAudioCapture> = None;
                while let Ok(cmd) = rx.recv() {
                    match cmd {
                        AudioWorkerCmd::Start {
                            controls,
                            enable_desktop,
                            desktop_device,
                            enable_mic,
                            mic_device,
                            mic_high_pass,
                            tx_slot,
                            dropped_slot,
                            queued_slot,
                        } => {
                            let cap = PcAudioCapture::start_with_devices(
                                controls,
                                enable_desktop,
                                &desktop_device,
                                enable_mic,
                                &mic_device,
                                mic_high_pass,
                            );
                            cap.set_sink(Some(Arc::new(move |pcm: &[u8]| {
                                if let Some(ref tx) = *tx_slot.lock() {
                                    if tx.try_send(pcm.to_vec()).is_ok() {
                                        queued_slot.fetch_add(1, Ordering::Relaxed);
                                    } else {
                                        dropped_slot.fetch_add(1, Ordering::Relaxed);
                                    }
                                }
                            })));
                            capture = Some(cap);
                        }
                        AudioWorkerCmd::Stop => {
                            capture = None;
                        }
                    }
                }
                drop(capture);
            });
        Self { tx, active: false }
    }

    fn start(&mut self, cmd: AudioWorkerCmd) {
        if self.tx.send(cmd).is_ok() {
            self.active = true;
        }
    }

    fn stop(&mut self) {
        let _ = self.tx.send(AudioWorkerCmd::Stop);
        self.active = false;
    }
}

struct EngineRuntime {
    started_at: Instant,
    token: Vec<u8>,
    config: StudioConfig,
    probe: EncoderProbeResult,
    active_scene_idx: usize,
    audio_controls: Arc<PcAudioControls>,
    audio_worker: AudioWorkerHandle,
    replay_in_flight: Arc<AtomicBool>,
    stream: PcStreamEngine,
}

impl EngineRuntime {
    fn new(token: String) -> Self {
        let config = StudioConfig::load();
        let probe = probe_encoders();
        let audio_controls = Arc::new(PcAudioControls::default());
        audio_controls.set_desktop_gain(config.desktop_gain);
        audio_controls.set_mic_gain(config.mic_gain);
        audio_controls.set_desktop_muted(config.desktop_muted);
        audio_controls.set_mic_muted(config.mic_muted);
        audio_controls.set_noise_gate_db(config.mic_noise_gate_db);
        Self {
            started_at: Instant::now(),
            token: token.into_bytes(),
            config,
            probe,
            active_scene_idx: 0,
            audio_controls,
            audio_worker: AudioWorkerHandle::spawn(),
            replay_in_flight: Arc::new(AtomicBool::new(false)),
            stream: PcStreamEngine::new(),
        }
    }

    fn reload_config(&mut self) {
        self.config = StudioConfig::load();
        self.audio_controls.set_desktop_gain(self.config.desktop_gain);
        self.audio_controls.set_mic_gain(self.config.mic_gain);
        self.audio_controls.set_desktop_muted(self.config.desktop_muted);
        self.audio_controls.set_mic_muted(self.config.mic_muted);
        self.audio_controls.set_noise_gate_db(self.config.mic_noise_gate_db);
    }

    fn recordings_dir(&self) -> PathBuf {
        let custom = self.config.recordings_dir.trim();
        if !custom.is_empty() {
            PathBuf::from(custom)
        } else {
            default_pc_recordings_dir()
        }
    }

    fn replay_segments_dir(&self) -> PathBuf {
        self.recordings_dir().join(".replay_segments")
    }

    fn effective_encoder_id(&self) -> String {
        let requested = self.config.encoder_id.trim();
        if !requested.is_empty() && requested != "auto" {
            return requested.to_string();
        }
        self.probe.recommended_id.clone()
    }

    fn scene_summaries(&self) -> Vec<SceneSummary> {
        self.config
            .scenes
            .iter()
            .enumerate()
            .map(|(i, s)| SceneSummary {
                id: i.to_string(),
                name: s.name.clone(),
            })
            .collect()
    }

    fn resolve_live_target(&self, kind: CaptureSourceKind) -> Option<LiveVideoTarget> {
        match kind {
            CaptureSourceKind::Display => {
                let monitors = enumerate_monitors();
                let mon = monitors
                    .get(self.config.selected_monitor_idx)
                    .or_else(|| monitors.first())?
                    .clone();
                Some(LiveVideoTarget::Display { monitor: mon })
            }
            CaptureSourceKind::Window => {
                let windows = enumerate_windows();
                let want = self.config.selected_window_title.trim().to_lowercase();
                if want.is_empty() {
                    return None;
                }
                let win = windows
                    .into_iter()
                    .find(|w| w.title.to_lowercase() == want || w.title.to_lowercase().contains(&want))?;
                Some(LiveVideoTarget::Window {
                    hwnd: win.hwnd,
                    title: win.title,
                })
            }
        }
    }

    fn ensure_audio_started(&mut self) {
        if self.audio_worker.active {
            return;
        }
        let has_audio = self.config.desktop_audio_enabled || self.config.mic_audio_enabled;
        if !has_audio {
            return;
        }
        self.audio_worker.start(AudioWorkerCmd::Start {
            controls: Arc::clone(&self.audio_controls),
            enable_desktop: self.config.desktop_audio_enabled,
            desktop_device: self.config.selected_output_device.clone(),
            enable_mic: self.config.mic_audio_enabled,
            mic_device: self.config.selected_input_device.clone(),
            mic_high_pass: self.config.mic_high_pass,
            tx_slot: self.stream.audio_tx_slot(),
            dropped_slot: self.stream.audio_dropped_slot(),
            queued_slot: self.stream.audio_queued_slot(),
        });
    }

    fn start_media(&mut self, force_record_only: bool) -> Result<String, String> {
        if self.stream.is_running() {
            return Err("Pipeline is already running".to_string());
        }
        self.reload_config();

        let mut endpoints = Vec::new();
        if !force_record_only {
            for dest in self.config.destinations.values() {
                if dest.enabled {
                    if let Some(ep) = dest.full_endpoint() {
                        endpoints.push(ep);
                    }
                }
            }
            if endpoints.is_empty() && !self.config.record_mp4 {
                return Err("No enabled stream destination or local recording configured".to_string());
            }
        }

        let rec_dir = self.recordings_dir();
        let _ = std::fs::create_dir_all(&rec_dir);
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let record_path = if force_record_only || self.config.record_mp4 {
            Some(rec_dir.join(format!(
                "livora_engine_{millis}.{}",
                self.config.record_format.ext()
            )))
        } else {
            None
        };

        let monitors = enumerate_monitors();
        let mon = monitors
            .get(self.config.selected_monitor_idx)
            .or_else(|| monitors.first())
            .cloned();

        let active_kind = self
            .config
            .scenes
            .get(self.active_scene_idx)
            .map(|s| s.source_kind)
            .unwrap_or(self.config.source_kind);

        let use_dxgi = self.config.prefer_dxgi
            && self.probe.has_ddagrab
            && active_kind == CaptureSourceKind::Display;

        let live_video = if !use_dxgi {
            let target = self
                .resolve_live_target(active_kind)
                .ok_or_else(|| "No valid display or selected window available".to_string())?;
            let (cw, ch) = if self.config.output_width > 0 && self.config.output_height > 0 {
                (self.config.output_width & !1, self.config.output_height & !1)
            } else {
                match target {
                    LiveVideoTarget::Display { ref monitor } => {
                        (monitor.width.max(2) & !1, monitor.height.max(2) & !1)
                    }
                    LiveVideoTarget::Window { .. } => (1920, 1080),
                }
            };
            Some((target, cw, ch))
        } else {
            None
        };

        let source_label = self
            .resolve_live_target(active_kind)
            .map(|t| t.label())
            .unwrap_or_else(|| "Unknown".to_string());
        let window_hwnd = match self.resolve_live_target(active_kind) {
            Some(LiveVideoTarget::Window { hwnd, .. }) => hwnd,
            _ => 0,
        };
        let encoder_id = self.effective_encoder_id();
        let meta = ActiveSourceMeta {
            source_kind: active_kind,
            monitor_idx: self.config.selected_monitor_idx,
            window_hwnd,
            use_dxgi,
            capture_backend: if use_dxgi {
                "DXGI ddagrab (GPU)".to_string()
            } else if active_kind == CaptureSourceKind::Window {
                "PrintWindow Pipe (Live-Switch)".to_string()
            } else {
                "BitBlt Pipe (Live-Switch)".to_string()
            },
            source_label,
            target_fps: self.config.fps,
            target_bitrate_kbps: self.config.bitrate_kbps,
            rate_control_label: if self.config.rate_control == RateControl::Cqp {
                format!("CQP QP {}", self.config.cqp_qp)
            } else {
                format!("{} {}k", self.config.rate_control.label(), self.config.bitrate_kbps)
            },
        };

        let replay_segment_dir = if self.config.replay_buffer_enabled
            && !self.replay_in_flight.load(Ordering::Relaxed)
        {
            let d = self.replay_segments_dir();
            let _ = std::fs::create_dir_all(&d);
            Some(d)
        } else {
            None
        };

        let vertical_output = if self.config.vertical_canvas_enabled {
            Some((
                self.config.vertical_width,
                self.config.vertical_height,
                rec_dir.join(format!("livora_vert_{millis}.mkv")),
            ))
        } else {
            None
        };

        let spec = StreamJobSpec {
            source_kind: active_kind,
            monitor: mon,
            window_title: self.config.selected_window_title.clone(),
            use_dxgi,
            use_vsrc_amf: use_dxgi && self.probe.has_vsrc_amf && encoder_id.contains("amf"),
            capture_cursor: self.config.capture_cursor,
            encoder_id: encoder_id.clone(),
            output_width: self.config.output_width,
            output_height: self.config.output_height,
            fps: self.config.fps,
            bitrate_kbps: self.config.bitrate_kbps,
            keyframe_secs: self.config.keyframe_secs,
            rate_control: self.config.rate_control,
            cqp_qp: self.config.cqp_qp,
            latency_tune: self.config.latency_tune,
            encoder_preset: self.config.encoder_preset,
            b_frames: self.config.b_frames,
            scale_filter: self.config.scale_filter,
            color_matrix: self.config.color_matrix,
            color_range: self.config.color_range,
            record_format: self.config.record_format,
            audio_bitrate_kbps: self.config.audio_bitrate_kbps,
            process_priority: self.config.process_priority,
            video_tcp_endpoint: None,
            audio_tcp_endpoint: None,
            stream_endpoints: endpoints.clone(),
            record_path,
            overlay_text: self.config.overlay_text.clone(),
            overlay_text_x: self.config.overlay_text_x,
            overlay_text_y: self.config.overlay_text_y,
            overlay_font_size: self.config.overlay_font_size,
            overlay_image_path: self.config.overlay_image_path.clone(),
            overlay_image_x: self.config.overlay_image_x,
            overlay_image_y: self.config.overlay_image_y,
            vertical_output,
            replay_segment_dir,
        };

        self.audio_controls.reset_counters();
        let has_audio = self.config.desktop_audio_enabled || self.config.mic_audio_enabled;
        if has_audio {
            self.ensure_audio_started();
        }
        self.stream.start_with_video_source(spec, has_audio, live_video, meta)?;
        let label = if force_record_only || endpoints.is_empty() {
            format!("Recording started ({encoder_id})")
        } else {
            format!("Live started ({encoder_id})")
        };
        Ok(label)
    }

    fn save_replay(&mut self) -> Result<String, String> {
        let seg_dir = self
            .stream
            .active_replay_dir()
            .cloned()
            .unwrap_or_else(|| self.replay_segments_dir());
        if !seg_dir.is_dir() {
            return Err("Replay segment folder does not exist yet".to_string());
        }
        if self.replay_in_flight.swap(true, Ordering::AcqRel) {
            return Err("Replay export already in progress".to_string());
        }
        let running = self.stream.is_running();
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let out_path = self.recordings_dir().join(format!("livora_replay_{millis}.mp4"));
        let flag = Arc::clone(&self.replay_in_flight);
        std::thread::Builder::new()
            .name("livora-engine-replay".to_string())
            .spawn(move || {
                match save_replay_from_segments(&seg_dir, &out_path, running) {
                    Ok(saved) => info!("[PASS] Replay saved: {}", saved.display()),
                    Err(e) => warn!("[WARN] Replay save failed: {e}"),
                }
                flag.store(false, Ordering::Release);
            })
            .map_err(|e| {
                self.replay_in_flight.store(false, Ordering::Release);
                format!("Could not spawn replay export: {e}")
            })?;
        Ok("Saving instant replay clip...".to_string())
    }

    fn state_snapshot(&mut self) -> EngineStateSnapshot {
        let stats = self.stream.stats();
        EngineStateSnapshot {
            streaming: stats.is_streaming,
            recording: stats.is_recording,
            active_scene_id: self.active_scene_idx.to_string(),
            desktop_muted: self.audio_controls.desktop_muted(),
            mic_muted: self.audio_controls.mic_muted(),
            desktop_gain: self.audio_controls.desktop_gain(),
            mic_gain: self.audio_controls.mic_gain(),
            ffmpeg_pid: stats.ffmpeg_pid,
            active_source: stats.active_source_label,
        }
    }

    fn health_snapshot(&mut self) -> EngineHealthSnapshot {
        let stats = self.stream.stats();
        let sys = sample_system_metrics();
        EngineHealthSnapshot {
            output_fps: stats.fps,
            capture_fps: stats.capture_fps,
            speed: stats.speed_x,
            qp: stats.quantizer,
            dup_frames: stats.dup_frames,
            drop_frames: stats.dropped_frames,
            size_mb: stats.total_size_mb,
            audio_dropped_chunks: stats.audio_dropped_chunks,
            audio_queue_len: stats.audio_queue_len,
            process_ram_mb: sys.process_ram_mb,
            system_cpu_pct: sys.cpu_percent,
        }
    }
}

fn token_file_path() -> PathBuf {
    let mut p = StudioConfig::config_path();
    p.set_file_name("engine.token");
    p
}

fn load_or_create_token() -> String {
    if let Ok(env_tok) = std::env::var("LIVORA_ENGINE_TOKEN") {
        if !env_tok.trim().is_empty() {
            return env_tok.trim().to_string();
        }
    }
    let path = token_file_path();
    if let Ok(existing) = std::fs::read_to_string(&path) {
        let t = existing.trim();
        if t.len() >= 16 {
            return t.to_string();
        }
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id() as u128;
    let stack_addr = (&nanos as *const u128) as usize as u128;
    let seed = nanos ^ (pid << 48) ^ (stack_addr.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let token = format!("{seed:032x}");
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(&path, &token);
    token
}

fn handle_command(
    rt: &Arc<Mutex<EngineRuntime>>,
    shutdown: &Arc<AtomicBool>,
    authed: &mut bool,
    cmd: EngineCommand,
) -> EngineResponse {
    match cmd {
        EngineCommand::Ping => {
            let uptime_ms = rt.lock().started_at.elapsed().as_millis() as u64;
            EngineResponse::Pong {
                engine_version: CURRENT_WINDOWS_VERSION.to_string(),
                uptime_ms,
            }
        }
        EngineCommand::Auth { token } => {
            let ok = constant_time_eq(rt.lock().token.as_slice(), token.as_bytes());
            if ok {
                *authed = true;
                EngineResponse::Ack {
                    message: "Authenticated".to_string(),
                }
            } else {
                EngineResponse::Error {
                    code: "unauthorized".to_string(),
                    message: "Invalid engine session token".to_string(),
                }
            }
        }
        other => {
            if !*authed {
                return EngineResponse::Error {
                    code: "unauthorized".to_string(),
                    message: "Authenticate first with engine session token".to_string(),
                };
            }
            let mut guard = rt.lock();
            match other {
                EngineCommand::GetState => EngineResponse::State(guard.state_snapshot()),
                EngineCommand::GetHealth => EngineResponse::Health(guard.health_snapshot()),
                EngineCommand::ListScenes => EngineResponse::Scenes {
                    active_id: guard.active_scene_idx.to_string(),
                    items: guard.scene_summaries(),
                },
                EngineCommand::SwitchScene { scene_id } => {
                    if let Ok(idx) = scene_id.parse::<usize>() {
                        if let Some(scene) = guard.config.scenes.get(idx).cloned() {
                            guard.active_scene_idx = idx;
                            guard.audio_controls.set_desktop_muted(!scene.show_desktop_audio);
                            guard.audio_controls.set_mic_muted(!scene.show_mic_audio);
                            if guard.stream.is_live_switch_active() {
                                if let Some(target) = guard.resolve_live_target(scene.source_kind) {
                                    guard.stream.switch_live_source(target);
                                }
                            }
                            return EngineResponse::Ack {
                                message: format!("Switched to {}", scene.name),
                            };
                        }
                    }
                    EngineResponse::Error {
                        code: "not_found".to_string(),
                        message: format!("Scene not found: {scene_id}"),
                    }
                }
                EngineCommand::SetMute { bus, muted } => {
                    match bus {
                        AudioBus::Desktop => guard.audio_controls.set_desktop_muted(muted),
                        AudioBus::Mic => guard.audio_controls.set_mic_muted(muted),
                    }
                    EngineResponse::State(guard.state_snapshot())
                }
                EngineCommand::SetGain { bus, gain } => {
                    let clamped = gain.clamp(0.0, 2.0);
                    match bus {
                        AudioBus::Desktop => guard.audio_controls.set_desktop_gain(clamped),
                        AudioBus::Mic => guard.audio_controls.set_mic_gain(clamped),
                    }
                    EngineResponse::State(guard.state_snapshot())
                }
                EngineCommand::GetLogs { since_seq, limit } => {
                    let logs = guard.stream.recent_logs();
                    let cap = limit.clamp(1, 250);
                    let entries: Vec<IpcLogLine> = logs
                        .into_iter()
                        .enumerate()
                        .filter_map(|(i, e)| {
                            let seq = (i + 1) as u64;
                            if seq <= since_seq {
                                return None;
                            }
                            Some(IpcLogLine {
                                seq,
                                time_hms: e.time_hms,
                                level: e.level.tag().to_string(),
                                source: match e.source {
                                    LogSource::App => "app",
                                    LogSource::Ffmpeg => "ffmpeg",
                                }
                                .to_string(),
                                text: e.text,
                            })
                        })
                        .take(cap)
                        .collect();
                    let next_seq = entries.last().map(|e| e.seq).unwrap_or(since_seq);
                    EngineResponse::Logs { next_seq, entries }
                }
                EngineCommand::StartStream => match guard.start_media(false) {
                    Ok(msg) => {
                        guard.stream.log_event(LogLevel::Info, &msg);
                        EngineResponse::Ack { message: msg }
                    }
                    Err(e) => EngineResponse::Error {
                        code: "start_failed".to_string(),
                        message: e,
                    },
                },
                EngineCommand::StartRecord => match guard.start_media(true) {
                    Ok(msg) => {
                        guard.stream.log_event(LogLevel::Info, &msg);
                        EngineResponse::Ack { message: msg }
                    }
                    Err(e) => EngineResponse::Error {
                        code: "record_failed".to_string(),
                        message: e,
                    },
                },
                EngineCommand::SaveReplay => match guard.save_replay() {
                    Ok(msg) => EngineResponse::Ack { message: msg },
                    Err(e) => EngineResponse::Error {
                        code: "replay_failed".to_string(),
                        message: e,
                    },
                },
                EngineCommand::StopStream | EngineCommand::StopRecord => {
                    guard.stream.stop();
                    guard.audio_worker.stop();
                    EngineResponse::State(guard.state_snapshot())
                }
                EngineCommand::Shutdown => {
                    guard.stream.stop();
                    guard.audio_worker.stop();
                    shutdown.store(true, Ordering::Release);
                    EngineResponse::Ack {
                        message: "Engine shutting down cleanly".to_string(),
                    }
                }
                EngineCommand::Ping | EngineCommand::Auth { .. } => unreachable!(),
            }
        }
    }
}

fn serve_client(
    mut stream: TcpStream,
    rt: Arc<Mutex<EngineRuntime>>,
    shutdown: Arc<AtomicBool>,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_nodelay(true);
    let mut authed = false;
    loop {
        if shutdown.load(Ordering::Acquire) {
            break;
        }
        let req: ClientRequest = match read_frame(&mut stream) {
            Ok(r) => r,
            Err(livora_ipc::IpcError::Io(e))
                if e.kind() == ErrorKind::UnexpectedEof
                    || e.kind() == ErrorKind::ConnectionReset
                    || e.kind() == ErrorKind::TimedOut
                    || e.kind() == ErrorKind::WouldBlock =>
            {
                break;
            }
            Err(err) => {
                warn!("[WARN] IPC client error: {err}");
                break;
            }
        };
        let body = handle_command(&rt, &shutdown, &mut authed, req.command);
        let reply = EngineReply {
            id: req.id,
            version: IPC_PROTOCOL_VERSION,
            body,
        };
        if write_frame(&mut stream, &reply).is_err() {
            break;
        }
        if shutdown.load(Ordering::Acquire) {
            break;
        }
    }
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let bind = std::env::args()
        .skip_while(|a| a != "--bind")
        .nth(1)
        .unwrap_or_else(|| DEFAULT_IPC_BIND.to_string());

    let token = load_or_create_token();
    let rt = Arc::new(Mutex::new(EngineRuntime::new(token)));
    let shutdown = Arc::new(AtomicBool::new(false));

    let listener = match TcpListener::bind(&bind) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("[FAIL] Could not bind livora-engine on {bind}: {e}");
            std::process::exit(1);
        }
    };
    let _ = listener.set_nonblocking(true);
    info!(
        "[INFO] livora-engine v{CURRENT_WINDOWS_VERSION} listening on {bind} (token file: {})",
        token_file_path().display()
    );

    while !shutdown.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((stream, _peer)) => {
                let rt_c = Arc::clone(&rt);
                let sd_c = Arc::clone(&shutdown);
                let _ = std::thread::Builder::new()
                    .name("livora-ipc-client".to_string())
                    .spawn(move || serve_client(stream, rt_c, sd_c));
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => {
                warn!("[WARN] Accept error: {e}");
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
    info!("[INFO] livora-engine stopped cleanly");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_auth_and_updates_audio_controls() {
        let rt = Arc::new(Mutex::new(EngineRuntime::new("test_token_0123456789".to_string())));
        let shutdown = Arc::new(AtomicBool::new(false));
        let mut authed = false;

        let unauth = handle_command(&rt, &shutdown, &mut authed, EngineCommand::GetState);
        assert!(matches!(unauth, EngineResponse::Error { code, .. } if code == "unauthorized"));

        let pong = handle_command(&rt, &shutdown, &mut authed, EngineCommand::Ping);
        assert!(matches!(pong, EngineResponse::Pong { .. }));

        let ok = handle_command(
            &rt,
            &shutdown,
            &mut authed,
            EngineCommand::Auth {
                token: "test_token_0123456789".to_string(),
            },
        );
        assert!(matches!(ok, EngineResponse::Ack { .. }));
        assert!(authed);

        let state = handle_command(
            &rt,
            &shutdown,
            &mut authed,
            EngineCommand::SetGain {
                bus: AudioBus::Mic,
                gain: 3.5,
            },
        );
        match state {
            EngineResponse::State(s) => assert!((s.mic_gain - 2.0).abs() < 1e-6),
            other => panic!("unexpected response: {other:?}"),
        }

        let muted = handle_command(
            &rt,
            &shutdown,
            &mut authed,
            EngineCommand::SetMute {
                bus: AudioBus::Desktop,
                muted: true,
            },
        );
        match muted {
            EngineResponse::State(s) => assert!(s.desktop_muted),
            other => panic!("unexpected response: {other:?}"),
        }

        let health = handle_command(&rt, &shutdown, &mut authed, EngineCommand::GetHealth);
        assert!(matches!(health, EngineResponse::Health(_)));

        let bye = handle_command(&rt, &shutdown, &mut authed, EngineCommand::Shutdown);
        assert!(matches!(bye, EngineResponse::Ack { .. }));
        assert!(shutdown.load(Ordering::Acquire));
    }
}
