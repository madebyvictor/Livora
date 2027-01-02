//! Livora 2.0 Windows desktop receiver (M1-M4).
//!
//! Includes:
//! - M1: `wgpu` BT.709 NV12 -> RGB preview, live FPS/RTT/decode/bitrate HUD, USB/LAN helpers
//! - M2: Spout2 OBS bridge toggle, Camera2 facecam controls, real Game/Mic peak level meters
//! - M3: 0% CPU MP4 recording, 60s instant replay buffer + global `Ctrl+Shift+F9` hotkey,
//!       and zero-reencode RTMP/RTMPS/SRT multistream fan-out
//! - M4: Windows 11 Virtual Camera shared-memory bridge + real OS/COM status probe

mod engine_client;
mod nv12_renderer;
mod studio_ui;

use eframe::egui;
use livora_audio::AudioTrack;
use livora_core::{ConnectionState, ReceiverEngine, UsbDeviceState};
use livora_protocol::{ControlMessage, DEFAULT_PORT};
use livora_record::StreamTarget;
use nv12_renderer::livora_video_types::{parse_color_params, Nv12Upload};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;
use studio_ui::{nav_tab, pill_button, PcStudioState, BASALT, BASALT_HOVER, HAIRLINE, MARBLE, OBSIDIAN, ONYX, STONE, STRONG_LINE};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AppMode {
    PcStudio,
    PhoneCapture,
}

#[cfg(windows)]
fn spawn_replay_hotkey_listener(flag: Arc<AtomicBool>) {
    const MOD_CONTROL: u32 = 0x0002;
    const MOD_SHIFT: u32 = 0x0004;
    const VK_F9: u32 = 0x78;
    const WM_HOTKEY: u32 = 0x0312;
    const HOTKEY_ID: i32 = 1;

    #[repr(C)]
    struct Msg {
        hwnd: *mut core::ffi::c_void,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        pt_x: i32,
        pt_y: i32,
    }

    #[link(name = "user32")]
    extern "system" {
        fn RegisterHotKey(hwnd: *mut core::ffi::c_void, id: i32, fs_modifiers: u32, vk: u32) -> i32;
        fn UnregisterHotKey(hwnd: *mut core::ffi::c_void, id: i32) -> i32;
        fn GetMessageW(msg: *mut Msg, hwnd: *mut core::ffi::c_void, min: u32, max: u32) -> i32;
    }

    std::thread::Builder::new()
        .name("livora-hotkey".to_string())
        .spawn(move || unsafe {
            if RegisterHotKey(std::ptr::null_mut(), HOTKEY_ID, MOD_CONTROL | MOD_SHIFT, VK_F9) == 0
            {
                tracing::warn!("[WARN] Could not register global hotkey Ctrl+Shift+F9");
                return;
            }
            tracing::info!("[INFO] Global replay hotkey registered: Ctrl+Shift+F9");
            let mut msg: Msg = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                if msg.message == WM_HOTKEY && msg.wparam == HOTKEY_ID as usize {
                    flag.store(true, Ordering::Release);
                }
            }
            UnregisterHotKey(std::ptr::null_mut(), HOTKEY_ID);
        })
        .ok();
}

struct LivoraDesktopApp {
    mode: AppMode,
    studio: PcStudioState,
    engine: Option<ReceiverEngine>,
    port_text: String,
    prefer_hw_decode: bool,
    auto_usb_enabled: bool,
    show_controls: bool,
    show_hud: bool,
    show_guide: bool,
    show_close_confirm: bool,
    allow_close_now: bool,
    is_fullscreen: bool,
    is_maximized: bool,
    did_initial_fit: bool,
    saved_window_pos: Option<egui::Pos2>,
    saved_window_size: Option<egui::Vec2>,
    rotation_steps: u32,
    spout_enabled: bool,
    vcam_enabled: bool,
    cam_zoom: f32,
    cam_ev: i32,
    cam_torch: bool,
    cam_facing: String,
    targets: Vec<StreamTarget>,
    new_target_name: String,
    new_target_url: String,
    new_target_key: String,
    next_target_id: u64,
    replay_hotkey_triggered: Arc<AtomicBool>,
    last_generation: u64,
    last_frame_dims: (u32, u32),
    cached_upload: Option<Nv12Upload>,
    render_frames: u64,
    render_fps: f32,
    render_fps_tick: Instant,
    local_ips: Vec<(String, String)>,
}

impl LivoraDesktopApp {
    fn install_system_fonts(ctx: &egui::Context) {
        #[cfg(windows)]
        {
            let mut fonts = egui::FontDefinitions::default();
            let mut loaded_any = false;
            for (name, path) in [
                ("segoe_ui", r"C:\Windows\Fonts\segoeui.ttf"),
                ("segoe_sym", r"C:\Windows\Fonts\seguisym.ttf"),
            ] {
                if let Ok(bytes) = std::fs::read(path) {
                    fonts
                        .font_data
                        .insert(name.to_owned(), egui::FontData::from_owned(bytes));
                    if let Some(fam) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
                        fam.push(name.to_owned());
                    }
                    if let Some(fam) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
                        fam.push(name.to_owned());
                    }
                    loaded_any = true;
                }
            }
            if loaded_any {
                ctx.set_fonts(fonts);
            }
        }
        #[cfg(not(windows))]
        let _ = ctx;
    }

    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        nv12_renderer::init_gpu_state(cc);
        Self::install_system_fonts(&cc.egui_ctx);

        let mut visuals = egui::Visuals::dark();
        // NOTE: Do NOT set override_text_color here -- it overrides selected button black text
        // and creates unreadable white-on-white pills!
        visuals.panel_fill = ONYX;
        visuals.window_fill = ONYX;
        visuals.faint_bg_color = BASALT;
        visuals.extreme_bg_color = OBSIDIAN;
        visuals.window_stroke = egui::Stroke::new(1.0_f32, HAIRLINE);
        visuals.selection.bg_fill = MARBLE;
        visuals.selection.stroke = egui::Stroke::new(1.0_f32, OBSIDIAN);
        visuals.widgets.noninteractive.bg_fill = ONYX;
        visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, HAIRLINE);
        visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0_f32, MARBLE);
        visuals.widgets.inactive.bg_fill = BASALT;
        visuals.widgets.inactive.weak_bg_fill = BASALT;
        visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, HAIRLINE);
        visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0_f32, MARBLE);
        visuals.widgets.inactive.rounding = egui::Rounding::same(5.0);
        visuals.widgets.hovered.bg_fill = BASALT_HOVER;
        visuals.widgets.hovered.weak_bg_fill = BASALT_HOVER;
        visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, STRONG_LINE);
        visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.0_f32, MARBLE);
        visuals.widgets.hovered.rounding = egui::Rounding::same(5.0);
        visuals.widgets.active.bg_fill = MARBLE;
        visuals.widgets.active.weak_bg_fill = MARBLE;
        visuals.widgets.active.bg_stroke = egui::Stroke::new(1.0_f32, MARBLE);
        visuals.widgets.active.fg_stroke = egui::Stroke::new(1.0_f32, OBSIDIAN);
        visuals.widgets.active.rounding = egui::Rounding::same(5.0);
        cc.egui_ctx.set_visuals(visuals);

        let replay_hotkey_triggered = Arc::new(AtomicBool::new(false));
        #[cfg(windows)]
        spawn_replay_hotkey_listener(Arc::clone(&replay_hotkey_triggered));

        Self {
            mode: AppMode::PcStudio,
            studio: PcStudioState::new(),
            // Lazy-init Phone Capture ReceiverEngine only when the user switches to Phone Capture
            // so PC Studio keeps RAM & background threads minimal during AAA games!
            engine: None,
            port_text: DEFAULT_PORT.to_string(),
            prefer_hw_decode: true,
            auto_usb_enabled: true,
            show_controls: false, // Clean Capture Card view by default
            show_hud: false,
            show_guide: false,
            show_close_confirm: false,
            allow_close_now: false,
            is_fullscreen: false,
            is_maximized: false,
            did_initial_fit: false,
            saved_window_pos: None,
            saved_window_size: None,
            rotation_steps: 0,
            spout_enabled: false,
            vcam_enabled: false,
            cam_zoom: 1.0,
            cam_ev: 0,
            cam_torch: false,
            cam_facing: "front".to_string(),
            targets: Vec::new(),
            new_target_name: String::new(),
            new_target_url: String::new(),
            new_target_key: String::new(),
            next_target_id: 1,
            replay_hotkey_triggered,
            last_generation: 0,
            last_frame_dims: (0, 0),
            cached_upload: None,
            render_frames: 0,
            render_fps: 0.0,
            render_fps_tick: Instant::now(),
            local_ips: Vec::new(),
        }
    }

    fn ensure_phone_engine(&mut self) -> &mut ReceiverEngine {
        if self.engine.is_none() {
            let mut eng = ReceiverEngine::new();
            self.local_ips = eng
                .local_ips()
                .into_iter()
                .map(|i| (i.name, i.ip))
                .collect();
            eng.start(DEFAULT_PORT, self.prefer_hw_decode);
            self.engine = Some(eng);
        }
        self.engine.as_mut().unwrap()
    }

    fn pull_latest_frame(&mut self) -> Option<Nv12Upload> {
        let eng = self.engine.as_ref()?;
        let slot_arc = eng.frame_slot();
        let mut slot = slot_arc.lock();
        if slot.generation != self.last_generation {
            self.last_generation = slot.generation;
            if let Some(frame) = slot.frame.take() {
                self.last_frame_dims = (frame.width, frame.height);
                let (matrix_mode, full_range) =
                    parse_color_params(&slot.color_standard, &slot.color_range);
                let upload = nv12_renderer::arc_upload(
                    frame.width,
                    frame.height,
                    frame.y,
                    frame.uv,
                    slot.generation,
                    matrix_mode,
                    full_range,
                    self.rotation_steps,
                );
                self.cached_upload = Some(upload.clone());
                return Some(upload);
            } else {
                // Disconnected: clear ghost frame cleanly.
                self.last_frame_dims = (0, 0);
                self.cached_upload = None;
                return None;
            }
        }
        if let Some(ref mut up) = self.cached_upload {
            up.rotation_steps = self.rotation_steps;
        }
        self.cached_upload.clone()
    }
}

