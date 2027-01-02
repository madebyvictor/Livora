//! Headless `livora-engine` micro-service daemon (v0.2.0 foundation).
//!
//! Owns capture/encode/telemetry state independently of the desktop GUI so
//! thin clients (`livora-desktop`, Game Mode HUD, Android Touch Deck, CLI)
//! can attach, detach, or restart without interrupting a live broadcast.
//!
//! Binds loopback only by default (`127.0.0.1:19874`) and requires a
//! session token (`Auth`) before executing any command other than `Ping`.

use livora_capture::{
    sample_system_metrics, LogSource, PcStreamEngine, StudioConfig, CURRENT_WINDOWS_VERSION,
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
use std::sync::Arc;
use std::time::{Duration, Instant};
use tracing::{info, warn};

struct EngineRuntime {
    started_at: Instant,
    token: Vec<u8>,
    config: StudioConfig,
    active_scene_id: String,
    desktop_muted: bool,
    mic_muted: bool,
    desktop_gain: f32,
    mic_gain: f32,
    stream: PcStreamEngine,
}

impl EngineRuntime {
    fn new(token: String) -> Self {
        let config = StudioConfig::load();
        let active_scene_id = "0".to_string();
        Self {
            started_at: Instant::now(),
            token: token.into_bytes(),
            config,
            active_scene_id,
            desktop_muted: false,
            mic_muted: false,
            desktop_gain: 1.0,
            mic_gain: 1.0,
            stream: PcStreamEngine::new(),
        }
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

    fn state_snapshot(&mut self) -> EngineStateSnapshot {
        let stats = self.stream.stats();
        EngineStateSnapshot {
            streaming: stats.is_streaming,
            recording: stats.is_recording,
            active_scene_id: self.active_scene_id.clone(),
            desktop_muted: self.desktop_muted,
            mic_muted: self.mic_muted,
            desktop_gain: self.desktop_gain,
            mic_gain: self.mic_gain,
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
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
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
                    active_id: guard.active_scene_id.clone(),
                    items: guard.scene_summaries(),
                },
                EngineCommand::SwitchScene { scene_id } => {
                    let valid = scene_id
                        .parse::<usize>()
                        .ok()
                        .map(|i| i < guard.config.scenes.len())
                        .unwrap_or(false);
                    if valid {
                        guard.active_scene_id = scene_id.clone();
                        EngineResponse::Ack {
                            message: format!("Switched active scene to {scene_id}"),
                        }
                    } else {
                        EngineResponse::Error {
                            code: "not_found".to_string(),
                            message: format!("Scene not found: {scene_id}"),
                        }
                    }
                }
                EngineCommand::SetMute { bus, muted } => {
                    match bus {
                        AudioBus::Desktop => guard.desktop_muted = muted,
                        AudioBus::Mic => guard.mic_muted = muted,
                    }
                    EngineResponse::State(guard.state_snapshot())
                }
                EngineCommand::SetGain { bus, gain } => {
                    let clamped = gain.clamp(0.0, 2.0);
                    match bus {
                        AudioBus::Desktop => guard.desktop_gain = clamped,
                        AudioBus::Mic => guard.mic_gain = clamped,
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
                EngineCommand::StopStream | EngineCommand::StopRecord => {
                    guard.stream.stop();
                    EngineResponse::State(guard.state_snapshot())
                }
                EngineCommand::StartStream
                | EngineCommand::StartRecord
                | EngineCommand::SaveReplay => EngineResponse::Error {
                    code: "not_wired_yet".to_string(),
                    message: "Media worker handoff from livora-desktop lands in the next v0.2.0 slice"
                        .to_string(),
                },
                EngineCommand::Shutdown => {
                    guard.stream.stop();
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
    fn enforces_auth_and_updates_audio_state() {
        let rt = Arc::new(Mutex::new(EngineRuntime::new("test_token_0123456789".to_string())));
        let shutdown = Arc::new(AtomicBool::new(false));
        let mut authed = false;

        let unauth = handle_command(&rt, &shutdown, &mut authed, EngineCommand::GetState);
        assert!(matches!(unauth, EngineResponse::Error { code, .. } if code == "unauthorized"));

        let pong = handle_command(&rt, &shutdown, &mut authed, EngineCommand::Ping);
        assert!(matches!(pong, EngineResponse::Pong { .. }));

        let bad = handle_command(
            &rt,
            &shutdown,
            &mut authed,
            EngineCommand::Auth {
                token: "wrong".to_string(),
            },
        );
        assert!(matches!(bad, EngineResponse::Error { code, .. } if code == "unauthorized"));
        assert!(!authed);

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

        let health = handle_command(&rt, &shutdown, &mut authed, EngineCommand::GetHealth);
        assert!(matches!(health, EngineResponse::Health(_)));

        let bye = handle_command(&rt, &shutdown, &mut authed, EngineCommand::Shutdown);
        assert!(matches!(bye, EngineResponse::Ack { .. }));
        assert!(shutdown.load(Ordering::Acquire));
    }
}
