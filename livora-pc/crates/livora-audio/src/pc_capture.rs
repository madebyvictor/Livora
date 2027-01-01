//! Real Windows WASAPI Loopback (Desktop/Game audio) + Microphone Input capture
//! with live Noise Gate, independent Gain/Mute, Soft Limiter, and peak meters.
//!
//! Outputs clean 48 kHz stereo PCM-16LE chunks to a callback (e.g. `PcStreamEngine`).

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Sample, SampleFormat, Stream, StreamConfig};
use parking_lot::Mutex;
use ringbuf::traits::{Consumer, Observer, Producer, Split};
use ringbuf::HeapRb;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;
use tracing::{info, warn};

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
        }
    }
}

impl PcAudioControls {
    pub fn set_desktop_gain(&self, g: f32) {
        self.desktop_gain_bits.store(g.clamp(0.0, 2.0).to_bits(), Ordering::Relaxed);
    }
    pub fn desktop_gain(&self) -> f32 {
        f32::from_bits(self.desktop_gain_bits.load(Ordering::Relaxed))
    }
    pub fn set_mic_gain(&self, g: f32) {
        self.mic_gain_bits.store(g.clamp(0.0, 2.0).to_bits(), Ordering::Relaxed);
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

pub struct PcAudioCapture {
    controls: Arc<PcAudioControls>,
    _desktop_stream: Option<Stream>,
    _mic_stream: Option<Stream>,
    stop_flag: Arc<AtomicBool>,
    mixer_thread: Option<JoinHandle<()>>,
    sink: Arc<Mutex<Option<PcmSinkCallback>>>,
    pub desktop_device_label: String,
    pub mic_device_label: String,
}

impl PcAudioCapture {
    pub fn start(
        controls: Arc<PcAudioControls>,
        enable_desktop: bool,
        enable_mic: bool,
    ) -> Self {
        let host = cpal::default_host();
        let (desk_prod, mut desk_cons) = HeapRb::<f32>::new(RB_SAMPLES).split();
        let (mic_prod, mut mic_cons) = HeapRb::<f32>::new(RB_SAMPLES).split();

        let desk_prod = Arc::new(Mutex::new(desk_prod));
        let mic_prod = Arc::new(Mutex::new(mic_prod));

        let mut desktop_device_label = String::new();
        let mut mic_device_label = String::new();

        // On Windows WASAPI, calling build_input_stream on an output device captures loopback audio.
        let desktop_stream = if enable_desktop {
            host.default_output_device().and_then(|dev| {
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
                        match build_capture_stream(&dev, &cfg, fmt, sr, ch, Arc::clone(&desk_prod), "desktop") {
                            Ok(s) => {
                                if let Err(e) = s.play() {
                                    warn!("[WARN] WASAPI loopback play failed: {e}");
                                    None
                                } else {
                                    info!("[INFO] WASAPI loopback active: '{desktop_device_label}' ({sr}Hz {ch}ch)");
                                    Some(s)
                                }
                            }
                            Err(e) => {
                                warn!("[WARN] WASAPI loopback init failed: {e}");
                                None
                            }
                        }
                    }
                    Err(e) => {
                        warn!("[WARN] WASAPI loopback config error: {e}");
                        None
                    }
                }
            })
        } else {
            None
        };

        let mic_stream = if enable_mic {
            host.default_input_device().and_then(|dev| {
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
                        match build_capture_stream(&dev, &cfg, fmt, sr, ch, Arc::clone(&mic_prod), "mic") {
                            Ok(s) => {
                                if let Err(e) = s.play() {
                                    warn!("[WARN] PC mic play failed: {e}");
                                    None
                                } else {
                                    info!("[INFO] PC mic active: '{mic_device_label}' ({sr}Hz {ch}ch)");
                                    Some(s)
                                }
                            }
                            Err(e) => {
                                warn!("[WARN] PC mic init failed: {e}");
                                None
                            }
                        }
                    }
                    Err(e) => {
                        warn!("[WARN] PC mic config error: {e}");
                        None
                    }
                }
            })
        } else {
            None
        };

        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop_flag);
        let sink: Arc<Mutex<Option<PcmSinkCallback>>> = Arc::new(Mutex::new(None));
        let sink_thread = Arc::clone(&sink);
        let ctrl_thread = Arc::clone(&controls);

        let mixer_thread = std::thread::Builder::new()
            .name("livora-pc-audio-mix".to_string())
            .spawn(move || {
                let mut pcm_bytes = vec![0u8; CHUNK_FRAMES * MIX_CH * 2];
                let mut gate_gain = 1.0f32;
                let mut gate_hold_chunks: u32 = 0;

                while !stop_thread.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(20));

                    // Keep latency tight by discarding excess backlog beyond ~120 ms
                    let max_occ = (MIX_SR as usize * MIX_CH * 120) / 1000;
                    let trim_to = (MIX_SR as usize * MIX_CH * 40) / 1000;
                    let d_occ = desk_cons.occupied_len();
                    if d_occ > max_occ {
                        desk_cons.skip((d_occ - trim_to) & !1);
                    }
                    let m_occ = mic_cons.occupied_len();
                    if m_occ > max_occ {
                        mic_cons.skip((m_occ - trim_to) & !1);
                    }

                    let d_gain = if ctrl_thread.desktop_muted() {
                        0.0
                    } else {
                        ctrl_thread.desktop_gain()
                    };
                    let m_gain = if ctrl_thread.mic_muted() {
                        0.0
                    } else {
                        ctrl_thread.mic_gain()
                    };
                    let gate_thresh = 10.0f32.powf(ctrl_thread.noise_gate_db() / 20.0);

                    let mut d_peak = 0.0f32;
                    let mut m_raw_peak = 0.0f32;
                    let mut m_out_peak = 0.0f32;

                    let mut desk_chunk = [0.0f32; CHUNK_FRAMES * MIX_CH];
                    let mut mic_chunk = [0.0f32; CHUNK_FRAMES * MIX_CH];
                    for i in 0..(CHUNK_FRAMES * MIX_CH) {
                        let ds = desk_cons.try_pop().unwrap_or(0.0);
                        let ms = mic_cons.try_pop().unwrap_or(0.0);
                        desk_chunk[i] = ds;
                        mic_chunk[i] = ms;
                        let dp = (ds * d_gain).abs();
                        if dp > d_peak {
                            d_peak = dp;
                        }
                        let mp = ms.abs();
                        if mp > m_raw_peak {
                            m_raw_peak = mp;
                        }
                    }

                    // Simple hold-smoothed noise gate (prevents choppy word tails)
                    if m_raw_peak >= gate_thresh {
                        gate_hold_chunks = 8; // ~160 ms hold
                    } else if gate_hold_chunks > 0 {
                        gate_hold_chunks -= 1;
                    }
                    let gate_is_open = gate_hold_chunks > 0 || ctrl_thread.noise_gate_db() <= -79.0;
                    ctrl_thread.gate_open.store(gate_is_open, Ordering::Relaxed);
                    let target_gate = if gate_is_open { 1.0 } else { 0.0 };

                    for i in 0..(CHUNK_FRAMES * MIX_CH) {
                        gate_gain += (target_gate - gate_gain) * 0.08;
                        let ms = mic_chunk[i] * m_gain * gate_gain;
                        let mp = ms.abs();
                        if mp > m_out_peak {
                            m_out_peak = mp;
                        }
                        let mixed = soft_limit(desk_chunk[i] * d_gain + ms);
                        let s16 = (mixed * 32767.0).clamp(-32768.0, 32767.0) as i16;
                        let bytes = s16.to_le_bytes();
                        pcm_bytes[i * 2] = bytes[0];
                        pcm_bytes[i * 2 + 1] = bytes[1];
                    }

                    // Smooth meter decay
                    let prev_d = ctrl_thread.desktop_peak();
                    let next_d = if d_peak >= prev_d { d_peak } else { prev_d * 0.85 };
                    ctrl_thread.desktop_peak_bits.store(next_d.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);

                    let prev_m = ctrl_thread.mic_peak();
                    let next_m = if m_out_peak >= prev_m { m_out_peak } else { prev_m * 0.85 };
                    ctrl_thread.mic_peak_bits.store(next_m.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);

                    if let Some(ref cb) = *sink_thread.lock() {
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
) -> Result<Stream, cpal::BuildStreamError> {
    match fmt {
        SampleFormat::F32 => build_typed_input::<f32>(dev, cfg, src_sr, src_ch, prod, label),
        SampleFormat::I16 => build_typed_input::<i16>(dev, cfg, src_sr, src_ch, prod, label),
        SampleFormat::U16 => build_typed_input::<u16>(dev, cfg, src_sr, src_ch, prod, label),
        _ => build_typed_input::<f32>(dev, cfg, src_sr, src_ch, prod, label),
    }
}

fn build_typed_input<T>(
    dev: &cpal::Device,
    cfg: &StreamConfig,
    src_sr: u32,
    src_ch: usize,
    prod: Arc<Mutex<ringbuf::HeapProd<f32>>>,
    label: &'static str,
) -> Result<Stream, cpal::BuildStreamError>
where
    T: Sample + cpal::SizedSample,
    f32: cpal::FromSample<T>,
{
    dev.build_input_stream(
        cfg,
        move |data: &[T], _| {
            if src_ch == 0 || data.is_empty() {
                return;
            }
            let frames = data.len() / src_ch;
            let mut stereo = Vec::with_capacity(frames * MIX_CH);
            for f in 0..frames {
                let base = f * src_ch;
                let l = f32::from_sample(data[base]);
                let r = if src_ch >= 2 {
                    f32::from_sample(data[base + 1])
                } else {
                    l
                };
                stereo.push(l);
                stereo.push(r);
            }
            let out = if src_sr != MIX_SR && frames >= 2 {
                resample_linear_stereo(&stereo, src_sr, MIX_SR)
            } else {
                stereo
            };
            let mut p = prod.lock();
            let max_even = p.vacant_len() & !1;
            let n = out.len().min(max_even);
            if n > 0 {
                let _ = p.push_slice(&out[..n]);
            }
        },
        move |err| warn!("[WARN] PC audio ({label}) error: {err}"),
        None,
    )
}

fn resample_linear_stereo(input: &[f32], src_rate: u32, dst_rate: u32) -> Vec<f32> {
    let src_frames = input.len() / 2;
    if src_frames < 2 {
        return input.to_vec();
    }
    let ratio = src_rate as f64 / dst_rate as f64;
    let dst_frames = ((src_frames as f64) / ratio).round().max(1.0) as usize;
    let mut out = Vec::with_capacity(dst_frames * 2);
    for i in 0..dst_frames {
        let pos = i as f64 * ratio;
        let idx = (pos.floor() as usize).min(src_frames - 1);
        let next = (idx + 1).min(src_frames - 1);
        let frac = (pos - idx as f64) as f32;
        out.push(input[idx * 2] * (1.0 - frac) + input[next * 2] * frac);
        out.push(input[idx * 2 + 1] * (1.0 - frac) + input[next * 2 + 1] * frac);
    }
    out
}

#[inline]
fn soft_limit(x: f32) -> f32 {
    if x > 0.95 {
        0.95 + (x - 0.95).tanh() * 0.05
    } else if x < -0.95 {
        -0.95 + (x + 0.95).tanh() * 0.05
    } else {
        x
    }
}
