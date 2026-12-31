//! LVR1 framed binary wire protocol shared between Android (`TcpLanMuxer`)
//! and Windows (`livora-pc`).
//!
//! Fixed 20-byte big-endian header:
//! - Offset  0..4  : `magic`       = ASCII `LVR1` (0x4C565231)
//! - Offset  4     : `version`     = 1
//! - Offset  5     : `packet_type` = PacketType u8
//! - Offset  6..8  : `flags`       = u16 (video keyframe bit / audio codec tag)
//! - Offset  8..16 : `pts_us`      = u64 monotonic capture timestamp in microseconds
//! - Offset 16..20 : `payload_len` = u32 payload byte count (hard-capped at 16 MiB)

use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const MAGIC: [u8; 4] = *b"LVR1";
pub const PROTOCOL_VERSION: u8 = 1;
pub const HEADER_LEN: usize = 20;
pub const DEFAULT_PORT: u16 = 19870;
pub const MAX_PAYLOAD_LEN: usize = 16 * 1024 * 1024; // 16 MiB hard cap

pub const VIDEO_FLAG_KEYFRAME: u16 = 0x0001;
pub const AUDIO_CODEC_MASK: u16 = 0x0003;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PacketType {
    SessionHello = 0x01,
    SessionAck = 0x02,
    VideoConfig = 0x03,
    VideoFrame = 0x04,
    AudioGame = 0x05,
    AudioMic = 0x06,
    Ping = 0x07,
    Pong = 0x08,
    Control = 0x09,
    Eos = 0x0A,
}

impl TryFrom<u8> for PacketType {
    type Error = ProtocolError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0x01 => Ok(Self::SessionHello),
            0x02 => Ok(Self::SessionAck),
            0x03 => Ok(Self::VideoConfig),
            0x04 => Ok(Self::VideoFrame),
            0x05 => Ok(Self::AudioGame),
            0x06 => Ok(Self::AudioMic),
            0x07 => Ok(Self::Ping),
            0x08 => Ok(Self::Pong),
            0x09 => Ok(Self::Control),
            0x0A => Ok(Self::Eos),
            other => Err(ProtocolError::UnknownPacketType(other)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u16)]
pub enum AudioCodec {
    PcmS16Le = 0,
    AacLc = 1,
    Opus = 2,
}

impl AudioCodec {
    pub fn from_flags(flags: u16) -> Result<Self, ProtocolError> {
        match flags & AUDIO_CODEC_MASK {
            0 => Ok(Self::PcmS16Le),
            1 => Ok(Self::AacLc),
            2 => Ok(Self::Opus),
            other => Err(ProtocolError::UnknownAudioCodec(other)),
        }
    }