impl eframe::App for LivoraDesktopApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.replay_hotkey_triggered.swap(false, Ordering::AcqRel) {
            if let Some(ref eng) = self.engine {
                eng.save_replay_clip();
            }
        }
        let typing = ctx.wants_keyboard_input();
        if ctx.input(|i| i.key_pressed(egui::Key::F1)) && !typing {
            self.show_guide = !self.show_guide;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::F11)) && !typing {
            self.is_fullscreen = !self.is_fullscreen;
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.is_fullscreen));
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && !typing {
            if self.show_guide {
                self.show_guide = false;
            } else if self.is_fullscreen {
                self.is_fullscreen = false;
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            }
        }
        if self.mode == AppMode::PcStudio && !typing {
            if ctx.input(|i| i.key_pressed(egui::Key::F9)) {
                self.studio.toggle_game_mode();
            }
            if ctx.input(|i| i.key_pressed(egui::Key::F10) && i.modifiers.ctrl && i.modifiers.shift) {
                self.studio.save_pc_replay_clip();
            }
            if ctx.input(|i| i.key_pressed(egui::Key::F8)) {
                let st = self.studio.engine.stats();
                if st.is_running && !st.is_streaming {
                    self.studio.stop_stream();
                } else if !st.is_running {
                    self.studio.start_stream_or_record(true);
                }
            }
        }
        // Guard against accidental close while live streaming or recording!
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close_now {
            let active = self.studio.engine.is_running()
                || self.studio.has_pending_reconnect()
                || self.studio.is_engine_streaming()
                || self.engine.as_ref().is_some_and(|e| {
                    let s = e.telemetry();
                    s.is_recording || s.state == ConnectionState::Streaming
                });
            if active {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.show_close_confirm = true;
            }
        }
        if self.show_close_confirm {
            let engine_live = self.studio.is_engine_streaming();
            egui::Window::new("Confirm Exit")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .frame(
                    egui::Frame::none()
                        .fill(ONYX)
                        .stroke(egui::Stroke::new(1.0_f32, STRONG_LINE))
                        .rounding(6.0)
                        .inner_margin(16.0),
                )
                .show(ctx, |ui| {
                    ui.label(egui::RichText::new("A stream or recording is currently active.").color(MARBLE).strong());
                    let sub = if engine_live {
                        "Keep Engine Live closes only this UI while livora-engine keeps broadcasting."
                    } else {
                        "Closing now stops all outputs cleanly."
                    };
                    ui.label(egui::RichText::new(sub).small().color(STONE));
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if pill_button(ui, "Cancel", false).clicked() {
                            self.show_close_confirm = false;
                        }
                        if engine_live && pill_button(ui, "Keep Engine Live", false).clicked() {
                            self.studio.stop_stream();
                            if let Some(ref mut eng) = self.engine {
                                eng.stop();
                            }
                            self.allow_close_now = true;
                            self.show_close_confirm = false;
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        if pill_button(ui, "Stop & Exit", true).clicked() {
                            self.studio.stop_stream();
                            if engine_live {
                                let _ = engine_client::send_engine_command(
                                    livora_ipc::EngineCommand::StopStream,
                                );
                            }
                            if let Some(ref mut eng) = self.engine {
                                eng.stop();
                            }
                            self.allow_close_now = true;
                            self.show_close_confirm = false;
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    });
                });
        }
        if self.mode == AppMode::PhoneCapture && !typing {
            if ctx.input(|i| i.key_pressed(egui::Key::H)) {
                self.show_hud = !self.show_hud;
            }
            if ctx.input(|i| i.key_pressed(egui::Key::Tab)) {
                self.show_controls = !self.show_controls;
            }
            if ctx.input(|i| i.key_pressed(egui::Key::R)) {
                self.rotation_steps = (self.rotation_steps + 1) % 4;
            }
        }

        // Fit cleanly inside real Windows work area (above taskbar) on first frame
        if !self.did_initial_fit {
            self.did_initial_fit = true;
            if let Some((wx, wy, ww, wh)) = livora_capture::get_work_area() {
                let ppp = ctx.pixels_per_point().max(1.0);
                let work_w = ww as f32 / ppp;
                let work_h = wh as f32 / ppp;
                let target_w = (work_w * 0.90).clamp(860.0, 1220.0).min(work_w);
                let target_h = (work_h * 0.90).clamp(520.0, 720.0).min(work_h);
                let px = (wx as f32 / ppp) + (work_w - target_w) * 0.5;
                let py = (wy as f32 / ppp) + (work_h - target_h) * 0.5;
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(target_w, target_h)));
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(px, py)));
            }
        }

        // Single unified frameless OLED title bar (ZERO click-stealing over buttons!)
        let title_bar_h = 34.0;
        let mut toggle_maximize = false;
        egui::TopBottomPanel::top("livora_top_bar")
            .exact_height(title_bar_h)
            .frame(
                egui::Frame::none()
                    .fill(OBSIDIAN)
                    .stroke(egui::Stroke::new(1.0_f32, HAIRLINE))
                    .inner_margin(egui::Margin::symmetric(10.0, 0.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    // Exact vector "The Bridge" emblem matching Android ic_stream_notification.xml
                    draw_bridge_emblem(ui, 18.0, MARBLE);
                    ui.add_space(2.0);
                    ui.label(
                        egui::RichText::new("LIVORA")
                            .strong()
                            .color(MARBLE)
                            .size(12.5),
                    );
                    ui.add_space(10.0);

                    // Minimal underline mode tabs (clean, no bulky white pills)
                    if nav_tab(ui, "Studio", self.mode == AppMode::PcStudio).clicked() {
                        self.mode = AppMode::PcStudio;
                    }
                    if nav_tab(ui, "Phone", self.mode == AppMode::PhoneCapture).clicked() {
                        self.mode = AppMode::PhoneCapture;
                        self.ensure_phone_engine();
                    }

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(4.0);

                    // Clean clickable menu buttons (isolated from drag handle!)
                    ui.menu_button(egui::RichText::new("File").color(STONE).size(11.5), |ui| {
                        if ui.button("Open Recordings").clicked() {
                            let dir = if self.mode == AppMode::PhoneCapture {
                                self.engine
                                    .as_ref()
                                    .map(|e| e.recordings_dir().clone())
                                    .unwrap_or_else(|| self.studio.active_recordings_dir())
                            } else {
                                self.studio.active_recordings_dir()
                            };
                            let _ = std::fs::create_dir_all(&dir);
                            #[cfg(windows)]
                            let _ = std::process::Command::new("explorer").arg(dir).spawn();
                            ui.close_menu();
                        }
                        if ui.button("Refresh Sources").clicked() {
                            self.studio.refresh_sources();
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button("Exit").clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    });
                    if self.mode == AppMode::PcStudio {
                        ui.menu_button(egui::RichText::new("Panels").color(STONE).size(11.5), |ui| {
                            for id in livora_capture::PanelId::ALL {
                                let mut vis = self.studio.config.is_panel_visible(id);
                                let pl = self.studio.config.panel_placement(id);
                                let tag = match pl {
                                    livora_capture::PanelPlacement::Center => "Center",
                                    livora_capture::PanelPlacement::Left => "Left",
                                    livora_capture::PanelPlacement::Right => "Right",
                                    livora_capture::PanelPlacement::Bottom => "Bottom",
                                    livora_capture::PanelPlacement::Float => "Float",
                                    livora_capture::PanelPlacement::OsWindow => "OS Win",
                                };
                                if ui.checkbox(&mut vis, format!("{}  ({})", id.short_label(), tag)).changed() {
                                    self.studio.toggle_panel(id);
                                }
                            }
                            ui.separator();
                            ui.label(egui::RichText::new("Workspace Layouts").small().color(STONE));
                            for preset in livora_capture::LayoutPreset::ALL {
                                if ui.button(preset.label()).clicked() {
                                    self.studio.apply_layout_preset(preset);
                                    ui.close_menu();
                                }
                            }
                            ui.separator();
                            if ui.button("Save Custom Layout").clicked() {
                                self.studio.save_custom_layout();
                                ui.close_menu();
                            }
                            if self.studio.config.saved_custom_layout.is_some()
                                && ui.button("Load Custom Layout").clicked()
                            {
                                self.studio.load_custom_layout();
                                ui.close_menu();
                            }
                            ui.separator();
                            ui.label(egui::RichText::new("UI Scale").small().color(STONE));
                            ui.horizontal(|ui| {
                                for (sc, lbl) in [(0.85_f32, "85%"), (1.0, "100%"), (1.15, "115%"), (1.25, "125%")] {
                                    if ui.selectable_label((self.studio.config.ui_scale - sc).abs() < 0.04, lbl).clicked() {
                                        self.studio.config.ui_scale = sc;
                                        self.studio.config.save();
                                    }
                                }
                            });
                            ui.separator();
                            if ui.button("Pop All to OS Windows").clicked() {
                                self.studio.pop_all_to_os_windows();
                                ui.close_menu();
                            }
                            if ui.button("Dock All Back").clicked() {
                                self.studio.dock_all_back();
                                ui.close_menu();
                            }
                        });
                        ui.menu_button(egui::RichText::new("Tools").color(STONE).size(11.5), |ui| {
                            for id in [
                                livora_capture::PanelId::Health,
                                livora_capture::PanelId::Presets,
                                livora_capture::PanelId::Scenes,
                                livora_capture::PanelId::Console,
                                livora_capture::PanelId::Stats,
                            ] {
                                let mut vis = self.studio.config.is_panel_visible(id);
                                if ui.checkbox(&mut vis, id.label()).clicked() {
                                    self.studio.toggle_panel(id);
                                    ui.close_menu();
                                }
                            }
                            ui.separator();
                            if ui.button("Record 3s Quality Test").clicked() {
                                self.studio.start_test_recording_3s();
                                ui.close_menu();
                            }
                            ui.separator();
                            if ui.button("About Livora").clicked() {
                                self.studio.show_panel(livora_capture::PanelId::About);
                                ui.close_menu();
                            }
                        });
                        if ui.add(egui::Button::new(egui::RichText::new("Settings").color(STONE).size(11.5)).fill(egui::Color32::TRANSPARENT).stroke(egui::Stroke::NONE)).clicked() {
                            self.studio.toggle_panel(livora_capture::PanelId::Settings);
                        }
                    }
                    if ui.add(egui::Button::new(egui::RichText::new("Guide").color(STONE).size(11.5)).fill(egui::Color32::TRANSPARENT).stroke(egui::Stroke::NONE)).clicked() {
                        self.show_guide = !self.show_guide;
                    }

                    // Compute exact right cluster width so ONLY the empty middle spacer drags the window!
                    let right_cluster_w = if self.mode == AppMode::PcStudio { 385.0 } else { 126.0 };
                    let spacer_w = (ui.available_width() - right_cluster_w).max(20.0);
                    let (drag_rect, drag_resp) = ui.allocate_exact_size(egui::vec2(spacer_w, title_bar_h), egui::Sense::click_and_drag());
                    let _ = drag_rect;
                    if drag_resp.drag_started() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                    }
                    if drag_resp.double_clicked() {
                        toggle_maximize = true;
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // Native-style crisp vector Windows 11 window buttons (ZERO ASCII _ / [ ] / X!)
                        if draw_win_button(ui, WinBtnKind::Close).clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        if draw_win_button(ui, if self.is_maximized { WinBtnKind::Restore } else { WinBtnKind::Maximize }).clicked() {
                            toggle_maximize = true;
                        }
                        if draw_win_button(ui, WinBtnKind::Minimize).clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                        }

                        if self.mode == AppMode::PcStudio {
                            ui.add_space(6.0);
                            if pill_button(
                                ui,
                                if self.studio.game_mode { "Exit Game" } else { "Game Mode" },
                                self.studio.game_mode,
                            )
                            .clicked()
                            {
                                self.studio.toggle_game_mode();
                            }
                            ui.add_space(6.0);
                            let m = &self.studio.metrics;
                            ui.label(
                                egui::RichText::new(format!(
                                    "{:.0} MB  ·  {:.0}%  ·  {}",
                                    m.process_ram_mb,
                                    m.cpu_percent,
                                    self.studio.effective_encoder_id()
                                ))
                                .size(11.0)
                                .color(STONE),
                            );
                        }
                    });
                });
            });

        // Custom work-area maximize toggle (NEVER covers the Windows taskbar!)
        if toggle_maximize {
            if self.is_maximized {
                self.is_maximized = false;
                if let (Some(pos), Some(sz)) = (self.saved_window_pos, self.saved_window_size) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos));
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(sz));
                }
            } else {
                let info = ctx.input(|i| i.viewport().clone());
                self.saved_window_pos = info.outer_rect.map(|r| r.min);
                self.saved_window_size = info.inner_rect.map(|r| r.size());
                if let Some((wx, wy, ww, wh)) = livora_capture::get_work_area() {
                    let ppp = ctx.pixels_per_point().max(1.0);
                    ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(wx as f32 / ppp, wy as f32 / ppp)));
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(ww as f32 / ppp, wh as f32 / ppp)));
                    self.is_maximized = true;
                }
            }
        }

        // Apply live user UI scale smoothly only when changed
        let desired_scale = self.studio.config.ui_scale.clamp(0.8, 1.35);
        if (ctx.zoom_factor() - desired_scale).abs() > 0.01 {
            ctx.set_zoom_factor(desired_scale);
        }

        // Full 8-edge/corner frameless window resize handles (N, S, E, W, NW, NE, SW, SE)
        if !self.is_fullscreen && !self.is_maximized {
            let sr = ctx.screen_rect();
            let t = 4.0_f32;
            let c = 12.0_f32;
            let ne_c = 6.0_f32;
            // Exclude top-right Close button hit area so resize corners never steal Close clicks.
            let zones = [
                ("rz_n", egui::Rect::from_min_max(egui::pos2(sr.left() + c, sr.top()), egui::pos2((sr.right() - 40.0).max(sr.left() + c), sr.top() + t)), egui::CursorIcon::ResizeVertical, egui::ResizeDirection::North),
                ("rz_s", egui::Rect::from_min_max(egui::pos2(sr.left() + c, sr.bottom() - t), egui::pos2(sr.right() - c, sr.bottom())), egui::CursorIcon::ResizeVertical, egui::ResizeDirection::South),
                ("rz_w", egui::Rect::from_min_max(egui::pos2(sr.left(), sr.top() + c), egui::pos2(sr.left() + t, sr.bottom() - c)), egui::CursorIcon::ResizeHorizontal, egui::ResizeDirection::West),
                ("rz_e", egui::Rect::from_min_max(egui::pos2(sr.right() - t, sr.top() + c), egui::pos2(sr.right(), sr.bottom() - c)), egui::CursorIcon::ResizeHorizontal, egui::ResizeDirection::East),
                ("rz_nw", egui::Rect::from_min_max(sr.left_top(), sr.left_top() + egui::vec2(c, c)), egui::CursorIcon::ResizeNwSe, egui::ResizeDirection::NorthWest),
                ("rz_ne", egui::Rect::from_min_max(egui::pos2(sr.right() - ne_c, sr.top()), egui::pos2(sr.right(), sr.top() + ne_c)), egui::CursorIcon::ResizeNeSw, egui::ResizeDirection::NorthEast),
                ("rz_sw", egui::Rect::from_min_max(egui::pos2(sr.left(), sr.bottom() - c), egui::pos2(sr.left() + c, sr.bottom())), egui::CursorIcon::ResizeNeSw, egui::ResizeDirection::SouthWest),
                ("rz_se", egui::Rect::from_min_max(sr.right_bottom() - egui::vec2(c, c), sr.right_bottom()), egui::CursorIcon::ResizeNwSe, egui::ResizeDirection::SouthEast),
            ];
            for (id_s, zrect, cursor, dir) in zones {
                if zrect.width() <= 0.0 || zrect.height() <= 0.0 {
                    continue;
                }
                egui::Area::new(egui::Id::new(id_s))
                    .order(egui::Order::Foreground)
                    .fixed_pos(zrect.min)
                    .show(ctx, |ui| {
                        let (r, resp) = ui.allocate_exact_size(zrect.size(), egui::Sense::drag());
                        if id_s == "rz_se" {
                            ui.painter().line_segment(
                                [r.left_bottom() + egui::vec2(5.0, -2.0), r.right_top() + egui::vec2(-2.0, 5.0)],
                                egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(56, 56, 56)),
                            );
                        }
                        if resp.hovered() {
                            ctx.set_cursor_icon(cursor);
                        }
                        if resp.drag_started() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
                        }
                    });
            }
        }

        if self.mode == AppMode::PcStudio {
            let animating = self.studio.render(ctx);
            if self.show_guide {
                render_guide_modal(ctx, &mut self.show_guide);
            }
            // In Game Mode, repaint once per second to save GPU/CPU for AAA games.
            // While micro-animations or drag reflow run, repaint every frame for silky 60-144 fps!
            if animating && !self.studio.game_mode {
                ctx.request_repaint();
            } else {
                let delay_ms = if self.studio.game_mode {
                    1000
                } else if self.studio.config.is_panel_visible(livora_capture::PanelId::Preview) {
                    (1000 / self.studio.config.preview_fps.clamp(15, 60)).max(16) as u64
                } else {
                    200
                };
                ctx.request_repaint_after(std::time::Duration::from_millis(delay_ms));
            }
            return;
        }

        // Lazy-ensure Phone Capture engine exists once we enter Phone Capture mode
        self.ensure_phone_engine();
        self.render_frames += 1;
        let dt = self.render_fps_tick.elapsed().as_secs_f32();
        if dt >= 0.5 {
            self.render_fps = self.render_frames as f32 / dt;
            self.render_frames = 0;
            self.render_fps_tick = Instant::now();
        }
        let snap = self.engine.as_ref().unwrap().telemetry();
        let audio = self.engine.as_ref().unwrap().audio_controls();
        let phone_port = self.engine.as_ref().unwrap().port();
        if let Some(ref caps) = snap.camera_caps {
            if self.cam_facing.is_empty() && !caps.active_facing.is_empty() {
                self.cam_facing = caps.active_facing.clone();
            }
        }

        if self.show_controls {
        egui::SidePanel::left("livora_controls")
            .resizable(false)
            .exact_width(292.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new("LIVORA")
                            .size(16.0)
                            .strong()
                            .color(egui::Color32::from_rgb(245, 243, 238)),
                    );
                    ui.label(
                        egui::RichText::new("USB Capture Card & Streaming")
                            .small()
                            .color(egui::Color32::from_rgb(143, 139, 132)),
                    );
                    ui.add_space(4.0);
                    ui.separator();

                    // Connection
                    let state_label = match &snap.state {
                        ConnectionState::Stopped => "Stopped".to_string(),
                        ConnectionState::Listening(a) => format!("Listening  {a}"),
                        ConnectionState::Connected(p) => format!("Connected  {p}"),
                        ConnectionState::Streaming => "Live".to_string(),
                        ConnectionState::Error(e) => format!("Error: {e}"),
                    };
                    ui.label(
                        egui::RichText::new(state_label)
                            .color(egui::Color32::from_rgb(245, 243, 238))
                            .strong(),
                    );

                    ui.horizontal(|ui| {
                        ui.label("Port:");
                        ui.add(egui::TextEdit::singleline(&mut self.port_text).desired_width(64.0));
                        if self.engine.as_ref().unwrap().is_running() {
                            if ui.button("Restart").clicked() {
                                if let Ok(p) = self.port_text.trim().parse::<u16>() {
                                    self.engine.as_mut().unwrap().start(p, self.prefer_hw_decode);
                                }
                            }
                            if ui.button("Stop").clicked() {
                                self.engine.as_mut().unwrap().stop();
                            }
                        } else if ui.button("Listen").clicked() {
                            if let Ok(p) = self.port_text.trim().parse::<u16>() {
                                self.engine.as_mut().unwrap().start(p, self.prefer_hw_decode);
                            }
                        }
                    });
                    ui.checkbox(&mut self.prefer_hw_decode, "Prefer D3D11VA HW Decode");
                    ui.checkbox(&mut self.show_hud, "Show Latency / FPS HUD (H)");
                    if ui
                        .checkbox(&mut self.auto_usb_enabled, "Auto Plug-and-Play USB")
                        .changed()
                    {
                        self.engine.as_ref().unwrap().set_auto_usb_enabled(self.auto_usb_enabled);
                    }

                    if ui.button("Re-run adb reverse (USB)").clicked() {
                        self.engine.as_ref().unwrap().trigger_adb_reverse();
                    }
                    if !snap.adb_status.is_empty() {
                        ui.label(egui::RichText::new(&snap.adb_status).small());
                    }

                    ui.collapsing("Local LAN IPs", |ui| {
                        if self.local_ips.is_empty() {
                            ui.label(egui::RichText::new("No LAN IPv4 detected").small());
                        } else {
                            for (name, ip) in &self.local_ips {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new(format!("{ip}:{phone_port}"))
                                            .monospace()
                                            .small(),
                                    );
                                    if ui.small_button("Copy").clicked() {
                                        ui.ctx().copy_text(format!("{ip}:{phone_port}"));
                                    }
                                });
                                ui.label(egui::RichText::new(name).small());
                            }
                        }
                        if ui.small_button("Refresh").clicked() {
                            self.local_ips = self
                                .engine
                                .as_ref()
                                .unwrap()
                                .local_ips()
                                .into_iter()
                                .map(|i| (i.name, i.ip))
                                .collect();
                        }
                    });

                    ui.separator();

                    // Audio Mixer + Real Peak Meters
                    ui.label(
                        egui::RichText::new("AUDIO")
                            .small()
                            .color(egui::Color32::from_rgb(143, 139, 132)),
                    );
                    if !snap.audio_status.is_empty() {
                        ui.label(egui::RichText::new(&snap.audio_status).small());
                    }

                    let mut game_gain = audio.gain(AudioTrack::Game);
                    let mut game_muted = audio.is_muted(AudioTrack::Game);
                    ui.horizontal(|ui| {
                        ui.label("Game");
                        if ui.checkbox(&mut game_muted, "Mute").changed() {
                            audio.set_muted(AudioTrack::Game, game_muted);
                        }
                    });
                    if ui.add(egui::Slider::new(&mut game_gain, 0.0..=2.0).text("x")).changed() {
                        audio.set_gain(AudioTrack::Game, game_gain);
                    }
                    ui.add(
                        egui::ProgressBar::new(snap.audio_game_peak)
                            .desired_height(4.0)
                            .fill(egui::Color32::from_rgb(245, 243, 238)),
                    );

                    let mut mic_gain = audio.gain(AudioTrack::Mic);
                    let mut mic_muted = audio.is_muted(AudioTrack::Mic);
                    ui.horizontal(|ui| {
                        ui.label("Mic");
                        if ui.checkbox(&mut mic_muted, "Mute").changed() {
                            audio.set_muted(AudioTrack::Mic, mic_muted);
                        }
                    });
                    if ui.add(egui::Slider::new(&mut mic_gain, 0.0..=2.0).text("x")).changed() {
                        audio.set_gain(AudioTrack::Mic, mic_gain);
                    }
                    ui.add(
                        egui::ProgressBar::new(snap.audio_mic_peak)
                            .desired_height(4.0)
                            .fill(egui::Color32::from_rgb(200, 196, 188)),
                    );

                    let out_dev = audio.output_device_name();
                    if !out_dev.is_empty() {
                        if audio.is_call_mode_output() {
                            ui.label(
                                egui::RichText::new(format!(
                                    "Call/mono mode: {out_dev} ({} Hz {} ch) -- switch Output to Headphones Stereo and disable BT mic",
                                    audio.output_sample_rate(),
                                    audio.output_channels()
                                ))
                                .color(egui::Color32::from_rgb(245, 243, 238))
                                .small(),
                            );
                        } else {
                            ui.label(
                                egui::RichText::new(format!(
                                    "Output: {out_dev} ({} Hz {} ch)",
                                    audio.output_sample_rate(),
                                    audio.output_channels()
                                ))
                                .color(egui::Color32::from_rgb(143, 139, 132))
                                .small(),
                            );
                        }
                    }

                    ui.separator();

                    // Spout2 & Camera Controls
                    ui.collapsing("OBS Spout2 Bridge", |ui| {
                        if ui.checkbox(&mut self.spout_enabled, "Publish 'Livora 2.0'").changed() {
                            self.engine.as_ref().unwrap().set_spout_enabled(self.spout_enabled);
                        }
                        ui.label(
                            egui::RichText::new(format!(
                                "{} | frames: {}",
                                snap.spout.mode, snap.spout.frames_published
                            ))
                            .small(),
                        );
                    });

                    ui.collapsing("Camera Controls", |ui| {
                        let max_zoom = snap.camera_caps.as_ref().map(|c| c.max_zoom).unwrap_or(4.0).max(1.0);
                        let ev_min = snap.camera_caps.as_ref().map(|c| c.ev_min).unwrap_or(-6);
                        let ev_max = snap.camera_caps.as_ref().map(|c| c.ev_max).unwrap_or(6);

                        ui.horizontal(|ui| {
                            if ui.button("Flip Cam").clicked() {
                                self.cam_facing = if self.cam_facing == "front" {
                                    "back".to_string()
                                } else {
                                    "front".to_string()
                                };
                                self.engine.as_ref().unwrap().send_control(ControlMessage::SetCameraFacing {
                                    facing: self.cam_facing.clone(),
                                });
                            }
                            if ui.button("Autofocus").clicked() {
                                self.engine.as_ref().unwrap().send_control(ControlMessage::TriggerAutofocus);
                            }
                        });
                        if ui.add(egui::Slider::new(&mut self.cam_zoom, 1.0..=max_zoom).text("Zoom")).changed() {
                            self.engine.as_ref().unwrap().send_control(ControlMessage::SetCameraZoom {
                                zoom_ratio: self.cam_zoom,
                            });
                        }
                        let ev_max = ev_max.max(ev_min);
                        if ui.add(egui::Slider::new(&mut self.cam_ev, ev_min..=ev_max).text("EV")).changed() {
                            self.engine.as_ref().unwrap().send_control(ControlMessage::SetExposureComp {
                                ev_steps: self.cam_ev,
                            });
                        }
                        if ui.checkbox(&mut self.cam_torch, "Torch / Light").changed() {
                            self.engine.as_ref().unwrap().send_control(ControlMessage::SetTorch {
                                enabled: self.cam_torch,
                            });
                        }
                        ui.horizontal(|ui| {
                            if ui.small_button("Screen Mode").clicked() {
                                self.engine.as_ref().unwrap().send_control(ControlMessage::SetCaptureMode {
                                    mode: "screen".to_string(),
                                });
                            }
                            if ui.small_button("Camera Mode").clicked() {
                                self.engine.as_ref().unwrap().send_control(ControlMessage::SetCaptureMode {
                                    mode: "camera".to_string(),
                                });
                            }
                        });
                    });

                    ui.separator();

                    // ---- Record / 60s Instant Replay / Multistream (M3) ----
                    ui.collapsing("Record & Replay", |ui| {
                        let rec_label = if snap.is_recording {
                            "Stop Recording"
                        } else {
                            "Record MP4"
                        };
                        if ui.button(rec_label).clicked() {
                            self.engine.as_ref().unwrap().toggle_recording();
                        }
                        if !snap.recording_status.is_empty() {
                            ui.label(egui::RichText::new(&snap.recording_status).small());
                        }
                        ui.add_space(4.0);
                        if ui.button("Save 60s Clip (Ctrl+Shift+F9)").clicked() {
                            self.engine.as_ref().unwrap().save_replay_clip();
                        }
                        ui.label(
                            egui::RichText::new(format!(
                                "Buffer: {:.1}s | Clips: {}",
                                snap.replay_buffered_secs, snap.replay_clips_saved
                            ))
                            .small(),
                        );
                        if !snap.replay_status.is_empty() {
                            ui.label(egui::RichText::new(&snap.replay_status).small());
                        }
                    });

                    ui.collapsing("Multistream", |ui| {
                        ui.text_edit_singleline(&mut self.new_target_name)
                            .on_hover_text("Target name (e.g. YouTube)");
                        ui.label(egui::RichText::new("RTMP/RTMPS/SRT URL:").small());
                        ui.text_edit_singleline(&mut self.new_target_url);
                        ui.label(egui::RichText::new("Stream Key (masked):").small());
                        ui.add(egui::TextEdit::singleline(&mut self.new_target_key).password(true));

                        if ui.button("Add Target").clicked() && !self.new_target_url.trim().is_empty() {
                            self.targets.push(StreamTarget {
                                id: self.next_target_id,
                                name: if self.new_target_name.trim().is_empty() {
                                    format!("Target {}", self.next_target_id)
                                } else {
                                    self.new_target_name.trim().to_string()
                                },
                                url: self.new_target_url.trim().to_string(),
                                stream_key: self.new_target_key.trim().to_string(),
                                enabled: true,
                            });
                            self.next_target_id += 1;
                            self.new_target_name.clear();
                            self.new_target_url.clear();
                            self.new_target_key.clear();
                        }

                        let mut remove_idx: Option<usize> = None;
                        for (idx, t) in self.targets.iter_mut().enumerate() {
                            ui.horizontal(|ui| {
                                ui.checkbox(&mut t.enabled, &t.name);
                                if ui.small_button("X").clicked() {
                                    remove_idx = Some(idx);
                                }
                            });
                        }
                        if let Some(i) = remove_idx {
                            self.targets.remove(i);
                        }

                        ui.horizontal(|ui| {
                            if ui.button("Go Live").clicked() {
                                self.engine.as_ref().unwrap().start_multistream(self.targets.clone());
                            }
                            if ui.button("Stop All").clicked() {
                                self.engine.as_ref().unwrap().stop_multistream();
                            }
                        });
                        for st in &snap.multistream_targets {
                            ui.label(
                                egui::RichText::new(format!(
                                    "{}: {} ({} KB)",
                                    st.name,
                                    st.message,
                                    st.bytes_sent / 1024
                                ))
                                .small(),
                            );
                        }
                    });

                    ui.separator();

                    // ---- Win11 Virtual Camera (M4) ----
                    ui.collapsing("Virtual Camera", |ui| {
                        ui.label(
                            egui::RichText::new(format!(
                                "OS Build: {} (Win11: {})",
                                snap.vcam.windows_build,
                                if snap.vcam.win11_supported { "YES" } else { "NO" }
                            ))
                            .small(),
                        );
                        ui.label(
                            egui::RichText::new(format!(
                                "COM DLL: {}",
                                if snap.vcam.com_dll_registered {
                                    "Registered"
                                } else {
                                    "Not registered (build native/vcam-source)"
                                }
                            ))
                            .small(),
                        );
                        if ui.checkbox(&mut self.vcam_enabled, "Enable SHM Frame Bridge").changed() {
                            self.engine.as_ref().unwrap().set_vcam_enabled(self.vcam_enabled);
                        }
                        ui.label(
                            egui::RichText::new(format!("Published frames: {}", snap.vcam.frames_published))
                                .small(),
                        );
                    });

                    ui.add_space(6.0);
                    ui.label(egui::RichText::new("Bitrate (USB / LAN):").small());
                    ui.horizontal_wrapped(|ui| {
                        for (lbl, bps) in [
                            ("15M", 15_000_000u32),
                            ("30M", 30_000_000u32),
                            ("45M", 45_000_000u32),
                            ("60M", 60_000_000u32),
                            ("80M", 80_000_000u32),
                            ("100M", 100_000_000u32),
                        ] {
                            if ui.small_button(lbl).clicked() {
                                self.engine.as_ref().unwrap().set_bitrate(bps);
                            }
                        }
                    });
                    if ui.button("Request IDR Keyframe").clicked() {
                        self.engine.as_ref().unwrap().request_keyframe();
                    }
                    if !snap.ffmpeg_ready {
                        ui.label(
                            egui::RichText::new("ffmpeg not found on PATH")
                                .color(egui::Color32::from_rgb(143, 139, 132))
                                .small(),
                        );
                    }
                });
            });
        }

        // Main GPU preview surface
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(egui::Color32::BLACK))
            .show(ctx, |ui| {
                let avail = ui.available_rect_before_wrap();
                let upload = self.pull_latest_frame();

                if upload.is_some() && self.last_frame_dims.0 > 0 && self.last_frame_dims.1 > 0 {
                    let (src_w, src_h) = if self.rotation_steps % 2 == 1 {
                        (self.last_frame_dims.1, self.last_frame_dims.0)
                    } else {
                        self.last_frame_dims
                    };
                    let src_aspect = src_w as f32 / src_h as f32;
                    let dst_aspect = avail.width() / avail.height().max(1.0);
                    let target_rect = if dst_aspect > src_aspect {
                        let w = avail.height() * src_aspect;
                        let x = avail.center().x - w * 0.5;
                        egui::Rect::from_min_size(
                            egui::pos2(x, avail.top()),
                            egui::vec2(w, avail.height()),
                        )
                    } else {
                        let h = avail.width() / src_aspect;
                        let y = avail.center().y - h * 0.5;
                        egui::Rect::from_min_size(
                            egui::pos2(avail.left(), y),
                            egui::vec2(avail.width(), h),
                        )
                    };

                    ui.painter()
                        .add(nv12_renderer::make_paint_callback(target_rect, upload));
                } else {
                    let (headline, detail) = match &snap.usb_state {
                        UsbDeviceState::WaitingForPhone => (
                            "Connect your phone".to_string(),
                            "Plug in via USB-C to C or rear USB 3.x data cable. Livora detects and tunnels automatically.".to_string(),
                        ),
                        UsbDeviceState::Unauthorized { serial } => (
                            "Allow USB debugging".to_string(),
                            format!("Device {serial} detected. Tap Always allow and OK on your phone."),
                        ),
                        UsbDeviceState::Offline { serial } => (
                            "Phone offline".to_string(),
                            format!("Device {serial} reported offline. Unplug and replug the USB cable."),
                        ),
                        UsbDeviceState::InstallingApk { serial } => (
                            "Installing Livora".to_string(),
                            format!("Installing bundled APK onto {serial}."),
                        ),
                        UsbDeviceState::Tunneling { serial } => (
                            "Setting up USB link".to_string(),
                            format!("Creating tunnel on {serial} (port {phone_port})."),
                        ),
                        UsbDeviceState::LaunchingApp { serial } => (
                            "Opening Livora on phone".to_string(),
                            format!("Launching capture mode on {serial}."),
                        ),
                        UsbDeviceState::Ready { serial, package } => (
                            "Ready for capture".to_string(),
                            format!("USB link ready on {serial} ({package}). Tap Start now on your phone."),
                        ),
                        UsbDeviceState::AdbMissing => (
                            "USB helper missing".to_string(),
                            "Place adb.exe beside livora-desktop.exe or install Android platform-tools.".to_string(),
                        ),
                        UsbDeviceState::Disabled => (
                            "Waiting for stream".to_string(),
                            "Auto-USB is disabled. Open Menu (Tab) to enable USB or connect via Wi-Fi.".to_string(),
                        ),
                        UsbDeviceState::Error { message } => (
                            "USB setup issue".to_string(),
                            message.clone(),
                        ),
                    };

                    let card_pos = avail.center() - egui::vec2(230.0, 72.0);
                    egui::Area::new(egui::Id::new("livora_capture_card_prompt"))
                        .fixed_pos(card_pos)
                        .show(ctx, |ui| {
                            egui::Frame::none()
                                .fill(egui::Color32::from_rgb(10, 10, 10))
                                .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(36, 36, 36)))
                                .rounding(8.0)
                                .inner_margin(28.0)
                                .show(ui, |ui| {
                                    ui.set_width(404.0);
                                    ui.vertical_centered(|ui| {
                                        ui.label(
                                            egui::RichText::new("LIVORA")
                                                .small()
                                                .color(egui::Color32::from_rgb(143, 139, 132)),
                                        );
                                        ui.add_space(10.0);
                                        ui.label(
                                            egui::RichText::new(headline)
                                                .size(21.0)
                                                .strong()
                                                .color(egui::Color32::from_rgb(245, 243, 238)),
                                        );
                                        ui.add_space(8.0);
                                        ui.label(
                                            egui::RichText::new(detail)
                                                .color(egui::Color32::from_rgb(143, 139, 132)),
                                        );
                                        if !snap.ffmpeg_ready {
                                            ui.add_space(10.0);
                                            ui.label(
                                                egui::RichText::new(
                                                    "ffmpeg not found on PATH -- install ffmpeg for video decoding.",
                                                )
                                                .small()
                                                .color(egui::Color32::from_rgb(200, 196, 188)),
                                            );
                                        }
                                    });
                                });
                        });
                }

                // Minimal monochrome top-right bar
                egui::Area::new(egui::Id::new("livora_quick_bar"))
                    .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-12.0, 12.0))
                    .show(ctx, |ui| {
                        egui::Frame::none()
                            .fill(egui::Color32::from_rgba_unmultiplied(10, 10, 10, 220))
                            .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(36, 36, 36)))
                            .rounding(6.0)
                            .inner_margin(5.0)
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    if ui
                                        .small_button(if self.show_controls { "Close Menu" } else { "Menu" })
                                        .clicked()
                                    {
                                        self.show_controls = !self.show_controls;
                                    }
                                    if ui
                                        .small_button(if self.show_hud { "Hide Stats" } else { "Stats" })
                                        .clicked()
                                    {
                                        self.show_hud = !self.show_hud;
                                    }
                                    if ui.small_button("Rotate").clicked() {
                                        self.rotation_steps = (self.rotation_steps + 1) % 4;
                                    }
                                    if ui
                                        .small_button(if self.is_fullscreen { "Window" } else { "Full" })
                                        .clicked()
                                    {
                                        self.is_fullscreen = !self.is_fullscreen;
                                        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.is_fullscreen));
                                    }
                                    let g_muted = audio.is_muted(AudioTrack::Game);
                                    if ui
                                        .small_button(if g_muted { "Game Off" } else { "Game" })
                                        .clicked()
                                    {
                                        audio.set_muted(AudioTrack::Game, !g_muted);
                                    }
                                    let m_muted = audio.is_muted(AudioTrack::Mic);
                                    if ui
                                        .small_button(if m_muted { "Mic Off" } else { "Mic" })
                                        .clicked()
                                    {
                                        audio.set_muted(AudioTrack::Mic, !m_muted);
                                    }
                                    if ui
                                        .small_button(if self.show_guide { "Close Guide" } else { "Guide" })
                                        .clicked()
                                    {
                                        self.show_guide = !self.show_guide;
                                    }
                                });
                            });
                    });

                // Built-in offline User Guide modal
                if self.show_guide {
                    render_guide_modal(ctx, &mut self.show_guide);
                }

                if self.show_hud {
                    let hud_pos = avail.left_top() + egui::vec2(12.0, 12.0);
                    egui::Area::new(egui::Id::new("livora_hud"))
                        .fixed_pos(hud_pos)
                        .show(ctx, |ui| {
                            egui::Frame::none()
                                .fill(egui::Color32::from_rgba_unmultiplied(10, 10, 10, 220))
                                .stroke(egui::Stroke::new(
                                    1.0_f32,
                                    egui::Color32::from_rgb(36, 36, 36),
                                ))
                                .rounding(8.0)
                                .inner_margin(10.0)
                                .show(ui, |ui| {
                                    ui.style_mut().override_text_style =
                                        Some(egui::TextStyle::Monospace);
                                    let res = if snap.width > 0 && snap.height > 0 {
                                        format!("{}x{} @ {}Hz", snap.width, snap.height, snap.target_fps)
                                    } else {
                                        "--".to_string()
                                    };
                                    let codec = if snap.codec.is_empty() { "--" } else { &snap.codec };
                                    let mode = if snap.transport_mode.is_empty() {
                                        "--"
                                    } else {
                                        &snap.transport_mode
                                    };
                                    let device = if snap.device_model.is_empty() {
                                        "--"
                                    } else {
                                        &snap.device_model
                                    };
                                    let rtt = if snap.rtt_ms > 0.0 {
                                        format!("{:.2} ms", snap.rtt_ms)
                                    } else {
                                        "--".to_string()
                                    };
                                    let dec_ms = if snap.decode_ms > 0.0 {
                                        format!("{:.2} ms", snap.decode_ms)
                                    } else {
                                        "--".to_string()
                                    };

                                    ui.label(format!("DEV   : {device} ({mode})"));
                                    ui.label(format!("RES   : {res} | {codec} | {}", snap.decoder_backend));
                                    ui.label(format!(
                                        "FPS   : rx {:.1} | dec {:.1} | ui {:.1}",
                                        snap.rx_fps, snap.decode_fps, self.render_fps
                                    ));
                                    ui.label(format!("RTT   : {rtt} | DEC: {dec_ms}"));
                                    ui.label(format!(
                                        "RATE  : {} kbps | DROP: {}",
                                        snap.bitrate_kbps, snap.dropped_frames
                                    ));
                                    ui.label(format!(
                                        "AUDIO : game {:.1}ms | mic {:.1}ms",
                                        snap.audio_game_buf_ms, snap.audio_mic_buf_ms
                                    ));
                                    ui.label(format!(
                                        "COLOR : {} ({})",
                                        snap.color_standard, snap.color_range
                                    ));
                                    ui.label(format!(
                                        "REC   : {} | RPLY: {:.1}s",
                                        if snap.is_recording { "ON" } else { "OFF" },
                                        snap.replay_buffered_secs
                                    ));
                                });
                        });
                }
            });

        let phone_delay_ms = if snap.state == ConnectionState::Streaming {
            16
        } else {
            150
        };
        ctx.request_repaint_after(std::time::Duration::from_millis(phone_delay_ms));
    }

    fn on_exit(&mut self) {
        self.studio.flush_config();
    }
}

