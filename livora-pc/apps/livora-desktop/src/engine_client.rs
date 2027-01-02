//! Thin-client IPC bridge connecting `livora-desktop` (Option A native
//! `eframe`/`wgpu` UI) to the headless `livora-engine` micro-service daemon.

use livora_capture::StudioConfig;
use livora_ipc::{
    read_frame, write_frame, ClientRequest, EngineCommand, EngineHealthSnapshot, EngineReply,
    EngineResponse, EngineStateSnapshot, DEFAULT_IPC_BIND, IPC_PROTOCOL_VERSION,
};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

static NEXT_REQ_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Default)]
pub struct EngineSnapshot {
    pub connected: bool,
    pub state: Option<EngineStateSnapshot>,
    pub health: Option<EngineHealthSnapshot>,
    pub last_message: String,
    pub token_hint: String,
}

fn token_path() -> PathBuf {
    let mut p = StudioConfig::config_path();
    p.set_file_name("engine.token");
    p
}

pub fn read_engine_token() -> Option<String> {
    if let Ok(env_t) = std::env::var("LIVORA_ENGINE_TOKEN") {
        if !env_t.trim().is_empty() {
            return Some(env_t.trim().to_string());
        }
    }
    std::fs::read_to_string(token_path())
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn spawn_engine_exe(lan_bind: bool) -> Result<(), String> {
    let current = std::env::current_exe().map_err(|e| format!("exe path error: {e}"))?;
    let exe_name = if cfg!(windows) {
        "livora-engine.exe"
    } else {
        "livora-engine"
    };
    let candidate = current
        .parent()
        .map(|dir| dir.join(exe_name))
        .unwrap_or_else(|| PathBuf::from(exe_name));

    let mut cmd = if candidate.is_file() {
        Command::new(&candidate)
    } else {
        Command::new(exe_name)
    };
    if lan_bind {
        cmd.args(["--bind", "0.0.0.0:19874"]);
    }
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("Could not launch {exe_name}: {e}"))
}

fn send_once(addr: &str, token: Option<&str>, cmd: EngineCommand) -> Result<EngineResponse, String> {
    let parsed = addr
        .parse()
        .map_err(|e| format!("Invalid engine address {addr}: {e}"))?;
    let mut stream = TcpStream::connect_timeout(&parsed, Duration::from_millis(450))
        .map_err(|e| format!("Engine unreachable: {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(1200)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(1200)));
    let _ = stream.set_nodelay(true);

    if let Some(tok) = token {
        let auth_req = ClientRequest {
            id: NEXT_REQ_ID.fetch_add(1, Ordering::Relaxed),
            version: IPC_PROTOCOL_VERSION,
            command: EngineCommand::Auth {
                token: tok.to_string(),
            },
        };
        write_frame(&mut stream, &auth_req).map_err(|e| format!("Auth write error: {e}"))?;
        let auth_rep: EngineReply =
            read_frame(&mut stream).map_err(|e| format!("Auth read error: {e}"))?;
        if let EngineResponse::Error { message, .. } = auth_rep.body {
            return Err(message);
        }
    }

    let req = ClientRequest {
        id: NEXT_REQ_ID.fetch_add(1, Ordering::Relaxed),
        version: IPC_PROTOCOL_VERSION,
        command: cmd,
    };
    write_frame(&mut stream, &req).map_err(|e| format!("IPC write error: {e}"))?;
    let rep: EngineReply = read_frame(&mut stream).map_err(|e| format!("IPC read error: {e}"))?;
    Ok(rep.body)
}

pub fn poll_engine_snapshot() -> EngineSnapshot {
    let token = read_engine_token();
    let token_hint = token
        .as_deref()
        .map(|t| {
            let tail = t.chars().rev().take(6).collect::<String>().chars().rev().collect::<String>();
            format!("...{tail}")
        })
        .unwrap_or_else(|| "none".to_string());

    let Some(ref tok) = token else {
        return EngineSnapshot {
            connected: false,
            state: None,
            health: None,
            last_message: "Engine offline".to_string(),
            token_hint,
        };
    };

    let state = match send_once(DEFAULT_IPC_BIND, Some(tok), EngineCommand::GetState) {
        Ok(EngineResponse::State(s)) => s,
        Ok(EngineResponse::Error { message, .. }) => {
            return EngineSnapshot {
                connected: false,
                state: None,
                health: None,
                last_message: message,
                token_hint,
            };
        }
        Err(e) => {
            return EngineSnapshot {
                connected: false,
                state: None,
                health: None,
                last_message: e,
                token_hint,
            };
        }
        _ => {
            return EngineSnapshot {
                connected: false,
                state: None,
                health: None,
                last_message: "Unexpected engine reply".to_string(),
                token_hint,
            };
        }
    };

    let health = match send_once(DEFAULT_IPC_BIND, Some(tok), EngineCommand::GetHealth) {
        Ok(EngineResponse::Health(h)) => Some(h),
        _ => None,
    };

    EngineSnapshot {
        connected: true,
        state: Some(state),
        health,
        last_message: "Connected".to_string(),
        token_hint,
    }
}

pub fn send_engine_command(cmd: EngineCommand) -> Result<String, String> {
    let token = read_engine_token().ok_or_else(|| "Engine token missing — launch engine first".to_string())?;
    match send_once(DEFAULT_IPC_BIND, Some(&token), cmd)? {
        EngineResponse::Ack { message } => Ok(message),
        EngineResponse::Error { message, .. } => Err(message),
        EngineResponse::State(s) => Ok(if s.streaming {
            "Engine live".to_string()
        } else if s.recording {
            "Engine recording".to_string()
        } else {
            "Engine idle".to_string()
        }),
        EngineResponse::Pong { engine_version, .. } => Ok(format!("Engine v{engine_version}")),
        _ => Ok("OK".to_string()),
    }
}
