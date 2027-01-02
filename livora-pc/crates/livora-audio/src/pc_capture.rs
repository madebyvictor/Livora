//! Real Windows WASAPI Loopback (Desktop/Game audio) + Microphone Input capture
//! with live Noise Gate, independent Gain/Mute, Soft Limiter, and peak meters.
//!
//! Outputs clean 48 kHz stereo PCM-16LE chunks to a callback (e.g. `PcStreamEngine`).

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Sample, SampleFormat, Stream, StreamConfig};
use parking_lot::Mutex;
use ringbuf::traits::{Consumer, Observer, Producer, Split};
use ringbuf::HeapRb;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tracing::{info, warn};

#[cfg(windows)]
#[link(name = "winmm")]
extern "system" {
    fn timeBeginPeriod(u_period: u32) -> u32;
    fn timeEndPeriod(u_period: u32) -> u32;
}

#[cfg(windows)]
struct TimerPeriodGuard;
#[cfg(windows)]
impl TimerPeriodGuard {
    fn new() -> Self {
        unsafe { timeBeginPeriod(1); }
        Self
    }
}
#[cfg(windows)]
impl Drop for TimerPeriodGuard {
    fn drop(&mut self) {
        unsafe { timeEndPeriod(1); }
    }
}

const MIX_SR: u32 = 48_000;
const MIX_CH: usize = 2;
const CHUNK_FRAMES: usize = 960; // 20 ms @ 48 kHz
const RB_SAMPLES: usize = MIX_SR as usize * MIX_CH; // 1s ceiling

pub type PcmSinkCallback = Arc<dyn Fn(&[u8]) + Send + Sync>;

pub struct PcAudioControls {
    desktop_gain_bits: AtomicU32,
    mic_gain_bits: AtomicU32,
    desktop_muted: AtomicBool,
    mic_muted: AtomicBool,
    noise_gate_db_bits: AtomicU32,
    desktop_peak_bits: AtomicU32,
    mic_peak_bits: AtomicU32,
    gate_open: AtomicBool,
    desktop_overruns: AtomicU64,
    mic_overruns: AtomicU64,
    desktop_underruns: AtomicU64,
    mic_underruns: AtomicU64,
}

impl Default for PcAudioControls {
    fn default() -> Self {
        Self {
            desktop_gain_bits: AtomicU32::new(1.0f32.to_bits()),
            mic_gain_bits: AtomicU32::new(1.0f32.to_bits()),
            desktop_muted: AtomicBool::new(false),
            mic_muted: AtomicBool::new(false),
            noise_gate_db_bits: AtomicU32::new((-48.0f32).to_bits()),
            desktop_peak_bits: AtomicU32::new(0.0f32.to_bits()),
            mic_peak_bits: AtomicU32::new(0.0f32.to_bits()),
            gate_open: AtomicBool::new(true),
            desktop_overruns: AtomicU64::new(0),
            mic_overruns: AtomicU64::new(0),
            desktop_underruns: AtomicU64::new(0),
            mic_underruns: AtomicU64::new(0),
        }
    }
}

