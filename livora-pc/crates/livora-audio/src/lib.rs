//! Low-latency WASAPI dual-track audio mixer using `cpal` and lock-free ring buffers.
//!
//! Game audio and microphone audio arrive on separate tracks so each has
//! independent gain, mute, and live buffer-fill telemetry.

pub mod pc_capture;
pub use pc_capture::{
    default_output_device_name, is_call_mode_label, list_input_devices, list_output_devices,
    PcAudioCapture, PcAudioControls,
};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream, StreamConfig};
use parking_lot::{Mutex, RwLock};
use ringbuf::traits::{Consumer, Observer, Producer, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use thiserror::Error;
use tracing::{info, warn};

const OUTPUT_CHANNELS: usize = 2;
const TARGET_SAMPLE_RATE: u32 = 48_000;
const RING_BUFFER_MS: usize = 250;
const MAX_BUFFER_MS: usize = 80;
const TRIM_TO_MS: usize = 30;

#[derive(Debug, Error)]
pub enum AudioError {
    #[error("no default audio output device found")]
    NoOutputDevice,
    #[error("failed to query device config: {0}")]
    DeviceConfig(String),
    #[error("failed to build audio stream: {0}")]
    BuildStream(String),
    #[error("failed to start audio stream: {0}")]
    PlayStream(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioTrack {
    Game,
    Mic,
}

/// Thread-safe per-track gain and mute controls (shared with UI).
pub struct AudioControls {
    game_gain_bits: AtomicU32,
    mic_gain_bits: AtomicU32,
    game_muted: AtomicBool,
    mic_muted: AtomicBool,
    game_buf_samples: AtomicU32,
    mic_buf_samples: AtomicU32,
    game_peak_bits: AtomicU32,
    mic_peak_bits: AtomicU32,
    output_sample_rate: AtomicU32,
    output_channels: AtomicU32,
    output_device_name: RwLock<String>,
}

impl Default for AudioControls {
    fn default() -> Self {
        Self {
            game_gain_bits: AtomicU32::new(1.0f32.to_bits()),
            mic_gain_bits: AtomicU32::new(1.0f32.to_bits()),
            game_muted: AtomicBool::new(false),
            mic_muted: AtomicBool::new(false),
            game_buf_samples: AtomicU32::new(0),
            mic_buf_samples: AtomicU32::new(0),
            game_peak_bits: AtomicU32::new(0.0f32.to_bits()),
            mic_peak_bits: AtomicU32::new(0.0f32.to_bits()),
            output_sample_rate: AtomicU32::new(TARGET_SAMPLE_RATE),
            output_channels: AtomicU32::new(OUTPUT_CHANNELS as u32),
            output_device_name: RwLock::new(String::new()),
        }
    }
}

impl AudioControls {
    pub fn set_gain(&self, track: AudioTrack, gain: f32) {
        let clamped = gain.clamp(0.0, 2.0);
        match track {
            AudioTrack::Game => self.game_gain_bits.store(clamped.to_bits(), Ordering::Relaxed),
            AudioTrack::Mic => self.mic_gain_bits.store(clamped.to_bits(), Ordering::Relaxed),
        }
    }

    pub fn gain(&self, track: AudioTrack) -> f32 {
        let bits = match track {
            AudioTrack::Game => self.game_gain_bits.load(Ordering::Relaxed),
            AudioTrack::Mic => self.mic_gain_bits.load(Ordering::Relaxed),
        };
        f32::from_bits(bits)
    }

    pub fn set_muted(&self, track: AudioTrack, muted: bool) {
        match track {
            AudioTrack::Game => self.game_muted.store(muted, Ordering::Relaxed),
            AudioTrack::Mic => self.mic_muted.store(muted, Ordering::Relaxed),
        }
    }

    pub fn is_muted(&self, track: AudioTrack) -> bool {
        match track {
            AudioTrack::Game => self.game_muted.load(Ordering::Relaxed),
            AudioTrack::Mic => self.mic_muted.load(Ordering::Relaxed),
        }
    }

    pub fn buffer_fill_ms(&self, track: AudioTrack) -> f32 {
        let samples = match track {
            AudioTrack::Game => self.game_buf_samples.load(Ordering::Relaxed),
            AudioTrack::Mic => self.mic_buf_samples.load(Ordering::Relaxed),
        } as f32;
        let sr = self.output_sample_rate.load(Ordering::Relaxed).max(1) as f32;
        (samples / (OUTPUT_CHANNELS as f32) / sr) * 1000.0
    }

    /// Returns the live linear peak level (0.0 ..= 1.0) post-gain/post-mute.
    pub fn peak_level(&self, track: AudioTrack) -> f32 {
        let bits = match track {
            AudioTrack::Game => self.game_peak_bits.load(Ordering::Relaxed),
            AudioTrack::Mic => self.mic_peak_bits.load(Ordering::Relaxed),
        };
        f32::from_bits(bits).clamp(0.0, 1.0)
    }

    /// Returns the live peak level in dBFS (clamped at -60.0 dB floor).
    pub fn peak_dbfs(&self, track: AudioTrack) -> f32 {
        let p = self.peak_level(track);
        if p <= 0.001 {
            -60.0
        } else {
            (20.0 * p.log10()).max(-60.0)
        }
    }

    pub fn update_peak(&self, track: AudioTrack, peak: f32) {
        self.update_peak_dt(track, peak, 0.01);
    }

    pub fn update_peak_dt(&self, track: AudioTrack, peak: f32, dt_secs: f32) {
        let prev = self.peak_level(track);
        // Time-based exponential decay (~150ms time constant), independent of WASAPI callback rate.
        let decay = (-dt_secs.max(0.001) / 0.15).exp();
        let smoothed = if peak >= prev { peak } else { prev * decay };
        let bits = smoothed.clamp(0.0, 1.0).to_bits();
        match track {
            AudioTrack::Game => self.game_peak_bits.store(bits, Ordering::Relaxed),
            AudioTrack::Mic => self.mic_peak_bits.store(bits, Ordering::Relaxed),
        }
    }

    pub fn output_sample_rate(&self) -> u32 {
        self.output_sample_rate.load(Ordering::Relaxed)
    }

    pub fn output_channels(&self) -> u32 {
        self.output_channels.load(Ordering::Relaxed)
    }

    pub fn output_device_name(&self) -> String {
        self.output_device_name.read().clone()
    }

    /// True if the active Windows output appears to be a Bluetooth Hands-Free / mono call-mode endpoint.
    pub fn is_call_mode_output(&self) -> bool {
        let name = self.output_device_name.read().to_ascii_lowercase();
        let ch = self.output_channels.load(Ordering::Relaxed);
        let sr = self.output_sample_rate.load(Ordering::Relaxed);
        name.contains("hands-free")
            || name.contains("hfp")
            || (ch > 0 && ch < 2)
            || (sr > 0 && sr <= 16_000)
    }
}

/// Manages the WASAPI playback stream and accepts interleaved PCM-16LE frames per track.
pub struct AudioMixer {
    controls: Arc<AudioControls>,
    output_sample_rate: u32,
    game_prod: Mutex<HeapProd<f32>>,
    mic_prod: Mutex<HeapProd<f32>>,
    _stream: Stream,
}

impl AudioMixer {
    pub fn start(controls: Arc<AudioControls>) -> Result<Self, AudioError> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or(AudioError::NoOutputDevice)?;

        let device_name = device.name().unwrap_or_else(|_| "Default Output".to_string());
        let supported = device
            .default_output_config()
            .map_err(|e| AudioError::DeviceConfig(e.to_string()))?;

        let sample_rate = supported.sample_rate().0;
        let channels = supported.channels() as usize;
        let sample_format = supported.sample_format();
        controls.output_sample_rate.store(sample_rate, Ordering::Relaxed);
        controls.output_channels.store(channels as u32, Ordering::Relaxed);
        *controls.output_device_name.write() = device_name.clone();

        let rb_capacity = ((sample_rate as usize) * OUTPUT_CHANNELS * RING_BUFFER_MS) / 1000;
        let (game_prod, game_cons) = HeapRb::<f32>::new(rb_capacity).split();
        let (mic_prod, mic_cons) = HeapRb::<f32>::new(rb_capacity).split();

        let config = StreamConfig {
            channels: supported.channels(),
            sample_rate: supported.sample_rate(),
            buffer_size: cpal::BufferSize::Default,
        };

        let controls_cb = Arc::clone(&controls);
        let stream = match sample_format {
            SampleFormat::F32 => build_output_stream::<f32>(
                &device,
                &config,
                channels,
                sample_rate,
                game_cons,
                mic_cons,
                controls_cb,
            )?,
            SampleFormat::I16 => build_output_stream::<i16>(
                &device,
                &config,
                channels,
                sample_rate,
                game_cons,
                mic_cons,
                controls_cb,
            )?,
            SampleFormat::U16 => build_output_stream::<u16>(
                &device,
                &config,
                channels,
                sample_rate,
                game_cons,
                mic_cons,
                controls_cb,
            )?,
            other => {
                return Err(AudioError::DeviceConfig(format!(
                    "unsupported sample format: {other:?}"
                )));
            }
        };

        stream
            .play()
            .map_err(|e| AudioError::PlayStream(e.to_string()))?;

        info!(
            "[INFO] Audio mixer started on '{device_name}' ({sample_rate}Hz, {channels}ch, {sample_format:?})"
        );

        Ok(Self {
            controls,
            output_sample_rate: sample_rate,
            game_prod: Mutex::new(game_prod),
            mic_prod: Mutex::new(mic_prod),
            _stream: stream,
        })
    }

    pub fn push_pcm_s16le(
        &self,
        track: AudioTrack,
        bytes: &[u8],
        src_sample_rate: u32,
        src_channels: u16,
    ) {
        if src_channels == 0 || src_sample_rate == 0 || bytes.len() < 2 {
            return;
        }
        let sample_count = bytes.len() / 2;
        let frame_count = sample_count / (src_channels as usize);
        if frame_count == 0 {
            return;
        }

        // Convert incoming PCM-16LE into stereo interleaved f32.
        let mut stereo = Vec::with_capacity(frame_count * OUTPUT_CHANNELS);
        for f in 0..frame_count {
            let base = f * (src_channels as usize) * 2;
            let left = i16::from_le_bytes([bytes[base], bytes[base + 1]]) as f32 / 32768.0;
            let right = if src_channels >= 2 {
                i16::from_le_bytes([bytes[base + 2], bytes[base + 3]]) as f32 / 32768.0
            } else {
                left
            };
            stereo.push(left);
            stereo.push(right);
        }

        // Linear resample if source sample rate differs from WASAPI output rate.
        let resampled = if src_sample_rate != self.output_sample_rate {
            resample_stereo_linear(&stereo, src_sample_rate, self.output_sample_rate)
        } else {
            stereo
        };

        let prod_lock = match track {
            AudioTrack::Game => &self.game_prod,
            AudioTrack::Mic => &self.mic_prod,
        };
        let mut prod = prod_lock.lock();
        // Always push an even (L/R frame-aligned) sample count to prevent permanent channel swap.
        let max_even = prod.vacant_len() & !1;
        let to_write = resampled.len().min(max_even);
        if to_write > 0 {
            let _ = prod.push_slice(&resampled[..to_write]);
        }
        let occupied = prod.occupied_len() as u32;
        match track {
            AudioTrack::Game => self.controls.game_buf_samples.store(occupied, Ordering::Relaxed),
            AudioTrack::Mic => self.controls.mic_buf_samples.store(occupied, Ordering::Relaxed),
        }
    }

    pub fn controls(&self) -> Arc<AudioControls> {
        Arc::clone(&self.controls)
    }
}

fn build_output_stream<T>(
    device: &cpal::Device,
    config: &StreamConfig,
    channels: usize,
    sample_rate: u32,
    mut game_cons: HeapCons<f32>,
    mut mic_cons: HeapCons<f32>,
    controls: Arc<AudioControls>,
) -> Result<Stream, AudioError>
where
    T: cpal::SizedSample + cpal::FromSample<f32>,
{
    let max_samples = ((sample_rate as usize) * OUTPUT_CHANNELS * MAX_BUFFER_MS) / 1000;
    let trim_to_samples = ((sample_rate as usize) * OUTPUT_CHANNELS * TRIM_TO_MS) / 1000;

    device
        .build_output_stream(
            config,
            move |data: &mut [T], _| {
                // Drift guard: if either ring buffer accumulates too much latency, skip ahead.
                let game_occ = game_cons.occupied_len();
                if game_occ > max_samples {
                    let drop_n = (game_occ - trim_to_samples) & !1;
                    game_cons.skip(drop_n);
                }
                let mic_occ = mic_cons.occupied_len();
                if mic_occ > max_samples {
                    let drop_n = (mic_occ - trim_to_samples) & !1;
                    mic_cons.skip(drop_n);
                }

                let game_gain = if controls.is_muted(AudioTrack::Game) {
                    0.0
                } else {
                    controls.gain(AudioTrack::Game)
                };
                let mic_gain = if controls.is_muted(AudioTrack::Mic) {
                    0.0
                } else {
                    controls.gain(AudioTrack::Mic)
                };

                let frames = data.len() / channels.max(1);
                let mut g_peak = 0.0f32;
                let mut m_peak = 0.0f32;
                for f in 0..frames {
                    let g_l = game_cons.try_pop().unwrap_or(0.0) * game_gain;
                    let g_r = game_cons.try_pop().unwrap_or(0.0) * game_gain;
                    let m_l = mic_cons.try_pop().unwrap_or(0.0) * mic_gain;
                    let m_r = mic_cons.try_pop().unwrap_or(0.0) * mic_gain;

                    g_peak = g_peak.max(g_l.abs().max(g_r.abs()));
                    m_peak = m_peak.max(m_l.abs().max(m_r.abs()));

                    let out_l = soft_limit(g_l + m_l);
                    let out_r = soft_limit(g_r + m_r);

                    let base = f * channels;
                    if channels >= 2 {
                        data[base] = T::from_sample(out_l);
                        data[base + 1] = T::from_sample(out_r);
                        for ch in 2..channels {
                            data[base + ch] = T::from_sample(0.0);
                        }
                    } else if channels == 1 {
                        data[base] = T::from_sample((out_l + out_r) * 0.5);
                    }
                }

                let dt_secs = frames as f32 / sample_rate.max(1) as f32;
                controls.update_peak_dt(AudioTrack::Game, g_peak, dt_secs);
                controls.update_peak_dt(AudioTrack::Mic, m_peak, dt_secs);
                controls
                    .game_buf_samples
                    .store(game_cons.occupied_len() as u32, Ordering::Relaxed);
                controls
                    .mic_buf_samples
                    .store(mic_cons.occupied_len() as u32, Ordering::Relaxed);
            },
            |err| warn!("[WARN] Audio output stream error: {err}"),
            None,
        )
        .map_err(|e| AudioError::BuildStream(e.to_string()))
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

fn resample_stereo_linear(input: &[f32], src_rate: u32, dst_rate: u32) -> Vec<f32> {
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
        let l = input[idx * 2] * (1.0 - frac) + input[next * 2] * frac;
        let r = input[idx * 2 + 1] * (1.0 - frac) + input[next * 2 + 1] * frac;
        out.push(l);
        out.push(r);
    }
    out
}
