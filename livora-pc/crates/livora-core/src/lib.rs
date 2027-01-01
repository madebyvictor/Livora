//! Session orchestrator connecting `livora-net`, `livora-video`, `livora-audio`,
//! `livora-spout` (M2), `livora-record` (M3), and `livora-vcam` (M4).
//!
//! All telemetry values are measured from live runtime events -- no hardcoded or mock values.

use livora_audio::{AudioControls, AudioMixer, AudioTrack};
use livora_net::{
    list_local_ipv4, run_server, run_usb_watcher, setup_adb_reverse, LocalInterfaceIp,
    NetCommand, NetCounters, NetEvent,
};
pub use livora_net::UsbDeviceState;
use livora_protocol::{
    AudioCodec, CameraCapabilities, ControlMessage, SessionHello, DEFAULT_PORT,
};
use livora_record::{
    default_recordings_dir, export_snapshot_to_mp4, EncodedReplayBuffer, Mp4Recorder,
    MultistreamEngine, RecordingAudioMixer, StreamTarget, TargetStatus,
};
use livora_spout::{SpoutSender, SpoutStatus, DEFAULT_SENDER_NAME};
use livora_vcam::{probe_status as probe_vcam_status, VcamStatus, VirtualCamPublisher};
use livora_video::{
    ffmpeg_available, parse_video_sps_dimensions, FfmpegNv12Decoder, Nv12Frame, VideoCodec,
};
use parking_lot::{Mutex, RwLock};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, watch};
use tracing::{info, warn};

const REPLAY_WINDOW_SECS: u64 = 60;
const REPLAY_MAX_BYTES: usize = 256 * 1024 * 1024; // 256 MiB ceiling

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionState {
    Stopped,
    Listening(String),
    Connected(String),
    Streaming,
    Error(String),
}

#[derive(Debug, Clone)]
pub struct TelemetrySnapshot {
    pub state: ConnectionState,
    pub device_model: String,
    pub transport_mode: String,
    pub capture_mode: String,
    pub codec: String,
    pub decoder_backend: String,
    pub width: u32,
    pub height: u32,
    pub target_fps: u32,
    pub rx_fps: f32,
    pub decode_fps: f32,
    pub bitrate_kbps: u32,
    pub rtt_ms: f32,
    pub decode_ms: f32,
    pub audio_game_buf_ms: f32,
    pub audio_mic_buf_ms: f32,
    pub audio_game_peak: f32,
    pub audio_mic_peak: f32,
    pub audio_output_hz: u32,
    pub game_audio_enabled: bool,
    pub mic_audio_enabled: bool,
    pub dropped_frames: u64,
    pub adb_status: String,
    pub usb_state: UsbDeviceState,
    pub auto_usb_enabled: bool,
    pub color_standard: String,
    pub color_range: String,
    pub audio_status: String,
    pub ffmpeg_ready: bool,
    // M2
    pub camera_caps: Option<CameraCapabilities>,
    pub spout: SpoutStatus,
    // M3
    pub is_recording: bool,
    pub recording_bytes: u64,
    pub recording_status: String,
    pub replay_buffered_secs: f32,
    pub replay_clips_saved: u64,
    pub replay_status: String,
    pub multistream_targets: Vec<TargetStatus>,
    // M4
    pub vcam: VcamStatus,
}