impl PcAudioControls {
    pub fn set_desktop_gain(&self, g: f32) {
        let safe = if g.is_finite() { g.clamp(0.0, 2.0) } else { 1.0 };
        self.desktop_gain_bits.store(safe.to_bits(), Ordering::Relaxed);
    }
    pub fn desktop_gain(&self) -> f32 {
        f32::from_bits(self.desktop_gain_bits.load(Ordering::Relaxed))
    }
    pub fn set_mic_gain(&self, g: f32) {
        let safe = if g.is_finite() { g.clamp(0.0, 2.0) } else { 1.0 };
        self.mic_gain_bits.store(safe.to_bits(), Ordering::Relaxed);
    }
    pub fn mic_gain(&self) -> f32 {
        f32::from_bits(self.mic_gain_bits.load(Ordering::Relaxed))
    }
    pub fn set_desktop_muted(&self, m: bool) {
        self.desktop_muted.store(m, Ordering::Relaxed);
    }
    pub fn desktop_muted(&self) -> bool {
        self.desktop_muted.load(Ordering::Relaxed)
    }
    pub fn set_mic_muted(&self, m: bool) {
        self.mic_muted.store(m, Ordering::Relaxed);
    }
    pub fn mic_muted(&self) -> bool {
        self.mic_muted.load(Ordering::Relaxed)
    }
    pub fn set_noise_gate_db(&self, db: f32) {
        self.noise_gate_db_bits.store(db.clamp(-80.0, -10.0).to_bits(), Ordering::Relaxed);
    }
    pub fn noise_gate_db(&self) -> f32 {
        f32::from_bits(self.noise_gate_db_bits.load(Ordering::Relaxed))
    }
    pub fn desktop_peak(&self) -> f32 {
        f32::from_bits(self.desktop_peak_bits.load(Ordering::Relaxed))
    }
    pub fn mic_peak(&self) -> f32 {
        f32::from_bits(self.mic_peak_bits.load(Ordering::Relaxed))
    }
    pub fn is_gate_open(&self) -> bool {
        self.gate_open.load(Ordering::Relaxed)
    }
    pub fn desktop_overruns(&self) -> u64 {
        self.desktop_overruns.load(Ordering::Relaxed)
    }
    pub fn mic_overruns(&self) -> u64 {
        self.mic_overruns.load(Ordering::Relaxed)
    }
    pub fn desktop_underruns(&self) -> u64 {
        self.desktop_underruns.load(Ordering::Relaxed)
    }
    pub fn mic_underruns(&self) -> u64 {
        self.mic_underruns.load(Ordering::Relaxed)
    }
    pub fn reset_counters(&self) {
        self.desktop_overruns.store(0, Ordering::Relaxed);
        self.mic_overruns.store(0, Ordering::Relaxed);
        self.desktop_underruns.store(0, Ordering::Relaxed);
        self.mic_underruns.store(0, Ordering::Relaxed);
    }
}

pub fn list_output_devices() -> Vec<String> {
    let host = cpal::default_host();
    host.output_devices()
        .map(|it| it.filter_map(|d| d.name().ok()).collect())
        .unwrap_or_default()
}

pub fn list_input_devices() -> Vec<String> {
    let host = cpal::default_host();
    host.input_devices()
        .map(|it| it.filter_map(|d| d.name().ok()).collect())
        .unwrap_or_default()
}

pub fn default_output_device_name() -> String {
    let host = cpal::default_host();
    host.default_output_device()
        .and_then(|d| d.name().ok())
        .unwrap_or_default()
}

pub fn is_call_mode_label(label: &str) -> bool {
    let l = label.to_lowercase();
    l.contains("hands-free")
        || l.contains("hf audio")
        || l.contains("ag audio")
        || l.contains("hfp")
        || l.split(|c: char| !c.is_alphanumeric()).any(|tok| tok == "sco")
}

pub struct PcAudioCapture {
    controls: Arc<PcAudioControls>,
    _desktop_stream: Option<Stream>,
    _mic_stream: Option<Stream>,
    stop_flag: Arc<AtomicBool>,
    mixer_thread: Option<JoinHandle<()>>,
    sink: Arc<Mutex<Option<PcmSinkCallback>>>,
    pub desktop_device_label: String,
    pub mic_device_label: String,
    pub desktop_format_label: String,
    pub mic_format_label: String,
    pub desktop_error: Option<String>,
    pub mic_error: Option<String>,
    desktop_runtime_error: Arc<Mutex<Option<String>>>,
    mic_runtime_error: Arc<Mutex<Option<String>>>,
    needs_restart: Arc<AtomicBool>,
}

impl PcAudioCapture {
    pub fn is_call_mode_output(&self) -> bool {
        is_call_mode_label(&self.desktop_device_label)
    }

    pub fn needs_restart(&self) -> bool {
        self.needs_restart.load(Ordering::Acquire)
    }

    pub fn take_runtime_errors(&self) -> (Option<String>, Option<String>) {
        (
            self.desktop_runtime_error.lock().take(),
            self.mic_runtime_error.lock().take(),
        )
    }

    pub fn start(
        controls: Arc<PcAudioControls>,
        enable_desktop: bool,
        enable_mic: bool,
    ) -> Self {
        Self::start_with_devices(controls, enable_desktop, "", enable_mic, "", false)
    }

