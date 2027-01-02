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
            Self::YouTube => "rtmps://a.rtmps.youtube.com:443/live2",
            Self::Kick => "",
            Self::Twitch => "rtmps://ingest.global-contribute.live-video.net/app",
            Self::Custom => "",
        }
    }

    pub fn backup_url(self) -> Option<&'static str> {
        match self {
            Self::YouTube => Some("rtmps://b.rtmps.youtube.com:443/live2?backup=1"),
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
        let u = self.url.trim();
        !u.is_empty() && (u.starts_with("srt://") || !self.encrypted_key_hex.is_empty())
    }

    pub fn set_stream_key(&mut self, plaintext: &str) -> bool {
        let trimmed = plaintext.trim();
        if trimmed.is_empty() {
            self.encrypted_key_hex.clear();
            return true;
        }
        if let Some(enc) = dpapi_protect(trimmed.as_bytes()) {
            self.encrypted_key_hex = bytes_to_hex(&enc);
            true
        } else {
            false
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum PanelId {
    Preview,
    Sources,
    Audio,
    Stream,
    Health,
    Settings,
    Presets,
    Scenes,
    Console,
    Stats,
    About,
}

impl PanelId {
    pub const ALL: [PanelId; 11] = [
        Self::Preview,
        Self::Sources,
        Self::Audio,
        Self::Stream,
        Self::Health,
        Self::Settings,
        Self::Presets,
        Self::Scenes,
        Self::Console,
        Self::Stats,
        Self::About,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Preview => "Preview",
            Self::Sources => "Sources",
            Self::Audio => "Audio",
            Self::Stream => "Stream",
            Self::Health => "Stream Health",
            Self::Settings => "Settings",
            Self::Presets => "Quality Presets",
            Self::Scenes => "Scene Manager",
            Self::Console => "Console Log",
            Self::Stats => "Stats & Hardware",
            Self::About => "About Livora",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Preview => "Preview",
            Self::Sources => "Sources",
            Self::Audio => "Audio",
            Self::Stream => "Stream",
            Self::Health => "Health",
            Self::Settings => "Settings",
            Self::Presets => "Presets",
            Self::Scenes => "Scenes",
            Self::Console => "Console",
            Self::Stats => "Stats",
            Self::About => "About",
        }
    }

    pub fn default_window_size(self) -> [f32; 2] {
        match self {
            Self::Preview => [640.0, 380.0],
            Self::Sources => [320.0, 220.0],
            Self::Audio => [320.0, 240.0],
            Self::Stream => [340.0, 220.0],
            Self::Health => [440.0, 480.0],
            Self::Settings => [590.0, 440.0],
            Self::Presets => [460.0, 380.0],
            Self::Scenes => [380.0, 280.0],
            Self::Console => [640.0, 300.0],
            Self::Stats => [360.0, 300.0],
            Self::About => [420.0, 220.0],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PanelPlacement {
    Center,
    Left,
    Right,
    Bottom,
    Float,
    OsWindow,
}

impl PanelPlacement {
    pub const ALL: [PanelPlacement; 6] = [
        Self::Center,
        Self::Left,
        Self::Right,
        Self::Bottom,
        Self::Float,
        Self::OsWindow,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Center => "Center Tab",
            Self::Left => "Left Sidebar",
            Self::Right => "Right Sidebar",
            Self::Bottom => "Bottom Dock",
            Self::Float => "Float Inside",
            Self::OsWindow => "OS Window (Pop Out)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutPreset {
    DefaultStudio,
    ObsSidebars,
    ProTuningDesk,
    MultiMonitor,
    CompactBar,
}

impl LayoutPreset {
    pub const ALL: [LayoutPreset; 5] = [
        Self::DefaultStudio,
        Self::ObsSidebars,
        Self::ProTuningDesk,
        Self::MultiMonitor,
        Self::CompactBar,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::DefaultStudio => "Default Studio",
            Self::ObsSidebars => "OBS Sidebars",
            Self::ProTuningDesk => "Pro Tuning Desk",
            Self::MultiMonitor => "Multi-Monitor (OS Pop Out)",
            Self::CompactBar => "Compact Bar",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedLayoutSnapshot {
    pub placements: BTreeMap<PanelId, PanelPlacement>,
    pub visible: BTreeMap<PanelId, bool>,
    pub order: Vec<PanelId>,
    pub weights: BTreeMap<PanelId, f32>,
    pub active_center_tab: PanelId,
    pub left_dock_width: f32,
    pub right_dock_width: f32,
    pub bottom_dock_height: f32,
    pub preview_zoom: f32,
    pub ui_scale: f32,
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

fn default_panel_order() -> Vec<PanelId> { PanelId::ALL.to_vec() }
fn default_dock_height() -> f32 { 230.0 }
fn default_side_left() -> f32 { 290.0 }
fn default_side_right() -> f32 { 310.0 }
fn default_split_a() -> f32 { 0.32 }
fn default_split_b() -> f32 { 0.66 }
fn default_true() -> bool { true }
fn default_one() -> f32 { 1.0 }
fn default_cqp_qp() -> u32 { 20 }
fn default_audio_kbps() -> u32 { 192 }
fn default_preview_fps() -> u32 { 30 }
fn default_preview_max_width() -> u32 { 1920 }
fn default_center_tab() -> PanelId { PanelId::Preview }
fn default_overlay_xy() -> u32 { 24 }
fn default_overlay_fs() -> u32 { 28 }
fn default_vert_w() -> u32 { 1080 }
fn default_vert_h() -> u32 { 1920 }

fn default_placements() -> BTreeMap<PanelId, PanelPlacement> {
    let mut m = BTreeMap::new();
    m.insert(PanelId::Preview, PanelPlacement::Center);
    m.insert(PanelId::Sources, PanelPlacement::Bottom);
    m.insert(PanelId::Audio, PanelPlacement::Bottom);
    m.insert(PanelId::Stream, PanelPlacement::Bottom);
    m.insert(PanelId::Settings, PanelPlacement::Center);
    m.insert(PanelId::Presets, PanelPlacement::Right);
    m.insert(PanelId::Scenes, PanelPlacement::Left);
    m.insert(PanelId::Console, PanelPlacement::Bottom);
    m.insert(PanelId::Stats, PanelPlacement::Right);
    m.insert(PanelId::Health, PanelPlacement::Right);
    m.insert(PanelId::About, PanelPlacement::Float);
    m
}

fn default_visibility() -> BTreeMap<PanelId, bool> {
    let mut m = BTreeMap::new();
    for id in PanelId::ALL {
        let vis = matches!(
            id,
            PanelId::Preview | PanelId::Sources | PanelId::Audio | PanelId::Stream
        );
        m.insert(id, vis);
    }
    m
}

fn default_weights() -> BTreeMap<PanelId, f32> {
    let mut m = BTreeMap::new();
    for id in PanelId::ALL {
        m.insert(id, 1.0);
    }
    m
}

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
    #[serde(default = "default_preview_max_width")]
    pub preview_max_width: u32,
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
    #[serde(default)]
    pub selected_output_device: String,
    #[serde(default)]
    pub selected_input_device: String,
    #[serde(default = "default_true")]
    pub mic_high_pass: bool,
    #[serde(default = "default_true")]
    pub auto_reconnect: bool,
    // Sprint 3 Overlays, Dual-Canvas 9:16 Vertical, and 60s Rolling Replay
    #[serde(default)]
    pub overlay_text: String,
    #[serde(default = "default_overlay_xy")]
    pub overlay_text_x: u32,
    #[serde(default = "default_overlay_xy")]
    pub overlay_text_y: u32,
    #[serde(default = "default_overlay_fs")]
    pub overlay_font_size: u32,
    #[serde(default)]
    pub overlay_image_path: String,
    #[serde(default = "default_overlay_xy")]
    pub overlay_image_x: u32,
    #[serde(default = "default_overlay_xy")]
    pub overlay_image_y: u32,
    #[serde(default)]
    pub vertical_canvas_enabled: bool,
    #[serde(default = "default_vert_w")]
    pub vertical_width: u32,
    #[serde(default = "default_vert_h")]
    pub vertical_height: u32,
    #[serde(default)]
    pub replay_buffer_enabled: bool,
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
    #[serde(default = "default_placements")]
    pub panel_placements: BTreeMap<PanelId, PanelPlacement>,
    #[serde(default = "default_visibility")]
    pub panel_visible: BTreeMap<PanelId, bool>,
    #[serde(default = "default_weights")]
    pub panel_weights: BTreeMap<PanelId, f32>,
    #[serde(default = "default_center_tab")]
    pub active_center_tab: PanelId,
    #[serde(default = "default_side_left")]
    pub left_dock_width: f32,
    #[serde(default = "default_side_right")]
    pub right_dock_width: f32,
    #[serde(default = "default_dock_height")]
    pub bottom_dock_height: f32,
    #[serde(default)]
    pub saved_custom_layout: Option<SavedLayoutSnapshot>,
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
            prefer_dxgi: true,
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
            preview_fps: default_preview_fps(),
            preview_max_width: default_preview_max_width(),
            process_priority: ProcessPriority::AboveNormal,
            capture_cursor: true,
            desktop_audio_enabled: true,
            desktop_gain: 1.0,
            desktop_muted: false,
            mic_audio_enabled: true,
            mic_gain: 1.0,
            mic_muted: false,
            mic_noise_gate_db: -48.0,
            selected_output_device: String::new(),
            selected_input_device: String::new(),
            mic_high_pass: true,
            auto_reconnect: true,
            overlay_text: String::new(),
            overlay_text_x: default_overlay_xy(),
            overlay_text_y: default_overlay_xy(),
            overlay_font_size: default_overlay_fs(),
            overlay_image_path: String::new(),
            overlay_image_x: default_overlay_xy(),
            overlay_image_y: default_overlay_xy(),
            vertical_canvas_enabled: false,
            vertical_width: default_vert_w(),
            vertical_height: default_vert_h(),
            replay_buffer_enabled: false,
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
            panel_placements: default_placements(),
            panel_visible: default_visibility(),
            panel_weights: default_weights(),
            active_center_tab: default_center_tab(),
            left_dock_width: default_side_left(),
            right_dock_width: default_side_right(),
            bottom_dock_height: default_dock_height(),
            saved_custom_layout: None,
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
        let Ok(raw) = std::fs::read_to_string(&path) else {
            return Self::default();
        };
        let mut cfg: Self = match serde_json::from_str(&raw) {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!("[WARN] Corrupt studio_config.json ({e}); backing up before reset");
                let bak = path.with_extension("json.bak");
                let _ = std::fs::copy(&path, bak);
                Self::default()
            }
        };
        for p in PlatformId::ALL {
            cfg.destinations
                .entry(p)
                .or_insert_with(|| SavedDestination::empty(p));
        }
        // Auto-migrate legacy YouTube RTMPS hostnames missing the 's' (fails strict TLS SAN checks in FFmpeg gnutls).
        for p in [PlatformId::YouTube, PlatformId::Custom] {
            if let Some(dest) = cfg.destinations.get_mut(&p) {
                let low = dest.url.to_ascii_lowercase();
                if low.starts_with("rtmps://a.rtmp.youtube.com") {
                    dest.url = format!("rtmps://a.rtmps.youtube.com{}", &dest.url["rtmps://a.rtmp.youtube.com".len()..]);
                } else if low.starts_with("rtmps://b.rtmp.youtube.com") {
                    dest.url = format!("rtmps://b.rtmps.youtube.com{}", &dest.url["rtmps://b.rtmp.youtube.com".len()..]);
                }
            }
        }
        // Always dedup and backfill panel_order (handles corrupted duplicate lists or new panels like Health).
        {
            let mut order = Vec::with_capacity(PanelId::ALL.len());
            for id in cfg.panel_order {
                if !order.contains(&id) {
                    order.push(id);
                }
            }
            for id in PanelId::ALL {
                if !order.contains(&id) {
                    order.push(id);
                }
            }
            cfg.panel_order = order;
        }
        let def_p = default_placements();
        for id in PanelId::ALL {
            cfg.panel_placements
                .entry(id)
                .or_insert_with(|| *def_p.get(&id).unwrap_or(&PanelPlacement::Bottom));
            cfg.panel_visible.entry(id).or_insert(matches!(
                id,
                PanelId::Preview | PanelId::Sources | PanelId::Audio | PanelId::Stream
            ));
            cfg.panel_weights.entry(id).or_insert(1.0);
        }
        // Backfill newly added panels into saved custom layouts too.
        if let Some(ref mut snap) = cfg.saved_custom_layout {
            let mut order = Vec::with_capacity(PanelId::ALL.len());
            for &id in &snap.order {
                if !order.contains(&id) {
                    order.push(id);
                }
            }
            for id in PanelId::ALL {
                if !order.contains(&id) {
                    order.push(id);
                }
                snap.placements
                    .entry(id)
                    .or_insert_with(|| *def_p.get(&id).unwrap_or(&PanelPlacement::Right));
                snap.visible.entry(id).or_insert(false);
                snap.weights.entry(id).or_insert(1.0);
            }
            snap.order = order;
        }
        // Guard loaded numbers/floats against NaN, zero, or out-of-range corruption.
        cfg.fps = cfg.fps.clamp(15, 240);
        cfg.bitrate_kbps = cfg.bitrate_kbps.clamp(1000, 150_000);
        cfg.keyframe_secs = cfg.keyframe_secs.clamp(1, 4);
        cfg.cqp_qp = cfg.cqp_qp.clamp(12, 36);
        cfg.b_frames = cfg.b_frames.min(4);
        cfg.audio_bitrate_kbps = cfg.audio_bitrate_kbps.clamp(96, 320);
        cfg.preview_fps = cfg.preview_fps.clamp(5, 60);
        cfg.left_dock_width = clamp_finite(cfg.left_dock_width, 200.0, 720.0, default_side_left());
        cfg.right_dock_width = clamp_finite(cfg.right_dock_width, 200.0, 720.0, default_side_right());
        cfg.bottom_dock_height = clamp_finite(cfg.bottom_dock_height, 110.0, 620.0, default_dock_height());
        cfg.preview_zoom = clamp_finite(cfg.preview_zoom, 0.4, 1.0, 1.0);
        cfg.ui_scale = clamp_finite(cfg.ui_scale, 0.8, 1.35, 1.0);
        if cfg.preview_max_width != 0 && cfg.preview_max_width < 320 {
            cfg.preview_max_width = default_preview_max_width();
        }
        cfg
    }

    pub fn panel_placement(&self, id: PanelId) -> PanelPlacement {
        self.panel_placements
            .get(&id)
            .copied()
            .unwrap_or_else(|| {
                default_placements()
                    .get(&id)
                    .copied()
                    .unwrap_or(PanelPlacement::Bottom)
            })
    }

    pub fn is_panel_visible(&self, id: PanelId) -> bool {
        *self.panel_visible.get(&id).unwrap_or(&false)
    }

    pub fn set_panel_visible(&mut self, id: PanelId, vis: bool) {
        self.panel_visible.insert(id, vis);
        if id == PanelId::Preview {
            self.preview_enabled = vis;
        }
        if vis && self.panel_placement(id) == PanelPlacement::Center {
            self.active_center_tab = id;
        }
    }

    pub fn set_panel_placement(&mut self, id: PanelId, placement: PanelPlacement) {
        self.panel_placements.insert(id, placement);
        self.panel_visible.insert(id, true);
        if id == PanelId::Preview {
            self.preview_enabled = true;
        }
        if placement == PanelPlacement::Center {
            self.active_center_tab = id;
        }
    }

    pub fn panel_weight(&self, id: PanelId) -> f32 {
        self.panel_weights.get(&id).copied().unwrap_or(1.0).max(0.25)
    }

    pub fn snapshot_layout(&self) -> SavedLayoutSnapshot {
        SavedLayoutSnapshot {
            placements: self.panel_placements.clone(),
            visible: self.panel_visible.clone(),
            order: self.panel_order.clone(),
            weights: self.panel_weights.clone(),
            active_center_tab: self.active_center_tab,
            left_dock_width: self.left_dock_width,
            right_dock_width: self.right_dock_width,
            bottom_dock_height: self.bottom_dock_height,
            preview_zoom: self.preview_zoom,
            ui_scale: self.ui_scale,
        }
    }

    pub fn restore_layout(&mut self, snap: &SavedLayoutSnapshot) {
        self.panel_placements = snap.placements.clone();
        self.panel_visible = snap.visible.clone();
        self.panel_order = snap.order.clone();
        self.panel_weights = snap.weights.clone();
        self.active_center_tab = snap.active_center_tab;
        self.left_dock_width = snap.left_dock_width.clamp(200.0, 720.0);
        self.right_dock_width = snap.right_dock_width.clamp(200.0, 720.0);
        self.bottom_dock_height = snap.bottom_dock_height.clamp(110.0, 620.0);
        self.preview_zoom = snap.preview_zoom.clamp(0.4, 1.0);
        self.ui_scale = snap.ui_scale.clamp(0.8, 1.35);
        self.preview_enabled = self.is_panel_visible(PanelId::Preview);
    }

    pub fn apply_layout_preset(&mut self, preset: LayoutPreset) {
        self.panel_order = default_panel_order();
        self.panel_weights = default_weights();
        self.panel_visible = default_visibility();
        self.preview_enabled = true;
        self.preview_zoom = 1.0;
        self.active_center_tab = PanelId::Preview;

        match preset {
            LayoutPreset::DefaultStudio => {
                self.panel_placements = default_placements();
                self.left_dock_width = 280.0;
                self.right_dock_width = 300.0;
                self.bottom_dock_height = 220.0;
            }
            LayoutPreset::ObsSidebars => {
                self.panel_placements = default_placements();
                self.panel_placements.insert(PanelId::Preview, PanelPlacement::Center);
                self.panel_placements.insert(PanelId::Sources, PanelPlacement::Left);
                self.panel_placements.insert(PanelId::Scenes, PanelPlacement::Left);
                self.panel_placements.insert(PanelId::Audio, PanelPlacement::Right);
                self.panel_placements.insert(PanelId::Stream, PanelPlacement::Right);
                self.panel_placements.insert(PanelId::Console, PanelPlacement::Bottom);
                self.panel_visible.insert(PanelId::Scenes, true);
                self.panel_visible.insert(PanelId::Console, true);
                self.left_dock_width = 280.0;
                self.right_dock_width = 300.0;
                self.bottom_dock_height = 175.0;
            }
            LayoutPreset::ProTuningDesk => {
                self.panel_placements = default_placements();
                self.panel_placements.insert(PanelId::Preview, PanelPlacement::Center);
                self.panel_placements.insert(PanelId::Settings, PanelPlacement::Center);
                self.panel_placements.insert(PanelId::Presets, PanelPlacement::Center);
                self.panel_placements.insert(PanelId::Stats, PanelPlacement::Right);
                self.panel_placements.insert(PanelId::Console, PanelPlacement::Right);
                self.panel_placements.insert(PanelId::Sources, PanelPlacement::Bottom);
                self.panel_placements.insert(PanelId::Audio, PanelPlacement::Bottom);
                self.panel_placements.insert(PanelId::Stream, PanelPlacement::Bottom);
                self.panel_visible.insert(PanelId::Settings, true);
                self.panel_visible.insert(PanelId::Presets, true);
                self.panel_visible.insert(PanelId::Stats, true);
                self.panel_visible.insert(PanelId::Console, true);
                self.active_center_tab = PanelId::Settings;
                self.right_dock_width = 340.0;
                self.bottom_dock_height = 200.0;
            }
            LayoutPreset::MultiMonitor => {
                self.panel_placements = default_placements();
                self.panel_placements.insert(PanelId::Preview, PanelPlacement::Center);
                self.panel_placements.insert(PanelId::Sources, PanelPlacement::Bottom);
                self.panel_placements.insert(PanelId::Audio, PanelPlacement::Bottom);
                self.panel_placements.insert(PanelId::Stream, PanelPlacement::Bottom);
                self.panel_placements.insert(PanelId::Settings, PanelPlacement::OsWindow);
                self.panel_placements.insert(PanelId::Presets, PanelPlacement::OsWindow);
                self.panel_placements.insert(PanelId::Stats, PanelPlacement::OsWindow);
                self.panel_visible.insert(PanelId::Settings, true);
                self.panel_visible.insert(PanelId::Presets, true);
                self.panel_visible.insert(PanelId::Stats, true);
                self.bottom_dock_height = 210.0;
            }
            LayoutPreset::CompactBar => {
                self.panel_placements = default_placements();
                self.panel_placements.insert(PanelId::Preview, PanelPlacement::OsWindow);
                self.panel_placements.insert(PanelId::Sources, PanelPlacement::Bottom);
                self.panel_placements.insert(PanelId::Audio, PanelPlacement::Bottom);
                self.panel_placements.insert(PanelId::Stream, PanelPlacement::Bottom);
                self.panel_visible.insert(PanelId::Preview, false);
                self.preview_enabled = false;
                self.active_center_tab = PanelId::Settings;
                self.bottom_dock_height = 240.0;
            }
        }
    }

    pub fn save(&self) {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            if let Err(e) = std::fs::create_dir_all(parent) {
                tracing::warn!("[WARN] Failed creating config dir: {e}");
                return;
            }
        }
        let Ok(json) = serde_json::to_string_pretty(self) else {
            tracing::warn!("[WARN] Failed serializing studio_config.json");
            return;
        };
        let pid = std::process::id();
        let tmp = path.with_extension(format!("json.{pid}.tmp"));
        let write_ok = (|| -> std::io::Result<()> {
            use std::io::Write;
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(json.as_bytes())?;
            f.sync_all()
        })();
        if let Err(e) = write_ok {
            tracing::warn!("[WARN] Failed writing temp config: {e}");
            let _ = std::fs::remove_file(&tmp);
            return;
        }
        let mut renamed = false;
        for _ in 0..4 {
            if std::fs::rename(&tmp, &path).is_ok() {
                renamed = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        if !renamed {
            tracing::warn!("[WARN] Atomic rename of studio_config.json failed; keeping prior config intact");
            let _ = std::fs::remove_file(&tmp);
        }
    }
}

#[inline]
fn clamp_finite(v: f32, min: f32, max: f32, fallback: f32) -> f32 {
    if v.is_finite() { v.clamp(min, max) } else { fallback }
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
