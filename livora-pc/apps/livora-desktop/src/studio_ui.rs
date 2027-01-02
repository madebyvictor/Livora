//! Fully modular, smoothly animated OLED Obsidian PC Studio workspace (Phase 5).
//!
//! - True isolated Single Window capture (`PrintWindow` PW_RENDERFULLCONTENT) with
//!   clean window filtering (no Livora self-window, console, cloaked UWP, or overlays)
//!   and tofu-free display titles.
//! - Hold-and-drag ANY panel header or Center tab to place it directly where you want:
//!     * Drop between any two panels -> neighbors smoothly slide apart to open space!
//!     * Drop on Left / Right / Bottom / Center edges -> zone smoothly expands!
//!     * Drop outside window or onto "Pop Out OS Window" -> detaches as a real OS window!
//! - Smooth 60-144 fps micro-animations (frame-rate independent exponential damping):
//!     * Animated panel reflow on dock / reorder / hide / show / layout preset switch
//!     * Sliding Center tab underline indicator
//!     * Smooth pill hover & selection transitions
//!     * Smooth ghost preview card while dragging
//!     * Fast-attack, smooth-decay audio peak meters
//! - Zero emojis, zero pulsing dots, zero mock/fake numbers.

use crate::engine_client::{
    poll_engine_snapshot, send_engine_command, spawn_engine_exe, EngineSnapshot,
};
use eframe::egui;
use livora_audio::{default_output_device_name, list_input_devices, list_output_devices, PcAudioCapture, PcAudioControls};
use livora_capture::{
    capture_region_thumbnail, capture_window_thumbnail, check_windows_update_blocking,
    default_pc_recordings_dir, enumerate_monitors, enumerate_windows, pick_folder_dialog,
    probe_encoders, sample_system_metrics, save_replay_from_segments, ActiveSourceMeta,
    CaptureSourceKind, ColorMatrix, ColorRange, EncoderPreset, EncoderProbeResult, LatencyTune,
    LayoutPreset, LiveVideoTarget, LogLevel, LogSource, MonitorInfo, OutputResolution, PanelId,
    PanelPlacement, PcStreamEngine, PcStreamStats, PlatformId, PreviewFrame, ProcessPriority,
    RateControl, RecordFormat, ScaleFilter, StreamJobSpec, StudioConfig, StudioScene,
    SystemMetrics, UpdateCheckState, WindowInfo, CURRENT_WINDOWS_BUILD, CURRENT_WINDOWS_VERSION,
    UPDATE_DOWNLOAD_PAGE_URL,
};
use parking_lot::Mutex;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const OBSIDIAN: egui::Color32 = egui::Color32::from_rgb(0, 0, 0);
pub const ONYX: egui::Color32 = egui::Color32::from_rgb(10, 10, 10);
pub const BASALT: egui::Color32 = egui::Color32::from_rgb(20, 20, 20);
pub const BASALT_HOVER: egui::Color32 = egui::Color32::from_rgb(38, 38, 38);
pub const HAIRLINE: egui::Color32 = egui::Color32::from_rgb(38, 38, 38);
pub const STRONG_LINE: egui::Color32 = egui::Color32::from_rgb(92, 90, 86);
pub const MARBLE: egui::Color32 = egui::Color32::from_rgb(245, 243, 238);
pub const STONE: egui::Color32 = egui::Color32::from_rgb(143, 139, 132);

fn lerp_f32(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lerp_color(a: egui::Color32, b: egui::Color32, t: f32) -> egui::Color32 {
    let t = t.clamp(0.0, 1.0);
    egui::Color32::from_rgba_unmultiplied(
        lerp_f32(a.r() as f32, b.r() as f32, t).round() as u8,
        lerp_f32(a.g() as f32, b.g() as f32, t).round() as u8,
        lerp_f32(a.b() as f32, b.b() as f32, t).round() as u8,
        lerp_f32(a.a() as f32, b.a() as f32, t).round() as u8,
    )
}

fn lerp_rect(a: egui::Rect, b: egui::Rect, t: f32) -> egui::Rect {
    egui::Rect::from_min_max(
        egui::pos2(lerp_f32(a.min.x, b.min.x, t), lerp_f32(a.min.y, b.min.y, t)),
        egui::pos2(lerp_f32(a.max.x, b.max.x, t), lerp_f32(a.max.y, b.max.y, t)),
    )
}

fn rect_close(a: egui::Rect, b: egui::Rect) -> bool {
    (a.min.x - b.min.x).abs() < 0.6
        && (a.min.y - b.min.y).abs() < 0.6
        && (a.max.x - b.max.x).abs() < 0.6
        && (a.max.y - b.max.y).abs() < 0.6
}

/// Crisp pill button with smooth hover/selection color interpolation.
pub fn pill_button(ui: &mut egui::Ui, label: &str, selected: bool) -> egui::Response {
    let id = ui.id().with(("pill_anim", label));
    let font = egui::FontId::proportional(11.5);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font.clone(), MARBLE);
    let desired = egui::vec2((galley.size().x + 16.0).max(26.0), 22.0);
    let (rect, resp) = ui.allocate_exact_size(desired, egui::Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    let sel_t = ui.ctx().animate_bool_with_time(id.with("sel"), selected, 0.14);
    let hov_t = ui.ctx().animate_bool_with_time(id.with("hov"), resp.hovered(), 0.10);

    let bg = lerp_color(lerp_color(BASALT, BASALT_HOVER, hov_t), MARBLE, sel_t);
    let fg = lerp_color(MARBLE, OBSIDIAN, sel_t);
    let border = lerp_color(lerp_color(HAIRLINE, STRONG_LINE, hov_t), MARBLE, sel_t);

    ui.painter().rect_filled(rect, 4.0, bg);
    ui.painter().rect_stroke(rect, 4.0, egui::Stroke::new(1.0_f32, border));
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, label, font, fg);
    resp
}

pub fn nav_tab(ui: &mut egui::Ui, label: &str, active: bool) -> egui::Response {
    let id = ui.id().with(("nav_tab_anim", label));
    let act_t = ui.ctx().animate_bool_with_time(id, active, 0.14);
    let color = lerp_color(STONE, MARBLE, act_t);
    let resp = ui.add(
        egui::Button::new(egui::RichText::new(label).color(color).size(12.0))
            .fill(egui::Color32::TRANSPARENT)
            .stroke(egui::Stroke::NONE)
            .min_size(egui::vec2(0.0, 24.0)),
    );
    if active {
        let r = resp.rect;
        ui.painter().line_segment(
            [
                egui::pos2(r.left() + 4.0, r.bottom() - 1.0),
                egui::pos2(r.right() - 4.0, r.bottom() - 1.0),
            ],
            egui::Stroke::new(1.5_f32, MARBLE),
        );
    }
    resp
}

fn subtle_btn(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let resp = ui.add(
        egui::Button::new(egui::RichText::new(label).color(STONE).size(10.5))
            .fill(egui::Color32::TRANSPARENT)
            .stroke(egui::Stroke::NONE)
            .min_size(egui::vec2(0.0, 18.0)),
    );
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// Drawn minimal vector pop-out icon (box + northeast arrow, zero text clutter).
fn draw_pop_icon_btn(ui: &mut egui::Ui, tooltip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::click());
    let hov_t = ui.ctx().animate_bool_with_time(resp.id.with("h"), resp.hovered(), 0.10);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        ui.painter().rect_filled(rect, 3.0, lerp_color(ONYX, BASALT_HOVER, hov_t));
    }
    let c = lerp_color(STONE, MARBLE, hov_t);
    let st = egui::Stroke::new(1.2_f32, c);
    let b = rect.shrink(4.5);
    let p = ui.painter();
    // Open box
    p.line_segment([egui::pos2(b.left(), b.top() + 2.0), egui::pos2(b.left() + 3.5, b.top() + 2.0)], st);
    p.line_segment([egui::pos2(b.left(), b.top() + 2.0), egui::pos2(b.left(), b.bottom())], st);
    p.line_segment([egui::pos2(b.left(), b.bottom()), egui::pos2(b.right() - 2.0, b.bottom())], st);
    p.line_segment([egui::pos2(b.right() - 2.0, b.bottom()), egui::pos2(b.right() - 2.0, b.bottom() - 3.5)], st);
    // Outward arrow
    p.line_segment([egui::pos2(b.center().x - 0.5, b.center().y + 0.5), egui::pos2(b.right(), b.top())], st);
    p.line_segment([egui::pos2(b.right() - 3.5, b.top()), egui::pos2(b.right(), b.top())], st);
    p.line_segment([egui::pos2(b.right(), b.top()), egui::pos2(b.right(), b.top() + 3.5)], st);
    resp.on_hover_text(tooltip)
}

/// Drawn minimal vector close icon.
fn draw_close_icon_btn(ui: &mut egui::Ui, tooltip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::click());
    let hov_t = ui.ctx().animate_bool_with_time(resp.id.with("h"), resp.hovered(), 0.10);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        ui.painter().rect_filled(rect, 3.0, lerp_color(ONYX, BASALT_HOVER, hov_t));
    }
    let c = lerp_color(STONE, MARBLE, hov_t);
    let st = egui::Stroke::new(1.25_f32, c);
    let b = rect.shrink(5.2);
    ui.painter().line_segment([b.left_top(), b.right_bottom()], st);
    ui.painter().line_segment([b.right_top(), b.left_bottom()], st);
    resp.on_hover_text(tooltip)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    StreamKeys,
    Video,
    Encoder,
    Audio,
    Recording,
    Overlays,
    Layout,
    Hotkeys,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsoleFilter {
    All,
    Warn,
    Error,
    Ffmpeg,
    App,
}

struct PreviewTarget {
    active: bool,
    eco_while_live: bool,
    source_kind: CaptureSourceKind,
    monitor: Option<MonitorInfo>,
    hwnd: isize,
    preview_fps: u32,
    max_width: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DropTarget {
    Insert { zone: PanelPlacement, index: usize },
    CenterTab { index: usize },
    OsWindow,
}

#[derive(Clone, Copy)]
enum PanelAction {
    Place(PanelId, PanelPlacement),
    Insert(PanelId, PanelPlacement, usize),
    Hide(PanelId),
    StartDrag(PanelId),
}

pub struct PcStudioState {
    pub config: StudioConfig,
    pub monitors: Vec<MonitorInfo>,
    pub windows: Vec<WindowInfo>,
    pub selected_window_hwnd: isize,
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
    pub settings_tab: SettingsTab,
    dragging_panel: Option<PanelId>,
    drag_target: Option<DropTarget>,
    drag_ghost_pos: Option<egui::Pos2>,
    drag_gap_anim: f32,
    last_gap_key: Option<(PanelPlacement, usize)>,
    // Smooth micro-animation state
    anim_rects: HashMap<PanelId, egui::Rect>,
    anim_tab_x: Option<f32>,
    anim_tab_w: Option<f32>,
    smooth_desktop_peak: f32,
    smooth_mic_peak: f32,
    last_anim_tick: Instant,
    splitter_dragging: bool,
    auto_stop_record_at: Option<Instant>,
    // Sprint 2: device lists, reconnect supervision, and Sprint 3 rolling stats graphs
    output_devices: Vec<String>,
    input_devices: Vec<String>,
    user_stopped: bool,
    was_streaming: bool,
    reconnect_attempt: u32,
    reconnect_at: Option<Instant>,
    reconnect_healthy_since: Option<Instant>,
    replay_result: Arc<Mutex<Option<String>>>,
    replay_in_flight: Arc<AtomicBool>,
    fps_history: VecDeque<f32>,
    bitrate_history: VecDeque<f32>,
    speed_history: VecDeque<f32>,
    cpu_history: VecDeque<f32>,
    ram_history: VecDeque<f32>,
    console_filter: ConsoleFilter,
    console_search: String,
    console_auto_scroll: bool,
    pending_apply_live: bool,
    config_dirty: bool,
    config_dirty_since: Option<Instant>,
    update_state: Arc<Mutex<UpdateCheckState>>,
    update_check_started: bool,
    engine_snap: Arc<Mutex<EngineSnapshot>>,
    engine_poll_in_flight: Arc<AtomicBool>,
    last_engine_poll: Instant,
    last_window_refresh: Instant,
    last_hb_log: Instant,
    last_audio_watch: Instant,
    last_default_out_dev: String,
    last_stats_running: bool,
    engine_lan_mode: bool,
    // Background sharp preview thread
    preview_target: Arc<Mutex<PreviewTarget>>,
    preview_frame: Arc<Mutex<Option<PreviewFrame>>>,
    preview_dims: (u32, u32),
    preview_stop: Arc<AtomicBool>,
    preview_thread: Option<JoinHandle<()>>,
    preview_tex: Option<egui::TextureHandle>,
}

impl PcStudioState {
    pub fn new() -> Self {
        let config = StudioConfig::load();
        let monitors = enumerate_monitors();
        let windows = enumerate_windows();
        let selected_window_hwnd = windows
            .iter()
            .find(|w| w.title == config.selected_window_title)
            .map(|w| w.hwnd)
            .unwrap_or(0);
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
            engine.audio_dropped_slot(),
            engine.audio_queued_slot(),
        ));
        engine.log_event(
            LogLevel::Info,
            format!(
                "Livora PC Studio started | ffmpeg={} | ddagrab={} | encoders={}",
                probe.ffmpeg_ready,
                probe.has_ddagrab,
                probe.encoders.len()
            ),
        );
        if let Some(ref cap) = audio_capture {
            if let Some(ref e) = cap.desktop_error {
                engine.log_event(LogLevel::Warn, format!("Audio output: {e}"));
            }
            if let Some(ref e) = cap.mic_error {
                engine.log_event(LogLevel::Warn, format!("Audio input: {e}"));
            }
            if cap.is_call_mode_output() {
                engine.log_event(
                    LogLevel::Warn,
                    format!("Bluetooth Hands-Free output detected: '{}'", cap.desktop_device_label),
                );
            }
        }

        let selected_platform = PlatformId::YouTube;
        let draft_url = config
            .destinations
            .get(&selected_platform)
            .map(|d| d.url.clone())
            .unwrap_or_else(|| selected_platform.default_url().to_string());