    pub fn start_with_devices(
        controls: Arc<PcAudioControls>,
        enable_desktop: bool,
        desktop_device_name: &str,
        enable_mic: bool,
        mic_device_name: &str,
        mic_high_pass: bool,
    ) -> Self {
        let host = cpal::default_host();
        let (desk_prod, mut desk_cons) = HeapRb::<f32>::new(RB_SAMPLES).split();
        let (mic_prod, mut mic_cons) = HeapRb::<f32>::new(RB_SAMPLES).split();

        let desk_prod = Arc::new(Mutex::new(desk_prod));
        let mic_prod = Arc::new(Mutex::new(mic_prod));

        let mut desktop_device_label = String::new();
        let mut mic_device_label = String::new();
        let mut desktop_format_label = String::new();
        let mut mic_format_label = String::new();
        let mut desktop_error = None;
        let mut mic_error = None;
        let desktop_runtime_error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let mic_runtime_error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let needs_restart = Arc::new(AtomicBool::new(false));

        // On Windows WASAPI, calling build_input_stream on an output device captures loopback audio.
        // Only resolve/validate output devices when desktop audio is enabled (prevents false errors).
        let desktop_stream = if enable_desktop {
            let chosen_out = if !desktop_device_name.trim().is_empty() {
                let wanted = desktop_device_name.trim();
                let exact = host.output_devices().ok().and_then(|mut it| {
                    it.find(|d| d.name().ok().as_deref() == Some(wanted))
                });
                if exact.is_some() {
                    exact
                } else {
                    desktop_error = Some(format!("Saved output '{wanted}' not found; using default"));
                    host.default_output_device()
                }
            } else {
                host.default_output_device()
            };
            match chosen_out {
                Some(dev) => {
                    desktop_device_label = dev.name().unwrap_or_else(|_| "Default Output".into());
                    match dev.default_output_config() {
                        Ok(supported) => {
                            let sr = supported.sample_rate().0;
                            let ch = supported.channels() as usize;
                            let fmt = supported.sample_format();
                            let cfg = StreamConfig {
                                channels: supported.channels(),
                                sample_rate: supported.sample_rate(),
                                buffer_size: cpal::BufferSize::Default,
                            };
                            match build_capture_stream(
                                &dev,
                                &cfg,
                                fmt,
                                sr,
                                ch,
                                Arc::clone(&desk_prod),
                                "desktop",
                                Arc::clone(&desktop_runtime_error),
                                Arc::clone(&needs_restart),
                            ) {
                                Ok(s) => {
                                    if let Err(e) = s.play() {
                                        let msg = format!("WASAPI loopback play failed: {e}");
                                        warn!("[WARN] {msg}");
                                        desktop_error = Some(msg);
                                        None
                                    } else {
                                        desktop_format_label = format!("{sr} Hz · {ch}ch · {fmt:?}");
                                        info!("[INFO] WASAPI loopback active: '{desktop_device_label}' ({sr}Hz {ch}ch)");
                                        Some(s)
                                    }
                                }
                                Err(e) => {
                                    let msg = format!("WASAPI loopback init failed: {e}");
                                    warn!("[WARN] {msg}");
                                    desktop_error = Some(msg);
                                    None
                                }
                            }
                        }
                        Err(e) => {
                            let msg = format!("WASAPI loopback config error: {e}");
                            warn!("[WARN] {msg}");
                            desktop_error = Some(msg);
                            None
                        }
                    }
                }
                None => {
                    desktop_error = Some("No output device found".into());
                    None
                }
            }
        } else {
            None
        };

        let mic_stream = if enable_mic {
            let chosen_in = if !mic_device_name.trim().is_empty() {
                let wanted = mic_device_name.trim();
                let exact = host.input_devices().ok().and_then(|mut it| {
                    it.find(|d| d.name().ok().as_deref() == Some(wanted))
                });
                if exact.is_some() {
                    exact
                } else {
                    mic_error = Some(format!("Saved mic '{wanted}' not found; using default"));
                    host.default_input_device()
                }
            } else {
                host.default_input_device()
            };
            match chosen_in {
                Some(dev) => {
                    mic_device_label = dev.name().unwrap_or_else(|_| "Default Mic".into());
                    match dev.default_input_config() {
                        Ok(supported) => {
                            let sr = supported.sample_rate().0;
                            let ch = supported.channels() as usize;
                            let fmt = supported.sample_format();
                            let cfg = StreamConfig {
                                channels: supported.channels(),
                                sample_rate: supported.sample_rate(),
                                buffer_size: cpal::BufferSize::Default,
                            };
                            match build_capture_stream(
                                &dev,
                                &cfg,
                                fmt,
                                sr,
                                ch,
                                Arc::clone(&mic_prod),
                                "mic",
                                Arc::clone(&mic_runtime_error),
                                Arc::clone(&needs_restart),
                            ) {
                                Ok(s) => {
                                    if let Err(e) = s.play() {
                                        let msg = format!("PC mic play failed: {e}");
                                        warn!("[WARN] {msg}");
                                        mic_error = Some(msg);
                                        None
                                    } else {
                                        mic_format_label = format!("{sr} Hz · {ch}ch · {fmt:?}");
                                        info!("[INFO] PC mic active: '{mic_device_label}' ({sr}Hz {ch}ch)");
                                        Some(s)
                                    }
                                }
                                Err(e) => {
                                    let raw = e.to_string();
                                    let msg = if raw.contains("0x80070005")
                                        || raw.to_ascii_lowercase().contains("access is denied")
                                    {
                                        "Mic blocked by Windows Privacy (0x80070005) — Settings > Privacy & security > Microphone > Allow desktop apps".to_string()
                                    } else {
                                        format!("PC mic init failed: {raw}")
                                    };
                                    warn!("[WARN] {msg}");
                                    mic_error = Some(msg);
                                    None
                                }
                            }
                        }
                        Err(e) => {
                            let msg = format!("PC mic config error: {e}");
                            warn!("[WARN] {msg}");
                            mic_error = Some(msg);
                            None
                        }
                    }
                }
                None => {
                    mic_error = Some("No microphone found".into());
                    None
                }
            }
        } else {
            None
        };

        let desktop_active = desktop_stream.is_some();
        let mic_active = mic_stream.is_some();
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop_flag);
        let sink: Arc<Mutex<Option<PcmSinkCallback>>> = Arc::new(Mutex::new(None));
        let sink_thread = Arc::clone(&sink);
        let ctrl_thread = Arc::clone(&controls);

