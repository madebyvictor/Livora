//! Persistent PC Studio configuration with Windows DPAPI-encrypted stream keys.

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

    pub fn max_bitrate_kbps(self) -> u32 {
        match self {
            Self::YouTube => 51_000,
            Self::Kick => 8_000,
            Self::Twitch => 8_000,
            Self::Custom => 50_000,
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::YouTube => "YouTube Studio -> Go Live -> Stream. Recommended: 4500-9000 kbps for 1080p60.",
            Self::Kick => "Kick assigns a unique RTMPS URL per account (Creator Dashboard -> Settings -> Stream). Max 8000 kbps.",
            Self::Twitch => "Creator Dashboard -> Settings -> Stream -> Primary Stream Key. Max 8000 kbps.",
            Self::Custom => "Enter any rtmp://, rtmps://, or srt:// ingest URL and stream key.",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedDestination {
    pub platform: PlatformId,
    pub enabled: bool,
    pub url: String,
    /// Hex-encoded DPAPI ciphertext of the stream key (never plaintext on disk).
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
            Self { label: "1920x1080".into(), width: 1920, height: 1080 },
            Self { label: "1280x720".into(), width: 1280, height: 720 },
            Self { label: "2560x1440".into(), width: 2560, height: 1440 },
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DockPosition {
    Bottom,
    Left,
    Right,
}

impl Default for DockPosition {
    fn default() -> Self {
        Self::Bottom
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PanelId {
    Sources,
    Audio,
    Stream,
}

fn default_panel_order() -> Vec<PanelId> {
    vec![PanelId::Sources, PanelId::Audio, PanelId::Stream]
}

fn default_one() -> f32 {
    1.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StudioConfig {
    pub active_scene: String,
    pub scenes: Vec<StudioScene>,
    pub selected_monitor_idx: usize,
    pub selected_window_title: String,
    pub source_kind: CaptureSourceKind,
    pub prefer_dxgi: bool,
    pub encoder_id: String, // "auto", "h264_nvenc", "h264_amf", "h264_qsv", "libx264"
    pub output_width: u32,  // 0 = native monitor size
    pub output_height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub keyframe_secs: u32,
    pub desktop_audio_enabled: bool,
    pub desktop_gain: f32,
    pub desktop_muted: bool,
    pub mic_audio_enabled: bool,
    pub mic_gain: f32,
    pub mic_muted: bool,
    pub mic_noise_gate_db: f32,
    pub preview_enabled: bool,
    pub record_mp4: bool,
    // Dock / Window layout state (persisted so user's custom layout sticks)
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

fn default_dock_height() -> f32 {
    220.0
}
fn default_split_a() -> f32 {
    0.32
}
fn default_split_b() -> f32 {
    0.66
}
fn default_true() -> bool {
    true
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
            prefer_dxgi: false, // GDI is universally reliable on first launch; user can toggle DXGI
            encoder_id: "auto".to_string(),
            output_width: 1920,
            output_height: 1080,
            fps: 60,
            bitrate_kbps: 6000,
            keyframe_secs: 2,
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