impl Default for TelemetrySnapshot {
    fn default() -> Self {
        let ffmpeg_ready = ffmpeg_available();
        Self {
            state: ConnectionState::Stopped,
            device_model: String::new(),
            transport_mode: String::new(),
            capture_mode: String::new(),
            codec: String::new(),
            decoder_backend: if ffmpeg_ready {
                "D3D11VA (ready)".to_string()
            } else {
                "NO FFMPEG".to_string()
            },
            width: 0,
            height: 0,
            target_fps: 0,
            rx_fps: 0.0,
            decode_fps: 0.0,
            bitrate_kbps: 0,
            rtt_ms: 0.0,
            decode_ms: 0.0,
            audio_game_buf_ms: 0.0,
            audio_mic_buf_ms: 0.0,
            audio_game_peak: 0.0,
            audio_mic_peak: 0.0,
            audio_output_hz: 0,
            game_audio_enabled: false,
            mic_audio_enabled: false,
            dropped_frames: 0,
            adb_status: String::new(),
            usb_state: UsbDeviceState::WaitingForPhone,
            auto_usb_enabled: true,
            color_standard: "bt709".to_string(),
            color_range: "limited".to_string(),
            audio_status: String::new(),
            ffmpeg_ready,
            camera_caps: None,
            spout: SpoutStatus::default(),
            is_recording: false,
            recording_bytes: 0,
            recording_status: String::new(),
            replay_buffered_secs: 0.0,
            replay_clips_saved: 0,
            replay_status: String::new(),
            multistream_targets: Vec::new(),
            vcam: probe_vcam_status(),
        }
    }
}

pub struct FrameSlot {
    pub frame: Option<Nv12Frame>,
    pub generation: u64,
    pub color_standard: String,
    pub color_range: String,
}

impl Default for FrameSlot {
    fn default() -> Self {
        Self {
            frame: None,
            generation: 0,
            color_standard: "bt709".to_string(),
            color_range: "limited".to_string(),
        }
    }
}

pub struct ReceiverEngine {
    telemetry: Arc<RwLock<TelemetrySnapshot>>,
    frame_slot: Arc<Mutex<FrameSlot>>,
    audio_controls: Arc<AudioControls>,
    spout_sender: Arc<Mutex<Option<SpoutSender>>>,
    vcam_publisher: Arc<Mutex<Option<VirtualCamPublisher>>>,
    replay_buffer: Arc<Mutex<EncodedReplayBuffer>>,
    mp4_recorder: Arc<Mutex<Mp4Recorder>>,
    multistream: Arc<Mutex<MultistreamEngine>>,
    cached_vcam_status: VcamStatus,
    net_cmd_tx: Option<mpsc::Sender<NetCommand>>,
    shutdown_tx: Option<watch::Sender<bool>>,
    auto_usb_tx: watch::Sender<bool>,
    worker: Option<JoinHandle<()>>,
    runtime: Arc<tokio::runtime::Runtime>,
    recordings_dir: PathBuf,
    port: u16,
}

impl ReceiverEngine {
    pub fn new() -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("failed to initialize tokio runtime");
        let (auto_usb_tx, _auto_usb_rx) = watch::channel(true);

