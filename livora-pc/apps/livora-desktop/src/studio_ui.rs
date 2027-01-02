//! Fully customizable, no-limit OLED Obsidian PC Studio dashboard (Phase 3).
//!
//! - Unlocked video quality: 720p / 1080p / 1440p / 4K / Custom, 30..240 fps,
//!   1.5..150 Mbps, CBR / VBR / CQP, P1..P7, Ultra-Low / Balanced / Max Quality,
//!   H.264 / HEVC / AV1 (real probed GPU encoders), Lanczos/Bicubic/Bilinear, BT.709/BT.601,
//!   Limited/Full range, MKV/MP4/MOV, 128..320 kbps AAC, Windows process priority.
//! - Rich draggable/resizable dialog suite: Settings (7 tabs), Quality Presets,
//!   Console Log (redacted), Scene Manager, Stats & Hardware, About.
//! - Zero emojis, zero pulsing dots, zero mock/fake numbers.

use eframe::egui;
use livora_audio::{PcAudioCapture, PcAudioControls};
use livora_capture::{
    capture_region_thumbnail, capture_window_thumbnail, default_pc_recordings_dir,
    enumerate_monitors, enumerate_windows, probe_encoders, sample_system_metrics,
    CaptureSourceKind, ColorMatrix, ColorRange, DockPosition, EncoderPreset, EncoderProbeResult,
    LatencyTune, MonitorInfo, OutputResolution, PanelId, PcStreamEngine, PlatformId, PreviewFrame,
    ProcessPriority, RateControl, RecordFormat, ScaleFilter, StreamJobSpec, StudioConfig,
    StudioScene, SystemMetrics, WindowInfo,
};
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const OBSIDIAN: egui::Color32 = egui::Color32::from_rgb(0, 0, 0);
pub const ONYX: egui::Color32 = egui::Color32::from_rgb(10, 10, 10);
pub const BASALT: egui::Color32 = egui::Color32::from_rgb(20, 20, 20);
pub const BASALT_HOVER: egui::Color32 = egui::Color32::from_rgb(34, 34, 34);
pub const HAIRLINE: egui::Color32 = egui::Color32::from_rgb(38, 38, 38);
pub const STRONG_LINE: egui::Color32 = egui::Color32::from_rgb(92, 90, 86);
pub const MARBLE: egui::Color32 = egui::Color32::from_rgb(245, 243, 238);
pub const STONE: egui::Color32 = egui::Color32::from_rgb(143, 139, 132);

pub fn pill_button(ui: &mut egui::Ui, label: &str, selected: bool) -> egui::Response {
    let (bg, fg, border) = if selected {
        (MARBLE, OBSIDIAN, MARBLE)
    } else {
        (BASALT, MARBLE, HAIRLINE)
    };
    ui.add(
        egui::Button::new(egui::RichText::new(label).color(fg).size(11.5))
            .fill(bg)
            .stroke(egui::Stroke::new(1.0_f32, border))
            .rounding(4.0)
            .min_size(egui::vec2(0.0, 22.0)),
    )
}

pub fn nav_tab(ui: &mut egui::Ui, label: &str, active: bool) -> egui::Response {
    let color = if active { MARBLE } else { STONE };
    let resp = ui.add(
        egui::Button::new(egui::RichText::new(label).color(color).size(12.0))
            .fill(egui::Color32::TRANSPARENT)
            .stroke(egui::Stroke::NONE)
            .min_size(egui::vec2(0.0, 24.0)),
    );
    if active {
        let r = resp.rect;
        ui.painter().line_segment(
            [egui::pos2(r.left() + 4.0, r.bottom() - 1.0), egui::pos2(r.right() - 4.0, r.bottom() - 1.0)],
            egui::Stroke::new(1.5_f32, MARBLE),
        );
    }
    resp
}

fn subtle_btn(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(egui::RichText::new(label).color(STONE).size(10.5))
            .fill(egui::Color32::TRANSPARENT)
            .stroke(egui::Stroke::NONE)
            .min_size(egui::vec2(0.0, 18.0)),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    StreamKeys,
    Video,
    Encoder,
    Audio,
    Recording,
    Layout,
    Hotkeys,
}

struct PreviewTarget {
    active: bool,
    source_kind: CaptureSourceKind,
    monitor: Option<MonitorInfo>,
    hwnd: isize,
    preview_fps: u32,
}

pub struct PcStudioState {
    pub config: StudioConfig,
    pub monitors: Vec<MonitorInfo>,
    pub windows: Vec<WindowInfo>,
    pub probe: EncoderProbeResult,
    pub engine: PcStreamEngine,
    pub audio_controls: Arc<PcAudioControls>,
    pub audio_capture: Option<PcAudioCapture>,
    pub metrics: SystemMetrics,
    last_metrics_tick: Instant,
    pub selected_platform: PlatformId,
    pub draft_url: String,
    pub draft_key: String,
    pub show_key_text: bool,
    pub new_scene_name: String,
    pub new_scene_kind: CaptureSourceKind,
    pub status_message: String,
    pub game_mode: bool,
    // Dialog visibility flags
    pub show_settings: bool,
    pub settings_tab: SettingsTab,
    pub show_stats: bool,
    pub show_presets: bool,
    pub show_console: bool,
    pub show_scenes_mgr: bool,
    pub show_about: bool,
    // Background lightweight preview thread
    preview_target: Arc<Mutex<PreviewTarget>>,
    preview_frame: Arc<Mutex<Option<PreviewFrame>>>,
    preview_stop: Arc<AtomicBool>,
    preview_thread: Option<JoinHandle<()>>,
    preview_tex: Option<egui::TextureHandle>,
}

impl PcStudioState {
    pub fn new() -> Self {
        let mut config = StudioConfig::load();
        if config.panel_order.len() != 3 {
            config.panel_order = vec![PanelId::Sources, PanelId::Audio, PanelId::Stream];
        }
        let monitors = enumerate_monitors();
        let windows = enumerate_windows();
        let probe = probe_encoders();
        let engine = PcStreamEngine::new();
        let audio_controls = Arc::new(PcAudioControls::default());
        audio_controls.set_desktop_gain(config.desktop_gain);
        audio_controls.set_desktop_muted(config.desktop_muted);
        audio_controls.set_mic_gain(config.mic_gain);
        audio_controls.set_mic_muted(config.mic_muted);
        audio_controls.set_noise_gate_db(config.mic_noise_gate_db);

        let audio_capture = Some(Self::build_audio_capture(
            Arc::clone(&audio_controls),
            &config,
            engine.audio_tx_slot(),
        ));

        let selected_platform = PlatformId::YouTube;
        let draft_url = config
            .destinations
            .get(&selected_platform)
            .map(|d| d.url.clone())
            .unwrap_or_else(|| selected_platform.default_url().to_string());

        let init_mon = monitors.get(config.selected_monitor_idx).cloned();
        let preview_target = Arc::new(Mutex::new(PreviewTarget {
            active: config.preview_enabled,
            source_kind: config.source_kind,
            monitor: init_mon,
            hwnd: 0,
            preview_fps: config.preview_fps.clamp(5, 60),
        }));
        let preview_frame: Arc<Mutex<Option<PreviewFrame>>> = Arc::new(Mutex::new(None));
        let preview_stop = Arc::new(AtomicBool::new(false));

        let pt = Arc::clone(&preview_target);
        let pf = Arc::clone(&preview_frame);
        let ps = Arc::clone(&preview_stop);
        let preview_thread = std::thread::Builder::new()
            .name("livora-pc-preview".to_string())
            .spawn(move || {
                while !ps.load(Ordering::Relaxed) {
                    let (active, kind, mon, hwnd, pfps) = {
                        let t = pt.lock();
                        (t.active, t.source_kind, t.monitor.clone(), t.hwnd, t.preview_fps)
                    };
                    if !active {
                        std::thread::sleep(Duration::from_millis(200));
                        continue;
                    }
                    let start = Instant::now();
                    let frame = match kind {
                        CaptureSourceKind::Display => mon.and_then(|m| {
                            capture_region_thumbnail(m.x, m.y, m.width as i32, m.height as i32, 640)
                        }),
                        CaptureSourceKind::Window => capture_window_thumbnail(hwnd, 640),
                    };
                    if let Some(f) = frame {
                        *pf.lock() = Some(f);
                    }
                    let target_ms = (1000 / pfps.clamp(5, 60)) as u64;
                    let elapsed = start.elapsed().as_millis() as u64;
                    if target_ms > elapsed {
                        std::thread::sleep(Duration::from_millis(target_ms - elapsed));
                    }
                }
            })
            .ok();

        let status_message = if !probe.ffmpeg_ready {
            "ffmpeg missing -- install ffmpeg to stream".to_string()
        } else {
            format!("Ready  ·  {}", probe.recommended_id)
        };

        Self {
            config,
            monitors,
            windows,
            probe,
            engine,
            audio_controls,
            audio_capture,
            metrics: sample_system_metrics(),
            last_metrics_tick: Instant::now(),
            selected_platform,
            draft_url,
            draft_key: String::new(),
            show_key_text: false,
            new_scene_name: String::new(),
            new_scene_kind: CaptureSourceKind::Display,
            status_message,
            game_mode: false,
            show_settings: false,
            settings_tab: SettingsTab::StreamKeys,
            show_stats: false,
            show_presets: false,
            show_console: false,
            show_scenes_mgr: false,
            show_about: false,
            preview_target,
            preview_frame,
            preview_stop,
            preview_thread,
            preview_tex: None,
        }
    }