        let mixer_thread = std::thread::Builder::new()
            .name("livora-pc-audio-mix".to_string())
            .spawn(move || {
                #[cfg(windows)]
                let _timer_guard = TimerPeriodGuard::new();
                let mut pcm_bytes = vec![0u8; CHUNK_FRAMES * MIX_CH * 2];
                let mut gate_gain = 1.0f32;
                let mut gate_hold_secs = 0.0f32;
                let mut gate_is_open = true;
                let mut smooth_d_gain = ctrl_thread.desktop_gain();
                let mut smooth_m_gain = ctrl_thread.mic_gain();
                let mut desk_seen_audio = false;
                let mut desk_prebuffering = true;
                let mut desk_last = [0.0f32; 2];
                let mut mic_seen_audio = false;
                let prebuf_samples = (MIX_SR as usize * MIX_CH * 40) / 1000; // 40 ms jitter buffer
                // 1-pole 80 Hz high-pass filter state per mic channel (cuts fan/desk rumble)
                let hp_alpha = 1.0_f32 / (1.0 + (2.0 * std::f32::consts::PI * 80.0 / MIX_SR as f32));
                let mut hp_prev_in = [0.0f32; 2];
                let mut hp_prev_out = [0.0f32; 2];
                let interval = Duration::from_millis(20);
                let mut next_tick = Instant::now() + interval;
                let mut last_iter = Instant::now();

                while !stop_thread.load(Ordering::Relaxed) {
                    let now = Instant::now();
                    if next_tick > now {
                        std::thread::sleep(next_tick - now);
                    }
                    let tick_now = Instant::now();
                    let dt_secs = tick_now.duration_since(last_iter).as_secs_f32().clamp(0.005, 0.25);
                    last_iter = tick_now;
                    next_tick += interval;
                    if tick_now > next_tick + Duration::from_millis(100) {
                        next_tick = tick_now + interval;
                    }

                    // Relax ceiling to 180 ms (trim to 60 ms) so Bluetooth A2DP bursts never trigger choppy skips.
                    let max_occ = (MIX_SR as usize * MIX_CH * 180) / 1000;
                    let trim_to = (MIX_SR as usize * MIX_CH * 60) / 1000;
                    let d_occ = desk_cons.occupied_len();
                    if d_occ > 0 {
                        desk_seen_audio = true;
                    }
                    if d_occ > max_occ {
                        desk_cons.skip((d_occ - trim_to) & !1);
                        ctrl_thread.desktop_overruns.fetch_add(1, Ordering::Relaxed);
                        desk_prebuffering = false;
                    } else if d_occ == 0 {
                        // Windows WASAPI loopback sends ZERO callbacks during silence; enter pre-buffer smoothly.
                        desk_seen_audio = false;
                        desk_prebuffering = true;
                    } else if desk_prebuffering && d_occ >= prebuf_samples {
                        desk_prebuffering = false;
                    } else if desktop_active && desk_seen_audio && !desk_prebuffering && d_occ < CHUNK_FRAMES * MIX_CH {
                        ctrl_thread.desktop_underruns.fetch_add(1, Ordering::Relaxed);
                    }
                    let m_occ = mic_cons.occupied_len();
                    if m_occ > 0 {
                        mic_seen_audio = true;
                    }
                    if m_occ > max_occ {
                        mic_cons.skip((m_occ - trim_to) & !1);
                        ctrl_thread.mic_overruns.fetch_add(1, Ordering::Relaxed);
                    } else if mic_active && mic_seen_audio && m_occ < CHUNK_FRAMES * MIX_CH {
                        ctrl_thread.mic_underruns.fetch_add(1, Ordering::Relaxed);
                    }

                    let target_d_gain = if ctrl_thread.desktop_muted() {
                        0.0
                    } else {
                        ctrl_thread.desktop_gain()
                    };
                    let target_m_gain = if ctrl_thread.mic_muted() {
                        0.0
                    } else {
                        ctrl_thread.mic_gain()
                    };
                    let gate_open_thresh = 10.0f32.powf(ctrl_thread.noise_gate_db() / 20.0);
                    let gate_close_thresh = gate_open_thresh * 0.707; // 3 dB hysteresis stops chatter

                    let mut d_peak = 0.0f32;
                    let mut m_hp_peak = 0.0f32;
                    let mut m_out_peak = 0.0f32;

                    let mut desk_chunk = [0.0f32; CHUNK_FRAMES * MIX_CH];
                    let mut mic_chunk = [0.0f32; CHUNK_FRAMES * MIX_CH];
                    for f in 0..CHUNK_FRAMES {
                        let l_idx = f * 2;
                        let r_idx = l_idx + 1;
                        if desk_prebuffering {
                            // Smooth fade-out tail instead of hard chop to 0.0 during BT jitter.
                            desk_last[0] *= 0.94;
                            desk_last[1] *= 0.94;
                            desk_chunk[l_idx] = desk_last[0];
                            desk_chunk[r_idx] = desk_last[1];
                        } else if let (Some(dl), Some(dr)) = (desk_cons.try_pop(), desk_cons.try_pop()) {
                            desk_last = [dl, dr];
                            desk_chunk[l_idx] = dl;
                            desk_chunk[r_idx] = dr;
                        } else {
                            // Underrun mid-chunk: decay smoothly and re-arm 40 ms pre-buffer.
                            desk_last[0] *= 0.94;
                            desk_last[1] *= 0.94;
                            desk_chunk[l_idx] = desk_last[0];
                            desk_chunk[r_idx] = desk_last[1];
                            desk_prebuffering = true;
                        }
                        let raw_ml = mic_cons.try_pop().unwrap_or(0.0);
                        let raw_mr = mic_cons.try_pop().unwrap_or(0.0);
                        // Apply 80 Hz HPF BEFORE noise gate peak measurement so fan/desk rumble won't open the gate.
                        if mic_high_pass {
                            let yl = hp_alpha * (hp_prev_out[0] + raw_ml - hp_prev_in[0]);
                            hp_prev_in[0] = raw_ml;
                            hp_prev_out[0] = yl;
                            let yr = hp_alpha * (hp_prev_out[1] + raw_mr - hp_prev_in[1]);
                            hp_prev_in[1] = raw_mr;
                            hp_prev_out[1] = yr;
                            mic_chunk[l_idx] = yl;
                            mic_chunk[r_idx] = yr;
                        } else {
                            mic_chunk[l_idx] = raw_ml;
                            mic_chunk[r_idx] = raw_mr;
                        }
                        let mp = mic_chunk[l_idx].abs().max(mic_chunk[r_idx].abs());
                        if mp > m_hp_peak {
                            m_hp_peak = mp;
                        }
                    }

                    // Time-based stereo-symmetric noise gate with 3 dB hysteresis (zero L/R asymmetry or chatter)
                    let gate_disabled = ctrl_thread.noise_gate_db() <= -79.0;
                    let trig = if gate_is_open { gate_close_thresh } else { gate_open_thresh };
                    if m_hp_peak >= trig {
                        gate_hold_secs = 0.16;
                    } else {
                        gate_hold_secs = (gate_hold_secs - dt_secs).max(0.0);
                    }
                    gate_is_open = gate_hold_secs > 0.0 || gate_disabled;
                    ctrl_thread.gate_open.store(gate_is_open, Ordering::Relaxed);
                    let target_gate = if gate_is_open { 1.0 } else { 0.0 };
                    let coeff = if gate_is_open { 0.012 } else { 0.0012 };

                    for f in 0..CHUNK_FRAMES {
                        gate_gain += (target_gate - gate_gain) * coeff;
                        // Smooth per-sample gain/mute ramp (~4 ms) eliminates zipper clicks on slider drags.
                        smooth_d_gain += (target_d_gain - smooth_d_gain) * 0.008;
                        smooth_m_gain += (target_m_gain - smooth_m_gain) * 0.008;
                        let l_idx = f * 2;
                        let r_idx = l_idx + 1;
                        let dl = desk_chunk[l_idx] * smooth_d_gain;
                        let dr = desk_chunk[r_idx] * smooth_d_gain;
                        let dp = dl.abs().max(dr.abs());
                        if dp > d_peak {
                            d_peak = dp;
                        }
                        let ml = mic_chunk[l_idx] * smooth_m_gain * gate_gain;
                        let mr = mic_chunk[r_idx] * smooth_m_gain * gate_gain;
                        let mp = ml.abs().max(mr.abs());
                        if mp > m_out_peak {
                            m_out_peak = mp;
                        }
                        for (idx, mixed_raw) in [(l_idx, dl + ml), (r_idx, dr + mr)] {
                            let mixed = soft_limit(mixed_raw);
                            let s16 = (mixed * 32767.0).clamp(-32768.0, 32767.0) as i16;
                            let bytes = s16.to_le_bytes();
                            pcm_bytes[idx * 2] = bytes[0];
                            pcm_bytes[idx * 2 + 1] = bytes[1];
                        }
                    }

                    // Time-based smooth meter decay
                    let decay = (-9.0 * dt_secs).exp();
                    let prev_d = ctrl_thread.desktop_peak();
                    let next_d = if d_peak >= prev_d { d_peak } else { prev_d * decay };
                    ctrl_thread.desktop_peak_bits.store(next_d.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);

                    let prev_m = ctrl_thread.mic_peak();
                    let next_m = if m_out_peak >= prev_m { m_out_peak } else { prev_m * decay };
                    ctrl_thread.mic_peak_bits.store(next_m.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);

                    // Clone Arc outside the mutex so slow callbacks never contend with set_sink().
                    let cb_opt = sink_thread.lock().clone();
                    if let Some(cb) = cb_opt {
                        cb(&pcm_bytes);
                    }
                }
            })
            .ok();

