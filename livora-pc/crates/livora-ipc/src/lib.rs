//! Versioned local IPC protocol (`livora-ipc`) connecting headless
//! `livora-engine` micro-service with thin UI clients (`livora-desktop`,
//! Game Mode HUD, Android Touch Deck, CLI).
//!
//! Wire format: 4-byte big-endian payload length (capped at 1 MiB) + UTF-8 JSON.

use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};
use thiserror::Error;

pub const IPC_PROTOCOL_VERSION: u32 = 1;
pub const DEFAULT_IPC_BIND: &str = "127.0.0.1:19874";
pub const MAX_IPC_FRAME_BYTES: usize = 1024 * 1024; // 1 MiB cap

#[derive(Debug, Error)]
pub enum IpcError {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Frame exceeds max allowed size ({0} bytes)")]
    FrameTooLarge(usize),
}

/// Constant-time byte comparison to prevent timing side channels on session tokens.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioBus {
    Desktop,
    Mic,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClientRequest {
    pub id: u64,
    pub version: u32,
    #[serde(flatten)]
    pub command: EngineCommand,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", content = "payload", rename_all = "snake_case")]
pub enum EngineCommand {
    Auth { token: String },
    Ping,
    GetState,
    GetHealth,
    ListScenes,
    SwitchScene { scene_id: String },
    StartStream,
    StopStream,
    StartRecord,
    StopRecord,
    SaveReplay,
    SetMute { bus: AudioBus, muted: bool },
    SetGain { bus: AudioBus, gain: f32 },
    GetLogs { since_seq: u64, limit: usize },
    Shutdown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineReply {
    pub id: u64,
    pub version: u32,
    #[serde(flatten)]
    pub body: EngineResponse,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", content = "data", rename_all = "snake_case")]
pub enum EngineResponse {
    Ack { message: String },
    Error { code: String, message: String },
    Pong { engine_version: String, uptime_ms: u64 },
    State(EngineStateSnapshot),
    Health(EngineHealthSnapshot),
    Scenes { active_id: String, items: Vec<SceneSummary> },
    Logs { next_seq: u64, entries: Vec<IpcLogLine> },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EngineStateSnapshot {
    pub streaming: bool,
    pub recording: bool,
    pub active_scene_id: String,
    pub desktop_muted: bool,
    pub mic_muted: bool,
    pub desktop_gain: f32,
    pub mic_gain: f32,
    pub ffmpeg_pid: Option<u32>,
    pub active_source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EngineHealthSnapshot {
    pub output_fps: f32,
    pub capture_fps: f32,
    pub speed: f32,
    pub qp: f32,
    pub dup_frames: u64,
    pub drop_frames: u64,
    pub size_mb: f32,
    pub audio_dropped_chunks: u64,
    pub audio_queue_len: usize,
    pub process_ram_mb: f32,
    pub system_cpu_pct: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SceneSummary {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IpcLogLine {
    pub seq: u64,
    pub time_hms: String,
    pub level: String,
    pub source: String,
    pub text: String,
}

pub fn write_frame<W: Write, T: Serialize>(writer: &mut W, msg: &T) -> Result<(), IpcError> {
    let payload = serde_json::to_vec(msg)?;
    if payload.len() > MAX_IPC_FRAME_BYTES {
        return Err(IpcError::FrameTooLarge(payload.len()));
    }
    let len = (payload.len() as u32).to_be_bytes();
    writer.write_all(&len)?;
    writer.write_all(&payload)?;
    writer.flush()?;
    Ok(())
}

pub fn read_frame<R: Read, T: for<'de> Deserialize<'de>>(reader: &mut R) -> Result<T, IpcError> {
    let mut len_buf = [0u8; 4];
    reader.read_exact(&mut len_buf)?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len == 0 || len > MAX_IPC_FRAME_BYTES {
        return Err(IpcError::FrameTooLarge(len));
    }
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf)?;
    Ok(serde_json::from_slice(&buf)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn roundtrips_ipc_command_and_reply() {
        let req = ClientRequest {
            id: 42,
            version: IPC_PROTOCOL_VERSION,
            command: EngineCommand::SetGain {
                bus: AudioBus::Desktop,
                gain: 0.85,
            },
        };
        let mut wire = Vec::new();
        write_frame(&mut wire, &req).expect("encode req");
        let mut cur = Cursor::new(wire);
        let decoded: ClientRequest = read_frame(&mut cur).expect("decode req");
        assert_eq!(decoded.id, 42);
        assert_eq!(decoded.version, IPC_PROTOCOL_VERSION);
        match decoded.command {
            EngineCommand::SetGain { bus, gain } => {
                assert_eq!(bus, AudioBus::Desktop);
                assert!((gain - 0.85).abs() < 1e-6);
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let rep = EngineReply {
            id: 42,
            version: IPC_PROTOCOL_VERSION,
            body: EngineResponse::Pong {
                engine_version: "0.2.0".to_string(),
                uptime_ms: 1234,
            },
        };
        let mut rwire = Vec::new();
        write_frame(&mut rwire, &rep).expect("encode reply");
        let rdec: EngineReply = read_frame(&mut Cursor::new(rwire)).expect("decode reply");
        assert_eq!(rdec.id, 42);
    }

    #[test]
    fn rejects_oversized_frame_header() {
        let bad = ((MAX_IPC_FRAME_BYTES as u32) + 1).to_be_bytes();
        let res: Result<ClientRequest, _> = read_frame(&mut Cursor::new(bad));
        assert!(matches!(res, Err(IpcError::FrameTooLarge(_))));
    }

    #[test]
    fn constant_time_compare_works() {
        assert!(constant_time_eq(b"secret123", b"secret123"));
        assert!(!constant_time_eq(b"secret123", b"secret124"));
        assert!(!constant_time_eq(b"short", b"longer"));
    }
}