        let init_mon = monitors.get(config.selected_monitor_idx).cloned();
        let preview_target = Arc::new(Mutex::new(PreviewTarget {
            active: config.is_panel_visible(PanelId::Preview),
            eco_while_live: false,
            source_kind: config.source_kind,
            monitor: init_mon,
            hwnd: selected_window_hwnd,
            preview_fps: config.preview_fps.clamp(5, 60),
            max_width: config.preview_max_width,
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
                    let (active, eco, kind, mon, hwnd, pfps, max_w) = {
                        let t = pt.lock();
                        (
                            t.active,
                            t.eco_while_live,
                            t.source_kind,
                            t.monitor.clone(),
                            t.hwnd,
                            t.preview_fps,
                            t.max_width,
                        )
                    };
                    if !active {
                        std::thread::sleep(Duration::from_millis(200));
                        continue;
                    }
                    let start = Instant::now();
                    // Throttle dashboard preview hard while live streaming so UI never steals
                    // CPU/DWM from FFmpeg or PUBG (cuts ~60% idle/live CPU down to ~3%).
                    let eff_max_w = if eco {
                        if max_w == 0 { 640 } else { max_w.min(640) }
                    } else if max_w == 0 {
                        0
                    } else {
                        max_w.min(1280)
                    };
                    let frame = match kind {
                        CaptureSourceKind::Display => mon.and_then(|m| {
                            capture_region_thumbnail(m.x, m.y, m.width as i32, m.height as i32, eff_max_w)
                        }),
                        CaptureSourceKind::Window => capture_window_thumbnail(hwnd, eff_max_w),
                    };
                    if let Some(f) = frame {
                        *pf.lock() = Some(f);
                    }
                    let eff_fps = if eco { pfps.min(5) } else { pfps.min(15) };
                    let target_ms = (1000 / eff_fps.clamp(5, 60)) as u64;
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
            selected_window_hwnd,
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
            settings_tab: SettingsTab::StreamKeys,
            dragging_panel: None,
            drag_target: None,
            drag_ghost_pos: None,
            drag_gap_anim: 0.0,
            last_gap_key: None,
            anim_rects: HashMap::new(),
            anim_tab_x: None,
            anim_tab_w: None,
            smooth_desktop_peak: 0.0,
            smooth_mic_peak: 0.0,
            last_anim_tick: Instant::now(),
            splitter_dragging: false,
            auto_stop_record_at: None,
            output_devices: list_output_devices(),
            input_devices: list_input_devices(),
            user_stopped: true,
            was_streaming: false,
            reconnect_attempt: 0,
            reconnect_at: None,
            reconnect_healthy_since: None,
            replay_result: Arc::new(Mutex::new(None)),
            replay_in_flight: Arc::new(AtomicBool::new(false)),
            fps_history: VecDeque::with_capacity(60),
            bitrate_history: VecDeque::with_capacity(60),
            speed_history: VecDeque::with_capacity(60),
            cpu_history: VecDeque::with_capacity(60),
            ram_history: VecDeque::with_capacity(60),
            console_filter: ConsoleFilter::All,
            console_search: String::new(),
            console_auto_scroll: true,
            pending_apply_live: false,
            config_dirty: false,
            config_dirty_since: None,
            update_state: Arc::new(Mutex::new(UpdateCheckState::Idle)),
            update_check_started: false,
            engine_snap: Arc::new(Mutex::new(EngineSnapshot::default())),
            engine_poll_in_flight: Arc::new(AtomicBool::new(false)),
            last_engine_poll: Instant::now() - Duration::from_secs(10),
            last_window_refresh: Instant::now(),
            last_hb_log: Instant::now(),
            last_audio_watch: Instant::now(),
            last_default_out_dev: default_output_device_name(),
            last_stats_running: false,
            engine_lan_mode: false,
            preview_target,
            preview_frame,
            preview_dims: (0, 0),
            preview_stop,
            preview_thread,
            preview_tex: None,
        }
    }

    fn build_audio_capture(
        controls: Arc<PcAudioControls>,
        config: &StudioConfig,
        tx_slot: livora_capture::engine::SharedPcmSender,
        dropped_slot: Arc<std::sync::atomic::AtomicU64>,
        queued_slot: Arc<std::sync::atomic::AtomicU64>,
    ) -> PcAudioCapture {
        let cap = PcAudioCapture::start_with_devices(
            controls,
            config.desktop_audio_enabled,
            &config.selected_output_device,
            config.mic_audio_enabled,
            &config.selected_input_device,
            config.mic_high_pass,
        );
        cap.set_sink(Some(Arc::new(move |pcm: &[u8]| {
            if let Some(ref tx) = *tx_slot.lock() {
                match tx.try_send(pcm.to_vec()) {
                    Ok(()) => {
                        queued_slot.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(_) => {
                        dropped_slot.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        })));
        cap
    }

    pub fn refresh_audio_devices(&mut self) {
        self.output_devices = list_output_devices();
        self.input_devices = list_input_devices();
    }

    pub fn replay_segments_dir(&self) -> PathBuf {
        self.active_recordings_dir().join(".replay_segments")
    }

    pub fn has_pending_reconnect(&self) -> bool {
        self.was_streaming
            && !self.user_stopped
            && self.config.auto_reconnect
            && (self.reconnect_at.is_some() || self.reconnect_attempt < 5)
    }

    fn mark_config_dirty(&mut self) {
        self.config_dirty = true;
        self.config_dirty_since = Some(Instant::now());
    }

    pub fn flush_config(&mut self) {
        if self.config_dirty {
            self.config_dirty = false;
            self.config_dirty_since = None;
            self.config.save();
        }
    }

    fn maybe_flush_config(&mut self) {
        if self.config_dirty
            && self
                .config_dirty_since
                .is_some_and(|t| t.elapsed() >= Duration::from_millis(300))
        {
            self.flush_config();
        }
    }

    pub fn save_pc_replay_clip(&mut self) {
        if self.replay_in_flight.load(Ordering::Relaxed) {
            self.status_message = "Replay export already running...".to_string();
            return;
        }
        let Some(seg_dir) = self.engine.active_replay_dir().cloned().or_else(|| {
            let d = self.replay_segments_dir();
            if !self.engine.is_running() && d.is_dir() {
                Some(d)
            } else {
                None
            }
        }) else {
            self.status_message =
                "Replay buffer inactive -- enable in Recording before starting stream".to_string();
            return;
        };
        let exclude_newest = self.engine.is_running();
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let out = self.active_recordings_dir().join(format!("livora_replay_{millis}.mkv"));
        let res_slot = Arc::clone(&self.replay_result);
        let in_flight = Arc::clone(&self.replay_in_flight);
        in_flight.store(true, Ordering::Relaxed);
        self.status_message = "Saving replay clip...".to_string();
        let _ = std::thread::Builder::new()
            .name("livora-pc-replay".to_string())
            .spawn(move || {
                let msg = match save_replay_from_segments(&seg_dir, &out, exclude_newest) {
                    Ok(p) => format!(
                        "Saved replay: {}",
                        p.file_name().unwrap_or_default().to_string_lossy()
                    ),
                    Err(e) => e,
                };
                *res_slot.lock() = Some(msg);
                in_flight.store(false, Ordering::Relaxed);
            });
    }

    pub fn apply_scene(&mut self, name: String) {
        let Some(sc) = self.config.scenes.iter().find(|s| s.name == name).cloned() else {
            return;
        };
        let audio_changed = self.config.desktop_audio_enabled != sc.show_desktop_audio
            || self.config.mic_audio_enabled != sc.show_mic_audio;
        self.config.active_scene = sc.name;
        self.config.source_kind = sc.source_kind;
        self.config.desktop_audio_enabled = sc.show_desktop_audio;
        self.config.mic_audio_enabled = sc.show_mic_audio;
        if sc.source_kind == CaptureSourceKind::Window {
            self.refresh_sources();
        }
        if audio_changed {
            self.restart_audio();
        }
        self.config.save();
        self.sync_preview_target();
        self.engine.log_event(LogLevel::Info, format!("Scene switched -> {}", self.config.active_scene));
        self.notify_source_changed();
    }

    fn ingest_warning(&self) -> Option<String> {
        let enc = self.effective_encoder_id();
        let is_legacy_h264_only = enc.contains("hevc") || enc.contains("av1");
        let peak_kbps = if self.config.rate_control == RateControl::Vbr {
            (self.config.bitrate_kbps * 3) / 2
        } else {
            self.config.bitrate_kbps
        };
        let mut warnings = Vec::new();
        for p in PlatformId::ALL {
            if self.config.destinations.get(&p).is_some_and(|d| d.enabled && d.has_key()) {
                let cap = p.max_bitrate_kbps();
                if self.config.rate_control == RateControl::Cqp {
                    warnings.push(format!("{} prefers CBR (CQP can spike past ingest limits)", p.label()));
                } else if peak_kbps > cap {
                    let mode_note = if self.config.rate_control == RateControl::Vbr { " VBR peak" } else { "" };
                    warnings.push(format!(
                        "{} max {}k (your{mode_note}: {}k)",
                        p.label(),
                        cap,
                        peak_kbps
                    ));
                }
                if is_legacy_h264_only && matches!(p, PlatformId::Kick | PlatformId::Twitch) {
                    warnings.push(format!("{} expects H.264 ({enc} may be rejected)", p.label()));
                }
            }
        }
        if warnings.is_empty() {
            None
        } else {
            Some(warnings.join(" | "))
        }
    }

    pub fn restart_audio(&mut self) {
        // Drop old WASAPI streams BEFORE opening new ones so exclusive/BT drivers never report "device busy".
        self.audio_capture = None;
        let cap = Self::build_audio_capture(
            Arc::clone(&self.audio_controls),
            &self.config,
            self.engine.audio_tx_slot(),
            self.engine.audio_dropped_slot(),
            self.engine.audio_queued_slot(),
        );
        self.engine.log_event(
            LogLevel::Info,
            format!(
                "Audio restarted | out='{}' | in='{}'",
                cap.desktop_device_label, cap.mic_device_label
            ),
        );
        if let Some(ref e) = cap.desktop_error {
            self.engine.log_event(LogLevel::Warn, format!("Audio output: {e}"));
        }
        if let Some(ref e) = cap.mic_error {
            self.engine.log_event(LogLevel::Warn, format!("Audio input: {e}"));
        }
        self.audio_capture = Some(cap);
    }

    fn current_live_target(&self) -> Option<LiveVideoTarget> {
        match self.config.source_kind {
            CaptureSourceKind::Display => self
                .monitors
                .get(self.config.selected_monitor_idx)
                .or_else(|| self.monitors.first())
                .cloned()
                .map(|monitor| LiveVideoTarget::Display { monitor }),
            CaptureSourceKind::Window => self
                .windows
                .iter()
                .find(|w| w.hwnd == self.selected_window_hwnd)
                .or_else(|| self.windows.iter().find(|w| w.title == self.config.selected_window_title))
                .map(|w| LiveVideoTarget::Window {
                    hwnd: w.hwnd,
                    title: w.title.clone(),
                }),
        }
    }

    fn is_source_mismatched(&self, stats: &PcStreamStats) -> bool {
        if !stats.is_running {
            return false;
        }
        let kind_diff = stats.active_source_kind != Some(self.config.source_kind);
        let mon_diff = self.config.source_kind == CaptureSourceKind::Display
            && stats.active_monitor_idx != self.config.selected_monitor_idx;
        let win_diff = self.config.source_kind == CaptureSourceKind::Window
            && self.selected_window_hwnd != 0
            && stats.active_window_hwnd != self.selected_window_hwnd;
        let dxgi_diff = self.config.source_kind == CaptureSourceKind::Display
            && self.probe.has_ddagrab
            && stats.active_use_dxgi != self.config.prefer_dxgi;
        kind_diff || mon_diff || win_diff || dxgi_diff
    }

    /// Attempts 0 ms live switching on `RawVideoSender`; otherwise logs that `Apply Live` is needed.
    fn notify_source_changed(&mut self) {
        let st = self.engine.stats();
        if !st.is_running {
            return;
        }
        if let Some(target) = self.current_live_target() {
            // If running on RawVideoSender AND user didn't toggle back onto DXGI ddagrab, switch in 0 ms!
            let wants_ddagrab = self.config.source_kind == CaptureSourceKind::Display
                && self.config.prefer_dxgi
                && self.probe.has_ddagrab;
            if st.live_switch_available && !wants_ddagrab {
                if self.engine.switch_live_source(target) {
                    self.status_message = "Switched live source (0 ms)".to_string();
                }
            } else {
                self.engine.log_event(
                    LogLevel::Info,
                    format!(
                        "Selected source changed while broadcasting '{}' -- click Apply Live to switch",
                        st.active_source_label
                    ),
                );
                self.status_message = "Source changed -- click Apply Live to switch broadcast".to_string();
            }
        }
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
        // Keep HWND synchronized by handle first, then title fallback
        if let Some(w) = self.windows.iter().find(|w| w.hwnd == self.selected_window_hwnd) {
            self.config.selected_window_title = w.title.clone();
        } else if let Some(w) = self.windows.iter().find(|w| w.title == self.config.selected_window_title) {
            self.selected_window_hwnd = w.hwnd;
        } else {
            self.selected_window_hwnd = 0;
        }
        self.sync_preview_target();
    }

    fn sync_preview_target(&self) {
        let hwnd = if self.selected_window_hwnd != 0 {
            self.selected_window_hwnd
        } else {
            self.windows
                .iter()
                .find(|w| w.title == self.config.selected_window_title)
                .map(|w| w.hwnd)
                .unwrap_or(0)
        };
        let mon = self
            .monitors
            .get(self.config.selected_monitor_idx)
            .or_else(|| self.monitors.first())
            .cloned();
        let preview_visible = self.config.is_panel_visible(PanelId::Preview);
        let eco_while_live = self.last_stats_running || self.engine.is_live_switch_active();
        let mut t = self.preview_target.lock();
        t.active = preview_visible && !self.game_mode;
        t.eco_while_live = eco_while_live;
        t.source_kind = self.config.source_kind;
        t.monitor = mon;
        t.hwnd = hwnd;
        t.preview_fps = self.config.preview_fps.clamp(5, 60);
        t.max_width = self.config.preview_max_width;
    }

    pub fn toggle_game_mode(&mut self) {
        self.game_mode = !self.game_mode;
        self.dragging_panel = None;
        self.drag_target = None;
        self.drag_gap_anim = 0.0;
        self.last_gap_key = None;
        self.sync_preview_target();
    }

    pub fn toggle_preview(&mut self) {
        let next = !self.config.is_panel_visible(PanelId::Preview);
        self.config.set_panel_visible(PanelId::Preview, next);
        self.config.save();
        self.sync_preview_target();
    }

    pub fn toggle_panel(&mut self, id: PanelId) {
        let next = !self.config.is_panel_visible(id);
        self.config.set_panel_visible(id, next);
        self.config.save();
        if id == PanelId::Preview {
            self.sync_preview_target();
        }
    }

    pub fn show_panel(&mut self, id: PanelId) {
        self.config.set_panel_visible(id, true);
        self.config.save();
        if id == PanelId::Preview {
            self.sync_preview_target();
        }
    }

    pub fn open_settings(&mut self, tab: SettingsTab) {
        self.settings_tab = tab;
        self.show_panel(PanelId::Settings);
    }

    pub fn apply_layout_preset(&mut self, preset: LayoutPreset) {
        self.config.apply_layout_preset(preset);
        self.config.save();
        self.sync_preview_target();
        self.status_message = format!("Layout: {}", preset.label());
    }

    pub fn save_custom_layout(&mut self) {
        self.config.saved_custom_layout = Some(self.config.snapshot_layout());
        self.config.save();
        self.status_message = "Saved custom layout".to_string();
    }

    pub fn load_custom_layout(&mut self) {
        if let Some(snap) = self.config.saved_custom_layout.clone() {
            self.config.restore_layout(&snap);
            self.config.save();
            self.sync_preview_target();
            self.status_message = "Loaded custom layout".to_string();
        }
    }

    pub fn reset_layout(&mut self) {
        self.apply_layout_preset(LayoutPreset::DefaultStudio);
    }

    pub fn pop_all_to_os_windows(&mut self) {
        for id in PanelId::ALL {
            if self.config.is_panel_visible(id) && id != PanelId::Preview {
                self.config.set_panel_placement(id, PanelPlacement::OsWindow);
            }
        }
        self.config.save();
        self.status_message = "Popped active panels out to OS windows".to_string();
    }

    pub fn dock_all_back(&mut self) {
        self.apply_layout_preset(LayoutPreset::DefaultStudio);
    }

    fn zone_panels(&self, placement: PanelPlacement) -> Vec<PanelId> {
        self.config
            .panel_order
            .iter()
            .copied()
            .filter(|&id| self.config.is_panel_visible(id) && self.config.panel_placement(id) == placement)
            .collect()
    }

    fn insert_panel_into_zone(&mut self, id: PanelId, zone: PanelPlacement, index: usize) {
        // Adjust downward drag index when moving within the same zone because `id`
        // is removed before inserting into `target_list`.
        let old_idx = self
            .config
            .panel_order
            .iter()
            .copied()
            .filter(|&p| self.config.is_panel_visible(p) && self.config.panel_placement(p) == zone)
            .position(|p| p == id);
        let adjusted_idx = match old_idx {
            Some(oi) if index > oi => index - 1,
            _ => index,
        };
        // Build ordered list of OTHER panels currently visible in `zone`
        let mut target_list: Vec<PanelId> = self
            .config
            .panel_order
            .iter()
            .copied()
            .filter(|&p| p != id && self.config.is_panel_visible(p) && self.config.panel_placement(p) == zone)
            .collect();
        let clamped_idx = adjusted_idx.min(target_list.len());
        target_list.insert(clamped_idx, id);

        // Rebuild global panel_order keeping relative order of all other zones untouched
        let mut new_order = Vec::with_capacity(self.config.panel_order.len());
        let mut inserted_block = false;
        for &p in &self.config.panel_order {
            if p == id || (self.config.is_panel_visible(p) && self.config.panel_placement(p) == zone) {
                if !inserted_block {
                    new_order.extend_from_slice(&target_list);
                    inserted_block = true;
                }
            } else {
                new_order.push(p);
            }
        }
        if !inserted_block {
            new_order.extend_from_slice(&target_list);
        }
        // Ensure all 10 panels exist
        for p in PanelId::ALL {
            if !new_order.contains(&p) {
                new_order.push(p);
            }
        }
        self.config.panel_order = new_order;
        self.config.set_panel_placement(id, zone);
        // Reset weight gracefully if entering a new zone
        self.config.panel_weights.insert(id, 1.0);
        self.config.save();
        if id == PanelId::Preview {
            self.sync_preview_target();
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
            let millis = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0);
            Some(self.active_recordings_dir().join(format!(
                "livora_pc_{millis}.{}",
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

        if self.config.source_kind == CaptureSourceKind::Window {
            self.refresh_sources();
            if self.selected_window_hwnd == 0 {
                self.status_message = "Selected window is closed -- pick an open window first".to_string();
                return;
            }
            if self.windows.iter().find(|w| w.hwnd == self.selected_window_hwnd).is_some_and(|w| w.is_minimized) {
                self.status_message = "Selected window is minimized -- restore it before going live".to_string();
                return;
            }
        }

        let use_dxgi = self.config.prefer_dxgi
            && self.probe.has_ddagrab
            && self.config.source_kind == CaptureSourceKind::Display;

        // Route Single Window AND non-DXGI Display through Livora's reusable `PrintWindow`/BitBlt pipe:
        // zero gdigrab black bars, zero error 8, OLED fallback slate on window close, and 0 ms live switching.
        let use_raw_pipe = !use_dxgi;
        let live_video = if use_raw_pipe {
            let Some(target) = self.current_live_target() else {
                self.status_message = "Select a valid display or open window first".to_string();
                return;
            };
            let (cw, ch) = if self.config.output_width > 0 && self.config.output_height > 0 {
                (self.config.output_width & !1, self.config.output_height & !1)
            } else {
                let mon_fallback = mon
                    .as_ref()
                    .map(|m| (m.width.max(2) & !1, m.height.max(2) & !1))
                    .unwrap_or((1920, 1080));
                match target {
                    LiveVideoTarget::Display { ref monitor } => (monitor.width.max(2) & !1, monitor.height.max(2) & !1),
                    LiveVideoTarget::Window { hwnd, .. } => {
                        if let Some(w) = self.windows.iter().find(|w| w.hwnd == hwnd) {
                            // Never lock the live-switch canvas to a tiny popup/splash window.
                            if w.width >= 1280 && w.height >= 720 {
                                (w.width.max(2) & !1, w.height.max(2) & !1)
                            } else {
                                mon_fallback
                            }
                        } else {
                            mon_fallback
                        }
                    }
                }
            };
            Some((target, cw, ch))
        } else {
            None
        };

        let meta = ActiveSourceMeta {
            source_kind: self.config.source_kind,
            monitor_idx: self.config.selected_monitor_idx,
            window_hwnd: self.selected_window_hwnd,
            use_dxgi,
            capture_backend: if use_dxgi {
                if self.probe.has_vsrc_amf && self.effective_encoder_id().contains("amf") {
                    "AMD Zero-Copy (vsrc_amf)".to_string()
                } else {
                    "DXGI ddagrab (GPU)".to_string()
                }
            } else if self.config.source_kind == CaptureSourceKind::Window {
                "PrintWindow Pipe (Live-Switch)".to_string()
            } else {
                "BitBlt Pipe (Live-Switch)".to_string()
            },
            source_label: self
                .current_live_target()
                .map(|t| t.label())
                .unwrap_or_else(|| "Unknown".to_string()),
            target_fps: self.config.fps,
            target_bitrate_kbps: self.config.bitrate_kbps,
            rate_control_label: if self.config.rate_control == RateControl::Cqp {
                format!("CQP QP {}", self.config.cqp_qp)
            } else {
                format!("{} {}k", self.config.rate_control.label(), self.config.bitrate_kbps)
            },
        };

        let replay_segment_dir = if self.config.replay_buffer_enabled {
            if self.replay_in_flight.load(Ordering::Relaxed) {
                self.engine.log_event(
                    LogLevel::Warn,
                    "Replay export in progress -- skipping segment directory reset for this session",
                );
                None
            } else {
                let d = self.replay_segments_dir();
                let _ = std::fs::create_dir_all(&d);
                Some(d)
            }
        } else {
            None
        };
        let vertical_output = if self.config.vertical_canvas_enabled {
            let millis = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0);
            Some((
                self.config.vertical_width,
                self.config.vertical_height,
                self.active_recordings_dir().join(format!("livora_vert_{millis}.mkv")),
            ))
        } else {
            None
        };

        let has_endpoints = !endpoints.is_empty();
        let enc_id = self.effective_encoder_id();
        let use_vsrc_amf = use_dxgi
            && self.probe.has_vsrc_amf
            && enc_id.contains("amf");
        let spec = StreamJobSpec {
            source_kind: self.config.source_kind,
            monitor: mon,
            window_title: self.config.selected_window_title.clone(),
            use_dxgi,
            use_vsrc_amf,
            capture_cursor: self.config.capture_cursor,
            encoder_id: enc_id,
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
            video_tcp_endpoint: None,
            audio_tcp_endpoint: None,
            stream_endpoints: endpoints,
            record_path,
            overlay_text: self.config.overlay_text.clone(),
            overlay_text_x: self.config.overlay_text_x,
            overlay_text_y: self.config.overlay_text_y,
            overlay_font_size: self.config.overlay_font_size,
            overlay_image_path: self.config.overlay_image_path.clone(),
            overlay_image_x: self.config.overlay_image_x,
            overlay_image_y: self.config.overlay_image_y,
            vertical_output,
            replay_segment_dir,
        };

        self.audio_controls.reset_counters();
        let has_audio = self.config.desktop_audio_enabled || self.config.mic_audio_enabled;
        match self.engine.start_with_video_source(spec, has_audio, live_video, meta) {
            Ok(()) => {
                self.auto_stop_record_at = None;
                self.user_stopped = false;
                // Only auto-reconnect genuine live streams (never local-only recordings).
                self.was_streaming = !force_record_only && has_endpoints;
                self.reconnect_at = None;
                self.reconnect_healthy_since = None;
                let kind = if force_record_only || !has_endpoints { "Recording" } else { "Live" };
                self.status_message = format!("{kind} · {}", self.effective_encoder_id());
            }
            Err(e) => {
                self.engine.log_event(LogLevel::Error, format!("Start failed: {e}"));
                self.status_message = format!("Error: {e}");
            }
        }
    }

    pub fn start_test_recording_3s(&mut self) {
        if self.engine.is_running() {
            self.status_message = "Stop current stream/recording before running the 3s test".to_string();
            return;
        }
        self.start_stream_or_record(true);
        if self.engine.is_running() {
            self.auto_stop_record_at = Some(Instant::now() + Duration::from_secs(3));
            self.status_message = "Recording 3s quality test clip...".to_string();
        }
    }

    pub fn stop_stream(&mut self) {
        self.user_stopped = true;
        self.was_streaming = false;
        self.reconnect_attempt = 0;
        self.reconnect_at = None;
        self.reconnect_healthy_since = None;
        self.auto_stop_record_at = None;
        self.engine.stop();
        self.status_message = "Stopped".to_string();
    }

    pub fn tick_metrics(&mut self, stats: &PcStreamStats) {
        if self.last_metrics_tick.elapsed() >= Duration::from_millis(950) {
            self.metrics = sample_system_metrics();
            if stats.is_running {
                push_hist(&mut self.fps_history, stats.fps);
                push_hist(&mut self.bitrate_history, stats.bitrate_kbps / 1000.0);
                push_hist(&mut self.speed_history, stats.speed_x);
                if self.last_hb_log.elapsed() >= Duration::from_secs(5) {
                    self.last_hb_log = Instant::now();
                    self.engine.log_event(
                        LogLevel::Info,
                        format!(
                            "[HB] fps={:.1} cap={:.1} spd={:.2}x br={:.0}k drop={} dup={} a_drop={} a_q={} d_pk={:.3} m_pk={:.3} d_und={} d_ovr={}",
                            stats.fps,
                            stats.capture_fps,
                            stats.speed_x,
                            stats.bitrate_kbps,
                            stats.dropped_frames,
                            stats.dup_frames,
                            stats.audio_dropped_chunks,
                            stats.audio_queue_len,
                            self.audio_controls.desktop_peak(),
                            self.audio_controls.mic_peak(),
                            self.audio_controls.desktop_underruns(),
                            self.audio_controls.desktop_overruns(),
                        ),
                    );
                }
            }
            push_hist(&mut self.cpu_history, self.metrics.cpu_percent);
            push_hist(&mut self.ram_history, self.metrics.process_ram_mb);
            self.last_metrics_tick = Instant::now();
        }
    }

    fn apply_actions(&mut self, actions: Vec<PanelAction>) {
        let mut changed = false;
        for act in actions {
            match act {
                PanelAction::Place(id, placement) => {
                    self.config.set_panel_placement(id, placement);
                    self.anim_rects.remove(&id);
                    self.dragging_panel = None;
                    self.drag_target = None;
                    self.drag_gap_anim = 0.0;
                    self.last_gap_key = None;
                    changed = true;
                }
                PanelAction::Insert(id, zone, idx) => {
                    self.insert_panel_into_zone(id, zone, idx);
                    self.dragging_panel = None;
                    self.drag_target = None;
                    self.drag_gap_anim = 0.0;
                    self.last_gap_key = None;
                }
                PanelAction::Hide(id) => {
                    self.config.set_panel_visible(id, false);
                    self.anim_rects.remove(&id);
                    changed = true;
                }
                PanelAction::StartDrag(id) => {
                    self.dragging_panel = Some(id);
                }
            }
        }
        if changed {
            self.config.save();
            self.sync_preview_target();
        }
    }

    /// Computes frame-rate independent animation step and returns whether extra frames are needed.
    pub fn trigger_update_check(&mut self) {
        let already_checking = matches!(*self.update_state.lock(), UpdateCheckState::Checking);
        if already_checking {
            return;
        }
        *self.update_state.lock() = UpdateCheckState::Checking;
        let slot = Arc::clone(&self.update_state);
        let _ = std::thread::Builder::new()
            .name("livora-update-check".to_string())
            .spawn(move || {
                let res = check_windows_update_blocking();
                *slot.lock() = res;
            });
    }

    pub fn is_engine_streaming(&self) -> bool {
        let s = self.engine_snap.lock();
        s.connected && s.state.as_ref().is_some_and(|st| st.streaming || st.recording)
    }

    pub fn poll_engine_async(&mut self) {
        if self.last_engine_poll.elapsed() < Duration::from_millis(1800) {
            return;
        }
        if self.engine_poll_in_flight.swap(true, Ordering::AcqRel) {
            return;
        }
        self.last_engine_poll = Instant::now();
        let slot = Arc::clone(&self.engine_snap);
        let flag = Arc::clone(&self.engine_poll_in_flight);
        let _ = std::thread::Builder::new()
            .name("livora-engine-poll".to_string())
            .spawn(move || {
                let snap = poll_engine_snapshot();
                *slot.lock() = snap;
                flag.store(false, Ordering::Release);
            });
    }

    pub fn send_engine_cmd_async(&mut self, cmd: livora_ipc::EngineCommand) {
        let slot = Arc::clone(&self.engine_snap);
        let _ = std::thread::Builder::new()
            .name("livora-engine-cmd".to_string())
            .spawn(move || {
                let msg = match send_engine_command(cmd) {
                    Ok(m) => m,
                    Err(e) => e,
                };
                let mut snap = poll_engine_snapshot();
                snap.last_message = msg;
                *slot.lock() = snap;
            });
    }

    pub fn render(&mut self, ctx: &egui::Context) -> bool {
        if !self.update_check_started {
            self.update_check_started = true;
            self.trigger_update_check();
        }
        self.poll_engine_async();
        // Watch Windows default playback device & WASAPI loopback errors every 2s
        // so game/system audio auto-recovers seamlessly after BT/USB glitches or device switches.
        if self.last_audio_watch.elapsed() >= Duration::from_secs(2) {
            self.last_audio_watch = Instant::now();
            let mut need_audio_restart = false;
            let mut reason = String::new();
            if let Some(ref cap) = self.audio_capture {
                let (d_err, m_err) = cap.take_runtime_errors();
                if let Some(e) = d_err {
                    self.engine.log_event(LogLevel::Warn, e.clone());
                    need_audio_restart = true;
                    reason = "WASAPI loopback glitch".to_string();
                }
                if let Some(e) = m_err {
                    self.engine.log_event(LogLevel::Warn, e);
                }
                if cap.needs_restart() {
                    need_audio_restart = true;
                    if reason.is_empty() {
                        reason = "WASAPI stream interrupted".to_string();
                    }
                }
            }
            if self.config.desktop_audio_enabled && self.config.selected_output_device.trim().is_empty() {
                let now_def = default_output_device_name();
                if !now_def.is_empty() && !self.last_default_out_dev.is_empty() && now_def != self.last_default_out_dev {
                    need_audio_restart = true;
                    reason = format!("Default output switched -> {now_def}");
                }
                if !now_def.is_empty() {
                    self.last_default_out_dev = now_def;
                }
            }
            if need_audio_restart {
                self.engine.log_event(LogLevel::Info, format!("Audio auto-recovering ({reason})"));
                self.restart_audio();
            }
        }
        if !self.game_mode
            && self.config.source_kind == CaptureSourceKind::Window
            && self.last_window_refresh.elapsed() >= Duration::from_millis(1200)
        {
            self.last_window_refresh = Instant::now();
            self.refresh_sources();
        }
        self.maybe_flush_config();
        let mut stats = self.engine.stats();
        self.last_stats_running = stats.is_running;
        self.tick_metrics(&stats);
        self.sync_preview_target();

        let now = Instant::now();
        let dt = now.duration_since(self.last_anim_tick).as_secs_f32().clamp(0.001, 0.05);
        self.last_anim_tick = now;
        let damp = 1.0 - (-18.0 * dt).exp();
        let mut needs_anim_repaint = false;

        // Smooth audio peak meters (instant attack, damped decay).
        // Pace meter repaints at ~33 ms only when Audio or Health is visible (avoid 240 FPS spin).
        let raw_d = self.audio_controls.desktop_peak();
        let raw_m = self.audio_controls.mic_peak();
        let decay = (-9.0 * dt).exp();
        self.smooth_desktop_peak = if raw_d >= self.smooth_desktop_peak { raw_d } else { self.smooth_desktop_peak * decay };
        self.smooth_mic_peak = if raw_m >= self.smooth_mic_peak { raw_m } else { self.smooth_mic_peak * decay };
        let meters_visible = !self.game_mode
            && (self.config.is_panel_visible(PanelId::Audio)
                || self.config.is_panel_visible(PanelId::Health));
        if meters_visible && (self.smooth_desktop_peak > 0.01 || self.smooth_mic_peak > 0.01) {
            ctx.request_repaint_after(Duration::from_millis(33));
        }

        // Apply Live restart request cleanly (preserves streaming vs record-only mode)
        if self.pending_apply_live {
            self.pending_apply_live = false;
            let was_rec_only = stats.is_running && !stats.is_streaming;
            self.engine.log_event(LogLevel::Info, "Apply Live: restarting pipeline with selected source");
            self.start_stream_or_record(was_rec_only);
            stats = self.engine.stats();
        }

        // Drain background replay export result without blocking UI thread
        if let Some(msg) = self.replay_result.lock().take() {
            self.status_message = msg;
        }
        if self.replay_in_flight.load(Ordering::Relaxed) {
            ctx.request_repaint_after(Duration::from_millis(100));
        }

        // Auto-stop 3s quality test clip cleanly and open folder only if recording survived
        if let Some(deadline) = self.auto_stop_record_at {
            if !stats.is_running {
                self.auto_stop_record_at = None;
                self.status_message = format!("Test clip failed: {}", stats.last_status);
            } else if Instant::now() >= deadline {
                self.auto_stop_record_at = None;
                let saved_path = stats.record_path.clone();
                self.engine.stop();
                stats = self.engine.stats();
                let exists = saved_path.as_ref().is_some_and(|p| p.metadata().is_ok_and(|m| m.len() > 0));
                if exists {
                    let dir = self.active_recordings_dir();
                    let _ = std::fs::create_dir_all(&dir);
                    #[cfg(windows)]
                    let _ = std::process::Command::new("explorer").arg(dir).spawn();
                    self.status_message = "Test clip saved -- opened recordings folder".to_string();
                } else {
                    self.status_message = "Test clip empty -- check Console Log".to_string();
                }
            }
        }
        // Single auto-reconnect supervisor with exponential backoff (up to 5 attempts).
        // Only resets retry counter after 10s of sustained healthy encoding to prevent bad-key loops.
        if self.was_streaming && !self.user_stopped && !stats.is_running && self.config.auto_reconnect {
            self.reconnect_healthy_since = None;
            if let Some(when) = self.reconnect_at {
                if Instant::now() >= when {
                    self.reconnect_at = None;
                    let msg = format!("Reconnecting ({}/5)...", self.reconnect_attempt);
                    self.engine.log_event(LogLevel::Info, &msg);
                    self.status_message = msg;
                    self.start_stream_or_record(false);
                    stats = self.engine.stats();
                    // Avoid endless retry loop when start fails early due to missing key/target.
                    if !stats.is_running && !self.was_streaming {
                        self.reconnect_at = None;
                    } else if !stats.is_running && self.reconnect_attempt >= 5 {
                        self.was_streaming = false;
                    } else if !stats.is_running && self.status_message.starts_with("Select ")
                        || (!stats.is_running && self.status_message.contains("missing"))
                    {
                        self.was_streaming = false;
                        self.reconnect_at = None;
                    }
                }
            } else if self.reconnect_attempt < 5 {
                self.reconnect_attempt += 1;
                let wait_s = (2u64 << (self.reconnect_attempt - 1).min(4)).min(30);
                self.reconnect_at = Some(Instant::now() + Duration::from_secs(wait_s));
                let msg = format!("Stream dropped -- retry {}/5 in {}s", self.reconnect_attempt, wait_s);
                self.engine.log_event(LogLevel::Warn, &msg);
                self.status_message = msg;
            } else {
                self.was_streaming = false;
                let msg = "Reconnect exhausted -- check stream key / Console Log".to_string();
                self.engine.log_event(LogLevel::Error, &msg);
                self.status_message = msg;
            }
        } else if stats.is_running && stats.fps > 1.0 && self.reconnect_attempt > 0 {
            let since = *self.reconnect_healthy_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= Duration::from_secs(10) {
                self.reconnect_attempt = 0;
                self.reconnect_healthy_since = None;
                self.engine.log_event(LogLevel::Info, "Stream healthy for 10s -- reconnect counter reset");
            }
        } else {
            self.reconnect_healthy_since = None;
        }

        if self.config.is_panel_visible(PanelId::Preview) && !self.game_mode {
            if let Some(frame) = self.preview_frame.lock().take() {
                self.preview_dims = (frame.width, frame.height);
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

        // Bottom Action Strip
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
                            egui::Button::new(
                                egui::RichText::new(main_label)
                                    .color(OBSIDIAN)
                                    .strong()
                                    .size(12.0),
                            )
                            .fill(MARBLE)
                            .rounding(4.0)
                            .min_size(egui::vec2(84.0, 26.0)),
                        )
                        .clicked()
                    {
                        if stats.is_running {
                            self.stop_stream();
                        } else {
                            self.start_stream_or_record(false);
                        }
                    }
                    if !stats.is_running && pill_button(ui, "Record", false).clicked() {
                        self.start_stream_or_record(true);
                    }
                    if self.config.replay_buffer_enabled {
                        let replay_ready = self.engine.active_replay_dir().is_some()
                            || (!stats.is_running && self.replay_segments_dir().is_dir());
                        let resp = ui
                            .add_enabled_ui(replay_ready, |ui| pill_button(ui, "Save Replay", false))
                            .inner;
                        if resp.clicked() {
                            self.save_pc_replay_clip();
                        }
                        if !replay_ready {
                            resp.on_disabled_hover_text(
                                "Replay buffer inactive for this session -- enable in Recording and Apply Live",
                            );
                        }
                    }
                    if pill_button(ui, "Health", self.config.is_panel_visible(PanelId::Health)).clicked() {
                        self.toggle_panel(PanelId::Health);
                    }
                    if pill_button(ui, "Settings", self.config.is_panel_visible(PanelId::Settings)).clicked() {
                        self.toggle_panel(PanelId::Settings);
                    }
                    if pill_button(ui, "Presets", self.config.is_panel_visible(PanelId::Presets)).clicked() {
                        self.toggle_panel(PanelId::Presets);
                    }
                    let available_ver = match &*self.update_state.lock() {
                        UpdateCheckState::Available { version, .. } => Some(version.clone()),
                        _ => None,
                    };
                    if let Some(ver) = available_ver {
                        if pill_button(ui, &format!("Update {ver}"), true).clicked() {
                            #[cfg(windows)]
                            let _ = std::process::Command::new("explorer")
                                .arg(UPDATE_DOWNLOAD_PAGE_URL)
                                .spawn();
                        }
                    }
                    if pill_button(
                        ui,
                        if self.config.is_panel_visible(PanelId::Preview) {
                            "Hide Preview"
                        } else {
                            "Show Preview"
                        },
                        false,
                    )
                    .clicked()
                    {
                        self.toggle_preview();
                    }

                    if self.config.is_panel_visible(PanelId::Preview) && !self.game_mode {
                        ui.separator();
                        for (z, lbl) in [(0.5_f32, "50%"), (0.75, "75%"), (1.0, "Fit")] {
                            if pill_button(ui, lbl, (self.config.preview_zoom - z).abs() < 0.05).clicked() {
                                self.config.preview_zoom = z;
                                self.config.save();
                            }
                        }
                        if pill_button(
                            ui,
                            if self.config.preview_max_width == 0 {
                                "1:1"
                            } else {
                                "HD"
                            },
                            self.config.preview_max_width == 0,
                        )
                        .on_hover_text("Toggle sharp 1:1 native preview vs 1080p")
                        .clicked()
                        {
                            self.config.preview_max_width =
                                if self.config.preview_max_width == 0 { 1920 } else { 0 };
                            self.config.save();
                            self.sync_preview_target();
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let mic_blocked = self
                            .audio_capture
                            .as_ref()
                            .and_then(|c| c.mic_error.as_deref())
                            .is_some_and(|e| e.contains("0x80070005"));
                        let (status_line, alert) = if stats.is_running {
                            let mm = stats.uptime_secs / 60;
                            let ss = stats.uptime_secs % 60;
                            if !stats.pipe_error.is_empty() {
                                (format!("PIPE LOST · {}", stats.pipe_error), true)
                            } else if !stats.last_error.is_empty() {
                                (format!("ERROR · {}", stats.last_error), true)
                            } else if !stats.window_alive {
                                ("WINDOW CLOSED · Streaming fallback slate".to_string(), true)
                            } else if stats.last_progress_age_secs > 5.0 && stats.uptime_secs > 5 {
                                (format!("STALLED · No progress for {:.0}s", stats.last_progress_age_secs), true)
                            } else if stats.speed_x > 0.0 && stats.speed_x < 0.90 && stats.uptime_secs > 4 {
                                (format!("SLOW {:.2}x · {:02}:{:02} · {:.1} fps", stats.speed_x, mm, ss, stats.fps), true)
                            } else {
                                (
                                    format!(
                                        "{} · {:02}:{:02} · {:.1} fps · {:.0}k · drop {}",
                                        stats.last_status, mm, ss, stats.fps, stats.bitrate_kbps, stats.dropped_frames
                                    ),
                                    false,
                                )
                            }
                        } else if mic_blocked {
                            ("Mic blocked by Windows Privacy (0x80070005) — check Audio / Health".to_string(), true)
                        } else if self.preview_dims.0 > 0 {
                            let mode_lbl = if self.config.source_kind == CaptureSourceKind::Window {
                                "Window"
                            } else if self.config.prefer_dxgi && self.probe.has_ddagrab {
                                "DXGI"
                            } else {
                                "GDI"
                            };
                            (
                                format!(
                                    "{} · Preview {}x{} @ {}f · {}",
                                    self.status_message, self.preview_dims.0, self.preview_dims.1, self.config.preview_fps, mode_lbl
                                ),
                                false,
                            )
                        } else {
                            (self.status_message.clone(), false)
                        };
                        let col = if alert { MARBLE } else { STONE };
                        let txt = egui::RichText::new(status_line).color(col).size(11.0);
                        ui.label(if alert { txt.strong() } else { txt });
                    });
                });
            });

        let mut actions: Vec<PanelAction> = Vec::new();
        let center_ids = self.zone_panels(PanelPlacement::Center);
        let left_ids = self.zone_panels(PanelPlacement::Left);
        let right_ids = self.zone_panels(PanelPlacement::Right);
        let bottom_ids = self.zone_panels(PanelPlacement::Bottom);
        self.splitter_dragging = false;

        // Cancel drag on Escape
        if self.dragging_panel.is_some() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.dragging_panel = None;
            self.drag_target = None;
            self.drag_gap_anim = 0.0;
            self.last_gap_key = None;
        }

        // Main 4-Zone Modular Dock Canvas with smooth animated reflow & live drag-insertion gaps
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(OBSIDIAN).inner_margin(egui::Margin::same(6.0)))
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
                            if pill_button(ui, "Exit Game Mode (F9)", true).clicked() {
                                self.toggle_game_mode();
                            }
                        });
                    });
                    return;
                }

                let full = ui.available_rect_before_wrap();
                let grip = 8.0_f32;
                let pointer_opt = ctx.input(|i| i.pointer.latest_pos());
                let drag_id = self.dragging_panel;

                // Determine live outer rects
                let has_upper = !left_ids.is_empty() || !center_ids.is_empty() || !right_ids.is_empty();
                let (upper_rect, bottom_rect) = if bottom_ids.is_empty() {
                    (Some(full), None)
                } else if !has_upper {
                    (None, Some(full))
                } else {
                    let total_h = full.height().max(220.0);
                    let min_b = 100.0;
                    let max_b = (total_h - 100.0).max(min_b);
                    let bh = self.config.bottom_dock_height.clamp(min_b, max_b);
                    let split_y = full.bottom() - bh;

                    let srect = egui::Rect::from_min_max(
                        egui::pos2(full.left(), split_y - grip * 0.5),
                        egui::pos2(full.right(), split_y + grip * 0.5),
                    );
                    let resp = ui.interact(srect, ui.id().with("zone_h_bottom"), egui::Sense::drag());
                    let hot = resp.hovered() || resp.dragged();
                    if hot {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
                    }
                    if resp.dragged() {
                        self.splitter_dragging = true;
                        self.config.bottom_dock_height = (bh - resp.drag_delta().y).clamp(min_b, max_b);
                    }
                    if resp.drag_stopped() {
                        self.config.save();
                    }
                    draw_h_splitter(ui, full.left(), full.right(), split_y, hot);

                    (
                        Some(egui::Rect::from_min_max(
                            full.left_top(),
                            egui::pos2(full.right(), (split_y - grip * 0.5).max(full.top() + 30.0)),
                        )),
                        Some(egui::Rect::from_min_max(
                            egui::pos2(full.left(), split_y + grip * 0.5),
                            full.right_bottom(),
                        )),
                    )
                };

                // Compute Left / Center / Right zone rects
                let mut left_zone_rect: Option<egui::Rect> = None;
                let mut right_zone_rect: Option<egui::Rect> = None;
                let mut center_zone_rect: Option<egui::Rect> = None;

                if let Some(up) = upper_rect {
                    let total_w = up.width().max(320.0);
                    let mut x_left = up.left();
                    let mut x_right = up.right();

                    if !left_ids.is_empty() {
                        let min_l = 190.0;
                        let max_l = (total_w - 220.0).max(min_l);
                        let lw = self.config.left_dock_width.clamp(min_l, max_l);
                        let split_x = up.left() + lw;
                        left_zone_rect = Some(egui::Rect::from_min_max(
                            up.left_top(),
                            egui::pos2(split_x - grip * 0.5, up.bottom()),
                        ));
                        if !center_ids.is_empty() || !right_ids.is_empty() {
                            let srect = egui::Rect::from_min_max(
                                egui::pos2(split_x - grip * 0.5, up.top()),
                                egui::pos2(split_x + grip * 0.5, up.bottom()),
                            );
                            let resp = ui.interact(srect, ui.id().with("zone_v_left"), egui::Sense::drag());
                            let hot = resp.hovered() || resp.dragged();
                            if hot {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                            }
                            if resp.dragged() {
                                self.splitter_dragging = true;
                                self.config.left_dock_width = (lw + resp.drag_delta().x).clamp(min_l, max_l);
                            }
                            if resp.drag_stopped() {
                                self.config.save();
                            }
                            draw_v_splitter(ui, split_x, up.top(), up.bottom(), hot);
                            x_left = split_x + grip * 0.5;
                        }
                    }

                    if !right_ids.is_empty() {
                        let avail = (x_right - x_left).max(220.0);
                        let min_r = 190.0;
                        let max_r = (avail - 190.0).max(min_r);
                        let rw = self.config.right_dock_width.clamp(min_r, max_r);
                        let split_x = x_right - rw;
                        right_zone_rect = Some(egui::Rect::from_min_max(
                            egui::pos2(split_x + grip * 0.5, up.top()),
                            up.right_bottom(),
                        ));
                        if !center_ids.is_empty() {
                            let srect = egui::Rect::from_min_max(
                                egui::pos2(split_x - grip * 0.5, up.top()),
                                egui::pos2(split_x + grip * 0.5, up.bottom()),
                            );
                            let resp = ui.interact(srect, ui.id().with("zone_v_right"), egui::Sense::drag());
                            let hot = resp.hovered() || resp.dragged();
                            if hot {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                            }
                            if resp.dragged() {
                                self.splitter_dragging = true;
                                self.config.right_dock_width = (rw - resp.drag_delta().x).clamp(min_r, max_r);
                            }
                            if resp.drag_stopped() {
                                self.config.save();
                            }
                            draw_v_splitter(ui, split_x, up.top(), up.bottom(), hot);
                            x_right = split_x - grip * 0.5;
                        }
                    }

                    if !center_ids.is_empty() && x_right > x_left + 40.0 {
                        center_zone_rect = Some(egui::Rect::from_min_max(
                            egui::pos2(x_left, up.top()),
                            egui::pos2(x_right, up.bottom()),
                        ));
                    }
                }

                // Compute live drag target BEFORE laying out panels so siblings SLIDE APART smoothly!
                let pop_pill_rect = egui::Rect::from_center_size(
                    egui::pos2(full.center().x, full.top() + 26.0),
                    egui::vec2(210.0, 32.0),
                );
                if let Some(_dragged) = drag_id {
                    needs_anim_repaint = true;
                    let target = compute_live_drop_target(
                        full,
                        pop_pill_rect,
                        ctx.screen_rect(),
                        pointer_opt,
                        left_zone_rect,
                        &left_ids,
                        right_zone_rect,
                        &right_ids,
                        bottom_rect,
                        &bottom_ids,
                        center_zone_rect,
                        &center_ids,
                    );
                    self.drag_target = target;
                    let new_gap_key = match target {
                        Some(DropTarget::Insert { zone, index }) => Some((zone, index)),
                        Some(DropTarget::CenterTab { index }) => Some((PanelPlacement::Center, index)),
                        _ => None,
                    };
                    if new_gap_key != self.last_gap_key {
                        self.last_gap_key = new_gap_key;
                        self.drag_gap_anim = 0.25;
                    }
                    self.drag_gap_anim = lerp_f32(self.drag_gap_anim, 1.0, damp);
                }

                let active_gap = self.drag_target;
                let gap_t = self.drag_gap_anim;

                // Render Left, Right, Bottom, Center with LIVE gap insertion & animated rects!
                if let Some(lr) = left_zone_rect {
                    let gap_idx = match active_gap {
                        Some(DropTarget::Insert { zone: PanelPlacement::Left, index }) => Some((index, gap_t)),
                        _ => None,
                    };
                    let mut lui = ui.new_child(egui::UiBuilder::new().max_rect(lr));
                    if self.render_animated_zone(&mut lui, PanelPlacement::Left, &left_ids, &stats, false, gap_idx, damp, &mut actions) {
                        needs_anim_repaint = true;
                    }
                }
                if let Some(rr) = right_zone_rect {
                    let gap_idx = match active_gap {
                        Some(DropTarget::Insert { zone: PanelPlacement::Right, index }) => Some((index, gap_t)),
                        _ => None,
                    };
                    let mut rui = ui.new_child(egui::UiBuilder::new().max_rect(rr));
                    if self.render_animated_zone(&mut rui, PanelPlacement::Right, &right_ids, &stats, false, gap_idx, damp, &mut actions) {
                        needs_anim_repaint = true;
                    }
                }
                if let Some(br) = bottom_rect {
                    let gap_idx = match active_gap {
                        Some(DropTarget::Insert { zone: PanelPlacement::Bottom, index }) => Some((index, gap_t)),
                        _ => None,
                    };
                    let mut bui = ui.new_child(egui::UiBuilder::new().max_rect(br));
                    if self.render_animated_zone(&mut bui, PanelPlacement::Bottom, &bottom_ids, &stats, true, gap_idx, damp, &mut actions) {
                        needs_anim_repaint = true;
                    }
                }
                if let Some(cr) = center_zone_rect {
                    let mut cui = ui.new_child(egui::UiBuilder::new().max_rect(cr));
                    if self.render_center_tabs(&mut cui, &center_ids, &stats, damp, &mut actions) {
                        needs_anim_repaint = true;
                    }
                }

                // Subtle live edge indicators & magnetic "Pop Out OS Window" badge while holding a panel
                if let Some(dragged) = drag_id {
                    let p = ui.painter();
                    let show_edge = |rect: egui::Rect, lbl: &str, active: bool| {
                        let fill = if active {
                            egui::Color32::from_rgba_unmultiplied(245, 243, 238, 36)
                        } else {
                            egui::Color32::from_rgba_unmultiplied(15, 15, 15, 130)
                        };
                        let stroke = egui::Stroke::new(if active { 1.8 } else { 1.0 }, if active { MARBLE } else { STRONG_LINE });
                        p.rect_filled(rect, 6.0, fill);
                        p.rect_stroke(rect, 6.0, stroke);
                        p.text(rect.center(), egui::Align2::CENTER_CENTER, lbl, egui::FontId::proportional(11.5), if active { MARBLE } else { STONE });
                    };

                    // Show edge create strips only if that zone is currently empty
                    if left_zone_rect.is_none() {
                        let er = egui::Rect::from_min_max(full.left_top(), egui::pos2(full.left() + 72.0, full.bottom()));
                        let hot = matches!(active_gap, Some(DropTarget::Insert { zone: PanelPlacement::Left, .. }));
                        show_edge(er, "LEFT", hot);
                    }
                    if right_zone_rect.is_none() {
                        let er = egui::Rect::from_min_max(egui::pos2(full.right() - 72.0, full.top()), full.right_bottom());
                        let hot = matches!(active_gap, Some(DropTarget::Insert { zone: PanelPlacement::Right, .. }));
                        show_edge(er, "RIGHT", hot);
                    }
                    if bottom_rect.is_none() {
                        let er = egui::Rect::from_min_max(egui::pos2(full.left(), full.bottom() - 72.0), full.right_bottom());
                        let hot = matches!(active_gap, Some(DropTarget::Insert { zone: PanelPlacement::Bottom, .. }));
                        show_edge(er, "BOTTOM", hot);
                    }
                    if center_zone_rect.is_none() {
                        let er = egui::Rect::from_center_size(full.center(), egui::vec2(150.0, 56.0));
                        let hot = matches!(active_gap, Some(DropTarget::CenterTab { .. }));
                        show_edge(er, "CENTER TAB", hot);
                    }

                    // Top magnetic OS Window pop-out pill
                    let os_hot = matches!(active_gap, Some(DropTarget::OsWindow));
                    show_edge(pop_pill_rect, "Drop for OS Window", os_hot);

                    // Ghost card smoothly following cursor
                    if let Some(pt) = pointer_opt {
                        let ghost_pos = self
                            .drag_ghost_pos
                            .map(|gp| egui::pos2(lerp_f32(gp.x, pt.x, (damp * 1.6).min(1.0)), lerp_f32(gp.y, pt.y, (damp * 1.6).min(1.0))))
                            .unwrap_or(pt);
                        self.drag_ghost_pos = Some(ghost_pos);
                        let gr = egui::Rect::from_center_size(ghost_pos + egui::vec2(0.0, 18.0), egui::vec2(150.0, 34.0));
                        p.rect_filled(gr, 5.0, egui::Color32::from_rgba_unmultiplied(16, 16, 16, 225));
                        p.rect_stroke(gr, 5.0, egui::Stroke::new(1.5, MARBLE));
                        let tag = match active_gap {
                            Some(DropTarget::OsWindow) => format!("{}  ->  OS Window", dragged.short_label()),
                            Some(DropTarget::CenterTab { .. }) => format!("{}  ->  Center", dragged.short_label()),
                            Some(DropTarget::Insert { zone, .. }) => format!("{}  ->  {}", dragged.short_label(), zone.label()),
                            None => dragged.label().to_string(),
                        };
                        p.text(gr.center(), egui::Align2::CENTER_CENTER, tag, egui::FontId::proportional(11.5), MARBLE);
                    }

                    // Commit drop on mouse release!
                    if ctx.input(|i| i.pointer.any_released()) {
                        match active_gap {
                            Some(DropTarget::Insert { zone, index }) => {
                                actions.push(PanelAction::Insert(dragged, zone, index));
                            }
                            Some(DropTarget::CenterTab { index }) => {
                                actions.push(PanelAction::Insert(dragged, PanelPlacement::Center, index));
                            }
                            Some(DropTarget::OsWindow) => {
                                actions.push(PanelAction::Place(dragged, PanelPlacement::OsWindow));
                            }
                            None => {
                                self.dragging_panel = None;
                                self.drag_target = None;
                                self.drag_ghost_pos = None;
                                self.drag_gap_anim = 0.0;
                                self.last_gap_key = None;
                            }
                        }
                    }
                } else {
                    self.drag_ghost_pos = None;
                }
            });

        // In-App Floating Windows (use native OS window button in Panels or pop out from docked header to detach)
        if !self.game_mode {
            let float_ids = self.zone_panels(PanelPlacement::Float);
            for id in float_ids {
                let mut open = true;
                egui::Window::new(id.label())
                    .id(egui::Id::new(("livora_float", id)))
                    .open(&mut open)
                    .resizable(true)
                    .collapsible(true)
                    .default_size(id.default_window_size())
                    .frame(floating_window_frame())
                    .show(ctx, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("Dock:").small().color(STONE));
                            if subtle_btn(ui, "Left").clicked() {
                                actions.push(PanelAction::Place(id, PanelPlacement::Left));
                            }
                            if subtle_btn(ui, "Right").clicked() {
                                actions.push(PanelAction::Place(id, PanelPlacement::Right));
                            }
                            if subtle_btn(ui, "Bottom").clicked() {
                                actions.push(PanelAction::Place(id, PanelPlacement::Bottom));
                            }
                            if subtle_btn(ui, "Center").clicked() {
                                actions.push(PanelAction::Place(id, PanelPlacement::Center));
                            }
                            if subtle_btn(ui, "OS Win").clicked() {
                                actions.push(PanelAction::Place(id, PanelPlacement::OsWindow));
                            }
                        });
                        ui.separator();
                        self.render_panel_content(ui, id, &stats);
                    });
                if !open {
                    actions.push(PanelAction::Hide(id));
                }
            }

            // TRUE Standalone OS Windows (drag anywhere across screen or 2nd monitor!)
            let os_ids = self.zone_panels(PanelPlacement::OsWindow);
            for id in os_ids {
                let vp_id = egui::ViewportId::from_hash_of(("livora_os_vp", id));
                let builder = egui::ViewportBuilder::default()
                    .with_title(format!("Livora — {}", id.label()))
                    .with_inner_size(id.default_window_size())
                    .with_resizable(true)
                    .with_min_inner_size([260.0, 180.0]);
                let stats_clone = stats.clone();
                let mut vp_actions = Vec::new();
                let mut close_vp = false;
                ctx.show_viewport_immediate(vp_id, builder, |vctx, _class| {
                    if vctx.input(|i| i.viewport().close_requested()) {
                        close_vp = true;
                    }
                    egui::CentralPanel::default()
                        .frame(egui::Frame::none().fill(ONYX).inner_margin(egui::Margin::same(10.0)))
                        .show(vctx, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(egui::RichText::new(id.label()).strong().color(MARBLE));
                                ui.separator();
                                for (pl, lbl) in [
                                    (PanelPlacement::Center, "Center"),
                                    (PanelPlacement::Left, "Left"),
                                    (PanelPlacement::Right, "Right"),
                                    (PanelPlacement::Bottom, "Bottom"),
                                ] {
                                    if subtle_btn(ui, lbl).clicked() {
                                        vp_actions.push(PanelAction::Place(id, pl));
                                    }
                                }
                            });
                            ui.separator();
                            self.render_panel_content(ui, id, &stats_clone);
                        });
                });
                actions.extend(vp_actions);
                if close_vp {
                    actions.push(PanelAction::Hide(id));
                }
            }
        }

        self.apply_actions(actions);
        needs_anim_repaint
    }

    fn render_center_tabs(
        &mut self,
        ui: &mut egui::Ui,
        ids: &[PanelId],
        stats: &livora_capture::PcStreamStats,
        damp: f32,
        actions: &mut Vec<PanelAction>,
    ) -> bool {
        let mut animating = false;
        let rect = ui.available_rect_before_wrap();
        ui.painter().rect_filled(rect, 6.0, ONYX);
        ui.painter().rect_stroke(rect, 6.0, egui::Stroke::new(1.0_f32, HAIRLINE));
        let inner = rect.shrink(6.0);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));

        if !ids.contains(&self.config.active_center_tab) {
            self.config.active_center_tab = ids[0];
        }
        let active = self.config.active_center_tab;

        let mut active_tab_rect: Option<egui::Rect> = None;
        child.horizontal(|ui| {
            for &id in ids {
                let is_act = id == active;
                let color = if is_act { MARBLE } else { STONE };
                let resp = ui.add(
                    egui::Button::new(egui::RichText::new(id.short_label()).color(color).size(12.0))
                        .fill(egui::Color32::TRANSPARENT)
                        .stroke(egui::Stroke::NONE)
                        .sense(egui::Sense::click_and_drag())
                        .min_size(egui::vec2(0.0, 24.0)),
                );
                if resp.drag_started() {
                    actions.push(PanelAction::StartDrag(id));
                }
                if resp.clicked() {
                    self.config.active_center_tab = id;
                    self.config.save();
                }
                if is_act {
                    active_tab_rect = Some(resp.rect);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if draw_close_icon_btn(ui, "Hide").clicked() {
                    actions.push(PanelAction::Hide(active));
                }
                if draw_pop_icon_btn(ui, "Pop out OS window").clicked() {
                    actions.push(PanelAction::Place(active, PanelPlacement::OsWindow));
                }
            });
        });

        // Smooth sliding underline indicator across Center tabs!
        if let Some(tr) = active_tab_rect {
            let tx = tr.left() + 4.0;
            let tw = (tr.width() - 8.0).max(12.0);
            let cur_x = self.anim_tab_x.unwrap_or(tx);
            let cur_w = self.anim_tab_w.unwrap_or(tw);
            let nx = lerp_f32(cur_x, tx, damp);
            let nw = lerp_f32(cur_w, tw, damp);
            if (nx - tx).abs() > 0.5 || (nw - tw).abs() > 0.5 {
                animating = true;
            }
            self.anim_tab_x = Some(nx);
            self.anim_tab_w = Some(nw);
            let y = tr.bottom() - 1.0;
            child.painter().line_segment(
                [egui::pos2(nx, y), egui::pos2(nx + nw, y)],
                egui::Stroke::new(1.8_f32, MARBLE),
            );
        }

        child.add_space(3.0);
        let avail = child.available_rect_before_wrap();
        let mut body = child.new_child(egui::UiBuilder::new().max_rect(avail));
        self.render_panel_content(&mut body, active, stats);
        animating
    }

    fn render_animated_zone(
        &mut self,
        ui: &mut egui::Ui,
        _zone: PanelPlacement,
        ids: &[PanelId],
        stats: &livora_capture::PcStreamStats,
        horizontal: bool,
        gap_info: Option<(usize, f32)>,
        damp: f32,
        actions: &mut Vec<PanelAction>,
    ) -> bool {
        let mut animating = false;
        let full = ui.available_rect_before_wrap();
        ui.painter().rect_filled(full, 6.0, ONYX);
        ui.painter().rect_stroke(full, 6.0, egui::Stroke::new(1.0_f32, HAIRLINE));
        let inner = full.shrink(6.0);
        if ids.is_empty() {
            return false;
        }
        let grip = 10.0_f32;
        let gap_span = match gap_info {
            Some((_, t)) => (if horizontal { 72.0 } else { 58.0 }) * t.clamp(0.0, 1.0),
            None => 0.0,
        };
        let total_span = if horizontal { inner.width() } else { inner.height() };
        let usable = (total_span - grip * (ids.len().saturating_sub(1) as f32) - gap_span).max(60.0);
        let weights: Vec<f32> = ids.iter().map(|&id| self.config.panel_weight(id)).collect();
        let total_weight: f32 = weights.iter().sum::<f32>().max(0.1);

        // Compute target rects while sliding siblings apart at `gap_info`!
        let mut cursor = if horizontal { inner.left() } else { inner.top() };
        let mut gap_rect: Option<egui::Rect> = None;
        let mut targets: Vec<(PanelId, egui::Rect)> = Vec::with_capacity(ids.len());

        for (i, &id) in ids.iter().enumerate() {
            if let Some((gi, _)) = gap_info {
                if gi == i && gap_span > 2.0 {
                    gap_rect = Some(if horizontal {
                        egui::Rect::from_min_max(
                            egui::pos2(cursor, inner.top()),
                            egui::pos2(cursor + gap_span, inner.bottom()),
                        )
                    } else {
                        egui::Rect::from_min_max(
                            egui::pos2(inner.left(), cursor),
                            egui::pos2(inner.right(), cursor + gap_span),
                        )
                    });
                    cursor += gap_span;
                }
            }

            let max_end = if horizontal { inner.right() } else { inner.bottom() };
            let remaining = (max_end - cursor).max(1.0);
            let span = (usable * (weights[i] / total_weight)).max(24.0).min(remaining);
            let rect = if horizontal {
                egui::Rect::from_min_max(
                    egui::pos2(cursor, inner.top()),
                    egui::pos2((cursor + span).min(inner.right()).max(cursor), inner.bottom()),
                )
            } else {
                egui::Rect::from_min_max(
                    egui::pos2(inner.left(), cursor),
                    egui::pos2(inner.right(), (cursor + span).min(inner.bottom()).max(cursor)),
                )
            };
            targets.push((id, rect));
            cursor += span;

            if i + 1 < ids.len() {
                let next_id = ids[i + 1];
                let mid = cursor + grip * 0.5;
                let srect = if horizontal {
                    egui::Rect::from_min_max(
                        egui::pos2(cursor, inner.top()),
                        egui::pos2(cursor + grip, inner.bottom()),
                    )
                } else {
                    egui::Rect::from_min_max(
                        egui::pos2(inner.left(), cursor),
                        egui::pos2(inner.right(), cursor + grip),
                    )
                };
                let resp = ui.interact(
                    srect,
                    ui.id().with(("wsplit", id, next_id, horizontal)),
                    egui::Sense::drag(),
                );
                let hot = resp.hovered() || resp.dragged();
                if hot {
                    ui.ctx().set_cursor_icon(if horizontal {
                        egui::CursorIcon::ResizeHorizontal
                    } else {
                        egui::CursorIcon::ResizeVertical
                    });
                }
                if resp.dragged() {
                    self.splitter_dragging = true;
                    let px = if horizontal { resp.drag_delta().x } else { resp.drag_delta().y };
                    let dw = (px / usable) * total_weight;
                    let wa = self.config.panel_weight(id);
                    let wb = self.config.panel_weight(next_id);
                    let new_wa = (wa + dw).max(0.25);
                    let actual_dw = new_wa - wa;
                    let new_wb = (wb - actual_dw).max(0.25);
                    let final_dw = wb - new_wb;
                    self.config.panel_weights.insert(id, (wa + final_dw).max(0.25));
                    self.config.panel_weights.insert(next_id, new_wb);
                }
                if resp.drag_stopped() {
                    self.config.save();
                }
                if horizontal {
                    draw_v_splitter(ui, mid, inner.top(), inner.bottom(), hot);
                } else {
                    draw_h_splitter(ui, inner.left(), inner.right(), mid, hot);
                }
                cursor += grip;
            }
        }

        // Trailing gap after last panel
        if let Some((gi, _)) = gap_info {
            if gi >= ids.len() && gap_span > 2.0 {
                gap_rect = Some(if horizontal {
                    egui::Rect::from_min_max(
                        egui::pos2((inner.right() - gap_span).max(inner.left()), inner.top()),
                        inner.right_bottom(),
                    )
                } else {
                    egui::Rect::from_min_max(
                        egui::pos2(inner.left(), (inner.bottom() - gap_span).max(inner.top())),
                        inner.right_bottom(),
                    )
                });
            }
        }

        // Paint live open insertion slot where siblings moved aside!
        if let Some(gr) = gap_rect {
            let p = ui.painter();
            let slot = gr.shrink(2.0);
            p.rect_filled(slot, 5.0, egui::Color32::from_rgba_unmultiplied(245, 243, 238, 22));
            p.rect_stroke(slot, 5.0, egui::Stroke::new(1.5, MARBLE));
        }

        // Animate & render every panel in this zone
        for (id, target_rect) in targets {
            let draw_rect = if self.splitter_dragging {
                self.anim_rects.insert(id, target_rect);
                target_rect
            } else if let Some(&prev) = self.anim_rects.get(&id) {
                if rect_close(prev, target_rect) {
                    self.anim_rects.insert(id, target_rect);
                    target_rect
                } else {
                    animating = true;
                    let nr = lerp_rect(prev, target_rect, damp);
                    self.anim_rects.insert(id, nr);
                    nr
                }
            } else {
                self.anim_rects.insert(id, target_rect);
                target_rect
            };

            let dimmed = self.dragging_panel == Some(id);
            let mut pui = ui.new_child(egui::UiBuilder::new().max_rect(draw_rect));
            pui.set_clip_rect(draw_rect);
            self.render_panel_header(&mut pui, id, actions, true);
            pui.add_space(2.0);
            let body_rect = pui.available_rect_before_wrap();
            let mut bui = pui.new_child(egui::UiBuilder::new().max_rect(body_rect));
            bui.set_clip_rect(body_rect);
            self.render_panel_content(&mut bui, id, stats);
            if dimmed {
                ui.painter().rect_filled(
                    draw_rect,
                    4.0,
                    egui::Color32::from_rgba_unmultiplied(0, 0, 0, 145),
                );
            }
        }
        animating
    }

    fn render_panel_header(
        &self,
        ui: &mut egui::Ui,
        id: PanelId,
        actions: &mut Vec<PanelAction>,
        draggable: bool,
    ) {
        ui.horizontal(|ui| {
            // Entire left label area acts as a smooth hold-and-drag handle (no bulky Dock dropdown!)
            let text = id.short_label();
            let handle_w = (ui.available_width() - 44.0).max(40.0);
            let (hr, hresp) = ui.allocate_exact_size(egui::vec2(handle_w, 18.0), if draggable {
                egui::Sense::drag()
            } else {
                egui::Sense::hover()
            });
            let hov_t = ui.ctx().animate_bool_with_time(hresp.id.with("h"), hresp.hovered(), 0.10);
            if draggable && hresp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            }
            if draggable && hresp.drag_started() {
                actions.push(PanelAction::StartDrag(id));
            }
            let title_col = lerp_color(STONE, MARBLE, hov_t);
            ui.painter().text(
                egui::pos2(hr.left() + 1.0, hr.center().y),
                egui::Align2::LEFT_CENTER,
                text.to_uppercase(),
                egui::FontId::proportional(10.0),
                title_col,
            );
            // Subtle drag-grip ticks on hover
            if draggable && hov_t > 0.05 {
                let gx = hr.left() + (text.len() as f32 * 6.8) + 8.0;
                if gx + 12.0 < hr.right() {
                    let gc = egui::Color32::from_rgba_unmultiplied(143, 139, 132, (hov_t * 170.0) as u8);
                    ui.painter().line_segment([egui::pos2(gx, hr.center().y - 2.0), egui::pos2(gx + 10.0, hr.center().y - 2.0)], egui::Stroke::new(1.0, gc));
                    ui.painter().line_segment([egui::pos2(gx, hr.center().y + 2.0), egui::pos2(gx + 10.0, hr.center().y + 2.0)], egui::Stroke::new(1.0, gc));
                }
            }
            if draggable {
                hresp.on_hover_text("Hold and drag to any section or outside window");
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if draw_close_icon_btn(ui, "Hide").clicked() {
                    actions.push(PanelAction::Hide(id));
                }
                if draw_pop_icon_btn(ui, "Pop out OS window").clicked() {
                    actions.push(PanelAction::Place(id, PanelPlacement::OsWindow));
                }
            });
        });
    }

    fn render_panel_content(
        &mut self,
        ui: &mut egui::Ui,
        id: PanelId,
        stats: &livora_capture::PcStreamStats,
    ) {
        if id == PanelId::Preview {
            self.render_preview_surface(ui);
            return;
        }
        if id == PanelId::Console {
            self.render_console_body(ui);
            return;
        }
        egui::ScrollArea::vertical()
            .id_salt(("panel_scroll", id))
            .show(ui, |ui| match id {
                PanelId::Preview => unreachable!(),
                PanelId::Sources => self.render_sources_body(ui),
                PanelId::Audio => self.render_audio_body(ui),
                PanelId::Stream => self.render_stream_summary_body(ui),
                PanelId::Health => self.render_health_body(ui, stats),
                PanelId::Settings => self.render_settings_body(ui),
                PanelId::Presets => self.render_presets_body(ui),
                PanelId::Scenes => self.render_scene_manager_body(ui),
                PanelId::Console => unreachable!(),
                PanelId::Stats => self.render_stats_body(ui, stats),
                PanelId::About => self.render_about_body(ui),
            });
    }

    fn render_preview_surface(&mut self, ui: &mut egui::Ui) {
        let rect = ui.available_rect_before_wrap();
        ui.painter().rect_filled(rect, 6.0, OBSIDIAN);
        ui.painter().rect_stroke(rect, 6.0, egui::Stroke::new(1.0_f32, HAIRLINE));

        if !self.config.is_panel_visible(PanelId::Preview) {
            ui.centered_and_justified(|ui| {
                ui.label(egui::RichText::new("Preview paused").color(STONE));
            });
            return;
        }
        if let Some(ref tex) = self.preview_tex {
            let zoom = self.config.preview_zoom.clamp(0.4, 1.0);
            let inner = rect.shrink(3.0);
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
            let msg = if self.config.source_kind == CaptureSourceKind::Window {
                "Pick an open window in Sources"
            } else {
                "Select a screen in Sources"
            };
            ui.centered_and_justified(|ui| {
                ui.label(egui::RichText::new(msg).color(STONE));
            });
        }
    }

    fn render_sources_body(&mut self, ui: &mut egui::Ui) {
        let live_stats = self.engine.stats();
        if live_stats.is_running {
            let mismatch = self.is_source_mismatched(&live_stats);
            let frame_stroke = if mismatch { STRONG_LINE } else { HAIRLINE };
            egui::Frame::none()
                .fill(BASALT)
                .stroke(egui::Stroke::new(1.0, frame_stroke))
                .rounding(4.0)
                .inner_margin(6.0)
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let status_line = if live_stats.source_fallback_active {
                            format!("LIVE: {} (FALLBACK SLATE)", live_stats.active_source_label)
                        } else {
                            format!("LIVE: {}", live_stats.active_source_label)
                        };
                        ui.label(egui::RichText::new(status_line).small().strong().color(MARBLE));
                        if mismatch {
                            if pill_button(ui, "Apply Live", true).clicked() {
                                self.pending_apply_live = true;
                            }
                        } else if live_stats.live_switch_available {
                            ui.label(egui::RichText::new("0ms live-switch").small().color(STONE));
                        }
                    });
                    if mismatch {
                        ui.label(
                            egui::RichText::new("Broadcast differs from preview. Click Apply Live to restart with selected source.")
                                .small()
                                .color(STONE),
                        );
                    }
                });
            ui.add_space(5.0);
        }
        ui.horizontal_wrapped(|ui| {
            if pill_button(ui, "Entire Screen", self.config.source_kind == CaptureSourceKind::Display).clicked() {
                self.config.source_kind = CaptureSourceKind::Display;
                self.config.save();
                self.sync_preview_target();
                self.notify_source_changed();
            }
            if pill_button(ui, "Single Window", self.config.source_kind == CaptureSourceKind::Window).clicked() {
                self.config.source_kind = CaptureSourceKind::Window;
                self.refresh_sources();
                self.config.save();
                self.sync_preview_target();
                self.notify_source_changed();
            }
            if subtle_btn(ui, "Refresh").clicked() {
                self.refresh_sources();
            }
            if subtle_btn(ui, "Manage").clicked() {
                self.show_panel(PanelId::Scenes);
            }
        });
        ui.add_space(5.0);
        match self.config.source_kind {
            CaptureSourceKind::Display => {
                let cur = self
                    .monitors
                    .get(self.config.selected_monitor_idx)
                    .map(|m| m.label())
                    .unwrap_or_else(|| "Primary Display".into());
                let mut mon_changed = false;
                egui::ComboBox::from_id_salt("mon_pick")
                    .selected_text(cur)
                    .width((ui.available_width() - 4.0).max(110.0))
                    .show_ui(ui, |ui| {
                        for m in &self.monitors {
                            if ui
                                .selectable_label(self.config.selected_monitor_idx == m.index, m.label())
                                .clicked()
                            {
                                self.config.selected_monitor_idx = m.index;
                                mon_changed = true;
                            }
                        }
                    });
                if mon_changed {
                    self.config.save();
                    self.sync_preview_target();
                    self.notify_source_changed();
                }
                ui.add_space(4.0);
                if self.probe.has_ddagrab {
                    if ui.checkbox(&mut self.config.prefer_dxgi, "DXGI GPU capture").changed() {
                        self.config.save();
                        self.notify_source_changed();
                    }
                    if !self.config.prefer_dxgi {
                        ui.label(
                            egui::RichText::new("Using BitBlt pipe (0ms switch). Enable DXGI for zero-copy 60-240 fps.")
                                .small()
                                .color(STONE),
                        );
                    }
                }
            }
            CaptureSourceKind::Window => {
                let cur = self
                    .windows
                    .iter()
                    .find(|w| w.hwnd == self.selected_window_hwnd)
                    .map(|w| w.display_title())
                    .unwrap_or_else(|| "Choose open window...".to_string());
                let mut win_changed = false;
                let combo_resp = egui::ComboBox::from_id_salt("win_pick")
                    .selected_text(cur)
                    .width((ui.available_width() - 4.0).max(110.0))
                    .show_ui(ui, |ui| {
                        if self.windows.is_empty() {
                            ui.label(egui::RichText::new("No open windows found -- click Refresh").small().color(STONE));
                        }
                        let mut saw_minimized = false;
                        for w in &self.windows {
                            if w.is_minimized && !saw_minimized {
                                saw_minimized = true;
                                ui.separator();
                                ui.label(egui::RichText::new("Minimized (restore to capture)").small().color(STONE));
                            }
                            let label = if w.is_minimized {
                                format!("{} [Minimized]", w.display_title())
                            } else {
                                format!("{} ({}x{})", w.display_title(), w.width, w.height)
                            };
                            if ui
                                .selectable_label(self.selected_window_hwnd == w.hwnd, label)
                                .clicked()
                            {
                                self.selected_window_hwnd = w.hwnd;
                                self.config.selected_window_title = w.title.clone();
                                win_changed = true;
                            }
                        }
                    });
                if combo_resp.response.clicked() {
                    self.last_window_refresh = Instant::now();
                    self.refresh_sources();
                }
                if win_changed {
                    self.config.save();
                    self.sync_preview_target();
                    self.notify_source_changed();
                }
                ui.add_space(3.0);
                let sel_win = self.windows.iter().find(|w| w.hwnd == self.selected_window_hwnd);
                let note = match sel_win {
                    None if !self.config.selected_window_title.trim().is_empty() => {
                        "Previously selected window closed -- choose an open window."
                    }
                    Some(w) if w.is_minimized => {
                        "Selected window is minimized -- restore it to preview or go live."
                    }
                    Some(_) => "Live-refreshed list. Isolated preview via PrintWindow.",
                    None => "Pick an active window (auto-refreshes every 1.2s).",
                };
                ui.label(
                    egui::RichText::new(note)
                        .small()
                        .color(if sel_win.is_some_and(|w| !w.is_minimized) { STONE } else { MARBLE }),
                );
            }
        }
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            let scenes: Vec<(String, CaptureSourceKind)> = self
                .config
                .scenes
                .iter()
                .map(|s| (s.name.clone(), s.source_kind))
                .collect();
            for (name, _kind) in scenes {
                if pill_button(ui, &name, self.config.active_scene == name).clicked() {
                    self.apply_scene(name);
                }
            }
        });
    }

    fn render_audio_body(&mut self, ui: &mut egui::Ui) {
        let mut restart = false;

        ui.horizontal(|ui| {
            if ui.checkbox(&mut self.config.desktop_audio_enabled, "Desktop").changed() {
                restart = true;
                self.config.save();
            }
            if pill_button(
                ui,
                if self.config.desktop_muted { "Muted" } else { "Mute" },
                self.config.desktop_muted,
            )
            .clicked()
            {
                self.config.desktop_muted = !self.config.desktop_muted;
                self.audio_controls.set_desktop_muted(self.config.desktop_muted);
                self.config.save();
            }
        });
        if ui
            .add(
                egui::Slider::new(&mut self.config.desktop_gain, 0.0..=2.0)
                    .custom_formatter(|v, _| format!("{v:.1}x")),
            )
            .changed()
        {
            self.audio_controls.set_desktop_gain(self.config.desktop_gain);
            self.config.save();
        }
        ui.add(
            egui::ProgressBar::new(self.smooth_desktop_peak)
                .desired_height(3.0)
                .fill(MARBLE),
        );
        ui.add_space(4.0);

        ui.horizontal(|ui| {
            if ui.checkbox(&mut self.config.mic_audio_enabled, "Mic").changed() {
                restart = true;
                self.config.save();
            }
            if pill_button(
                ui,
                if self.config.mic_muted { "Muted" } else { "Mute" },
                self.config.mic_muted,
            )
            .clicked()
            {
                self.config.mic_muted = !self.config.mic_muted;
                self.audio_controls.set_mic_muted(self.config.mic_muted);
                self.config.save();
            }
        });
        if ui
            .add(
                egui::Slider::new(&mut self.config.mic_gain, 0.0..=2.0)
                    .custom_formatter(|v, _| format!("{v:.1}x")),
            )
            .changed()
        {
            self.audio_controls.set_mic_gain(self.config.mic_gain);
            self.config.save();
        }
        ui.add(
            egui::ProgressBar::new(self.smooth_mic_peak)
                .desired_height(3.0)
                .fill(egui::Color32::from_rgb(190, 186, 178)),
        );
        ui.add_space(4.0);

        let gate_txt = if self.config.mic_noise_gate_db <= -79.0 {
            "off"
        } else if self.audio_controls.is_gate_open() {
            "open"
        } else {
            "closed"
        };
        if ui
            .add(egui::Slider::new(&mut self.config.mic_noise_gate_db, -80.0..=-10.0).text(format!("Gate ({gate_txt})")))
            .changed()
        {
            self.audio_controls.set_noise_gate_db(self.config.mic_noise_gate_db);
            self.config.save();
        }
        if let Some(ref cap) = self.audio_capture {
            if cap.is_call_mode_output() {
                ui.label(egui::RichText::new("Warning: Bluetooth Hands-Free output detected (mono call quality). Switch Windows output to Stereo/A2DP.").small().color(MARBLE));
            }
            if let Some(ref err) = cap.desktop_error {
                ui.label(egui::RichText::new(format!("Desktop err: {err}")).small().color(STONE));
            }
            if let Some(ref err) = cap.mic_error {
                ui.label(egui::RichText::new(format!("Mic err: {err}")).small().color(MARBLE));
                if err.contains("0x80070005") && subtle_btn(ui, "Open Mic Privacy Settings").clicked() {
                    #[cfg(windows)]
                    let _ = std::process::Command::new("explorer")
                        .arg("ms-settings:privacy-microphone")
                        .spawn();
                }
            }
        }

        if restart {
            self.restart_audio();
        }
    }

    fn render_stream_summary_body(&mut self, ui: &mut egui::Ui) {
        let mut active_names: Vec<&str> = Vec::new();
        for p in PlatformId::ALL {
            if self.config.destinations.get(&p).is_some_and(|d| d.enabled && d.has_key()) {
                active_names.push(p.label());
            }
        }
        let dest_text = if active_names.is_empty() {
            "No destination enabled".to_string()
        } else {
            active_names.join(" + ")
        };
        ui.label(egui::RichText::new(dest_text).color(MARBLE).size(12.5).strong());
        let res_str = if self.config.output_width == 0 || self.config.output_height == 0 {
            "Native".to_string()
        } else {
            format!("{}x{}", self.config.output_width, self.config.output_height)
        };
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
        if let Some(warn_txt) = self.ingest_warning() {
            ui.label(egui::RichText::new(format!("[WARN] {warn_txt}")).small().color(MARBLE));
        }
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            for p in PlatformId::ALL {
                let saved = self.config.destinations.get(&p).is_some_and(|d| d.has_key());
                let lbl = if saved {
                    format!("{}*", p.label())
                } else {
                    p.label().to_string()
                };
                if pill_button(
                    ui,
                    &lbl,
                    saved && self.config.destinations.get(&p).is_some_and(|d| d.enabled),
                )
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
                    self.open_settings(SettingsTab::StreamKeys);
                }
            }
        });
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if pill_button(ui, "Configure Keys", false).clicked() {
                self.open_settings(SettingsTab::StreamKeys);
            }
            if pill_button(ui, "Encoder", false).clicked() {
                self.open_settings(SettingsTab::Encoder);
            }
            if ui
                .checkbox(
                    &mut self.config.record_mp4,
                    format!("Record {}", self.config.record_format.ext().to_uppercase()),
                )
                .changed()
            {
                self.config.save();
            }
        });
    }

    fn render_full_stream_keys(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            for p in PlatformId::ALL {
                let saved = self.config.destinations.get(&p).is_some_and(|d| d.has_key());
                let label = if saved {
                    format!("{}*", p.label())
                } else {
                    p.label().to_string()
                };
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
        ui.add_space(4.0);
        ui.label(egui::RichText::new(self.selected_platform.hint()).small().color(STONE));
        ui.add_space(6.0);

        let mut need_save = false;
        if let Some(dest) = self.config.destinations.get_mut(&self.selected_platform) {
            ui.horizontal(|ui| {
                if ui.checkbox(&mut dest.enabled, "Enable destination").changed() {
                    need_save = true;
                }
                if dest.has_key() {
                    ui.label(egui::RichText::new("DPAPI encrypted").small().color(MARBLE));
                }
            });
            ui.add(
                egui::TextEdit::singleline(&mut self.draft_url)
                    .hint_text("rtmps://...")
                    .desired_width((ui.available_width() - 8.0).max(200.0)),
            );
            if let Some(backup) = self.selected_platform.backup_url() {
                if subtle_btn(ui, "Use Backup / Alternate Server").clicked() {
                    self.draft_url = backup.to_string();
                }
            }
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.draft_key)
                        .password(!self.show_key_text)
                        .hint_text("Paste stream key")
                        .desired_width((ui.available_width() - 150.0).max(120.0)),
                );
                if pill_button(ui, if self.show_key_text { "Hide" } else { "Show" }, false).clicked() {
                    self.show_key_text = !self.show_key_text;
                }
                if pill_button(ui, "Save Key", true).clicked() {
                    dest.url = self.draft_url.trim().to_string();
                    if !self.draft_key.trim().is_empty() {
                        if dest.set_stream_key(&self.draft_key) {
                            dest.enabled = true;
                            self.status_message = format!("Saved {} key (DPAPI)", self.selected_platform.label());
                        } else {
                            self.status_message = "DPAPI encryption failed -- key not saved".to_string();
                        }
                    } else if dest.url.starts_with("srt://") {
                        dest.enabled = true;
                        self.status_message = format!("Saved {} URL", self.selected_platform.label());
                    }
                    self.draft_key.clear();
                    self.show_key_text = false;
                    need_save = true;
                }
            });
            if dest.has_key() && subtle_btn(ui, "Clear saved key").clicked() {
                dest.encrypted_key_hex.clear();
                dest.enabled = false;
                need_save = true;
            }
        }
        if need_save {
            self.config.save();
        }
    }

    fn render_settings_body(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            for (tab, label) in [
                (SettingsTab::StreamKeys, "Stream Keys"),
                (SettingsTab::Video, "Video"),
                (SettingsTab::Encoder, "Encoder"),
                (SettingsTab::Audio, "Audio"),
                (SettingsTab::Recording, "Recording"),
                (SettingsTab::Overlays, "Overlays"),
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

        match self.settings_tab {
            SettingsTab::StreamKeys => self.render_full_stream_keys(ui),
            SettingsTab::Video => {
                ui.label(egui::RichText::new("RESOLUTION & FRAME RATE (UNLOCKED)").small().color(STONE));
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    let res_label = if self.config.output_width == 0 || self.config.output_height == 0 {
                        "Native".into()
                    } else {
                        format!("{}x{}", self.config.output_width, self.config.output_height)
                    };
                    egui::ComboBox::from_id_salt("set_res")
                        .selected_text(res_label)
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
                    if ui
                        .add(egui::DragValue::new(&mut self.config.output_width).range(0..=7680).prefix("W: "))
                        .changed()
                    {
                        if self.config.output_width == 0 || self.config.output_height == 0 {
                            if self.config.output_width == 0 {
                                self.config.output_height = 0;
                            }
                        } else {
                            self.config.output_width = self.config.output_width.max(160) & !1;
                        }
                        self.mark_config_dirty();
                    }
                    if ui
                        .add(egui::DragValue::new(&mut self.config.output_height).range(0..=4320).prefix("H: "))
                        .changed()
                    {
                        if self.config.output_width == 0 || self.config.output_height == 0 {
                            if self.config.output_height == 0 {
                                self.config.output_width = 0;
                            }
                        } else {
                            self.config.output_height = self.config.output_height.max(120) & !1;
                        }
                        self.mark_config_dirty();
                    }
                    if self.config.output_width == 0 && self.config.output_height == 0 {
                        ui.label(egui::RichText::new("Native").small().color(STONE));
                    }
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
                    if ui
                        .add(egui::DragValue::new(&mut self.config.fps).range(15..=240).suffix(" fps"))
                        .changed()
                    {
                        self.mark_config_dirty();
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
                ui.add_space(10.0);
                ui.separator();
                ui.add_space(6.0);
                ui.label(egui::RichText::new("PREVIEW QUALITY (SHARPNESS & FPS)").small().color(STONE));
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label("Preview Resolution:");
                    for (pw, lbl) in [
                        (640u32, "640p (Eco)"),
                        (1280, "720p (HD)"),
                        (1920, "1080p (Sharp)"),
                        (0, "Native 1:1"),
                    ] {
                        if pill_button(ui, lbl, self.config.preview_max_width == pw).clicked() {
                            self.config.preview_max_width = pw;
                            self.config.save();
                            self.sync_preview_target();
                        }
                    }
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label("Preview FPS:");
                    for pf in [15u32, 30, 60] {
                        if pill_button(ui, &format!("{pf}"), self.config.preview_fps == pf).clicked() {
                            self.config.preview_fps = pf;
                            self.config.save();
                            self.sync_preview_target();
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
                let cur_enc = if self.config.encoder_id == "auto" {
                    format!("Auto ({})", self.probe.recommended_id)
                } else {
                    self.config.encoder_id.clone()
                };
                egui::ComboBox::from_id_salt("set_enc_pro")
                    .selected_text(cur_enc)
                    .width(280.0)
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
                                .selectable_label(
                                    self.config.encoder_id == e.id,
                                    format!("{} [{}]", e.label, e.codec_family),
                                )
                                .clicked()
                            {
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
                            if t == LatencyTune::UltraLow {
                                self.config.b_frames = 0;
                            }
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
                    if ui
                        .add(egui::Slider::new(&mut self.config.cqp_qp, 12..=36).text("CQP QP (lower = sharper)"))
                        .changed()
                    {
                        self.mark_config_dirty();
                    }
                } else {
                    if ui
                        .add(
                            egui::Slider::new(&mut self.config.bitrate_kbps, 1500..=150_000)
                                .logarithmic(true)
                                .step_by(500.0)
                                .text("kbps"),
                        )
                        .changed()
                    {
                        self.mark_config_dirty();
                    }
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
                    if self.config.latency_tune == LatencyTune::UltraLow {
                        ui.label(egui::RichText::new("0 (forced by Ultra-Low)").small().color(STONE));
                    } else {
                        for bf in [0u32, 2, 4] {
                            if pill_button(ui, &format!("{bf}"), self.config.b_frames == bf).clicked() {
                                self.config.b_frames = bf;
                                self.config.save();
                            }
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
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    if self.probe.has_ddagrab && ui.checkbox(&mut self.config.prefer_dxgi, "DXGI GPU Capture (ddagrab)").changed() {
                        self.config.save();
                        self.notify_source_changed();
                    }
                    if pill_button(ui, "Record 3s Quality Test", false).clicked() {
                        self.start_test_recording_3s();
                    }
                });
            }
            SettingsTab::Audio => {
                self.render_audio_body(ui);
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.checkbox(&mut self.config.mic_high_pass, "80 Hz Mic High-Pass Filter (cuts fan/desk rumble)").changed() {
                        self.config.save();
                        self.restart_audio();
                    }
                    if subtle_btn(ui, "Refresh Devices").clicked() {
                        self.refresh_audio_devices();
                    }
                });
                ui.add_space(4.0);
                let out_sel = if self.config.selected_output_device.is_empty() { "System Default".to_string() } else { self.config.selected_output_device.clone() };
                egui::ComboBox::from_id_salt("pc_out_dev").selected_text(format!("Output: {out_sel}")).width(300.0).show_ui(ui, |ui| {
                    if ui.selectable_label(self.config.selected_output_device.is_empty(), "System Default").clicked() {
                        self.config.selected_output_device.clear();
                        self.config.save();
                        self.restart_audio();
                    }
                    for d in self.output_devices.clone() {
                        if ui.selectable_label(self.config.selected_output_device == d, &d).clicked() {
                            self.config.selected_output_device = d;
                            self.config.save();
                            self.restart_audio();
                        }
                    }
                });
                let in_sel = if self.config.selected_input_device.is_empty() { "System Default".to_string() } else { self.config.selected_input_device.clone() };
                egui::ComboBox::from_id_salt("pc_in_dev").selected_text(format!("Mic: {in_sel}")).width(300.0).show_ui(ui, |ui| {
                    if ui.selectable_label(self.config.selected_input_device.is_empty(), "System Default").clicked() {
                        self.config.selected_input_device.clear();
                        self.config.save();
                        self.restart_audio();
                    }
                    for d in self.input_devices.clone() {
                        if ui.selectable_label(self.config.selected_input_device == d, &d).clicked() {
                            self.config.selected_input_device = d;
                            self.config.save();
                            self.restart_audio();
                        }
                    }
                });
                ui.add_space(6.0);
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
                    ui.label(egui::RichText::new(format!("Active Loopback: {}", cap.desktop_device_label)).small().color(STONE));
                    ui.label(egui::RichText::new(format!("Active Mic: {}", cap.mic_device_label)).small().color(STONE));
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
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut self.config.recordings_dir)
                                .hint_text(default_pc_recordings_dir().to_string_lossy().as_ref())
                                .desired_width((ui.available_width() - 90.0).max(160.0)),
                        )
                        .changed()
                    {
                        self.mark_config_dirty();
                    }
                    if pill_button(ui, "Browse...", false).clicked() {
                        if let Some(chosen) = pick_folder_dialog("Select Livora Recordings Folder") {
                            self.config.recordings_dir = chosen;
                            self.config.save();
                        }
                    }
                });
                ui.add_space(6.0);
                if ui.checkbox(&mut self.config.record_mp4, "Auto-record locally when going live (-f tee)").changed() {
                    self.config.save();
                }
                if ui.checkbox(&mut self.config.auto_reconnect, "Auto-reconnect dropped live streams (exponential backoff)").changed() {
                    if !self.config.auto_reconnect {
                        self.was_streaming = false;
                        self.reconnect_at = None;
                        self.reconnect_attempt = 0;
                        self.reconnect_healthy_since = None;
                    }
                    self.config.save();
                }
                if ui.checkbox(&mut self.config.replay_buffer_enabled, "Enable 60s Instant Replay buffer while Live/Recording (MKV, Ctrl+Shift+F10 focused)").changed() {
                    self.config.save();
                }
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    if pill_button(ui, "Open Recordings Folder", false).clicked() {
                        let dir = self.active_recordings_dir();
                        let _ = std::fs::create_dir_all(&dir);
                        #[cfg(windows)]
                        let _ = std::process::Command::new("explorer").arg(dir).spawn();
                    }
                    if pill_button(ui, "Record 3s Quality Test", false).clicked() {
                        self.start_test_recording_3s();
                    }
                });
            }
            SettingsTab::Overlays => {
                ui.label(egui::RichText::new("TEXT OVERLAY (OPTIONAL, EMPTY = OFF)").small().color(STONE));
                if ui.add(egui::TextEdit::singleline(&mut self.config.overlay_text).hint_text("e.g. LIVE: BGMI").desired_width(280.0)).changed() {
                    self.mark_config_dirty();
                }
                ui.horizontal(|ui| {
                    if ui.add(egui::DragValue::new(&mut self.config.overlay_text_x).prefix("X: ")).changed() { self.mark_config_dirty(); }
                    if ui.add(egui::DragValue::new(&mut self.config.overlay_text_y).prefix("Y: ")).changed() { self.mark_config_dirty(); }
                    if ui.add(egui::DragValue::new(&mut self.config.overlay_font_size).range(12..=96).prefix("Size: ")).changed() { self.mark_config_dirty(); }
                });
                ui.add_space(8.0);
                ui.label(egui::RichText::new("IMAGE / LOGO PNG OVERLAY (OPTIONAL)").small().color(STONE));
                if ui.add(egui::TextEdit::singleline(&mut self.config.overlay_image_path).hint_text("C:\\path\\to\\logo.png").desired_width(300.0)).changed() {
                    self.mark_config_dirty();
                }
                let img_trimmed = self.config.overlay_image_path.trim();
                if !img_trimmed.is_empty() {
                    let p = std::path::Path::new(img_trimmed);
                    let ext_ok = p
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp"));
                    if !p.is_file() {
                        ui.label(egui::RichText::new("[WARN] Image file not found -- overlay skipped").small().color(MARBLE));
                    } else if !ext_ok {
                        ui.label(egui::RichText::new("[WARN] Expected PNG, JPG, WEBP, or BMP image file").small().color(MARBLE));
                    }
                }
                ui.horizontal(|ui| {
                    if ui.add(egui::DragValue::new(&mut self.config.overlay_image_x).prefix("X: ")).changed() { self.mark_config_dirty(); }
                    if ui.add(egui::DragValue::new(&mut self.config.overlay_image_y).prefix("Y: ")).changed() { self.mark_config_dirty(); }
                });
                ui.add_space(10.0);
                ui.separator();
                ui.add_space(6.0);
                ui.label(egui::RichText::new("DUAL-CANVAS 9:16 VERTICAL RECORDING").small().color(STONE));
                if ui.checkbox(&mut self.config.vertical_canvas_enabled, "Also record center-cropped 9:16 vertical MKV (Shorts/Reels)").changed() {
                    self.config.save();
                }
                if self.config.vertical_canvas_enabled {
                    ui.horizontal(|ui| {
                        if ui.add(egui::DragValue::new(&mut self.config.vertical_width).range(360..=2160).prefix("W: ")).changed() {
                            self.config.vertical_width &= !1;
                            self.mark_config_dirty();
                        }
                        if ui.add(egui::DragValue::new(&mut self.config.vertical_height).range(640..=3840).prefix("H: ")).changed() {
                            self.config.vertical_height &= !1;
                            self.mark_config_dirty();
                        }
                    });
                    if self.config.vertical_width % 2 != 0 || self.config.vertical_height % 2 != 0 {
                        ui.label(egui::RichText::new("[WARN] Odd dimensions will be rounded down to even").small().color(MARBLE));
                    }
                }
            }
            SettingsTab::Layout => {
                ui.label(egui::RichText::new("Hold and drag any panel header directly into Left, Right, Bottom, Center, or outside the window.").small().color(STONE));
                ui.add_space(6.0);
                ui.label(egui::RichText::new("WORKSPACE PRESETS").small().color(STONE));
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    for preset in LayoutPreset::ALL {
                        if pill_button(ui, preset.label(), false).clicked() {
                            self.apply_layout_preset(preset);
                        }
                    }
                });
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    if pill_button(ui, "Save Custom Layout", false).clicked() {
                        self.save_custom_layout();
                    }
                    if self.config.saved_custom_layout.is_some()
                        && pill_button(ui, "Load Custom Layout", false).clicked()
                    {
                        self.load_custom_layout();
                    }
                    if pill_button(ui, "Pop All to OS Windows", false).clicked() {
                        self.pop_all_to_os_windows();
                    }
                    if pill_button(ui, "Dock All Back", false).clicked() {
                        self.dock_all_back();
                    }
                });
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label("UI scale:");
                    for (sc, lbl) in [(0.85_f32, "85%"), (1.0, "100%"), (1.15, "115%"), (1.25, "125%")] {
                        if pill_button(ui, lbl, (self.config.ui_scale - sc).abs() < 0.04).clicked() {
                            self.config.ui_scale = sc;
                            self.config.save();
                        }
                    }
                });
            }
            SettingsTab::Hotkeys => {
                for (k, d) in [
                    ("F9", "Toggle Low-RAM Game Mode"),
                    ("F8", "Start / Stop local recording (record-only)"),
                    ("Ctrl+Shift+F10", "PC Studio: Save Replay (while focused)"),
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
        }
    }

    fn render_presets_body(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new("One-click tuning profiles for streaming or master recording.").small().color(STONE));
        ui.add_space(6.0);
        let presets: [(&str, &str, u32, u32, u32, u32, RateControl, u32, LatencyTune, EncoderPreset, u32, ScaleFilter, RecordFormat, u32, bool, Option<&str>); 8] = [
            ("YouTube 1080p60 Zero-Copy (H.264)", "1080p60 · CBR 9M · vsrc_amf -> h264_amf · ~8% CPU · 256k AAC · leaves RTX free", 0, 0, 60, 9000, RateControl::Cbr, 20, LatencyTune::UltraLow, EncoderPreset::Fast, 0, ScaleFilter::Bilinear, RecordFormat::Mkv, 256, true, Some("h264_amf")),
            ("YouTube 1080p60 Zero-Copy (AV1 RDNA3)", "1080p60 · CBR 9M · vsrc_amf -> av1_amf · ~40% sharper · Enhanced RTMP · 256k AAC", 0, 0, 60, 9000, RateControl::Cbr, 20, LatencyTune::UltraLow, EncoderPreset::Balanced, 0, ScaleFilter::Bilinear, RecordFormat::Mkv, 256, true, Some("av1_amf")),
            ("1080p120 High-FPS Zero-Copy (AMD)", "1080p120 · CBR 18M · vsrc_amf -> h264_amf · max FPS · 320k AAC", 0, 0, 120, 18000, RateControl::Cbr, 20, LatencyTune::UltraLow, EncoderPreset::Fast, 0, ScaleFilter::Bilinear, RecordFormat::Mkv, 320, true, Some("h264_amf")),
            ("Competitive Low-Latency", "1080p60 · CBR 8M · P3 · Ultra-Low · 0 B-frames · DXGI · 256k AAC", 1920, 1080, 60, 8000, RateControl::Cbr, 20, LatencyTune::UltraLow, EncoderPreset::Fast, 0, ScaleFilter::Bilinear, RecordFormat::Mkv, 256, true, None),
            ("1440p60 Crisp Stream", "1440p60 · VBR 24M · P6 · Balanced · Lanczos · DXGI · 256k AAC", 2560, 1440, 60, 24000, RateControl::Vbr, 18, LatencyTune::Balanced, EncoderPreset::Quality, 2, ScaleFilter::Lanczos, RecordFormat::Mkv, 256, true, None),
            ("Max Quality Master (No Limit)", "Native · 60f · CQP 16 · P7 Max · MKV · 320k · DXGI", 0, 0, 60, 80000, RateControl::Cqp, 16, LatencyTune::MaxQuality, EncoderPreset::MaxQuality, 2, ScaleFilter::Lanczos, RecordFormat::Mkv, 320, true, None),
            ("YouTube 1080p60 Standard (NVENC)", "1080p60 · CBR 9M · P4 · Ultra-Low · 0 B-frames · 2s GOP · 256k AAC", 1920, 1080, 60, 9000, RateControl::Cbr, 20, LatencyTune::UltraLow, EncoderPreset::Balanced, 0, ScaleFilter::Bilinear, RecordFormat::Mp4, 256, true, Some("h264_nvenc")),
            ("Kick / Twitch 1080p60", "1080p60 · CBR 7.5M · P4 · Ultra-Low · 0 B-frames · 2s GOP · 192k AAC", 1920, 1080, 60, 7500, RateControl::Cbr, 20, LatencyTune::UltraLow, EncoderPreset::Balanced, 0, ScaleFilter::Bilinear, RecordFormat::Mp4, 192, true, None),
        ];
        for (name, desc, w, h, fps, br, rc, qp, tune, preset, bf, sf, rf, ab, dxgi, enc_opt) in presets {
            egui::Frame::none()
                .fill(BASALT)
                .stroke(egui::Stroke::new(1.0, HAIRLINE))
                .rounding(5.0)
                .inner_margin(8.0)
                .show(ui, |ui| {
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
                                if let Some(enc_name) = enc_opt {
                                    if self.probe.encoders.iter().any(|e| e.id == enc_name) {
                                        self.config.encoder_id = enc_name.to_string();
                                        self.config.source_kind = CaptureSourceKind::Display;
                                    }
                                }
                                if self.probe.has_ddagrab || self.probe.has_vsrc_amf {
                                    self.config.prefer_dxgi = dxgi;
                                }
                                self.config.save();
                                self.sync_preview_target();
                                self.status_message = format!("Applied preset: {name}");
                            }
                        });
                    });
                });
            ui.add_space(4.0);
        }
        ui.add_space(4.0);
        if pill_button(ui, "Record 3s Quality Test", false).clicked() {
            self.start_test_recording_3s();
        }
    }

    fn render_console_body(&mut self, ui: &mut egui::Ui) {
        let entries = self.engine.recent_logs();
        ui.horizontal_wrapped(|ui| {
            for (f, lbl) in [
                (ConsoleFilter::All, "All"),
                (ConsoleFilter::Warn, "Warn"),
                (ConsoleFilter::Error, "Error"),
                (ConsoleFilter::Ffmpeg, "FFmpeg"),
                (ConsoleFilter::App, "App"),
            ] {
                if pill_button(ui, lbl, self.console_filter == f).clicked() {
                    self.console_filter = f;
                }
            }
            ui.add(
                egui::TextEdit::singleline(&mut self.console_search)
                    .hint_text("Filter text...")
                    .desired_width(120.0),
            );
            ui.checkbox(&mut self.console_auto_scroll, "Auto-scroll");
        });
        let q = self.console_search.trim().to_lowercase();
        let filtered: Vec<_> = entries
            .iter()
            .filter(|e| match self.console_filter {
                ConsoleFilter::All => true,
                ConsoleFilter::Warn => matches!(e.level, LogLevel::Warn | LogLevel::Error),
                ConsoleFilter::Error => e.level == LogLevel::Error,
                ConsoleFilter::Ffmpeg => e.source == LogSource::Ffmpeg,
                ConsoleFilter::App => e.source == LogSource::App,
            })
            .filter(|e| q.is_empty() || e.text.to_lowercase().contains(&q))
            .collect();
        ui.horizontal_wrapped(|ui| {
            if pill_button(ui, "Copy Filtered", false).clicked() {
                let text = filtered
                    .iter()
                    .map(|e| e.formatted())
                    .collect::<Vec<_>>()
                    .join("\n");
                ui.ctx().copy_text(text);
            }
            if pill_button(ui, "Copy All", false).clicked() {
                let text = entries
                    .iter()
                    .map(|e| e.formatted())
                    .collect::<Vec<_>>()
                    .join("\n");
                ui.ctx().copy_text(text);
            }
            if pill_button(ui, "Open Log File", false).clicked() {
                let p = PcStreamEngine::log_file_path();
                if p.exists() {
                    #[cfg(windows)]
                    let _ = std::process::Command::new("notepad").arg(&p).spawn();
                } else {
                    self.status_message = "Log file not created yet".to_string();
                }
            }
            if pill_button(ui, "Clear View", false).clicked() {
                self.engine.clear_logs();
            }
            ui.label(
                egui::RichText::new(format!(
                    "{}/{} entries | keys redacted | {}",
                    filtered.len(),
                    entries.len(),
                    PcStreamEngine::log_file_path().file_name().unwrap_or_default().to_string_lossy()
                ))
                .small()
                .color(STONE),
            );
        });
        ui.separator();
        ui.style_mut().override_text_style = Some(egui::TextStyle::Monospace);
        if filtered.is_empty() {
            ui.label(
                egui::RichText::new("No matching log entries. App events and FFmpeg output appear here with timestamps.")
                    .color(STONE),
            );
        } else {
            let scroll = egui::ScrollArea::vertical()
                .id_salt("livora_console_inner")
                .stick_to_bottom(self.console_auto_scroll);
            scroll.show(ui, |ui| {
                for e in filtered {
                    let col = match e.level {
                        LogLevel::Error | LogLevel::Warn => MARBLE,
                        LogLevel::Info => egui::Color32::from_rgb(208, 204, 196),
                        LogLevel::Ffmpeg => STONE,
                    };
                    ui.label(egui::RichText::new(e.formatted()).size(10.8).color(col));
                }
            });
        }
    }

    fn render_health_body(&mut self, ui: &mut egui::Ui, stats: &PcStreamStats) {
        let mismatch = self.is_source_mismatched(stats);
        let audio_warn = self.audio_capture.as_ref().is_some_and(|c| {
            c.is_call_mode_output() || c.desktop_error.is_some() || c.mic_error.is_some()
        });
        let audio_io_events = (self.config.desktop_audio_enabled
            && (self.audio_controls.desktop_overruns() > 0 || self.audio_controls.desktop_underruns() > 0))
            || (self.config.mic_audio_enabled
                && (self.audio_controls.mic_overruns() > 0 || self.audio_controls.mic_underruns() > 0));
        let (verdict, detail) = if !stats.is_running {
            if self
                .audio_capture
                .as_ref()
                .and_then(|c| c.mic_error.as_deref())
                .is_some_and(|e| e.contains("0x80070005"))
            {
                (
                    "MIC BLOCKED",
                    "Windows Privacy is blocking microphone access (0x80070005).".to_string(),
                )
            } else {
                ("IDLE", "Start Go Live or Record to inspect live telemetry.".to_string())
            }
        } else if !stats.pipe_error.is_empty() {
            ("PIPE LOST", stats.pipe_error.clone())
        } else if stats.live_switch_available && !stats.video_pipe_alive && stats.uptime_secs > 2 {
            ("VIDEO PIPE LOST", "Capture pipe stopped feeding FFmpeg -- click Stop & Go Live.".to_string())
        } else if (self.config.desktop_audio_enabled || self.config.mic_audio_enabled)
            && !stats.audio_pipe_alive
            && stats.uptime_secs > 2
        {
            ("AUDIO PIPE LOST", "Audio pipe stopped feeding FFmpeg -- click Stop & Go Live.".to_string())
        } else if !stats.last_error.is_empty() {
            ("PIPELINE ERROR", stats.last_error.clone())
        } else if !stats.window_alive {
            ("WINDOW CLOSED", "Streaming OLED fallback slate -- pick another window or Apply Live.".to_string())
        } else if mismatch {
            ("SOURCE MISMATCH", "Preview selection differs from active broadcast source.".to_string())
        } else if self.reconnect_attempt > 0 {
            ("RECOVERING", format!("Reconnect attempt {}/5 -- waiting for 10s steady output.", self.reconnect_attempt))
        } else if stats.last_progress_age_secs > 3.5 && stats.uptime_secs > 4 {
            ("SOURCE STALLED", format!("No encoder progress update for {:.1}s", stats.last_progress_age_secs))
        } else if stats.source_fallback_active {
            ("FALLBACK SLATE", "Captured window is minimized or temporarily unavailable.".to_string())
        } else if stats.dropped_frames > 0 && stats.frame_count > 0 && (stats.dropped_frames as f32 / stats.frame_count as f32) > 0.02 {
            ("DROPPING FRAMES", format!("{} dropped / {} encoded frames", stats.dropped_frames, stats.frame_count))
        } else if stats.speed_x > 0.0 && stats.speed_x < 0.95 && stats.uptime_secs > 3 {
            ("BOTTLENECKED", format!("Encode speed {:.2}x (needs >= 1.00x for real-time)", stats.speed_x))
        } else if audio_warn || stats.audio_dropped_chunks > 0 || audio_io_events {
            ("AUDIO RISK", "Check device warnings or audio overruns/underruns below.".to_string())
        } else {
            ("HEALTHY", "Encoder and capture pacing look real-time.".to_string())
        };

        egui::Frame::none()
            .fill(BASALT)
            .stroke(egui::Stroke::new(1.0, STRONG_LINE))
            .rounding(5.0)
            .inner_margin(10.0)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(verdict).strong().size(13.5).color(MARBLE));
                    ui.label(egui::RichText::new(format!("· {detail}")).small().color(STONE));
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if mismatch && pill_button(ui, "Apply Live", true).clicked() {
                        self.pending_apply_live = true;
                    }
                    let mic_denied = self
                        .audio_capture
                        .as_ref()
                        .and_then(|c| c.mic_error.as_deref())
                        .is_some_and(|e| e.contains("0x80070005"));
                    if mic_denied && pill_button(ui, "Open Mic Privacy", true).clicked() {
                        #[cfg(windows)]
                        let _ = std::process::Command::new("explorer")
                            .arg("ms-settings:privacy-microphone")
                            .spawn();
                    }
                    if pill_button(ui, "Open Console", false).clicked() {
                        self.show_panel(PanelId::Console);
                    }
                    if self.config.replay_buffer_enabled {
                        let replay_ready = self.engine.active_replay_dir().is_some()
                            || (!stats.is_running && self.replay_segments_dir().is_dir());
                        let r = ui
                            .add_enabled_ui(replay_ready, |ui| pill_button(ui, "Save Replay", false))
                            .inner;
                        if r.clicked() {
                            self.save_pc_replay_clip();
                        }
                        if !replay_ready {
                            r.on_disabled_hover_text("Replay buffer inactive for this session");
                        }
                    }
                });
            });
        ui.add_space(8.0);

        ui.style_mut().override_text_style = Some(egui::TextStyle::Monospace);
        ui.label(egui::RichText::new("CAPTURE & SOURCE").small().color(STONE));
        ui.label(format!("BROADCAST : {}", if stats.is_running { stats.active_source_label.as_str() } else { "Idle" }));
        ui.label(format!("BACKEND   : {}", if stats.is_running { stats.capture_backend.as_str() } else { "Idle" }));
        ui.label(format!("CAP FPS   : {:.1} | WIN ALIVE: {} | SLATE: {}", stats.capture_fps, if stats.window_alive { "yes" } else { "NO" }, if stats.source_fallback_active { "ACTIVE" } else { "off" }));
        ui.label(format!("LIVE SW   : {}", if stats.live_switch_available { "0ms ready" } else { "requires Apply Live" }));

        ui.add_space(6.0);
        ui.separator();
        ui.label(egui::RichText::new("ENCODER & INGEST").small().color(STONE));
        let pid_s = stats.ffmpeg_pid.map(|p| p.to_string()).unwrap_or_else(|| "-".into());
        ui.label(format!("PID / ENC : {} | {} ({})", pid_s, stats.encoder_id, stats.rate_control_label));
        ui.label(format!("FPS / SPD : {:.1} / {}f | {:.2}x | q={:.1}", stats.fps, stats.target_fps, stats.speed_x, stats.quantizer));
        ui.label(format!("BITRATE   : {:.0} kbps | SIZE: {:.1} MB", stats.bitrate_kbps, stats.total_size_mb));
        ui.label(format!("FRAMES    : {} | DROP: {} | DUP: {}", stats.frame_count, stats.dropped_frames, stats.dup_frames));
        ui.label(format!("TIME / UP : {} | {}s | RECONN: {}/5", if stats.out_time.is_empty() { "-" } else { stats.out_time.as_str() }, stats.uptime_secs, self.reconnect_attempt));
        ui.label(format!("ENDPOINT  : {}", if stats.endpoint_redacted.is_empty() { "-" } else { stats.endpoint_redacted.as_str() }));
        if let Some(warn_txt) = self.ingest_warning() {
            ui.label(egui::RichText::new(format!("[WARN] {warn_txt}")).color(MARBLE));
        }
        if !stats.last_error.is_empty() {
            ui.label(egui::RichText::new(format!("LAST ERR  : {}", stats.last_error)).color(MARBLE));
        }

        ui.add_space(6.0);
        ui.separator();
        ui.label(egui::RichText::new("AUDIO PIPELINE").small().color(STONE));
        if let Some(ref cap) = self.audio_capture {
            if self.config.desktop_audio_enabled {
                let d_db = 20.0 * self.smooth_desktop_peak.max(0.0001).log10();
                ui.label(format!("DESK      : {} ({})", cap.desktop_device_label, cap.desktop_format_label));
                ui.label(format!("DESK LVL  : {:.1} dB | OVR: {} | UND: {}", d_db, self.audio_controls.desktop_overruns(), self.audio_controls.desktop_underruns()));
            } else {
                ui.label("DESK      : OFF");
            }
            if self.config.mic_audio_enabled {
                let m_db = 20.0 * self.smooth_mic_peak.max(0.0001).log10();
                ui.label(format!("MIC       : {} ({})", cap.mic_device_label, cap.mic_format_label));
                ui.label(format!("MIC LVL   : {:.1} dB | OVR: {} | UND: {} | HPF: {}", m_db, self.audio_controls.mic_overruns(), self.audio_controls.mic_underruns(), if self.config.mic_high_pass { "80Hz" } else { "off" }));
            } else {
                ui.label("MIC       : OFF");
            }
            if cap.is_call_mode_output() {
                ui.label(egui::RichText::new("[WARN] Bluetooth Hands-Free output active").color(MARBLE));
            }
            if let Some(ref e) = cap.desktop_error {
                ui.label(egui::RichText::new(format!("[WARN] DESK: {e}")).color(MARBLE));
            }
            if let Some(ref e) = cap.mic_error {
                ui.label(egui::RichText::new(format!("[WARN] MIC: {e}")).color(MARBLE));
            }
        }
        ui.label(format!("AUD PIPE  : queue {}/32 | dropped chunks: {}", stats.audio_queue_len, stats.audio_dropped_chunks));

        ui.add_space(6.0);
        ui.separator();
        ui.label(egui::RichText::new("SYSTEM & ROLLING 60S GRAPHS").small().color(STONE));
        ui.label(format!("CPU / RAM : {:.0}% | {:.1} MB ({}/{} MB sys)", self.metrics.cpu_percent, self.metrics.process_ram_mb, self.metrics.ram_used_mb, self.metrics.ram_total_mb));
        ui.add_space(4.0);
        draw_sparkline(ui, "FPS", &self.fps_history, self.config.fps as f32);
        draw_sparkline(ui, "Mbps", &self.bitrate_history, (self.config.bitrate_kbps as f32 / 1000.0).max(10.0));
        draw_sparkline(ui, "Speed x", &self.speed_history, 1.5);
        draw_sparkline(ui, "CPU %", &self.cpu_history, 100.0);
        draw_sparkline(ui, "RAM MB", &self.ram_history, 512.0);
    }

    fn render_scene_manager_body(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.new_scene_name).hint_text("New scene name").desired_width(140.0));
            if pill_button(ui, "Screen", self.new_scene_kind == CaptureSourceKind::Display).clicked() {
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
        let mut select_scene: Option<String> = None;
        let mut scene_changed = false;
        let mut active_audio_sync: Option<(bool, bool)> = None;
        for (idx, sc) in self.config.scenes.iter_mut().enumerate() {
            let active = self.config.active_scene == sc.name;
            ui.horizontal_wrapped(|ui| {
                let kind = if sc.source_kind == CaptureSourceKind::Display {
                    "Screen"
                } else {
                    "Window"
                };
                if pill_button(ui, &format!("{} ({kind})", sc.name), active).clicked() {
                    select_scene = Some(sc.name.clone());
                }
                if ui.checkbox(&mut sc.show_desktop_audio, "Desk").changed() {
                    scene_changed = true;
                    if active {
                        active_audio_sync = Some((sc.show_desktop_audio, sc.show_mic_audio));
                    }
                }
                if ui.checkbox(&mut sc.show_mic_audio, "Mic").changed() {
                    scene_changed = true;
                    if active {
                        active_audio_sync = Some((sc.show_desktop_audio, sc.show_mic_audio));
                    }
                }
                if ui
                    .checkbox(&mut sc.show_phone_source, "Phone (saved)")
                    .on_hover_text("Saved preference for future PC Phone PiP compositor; not yet applied live")
                    .changed()
                {
                    scene_changed = true;
                }
                if subtle_btn(ui, "Remove").clicked() {
                    remove_idx = Some(idx);
                }
            });
        }
        if let Some((desk, mic)) = active_audio_sync {
            let changed = self.config.desktop_audio_enabled != desk
                || self.config.mic_audio_enabled != mic;
            self.config.desktop_audio_enabled = desk;
            self.config.mic_audio_enabled = mic;
            if changed {
                self.restart_audio();
            }
        }
        if scene_changed {
            self.config.save();
        }
        if let Some(name) = select_scene {
            self.apply_scene(name);
        }
        if let Some(i) = remove_idx {
            if self.config.scenes.len() > 1 {
                let removed = self.config.scenes.remove(i);
                if self.config.active_scene == removed.name {
                    if let Some(first) = self.config.scenes.first() {
                        self.apply_scene(first.name.clone());
                    }
                }
                self.config.save();
            }
        }
    }

    fn render_stats_body(&mut self, ui: &mut egui::Ui, stats: &livora_capture::PcStreamStats) {
        if let Some(warn_txt) = self.ingest_warning() {
            ui.label(egui::RichText::new(format!("[WARN] {warn_txt}")).small().color(MARBLE));
            ui.add_space(4.0);
        }
        ui.style_mut().override_text_style = Some(egui::TextStyle::Monospace);
        ui.label(format!("STATE   : {}", stats.last_status));
        ui.label(format!("CAPTURE : {}", if stats.is_running { stats.capture_backend.as_str() } else { "Idle" }));
        ui.label(format!("SOURCE  : {}", if stats.is_running { stats.active_source_label.as_str() } else { "None" }));
        ui.label(format!("PREVIEW : {}x{} @ {}f", self.preview_dims.0, self.preview_dims.1, self.config.preview_fps));
        ui.label(format!("ENC     : {} ({})", self.effective_encoder_id(), self.config.encoder_preset.label()));
        ui.label(format!("FPS     : {:.1} / {} | SPD: {:.2}x | DROP: {}", stats.fps, self.config.fps, stats.speed_x, stats.dropped_frames));
        ui.label(format!("BITRATE : {:.0} kbps | RAM: {:.1} MB | CPU: {:.0}%", stats.bitrate_kbps, self.metrics.process_ram_mb, self.metrics.cpu_percent));
        if pill_button(ui, "Open Stream Health", false).clicked() {
            self.show_panel(PanelId::Health);
        }
        ui.add_space(6.0);
        draw_sparkline(ui, "FPS", &self.fps_history, self.config.fps as f32);
        draw_sparkline(ui, "Mbps", &self.bitrate_history, (self.config.bitrate_kbps as f32 / 1000.0).max(10.0));
        draw_sparkline(ui, "CPU %", &self.cpu_history, 100.0);
        draw_sparkline(ui, "RAM MB", &self.ram_history, 512.0);
        ui.separator();
        ui.label(format!("PROBED  : {} encoders", self.probe.encoders.len()));
        for e in &self.probe.encoders {
            ui.label(format!("  {} [{}]", e.id, if e.is_hardware { "HW" } else { "SW" }));
        }
    }

    fn render_about_body(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new("LIVORA").size(16.0).strong().color(MARBLE));
        ui.label(egui::RichText::new("Free, ad-free, watermark-free PC Game Studio & USB Capture Card.").color(STONE));
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new(format!("Version: {CURRENT_WINDOWS_VERSION} (build {CURRENT_WINDOWS_BUILD})"))
                .small()
                .color(MARBLE),
        );
        let upd_snap = self.update_state.lock().clone();
        ui.horizontal_wrapped(|ui| {
            match upd_snap {
                UpdateCheckState::Idle => {
                    if subtle_btn(ui, "Check for Updates").clicked() {
                        self.trigger_update_check();
                    }
                }
                UpdateCheckState::Checking => {
                    ui.label(egui::RichText::new("Checking updates...").small().color(STONE));
                }
                UpdateCheckState::UpToDate { checked_version } => {
                    ui.label(egui::RichText::new(format!("Up to date ({checked_version})")).small().color(STONE));
                    if subtle_btn(ui, "Recheck").clicked() {
                        self.trigger_update_check();
                    }
                }
                UpdateCheckState::Available { version, commit, url, .. } => {
                    ui.label(egui::RichText::new(format!("Update available: {version} ({commit})")).small().color(MARBLE));
                    if pill_button(ui, "Download Update", true).clicked() {
                        #[cfg(windows)]
                        let _ = std::process::Command::new("explorer").arg(url).spawn();
                    }
                }
                UpdateCheckState::Failed(err) => {
                    ui.label(egui::RichText::new(err).small().color(STONE));
                    if subtle_btn(ui, "Retry").clicked() {
                        self.trigger_update_check();
                    }
                }
            }
        });
        ui.add_space(8.0);
        ui.label(egui::RichText::new(format!("Config : {}", StudioConfig::config_path().display())).small().color(STONE));
        ui.label(egui::RichText::new(format!("Videos : {}", self.active_recordings_dir().display())).small().color(STONE));
        ui.label(egui::RichText::new(format!("FFmpeg : {}", if self.probe.ffmpeg_ready { "Detected" } else { "Missing" })).small().color(STONE));
        ui.label(egui::RichText::new(format!("DXGI   : {}", if self.probe.has_ddagrab { "ddagrab ready" } else { "GDI fallback" })).small().color(STONE));
        ui.add_space(10.0);
        ui.separator();
        ui.add_space(6.0);
        ui.label(egui::RichText::new("Headless Engine (v0.2.0)").size(13.5).strong().color(MARBLE));
        let eng = self.engine_snap.lock().clone();
        if eng.connected {
            let st_txt = match &eng.state {
                Some(s) if s.streaming => format!("Live (PID {})", s.ffmpeg_pid.unwrap_or(0)),
                Some(s) if s.recording => format!("Recording (PID {})", s.ffmpeg_pid.unwrap_or(0)),
                _ => "Idle / Connected".to_string(),
            };
            let hp_txt = match &eng.health {
                Some(h) => format!("RAM {:.1} MB | FPS {:.1} | Drop {}", h.process_ram_mb, h.output_fps, h.drop_frames),
                None => "Sampling telemetry...".to_string(),
            };
            ui.label(egui::RichText::new(format!("{st_txt} | {hp_txt}")).small().color(MARBLE));
            ui.label(egui::RichText::new(format!("Deck token: {} ({})", eng.token_hint, eng.last_message)).small().color(STONE));
            ui.horizontal_wrapped(|ui| {
                if pill_button(ui, "Go Live via Engine", true).clicked() {
                    self.send_engine_cmd_async(livora_ipc::EngineCommand::StartStream);
                }
                if subtle_btn(ui, "Record").clicked() {
                    self.send_engine_cmd_async(livora_ipc::EngineCommand::StartRecord);
                }
                if subtle_btn(ui, "Save Replay").clicked() {
                    self.send_engine_cmd_async(livora_ipc::EngineCommand::SaveReplay);
                }
                if subtle_btn(ui, "Stop").clicked() {
                    self.send_engine_cmd_async(livora_ipc::EngineCommand::StopStream);
                }
                if subtle_btn(ui, "Shutdown Engine").clicked() {
                    self.send_engine_cmd_async(livora_ipc::EngineCommand::Shutdown);
                }
            });
        } else {
            ui.label(egui::RichText::new(format!("Status: offline ({})", eng.last_message)).small().color(STONE));
            ui.checkbox(&mut self.engine_lan_mode, "Allow LAN Touch Deck (0.0.0.0:19874, token-protected)");
            ui.horizontal_wrapped(|ui| {
                if pill_button(ui, "Launch Headless Engine", true).clicked() {
                    match spawn_engine_exe(self.engine_lan_mode) {
                        Ok(()) => {
                            self.status_message = "Launched livora-engine".to_string();
                            self.last_engine_poll = Instant::now() - Duration::from_secs(10);
                        }
                        Err(e) => self.status_message = e,
                    }
                }
                if subtle_btn(ui, "Check Token Path").clicked() {
                    let mut p = StudioConfig::config_path();
                    p.set_file_name("engine.token");
                    self.status_message = format!("Token file: {}", p.display());
                }
            });
        }
        ui.add_space(10.0);
        ui.separator();
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if subtle_btn(ui, "Open livora.atlasresearchlabs.online").clicked() {
                #[cfg(windows)]
                let _ = std::process::Command::new("explorer")
                    .arg("https://livora.atlasresearchlabs.online/")
                    .spawn();
            }
            if subtle_btn(ui, "Support Livora").clicked() {
                #[cfg(windows)]
                let _ = std::process::Command::new("explorer")
                    .arg("https://livora.atlasresearchlabs.online/#support")
                    .spawn();
            }
            if subtle_btn(ui, "Ko-fi").clicked() {
                #[cfg(windows)]
                let _ = std::process::Command::new("explorer")
                    .arg("https://ko-fi.com/sirendev")
                    .spawn();
            }
            if subtle_btn(ui, "GitHub Sponsors").clicked() {
                #[cfg(windows)]
                let _ = std::process::Command::new("explorer")
                    .arg("https://github.com/sponsors/madebyvictor")
                    .spawn();
            }
        });
        ui.label(
            egui::RichText::new("Optional support (UPI: atlasresearchlabs@slc) helps fund hosting & testing.")
                .small()
                .color(STONE),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn compute_live_drop_target(
    full: egui::Rect,
    pop_pill: egui::Rect,
    screen: egui::Rect,
    pointer: Option<egui::Pos2>,
    left_rect: Option<egui::Rect>,
    left_ids: &[PanelId],
    right_rect: Option<egui::Rect>,
    right_ids: &[PanelId],
    bottom_rect: Option<egui::Rect>,
    bottom_ids: &[PanelId],
    center_rect: Option<egui::Rect>,
    center_ids: &[PanelId],
) -> Option<DropTarget> {
    let pt = pointer?;
    if pop_pill.expand(12.0).contains(pt) || !screen.shrink(3.0).contains(pt) {
        return Some(DropTarget::OsWindow);
    }

    // Direct insertion slot inside existing zones (causes neighbors to slide apart!)
    if let Some(br) = bottom_rect {
        if br.contains(pt) {
            let frac = ((pt.x - br.left()) / br.width().max(1.0)).clamp(0.0, 1.0);
            let idx = (frac * (bottom_ids.len() as f32 + 0.001)).round() as usize;
            return Some(DropTarget::Insert {
                zone: PanelPlacement::Bottom,
                index: idx.min(bottom_ids.len()),
            });
        }
    }
    if let Some(lr) = left_rect {
        if lr.contains(pt) {
            let frac = ((pt.y - lr.top()) / lr.height().max(1.0)).clamp(0.0, 1.0);
            let idx = (frac * (left_ids.len() as f32 + 0.001)).round() as usize;
            return Some(DropTarget::Insert {
                zone: PanelPlacement::Left,
                index: idx.min(left_ids.len()),
            });
        }
    }
    if let Some(rr) = right_rect {
        if rr.contains(pt) {
            let frac = ((pt.y - rr.top()) / rr.height().max(1.0)).clamp(0.0, 1.0);
            let idx = (frac * (right_ids.len() as f32 + 0.001)).round() as usize;
            return Some(DropTarget::Insert {
                zone: PanelPlacement::Right,
                index: idx.min(right_ids.len()),
            });
        }
    }

    // Outer empty zone creation edges
    if left_rect.is_none() && pt.x < full.left() + 86.0 {
        return Some(DropTarget::Insert { zone: PanelPlacement::Left, index: 0 });
    }
    if right_rect.is_none() && pt.x > full.right() - 86.0 {
        return Some(DropTarget::Insert { zone: PanelPlacement::Right, index: 0 });
    }
    if bottom_rect.is_none() && pt.y > full.bottom() - 86.0 {
        return Some(DropTarget::Insert { zone: PanelPlacement::Bottom, index: 0 });
    }

    // Center tab drop
    if center_rect.is_some_and(|cr| cr.contains(pt)) || center_rect.is_none() {
        return Some(DropTarget::CenterTab { index: center_ids.len() });
    }
    None
}

fn push_hist(buf: &mut VecDeque<f32>, val: f32) {
    if buf.len() >= 60 {
        buf.pop_front();
    }
    buf.push_back(val);
}

fn draw_sparkline(ui: &mut egui::Ui, label: &str, data: &VecDeque<f32>, scale_max: f32) {
    let latest = data.back().copied().unwrap_or(0.0);
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(format!("{label:<7} {latest:>6.1}")).monospace().size(10.5).color(STONE));
        let (rect, _) = ui.allocate_exact_size(egui::vec2((ui.available_width() - 4.0).max(80.0), 22.0), egui::Sense::hover());
        ui.painter().rect_filled(rect, 3.0, BASALT);
        ui.painter().rect_stroke(rect, 3.0, egui::Stroke::new(1.0_f32, HAIRLINE));
        if data.len() >= 2 {
            let max_v = data.iter().copied().fold(scale_max.max(1.0), f32::max);
            let step_x = rect.width() / (data.len() - 1) as f32;
            let pts: Vec<egui::Pos2> = data
                .iter()
                .enumerate()
                .map(|(i, &v)| {
                    let y = rect.bottom() - 2.0 - ((v / max_v).clamp(0.0, 1.0) * (rect.height() - 4.0));
                    egui::pos2(rect.left() + i as f32 * step_x, y)
                })
                .collect();
            ui.painter().add(egui::Shape::line(pts, egui::Stroke::new(1.2_f32, MARBLE)));
        }
    });
}

fn draw_h_splitter(ui: &egui::Ui, x0: f32, x1: f32, y: f32, hot: bool) {
    ui.painter().line_segment(
        [egui::pos2(x0, y), egui::pos2(x1, y)],
        egui::Stroke::new(1.0, if hot { MARBLE } else { HAIRLINE }),
    );
    ui.painter().rect_filled(
        egui::Rect::from_center_size(egui::pos2((x0 + x1) * 0.5, y), egui::vec2(44.0, 2.5)),
        1.5,
        if hot { MARBLE } else { STRONG_LINE },
    );
}

fn draw_v_splitter(ui: &egui::Ui, x: f32, y0: f32, y1: f32, hot: bool) {
    ui.painter().line_segment(
        [egui::pos2(x, y0), egui::pos2(x, y1)],
        egui::Stroke::new(1.0, if hot { MARBLE } else { HAIRLINE }),
    );
    ui.painter().rect_filled(
        egui::Rect::from_center_size(egui::pos2(x, (y0 + y1) * 0.5), egui::vec2(2.5, 44.0)),
        1.5,
        if hot { MARBLE } else { STRONG_LINE },
    );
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