        Self {
            controls,
            _desktop_stream: desktop_stream,
            _mic_stream: mic_stream,
            stop_flag,
            mixer_thread,
            sink,
            desktop_device_label,
            mic_device_label,
            desktop_format_label,
            mic_format_label,
            desktop_error,
            mic_error,
            desktop_runtime_error,
            mic_runtime_error,
            needs_restart,
        }
    }

    pub fn set_sink(&self, cb: Option<PcmSinkCallback>) {
        *self.sink.lock() = cb;
    }

    pub fn controls(&self) -> Arc<PcAudioControls> {
        Arc::clone(&self.controls)
    }
}

impl Drop for PcAudioCapture {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        *self.sink.lock() = None;
        if let Some(h) = self.mixer_thread.take() {
            let _ = h.join();
        }
    }
}

fn build_capture_stream(
    dev: &cpal::Device,
    cfg: &StreamConfig,
    fmt: SampleFormat,
    src_sr: u32,
    src_ch: usize,
    prod: Arc<Mutex<ringbuf::HeapProd<f32>>>,
    label: &'static str,
    err_slot: Arc<Mutex<Option<String>>>,
    needs_restart: Arc<AtomicBool>,
) -> Result<Stream, cpal::BuildStreamError> {
    match fmt {
        SampleFormat::F32 => build_typed_input::<f32>(dev, cfg, src_sr, src_ch, prod, label, err_slot, needs_restart),
        SampleFormat::I16 => build_typed_input::<i16>(dev, cfg, src_sr, src_ch, prod, label, err_slot, needs_restart),
        SampleFormat::I32 => build_typed_input::<i32>(dev, cfg, src_sr, src_ch, prod, label, err_slot, needs_restart),
        SampleFormat::U16 => build_typed_input::<u16>(dev, cfg, src_sr, src_ch, prod, label, err_slot, needs_restart),
        other => {
            warn!("[WARN] Unsupported PC audio ({label}) sample format: {other:?}");
            Err(cpal::BuildStreamError::StreamConfigNotSupported)
        }
    }
}