fn render_guide_modal(ctx: &egui::Context, show_guide: &mut bool) {
    let sr = ctx.screen_rect();
    let modal_w = (sr.width() - 48.0).clamp(320.0, 520.0);
    let modal_h = (sr.height() - 48.0).clamp(240.0, 440.0);
    egui::Window::new("User Guide")
        .collapsible(false)
        .resizable(false)
        .fixed_size([modal_w, modal_h])
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .frame(
            egui::Frame::none()
                .fill(egui::Color32::from_rgb(10, 10, 10))
                .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(50, 50, 50)))
                .rounding(8.0)
                .inner_margin(20.0),
        )
        .show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                for (heading, body) in [
                    (
                        "PC STUDIO (NO OBS NEEDED)",
                        "Select a Display or Game Window, save your YouTube / Kick / Twitch / Custom RTMP key (encrypted with Windows DPAPI), and click Go Live. Livora probes your real GPU encoder (NVENC / AMF / QSV) and falls back to x264 only if needed.",
                    ),
                    (
                        "LOW-RAM GAME MODE (F9)",
                        "Press F9 (or click Game Mode) while playing AAA or competitive multiplayer games. The preview and dashboard docks pause completely and UI refreshes drop to 1 Hz so maximum GPU, VRAM, and RAM stay free for your game.",
                    ),
                    (
                        "PC AUDIO MIXER & NOISE GATE",
                        "Desktop/Game sound is captured natively via Windows WASAPI Loopback alongside your PC Microphone, with real peak meters, mute toggles, gain sliders, and a hold-smoothed Noise Gate to suppress keyboard clicks and fan noise.",
                    ),
                    (
                        "PHONE CAPTURE CARD MODE",
                        "Switch to Phone Capture in the top bar anytime to plug in an Android phone over USB-C/USB 3.x or Wi-Fi LAN for zero-watermark gameplay capture, separate Game/Mic tracks, and 60s instant replay.",
                    ),
                    (
                        "BLUETOOTH STEREO AUDIO FIX",
                        "If Bluetooth headphones sound like a muffled mono phone call, set Windows Sound Output to Headphones (Stereo) and Input to your laptop Microphone Array. Disable the Bluetooth Headset mic in mmsys.cpl -> Recording.",
                    ),
                    (
                        "KEYBOARD SHORTCUTS",
                        "F9: Game Mode (PC Studio)   |   F8: Record Local (PC Studio)   |   Ctrl+Shift+F10: Save Replay (focused)\nF1: User Guide   |   F11: Fullscreen\nPhone Mode: Tab Menu | H Stats | R Rotate | Ctrl+Shift+F9 60s Clip",
                    ),
                ] {
                    ui.label(
                        egui::RichText::new(heading)
                            .small()
                            .color(egui::Color32::from_rgb(143, 139, 132)),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(body)
                            .color(egui::Color32::from_rgb(245, 243, 238)),
                    );
                    ui.add_space(10.0);
                    ui.separator();
                    ui.add_space(8.0);
                }
            });
            ui.add_space(8.0);
            if ui.button("Close").clicked() {
                *show_guide = false;
            }
        });
}

