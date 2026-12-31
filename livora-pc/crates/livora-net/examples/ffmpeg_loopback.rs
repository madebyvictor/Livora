//! End-to-end loopback sender that encodes a real H.264 Annex-B test pattern
//! with `ffmpeg` and streams it alongside real 48 kHz PCM game/mic audio over LVR1 TCP.
//!
//! Usage:
//!   cargo run -p livora-net --example ffmpeg_loopback -- [host:port] [seconds]

use livora_protocol::{
    read_packet, write_packet, AudioCodec, AudioTrackDescriptor, Packet, PacketType, SessionHello,
    DEFAULT_PORT, VIDEO_FLAG_KEYFRAME,
};
use std::f32::consts::TAU;
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, BufReader, BufWriter};
use tokio::net::TcpStream;
use tokio::process::Command;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let addr = std::env::args()
        .nth(1)
        .unwrap_or_else(|| format!("127.0.0.1:{DEFAULT_PORT}"));
    let duration_secs: u64 = std::env::args()
        .nth(2)
        .and_then(|s| s.parse().ok())
        .unwrap_or(10);

    let width = 1280u32;
    let height = 720u32;
    let fps = 60u32;

    println!("[INFO] Connecting to LVR1 receiver at {addr}...");
    let stream = TcpStream::connect(&addr).await?;
    stream.set_nodelay(true)?;
    let (r, w) = stream.into_split();
    let mut reader = BufReader::new(r);
    let mut writer = BufWriter::new(w);

    let hello = SessionHello {
        device_model: "FFmpeg-Loopback-RealH264".to_string(),
        android_sdk: 35,
        app_version: "2.0.0-alpha.1".to_string(),
        transport_mode: "usb".to_string(),
        capture_mode: "screen".to_string(),
        video_mime: "video/avc".to_string(),
        width,
        height,
        fps,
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
    write_packet(&mut writer, &Packet::json(PacketType::SessionHello, 0, &hello)?).await?;

    // Background reader to echo PING -> PONG and print ACK/CONTROL.
    let (pong_tx, mut pong_rx) = tokio::sync::mpsc::channel::<Packet>(16);
    tokio::spawn(async move {
        while let Ok(pkt) = read_packet(&mut reader).await {
            match pkt.header.packet_type {
                PacketType::SessionAck => {
                    println!("[INFO] ACK: {}", String::from_utf8_lossy(&pkt.payload));
                }
                PacketType::Control => {
                    println!("[INFO] CONTROL: {}", String::from_utf8_lossy(&pkt.payload));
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

    println!("[INFO] Spawning ffmpeg H.264 Annex-B encoder ({width}x{height}@{fps}fps, {duration_secs}s)...");
    let mut child = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-re",
            "-f",
            "lavfi",
            "-i",
            &format!("testsrc2=size={width}x{height}:rate={fps}:duration={duration_secs}"),
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-tune",
            "zerolatency",
            "-profile:v",
            "baseline",
            "-pix_fmt",
            "yuv420p",
            "-g",
            "60",
            "-b:v",
            "4000k",
            "-f",
            "h264",
            "pipe:1",
        ])
        .stdout(Stdio::piped())
        .spawn()?;

    let mut stdout = child.stdout.take().expect("missing ffmpeg stdout");
    let start = Instant::now();
    let mut chunk = vec![0u8; 64 * 1024];
    let mut audio_ticker = tokio::time::interval(Duration::from_millis(20));
    let mut game_phase = 0.0f32;
    let mut mic_phase = 0.0f32;
    let mut video_bytes = 0usize;
    let mut video_chunks = 0usize;
    let mut audio_packets = 0usize;

    loop {
        tokio::select! {
            Some(pong) = pong_rx.recv() => {
                write_packet(&mut writer, &pong).await?;
            }
            _ = audio_ticker.tick() => {
                let frames = 960usize; // 20ms @ 48kHz
                let pts_us = start.elapsed().as_micros() as u64;
                // Gentle stereo 440Hz game tone
                let mut game_pcm = Vec::with_capacity(frames * 4);
                for _ in 0..frames {
                    let s = (game_phase.sin() * 0.08 * 32767.0) as i16;
                    game_phase = (game_phase + TAU * 440.0 / 48_000.0) % TAU;
                    game_pcm.extend_from_slice(&s.to_le_bytes());
                    game_pcm.extend_from_slice(&s.to_le_bytes());
                }
                let gpkt = Packet::new(PacketType::AudioGame, AudioCodec::PcmS16Le.to_flags(), pts_us, game_pcm)?;
                write_packet(&mut writer, &gpkt).await?;

                // Very quiet mono 660Hz mic tone
                let mut mic_pcm = Vec::with_capacity(frames * 2);
                for _ in 0..frames {
                    let s = (mic_phase.sin() * 0.03 * 32767.0) as i16;
                    mic_phase = (mic_phase + TAU * 660.0 / 48_000.0) % TAU;
                    mic_pcm.extend_from_slice(&s.to_le_bytes());
                }
                let mpkt = Packet::new(PacketType::AudioMic, AudioCodec::PcmS16Le.to_flags(), pts_us, mic_pcm)?;
                write_packet(&mut writer, &mpkt).await?;
                audio_packets += 2;
            }
            n = stdout.read(&mut chunk) => {
                let n = n?;
                if n == 0 {
                    break;
                }
                let pts_us = start.elapsed().as_micros() as u64;
                let pkt = Packet::new(
                    PacketType::VideoFrame,
                    VIDEO_FLAG_KEYFRAME,
                    pts_us,
                    chunk[..n].to_vec(),
                )?;
                write_packet(&mut writer, &pkt).await?;
                video_bytes += n;
                video_chunks += 1;
            }
        }
    }

    let _ = child.wait().await;
    write_packet(&mut writer, &Packet::new(PacketType::Eos, 0, start.elapsed().as_micros() as u64, vec![])?).await?;
    println!(
        "[PASS] Sent {video_chunks} video chunks ({:.2} MB) and {audio_packets} audio packets",
        video_bytes as f64 / (1024.0 * 1024.0)
    );
    Ok(())
}