fn build_typed_input<T>(
    dev: &cpal::Device,
    cfg: &StreamConfig,
    src_sr: u32,
    src_ch: usize,
    prod: Arc<Mutex<ringbuf::HeapProd<f32>>>,
    label: &'static str,
    err_slot: Arc<Mutex<Option<String>>>,
    needs_restart: Arc<AtomicBool>,
) -> Result<Stream, cpal::BuildStreamError>
where
    T: Sample + cpal::SizedSample,
    f32: cpal::FromSample<T>,
{
    let mut stereo_buf: Vec<f32> = Vec::with_capacity(4096);
    let mut resamp_buf: Vec<f32> = Vec::with_capacity(4096);
    // Stateful 4-point Catmull-Rom cubic Hermite resampler history (transparent 44.1/16 -> 48 kHz).
    let mut rs_pos: f64 = 0.0;
    let mut rs_hist: [[f32; 2]; 3] = [[0.0; 2]; 3];
    let mut rs_primed = false;
    let ratio = src_sr as f64 / MIX_SR as f64;

    dev.build_input_stream(
        cfg,
        move |data: &[T], _| {
            if src_ch == 0 || data.is_empty() {
                return;
            }
            let frames = data.len() / src_ch;
            stereo_buf.clear();
            for f in 0..frames {
                let base = f * src_ch;
                // Normalized surround (7.1 / 5.1 / quad) downmix preserving Center dialogue without limiter pumping.
                let (l, r) = if src_ch >= 8 {
                    let fl = f32::from_sample(data[base]) * 0.70;
                    let fr = f32::from_sample(data[base + 1]) * 0.70;
                    let c = f32::from_sample(data[base + 2]) * 0.50;
                    let rl = f32::from_sample(data[base + 4]) * 0.30;
                    let rr = f32::from_sample(data[base + 5]) * 0.30;
                    let sl = f32::from_sample(data[base + 6]) * 0.30;
                    let sr = f32::from_sample(data[base + 7]) * 0.30;
                    (fl + c + rl + sl, fr + c + rr + sr)
                } else if src_ch >= 6 {
                    let fl = f32::from_sample(data[base]) * 0.75;
                    let fr = f32::from_sample(data[base + 1]) * 0.75;
                    let c = f32::from_sample(data[base + 2]) * 0.53;
                    let sl = f32::from_sample(data[base + 4]) * 0.37;
                    let sr = f32::from_sample(data[base + 5]) * 0.37;
                    (fl + c + sl, fr + c + sr)
                } else if src_ch >= 4 {
                    let fl = f32::from_sample(data[base]) * 0.75;
                    let fr = f32::from_sample(data[base + 1]) * 0.75;
                    let rl = f32::from_sample(data[base + 2]) * 0.50;
                    let rr = f32::from_sample(data[base + 3]) * 0.50;
                    (fl + rl, fr + rr)
                } else {
                    let lv = f32::from_sample(data[base]);
                    let rv = if src_ch >= 2 {
                        f32::from_sample(data[base + 1])
                    } else {
                        lv
                    };
                    (lv, rv)
                };
                stereo_buf.push(l);
                stereo_buf.push(r);
            }
            let out: &[f32] = if src_sr != MIX_SR && frames >= 1 {
                resamp_buf.clear();
                if !rs_primed {
                    let s0 = [stereo_buf[0], stereo_buf[1]];
                    rs_hist = [s0, s0, s0];
                    rs_primed = true;
                }
                let sample_at = |idx: isize, hist: &[[f32; 2]; 3], buf: &[f32], n: usize| -> [f32; 2] {
                    if idx < -2 {
                        hist[0]
                    } else if idx == -2 {
                        hist[1]
                    } else if idx == -1 {
                        hist[2]
                    } else {
                        let clamped = (idx as usize).min(n - 1) * 2;
                        [buf[clamped], buf[clamped + 1]]
                    }
                };
                while rs_pos < frames as f64 {
                    let i1 = rs_pos.floor() as isize;
                    let t = (rs_pos - i1 as f64) as f32;
                    let p0 = sample_at(i1 - 1, &rs_hist, &stereo_buf, frames);
                    let p1 = sample_at(i1, &rs_hist, &stereo_buf, frames);
                    let p2 = sample_at(i1 + 1, &rs_hist, &stereo_buf, frames);
                    let p3 = sample_at(i1 + 2, &rs_hist, &stereo_buf, frames);
                    resamp_buf.push(cubic_hermite(p0[0], p1[0], p2[0], p3[0], t));
                    resamp_buf.push(cubic_hermite(p0[1], p1[1], p2[1], p3[1], t));
                    rs_pos += ratio;
                }
                rs_pos -= frames as f64;
                rs_hist = [
                    sample_at(frames as isize - 3, &rs_hist, &stereo_buf, frames),
                    sample_at(frames as isize - 2, &rs_hist, &stereo_buf, frames),
                    sample_at(frames as isize - 1, &rs_hist, &stereo_buf, frames),
                ];
                &resamp_buf
            } else {
                &stereo_buf
            };
            let mut p = prod.lock();
            let max_even = p.vacant_len() & !1;
            let n = out.len().min(max_even);
            if n > 0 {
                let _ = p.push_slice(&out[..n]);
            }
        },
        move |err| {
            let msg = format!("PC audio ({label}) stream error: {err}");
            warn!("[WARN] {msg}");
            *err_slot.lock() = Some(msg);
            if label == "desktop" {
                needs_restart.store(true, Ordering::Release);
            }
        },
        None,
    )
}