    fn build_audio_capture(
        controls: Arc<PcAudioControls>,
        config: &StudioConfig,
        tx_slot: livora_capture::engine::SharedPcmSender,
    ) -> PcAudioCapture {
        let cap = PcAudioCapture::start(controls, config.desktop_audio_enabled, config.mic_audio_enabled);
        cap.set_sink(Some(Arc::new(move |pcm: &[u8]| {
            if let Some(ref tx) = *tx_slot.lock() {
                let _ = tx.try_send(pcm.to_vec());
            }
        })));
        cap
    }

    pub fn restart_audio(&mut self) {
        self.audio_capture = Some(Self::build_audio_capture(
            Arc::clone(&self.audio_controls),
            &self.config,
            self.engine.audio_tx_slot(),
        ));
    }

    pub fn effective_encoder_id(&self) -> String {
        if self.config.encoder_id == "auto" {
            self.probe.recommended_id.clone()
        } else {
            self.config.encoder_id.clone()
        }
    }

    pub fn active_recordings_dir(&self) -> PathBuf {
        let custom = self.config.recordings_dir.trim();
        if !custom.is_empty() {
            PathBuf::from(custom)
        } else {
            default_pc_recordings_dir()
        }
    }

    pub fn refresh_sources(&mut self) {
        self.monitors = enumerate_monitors();
        self.windows = enumerate_windows();
        self.sync_preview_target();
    }

    fn sync_preview_target(&self) {
        let hwnd = self
            .windows
            .iter()
            .find(|w| w.title == self.config.selected_window_title)
            .map(|w| w.hwnd)
            .unwrap_or(0);
        let mon = self
            .monitors
            .get(self.config.selected_monitor_idx)
            .or_else(|| self.monitors.first())
            .cloned();
        let mut t = self.preview_target.lock();
        t.active = self.config.preview_enabled && !self.game_mode;
        t.source_kind = self.config.source_kind;
        t.monitor = mon;
        t.hwnd = hwnd;
        t.preview_fps = self.config.preview_fps.clamp(5, 60);
    }

    pub fn toggle_game_mode(&mut self) {
        self.game_mode = !self.game_mode;
        self.sync_preview_target();
    }

    pub fn toggle_preview(&mut self) {
        self.config.preview_enabled = !self.config.preview_enabled;
        self.config.save();
        self.sync_preview_target();
    }

    pub fn reset_layout(&mut self) {
        self.config.dock_height = 220.0;
        self.config.dock_split_a = 0.32;
        self.config.dock_split_b = 0.66;
        self.config.dock_position = DockPosition::Bottom;
        self.config.panel_order = vec![PanelId::Sources, PanelId::Audio, PanelId::Stream];
        self.config.show_scenes_panel = true;
        self.config.show_audio_panel = true;
        self.config.show_output_panel = true;
        self.config.float_scenes_panel = false;
        self.config.float_audio_panel = false;
        self.config.float_output_panel = false;
        self.config.float_preview = false;
        self.config.preview_zoom = 1.0;
        self.config.ui_scale = 1.0;
        self.config.save();
    }

    pub fn open_settings(&mut self, tab: SettingsTab) {
        self.settings_tab = tab;
        self.show_settings = true;
    }

    fn is_panel_docked(&self, id: PanelId) -> bool {
        match id {
            PanelId::Sources => self.config.show_scenes_panel && !self.config.float_scenes_panel,
            PanelId::Audio => self.config.show_audio_panel && !self.config.float_audio_panel,
            PanelId::Stream => self.config.show_output_panel && !self.config.float_output_panel,
        }
    }

    fn set_panel_float(&mut self, id: PanelId, floated: bool) {
        match id {
            PanelId::Sources => self.config.float_scenes_panel = floated,
            PanelId::Audio => self.config.float_audio_panel = floated,
            PanelId::Stream => self.config.float_output_panel = floated,
        }
        self.config.save();
    }

    fn set_panel_visible(&mut self, id: PanelId, visible: bool) {
        match id {
            PanelId::Sources => self.config.show_scenes_panel = visible,
            PanelId::Audio => self.config.show_audio_panel = visible,
            PanelId::Stream => self.config.show_output_panel = visible,
        }
        self.config.save();
    }

    fn move_panel(&mut self, id: PanelId, dir: isize) {
        if let Some(pos) = self.config.panel_order.iter().position(|&p| p == id) {
            let next = pos as isize + dir;
            if next >= 0 && (next as usize) < self.config.panel_order.len() {
                self.config.panel_order.swap(pos, next as usize);
                self.config.save();
            }
        }
    }