#[derive(Clone, Copy)]
enum WinBtnKind {
    Minimize,
    Maximize,
    Restore,
    Close,
}

/// Crisp vector Windows 11 monochrome window controls (zero ASCII _ / [ ] / X!).
fn draw_win_button(ui: &mut egui::Ui, kind: WinBtnKind) -> egui::Response {
    let size = egui::vec2(38.0, 32.0);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, 0.0, BASALT_HOVER);
    }
    let c = rect.center();
    let col = if resp.hovered() { MARBLE } else { STONE };
    let stroke = egui::Stroke::new(1.1_f32, col);
    match kind {
        WinBtnKind::Minimize => {
            ui.painter().line_segment(
                [egui::pos2(c.x - 5.0, c.y + 0.5), egui::pos2(c.x + 5.0, c.y + 0.5)],
                stroke,
            );
        }
        WinBtnKind::Maximize => {
            let r = egui::Rect::from_center_size(c, egui::vec2(9.0, 9.0));
            ui.painter().rect_stroke(r, 1.0, stroke);
        }
        WinBtnKind::Restore => {
            let back = egui::Rect::from_center_size(c + egui::vec2(1.5, -1.5), egui::vec2(7.0, 7.0));
            let front = egui::Rect::from_center_size(c + egui::vec2(-1.5, 1.5), egui::vec2(7.0, 7.0));
            ui.painter().rect_stroke(back, 0.5, egui::Stroke::new(1.0_f32, STONE));
            ui.painter().rect_filled(front, 0.5, if resp.hovered() { BASALT_HOVER } else { OBSIDIAN });
            ui.painter().rect_stroke(front, 0.5, stroke);
        }
        WinBtnKind::Close => {
            ui.painter().line_segment([egui::pos2(c.x - 4.5, c.y - 4.5), egui::pos2(c.x + 4.5, c.y + 4.5)], stroke);
            ui.painter().line_segment([egui::pos2(c.x + 4.5, c.y - 4.5), egui::pos2(c.x - 4.5, c.y + 4.5)], stroke);
        }
    }
    resp
}