/// 4-point Catmull-Rom cubic Hermite interpolation (studio-transparent resampling).
#[inline]
fn cubic_hermite(p0: f32, p1: f32, p2: f32, p3: f32, t: f32) -> f32 {
    let a = -0.5 * p0 + 1.5 * p1 - 1.5 * p2 + 0.5 * p3;
    let b = p0 - 2.5 * p1 + 2.0 * p2 - 0.5 * p3;
    let c = -0.5 * p0 + 0.5 * p2;
    let d = p1;
    ((a * t + b) * t + c) * t + d
}

/// C1-smooth soft limiter (slope is exactly 1.0 at |x| = 0.95, zero hard knee clicks).
#[inline]
fn soft_limit(x: f32) -> f32 {
    if x > 0.95 {
        0.95 + ((x - 0.95) / 0.05).tanh() * 0.05
    } else if x < -0.95 {
        -0.95 + ((x + 0.95) / 0.05).tanh() * 0.05
    } else {
        x
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cubic_hermite_preserves_linear_ramp_and_endpoints() {
        assert!((cubic_hermite(0.0, 1.0, 2.0, 3.0, 0.0) - 1.0).abs() < 1e-6);
        assert!((cubic_hermite(0.0, 1.0, 2.0, 3.0, 0.5) - 1.5).abs() < 1e-6);
        assert!((cubic_hermite(0.0, 1.0, 2.0, 3.0, 1.0) - 2.0).abs() < 1e-6);
    }

    #[test]
    fn soft_limit_is_transparent_below_knee_and_clamped_above() {
        assert!((soft_limit(0.5) - 0.5).abs() < 1e-6);
        assert!(soft_limit(2.0) <= 1.0);
        assert!(soft_limit(-2.0) >= -1.0);
    }
}