    pub fn start_stream_or_record(&mut self, force_record_only: bool) {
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
                self.status_message = "Add & enable a stream key in Settings first".to_string();
                self.open_settings(SettingsTab::StreamKeys);
                return;
            }
        }

        let record_path = if force_record_only || self.config.record_mp4 {
            let secs = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            Some(self.active_recordings_dir().join(format!(
                "livora_pc_{secs}.{}",
                self.config.record_format.ext()
            )))
        } else {
            None
        };

        let mon = self
            .monitors
            .get(self.config.selected_monitor_idx)
            .or_else(|| self.monitors.first())
            .cloned();

        if self.config.source_kind == CaptureSourceKind::Window
            && self.config.selected_window_title.trim().is_empty()
        {
            self.status_message = "Select a game window first".to_string();
            return;
        }

        let use_dxgi = self.config.prefer_dxgi
            && self.probe.has_ddagrab
            && self.config.source_kind == CaptureSourceKind::Display;

        let spec = StreamJobSpec {
            source_kind: self.config.source_kind,
            monitor: mon,
            window_title: self.config.selected_window_title.clone(),
            use_dxgi,
            capture_cursor: self.config.capture_cursor,
            encoder_id: self.effective_encoder_id(),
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
            audio_tcp_endpoint: None,
            stream_endpoints: endpoints,
            record_path,
        };

        let has_audio = self.config.desktop_audio_enabled || self.config.mic_audio_enabled;
        match self.engine.start(spec, has_audio) {
            Ok(()) => self.status_message = format!("Live · {}", self.effective_encoder_id()),
            Err(e) => self.status_message = format!("Error: {e}"),
        }
    }

    pub fn stop_stream(&mut self) {
        self.engine.stop();
        self.status_message = "Stopped".to_string();
    }

    pub fn tick_metrics(&mut self) {
        if self.last_metrics_tick.elapsed() >= Duration::from_secs(1) {
            self.metrics = sample_system_metrics();
            self.last_metrics_tick = Instant::now();
        }
    }

    pub fn render(&mut self, ctx: &egui::Context) {
        self.tick_metrics();
        self.sync_preview_target();
        let stats = self.engine.stats();

        if self.config.preview_enabled && !self.game_mode {
            if let Some(frame) = self.preview_frame.lock().take() {
                let img = egui::ColorImage::from_rgba_unmultiplied(
                    [frame.width as usize, frame.height as usize],
                    &frame.rgba,
                );
                if let Some(ref mut tex) = self.preview_tex {
                    tex.set(img, egui::TextureOptions::LINEAR);
                } else {
                    self.preview_tex = Some(ctx.load_texture(
                        "livora_pc_preview",
                        img,
                        egui::TextureOptions::LINEAR,
                    ));
                }
            }
        }

        // Clean Action Bar pinned at bottom
        egui::TopBottomPanel::bottom("livora_action_strip")
            .exact_height(40.0)
            .frame(
                egui::Frame::none()
                    .fill(ONYX)
                    .stroke(egui::Stroke::new(1.0_f32, HAIRLINE))
                    .inner_margin(egui::Margin::symmetric(12.0, 5.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    let main_label = if stats.is_running { "Stop" } else { "Go Live" };
                    if ui
                        .add(
                            egui::Button::new(egui::RichText::new(main_label).color(OBSIDIAN).strong().size(12.0))
                                .fill(MARBLE)
                                .rounding(4.0)
                                .min_size(egui::vec2(88.0, 26.0)),
                        )
                        .clicked()
                    {
                        if stats.is_running { self.stop_stream(); } else { self.start_stream_or_record(false); }
                    }
                    if !stats.is_running && pill_button(ui, "Record", false).clicked() {
                        self.start_stream_or_record(true);
                    }
                    if pill_button(ui, "Presets", self.show_presets).clicked() {
                        self.show_presets = !self.show_presets;
                    }
                    if pill_button(ui, if self.config.preview_enabled { "Hide Preview" } else { "Show Preview" }, false).clicked() {
                        self.toggle_preview();
                    }
                    if self.config.preview_enabled && !self.game_mode {
                        ui.separator();
                        for (z, lbl) in [(0.5_f32, "50%"), (0.75, "75%"), (1.0, "Fit")] {
                            if pill_button(ui, lbl, (self.config.preview_zoom - z).abs() < 0.05).clicked() {
                                self.config.preview_zoom = z;
                                self.config.save();
                            }
                        }
                        if pill_button(ui, if self.config.float_preview { "Dock Preview" } else { "Pop Preview" }, self.config.float_preview).clicked() {
                            self.config.float_preview = !self.config.float_preview;
                            self.config.save();
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let status_line = if stats.is_running {
                            let mm = stats.uptime_secs / 60;
                            let ss = stats.uptime_secs % 60;
                            format!(
                                "{} · {:02}:{:02} · {:.1} fps · {:.0}k · drop {}",
                                stats.last_status, mm, ss, stats.fps, stats.bitrate_kbps, stats.dropped_frames
                            )
                        } else {
                            self.status_message.clone()
                        };
                        ui.label(egui::RichText::new(status_line).color(STONE).size(11.0));
                    });
                });
            });

        // Main Workspace Area with big visible draggable splitters
        let docked_ids: Vec<PanelId> = self.config.panel_order.iter().copied().filter(|&id| self.is_panel_docked(id)).collect();

        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(OBSIDIAN).inner_margin(egui::Margin::same(8.0)))
            .show(ctx, |ui| {
                if self.game_mode {
                    let rect = ui.available_rect_before_wrap();
                    ui.painter().rect_filled(rect, 6.0, OBSIDIAN);
                    ui.painter().rect_stroke(rect, 6.0, egui::Stroke::new(1.0_f32, HAIRLINE));
                    ui.centered_and_justified(|ui| {
                        ui.vertical_centered(|ui| {
                            ui.add_space((rect.height() * 0.36).max(16.0));
                            ui.label(egui::RichText::new("GAME MODE").size(16.0).strong().color(MARBLE));
                            ui.add_space(6.0);
                            ui.label(egui::RichText::new("Preview and panels paused to keep GPU, VRAM, and RAM free for your game.").color(STONE));
                            ui.add_space(12.0);
                            if pill_button(ui, "Exit Game Mode (F9)", true).clicked() { self.toggle_game_mode(); }
                        });
                    });
                    return;
                }

                let full = ui.available_rect_before_wrap();
                let show_docked_preview = !self.config.float_preview && self.config.preview_enabled;

                if !show_docked_preview && !docked_ids.is_empty() {
                    let mut dock_ui = ui.new_child(egui::UiBuilder::new().max_rect(full));
                    self.render_dock_area(&mut dock_ui, &docked_ids, self.config.dock_position != DockPosition::Bottom);
                    return;
                }
                if docked_ids.is_empty() {
                    let mut prev_ui = ui.new_child(egui::UiBuilder::new().max_rect(full));
                    self.render_preview_surface(&mut prev_ui);
                    return;
                }

                let grip = 10.0_f32;
                match self.config.dock_position {
                    DockPosition::Bottom => {
                        let total_h = full.height().max(220.0);
                        let min_dock = 100.0;
                        let max_dock = (total_h - 100.0).max(min_dock);
                        let dock_h = self.config.dock_height.clamp(min_dock, max_dock);
                        let split_y = full.bottom() - dock_h;

                        let preview_rect = egui::Rect::from_min_max(full.left_top(), egui::pos2(full.right(), (split_y - grip * 0.5).max(full.top() + 40.0)));
                        let splitter_rect = egui::Rect::from_min_max(egui::pos2(full.left(), split_y - grip * 0.5), egui::pos2(full.right(), split_y + grip * 0.5));
                        let dock_rect = egui::Rect::from_min_max(egui::pos2(full.left(), split_y + grip * 0.5), full.right_bottom());

                        let resp = ui.interact(splitter_rect, ui.id().with("main_h_split"), egui::Sense::drag());
                        let hot = resp.hovered() || resp.dragged();
                        if hot { ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical); }
                        if resp.dragged() { self.config.dock_height = (dock_h - resp.drag_delta().y).clamp(min_dock, max_dock); }
                        if resp.drag_stopped() { self.config.save(); }

                        ui.painter().line_segment([egui::pos2(full.left(), split_y), egui::pos2(full.right(), split_y)], egui::Stroke::new(1.0, if hot { MARBLE } else { HAIRLINE }));
                        ui.painter().rect_filled(egui::Rect::from_center_size(egui::pos2(full.center().x, split_y), egui::vec2(48.0, 3.0)), 2.0, if hot { MARBLE } else { STRONG_LINE });

                        let mut p_ui = ui.new_child(egui::UiBuilder::new().max_rect(preview_rect));
                        self.render_preview_surface(&mut p_ui);
                        let mut d_ui = ui.new_child(egui::UiBuilder::new().max_rect(dock_rect));
                        self.render_dock_area(&mut d_ui, &docked_ids, false);
                    }
                    DockPosition::Left | DockPosition::Right => {
                        let is_left = self.config.dock_position == DockPosition::Left;
                        let total_w = full.width().max(400.0);
                        let min_dock = 210.0;
                        let max_dock = (total_w - 220.0).max(min_dock);
                        let dock_w = self.config.dock_height.clamp(min_dock, max_dock);
                        let split_x = if is_left { full.left() + dock_w } else { full.right() - dock_w };

                        let (dock_rect, preview_rect) = if is_left {
                            (
                                egui::Rect::from_min_max(full.left_top(), egui::pos2(split_x - grip * 0.5, full.bottom())),
                                egui::Rect::from_min_max(egui::pos2(split_x + grip * 0.5, full.top()), full.right_bottom()),
                            )
                        } else {
                            (
                                egui::Rect::from_min_max(egui::pos2(split_x + grip * 0.5, full.top()), full.right_bottom()),
                                egui::Rect::from_min_max(full.left_top(), egui::pos2(split_x - grip * 0.5, full.bottom())),
                            )
                        };
                        let splitter_rect = egui::Rect::from_min_max(egui::pos2(split_x - grip * 0.5, full.top()), egui::pos2(split_x + grip * 0.5, full.bottom()));

                        let resp = ui.interact(splitter_rect, ui.id().with("main_v_split"), egui::Sense::drag());
                        let hot = resp.hovered() || resp.dragged();
                        if hot { ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal); }
                        if resp.dragged() {
                            let delta = if is_left { resp.drag_delta().x } else { -resp.drag_delta().x };
                            self.config.dock_height = (dock_w + delta).clamp(min_dock, max_dock);
                        }
                        if resp.drag_stopped() { self.config.save(); }

                        ui.painter().line_segment([egui::pos2(split_x, full.top()), egui::pos2(split_x, full.bottom())], egui::Stroke::new(1.0, if hot { MARBLE } else { HAIRLINE }));
                        ui.painter().rect_filled(egui::Rect::from_center_size(egui::pos2(split_x, full.center().y), egui::vec2(3.0, 48.0)), 2.0, if hot { MARBLE } else { STRONG_LINE });

                        let mut d_ui = ui.new_child(egui::UiBuilder::new().max_rect(dock_rect));
                        self.render_dock_area(&mut d_ui, &docked_ids, true);
                        let mut p_ui = ui.new_child(egui::UiBuilder::new().max_rect(preview_rect));
                        self.render_preview_surface(&mut p_ui);
                    }
                }
            });

        // Floating Panels
        if !self.game_mode {
            if self.config.float_preview && self.config.preview_enabled {
                let mut open = self.config.float_preview;
                let mut redock = false;
                egui::Window::new("Preview").open(&mut open).resizable(true).collapsible(true).default_size([480.0, 290.0]).frame(floating_window_frame()).show(ctx, |ui| {
                    if subtle_btn(ui, "Dock Preview").clicked() { redock = true; }
                    ui.separator();
                    let r = ui.available_rect_before_wrap();
                    let mut pui = ui.new_child(egui::UiBuilder::new().max_rect(r));
                    self.render_preview_surface(&mut pui);
                });
                self.config.float_preview = open && !redock;
                if redock { self.config.save(); }
            }

            for id in [PanelId::Sources, PanelId::Audio, PanelId::Stream] {
                let floated = match id {
                    PanelId::Sources => self.config.show_scenes_panel && self.config.float_scenes_panel,
                    PanelId::Audio => self.config.show_audio_panel && self.config.float_audio_panel,
                    PanelId::Stream => self.config.show_output_panel && self.config.float_output_panel,
                };
                if !floated { continue; }
                let (title, def_size) = match id {
                    PanelId::Sources => ("Sources", [300.0, 190.0]),
                    PanelId::Audio => ("Audio", [310.0, 190.0]),
                    PanelId::Stream => ("Stream", [320.0, 180.0]),
                };
                let mut open = true;
                let mut redock = false;
                egui::Window::new(title).open(&mut open).resizable(true).collapsible(true).default_size(def_size).frame(floating_window_frame()).show(ctx, |ui| {
                    if subtle_btn(ui, "Dock back").clicked() { redock = true; }
                    ui.separator();
                    match id {
                        PanelId::Sources => self.render_sources_body(ui),
                        PanelId::Audio => self.render_audio_body(ui),
                        PanelId::Stream => self.render_stream_summary_body(ui),
                    }
                });
                if !open { self.set_panel_visible(id, false); }
                if redock { self.set_panel_float(id, false); }
            }
        }

        // Full Dialog Suite
        if self.show_settings { self.render_settings_dialog(ctx); }
        if self.show_stats { self.render_stats_dialog(ctx, &stats); }
        if self.show_presets { self.render_presets_dialog(ctx); }
        if self.show_console { self.render_console_dialog(ctx); }
        if self.show_scenes_mgr { self.render_scene_manager_dialog(ctx); }
        if self.show_about { self.render_about_dialog(ctx); }
    }

    fn render_preview_surface(&mut self, ui: &mut egui::Ui) {
        let rect = ui.available_rect_before_wrap();
        ui.painter().rect_filled(rect, 6.0, OBSIDIAN);
        ui.painter().rect_stroke(rect, 6.0, egui::Stroke::new(1.0_f32, HAIRLINE));

        if !self.config.preview_enabled {
            ui.centered_and_justified(|ui| { ui.label(egui::RichText::new("Preview paused").color(STONE)); });
            return;
        }
        if let Some(ref tex) = self.preview_tex {
            let zoom = self.config.preview_zoom.clamp(0.4, 1.0);
            let inner = rect.shrink(4.0);
            let max_w = inner.width() * zoom;
            let max_h = inner.height() * zoom;
            let tex_size = tex.size_vec2();
            let src_aspect = tex_size.x / tex_size.y.max(1.0);
            let dst_aspect = max_w / max_h.max(1.0);
            let draw_size = if dst_aspect > src_aspect {
                egui::vec2(max_h * src_aspect, max_h)
            } else {
                egui::vec2(max_w, max_w / src_aspect)
            };
            let draw_rect = egui::Rect::from_center_size(inner.center(), draw_size);
            ui.painter().image(
                tex.id(),
                draw_rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        } else {
            ui.centered_and_justified(|ui| { ui.label(egui::RichText::new("Select a Display or Game Window").color(STONE)); });
        }
    }

    fn render_dock_area(&mut self, ui: &mut egui::Ui, docked_ids: &[PanelId], vertical_stack: bool) {
        let full = ui.available_rect_before_wrap();
        ui.painter().rect_filled(full, 6.0, ONYX);
        ui.painter().rect_stroke(full, 6.0, egui::Stroke::new(1.0_f32, HAIRLINE));
        let inner = full.shrink(8.0);

        if vertical_stack {
            let count = docked_ids.len().max(1) as f32;
            let gap = 10.0;
            let cell_h = (inner.height() - gap * (count - 1.0)) / count;
            for (idx, &id) in docked_ids.iter().enumerate() {
                let top = inner.top() + idx as f32 * (cell_h + gap);
                let rect = egui::Rect::from_min_max(egui::pos2(inner.left(), top), egui::pos2(inner.right(), top + cell_h));
                self.render_single_dock_panel(ui, id, rect, idx, docked_ids.len());
                if idx + 1 < docked_ids.len() {
                    let y = top + cell_h + gap * 0.5;
                    ui.painter().line_segment([egui::pos2(inner.left(), y), egui::pos2(inner.right(), y)], egui::Stroke::new(1.0, HAIRLINE));
                }
            }
            return;
        }

        let total_w = inner.width().max(260.0);
        let grip = 10.0_f32;
        let rects: Vec<(usize, PanelId, egui::Rect)> = if docked_ids.len() == 3 {
            let sa = self.config.dock_split_a.clamp(0.18, 0.48);
            let sb = self.config.dock_split_b.clamp(sa + 0.18, 0.82);
            let x1 = inner.left() + total_w * sa;
            let x2 = inner.left() + total_w * sb;

            for (id_s, x_pos, is_first) in [("dsp1", x1, true), ("dsp2", x2, false)] {
                let sr = egui::Rect::from_min_max(egui::pos2(x_pos - grip * 0.5, inner.top()), egui::pos2(x_pos + grip * 0.5, inner.bottom()));
                let r = ui.interact(sr, ui.id().with(id_s), egui::Sense::drag());
                let hot = r.hovered() || r.dragged();
                if hot { ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal); }
                if r.dragged() {
                    if is_first {
                        self.config.dock_split_a = (sa + r.drag_delta().x / total_w).clamp(0.18, sb - 0.18);
                    } else {
                        self.config.dock_split_b = (sb + r.drag_delta().x / total_w).clamp(sa + 0.18, 0.82);
                    }
                }
                if r.drag_stopped() { self.config.save(); }
                ui.painter().line_segment([egui::pos2(x_pos, inner.top()), egui::pos2(x_pos, inner.bottom())], egui::Stroke::new(1.0, if hot { MARBLE } else { HAIRLINE }));
                ui.painter().rect_filled(egui::Rect::from_center_size(egui::pos2(x_pos, inner.center().y), egui::vec2(2.5, 30.0)), 1.5, if hot { MARBLE } else { STRONG_LINE });
            }

            vec![
                (0, docked_ids[0], egui::Rect::from_min_max(inner.left_top(), egui::pos2(x1 - 8.0, inner.bottom()))),
                (1, docked_ids[1], egui::Rect::from_min_max(egui::pos2(x1 + 8.0, inner.top()), egui::pos2(x2 - 8.0, inner.bottom()))),
                (2, docked_ids[2], egui::Rect::from_min_max(egui::pos2(x2 + 8.0, inner.top()), inner.right_bottom())),
            ]
        } else {
            let n = docked_ids.len() as f32;
            let col_w = (total_w - (n - 1.0) * 16.0) / n;
            docked_ids.iter().enumerate().map(|(i, &id)| {
                let lx = inner.left() + i as f32 * (col_w + 16.0);
                (i, id, egui::Rect::from_min_max(egui::pos2(lx, inner.top()), egui::pos2(lx + col_w, inner.bottom())))
            }).collect()
        };

        for (idx, id, rect) in rects {
            self.render_single_dock_panel(ui, id, rect, idx, docked_ids.len());
        }
    }

    fn render_single_dock_panel(&mut self, ui: &mut egui::Ui, id: PanelId, rect: egui::Rect, idx: usize, total: usize) {
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        let title = match id {
            PanelId::Sources => "SOURCES",
            PanelId::Audio => "AUDIO",
            PanelId::Stream => "STREAM",
        };
        let (mut pop, mut hide, mut move_dir) = (false, false, 0isize);
        child.horizontal(|ui| {
            ui.label(egui::RichText::new(title).small().strong().color(STONE));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if subtle_btn(ui, "×").on_hover_text("Hide").clicked() { hide = true; }
                if subtle_btn(ui, "Pop").on_hover_text("Pop out window").clicked() { pop = true; }
                if idx + 1 < total && subtle_btn(ui, ">").on_hover_text("Move right").clicked() { move_dir = 1; }
                if idx > 0 && subtle_btn(ui, "<").on_hover_text("Move left").clicked() { move_dir = -1; }
            });
        });
        child.add_space(4.0);
        let salt = match id { PanelId::Sources => "ps_s", PanelId::Audio => "pa_s", PanelId::Stream => "po_s" };
        egui::ScrollArea::vertical().id_salt(salt).show(&mut child, |ui| match id {
            PanelId::Sources => self.render_sources_body(ui),
            PanelId::Audio => self.render_audio_body(ui),
            PanelId::Stream => self.render_stream_summary_body(ui),
        });
        if move_dir != 0 { self.move_panel(id, move_dir); }
        if pop { self.set_panel_float(id, true); }
        if hide { self.set_panel_visible(id, false); }
    }

    fn render_sources_body(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            if pill_button(ui, "Display", self.config.source_kind == CaptureSourceKind::Display).clicked() {
                self.config.source_kind = CaptureSourceKind::Display;
                self.config.save();
            }
            if pill_button(ui, "Window", self.config.source_kind == CaptureSourceKind::Window).clicked() {
                self.config.source_kind = CaptureSourceKind::Window;
                self.refresh_sources();
                self.config.save();
            }
            if subtle_btn(ui, "Refresh").clicked() { self.refresh_sources(); }
            if subtle_btn(ui, "Manage").clicked() { self.show_scenes_mgr = true; }
        });
        ui.add_space(5.0);
        match self.config.source_kind {
            CaptureSourceKind::Display => {
                let cur = self.monitors.get(self.config.selected_monitor_idx).map(|m| m.label()).unwrap_or_else(|| "Primary Display".into());
                egui::ComboBox::from_id_salt("mon_pick").selected_text(cur).width((ui.available_width() - 4.0).max(110.0)).show_ui(ui, |ui| {
                    for m in &self.monitors {
                        if ui.selectable_label(self.config.selected_monitor_idx == m.index, m.label()).clicked() {
                            self.config.selected_monitor_idx = m.index;
                            self.config.save();
                        }
                    }
                });
                ui.add_space(4.0);
                if self.probe.has_ddagrab && ui.checkbox(&mut self.config.prefer_dxgi, "DXGI GPU capture").changed() {
                    self.config.save();
                }
            }
            CaptureSourceKind::Window => {
                let cur = if self.config.selected_window_title.is_empty() { "Choose window..." } else { &self.config.selected_window_title };
                egui::ComboBox::from_id_salt("win_pick").selected_text(cur).width((ui.available_width() - 4.0).max(110.0)).show_ui(ui, |ui| {
                    for w in &self.windows {
                        if ui.selectable_label(self.config.selected_window_title == w.title, format!("{} ({}x{})", w.title, w.width, w.height)).clicked() {
                            self.config.selected_window_title = w.title.clone();
                            self.config.save();
                        }
                    }
                });
            }
        }
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            let scenes: Vec<(String, CaptureSourceKind)> = self.config.scenes.iter().map(|s| (s.name.clone(), s.source_kind)).collect();
            for (name, kind) in scenes {
                if pill_button(ui, &name, self.config.active_scene == name).clicked() {
                    self.config.active_scene = name;
                    self.config.source_kind = kind;
                    self.config.save();
                }
            }
        });
    }

    fn render_audio_body(&mut self, ui: &mut egui::Ui) {
        let mut restart = false;

        ui.horizontal(|ui| {
            if ui.checkbox(&mut self.config.desktop_audio_enabled, "Desktop").changed() { restart = true; self.config.save(); }
            if pill_button(ui, if self.config.desktop_muted { "Muted" } else { "Mute" }, self.config.desktop_muted).clicked() {
                self.config.desktop_muted = !self.config.desktop_muted;
                self.audio_controls.set_desktop_muted(self.config.desktop_muted);
                self.config.save();
            }
        });
        if ui.add(egui::Slider::new(&mut self.config.desktop_gain, 0.0..=2.0).custom_formatter(|v, _| format!("{v:.1}x"))).changed() {
            self.audio_controls.set_desktop_gain(self.config.desktop_gain);
            self.config.save();
        }
        ui.add(egui::ProgressBar::new(self.audio_controls.desktop_peak()).desired_height(3.0).fill(MARBLE));
        ui.add_space(4.0);

        ui.horizontal(|ui| {
            if ui.checkbox(&mut self.config.mic_audio_enabled, "Mic").changed() { restart = true; self.config.save(); }
            if pill_button(ui, if self.config.mic_muted { "Muted" } else { "Mute" }, self.config.mic_muted).clicked() {
                self.config.mic_muted = !self.config.mic_muted;
                self.audio_controls.set_mic_muted(self.config.mic_muted);
                self.config.save();
            }
        });
        if ui.add(egui::Slider::new(&mut self.config.mic_gain, 0.0..=2.0).custom_formatter(|v, _| format!("{v:.1}x"))).changed() {
            self.audio_controls.set_mic_gain(self.config.mic_gain);
            self.config.save();
        }
        ui.add(egui::ProgressBar::new(self.audio_controls.mic_peak()).desired_height(3.0).fill(egui::Color32::from_rgb(190, 186, 178)));
        ui.add_space(4.0);

        let gate_txt = if self.audio_controls.is_gate_open() { "open" } else { "closed" };
        if ui.add(egui::Slider::new(&mut self.config.mic_noise_gate_db, -80.0..=-10.0).text(format!("Gate ({gate_txt})"))).changed() {
            self.audio_controls.set_noise_gate_db(self.config.mic_noise_gate_db);
            self.config.save();
        }

        if restart { self.restart_audio(); }
    }

    fn render_stream_summary_body(&mut self, ui: &mut egui::Ui) {
        let mut active_names: Vec<&str> = Vec::new();
        for p in PlatformId::ALL {
            if self.config.destinations.get(&p).is_some_and(|d| d.enabled && d.has_key()) {
                active_names.push(p.label());
            }
        }
        let dest_text = if active_names.is_empty() { "No destination enabled".to_string() } else { active_names.join(" + ") };
        ui.label(egui::RichText::new(dest_text).color(MARBLE).size(12.5).strong());
        let res_str = if self.config.output_width == 0 { "Native".to_string() } else { format!("{}x{}", self.config.output_width, self.config.output_height) };
        let rc_txt = if self.config.rate_control == RateControl::Cqp {
            format!("QP {}", self.config.cqp_qp)
        } else {
            format!("{} {}k", self.config.rate_control.label(), self.config.bitrate_kbps)
        };
        ui.label(
            egui::RichText::new(format!(
                "{} · {} @ {}f · {} · {}",
                self.effective_encoder_id(),
                res_str,
                self.config.fps,
                rc_txt,
                self.config.encoder_preset.label()
            ))
            .small()
            .color(STONE),
        );
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            for p in PlatformId::ALL {
                let saved = self.config.destinations.get(&p).is_some_and(|d| d.has_key());
                let lbl = if saved { format!("{}*", p.label()) } else { p.label().to_string() };
                if pill_button(ui, &lbl, saved && self.config.destinations.get(&p).is_some_and(|d| d.enabled)).clicked() {
                    self.selected_platform = p;
                    self.draft_url = self.config.destinations.get(&p).map(|d| d.url.clone()).unwrap_or_else(|| p.default_url().to_string());
                    self.draft_key.clear();
                    self.open_settings(SettingsTab::StreamKeys);
                }
            }
        });
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if pill_button(ui, "Configure Keys", false).clicked() { self.open_settings(SettingsTab::StreamKeys); }
            if pill_button(ui, "Encoder", false).clicked() { self.open_settings(SettingsTab::Encoder); }
            if ui.checkbox(&mut self.config.record_mp4, format!("Record {}", self.config.record_format.ext().to_uppercase())).changed() {
                self.config.save();
            }
        });
    }

    fn render_full_stream_keys(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            for p in PlatformId::ALL {
                let saved = self.config.destinations.get(&p).is_some_and(|d| d.has_key());
                let label = if saved { format!("{}*", p.label()) } else { p.label().to_string() };
                if pill_button(ui, &label, self.selected_platform == p).clicked() {
                    self.selected_platform = p;
                    self.draft_url = self.config.destinations.get(&p).map(|d| d.url.clone()).unwrap_or_else(|| p.default_url().to_string());
                    self.draft_key.clear();
                }
            }
        });
        ui.add_space(4.0);
        ui.label(egui::RichText::new(self.selected_platform.hint()).small().color(STONE));
        ui.add_space(6.0);

        let mut need_save = false;
        if let Some(dest) = self.config.destinations.get_mut(&self.selected_platform) {
            ui.horizontal(|ui| {
                if ui.checkbox(&mut dest.enabled, "Enable destination").changed() { need_save = true; }
                if dest.has_key() { ui.label(egui::RichText::new("DPAPI encrypted").small().color(MARBLE)); }
            });
            ui.add(egui::TextEdit::singleline(&mut self.draft_url).hint_text("rtmps://...").desired_width((ui.available_width() - 8.0).max(200.0)));
            if let Some(backup) = self.selected_platform.backup_url() {
                if subtle_btn(ui, "Use Backup / Alternate Server").clicked() {
                    self.draft_url = backup.to_string();
                }
            }
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.draft_key).password(!self.show_key_text).hint_text("Paste stream key").desired_width((ui.available_width() - 150.0).max(120.0)));
                if pill_button(ui, if self.show_key_text { "Hide" } else { "Show" }, false).clicked() { self.show_key_text = !self.show_key_text; }
                if pill_button(ui, "Save Key", true).clicked() {
                    dest.url = self.draft_url.trim().to_string();
                    if !self.draft_key.trim().is_empty() {
                        dest.set_stream_key(&self.draft_key);
                        dest.enabled = true;
                    }
                    self.draft_key.clear();
                    need_save = true;
                    self.status_message = format!("Saved {} key (DPAPI)", self.selected_platform.label());
                }
            });
            if dest.has_key() && subtle_btn(ui, "Clear saved key").clicked() {
                dest.encrypted_key_hex.clear();
                dest.enabled = false;
                need_save = true;
            }
        }
        if need_save { self.config.save(); }
    }

    fn render_settings_dialog(&mut self, ctx: &egui::Context) {
        let mut open = self.show_settings;
        egui::Window::new("Settings")
            .open(&mut open)
            .resizable(true)
            .collapsible(false)
            .default_size([560.0, 420.0])
            .frame(floating_window_frame())
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (tab, label) in [
                        (SettingsTab::StreamKeys, "Stream Keys"),
                        (SettingsTab::Video, "Video"),
                        (SettingsTab::Encoder, "Encoder"),
                        (SettingsTab::Audio, "Audio"),
                        (SettingsTab::Recording, "Recording"),
                        (SettingsTab::Layout, "Layout"),
                        (SettingsTab::Hotkeys, "Hotkeys"),
                    ] {
                        if pill_button(ui, label, self.settings_tab == tab).clicked() {
                            self.settings_tab = tab;
                        }
                    }
                });
                ui.add_space(6.0);
                ui.separator();
                ui.add_space(8.0);

                egui::ScrollArea::vertical().show(ui, |ui| match self.settings_tab {
                    SettingsTab::StreamKeys => self.render_full_stream_keys(ui),
                    SettingsTab::Video => {
                        ui.label(egui::RichText::new("RESOLUTION & FRAME RATE (UNLOCKED)").small().color(STONE));
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            let res_label = if self.config.output_width == 0 { "Native".into() } else { format!("{}x{}", self.config.output_width, self.config.output_height) };
                            egui::ComboBox::from_id_salt("set_res").selected_text(res_label).show_ui(ui, |ui| {
                                for r in OutputResolution::presets() {
                                    if ui.selectable_label(self.config.output_width == r.width && self.config.output_height == r.height, r.label).clicked() {
                                        self.config.output_width = r.width;
                                        self.config.output_height = r.height;
                                        self.config.save();
                                    }
                                }
                            });
                            if ui.add(egui::DragValue::new(&mut self.config.output_width).range(0..=7680).prefix("W: ")).changed() { self.config.save(); }
                            if ui.add(egui::DragValue::new(&mut self.config.output_height).range(0..=4320).prefix("H: ")).changed() { self.config.save(); }
                        });
                        ui.add_space(8.0);
                        ui.label("Frame Rate (FPS):");
                        ui.horizontal_wrapped(|ui| {
                            for fps in [30u32, 60, 90, 120, 144, 165, 240] {
                                if pill_button(ui, &format!("{fps}"), self.config.fps == fps).clicked() {
                                    self.config.fps = fps;
                                    self.config.save();
                                }
                            }
                            if ui.add(egui::DragValue::new(&mut self.config.fps).range(15..=240).suffix(" fps")).changed() {
                                self.config.save();
                            }
                        });
                        ui.add_space(8.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label("Scale Filter:");
                            for f in ScaleFilter::ALL {
                                if pill_button(ui, f.label(), self.config.scale_filter == f).clicked() {
                                    self.config.scale_filter = f;
                                    self.config.save();
                                }
                            }
                        });
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label("Color:");
                            for c in [ColorMatrix::Bt709, ColorMatrix::Bt601] {
                                if pill_button(ui, c.label(), self.config.color_matrix == c).clicked() {
                                    self.config.color_matrix = c;
                                    self.config.save();
                                }
                            }
                            for r in [ColorRange::Limited, ColorRange::Full] {
                                if pill_button(ui, r.label(), self.config.color_range == r).clicked() {
                                    self.config.color_range = r;
                                    self.config.save();
                                }
                            }
                        });
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.label("Preview FPS:");
                            for pf in [15u32, 30, 60] {
                                if pill_button(ui, &format!("{pf}"), self.config.preview_fps == pf).clicked() {
                                    self.config.preview_fps = pf;
                                    self.config.save();
                                }
                            }
                            ui.add_space(12.0);
                            if ui.checkbox(&mut self.config.capture_cursor, "Capture mouse cursor").changed() {
                                self.config.save();
                            }
                        });
                    }
                    SettingsTab::Encoder => {
                        ui.label(egui::RichText::new("HARDWARE ENCODER (H.264 / HEVC / AV1)").small().color(STONE));
                        ui.add_space(6.0);
                        let cur_enc = if self.config.encoder_id == "auto" { format!("Auto ({})", self.probe.recommended_id) } else { self.config.encoder_id.clone() };
                        egui::ComboBox::from_id_salt("set_enc_pro").selected_text(cur_enc).width(280.0).show_ui(ui, |ui| {
                            if ui.selectable_label(self.config.encoder_id == "auto", format!("Auto ({})", self.probe.recommended_id)).clicked() {
                                self.config.encoder_id = "auto".into();
                                self.config.save();
                            }
                            for e in &self.probe.encoders {
                                if ui.selectable_label(self.config.encoder_id == e.id, format!("{} [{}]", e.label, e.codec_family)).clicked() {
                                    self.config.encoder_id = e.id.clone();
                                    self.config.save();
                                }
                            }
                        });
                        ui.add_space(8.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label("Latency Tune:");
                            for t in LatencyTune::ALL {
                                if pill_button(ui, t.label(), self.config.latency_tune == t).clicked() {
                                    self.config.latency_tune = t;
                                    if t == LatencyTune::UltraLow { self.config.b_frames = 0; }
                                    self.config.save();
                                }
                            }
                        });
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label("Preset:");
                            for p in EncoderPreset::ALL {
                                if pill_button(ui, p.label(), self.config.encoder_preset == p).clicked() {
                                    self.config.encoder_preset = p;
                                    self.config.save();
                                }
                            }
                        });
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label("Rate Control:");
                            for rc in RateControl::ALL {
                                if pill_button(ui, rc.label(), self.config.rate_control == rc).clicked() {
                                    self.config.rate_control = rc;
                                    self.config.save();
                                }
                            }
                        });
                        ui.add_space(6.0);
                        if self.config.rate_control == RateControl::Cqp {
                            if ui.add(egui::Slider::new(&mut self.config.cqp_qp, 12..=36).text("CQP QP (lower = sharper)")).changed() {
                                self.config.save();
                            }
                        } else {
                            ui.horizontal(|ui| {
                                if ui.add(egui::Slider::new(&mut self.config.bitrate_kbps, 1500..=150_000).logarithmic(true).step_by(500.0).text("kbps")).changed() {
                                    self.config.save();
                                }
                            });
                            ui.horizontal_wrapped(|ui| {
                                for br in [6000u32, 9000, 15000, 25000, 50000, 80000, 120000] {
                                    if pill_button(ui, &format!("{}M", br / 1000), self.config.bitrate_kbps == br).clicked() {
                                        self.config.bitrate_kbps = br;
                                        self.config.save();
                                    }
                                }
                            });
                        }
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label("B-Frames:");
                            for bf in [0u32, 2, 4] {
                                if pill_button(ui, &format!("{bf}"), self.config.b_frames == bf).clicked() {
                                    self.config.b_frames = bf;
                                    self.config.save();
                                }
                            }
                            ui.add_space(10.0);
                            ui.label("Keyframe:");
                            for k in [1u32, 2, 4] {
                                if pill_button(ui, &format!("{k}s"), self.config.keyframe_secs == k).clicked() {
                                    self.config.keyframe_secs = k;
                                    self.config.save();
                                }
                            }
                        });
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label("Encoder Priority:");
                            for pr in ProcessPriority::ALL {
                                if pill_button(ui, pr.label(), self.config.process_priority == pr).clicked() {
                                    self.config.process_priority = pr;
                                    self.config.save();
                                }
                            }
                        });
                    }
                    SettingsTab::Audio => {
                        self.render_audio_body(ui);
                        ui.add_space(8.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label("AAC Bitrate:");
                            for ab in [128u32, 192, 256, 320] {
                                if pill_button(ui, &format!("{ab}k"), self.config.audio_bitrate_kbps == ab).clicked() {
                                    self.config.audio_bitrate_kbps = ab;
                                    self.config.save();
                                }
                            }
                        });
                        if let Some(ref cap) = self.audio_capture {
                            ui.add_space(6.0);
                            ui.label(egui::RichText::new(format!("Loopback: {}", cap.desktop_device_label)).small().color(STONE));
                            ui.label(egui::RichText::new(format!("Mic: {}", cap.mic_device_label)).small().color(STONE));
                        }
                    }
                    SettingsTab::Recording => {
                        ui.label("Container Format:");
                        ui.horizontal_wrapped(|ui| {
                            for fmt in RecordFormat::ALL {
                                if pill_button(ui, fmt.label(), self.config.record_format == fmt).clicked() {
                                    self.config.record_format = fmt;
                                    self.config.save();
                                }
                            }
                        });
                        ui.add_space(8.0);
                        ui.label("Output Folder (blank = Videos\\Livora):");
                        if ui.add(egui::TextEdit::singleline(&mut self.config.recordings_dir).hint_text(default_pc_recordings_dir().to_string_lossy().as_ref()).desired_width((ui.available_width() - 8.0).max(200.0))).changed() {
                            self.config.save();
                        }
                        ui.add_space(6.0);
                        if ui.checkbox(&mut self.config.record_mp4, "Auto-record locally when going live (-f tee)").changed() {
                            self.config.save();
                        }
                        ui.add_space(6.0);
                        if pill_button(ui, "Open Recordings Folder", false).clicked() {
                            let dir = self.active_recordings_dir();
                            let _ = std::fs::create_dir_all(&dir);
                            #[cfg(windows)]
                            let _ = std::process::Command::new("explorer").arg(dir).spawn();
                        }
                    }
                    SettingsTab::Layout => {
                        ui.horizontal(|ui| {
                            ui.label("Dock position:");
                            for (pos, lbl) in [(DockPosition::Bottom, "Bottom"), (DockPosition::Left, "Left"), (DockPosition::Right, "Right")] {
                                if pill_button(ui, lbl, self.config.dock_position == pos).clicked() {
                                    self.config.dock_position = pos;
                                    self.config.dock_height = if pos == DockPosition::Bottom { 220.0 } else { 280.0 };
                                    self.config.save();
                                }
                            }
                        });
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.label("UI scale:");
                            for (sc, lbl) in [(0.85_f32, "85%"), (1.0, "100%"), (1.15, "115%")] {
                                if pill_button(ui, lbl, (self.config.ui_scale - sc).abs() < 0.04).clicked() {
                                    self.config.ui_scale = sc;
                                    self.config.save();
                                }
                            }
                        });
                        ui.add_space(8.0);
                        if pill_button(ui, "Reset Full Layout", false).clicked() { self.reset_layout(); }
                    }
                    SettingsTab::Hotkeys => {
                        for (k, d) in [
                            ("F9", "Toggle Low-RAM Game Mode"),
                            ("F8", "Start / Stop local recording"),
                            ("F1", "Toggle User Guide"),
                            ("F11", "Toggle Fullscreen"),
                            ("Tab", "Phone Capture: toggle Menu"),
                            ("H", "Phone Capture: toggle Stats"),
                            ("R", "Phone Capture: rotate 90 deg"),
                            ("Ctrl+Shift+F9", "Phone Capture: save 60s Clip"),
                        ] {
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(format!("{k:<16}")).monospace().color(MARBLE));
                                ui.label(egui::RichText::new(d).color(STONE));
                            });
                        }
                    }
                });
            });
        self.show_settings = open;
    }

    fn render_presets_dialog(&mut self, ctx: &egui::Context) {
        let mut open = self.show_presets;
        egui::Window::new("Quality Presets")
            .open(&mut open)
            .resizable(true)
            .collapsible(false)
            .default_size([440.0, 320.0])
            .frame(floating_window_frame())
            .show(ctx, |ui| {
                ui.label(egui::RichText::new("One-click tuning profiles for streaming or master recording.").small().color(STONE));
                ui.add_space(8.0);
                let presets: [(&str, &str, u32, u32, u32, u32, RateControl, u32, LatencyTune, EncoderPreset, u32, ScaleFilter, RecordFormat, u32); 6] = [
                    ("Competitive Low-Latency", "1080p60 · CBR 8M · P3 · Ultra-Low · 0 B-frames", 1920, 1080, 60, 8000, RateControl::Cbr, 20, LatencyTune::UltraLow, EncoderPreset::Fast, 0, ScaleFilter::Bilinear, RecordFormat::Mkv, 192),
                    ("1080p120 High-FPS", "1080p120 · VBR 18M · P4 · Ultra-Low · 0 B-frames", 1920, 1080, 120, 18000, RateControl::Vbr, 19, LatencyTune::UltraLow, EncoderPreset::Balanced, 0, ScaleFilter::Bicubic, RecordFormat::Mkv, 256),
                    ("1440p60 Crisp Stream", "1440p60 · VBR 24M · P6 · Balanced · Lanczos", 2560, 1440, 60, 24000, RateControl::Vbr, 18, LatencyTune::Balanced, EncoderPreset::Quality, 2, ScaleFilter::Lanczos, RecordFormat::Mkv, 256),
                    ("Max Quality Master (No Limit)", "Native · 60f · CQP 16 · P7 Max · MKV · 320k audio", 0, 0, 60, 80000, RateControl::Cqp, 16, LatencyTune::MaxQuality, EncoderPreset::MaxQuality, 2, ScaleFilter::Lanczos, RecordFormat::Mkv, 320),
                    ("YouTube 1080p60 Standard", "1080p60 · CBR 9M · P6 · Balanced · 2s GOP", 1920, 1080, 60, 9000, RateControl::Cbr, 20, LatencyTune::Balanced, EncoderPreset::Quality, 2, ScaleFilter::Bicubic, RecordFormat::Mp4, 192),
                    ("Kick / Twitch 1080p60", "1080p60 · CBR 7.5M · P6 · Balanced · 2s GOP", 1920, 1080, 60, 7500, RateControl::Cbr, 20, LatencyTune::Balanced, EncoderPreset::Quality, 2, ScaleFilter::Bicubic, RecordFormat::Mp4, 160),
                ];
                for (name, desc, w, h, fps, br, rc, qp, tune, preset, bf, sf, rf, ab) in presets {
                    egui::Frame::none().fill(BASALT).stroke(egui::Stroke::new(1.0, HAIRLINE)).rounding(5.0).inner_margin(8.0).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(egui::RichText::new(name).color(MARBLE).strong().size(12.0));
                                ui.label(egui::RichText::new(desc).color(STONE).size(10.5));
                            });
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if pill_button(ui, "Apply", false).clicked() {
                                    self.config.output_width = w;
                                    self.config.output_height = h;
                                    self.config.fps = fps;
                                    self.config.bitrate_kbps = br;
                                    self.config.rate_control = rc;
                                    self.config.cqp_qp = qp;
                                    self.config.latency_tune = tune;
                                    self.config.encoder_preset = preset;
                                    self.config.b_frames = bf;
                                    self.config.scale_filter = sf;
                                    self.config.record_format = rf;
                                    self.config.audio_bitrate_kbps = ab;
                                    self.config.save();
                                    self.status_message = format!("Applied preset: {name}");
                                }
                            });
                        });
                    });
                    ui.add_space(4.0);
                }
            });
        self.show_presets = open;
    }

    fn render_console_dialog(&mut self, ctx: &egui::Context) {
        let mut open = self.show_console;
        let lines = self.engine.recent_logs();
        egui::Window::new("Console Log")
            .open(&mut open)
            .resizable(true)
            .collapsible(true)
            .default_size([620.0, 280.0])
            .frame(floating_window_frame())
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if pill_button(ui, "Copy All", false).clicked() {
                        ui.ctx().copy_text(lines.join("\n"));
                    }
                    if pill_button(ui, "Clear", false).clicked() {
                        self.engine.clear_logs();
                    }
                    ui.label(egui::RichText::new(format!("{} lines (keys redacted)", lines.len())).small().color(STONE));
                });
                ui.separator();
                egui::ScrollArea::vertical().stick_to_bottom(true).show(ui, |ui| {
                    ui.style_mut().override_text_style = Some(egui::TextStyle::Monospace);
                    if lines.is_empty() {
                        ui.label(egui::RichText::new("No encoder output yet. Click Go Live or Record to inspect logs.").color(STONE));
                    } else {
                        for line in &lines {
                            ui.label(egui::RichText::new(line).size(11.0).color(MARBLE));
                        }
                    }
                });
            });
        self.show_console = open;
    }

    fn render_scene_manager_dialog(&mut self, ctx: &egui::Context) {
        let mut open = self.show_scenes_mgr;
        egui::Window::new("Scene Manager")
            .open(&mut open)
            .resizable(true)
            .collapsible(false)
            .default_size([380.0, 280.0])
            .frame(floating_window_frame())
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.new_scene_name).hint_text("New scene name").desired_width(150.0));
                    if pill_button(ui, "Display", self.new_scene_kind == CaptureSourceKind::Display).clicked() {
                        self.new_scene_kind = CaptureSourceKind::Display;
                    }
                    if pill_button(ui, "Window", self.new_scene_kind == CaptureSourceKind::Window).clicked() {
                        self.new_scene_kind = CaptureSourceKind::Window;
                    }
                    if pill_button(ui, "Add", true).clicked() {
                        let name = self.new_scene_name.trim().to_string();
                        if !name.is_empty() && !self.config.scenes.iter().any(|s| s.name == name) {
                            self.config.scenes.push(StudioScene {
                                name,
                                source_kind: self.new_scene_kind,
                                show_desktop_audio: true,
                                show_mic_audio: true,
                                show_phone_source: false,
                            });
                            self.new_scene_name.clear();
                            self.config.save();
                        }
                    }
                });
                ui.separator();
                let mut remove_idx: Option<usize> = None;
                let mut select_scene: Option<(String, CaptureSourceKind)> = None;
                for (idx, sc) in self.config.scenes.iter().enumerate() {
                    let active = self.config.active_scene == sc.name;
                    ui.horizontal(|ui| {
                        let kind = if sc.source_kind == CaptureSourceKind::Display { "Display" } else { "Window" };
                        if pill_button(ui, &format!("{} ({kind})", sc.name), active).clicked() {
                            select_scene = Some((sc.name.clone(), sc.source_kind));
                        }
                        if self.config.scenes.len() > 1 && subtle_btn(ui, "Remove").clicked() {
                            remove_idx = Some(idx);
                        }
                    });
                }
                if let Some((name, kind)) = select_scene {
                    self.config.active_scene = name;
                    self.config.source_kind = kind;
                    self.config.save();
                }
                if let Some(i) = remove_idx {
                    let removed = self.config.scenes.remove(i);
                    if self.config.active_scene == removed.name {
                        if let Some(first) = self.config.scenes.first() {
                            self.config.active_scene = first.name.clone();
                            self.config.source_kind = first.source_kind;
                        }
                    }
                    self.config.save();
                }
            });
        self.show_scenes_mgr = open;
    }

    fn render_stats_dialog(&mut self, ctx: &egui::Context, stats: &livora_capture::PcStreamStats) {
        let mut open = self.show_stats;
        egui::Window::new("Stats & Hardware")
            .open(&mut open)
            .resizable(true)
            .collapsible(true)
            .default_size([340.0, 260.0])
            .frame(floating_window_frame())
            .show(ctx, |ui| {
                ui.style_mut().override_text_style = Some(egui::TextStyle::Monospace);
                ui.label(format!("STATE   : {}", stats.last_status));
                ui.label(format!("ENC     : {} ({})", self.effective_encoder_id(), self.config.encoder_preset.label()));
                ui.label(format!("RC/TUNE : {} / {}", self.config.rate_control.label(), self.config.latency_tune.label()));
                ui.label(format!("FPS     : {:.1} (target {})", stats.fps, self.config.fps));
                ui.label(format!("BITRATE : {:.0} kbps", stats.bitrate_kbps));
                ui.label(format!("DROPPED : {}", stats.dropped_frames));
                ui.label(format!("RAM     : {:.1} MB", self.metrics.process_ram_mb));
                ui.label(format!("SYS RAM : {}/{} MB", self.metrics.ram_used_mb, self.metrics.ram_total_mb));
                ui.label(format!("CPU     : {:.0}%", self.metrics.cpu_percent));
                ui.label(format!("GATE    : {}", if self.audio_controls.is_gate_open() { "OPEN" } else { "CLOSED" }));
                ui.separator();
                ui.label(format!("PROBED  : {} encoders", self.probe.encoders.len()));
                for e in &self.probe.encoders {
                    ui.label(format!("  {} [{}]", e.id, if e.is_hardware { "HW" } else { "SW" }));
                }
            });
        self.show_stats = open;
    }

    fn render_about_dialog(&mut self, ctx: &egui::Context) {
        let mut open = self.show_about;
        egui::Window::new("About Livora")
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .default_size([400.0, 200.0])
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .frame(floating_window_frame())
            .show(ctx, |ui| {
                ui.label(egui::RichText::new("LIVORA 2.0").size(16.0).strong().color(MARBLE));
                ui.label(egui::RichText::new("Free, ad-free, watermark-free PC Game Studio & USB Capture Card.").color(STONE));
                ui.add_space(8.0);
                ui.label(egui::RichText::new(format!("Config : {}", StudioConfig::config_path().display())).small().color(STONE));
                ui.label(egui::RichText::new(format!("Videos : {}", self.active_recordings_dir().display())).small().color(STONE));
                ui.label(egui::RichText::new(format!("FFmpeg : {}", if self.probe.ffmpeg_ready { "Detected" } else { "Missing" })).small().color(STONE));
                ui.label(egui::RichText::new(format!("DXGI   : {}", if self.probe.has_ddagrab { "ddagrab ready" } else { "GDI fallback" })).small().color(STONE));
            });
        self.show_about = open;
    }
}

fn floating_window_frame() -> egui::Frame {
    egui::Frame::none()
        .fill(ONYX)
        .stroke(egui::Stroke::new(1.0_f32, STRONG_LINE))
        .rounding(6.0)
        .inner_margin(10.0)
}

impl Drop for PcStudioState {
    fn drop(&mut self) {
        self.engine.stop();
        self.preview_stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.preview_thread.take() {
            let _ = h.join();
        }
    }
}
