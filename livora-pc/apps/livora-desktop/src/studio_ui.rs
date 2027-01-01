//! Pure OLED Obsidian PC Game Streaming Studio dashboard (Phase 2 UI overhaul).
//!
//! - Zero unreadable pills (explicit high-contrast black-on-marble / marble-on-basalt).
//! - Zero overlapping layout (strictly partitioned preview / action strip / resizable dock).
//! - True OBS-style adjustable layout: drag horizontal dock edge, drag vertical column
//!   splitters, and Pop Out / Dock any panel as a draggable, resizable floating window.
//! - Popup Settings (Video, Audio, Keys, Performance, Hotkeys) and Stats dialogs.
//! - Zero emojis, zero pulsing dots, zero mock/fake numbers.

use eframe::egui;
use livora_audio::{PcAudioCapture, PcAudioControls};
use livora_capture::{
    capture_region_thumbnail, capture_window_thumbnail, default_pc_recordings_dir,
    enumerate_monitors, enumerate_windows, probe_encoders, sample_system_metrics,
    CaptureSourceKind, EncoderProbeResult, MonitorInfo, OutputResolution, PcStreamEngine,
    PlatformId, PreviewFrame, StreamJobSpec, StudioConfig, SystemMetrics, WindowInfo,
};
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const OBSIDIAN: egui::Color32 = egui::Color32::from_rgb(0, 0, 0);
pub const ONYX: egui::Color32 = egui::Color32::from_rgb(10, 10, 10);
pub const BASALT: egui::Color32 = egui::Color32::from_rgb(20, 20, 20);
pub const BASALT_HOVER: egui::Color32 = egui::Color32::from_rgb(34, 34, 34);
pub const HAIRLINE: egui::Color32 = egui::Color32::from_rgb(38, 38, 38);
pub const STRONG_LINE: egui::Color32 = egui::Color32::from_rgb(74, 74, 74);
pub const MARBLE: egui::Color32 = egui::Color32::from_rgb(245, 243, 238);
pub const STONE: egui::Color32 = egui::Color32::from_rgb(143, 139, 132);

/// High-contrast monochrome pill button guaranteed readable in every theme state.
pub fn pill_button(ui: &mut egui::Ui, label: &str, selected: bool) -> egui::Response {
    let (bg, fg, border) = if selected {
        (MARBLE, OBSIDIAN, MARBLE)
    } else {
        (BASALT, MARBLE, HAIRLINE)
    };
    let btn = egui::Button::new(
        egui::RichText::new(label)
            .color(fg)
            .size(12.0)
            .strong(),
    )
    .fill(bg)
    .stroke(egui::Stroke::new(1.0_f32, border))
    .rounding(5.0)
    .min_size(egui::vec2(0.0, 22.0));
    ui.add(btn)
}

/// Minimal inline monochrome text/action button used inside panel headers.
fn header_btn(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(egui::RichText::new(label).color(STONE).size(10.5))
            .fill(egui::Color32::TRANSPARENT)
            .stroke(egui::Stroke::new(1.0_f32, HAIRLINE))
            .rounding(4.0)
            .min_size(egui::vec2(0.0, 18.0)),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    Output,
    Audio,
    StreamKeys,
    Performance,
    Hotkeys,
}

struct PreviewTarget {
    active: bool,
    source_kind: CaptureSourceKind,
    monitor: Option<MonitorInfo>,
    hwnd: isize,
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
    pub status_message: String,
    pub game_mode: bool,
    // Dialog visibility
    pub show_settings: bool,
    pub settings_tab: SettingsTab,
    pub show_stats: bool,
    // Background lightweight thumbnail preview (640px max; zero CPU/GPU in Game Mode)
    preview_target: Arc<Mutex<PreviewTarget>>,
    preview_frame: Arc<Mutex<Option<PreviewFrame>>>,
    preview_stop: Arc<AtomicBool>,
    preview_thread: Option<JoinHandle<()>>,
    preview_tex: Option<egui::TextureHandle>,
}