    pub fn to_flags(self) -> u16 {
        self as u16
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameHeader {
    pub version: u8,
    pub packet_type: PacketType,
    pub flags: u16,
    pub pts_us: u64,
    pub payload_len: u32,
}

impl FrameHeader {
    pub fn new(packet_type: PacketType, flags: u16, pts_us: u64, payload_len: u32) -> Self {
        Self {
            version: PROTOCOL_VERSION,
            packet_type,
            flags,
            pts_us,
            payload_len,
        }
    }

    pub fn encode(&self) -> [u8; HEADER_LEN] {
        let mut buf = [0u8; HEADER_LEN];
        buf[0..4].copy_from_slice(&MAGIC);
        buf[4] = self.version;
        buf[5] = self.packet_type as u8;
        buf[6..8].copy_from_slice(&self.flags.to_be_bytes());
        buf[8..16].copy_from_slice(&self.pts_us.to_be_bytes());
        buf[16..20].copy_from_slice(&self.payload_len.to_be_bytes());
        buf
    }

    pub fn decode(buf: &[u8; HEADER_LEN]) -> Result<Self, ProtocolError> {
        if buf[0..4] != MAGIC {
            return Err(ProtocolError::InvalidMagic([buf[0], buf[1], buf[2], buf[3]]));
        }
        let version = buf[4];
        if version != PROTOCOL_VERSION {
            return Err(ProtocolError::UnsupportedVersion(version));
        }
        let packet_type = PacketType::try_from(buf[5])?;
        let flags = u16::from_be_bytes([buf[6], buf[7]]);
        let pts_us = u64::from_be_bytes([
            buf[8], buf[9], buf[10], buf[11], buf[12], buf[13], buf[14], buf[15],
        ]);
        let payload_len = u32::from_be_bytes([buf[16], buf[17], buf[18], buf[19]]);
        if payload_len as usize > MAX_PAYLOAD_LEN {
            return Err(ProtocolError::PayloadTooLarge(payload_len));
        }
        Ok(Self {
            version,
            packet_type,
            flags,
            pts_us,
            payload_len,
        })
    }

    #[inline]
    pub fn is_keyframe(&self) -> bool {
        (self.flags & VIDEO_FLAG_KEYFRAME) != 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packet {
    pub header: FrameHeader,
    pub payload: Vec<u8>,
}

impl Packet {
    pub fn new(packet_type: PacketType, flags: u16, pts_us: u64, payload: Vec<u8>) -> Result<Self, ProtocolError> {
        if payload.len() > MAX_PAYLOAD_LEN {
            return Err(ProtocolError::PayloadTooLarge(payload.len() as u32));
        }
        let header = FrameHeader::new(packet_type, flags, pts_us, payload.len() as u32);
        Ok(Self { header, payload })
    }

    pub fn json<T: Serialize>(packet_type: PacketType, pts_us: u64, value: &T) -> Result<Self, ProtocolError> {
        let payload = serde_json::to_vec(value)?;
        Self::new(packet_type, 0, pts_us, payload)
    }

    pub fn ping(client_mono_us: u64) -> Self {
        Self {
            header: FrameHeader::new(PacketType::Ping, 0, client_mono_us, 8),
            payload: client_mono_us.to_be_bytes().to_vec(),
        }
    }

    pub fn pong(echo_mono_us: u64) -> Self {
        Self {
            header: FrameHeader::new(PacketType::Pong, 0, echo_mono_us, 8),
            payload: echo_mono_us.to_be_bytes().to_vec(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AudioTrackDescriptor {
    pub enabled: bool,
    pub codec: AudioCodec,
    pub sample_rate: u32,
    pub channels: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CameraCapabilities {
    pub has_front: bool,
    pub has_back: bool,
    pub active_facing: String, // "front" or "back"
    pub min_zoom: f32,
    pub max_zoom: f32,
    pub ev_min: i32,
    pub ev_max: i32,
    pub has_torch: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionHello {
    pub device_model: String,
    pub android_sdk: u32,
    pub app_version: String,
    pub transport_mode: String, // "usb" or "lan"
    pub capture_mode: String,   // "screen" or "camera"
    pub video_mime: String,     // "video/avc" or "video/hevc"
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub game_audio: AudioTrackDescriptor,
    pub mic_audio: AudioTrackDescriptor,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera_capabilities: Option<CameraCapabilities>,
    /// Optional color matrix tag reported by encoder ("bt709", "bt601", "bt2020").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_standard: Option<String>,
    /// Optional color range tag reported by encoder ("limited", "full").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_range: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionAck {
    pub accepted: bool,
    pub receiver_version: String,
    pub decoder_backend: String,
    pub supports_keyframe_request: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum ControlMessage {
    RequestKeyframe,
    SetBitrate { bps: u32 },
    SetCameraFacing { facing: String },
    SetCameraZoom { zoom_ratio: f32 },
    SetExposureComp { ev_steps: i32 },
    SetTorch { enabled: bool },
    TriggerAutofocus,
    SetCaptureMode { mode: String },
}

#[derive(Debug, Error)]
pub enum ProtocolError {
    #[error("invalid frame magic: {0:?}")]
    InvalidMagic([u8; 4]),
    #[error("unsupported protocol version: {0}")]
    UnsupportedVersion(u8),
    #[error("unknown packet type: 0x{0:02x}")]
    UnknownPacketType(u8),
    #[error("unknown audio codec flag: {0}")]
    UnknownAudioCodec(u16),
    #[error("payload length {0} exceeds maximum allowed ({MAX_PAYLOAD_LEN})")]
    PayloadTooLarge(u32),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

pub async fn read_packet<R: AsyncRead + Unpin>(reader: &mut R) -> Result<Packet, ProtocolError> {
    let mut header_buf = [0u8; HEADER_LEN];
    reader.read_exact(&mut header_buf).await?;
    let header = FrameHeader::decode(&header_buf)?;
    let mut payload = vec![0u8; header.payload_len as usize];
    if !payload.is_empty() {
        reader.read_exact(&mut payload).await?;
    }
    Ok(Packet { header, payload })
}

pub async fn write_packet<W: AsyncWrite + Unpin>(writer: &mut W, packet: &Packet) -> Result<(), ProtocolError> {
    let header_bytes = packet.header.encode();
    writer.write_all(&header_bytes).await?;
    if !packet.payload.is_empty() {
        writer.write_all(&packet.payload).await?;
    }
    writer.flush().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn header_roundtrip() {
        let h = FrameHeader::new(PacketType::VideoFrame, VIDEO_FLAG_KEYFRAME, 123_456_789, 4096);
        let bytes = h.encode();
        let decoded = FrameHeader::decode(&bytes).expect("decode should succeed");
        assert_eq!(decoded, h);
        assert!(decoded.is_keyframe());
    }

    #[test]
    fn rejects_bad_magic() {
        let mut bytes = FrameHeader::new(PacketType::Ping, 0, 0, 8).encode();
        bytes[0] = b'X';
        assert!(matches!(FrameHeader::decode(&bytes), Err(ProtocolError::InvalidMagic(_))));
    }

    #[test]
    fn rejects_unsupported_version() {
        let mut bytes = FrameHeader::new(PacketType::Ping, 0, 0, 8).encode();
        bytes[4] = 99;
        assert!(matches!(FrameHeader::decode(&bytes), Err(ProtocolError::UnsupportedVersion(99))));
    }

    #[test]
    fn rejects_oversized_payload() {
        let mut bytes = FrameHeader::new(PacketType::VideoFrame, 0, 0, 0).encode();
        let bad_len = (MAX_PAYLOAD_LEN as u32) + 1;
        bytes[16..20].copy_from_slice(&bad_len.to_be_bytes());
        assert!(matches!(FrameHeader::decode(&bytes), Err(ProtocolError::PayloadTooLarge(_))));
    }

    #[test]
    fn audio_codec_flags_roundtrip() {
        for codec in [AudioCodec::PcmS16Le, AudioCodec::AacLc, AudioCodec::Opus] {
            let f = codec.to_flags();
            assert_eq!(AudioCodec::from_flags(f).unwrap(), codec);
        }
        assert!(matches!(AudioCodec::from_flags(3), Err(ProtocolError::UnknownAudioCodec(3))));
    }

    #[test]
    fn control_message_json_contract() {
        let req = serde_json::to_string(&ControlMessage::RequestKeyframe).unwrap();
        assert_eq!(req, r#"{"cmd":"request_keyframe"}"#);
        let br = serde_json::to_string(&ControlMessage::SetBitrate { bps: 8_000_000 }).unwrap();
        assert_eq!(br, r#"{"cmd":"set_bitrate","bps":8000000}"#);
        assert_eq!(
            serde_json::from_str::<ControlMessage>(&br).unwrap(),
            ControlMessage::SetBitrate { bps: 8_000_000 }
        );
        let zoom = serde_json::to_string(&ControlMessage::SetCameraZoom { zoom_ratio: 2.5 }).unwrap();
        assert_eq!(zoom, r#"{"cmd":"set_camera_zoom","zoom_ratio":2.5}"#);
        let facing = serde_json::to_string(&ControlMessage::SetCameraFacing { facing: "front".to_string() }).unwrap();
        assert_eq!(facing, r#"{"cmd":"set_camera_facing","facing":"front"}"#);
        let af = serde_json::to_string(&ControlMessage::TriggerAutofocus).unwrap();
        assert_eq!(af, r#"{"cmd":"trigger_autofocus"}"#);
    }

    #[tokio::test]
    async fn async_packet_roundtrip_and_hello() {
        let hello = SessionHello {
            device_model: "TestDevice".to_string(),
            android_sdk: 35,
            app_version: "2.0.0".to_string(),
            transport_mode: "usb".to_string(),
            capture_mode: "screen".to_string(),
            video_mime: "video/avc".to_string(),
            width: 1920,
            height: 1080,
            fps: 60,
            game_audio: AudioTrackDescriptor {
                enabled: true,
                codec: AudioCodec::PcmS16Le,
                sample_rate: 48_000,
                channels: 2,
            },
            mic_audio: AudioTrackDescriptor {
                enabled: true,
                codec: AudioCodec::PcmS16Le,
                sample_rate: 48_000,
                channels: 1,
            },
            camera_capabilities: Some(CameraCapabilities {
                has_front: true,
                has_back: true,
                active_facing: "front".to_string(),
                min_zoom: 1.0,
                max_zoom: 4.0,
                ev_min: -6,
                ev_max: 6,
                has_torch: true,
            }),
            color_standard: Some("bt709".to_string()),
            color_range: Some("limited".to_string()),
        };
        let pkt = Packet::json(PacketType::SessionHello, 42, &hello).unwrap();
        let mut wire = Vec::new();
        write_packet(&mut wire, &pkt).await.unwrap();

        let mut cursor = Cursor::new(wire);
        let read_back = read_packet(&mut cursor).await.unwrap();
        assert_eq!(read_back.header.packet_type, PacketType::SessionHello);
        let parsed: SessionHello = serde_json::from_slice(&read_back.payload).unwrap();
        assert_eq!(parsed, hello);
    }

    #[test]
    fn session_hello_legacy_json_defaults_color_fields() {
        let legacy = r#"{
            "device_model": "LegacyPhone",
            "android_sdk": 34,
            "app_version": "2.0.0",
            "transport_mode": "usb",
            "capture_mode": "screen",
            "video_mime": "video/avc",
            "width": 1280,
            "height": 720,
            "fps": 60,
            "game_audio": { "enabled": true, "codec": "pcm_s16_le", "sample_rate": 48000, "channels": 2 },
            "mic_audio": { "enabled": false, "codec": "pcm_s16_le", "sample_rate": 48000, "channels": 1 }
        }"#;
        let parsed: SessionHello = serde_json::from_str(legacy).unwrap();
        assert_eq!(parsed.color_standard, None);
        assert_eq!(parsed.color_range, None);
        assert_eq!(parsed.camera_capabilities, None);
    }

    #[tokio::test]
    async fn fragmented_read_fails_cleanly_on_truncation() {
        let pkt = Packet::new(PacketType::VideoFrame, 0, 10, vec![1, 2, 3, 4, 5]).unwrap();
        let mut wire = Vec::new();
        write_packet(&mut wire, &pkt).await.unwrap();
        wire.truncate(wire.len() - 2);
        let mut cursor = Cursor::new(wire);
        assert!(matches!(read_packet(&mut cursor).await, Err(ProtocolError::Io(_))));
    }
}
