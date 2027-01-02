//! Persistent PC Studio configuration with Windows DPAPI-encrypted stream keys
//! and unlocked no-limit video/encoder/audio/layout tuning.

use crate::win32_sys::{dpapi_protect, dpapi_unprotect};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum PlatformId {
    YouTube,
    Kick,
    Twitch,
    Custom,
}

impl PlatformId {
    pub const ALL: [PlatformId; 4] = [
        PlatformId::YouTube,
        PlatformId::Kick,
        PlatformId::Twitch,
        PlatformId::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::YouTube => "YouTube",
            Self::Kick => "Kick",
            Self::Twitch => "Twitch",
            Self::Custom => "Custom",
        }
    }

    pub fn default_url(self) -> &'static str {
        match self {
            Self::YouTube => "rtmps://a.rtmp.youtube.com:443/live2",
            Self::Kick => "",
            Self::Twitch => "rtmps://ingest.global-contribute.live-video.net/app",
            Self::Custom => "",
        }
    }

    pub fn backup_url(self) -> Option<&'static str> {
        match self {
            Self::YouTube => Some("rtmps://b.rtmp.youtube.com:443/live2?backup=1"),
            Self::Twitch => Some("rtmp://live.twitch.tv/app"),
            _ => None,
        }
    }

    pub fn max_bitrate_kbps(self) -> u32 {
        match self {
            Self::YouTube => 51_000,
            Self::Kick => 8_000,
            Self::Twitch => 8_000,
            Self::Custom => 150_000,
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::YouTube => "YouTube Studio -> Go Live -> Stream. Supports H.264, HEVC, and AV1 (up to 51 Mbps).",
            Self::Kick => "Kick assigns a unique RTMPS URL per account (Creator Dashboard -> Settings -> Stream). Recommended max: 8000 kbps.",
            Self::Twitch => "Creator Dashboard -> Settings -> Stream -> Primary Stream Key. Recommended max: 8000 kbps H.264.",
            Self::Custom => "Enter any rtmp://, rtmps://, or srt:// ingest URL and stream key.",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedDestination {
    pub platform: PlatformId,
    pub enabled: bool,
    pub url: String,
    pub encrypted_key_hex: String,
}

impl SavedDestination {
    pub fn empty(platform: PlatformId) -> Self {
        Self {
            platform,
            enabled: false,
            url: platform.default_url().to_string(),
            encrypted_key_hex: String::new(),
        }
    }

    pub fn has_key(&self) -> bool {
        !self.encrypted_key_hex.is_empty() && !self.url.trim().is_empty()
    }

    pub fn set_stream_key(&mut self, plaintext: &str) {
        let trimmed = plaintext.trim();
        if trimmed.is_empty() {
            self.encrypted_key_hex.clear();
            return;
        }
        if let Some(enc) = dpapi_protect(trimmed.as_bytes()) {
            self.encrypted_key_hex = bytes_to_hex(&enc);
        }
    }

    pub fn decrypt_stream_key(&self) -> Option<String> {
        if self.encrypted_key_hex.is_empty() {
            return None;
        }
        let raw = hex_to_bytes(&self.encrypted_key_hex)?;
        let dec = dpapi_unprotect(&raw)?;
        String::from_utf8(dec).ok().filter(|s| !s.is_empty())
    }

    pub fn full_endpoint(&self) -> Option<String> {
        let base = self.url.trim().trim_end_matches('/');
        if base.is_empty() {
            return None;
        }
        if base.starts_with("srt://") {
            return Some(base.to_string());
        }
        let key = self.decrypt_stream_key()?;
        Some(format!("{base}/{}", key.trim_start_matches('/')))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CaptureSourceKind {
    Display,
    Window,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DockPosition {
    Bottom,
    Left,
    Right,
}
impl Default for DockPosition { fn default() -> Self { Self::Bottom } }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PanelId {
    Sources,
    Audio,
    Stream,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RateControl {
    Cbr,
    Vbr,
    Cqp,
}
impl Default for RateControl { fn default() -> Self { Self::Cbr } }
impl RateControl {
    pub const ALL: [RateControl; 3] = [Self::Cbr, Self::Vbr, Self::Cqp];
    pub fn label(self) -> &'static str {
        match self { Self::Cbr => "CBR", Self::Vbr => "VBR", Self::Cqp => "CQP" }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LatencyTune {
    UltraLow,
    Balanced,
    MaxQuality,
}
impl Default for LatencyTune { fn default() -> Self { Self::UltraLow } }
impl LatencyTune {
    pub const ALL: [LatencyTune; 3] = [Self::UltraLow, Self::Balanced, Self::MaxQuality];
    pub fn label(self) -> &'static str {
        match self { Self::UltraLow => "Ultra-Low", Self::Balanced => "Balanced", Self::MaxQuality => "Max Quality" }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EncoderPreset {
    Fastest,
    Fast,
    Balanced,
    Quality,
    MaxQuality,
}
impl Default for EncoderPreset { fn default() -> Self { Self::Balanced } }
impl EncoderPreset {
    pub const ALL: [EncoderPreset; 5] = [Self::Fastest, Self::Fast, Self::Balanced, Self::Quality, Self::MaxQuality];
    pub fn label(self) -> &'static str {
        match self {
            Self::Fastest => "P1 Fastest",
            Self::Fast => "P3 Fast",
            Self::Balanced => "P4 Balanced",
            Self::Quality => "P6 Quality",
            Self::MaxQuality => "P7 Max",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScaleFilter {
    Bilinear,
    Bicubic,
    Lanczos,
}
impl Default for ScaleFilter { fn default() -> Self { Self::Bicubic } }
impl ScaleFilter {
    pub const ALL: [ScaleFilter; 3] = [Self::Bilinear, Self::Bicubic, Self::Lanczos];
    pub fn label(self) -> &'static str {
        match self { Self::Bilinear => "Bilinear (Fast)", Self::Bicubic => "Bicubic", Self::Lanczos => "Lanczos (Sharp)" }
    }
    pub fn ffmpeg_flag(self) -> &'static str {
        match self { Self::Bilinear => "bilinear", Self::Bicubic => "bicubic", Self::Lanczos => "lanczos" }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColorMatrix {
    Bt709,
    Bt601,
}
impl Default for ColorMatrix { fn default() -> Self { Self::Bt709 } }
impl ColorMatrix {
    pub fn label(self) -> &'static str {
        match self { Self::Bt709 => "BT.709 (HD/4K)", Self::Bt601 => "BT.601" }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColorRange {
    Limited,
    Full,
}
impl Default for ColorRange { fn default() -> Self { Self::Limited } }
impl ColorRange {
    pub fn label(self) -> &'static str {
        match self { Self::Limited => "Limited (TV)", Self::Full => "Full (PC)" }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RecordFormat {
    Mp4,
    Mkv,
    Mov,
}
impl Default for RecordFormat { fn default() -> Self { Self::Mkv } }
impl RecordFormat {
    pub const ALL: [RecordFormat; 3] = [Self::Mkv, Self::Mp4, Self::Mov];
    pub fn ext(self) -> &'static str {
        match self { Self::Mp4 => "mp4", Self::Mkv => "mkv", Self::Mov => "mov" }
    }
    pub fn label(self) -> &'static str {
        match self { Self::Mkv => "MKV (Crash-safe)", Self::Mp4 => "MP4", Self::Mov => "MOV" }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProcessPriority {
    Normal,
    AboveNormal,
    High,
}
impl Default for ProcessPriority { fn default() -> Self { Self::AboveNormal } }
impl ProcessPriority {
    pub const ALL: [ProcessPriority; 3] = [Self::Normal, Self::AboveNormal, Self::High];
    pub fn label(self) -> &'static str {
        match self { Self::Normal => "Normal", Self::AboveNormal => "Above Normal", Self::High => "High" }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutputResolution {
    pub label: String,
    pub width: u32,
    pub height: u32,
}

impl OutputResolution {
    pub fn presets() -> Vec<Self> {
        vec![
            Self { label: "Native".into(), width: 0, height: 0 },
            Self { label: "1280x720 (720p)".into(), width: 1280, height: 720 },
            Self { label: "1920x1080 (1080p)".into(), width: 1920, height: 1080 },
            Self { label: "2560x1440 (1440p)".into(), width: 2560, height: 1440 },
            Self { label: "3840x2160 (4K)".into(), width: 3840, height: 2160 },
        ]
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StudioScene {
    pub name: String,
    pub source_kind: CaptureSourceKind,
    pub show_desktop_audio: bool,
    pub show_mic_audio: bool,
    pub show_phone_source: bool,
}

fn default_panel_order() -> Vec<PanelId> { vec![PanelId::Sources, PanelId::Audio, PanelId::Stream] }
fn default_dock_height() -> f32 { 220.0 }
fn default_split_a() -> f32 { 0.32 }
fn default_split_b() -> f32 { 0.66 }
fn default_true() -> bool { true }
fn default_one() -> f32 { 1.0 }
fn default_cqp_qp() -> u32 { 20 }
fn default_audio_kbps() -> u32 { 192 }
fn default_preview_fps() -> u32 { 15 }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StudioConfig {
    pub active_scene: String,
    pub scenes: Vec<StudioScene>,
    pub selected_monitor_idx: usize,
    pub selected_window_title: String,
    pub source_kind: CaptureSourceKind,
    pub prefer_dxgi: bool,
    pub encoder_id: String,
    pub output_width: u32,
    pub output_height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub keyframe_secs: u32,
    // Phase 3 No-Limit Quality & Latency tuning
    #[serde(default)]
    pub rate_control: RateControl,
    #[serde(default = "default_cqp_qp")]
    pub cqp_qp: u32,
    #[serde(default)]
    pub latency_tune: LatencyTune,
    #[serde(default)]
    pub encoder_preset: EncoderPreset,
    #[serde(default)]
    pub b_frames: u32,
    #[serde(default)]
    pub scale_filter: ScaleFilter,
    #[serde(default)]
    pub color_matrix: ColorMatrix,
    #[serde(default)]
    pub color_range: ColorRange,
    #[serde(default)]
    pub record_format: RecordFormat,
    #[serde(default)]
    pub recordings_dir: String,
    #[serde(default = "default_audio_kbps")]
    pub audio_bitrate_kbps: u32,
    #[serde(default = "default_preview_fps")]
    pub preview_fps: u32,
    #[serde(default)]
    pub process_priority: ProcessPriority,
    #[serde(default = "default_true")]
    pub capture_cursor: bool,
    // Audio
    pub desktop_audio_enabled: bool,
    pub desktop_gain: f32,
    pub desktop_muted: bool,
    pub mic_audio_enabled: bool,
    pub mic_gain: f32,
    pub mic_muted: bool,
    pub mic_noise_gate_db: f32,
    // Preview & recording
    pub preview_enabled: bool,
    pub record_mp4: bool,
    // Layout state
    #[serde(default = "default_dock_height")]
    pub dock_height: f32,
    #[serde(default = "default_split_a")]
    pub dock_split_a: f32,
    #[serde(default = "default_split_b")]
    pub dock_split_b: f32,
    #[serde(default = "default_true")]
    pub show_scenes_panel: bool,
    #[serde(default = "default_true")]
    pub show_audio_panel: bool,
    #[serde(default = "default_true")]
    pub show_output_panel: bool,
    #[serde(default)]
    pub float_scenes_panel: bool,
    #[serde(default)]
    pub float_audio_panel: bool,
    #[serde(default)]
    pub float_output_panel: bool,
    #[serde(default)]
    pub float_preview: bool,
    #[serde(default)]
    pub dock_position: DockPosition,
    #[serde(default = "default_panel_order")]
    pub panel_order: Vec<PanelId>,
    #[serde(default = "default_one")]
    pub preview_zoom: f32,
    #[serde(default = "default_one")]
    pub ui_scale: f32,
    pub destinations: BTreeMap<PlatformId, SavedDestination>,
}

impl Default for StudioConfig {
    fn default() -> Self {
        let mut destinations = BTreeMap::new();
        for p in PlatformId::ALL {
            destinations.insert(p, SavedDestination::empty(p));
        }
        Self {
            active_scene: "Gameplay".to_string(),
            scenes: vec![
                StudioScene {
                    name: "Gameplay".to_string(),
                    source_kind: CaptureSourceKind::Display,
                    show_desktop_audio: true,
                    show_mic_audio: true,
                    show_phone_source: false,
                },
                StudioScene {
                    name: "Game Window".to_string(),
                    source_kind: CaptureSourceKind::Window,
                    show_desktop_audio: true,
                    show_mic_audio: true,
                    show_phone_source: false,
                },
                StudioScene {
                    name: "Just Chatting".to_string(),
                    source_kind: CaptureSourceKind::Display,
                    show_desktop_audio: false,
                    show_mic_audio: true,
                    show_phone_source: true,
                },
            ],
            selected_monitor_idx: 0,
            selected_window_title: String::new(),
            source_kind: CaptureSourceKind::Display,
            prefer_dxgi: false,
            encoder_id: "auto".to_string(),
            output_width: 1920,
            output_height: 1080,
            fps: 60,
            bitrate_kbps: 8000,
            keyframe_secs: 2,
            rate_control: RateControl::Cbr,
            cqp_qp: default_cqp_qp(),
            latency_tune: LatencyTune::UltraLow,
            encoder_preset: EncoderPreset::Balanced,
            b_frames: 0,
            scale_filter: ScaleFilter::Bicubic,
            color_matrix: ColorMatrix::Bt709,
            color_range: ColorRange::Limited,
            record_format: RecordFormat::Mkv,
            recordings_dir: String::new(),
            audio_bitrate_kbps: 192,
            preview_fps: 15,
            process_priority: ProcessPriority::AboveNormal,
            capture_cursor: true,
            desktop_audio_enabled: true,
            desktop_gain: 1.0,
            desktop_muted: false,
            mic_audio_enabled: true,
            mic_gain: 1.0,
            mic_muted: false,
            mic_noise_gate_db: -48.0,
            preview_enabled: true,
            record_mp4: false,
            dock_height: default_dock_height(),
            dock_split_a: default_split_a(),
            dock_split_b: default_split_b(),
            show_scenes_panel: true,
            show_audio_panel: true,
            show_output_panel: true,
            float_scenes_panel: false,
            float_audio_panel: false,
            float_output_panel: false,
            float_preview: false,
            dock_position: DockPosition::Bottom,
            panel_order: default_panel_order(),
            preview_zoom: 1.0,
            ui_scale: 1.0,
            destinations,
        }
    }
}

impl StudioConfig {
    pub fn config_path() -> PathBuf {
        if let Ok(appdata) = std::env::var("APPDATA") {
            PathBuf::from(appdata).join("Livora").join("studio_config.json")
        } else {
            PathBuf::from("studio_config.json")
        }
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        let Ok(raw) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        let mut cfg: Self = serde_json::from_str(&raw).unwrap_or_default();
        for p in PlatformId::ALL {
            cfg.destinations
                .entry(p)
                .or_insert_with(|| SavedDestination::empty(p));
        }
        if cfg.panel_order.len() != 3 {
            cfg.panel_order = default_panel_order();
        }
        cfg
    }

    pub fn save(&self) {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path, json);
        }
    }
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

fn hex_to_bytes(hex: &str) -> Option<Vec<u8>> {
    if hex.len() % 2 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(hex.len() / 2);
    let bytes = hex.as_bytes();
    for i in (0..bytes.len()).step_by(2) {
        let pair = std::str::from_utf8(&bytes[i..i + 2]).ok()?;
        out.push(u8::from_str_radix(pair, 16).ok()?);
    }
    Some(out)
}