impl PcStudioState {
    pub fn new() -> Self {
        let config = StudioConfig::load();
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
                    let (active, kind, mon, hwnd) = {
                        let t = pt.lock();
                        (t.active, t.source_kind, t.monitor.clone(), t.hwnd)
                    };
                    if !active {
                        std::thread::sleep(Duration::from_millis(200));
                        continue;
                    }
                    // 640px cap keeps RAM and CPU very light inside the studio preview.
                    let frame = match kind {
                        CaptureSourceKind::Display => mon.and_then(|m| {
                            capture_region_thumbnail(
                                m.x,
                                m.y,
                                m.width as i32,
                                m.height as i32,
                                640,
                            )
                        }),
                        CaptureSourceKind::Window => capture_window_thumbnail(hwnd, 640),
                    };
                    if let Some(f) = frame {
                        *pf.lock() = Some(f);
                    }
                    std::thread::sleep(Duration::from_millis(85)); // ~11-12 fps dashboard preview
                }
            })
            .ok();

        let status_message = if !probe.ffmpeg_ready {
            "ffmpeg not found on PATH -- install ffmpeg to stream or record".to_string()
        } else {
            format!("Ready  |  Encoder: {}", probe.recommended_id)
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
            status_message,
            game_mode: false,
            show_settings: false,
            settings_tab: SettingsTab::Output,
            show_stats: false,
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
        let cap = PcAudioCapture::start(
            controls,
            config.desktop_audio_enabled,
            config.mic_audio_enabled,
        );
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
        self.config.dock_height = 248.0;
        self.config.dock_split_a = 0.31;
        self.config.dock_split_b = 0.64;
        self.config.show_scenes_panel = true;
        self.config.show_audio_panel = true;
        self.config.show_output_panel = true;
        self.config.float_scenes_panel = false;
        self.config.float_audio_panel = false;
        self.config.float_output_panel = false;
        self.config.save();
    }

    pub fn open_settings(&mut self, tab: SettingsTab) {
        self.settings_tab = tab;
        self.show_settings = true;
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
                self.status_message = "No active destination -- open Settings -> Stream Keys".to_string();
                self.open_settings(SettingsTab::StreamKeys);
                return;
            }
        }

        let record_path = if force_record_only || self.config.record_mp4 {
            let secs = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            Some(default_pc_recordings_dir().join(format!("livora_pc_{secs}.mp4")))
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
            self.status_message = "Select a game or app window first".to_string();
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
            encoder_id: self.effective_encoder_id(),
            output_width: self.config.output_width,
            output_height: self.config.output_height,
            fps: self.config.fps,
            bitrate_kbps: self.config.bitrate_kbps,
            keyframe_secs: self.config.keyframe_secs,
            audio_tcp_endpoint: None,
            stream_endpoints: endpoints,
            record_path,
        };

        let has_audio = self.config.desktop_audio_enabled || self.config.mic_audio_enabled;
        match self.engine.start(spec, has_audio) {
            Ok(()) => {
                self.status_message = format!("Started ({})", self.effective_encoder_id());
            }
            Err(e) => {
                self.status_message = format!("Error: {e}");
            }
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

        // Update preview texture only when preview is enabled & not in Game Mode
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

        // Determine which panels stay inside the bottom dock vs float
        let docked_scenes = self.config.show_scenes_panel && !self.config.float_scenes_panel;
        let docked_audio = self.config.show_audio_panel && !self.config.float_audio_panel;
        let docked_output = self.config.show_output_panel && !self.config.float_output_panel;
        let any_docked = docked_scenes || docked_audio || docked_output;

        // 1. Resizable Bottom Studio Dock (drag the top hairline up/down!)
        if !self.game_mode && any_docked {
            let max_dock_h = (ctx.screen_rect().height() * 0.62).max(200.0);
            let resp = egui::TopBottomPanel::bottom("livora_studio_dock")
                .resizable(true)
                .default_height(self.config.dock_height.clamp(160.0, max_dock_h))
                .height_range(150.0..=max_dock_h)
                .frame(
                    egui::Frame::none()
                        .fill(ONYX)
                        .stroke(egui::Stroke::new(1.0_f32, HAIRLINE))
                        .inner_margin(egui::Margin::symmetric(10.0, 8.0)),
                )
                .show(ctx, |ui| {
                    self.render_dock_columns(ui, docked_scenes, docked_audio, docked_output);
                });
            let new_h = resp.response.rect.height();
            if (new_h - self.config.dock_height).abs() > 2.0 {
                self.config.dock_height = new_h;
                self.config.save();
            }
        }

        // 2. Dedicated Non-Overlapping Action Strip directly above the Dock
        egui::TopBottomPanel::bottom("livora_action_strip")
            .exact_height(46.0)
            .frame(
                egui::Frame::none()
                    .fill(ONYX)
                    .stroke(egui::Stroke::new(1.0_f32, HAIRLINE))
                    .inner_margin(egui::Margin::symmetric(12.0, 7.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    if stats.is_running {
                        if ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new("Stop")
                                        .color(OBSIDIAN)
                                        .strong()
                                        .size(12.5),
                                )
                                .fill(MARBLE)
                                .rounding(5.0)
                                .min_size(egui::vec2(108.0, 30.0)),
                            )
                            .clicked()
                        {
                            self.stop_stream();
                        }
                    } else {
                        if ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new("Go Live")
                                        .color(OBSIDIAN)
                                        .strong()
                                        .size(12.5),
                                )
                                .fill(MARBLE)
                                .rounding(5.0)
                                .min_size(egui::vec2(108.0, 30.0)),
                            )
                            .clicked()
                        {
                            self.start_stream_or_record(false);
                        }
                        if pill_button(ui, "Record MP4 (F8)", false).clicked() {
                            self.start_stream_or_record(true);
                        }
                    }

                    if pill_button(
                        ui,
                        if self.config.preview_enabled { "Hide Preview" } else { "Show Preview" },
                        false,
                    )
                    .clicked()
                    {
                        self.toggle_preview();
                    }
                    if pill_button(ui, "Settings", self.show_settings).clicked() {
                        self.show_settings = !self.show_settings;
                    }
                    if pill_button(ui, "Stats", self.show_stats).clicked() {
                        self.show_stats = !self.show_stats;
                    }
                    if pill_button(ui, "Videos", false).clicked() {
                        let dir = default_pc_recordings_dir();
                        let _ = std::fs::create_dir_all(&dir);
                        #[cfg(windows)]
                        let _ = std::process::Command::new("explorer").arg(dir).spawn();
                    }

                    ui.separator();

                    let status_line = if stats.is_running {
                        let mm = stats.uptime_secs / 60;
                        let ss = stats.uptime_secs % 60;
                        format!(
                            "{}  |  {:02}:{:02}  |  {}  |  {:.1} fps  |  {:.0} kbps  |  drop {}",
                            stats.last_status,
                            mm,
                            ss,
                            stats.encoder_id,
                            stats.fps,
                            stats.bitrate_kbps,
                            stats.dropped_frames
                        )
                    } else {
                        self.status_message.clone()
                    };
                    ui.label(egui::RichText::new(status_line).color(STONE).size(11.5));
                });
            });

        // 3. Dedicated Preview Stage (guaranteed 0% overlap with Action Strip or Dock)
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(OBSIDIAN)
                    .inner_margin(egui::Margin::symmetric(12.0, 10.0)),
            )
            .show(ctx, |ui| {
                let rect = ui.available_rect_before_wrap();
                ui.painter().rect_filled(rect, 6.0, OBSIDIAN);
                ui.painter()
                    .rect_stroke(rect, 6.0, egui::Stroke::new(1.0_f32, HAIRLINE));

                if self.game_mode {
                    ui.centered_and_justified(|ui| {
                        ui.vertical_centered(|ui| {
                            ui.add_space((rect.height() * 0.36).max(16.0));
                            ui.label(
                                egui::RichText::new("GAME MODE ACTIVE")
                                    .size(16.0)
                                    .strong()
                                    .color(MARBLE),
                            );
                            ui.add_space(6.0);
                            ui.label(
                                egui::RichText::new(
                                    "Preview and studio docks paused so your game keeps maximum GPU, VRAM, and RAM.",
                                )
                                .color(STONE),
                            );
                            ui.add_space(12.0);
                            if pill_button(ui, "Exit Game Mode (F9)", true).clicked() {
                                self.toggle_game_mode();
                            }
                        });
                    });
                } else if self.config.preview_enabled {
                    if let Some(ref tex) = self.preview_tex {
                        let inner = rect.shrink(2.0);
                        let tex_size = tex.size_vec2();
                        let src_aspect = tex_size.x / tex_size.y.max(1.0);
                        let dst_aspect = inner.width() / inner.height().max(1.0);
                        let draw_rect = if dst_aspect > src_aspect {
                            let w = inner.height() * src_aspect;
                            let x = inner.center().x - w * 0.5;
                            egui::Rect::from_min_size(
                                egui::pos2(x, inner.top()),
                                egui::vec2(w, inner.height()),
                            )
                        } else {
                            let h = inner.width() / src_aspect;
                            let y = inner.center().y - h * 0.5;
                            egui::Rect::from_min_size(
                                egui::pos2(inner.left(), y),
                                egui::vec2(inner.width(), h),
                            )
                        };
                        ui.painter().image(
                            tex.id(),
                            draw_rect,
                            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                            egui::Color32::WHITE,
                        );
                    } else {
                        ui.centered_and_justified(|ui| {
                            ui.label(
                                egui::RichText::new("Select a Display or Game Window to preview")
                                    .color(STONE),
                            );
                        });
                    }
                } else {
                    ui.centered_and_justified(|ui| {
                        ui.label(
                            egui::RichText::new("Preview paused (saves GPU & RAM while streaming)")
                                .color(STONE),
                        );
                    });
                }
            });

        // 4. Floating Pop-Out Windows (draggable, resizable, collapsible!)
        if !self.game_mode {
            if self.config.show_scenes_panel && self.config.float_scenes_panel {
                let mut open = self.config.show_scenes_panel;
                let mut redock = false;
                egui::Window::new("Scenes & Sources")
                    .open(&mut open)
                    .resizable(true)
                    .collapsible(true)
                    .default_size([320.0, 260.0])
                    .frame(floating_window_frame())
                    .show(ctx, |ui| {
                        ui.horizontal(|ui| {
                            if header_btn(ui, "Dock").clicked() {
                                redock = true;
                            }
                        });
                        ui.separator();
                        self.render_scenes_body(ui);
                    });
                self.config.show_scenes_panel = open;
                if redock {
                    self.config.float_scenes_panel = false;
                    self.config.save();
                }
            }

            if self.config.show_audio_panel && self.config.float_audio_panel {
                let mut open = self.config.show_audio_panel;
                let mut redock = false;
                egui::Window::new("Audio Mixer")
                    .open(&mut open)
                    .resizable(true)
                    .collapsible(true)
                    .default_size([320.0, 260.0])
                    .frame(floating_window_frame())
                    .show(ctx, |ui| {
                        ui.horizontal(|ui| {
                            if header_btn(ui, "Dock").clicked() {
                                redock = true;
                            }
                        });
                        ui.separator();
                        self.render_audio_body(ui);
                    });
                self.config.show_audio_panel = open;
                if redock {
                    self.config.float_audio_panel = false;
                    self.config.save();
                }
            }

            if self.config.show_output_panel && self.config.float_output_panel {
                let mut open = self.config.show_output_panel;
                let mut redock = false;
                egui::Window::new("Destinations & Output")
                    .open(&mut open)
                    .resizable(true)
                    .collapsible(true)
                    .default_size([360.0, 290.0])
                    .frame(floating_window_frame())
                    .show(ctx, |ui| {
                        ui.horizontal(|ui| {
                            if header_btn(ui, "Dock").clicked() {
                                redock = true;
                            }
                        });
                        ui.separator();
                        self.render_output_body(ui);
                    });
                self.config.show_output_panel = open;
                if redock {
                    self.config.float_output_panel = false;
                    self.config.save();
                }
            }
        }

        // 5. Popup Dialogs: Settings & Stats
        if self.show_settings {
            self.render_settings_dialog(ctx);
        }
        if self.show_stats {
            self.render_stats_dialog(ctx, &stats);
        }
    }

    fn render_dock_columns(
        &mut self,
        ui: &mut egui::Ui,
        show_a: bool,
        show_b: bool,
        show_c: bool,
    ) {
        let active_count = (show_a as usize) + (show_b as usize) + (show_c as usize);
        if active_count == 0 {
            return;
        }
        let full = ui.available_rect_before_wrap();
        let total_w = full.width().max(300.0);
        let splitter_w = 8.0_f32;

        // Compute horizontal regions using persisted draggable splits
        let rects: Vec<(usize, egui::Rect)> = match (show_a, show_b, show_c) {
            (true, true, true) => {
                let sa = self.config.dock_split_a.clamp(0.18, 0.48);
                let sb = self.config.dock_split_b.clamp(sa + 0.18, 0.82);
                let x1 = full.left() + total_w * sa;
                let x2 = full.left() + total_w * sb;

                // Draggable splitter 1 (Scenes | Audio)
                let sp1 = egui::Rect::from_min_max(
                    egui::pos2(x1 - splitter_w * 0.5, full.top()),
                    egui::pos2(x1 + splitter_w * 0.5, full.bottom()),
                );
                let r1 = ui.interact(sp1, ui.id().with("dock_sp1"), egui::Sense::drag());
                let c1 = if r1.hovered() || r1.dragged() { STRONG_LINE } else { HAIRLINE };
                ui.painter().line_segment(
                    [egui::pos2(x1, full.top()), egui::pos2(x1, full.bottom())],
                    egui::Stroke::new(if r1.hovered() || r1.dragged() { 2.0 } else { 1.0 }, c1),
                );
                if r1.hovered() || r1.dragged() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                }
                if r1.dragged() {
                    self.config.dock_split_a = (sa + r1.drag_delta().x / total_w).clamp(0.18, sb - 0.18);
                }
                if r1.drag_stopped() {
                    self.config.save();
                }

                // Draggable splitter 2 (Audio | Output)
                let sp2 = egui::Rect::from_min_max(
                    egui::pos2(x2 - splitter_w * 0.5, full.top()),
                    egui::pos2(x2 + splitter_w * 0.5, full.bottom()),
                );
                let r2 = ui.interact(sp2, ui.id().with("dock_sp2"), egui::Sense::drag());
                let c2 = if r2.hovered() || r2.dragged() { STRONG_LINE } else { HAIRLINE };
                ui.painter().line_segment(
                    [egui::pos2(x2, full.top()), egui::pos2(x2, full.bottom())],
                    egui::Stroke::new(if r2.hovered() || r2.dragged() { 2.0 } else { 1.0 }, c2),
                );
                if r2.hovered() || r2.dragged() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                }
                if r2.dragged() {
                    self.config.dock_split_b = (sb + r2.drag_delta().x / total_w).clamp(sa + 0.18, 0.82);
                }
                if r2.drag_stopped() {
                    self.config.save();
                }

                vec![
                    (0, egui::Rect::from_min_max(full.left_top(), egui::pos2(x1 - 8.0, full.bottom()))),
                    (1, egui::Rect::from_min_max(egui::pos2(x1 + 8.0, full.top()), egui::pos2(x2 - 8.0, full.bottom()))),
                    (2, egui::Rect::from_min_max(egui::pos2(x2 + 8.0, full.top()), full.right_bottom())),
                ]
            }
            _ => {
                let mut active = Vec::new();
                if show_a { active.push(0); }
                if show_b { active.push(1); }
                if show_c { active.push(2); }
                let col_w = (total_w - (active.len() as f32 - 1.0) * 16.0) / active.len() as f32;
                active
                    .into_iter()
                    .enumerate()
                    .map(|(i, id)| {
                        let lx = full.left() + i as f32 * (col_w + 16.0);
                        (id, egui::Rect::from_min_max(egui::pos2(lx, full.top()), egui::pos2(lx + col_w, full.bottom())))
                    })
                    .collect()
            }
        };

        for (id, rect) in rects {
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
            match id {
                0 => {
                    let mut pop = false;
                    let mut hide = false;
                    panel_header(&mut child, "SCENES & SOURCES", &mut pop, &mut hide);
                    child.add_space(4.0);
                    egui::ScrollArea::vertical().id_salt("dock_scenes_s").show(&mut child, |ui| {
                        self.render_scenes_body(ui);
                    });
                    if pop { self.config.float_scenes_panel = true; self.config.save(); }
                    if hide { self.config.show_scenes_panel = false; self.config.save(); }
                }
                1 => {
                    let mut pop = false;
                    let mut hide = false;
                    panel_header(&mut child, "AUDIO MIXER", &mut pop, &mut hide);
                    child.add_space(4.0);
                    egui::ScrollArea::vertical().id_salt("dock_audio_s").show(&mut child, |ui| {
                        self.render_audio_body(ui);
                    });
                    if pop { self.config.float_audio_panel = true; self.config.save(); }
                    if hide { self.config.show_audio_panel = false; self.config.save(); }
                }
                _ => {
                    let mut pop = false;
                    let mut hide = false;
                    panel_header(&mut child, "DESTINATIONS & OUTPUT", &mut pop, &mut hide);
                    child.add_space(4.0);
                    egui::ScrollArea::vertical().id_salt("dock_output_s").show(&mut child, |ui| {
                        self.render_output_body(ui);
                    });
                    if pop { self.config.float_output_panel = true; self.config.save(); }
                    if hide { self.config.show_output_panel = false; self.config.save(); }
                }
            }
        }
    }

    fn render_scenes_body(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            let scene_names: Vec<(String, CaptureSourceKind)> = self
                .config
                .scenes
                .iter()
                .map(|s| (s.name.clone(), s.source_kind))
                .collect();
            for (name, kind) in scene_names {
                let selected = self.config.active_scene == name;
                if pill_button(ui, &name, selected).clicked() {
                    self.config.active_scene = name;
                    self.config.source_kind = kind;
                    self.config.save();
                }
            }
        });

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if pill_button(ui, "Display", self.config.source_kind == CaptureSourceKind::Display).clicked() {
                self.config.source_kind = CaptureSourceKind::Display;
                self.config.save();
            }
            if pill_button(ui, "Game Window", self.config.source_kind == CaptureSourceKind::Window).clicked() {
                self.config.source_kind = CaptureSourceKind::Window;
                self.refresh_sources();
                self.config.save();
            }
            if header_btn(ui, "Refresh").clicked() {
                self.refresh_sources();
            }
        });

        ui.add_space(6.0);
        match self.config.source_kind {
            CaptureSourceKind::Display => {
                let cur_label = self
                    .monitors
                    .get(self.config.selected_monitor_idx)
                    .map(|m| m.label())
                    .unwrap_or_else(|| "Primary Display".into());
                egui::ComboBox::from_id_salt("monitor_pick")
                    .selected_text(cur_label)
                    .width((ui.available_width() - 6.0).max(120.0))
                    .show_ui(ui, |ui| {
                        for m in &self.monitors {
                            if ui
                                .selectable_label(
                                    self.config.selected_monitor_idx == m.index,
                                    m.label(),
                                )
                                .clicked()
                            {
                                self.config.selected_monitor_idx = m.index;
                                self.config.save();
                            }
                        }
                    });
                ui.add_space(4.0);
                let dxgi_label = if self.probe.has_ddagrab {
                    "DXGI GPU Capture (ddagrab)"
                } else {
                    "DXGI unavailable (using GDI)"
                };
                ui.add_enabled_ui(self.probe.has_ddagrab, |ui| {
                    if ui.checkbox(&mut self.config.prefer_dxgi, dxgi_label).changed() {
                        self.config.save();
                    }
                });
            }
            CaptureSourceKind::Window => {
                let cur = if self.config.selected_window_title.is_empty() {
                    "Choose window..."
                } else {
                    &self.config.selected_window_title
                };
                egui::ComboBox::from_id_salt("window_pick")
                    .selected_text(cur)
                    .width((ui.available_width() - 6.0).max(120.0))
                    .show_ui(ui, |ui| {
                        for w in &self.windows {
                            let label = format!("{} ({}x{})", w.title, w.width, w.height);
                            if ui
                                .selectable_label(
                                    self.config.selected_window_title == w.title,
                                    label,
                                )
                                .clicked()
                            {
                                self.config.selected_window_title = w.title.clone();
                                self.config.save();
                            }
                        }
                    });
            }
        }
    }

    fn render_audio_body(&mut self, ui: &mut egui::Ui) {
        let mut restart_needed = false;

        ui.horizontal(|ui| {
            if ui.checkbox(&mut self.config.desktop_audio_enabled, "Desktop / Game").changed() {
                restart_needed = true;
                self.config.save();
            }
            if ui.checkbox(&mut self.config.desktop_muted, "Mute").changed() {
                self.audio_controls.set_desktop_muted(self.config.desktop_muted);
                self.config.save();
            }
        });
        if ui
            .add(egui::Slider::new(&mut self.config.desktop_gain, 0.0..=2.0).text("x"))
            .changed()
        {
            self.audio_controls.set_desktop_gain(self.config.desktop_gain);
            self.config.save();
        }
        ui.add(
            egui::ProgressBar::new(self.audio_controls.desktop_peak())
                .desired_height(4.0)
                .fill(MARBLE),
        );
        if let Some(ref cap) = self.audio_capture {
            if !cap.desktop_device_label.is_empty() {
                ui.label(egui::RichText::new(&cap.desktop_device_label).small().color(STONE));
            }
        }

        ui.add_space(6.0);

        ui.horizontal(|ui| {
            if ui.checkbox(&mut self.config.mic_audio_enabled, "Microphone").changed() {
                restart_needed = true;
                self.config.save();
            }
            if ui.checkbox(&mut self.config.mic_muted, "Mute").changed() {
                self.audio_controls.set_mic_muted(self.config.mic_muted);
                self.config.save();
            }
        });
        if ui
            .add(egui::Slider::new(&mut self.config.mic_gain, 0.0..=2.0).text("x"))
            .changed()
        {
            self.audio_controls.set_mic_gain(self.config.mic_gain);
            self.config.save();
        }
        ui.add(
            egui::ProgressBar::new(self.audio_controls.mic_peak())
                .desired_height(4.0)
                .fill(egui::Color32::from_rgb(200, 196, 188)),
        );
        if let Some(ref cap) = self.audio_capture {
            if !cap.mic_device_label.is_empty() {
                ui.label(egui::RichText::new(&cap.mic_device_label).small().color(STONE));
            }
        }

        ui.add_space(6.0);
        let gate_state = if self.audio_controls.is_gate_open() { "open" } else { "closed" };
        if ui
            .add(
                egui::Slider::new(&mut self.config.mic_noise_gate_db, -80.0..=-10.0)
                    .text(format!("Gate dB ({gate_state})")),
            )
            .changed()
        {
            self.audio_controls.set_noise_gate_db(self.config.mic_noise_gate_db);
            self.config.save();
        }

        if restart_needed {
            self.restart_audio();
        }
    }

    fn render_output_body(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            for p in PlatformId::ALL {
                let saved = self.config.destinations.get(&p).is_some_and(|d| d.has_key());
                let label = if saved { format!("{}*", p.label()) } else { p.label().to_string() };
                if pill_button(ui, &label, self.selected_platform == p).clicked() {
                    self.selected_platform = p;
                    self.draft_url = self
                        .config
                        .destinations
                        .get(&p)
                        .map(|d| d.url.clone())
                        .unwrap_or_else(|| p.default_url().to_string());
                    self.draft_key.clear();
                }
            }
        });

        let mut need_save = false;
        if let Some(dest) = self.config.destinations.get_mut(&self.selected_platform) {
            ui.horizontal(|ui| {
                if ui.checkbox(&mut dest.enabled, "Stream here").changed() {
                    need_save = true;
                }
                if dest.has_key() {
                    ui.label(egui::RichText::new("DPAPI saved").small().color(MARBLE));
                }
            });
            ui.add(
                egui::TextEdit::singleline(&mut self.draft_url)
                    .hint_text("rtmps://...")
                    .desired_width((ui.available_width() - 6.0).max(120.0)),
            );
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.draft_key)
                        .password(!self.show_key_text)
                        .hint_text("Stream key")
                        .desired_width((ui.available_width() - 102.0).max(64.0)),
                );
                if header_btn(ui, if self.show_key_text { "Hide" } else { "Show" }).clicked() {
                    self.show_key_text = !self.show_key_text;
                }
                if pill_button(ui, "Save", false).clicked() {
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
            if dest.has_key() && header_btn(ui, "Clear Key").clicked() {
                dest.encrypted_key_hex.clear();
                dest.enabled = false;
                need_save = true;
            }
        }
        if need_save {
            self.config.save();
        }

        ui.add_space(4.0);
        ui.separator();
        ui.add_space(2.0);

        ui.horizontal_wrapped(|ui| {
            let cur_enc = if self.config.encoder_id == "auto" {
                format!("Auto ({})", self.probe.recommended_id)
            } else {
                self.config.encoder_id.clone()
            };
            egui::ComboBox::from_id_salt("enc_pick")
                .selected_text(cur_enc)
                .width(140.0)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(
                            self.config.encoder_id == "auto",
                            format!("Auto ({})", self.probe.recommended_id),
                        )
                        .clicked()
                    {
                        self.config.encoder_id = "auto".into();
                        self.config.save();
                    }
                    for e in &self.probe.encoders {
                        if ui
                            .selectable_label(self.config.encoder_id == e.id, &e.label)
                            .clicked()
                        {
                            self.config.encoder_id = e.id.clone();
                            self.config.save();
                        }
                    }
                });

            let res_label = if self.config.output_width == 0 {
                "Native".to_string()
            } else {
                format!("{}x{}", self.config.output_width, self.config.output_height)
            };
            egui::ComboBox::from_id_salt("res_pick")
                .selected_text(res_label)
                .width(92.0)
                .show_ui(ui, |ui| {
                    for r in OutputResolution::presets() {
                        if ui
                            .selectable_label(
                                self.config.output_width == r.width
                                    && self.config.output_height == r.height,
                                r.label,
                            )
                            .clicked()
                        {
                            self.config.output_width = r.width;
                            self.config.output_height = r.height;
                            self.config.save();
                        }
                    }
                });

            for fps in [30u32, 60, 120] {
                if pill_button(ui, &format!("{fps}f"), self.config.fps == fps).clicked() {
                    self.config.fps = fps;
                    self.config.save();
                }
            }
        });

        if ui
            .add(
                egui::Slider::new(&mut self.config.bitrate_kbps, 1500..=25_000)
                    .step_by(500.0)
                    .text("kbps"),
            )
            .changed()
        {
            self.config.save();
        }
        if ui
            .checkbox(&mut self.config.record_mp4, "Also record MP4 locally")
            .changed()
        {
            self.config.save();
        }
    }

    fn render_settings_dialog(&mut self, ctx: &egui::Context) {
        let mut open = self.show_settings;
        egui::Window::new("Settings")
            .open(&mut open)
            .resizable(true)
            .collapsible(false)
            .default_size([560.0, 400.0])
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .frame(floating_window_frame())
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    for (tab, label) in [
                        (SettingsTab::Output, "Output"),
                        (SettingsTab::Audio, "Audio"),
                        (SettingsTab::StreamKeys, "Stream Keys"),
                        (SettingsTab::Performance, "Performance"),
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
                    SettingsTab::Output => {
                        ui.label(egui::RichText::new("ENCODER & QUALITY").small().color(STONE));
                        ui.add_space(6.0);
                        ui.label(format!("Recommended hardware encoder: {}", self.probe.recommended_id));
                        ui.label(format!(
                            "DXGI Desktop Duplication (ddagrab): {}",
                            if self.probe.has_ddagrab { "Available" } else { "Not detected (GDI fallback)" }
                        ));
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.label("Keyframe interval:");
                            for k in [1u32, 2, 4] {
                                if pill_button(ui, &format!("{k}s"), self.config.keyframe_secs == k).clicked() {
                                    self.config.keyframe_secs = k;
                                    self.config.save();
                                }
                            }
                        });
                        ui.add_space(6.0);
                        ui.label(
                            egui::RichText::new("Single-encode fan-out (-f tee) lets you stream and record simultaneously with one GPU encode pass.")
                                .small()
                                .color(STONE),
                        );
                    }
                    SettingsTab::Audio => {
                        self.render_audio_body(ui);
                    }
                    SettingsTab::StreamKeys => {
                        ui.label(
                            egui::RichText::new(self.selected_platform.hint())
                                .small()
                                .color(STONE),
                        );
                        ui.add_space(8.0);
                        self.render_output_body(ui);
                    }
                    SettingsTab::Performance => {
                        ui.label(egui::RichText::new("LIVE RESOURCE USAGE").small().color(STONE));
                        ui.add_space(6.0);
                        ui.label(format!("Livora working set RAM: {:.1} MB", self.metrics.process_ram_mb));
                        ui.label(format!("System RAM: {} / {} MB", self.metrics.ram_used_mb, self.metrics.ram_total_mb));
                        ui.label(format!("System CPU: {:.0}%", self.metrics.cpu_percent));
                        ui.add_space(8.0);
                        ui.label(
                            egui::RichText::new("Tip: Press F9 (Game Mode) while playing AAA games to pause preview capture and drop UI updates to 1 Hz.")
                                .small()
                                .color(STONE),
                        );
                        ui.add_space(8.0);
                        if pill_button(ui, "Reset Dock Layout", false).clicked() {
                            self.reset_layout();
                        }
                    }
                    SettingsTab::Hotkeys => {
                        for (k, d) in [
                            ("F9", "Toggle Low-RAM Game Mode (pauses preview & docks)"),
                            ("F8", "Start / Stop local MP4 recording"),
                            ("F1", "Toggle User Guide"),
                            ("F11", "Toggle Fullscreen"),
                            ("Tab", "Phone Capture: toggle Menu drawer"),
                            ("H", "Phone Capture: toggle Stats HUD"),
                            ("R", "Phone Capture: rotate preview 90 deg"),
                            ("Ctrl+Shift+F9", "Phone Capture: save 60s Instant Replay clip"),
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

    fn render_stats_dialog(&mut self, ctx: &egui::Context, stats: &livora_capture::PcStreamStats) {
        let mut open = self.show_stats;
        egui::Window::new("Stats")
            .open(&mut open)
            .resizable(true)
            .collapsible(true)
            .default_size([320.0, 210.0])
            .frame(floating_window_frame())
            .show(ctx, |ui| {
                ui.style_mut().override_text_style = Some(egui::TextStyle::Monospace);
                ui.label(format!("STATE   : {}", stats.last_status));
                ui.label(format!("ENC     : {}", self.effective_encoder_id()));
                ui.label(format!("FPS     : {:.1}", stats.fps));
                ui.label(format!("BITRATE : {:.0} kbps", stats.bitrate_kbps));
                ui.label(format!("DROPPED : {}", stats.dropped_frames));
                ui.label(format!("RAM     : {:.1} MB", self.metrics.process_ram_mb));
                ui.label(format!("CPU     : {:.0}%", self.metrics.cpu_percent));
                ui.label(format!(
                    "SYS RAM : {}/{} MB",
                    self.metrics.ram_used_mb, self.metrics.ram_total_mb
                ));
                ui.label(format!(
                    "GATE    : {}",
                    if self.audio_controls.is_gate_open() { "OPEN" } else { "CLOSED" }
                ));
            });
        self.show_stats = open;
    }
}

fn panel_header(ui: &mut egui::Ui, title: &str, pop_out: &mut bool, hide: &mut bool) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(title).small().strong().color(STONE));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if header_btn(ui, "X").on_hover_text("Hide panel").clicked() {
                *hide = true;
            }
            if header_btn(ui, "Pop").on_hover_text("Pop out as floating window").clicked() {
                *pop_out = true;
            }
        });
    });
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