        Self {
            telemetry: Arc::new(RwLock::new(TelemetrySnapshot::default())),
            frame_slot: Arc::new(Mutex::new(FrameSlot::default())),
            audio_controls: Arc::new(AudioControls::default()),
            spout_sender: Arc::new(Mutex::new(None)),
            vcam_publisher: Arc::new(Mutex::new(None)),
            replay_buffer: Arc::new(Mutex::new(EncodedReplayBuffer::new(
                REPLAY_WINDOW_SECS,
                REPLAY_MAX_BYTES,
            ))),
            mp4_recorder: Arc::new(Mutex::new(Mp4Recorder::new())),
            multistream: Arc::new(Mutex::new(MultistreamEngine::new())),
            cached_vcam_status: probe_vcam_status(),
            net_cmd_tx: None,
            shutdown_tx: None,
            auto_usb_tx,
            worker: None,
            runtime: Arc::new(runtime),
            recordings_dir: default_recordings_dir(),
            port: DEFAULT_PORT,
        }
    }

    pub fn set_auto_usb_enabled(&self, enabled: bool) {
        let _ = self.auto_usb_tx.send(enabled);
        self.telemetry.write().auto_usb_enabled = enabled;
    }

    pub fn auto_usb_enabled(&self) -> bool {
        *self.auto_usb_tx.borrow()
    }

    pub fn telemetry(&self) -> TelemetrySnapshot {
        let mut snap = self.telemetry.read().clone();
        snap.audio_game_buf_ms = self.audio_controls.buffer_fill_ms(AudioTrack::Game);
        snap.audio_mic_buf_ms = self.audio_controls.buffer_fill_ms(AudioTrack::Mic);
        snap.audio_game_peak = self.audio_controls.peak_level(AudioTrack::Game);
        snap.audio_mic_peak = self.audio_controls.peak_level(AudioTrack::Mic);
        snap.audio_output_hz = self.audio_controls.output_sample_rate();

        if let Some(sp) = self.spout_sender.lock().as_ref() {
            snap.spout = sp.status();
        } else {
            snap.spout = SpoutStatus::default();
        }

        {
            let rb = self.replay_buffer.lock();
            snap.replay_buffered_secs = rb.buffered_seconds();
            snap.replay_clips_saved = rb.clips_saved();
        }
        {
            let rec = self.mp4_recorder.lock();
            snap.is_recording = rec.is_recording();
            snap.recording_bytes = rec.bytes_written();
        }
        snap.multistream_targets = self.multistream.lock().statuses();

        if let Some(vc) = self.vcam_publisher.lock().as_ref() {
            snap.vcam = vc.status();
        } else {
            // Avoid querying Windows Registry 120x/sec on the UI thread.
            snap.vcam = self.cached_vcam_status.clone();
        }
        snap
    }

    pub fn audio_controls(&self) -> Arc<AudioControls> {
        Arc::clone(&self.audio_controls)
    }

    pub fn frame_slot(&self) -> Arc<Mutex<FrameSlot>> {
        Arc::clone(&self.frame_slot)
    }

    pub fn local_ips(&self) -> Vec<LocalInterfaceIp> {
        list_local_ipv4()
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn is_running(&self) -> bool {
        self.shutdown_tx.is_some()
    }

    pub fn recordings_dir(&self) -> &PathBuf {
        &self.recordings_dir
    }

    pub fn start(&mut self, port: u16, prefer_hw_decode: bool) {
        self.stop();
        self.port = port;

        let (event_tx, mut event_rx) = mpsc::channel::<NetEvent>(256);
        let (cmd_tx, cmd_rx) = mpsc::channel::<NetCommand>(32);
        let (shutdown_tx, shutdown_rx) = watch::channel(false);

        let counters = Arc::new(NetCounters::default());
        let bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port);

        let telemetry = Arc::clone(&self.telemetry);
        let frame_slot = Arc::clone(&self.frame_slot);
        let audio_controls = Arc::clone(&self.audio_controls);
        let spout_sender = Arc::clone(&self.spout_sender);
        let vcam_publisher = Arc::clone(&self.vcam_publisher);
        let replay_buffer = Arc::clone(&self.replay_buffer);
        let mp4_recorder = Arc::clone(&self.mp4_recorder);
        let multistream = Arc::clone(&self.multistream);
        let runtime = Arc::clone(&self.runtime);

        let decoded_frames = Arc::new(AtomicU64::new(0));
        let last_decode_ms_bits = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let last_backend = Arc::new(RwLock::new(if prefer_hw_decode {
            "D3D11VA".to_string()
        } else {
            "SW".to_string()
        }));

        let initial_backend = last_backend.read().clone();
        let server_counters = Arc::clone(&counters);
        let server_shutdown = shutdown_rx.clone();
        runtime.spawn(async move {
            if let Err(e) = run_server(
                bind_addr,
                initial_backend,
                event_tx,
                cmd_rx,
                server_counters,
                server_shutdown,
            )
            .await
            {
                warn!("[WARN] Server exited with error: {e}");
            }
        });

        // Automatic USB plug-and-play watcher (detects phone, sets up adb reverse, launches app).
        let (usb_status_tx, mut usb_status_rx) = watch::channel(UsbDeviceState::WaitingForPhone);
        let usb_enabled_rx = self.auto_usb_tx.subscribe();
        let usb_shutdown_rx = shutdown_rx.clone();
        runtime.spawn(async move {
            run_usb_watcher(port, usb_enabled_rx, usb_status_tx, usb_shutdown_rx).await;
        });

        let usb_telemetry = Arc::clone(&telemetry);
        let mut usb_fwd_shutdown = shutdown_rx.clone();
        runtime.spawn(async move {
            loop {
                tokio::select! {
                    changed = usb_fwd_shutdown.changed() => {
                        if changed.is_err() || *usb_fwd_shutdown.borrow() {
                            break;
                        }
                    }
                    changed = usb_status_rx.changed() => {
                        if changed.is_err() {
                            break;
                        }
                        let st = usb_status_rx.borrow().clone();
                        let mut t = usb_telemetry.write();
                        t.adb_status = st.short_status();
                        t.usb_state = st;
                    }
                }
            }
        });

        let decoded_frames_cb = Arc::clone(&decoded_frames);
        let last_decode_ms_cb = Arc::clone(&last_decode_ms_bits);
        let last_backend_cb = Arc::clone(&last_backend);
        let frame_slot_cb = Arc::clone(&frame_slot);
        let spout_cb = Arc::clone(&spout_sender);
        let vcam_cb = Arc::clone(&vcam_publisher);
        let cmd_tx_worker = cmd_tx.clone();

        let worker = std::thread::Builder::new()
            .name("livora-core-worker".to_string())
            .spawn(move || {
                let audio_mixer = match AudioMixer::start(Arc::clone(&audio_controls)) {
                    Ok(m) => {
                        telemetry.write().audio_status =
                            format!("WASAPI {}Hz", m.controls().output_sample_rate());
                        Some(m)
                    }
                    Err(e) => {
                        warn!("[WARN] Audio init failed: {e}");
                        telemetry.write().audio_status = format!("Error: {e}");
                        None
                    }
                };

                let mut decoder: Option<FfmpegNv12Decoder> = None;
                let mut current_hello: Option<SessionHello> = None;
                let mut waiting_for_resize_idr = false;
                let mut rec_audio_mixer = RecordingAudioMixer::new();
                let mut last_stats_tick = Instant::now();
                let mut prev_bytes = 0u64;
                let mut prev_rx_frames = 0u64;
                let mut prev_dec_frames = 0u64;

                let frame_cb: livora_video::FrameCallback = Arc::new(move |frame: Nv12Frame| {
                    decoded_frames_cb.fetch_add(1, Ordering::Relaxed);
                    last_decode_ms_cb.store(frame.decode_ms.to_bits(), Ordering::Relaxed);
                    *last_backend_cb.write() = frame.backend.as_str().to_string();

                    // M2 Spout2 output if enabled
                    if let Some(sp) = spout_cb.lock().as_mut() {
                        sp.publish_nv12(frame.width, frame.height, &frame.y, &frame.uv);
                    }
                    // M4 Virtual Camera SHM bridge if enabled
                    if let Some(vc) = vcam_cb.lock().as_mut() {
                        vc.publish_nv12(frame.width, frame.height, &frame.y, &frame.uv, frame.pts_us);
                    }

                    let mut slot = frame_slot_cb.lock();
                    slot.frame = Some(frame);
                    slot.generation = slot.generation.wrapping_add(1);
                });

                runtime.block_on(async move {
                    let mut stats_interval = tokio::time::interval(Duration::from_millis(500));
                    let mut worker_shutdown = shutdown_rx;

                    loop {
                        tokio::select! {
                            changed = worker_shutdown.changed() => {
                                if changed.is_err() || *worker_shutdown.borrow() {
                                    break;
                                }
                            }
                            _ = stats_interval.tick() => {
                                let dt = last_stats_tick.elapsed().as_secs_f32().max(0.001);
                                last_stats_tick = Instant::now();

                                let bytes = counters.bytes_received.load(Ordering::Relaxed);
                                let rx_f = counters.video_frames_received.load(Ordering::Relaxed);
                                let dec_f = decoded_frames.load(Ordering::Relaxed);
                                let rtt_us = counters.rtt_us.load(Ordering::Relaxed);

                                let d_bytes = bytes.saturating_sub(prev_bytes);
                                let d_rx = rx_f.saturating_sub(prev_rx_frames);
                                let d_dec = dec_f.saturating_sub(prev_dec_frames);
                                prev_bytes = bytes;
                                prev_rx_frames = rx_f;
                                prev_dec_frames = dec_f;

                                let mut t = telemetry.write();
                                t.bitrate_kbps = (((d_bytes as f32 * 8.0) / dt) / 1000.0) as u32;
                                t.rx_fps = d_rx as f32 / dt;
                                t.decode_fps = d_dec as f32 / dt;
                                t.rtt_ms = rtt_us as f32 / 1000.0;
                                t.decode_ms = f32::from_bits(last_decode_ms_bits.load(Ordering::Relaxed));
                                if decoder.is_some() {
                                    t.decoder_backend = last_backend.read().clone();
                                }
                            }
                            ev = event_rx.recv() => {
                                let Some(ev) = ev else { break; };
                                match ev {
                                    NetEvent::Listening(addr) => {
                                        telemetry.write().state = ConnectionState::Listening(addr.to_string());
                                    }
                                    NetEvent::ClientConnected(peer) => {
                                        let mut t = telemetry.write();
                                        t.state = ConnectionState::Connected(peer.to_string());
                                        t.dropped_frames = 0;
                                    }
                                    NetEvent::SessionStarted(hello) => {
                                        let codec = VideoCodec::from_mime(&hello.video_mime);
                                        {
                                            let mut rb = replay_buffer.lock();
                                            rb.clear();
                                            rb.set_codec(codec);
                                        }
                                        let color_std = hello
                                            .color_standard
                                            .clone()
                                            .unwrap_or_else(|| "bt709".to_string());
                                        let color_rng = hello
                                            .color_range
                                            .clone()
                                            .unwrap_or_else(|| "limited".to_string());
                                        {
                                            let mut slot = frame_slot.lock();
                                            slot.color_standard = color_std.clone();
                                            slot.color_range = color_rng.clone();
                                        }
                                        {
                                            let mut t = telemetry.write();
                                            t.state = ConnectionState::Streaming;
                                            t.device_model = hello.device_model.clone();
                                            t.transport_mode = hello.transport_mode.clone();
                                            t.capture_mode = hello.capture_mode.clone();
                                            t.codec = codec.as_str().to_string();
                                            t.color_standard = color_std;
                                            t.color_range = color_rng;
                                            t.width = hello.width;
                                            t.height = hello.height;
                                            t.target_fps = hello.fps;
                                            t.game_audio_enabled = hello.game_audio.enabled;
                                            t.mic_audio_enabled = hello.mic_audio.enabled;
                                            t.camera_caps = hello.camera_capabilities.clone();
                                        }
                                        // Stop previous decoder BEFORE spawning new size (clean live rotation!).
                                        let is_live_resize = current_hello.as_ref().is_some_and(|h| {
                                            h.width != hello.width || h.height != hello.height
                                        });
                                        waiting_for_resize_idr = is_live_resize;
                                        decoder = None;
                                        {
                                            let mut slot = frame_slot.lock();
                                            slot.frame = None;
                                            slot.generation = slot.generation.wrapping_add(1);
                                        }
                                        decoder = match FfmpegNv12Decoder::start(
                                            codec,
                                            hello.width,
                                            hello.height,
                                            prefer_hw_decode,
                                            Arc::clone(&frame_cb),
                                        ) {
                                            Ok(d) => {
                                                *last_backend.write() = d.backend().as_str().to_string();
                                                Some(d)
                                            }
                                            Err(e) => {
                                                warn!("[WARN] Failed to start decoder: {e}");
                                                telemetry.write().state = ConnectionState::Error(e.to_string());
                                                None
                                            }
                                        };
                                        current_hello = Some(hello);
                                    }
                                    NetEvent::VideoConfig { data, .. } => {
                                        // Trust actual H.264/HEVC SPS dimensions over stale SessionHello metadata
                                        // so the preview can never be squished or stride-corrupted on rotation.
                                        if let Some(h) = current_hello.as_mut() {
                                            let codec = VideoCodec::from_mime(&h.video_mime);
                                            if let Some((sps_w, sps_h)) =
                                                parse_video_sps_dimensions(codec, &data)
                                            {
                                                let need_restart = decoder
                                                    .as_ref()
                                                    .is_none_or(|d| d.dimensions() != (sps_w, sps_h));
                                                if need_restart {
                                                    info!(
                                                        "[INFO] {} SPS reports {}x{} (hello was {}x{}); aligning decoder",
                                                        codec.as_str(), sps_w, sps_h, h.width, h.height
                                                    );
                                                    h.width = sps_w;
                                                    h.height = sps_h;
                                                    {
                                                        let mut t = telemetry.write();
                                                        t.width = sps_w;
                                                        t.height = sps_h;
                                                    }
                                                    decoder = None;
                                                    {
                                                        let mut slot = frame_slot.lock();
                                                        slot.frame = None;
                                                        slot.generation =
                                                            slot.generation.wrapping_add(1);
                                                    }
                                                    decoder = match FfmpegNv12Decoder::start(
                                                        codec,
                                                        sps_w,
                                                        sps_h,
                                                        prefer_hw_decode,
                                                        Arc::clone(&frame_cb),
                                                    ) {
                                                        Ok(d) => {
                                                            *last_backend.write() =
                                                                d.backend().as_str().to_string();
                                                            Some(d)
                                                        }
                                                        Err(e) => {
                                                            warn!("[WARN] Failed to align decoder: {e}");
                                                            None
                                                        }
                                                    };
                                                }
                                            }
                                        }
                                        replay_buffer.lock().set_config(data.clone());
                                        mp4_recorder.lock().write_video(&data);
                                        multistream.lock().write_video(&data);
                                        if let Some(d) = decoder.as_mut() {
                                            d.set_codec_config(data);
                                        }
                                    }
                                    NetEvent::VideoFrame { data, pts_us, is_keyframe } => {
                                        if waiting_for_resize_idr {
                                            if !is_keyframe {
                                                continue;
                                            }
                                            waiting_for_resize_idr = false;
                                        }
                                        // M3 zero-reencode paths run straight on raw Annex-B bytes.
                                        replay_buffer.lock().push(data.clone(), pts_us, is_keyframe);
                                        mp4_recorder.lock().write_video(&data);
                                        multistream.lock().write_video(&data);

                                        if let Some(d) = decoder.as_mut() {
                                            if let Err(e) = d.push_frame(&data, pts_us, is_keyframe) {
                                                warn!("[WARN] Decoder push error: {e}");
                                                telemetry.write().dropped_frames += 1;
                                                let _ = cmd_tx_worker.try_send(NetCommand::RequestKeyframe);
                                            }
                                        }
                                    }
                                    NetEvent::AudioGame { data, pts_us, codec } => {
                                        if codec == AudioCodec::PcmS16Le {
                                            if let Some(h) = &current_hello {
                                                let ch = h.game_audio.channels;
                                                if let Some(mixer) = &audio_mixer {
                                                    mixer.push_pcm_s16le(
                                                        AudioTrack::Game,
                                                        &data,
                                                        h.game_audio.sample_rate,
                                                        ch,
                                                    );
                                                }
                                                let gain = audio_controls.gain(AudioTrack::Game);
                                                let muted = audio_controls.is_muted(AudioTrack::Game);
                                                rec_audio_mixer.push_game(&data, ch, gain, muted);
                                                if let Some(mixed) = rec_audio_mixer.drain_mixed_s16le() {
                                                    replay_buffer.lock().push_audio(mixed.clone(), pts_us);
                                                    mp4_recorder.lock().write_audio(&mixed);
                                                    multistream.lock().write_audio(&mixed);
                                                }
                                            }
                                        }
                                    }
                                    NetEvent::AudioMic { data, pts_us, codec } => {
                                        if codec == AudioCodec::PcmS16Le {
                                            if let Some(h) = &current_hello {
                                                let ch = h.mic_audio.channels;
                                                if let Some(mixer) = &audio_mixer {
                                                    mixer.push_pcm_s16le(
                                                        AudioTrack::Mic,
                                                        &data,
                                                        h.mic_audio.sample_rate,
                                                        ch,
                                                    );
                                                }
                                                let gain = audio_controls.gain(AudioTrack::Mic);
                                                let muted = audio_controls.is_muted(AudioTrack::Mic);
                                                rec_audio_mixer.push_mic(&data, ch, gain, muted);
                                                if let Some(mixed) = rec_audio_mixer.drain_mixed_s16le() {
                                                    replay_buffer.lock().push_audio(mixed.clone(), pts_us);
                                                    mp4_recorder.lock().write_audio(&mixed);
                                                    multistream.lock().write_audio(&mixed);
                                                }
                                            }
                                        }
                                    }
                                    NetEvent::RttUpdated { rtt_ms } => {
                                        telemetry.write().rtt_ms = rtt_ms;
                                    }
                                    NetEvent::ClientDisconnected { reason } => {
                                        info!("[INFO] Resetting decoder after disconnect: {reason}");
                                        decoder = None;
                                        current_hello = None;
                                        waiting_for_resize_idr = false;
                                        rec_audio_mixer.clear();
                                        mp4_recorder.lock().stop();
                                        multistream.lock().stop_all();
                                        last_decode_ms_bits.store(0, Ordering::Relaxed);
                                        {
                                            let mut slot = frame_slot.lock();
                                            slot.frame = None;
                                            slot.generation = slot.generation.wrapping_add(1);
                                        }
                                        let mut t = telemetry.write();
                                        t.state = ConnectionState::Listening(format!("0.0.0.0:{port}"));
                                        t.rx_fps = 0.0;
                                        t.decode_fps = 0.0;
                                        t.bitrate_kbps = 0;
                                        t.rtt_ms = 0.0;
                                        t.decode_ms = 0.0;
                                        t.width = 0;
                                        t.height = 0;
                                        t.target_fps = 0;
                                        t.codec.clear();
                                        t.device_model.clear();
                                        t.transport_mode.clear();
                                        t.capture_mode.clear();
                                        t.game_audio_enabled = false;
                                        t.mic_audio_enabled = false;
                                        t.dropped_frames = 0;
                                        t.color_standard = "bt709".to_string();
                                        t.color_range = "limited".to_string();
                                        t.camera_caps = None;
                                    }
                                }
                            }
                        }
                    }
                });
            })
            .expect("failed to spawn livora-core worker");

        self.net_cmd_tx = Some(cmd_tx);
        self.shutdown_tx = Some(shutdown_tx);
        self.worker = Some(worker);
    }

    pub fn stop(&mut self) {
        self.mp4_recorder.lock().stop();
        self.multistream.lock().stop_all();
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(true);
        }
        self.net_cmd_tx = None;
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
        let mut t = self.telemetry.write();
        t.state = ConnectionState::Stopped;
        t.rx_fps = 0.0;
        t.decode_fps = 0.0;
        t.bitrate_kbps = 0;
        t.rtt_ms = 0.0;
        t.decode_ms = 0.0;
    }

    // ---- M1/M2 Control Channel ----

    pub fn send_control(&self, msg: ControlMessage) {
        if let Some(tx) = &self.net_cmd_tx {
            let _ = tx.try_send(NetCommand::Control(msg));
        }
    }

    pub fn request_keyframe(&self) {
        self.send_control(ControlMessage::RequestKeyframe);
    }

    pub fn set_bitrate(&self, bps: u32) {
        self.send_control(ControlMessage::SetBitrate { bps });
    }

    // ---- M2 Spout2 ----

    pub fn set_spout_enabled(&self, enabled: bool) {
        let mut guard = self.spout_sender.lock();
        if enabled {
            if guard.is_none() {
                match SpoutSender::start(DEFAULT_SENDER_NAME) {
                    Ok(s) => *guard = Some(s),
                    Err(e) => warn!("[WARN] Spout2 failed to start: {e}"),
                }
            }
        } else {
            *guard = None;
        }
    }

    // ---- M3 Record / 60s Instant Replay / Multistream ----

    pub fn toggle_recording(&self) {
        let mut rec = self.mp4_recorder.lock();
        if rec.is_recording() {
            if let Some(path) = rec.stop() {
                self.telemetry.write().recording_status = format!("Saved {}", path.display());
            }
        } else {
            let t = self.telemetry.read().clone();
            let codec = VideoCodec::from_mime(if t.codec == "HEVC" { "video/hevc" } else { "video/avc" });
            let fps = t.target_fps.max(30);
            let has_audio = t.game_audio_enabled || t.mic_audio_enabled;
            match rec.start_with_audio(&self.recordings_dir, codec, fps, has_audio) {
                Ok(p) => {
                    let mode_label = if has_audio { "video+AAC" } else { "video-only" };
                    self.telemetry.write().recording_status = format!(
                        "Recording ({mode_label}) {}",
                        p.file_name().unwrap_or_default().to_string_lossy()
                    );
                }
                Err(e) => {
                    self.telemetry.write().recording_status = format!("Error: {e}");
                }
            }
        }
    }

    pub fn save_replay_clip(&self) {
        let fps = self.telemetry.read().target_fps.max(30);
        let dir = self.recordings_dir.clone();
        let rb = Arc::clone(&self.replay_buffer);
        let telemetry = Arc::clone(&self.telemetry);
        telemetry.write().replay_status = "Exporting clip...".to_string();

        std::thread::spawn(move || {
            // Snapshot under lock, release immediately, then run blocking ffmpeg export lock-free.
            let snapshot = rb.lock().snapshot_with_audio();
            let res = match snapshot {
                Some((codec, _cfg, raw_video, raw_audio)) => {
                    match export_snapshot_to_mp4(codec, fps, &raw_video, &raw_audio, &dir) {
                        Ok(path) => {
                            rb.lock().record_clip_saved();
                            Ok(path)
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err(livora_record::RecordError::EmptyReplay),
            };
            let msg = match res {
                Ok(path) => format!("Saved {}", path.file_name().unwrap_or_default().to_string_lossy()),
                Err(e) => format!("Error: {e}"),
            };
            telemetry.write().replay_status = msg;
        });
    }

    pub fn start_multistream(&self, targets: Vec<StreamTarget>) {
        let t = self.telemetry.read().clone();
        let codec = VideoCodec::from_mime(if t.codec == "HEVC" { "video/hevc" } else { "video/avc" });
        let fps = t.target_fps.max(30);
        let has_audio = t.game_audio_enabled || t.mic_audio_enabled;
        self.multistream
            .lock()
            .start_targets_with_audio(&targets, codec, fps, has_audio);
    }

    pub fn stop_multistream(&self) {
        self.multistream.lock().stop_all();
    }

    // ---- M4 Virtual Camera ----

    pub fn set_vcam_enabled(&self, enabled: bool) {
        let mut guard = self.vcam_publisher.lock();
        if enabled {
            if guard.is_none() {
                match VirtualCamPublisher::start() {
                    Ok(p) => *guard = Some(p),
                    Err(e) => warn!("[WARN] VirtualCam bridge failed: {e}"),
                }
            }
        } else {
            *guard = None;
        }
    }

    // ---- ADB Helper ----

    pub fn trigger_adb_reverse(&self) {
        let port = self.port;
        let telemetry = Arc::clone(&self.telemetry);
        telemetry.write().adb_status = "Setting up adb reverse...".to_string();
        self.runtime.spawn(async move {
            let msg = match setup_adb_reverse(port).await {
                Ok(ok) => ok,
                Err(e) => format!("Error: {e}"),
            };
            telemetry.write().adb_status = msg;
        });
    }
}

impl Drop for ReceiverEngine {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Default for ReceiverEngine {
    fn default() -> Self {
        Self::new()
    }
}
