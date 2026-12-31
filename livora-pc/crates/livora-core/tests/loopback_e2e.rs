//! End-to-end integration test driving `ReceiverEngine` with a real
//! `ffmpeg`-encoded H.264 Annex-B 720p60 stream + dual 48 kHz PCM audio tracks
//! over LVR1 TCP on localhost, echoing PING -> PONG to measure real RTT.

use livora_core::{ConnectionState, ReceiverEngine};
use livora_protocol::{
    read_packet, write_packet, AudioCodec, AudioTrackDescriptor, Packet, PacketType, SessionHello,
    VIDEO_FLAG_KEYFRAME,
};
use livora_video::ffmpeg_available;
use std::f32::consts::TAU;
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, BufReader, BufWriter};
use tokio::net::TcpStream;
use tokio::process::Command;

#[test]
fn e2e_real_h264_dual_audio_and_rtt() {
    if !ffmpeg_available() {
        eprintln!("[WARN] Skipping e2e test: ffmpeg not found on PATH");
        return;
    }

    let port = 19879u16;
    let mut engine = ReceiverEngine::new();
    engine.start(port, true);

    // Wait briefly for listener bind
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if matches!(engine.telemetry().state, ConnectionState::Listening(_)) {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(
        matches!(engine.telemetry().state, ConnectionState::Listening(_)),
        "receiver failed to bind port {port}: {:?}",
        engine.telemetry().state
    );

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();

    rt.block_on(async move {
        let stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        stream.set_nodelay(true).unwrap();
        let (r, w) = stream.into_split();
        let mut reader = BufReader::new(r);
        let mut writer = BufWriter::new(w);

        let hello = SessionHello {
            device_model: "E2E-RealH264".to_string(),
            android_sdk: 35,
            app_version: "2.0.0-alpha.1".to_string(),
            transport_mode: "usb".to_string(),
            capture_mode: "screen".to_string(),
            video_mime: "video/avc".to_string(),
            width: 1280,
            height: 720,
            fps: 60,
            game_audio: AudioTrackDescriptor {
                enabled: true,
                codec: AudioCodec::PcmS16Le,
                sample_rate: 48_000,
                channels: 2,
            },
            mic_audio: AudioTrackDescriptor {
                enabled: true,
                codec: AudioCodec::PcmS16Le,
                sample_rate: 48_000,
                channels: 1,
            },
            camera_capabilities: None,
            color_standard: Some("bt709".to_string()),
            color_range: Some("limited".to_string()),
        };
        write_packet(&mut writer, &Packet::json(PacketType::SessionHello, 0, &hello).unwrap())
            .await
            .unwrap();

        let (pong_tx, mut pong_rx) = tokio::sync::mpsc::channel::<Packet>(16);
        let got_ack = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let got_ack_rx = std::sync::Arc::clone(&got_ack);
        tokio::spawn(async move {
            while let Ok(pkt) = read_packet(&mut reader).await {
                match pkt.header.packet_type {
                    PacketType::SessionAck => {
                        got_ack_rx.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                    PacketType::Ping if pkt.payload.len() == 8 => {
                        let echoed = u64::from_be_bytes([
                            pkt.payload[0], pkt.payload[1], pkt.payload[2], pkt.payload[3],
                            pkt.payload[4], pkt.payload[5], pkt.payload[6], pkt.payload[7],
                        ]);
                        let _ = pong_tx.try_send(Packet::pong(echoed));
                    }
                    _ => {}
                }
            }
        });

        let mut child = Command::new("ffmpeg")
            .args([
                "-hide_banner", "-loglevel", "error",
                "-re",
                "-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=60:duration=4",
                "-c:v", "libx264", "-preset", "ultrafast", "-tune", "zerolatency",
                "-profile:v", "baseline", "-pix_fmt", "yuv420p", "-g", "30",
                "-b:v", "3000k", "-f", "h264", "pipe:1",
            ])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();

        let mut stdout = child.stdout.take().unwrap();
        let start = Instant::now();
        let mut buf = vec![0u8; 64 * 1024];
        let mut audio_tick = tokio::time::interval(Duration::from_millis(20));
        let mut phase = 0.0f32;

        loop {
            tokio::select! {
                Some(pong) = pong_rx.recv() => {
                    let _ = write_packet(&mut writer, &pong).await;
                }
                _ = audio_tick.tick() => {
                    let frames = 960usize;
                    let mut g = Vec::with_capacity(frames * 4);
                    let mut m = Vec::with_capacity(frames * 2);
                    for _ in 0..frames {
                        let s = (phase.sin() * 0.05 * 32767.0) as i16;
                        phase = (phase + TAU * 440.0 / 48_000.0) % TAU;
                        g.extend_from_slice(&s.to_le_bytes());
                        g.extend_from_slice(&s.to_le_bytes());
                        m.extend_from_slice(&s.to_le_bytes());
                    }
                    let pts = start.elapsed().as_micros() as u64;
                    let _ = write_packet(&mut writer, &Packet::new(PacketType::AudioGame, AudioCodec::PcmS16Le.to_flags(), pts, g).unwrap()).await;
                    let _ = write_packet(&mut writer, &Packet::new(PacketType::AudioMic, AudioCodec::PcmS16Le.to_flags(), pts, m).unwrap()).await;
                }
                n = stdout.read(&mut buf) => {
                    let n = n.unwrap();
                    if n == 0 { break; }
                    let pts = start.elapsed().as_micros() as u64;
                    let _ = write_packet(&mut writer, &Packet::new(PacketType::VideoFrame, VIDEO_FLAG_KEYFRAME, pts, buf[..n].to_vec()).unwrap()).await;
                }
            }
        }
        let _ = child.wait().await;
        // Let receiver flush final frames & ping sample
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(got_ack.load(std::sync::atomic::Ordering::Relaxed), "never received SESSION_ACK");
    });

    // Check decoded frame & real measured telemetry
    let slot_arc = engine.frame_slot();
    let gen = slot_arc.lock().generation;
    let snap = engine.telemetry();
    println!(
        "[PASS] E2E Telemetry: state={:?} backend={} codec={} res={}x{} dec_gen={} rx_fps={:.1} dec_fps={:.1} bitrate={}kbps rtt={:.2}ms audio={}",
        snap.state, snap.decoder_backend, snap.codec, snap.width, snap.height,
        gen, snap.rx_fps, snap.decode_fps, snap.bitrate_kbps, snap.rtt_ms, snap.audio_status
    );
    assert!(gen > 0, "expected at least 1 decoded NV12 frame");
    assert_eq!(snap.width, 1280);
    assert_eq!(snap.height, 720);
    assert!(snap.rtt_ms > 0.0, "expected real measured RTT > 0ms");

    engine.stop();
}
