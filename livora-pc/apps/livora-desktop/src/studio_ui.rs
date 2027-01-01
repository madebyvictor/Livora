//! Pure OLED Obsidian PC Game Streaming Studio dashboard (Phase 1).
//!
//! Zero emojis, zero pulsing dots, zero mock/fake numbers.
//! Supports real Monitor/Window capture -> NVENC/AMF/QSV/x264 single-encode streaming
//! + local MP4 recording + real WASAPI Loopback/Mic mixer with Noise Gate + DPAPI keys.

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
    // Background thumbnail preview (zero CPU/GPU when paused or in Game Mode)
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
                    let frame = match kind {
                        CaptureSourceKind::Display => mon.and_then(|m| {
                            capture_region_thumbnail(
                                m.x,
                                m.y,
                                m.width as i32,
                                m.height as i32,
                                960,
                            )
                        }),
                        CaptureSourceKind::Window => capture_window_thumbnail(hwnd, 960),
                    };
                    if let Some(f) = frame {
                        *pf.lock() = Some(f);
                    }
                    std::thread::sleep(Duration::from_millis(80)); // ~12 fps lightweight preview
                }
            })
            .ok();

        let status_message = if !probe.ffmpeg_ready {
            "ffmpeg not found on PATH -- install ffmpeg to stream or record".to_string()
        } else {
            format!("Ready  |  Recommended encoder: {}", probe.recommended_id)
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
                self.status_message = "Enable a saved destination (YouTube/Kick/Twitch/Custom) or Record MP4".to_string();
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

        let marble = egui::Color32::from_rgb(245, 243, 238);
        let stone = egui::Color32::from_rgb(143, 139, 132);
        let hairline = egui::Color32::from_rgb(36, 36, 36);
        let onyx = egui::Color32::from_rgb(10, 10, 10);

        // Pull latest lightweight thumbnail frame into GPU texture when preview is active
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

        // Bottom OBS-style 3-column studio dock
        if !self.game_mode {
            egui::TopBottomPanel::bottom("livora_studio_dock")
                .exact_height(250.0)
                .frame(
                    egui::Frame::none()
                        .fill(onyx)
                        .stroke(egui::Stroke::new(1.0_f32, hairline))
                        .inner_margin(12.0),
                )
                .show(ctx, |ui| {
                    ui.columns(3, |cols| {
                        // Column 1: Scenes & Sources
                        self.render_sources_panel(&mut cols[0], marble, stone);
                        // Column 2: Audio Mixer
                        self.render_audio_panel(&mut cols[1], marble, stone);
                        // Column 3: Destinations & Output
                        self.render_output_panel(&mut cols[2], marble, stone);
                    });
                });
        }

        // Center Stage: Live Preview + Stream Controls
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(egui::Color32::BLACK).inner_margin(12.0))
            .show(ctx, |ui| {
                // Action strip at bottom of center stage
                let avail = ui.available_size();
                let preview_h = (avail.y - 52.0).max(120.0);

                ui.allocate_ui(egui::vec2(avail.x, preview_h), |ui| {
                    let rect = ui.max_rect();
                    ui.painter().rect_filled(rect, 6.0, egui::Color32::BLACK);
                    ui.painter().rect_stroke(rect, 6.0, egui::Stroke::new(1.0_f32, hairline));

                    if self.game_mode {
                        ui.centered_and_justified(|ui| {
                            ui.vertical_centered(|ui| {
                                ui.add_space((preview_h * 0.38).max(12.0));
                                ui.label(
                                    egui::RichText::new("GAME MODE ACTIVE")
                                        .size(16.0)
                                        .strong()
                                        .color(marble),
                                );
                                ui.add_space(6.0);
                                ui.label(
                                    egui::RichText::new(
                                        "Preview and dashboard docks paused to keep GPU, VRAM, and RAM free for your game.",
                                    )
                                    .color(stone),
                                );
                                ui.add_space(10.0);
                                if ui.button("Exit Game Mode (F9)").clicked() {
                                    self.toggle_game_mode();
                                }
                            });
                        });
                    } else if self.config.preview_enabled {
                        if let Some(ref tex) = self.preview_tex {
                            let tex_size = tex.size_vec2();
                            let src_aspect = tex_size.x / tex_size.y.max(1.0);
                            let dst_aspect = rect.width() / rect.height().max(1.0);
                            let draw_rect = if dst_aspect > src_aspect {
                                let w = rect.height() * src_aspect;
                                let x = rect.center().x - w * 0.5;
                                egui::Rect::from_min_size(
                                    egui::pos2(x, rect.top() + 1.0),
                                    egui::vec2(w, rect.height() - 2.0),
                                )
                            } else {
                                let h = rect.width() / src_aspect;
                                let y = rect.center().y - h * 0.5;
                                egui::Rect::from_min_size(
                                    egui::pos2(rect.left() + 1.0, y),
                                    egui::vec2(rect.width() - 2.0, h),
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
                                    egui::RichText::new("Select a display or game window to preview")
                                        .color(stone),
                                );
                            });
                        }
                    } else {
                        ui.centered_and_justified(|ui| {
                            ui.label(
                                egui::RichText::new("Preview disabled (saves GPU & RAM while streaming)")
                                    .color(stone),
                            );
                        });
                    }
                });

                ui.add_space(10.0);

                // Clean action bar
                ui.horizontal(|ui| {
                    if stats.is_running {
                        if ui
                            .add_sized([124.0, 32.0], egui::Button::new("Stop"))
                            .clicked()
                        {
                            self.stop_stream();
                        }
                    } else {
                        if ui
                            .add_sized(
                                [124.0, 32.0],
                                egui::Button::new(
                                    egui::RichText::new("Go Live")
                                        .color(egui::Color32::BLACK)
                                        .strong(),
                                )
                                .fill(marble),
                            )
                            .clicked()
                        {
                            self.start_stream_or_record(false);
                        }
                        if ui
                            .add_sized([110.0, 32.0], egui::Button::new("Record MP4 (F8)"))
                            .clicked()
                        {
                            self.start_stream_or_record(true);
                        }
                    }

                    if ui
                        .add_sized(
                            [110.0, 32.0],
                            egui::Button::new(if self.config.preview_enabled {
                                "Hide Preview"
                            } else {
                                "Show Preview"
                            }),
                        )
                        .clicked()
                    {
                        self.toggle_preview();
                    }

                    if ui
                        .add_sized([104.0, 32.0], egui::Button::new("Open Videos"))
                        .clicked()
                    {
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
                    ui.label(egui::RichText::new(status_line).color(stone).small());
                });
            });
    }

    fn render_sources_panel(&mut self, ui: &mut egui::Ui, marble: egui::Color32, stone: egui::Color32) {
        egui::ScrollArea::vertical().id_salt("sources_scroll").show(ui, |ui| {
            ui.label(egui::RichText::new("SCENES & SOURCES").small().color(stone));
            ui.add_space(6.0);

            // Scenes
            ui.horizontal_wrapped(|ui| {
                let scene_names: Vec<(String, CaptureSourceKind)> = self
                    .config
                    .scenes
                    .iter()
                    .map(|s| (s.name.clone(), s.source_kind))
                    .collect();
                for (name, kind) in scene_names {
                    let selected = self.config.active_scene == name;
                    if ui.selectable_label(selected, &name).clicked() {
                        self.config.active_scene = name;
                        self.config.source_kind = kind;
                        self.config.save();
                    }
                }
            });

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui
                    .selectable_label(self.config.source_kind == CaptureSourceKind::Display, "Display")
                    .clicked()
                {
                    self.config.source_kind = CaptureSourceKind::Display;
                    self.config.save();
                }
                if ui
                    .selectable_label(self.config.source_kind == CaptureSourceKind::Window, "Game Window")
                    .clicked()
                {
                    self.config.source_kind = CaptureSourceKind::Window;
                    self.refresh_sources();
                    self.config.save();
                }
                if ui.small_button("Refresh").clicked() {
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
                        .width(ui.available_width() - 8.0)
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
                        "Use DXGI GPU Capture (ddagrab)"
                    } else {
                        "DXGI ddagrab unavailable (using GDI)"
                    };
                    ui.add_enabled_ui(self.probe.has_ddagrab, |ui| {
                        if ui
                            .checkbox(&mut self.config.prefer_dxgi, dxgi_label)
                            .changed()
                        {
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
                        .width(ui.available_width() - 8.0)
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

            ui.add_space(8.0);
            ui.label(
                egui::RichText::new(format!(
                    "RAM: {:.1} MB  |  System: {}/{} MB  |  CPU: {:.0}%",
                    self.metrics.process_ram_mb,
                    self.metrics.ram_used_mb,
                    self.metrics.ram_total_mb,
                    self.metrics.cpu_percent
                ))
                .color(marble)
                .small(),
            );
        });
    }

    fn render_audio_panel(&mut self, ui: &mut egui::Ui, marble: egui::Color32, stone: egui::Color32) {
        egui::ScrollArea::vertical().id_salt("audio_scroll").show(ui, |ui| {
            ui.label(egui::RichText::new("AUDIO MIXER").small().color(stone));
            ui.add_space(6.0);

            let mut restart_needed = false;

            // Desktop / Game Audio (WASAPI Loopback)
            ui.horizontal(|ui| {
                if ui
                    .checkbox(&mut self.config.desktop_audio_enabled, "Desktop / Game")
                    .changed()
                {
                    restart_needed = true;
                    self.config.save();
                }
                if ui
                    .checkbox(&mut self.config.desktop_muted, "Mute")
                    .changed()
                {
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
                    .fill(marble),
            );
            if let Some(ref cap) = self.audio_capture {
                if !cap.desktop_device_label.is_empty() {
                    ui.label(egui::RichText::new(&cap.desktop_device_label).small().color(stone));
                }
            }

            ui.add_space(8.0);

            // PC Microphone (WASAPI Input)
            ui.horizontal(|ui| {
                if ui
                    .checkbox(&mut self.config.mic_audio_enabled, "Microphone")
                    .changed()
                {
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
                    ui.label(egui::RichText::new(&cap.mic_device_label).small().color(stone));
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
        });
    }

    fn render_output_panel(&mut self, ui: &mut egui::Ui, marble: egui::Color32, stone: egui::Color32) {
        egui::ScrollArea::vertical().id_salt("output_scroll").show(ui, |ui| {
            ui.label(egui::RichText::new("DESTINATIONS & OUTPUT").small().color(stone));
            ui.add_space(6.0);

            // Platform selector tabs
            ui.horizontal(|ui| {
                for p in PlatformId::ALL {
                    let saved = self
                        .config
                        .destinations
                        .get(&p)
                        .is_some_and(|d| d.has_key());
                    let label = if saved {
                        format!("{}*", p.label())
                    } else {
                        p.label().to_string()
                    };
                    if ui
                        .selectable_label(self.selected_platform == p, label)
                        .clicked()
                    {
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
                        ui.label(egui::RichText::new("Key saved (DPAPI)").small().color(marble));
                    }
                });
                ui.add(
                    egui::TextEdit::singleline(&mut self.draft_url)
                        .hint_text("rtmps://...")
                        .desired_width(ui.available_width() - 8.0),
                );
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.draft_key)
                            .password(!self.show_key_text)
                            .hint_text("Stream key (encrypted)")
                            .desired_width((ui.available_width() - 108.0).max(80.0)),
                    );
                    if ui.small_button(if self.show_key_text { "Hide" } else { "Show" }).clicked() {
                        self.show_key_text = !self.show_key_text;
                    }
                    if ui.small_button("Save").clicked() {
                        dest.url = self.draft_url.trim().to_string();
                        if !self.draft_key.trim().is_empty() {
                            dest.set_stream_key(&self.draft_key);
                            dest.enabled = true;
                        }
                        self.draft_key.clear();
                        need_save = true;
                        self.status_message = format!("Saved {} credentials (DPAPI encrypted)", self.selected_platform.label());
                    }
                });
                if dest.has_key() && ui.small_button("Clear Key").clicked() {
                    dest.encrypted_key_hex.clear();
                    dest.enabled = false;
                    need_save = true;
                }
            }
            if need_save {
                self.config.save();
            }

            ui.add_space(6.0);
            ui.separator();
            ui.add_space(4.0);

            // Encoder + Output presets
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Encoder:").small().color(stone));
                let cur_enc = if self.config.encoder_id == "auto" {
                    format!("Auto ({})", self.probe.recommended_id)
                } else {
                    self.config.encoder_id.clone()
                };
                egui::ComboBox::from_id_salt("enc_pick")
                    .selected_text(cur_enc)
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
            });

            ui.horizontal(|ui| {
                let res_label = if self.config.output_width == 0 {
                    "Native".to_string()
                } else {
                    format!("{}x{}", self.config.output_width, self.config.output_height)
                };
                egui::ComboBox::from_id_salt("res_pick")
                    .selected_text(res_label)
                    .width(96.0)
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
                    if ui
                        .selectable_label(self.config.fps == fps, format!("{fps}f"))
                        .clicked()
                    {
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
        });
    }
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