/// Exact vector geometry from Android `ic_stream_notification.xml` ("The Bridge", 24x24 viewport).
fn draw_bridge_emblem(ui: &mut egui::Ui, size: f32, color: egui::Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    let s = size / 24.0;
    let ox = rect.left();
    let oy = rect.top();
    let pt = |x: f32, y: f32| egui::pos2(ox + x * s, oy + y * s);
    let sw = (1.9 * s).max(1.25);
    let stroke = egui::Stroke::new(sw, color);

    // Portrait phone rounded frame (x: 3..10, y: 5..19, r: 1.8)
    let phone = egui::Rect::from_min_max(pt(3.0, 5.0), pt(10.0, 19.0));
    ui.painter().rect_stroke(phone, 1.8 * s, stroke);

    // Landscape PC display bracket open on the left (x: 11.5..21, y: 6.5..17.5, r: 2.5)
    let r = 2.5;
    let mut pts = Vec::with_capacity(20);
    pts.push(pt(11.5, 6.5));
    pts.push(pt(21.0 - r, 6.5));
    for i in 0..=4 {
        let a = -std::f32::consts::FRAC_PI_2 + (i as f32 / 4.0) * std::f32::consts::FRAC_PI_2;
        pts.push(pt((21.0 - r) + r * a.cos(), (6.5 + r) + r * a.sin()));
    }
    pts.push(pt(21.0, 17.5 - r));
    for i in 0..=4 {
        let a = (i as f32 / 4.0) * std::f32::consts::FRAC_PI_2;
        pts.push(pt((21.0 - r) + r * a.cos(), (17.5 - r) + r * a.sin()));
    }
    pts.push(pt(11.5, 17.5));
    ui.painter().add(egui::Shape::line(pts, stroke));
}

fn build_livora_icon() -> egui::IconData {
    // Procedural 64x64 monochrome "The Bridge" icon on OLED obsidian:
    // portrait phone frame (left) linked into landscape PC display bracket (right).
    const S: usize = 64;
    let mut rgba = vec![0u8; S * S * 4];
    let set_px = |buf: &mut [u8], x: usize, y: usize, r: u8, g: u8, b: u8| {
        if x < S && y < S {
            let i = (y * S + x) * 4;
            buf[i] = r;
            buf[i + 1] = g;
            buf[i + 2] = b;
            buf[i + 3] = 255;
        }
    };
    let in_rrect = |xf: f32, yf: f32, x0: f32, y0: f32, x1: f32, y1: f32, rad: f32| -> bool {
        if xf < x0 || xf > x1 || yf < y0 || yf > y1 {
            return false;
        }
        let cx = xf.clamp(x0 + rad, x1 - rad);
        let cy = yf.clamp(y0 + rad, y1 - rad);
        let dx = xf - cx;
        let dy = yf - cy;
        dx * dx + dy * dy <= rad * rad
    };
    for y in 0..S {
        for x in 0..S {
            let xf = x as f32;
            let yf = y as f32;
            set_px(&mut rgba, x, y, 0, 0, 0);

            // Portrait phone ring (left)
            let p_out = in_rrect(xf, yf, 7.0, 12.0, 25.0, 52.0, 4.0);
            let p_in = in_rrect(xf, yf, 12.0, 17.0, 20.0, 47.0, 1.5);
            if p_out && !p_in {
                set_px(&mut rgba, x, y, 245, 243, 238);
                continue;
            }

            // Landscape PC display bracket (right, open on left facing the phone)
            let m_out = in_rrect(xf, yf, 26.0, 18.0, 57.0, 46.0, 4.0);
            let m_in = in_rrect(xf, yf, 24.0, 23.0, 52.0, 41.0, 1.5);
            if m_out && !m_in && xf >= 30.0 {
                set_px(&mut rgba, x, y, 245, 243, 238);
            }
        }
    }
    egui::IconData {
        rgba,
        width: S as u32,
        height: S as u32,
    }
}

fn main() -> eframe::Result<()> {
    // Some Windows Vulkan ICD drivers access-violate (0xC0000005) during wgpu instance init.
    // Default to OpenGL on Windows unless the user explicitly overrides WGPU_BACKEND.
    #[cfg(windows)]
    if std::env::var_os("WGPU_BACKEND").is_none() {
        std::env::set_var("WGPU_BACKEND", "gl");
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
                tracing_subscriber::EnvFilter::new(
                    "warn,livora_core=info,livora_net=info,livora_video=info,livora_audio=info,livora_record=info",
                )
            }),
        )
        .init();

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Livora")
            .with_decorations(false) // Pure frameless OLED title bar
            .with_icon(build_livora_icon())
            .with_inner_size([1120.0, 640.0])
            .with_min_inner_size([840.0, 480.0]),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };

    eframe::run_native(
        "Livora",
        native_options,
        Box::new(|cc| Ok(Box::new(LivoraDesktopApp::new(cc)))),
    )
}
