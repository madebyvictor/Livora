//! Async TCP receiver for LVR1 streams over USB (`adb reverse`) or Wi-Fi LAN.

pub mod usb_watcher;

use livora_protocol::{
    read_packet, write_packet, AudioCodec, ControlMessage, Packet, PacketType, ProtocolError,
    SessionAck, SessionHello,
};
pub use usb_watcher::{
    locate_adb, locate_bundled_apk, parse_adb_devices, run_usb_watcher, AdbDeviceEntry,
    UsbDeviceState,
};
use socket2::SockRef;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use thiserror::Error;
use tokio::io::{BufReader, BufWriter};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};
use tracing::{info, warn};

const RECV_BUF_BYTES: usize = 2 * 1024 * 1024;
const PING_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Debug, Error)]
pub enum NetError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("protocol error: {0}")]
    Protocol(#[from] ProtocolError),
    #[error("adb command failed: {0}")]
    Adb(String),
}

#[derive(Debug, Clone)]
pub enum NetEvent {
    Listening(SocketAddr),
    ClientConnected(SocketAddr),
    SessionStarted(SessionHello),
    VideoConfig {
        data: Vec<u8>,
        pts_us: u64,
    },
    VideoFrame {
        data: Vec<u8>,
        pts_us: u64,
        is_keyframe: bool,
    },
    AudioGame {
        data: Vec<u8>,
        pts_us: u64,
        codec: AudioCodec,
    },
    AudioMic {
        data: Vec<u8>,
        pts_us: u64,
        codec: AudioCodec,
    },
    RttUpdated {
        rtt_ms: f32,
    },
    ClientDisconnected {
        reason: String,
    },
}

#[derive(Debug, Clone)]
pub enum NetCommand {
    RequestKeyframe,
    SetBitrate { bps: u32 },
    Control(ControlMessage),
    DisconnectClient,
}

#[derive(Debug, Default)]
pub struct NetCounters {
    pub bytes_received: AtomicU64,
    pub video_frames_received: AtomicU64,
    pub audio_game_packets: AtomicU64,
    pub audio_mic_packets: AtomicU64,
    pub rtt_us: AtomicU64,
    pub connected: AtomicBool,
}

#[derive(Debug, Clone)]
pub struct LocalInterfaceIp {
    pub name: String,
    pub ip: String,
}

/// Enumerate real non-loopback IPv4 addresses on this machine.
pub fn list_local_ipv4() -> Vec<LocalInterfaceIp> {
    let mut out = Vec::new();
    if let Ok(ifas) = local_ip_address::list_afinet_netifas() {
        for (name, ip) in ifas {
            if let std::net::IpAddr::V4(v4) = ip {
                if !v4.is_loopback() && !v4.is_link_local() {
                    out.push(LocalInterfaceIp {
                        name,
                        ip: v4.to_string(),
                    });
                }
            }
        }
    }
    out
}

/// Run real `adb reverse tcp:<port> tcp:<port>` using bundled or system `adb`.
pub async fn setup_adb_reverse(port: u16) -> Result<String, NetError> {
    let adb_path = locate_adb().await.ok_or_else(|| {
        NetError::Adb(
            "adb not found (place adb.exe beside executable or install platform-tools)".to_string(),
        )
    })?;
    let mut devices_cmd = tokio::process::Command::new(&adb_path);
    devices_cmd.arg("devices");
    #[cfg(windows)]
    devices_cmd.creation_flags(0x0800_0000);
    let devices_out = devices_cmd
        .output()
        .await
        .map_err(|e| NetError::Adb(format!("adb failed to launch: {e}")))?;

    if !devices_out.status.success() {
        let stderr = String::from_utf8_lossy(&devices_out.stderr);
        return Err(NetError::Adb(format!("adb devices failed: {}", stderr.trim())));
    }

    let devices_text = String::from_utf8_lossy(&devices_out.stdout);
    let attached: Vec<&str> = devices_text
        .lines()
        .skip(1)
        .filter(|l| l.ends_with("\tdevice"))
        .collect();

    if attached.is_empty() {
        return Err(NetError::Adb(
            "No authorized Android device attached via USB (check USB debugging)".to_string(),
        ));
    }

    let spec = format!("tcp:{port}");
    let serial = attached[0].split('\t').next().unwrap_or("device");
    let mut rev_cmd = tokio::process::Command::new(&adb_path);
    rev_cmd.args(["-s", serial, "reverse", &spec, &spec]);
    #[cfg(windows)]
    rev_cmd.creation_flags(0x0800_0000);
    let rev_out = rev_cmd
        .output()
        .await
        .map_err(|e| NetError::Adb(format!("adb reverse failed to launch: {e}")))?;

    if !rev_out.status.success() {
        let stderr = String::from_utf8_lossy(&rev_out.stderr);
        return Err(NetError::Adb(format!("adb reverse failed: {}", stderr.trim())));
    }

    Ok(format!("USB tunnel ready on {serial} ({spec} -> {spec})"))
}

/// Run the TCP server loop until `shutdown_rx` becomes true.
pub async fn run_server(
    bind_addr: SocketAddr,
    decoder_backend: String,
    event_tx: mpsc::Sender<NetEvent>,
    mut cmd_rx: mpsc::Receiver<NetCommand>,
    counters: Arc<NetCounters>,
    mut shutdown_rx: watch::Receiver<bool>,
) -> Result<(), NetError> {
    let listener = TcpListener::bind(bind_addr).await?;
    let local_addr = listener.local_addr()?;
    info!("[INFO] LVR1 server listening on {local_addr}");
    let _ = event_tx.send(NetEvent::Listening(local_addr)).await;

    loop {
        tokio::select! {
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    info!("[INFO] LVR1 server shutting down");
                    return Ok(());
                }
            }
            accepted = listener.accept() => {
                let (stream, peer) = match accepted {
                    Ok(v) => v,
                    Err(e) => {
                        warn!("[WARN] Accept error: {e}");
                        continue;
                    }
                };

                configure_socket(&stream);
                // Drain stale control commands left over from any previous session.
                while cmd_rx.try_recv().is_ok() {}
                info!("[INFO] Client connected from {peer}");
                counters.connected.store(true, Ordering::Relaxed);
                counters.rtt_us.store(0, Ordering::Relaxed);
                let _ = event_tx.send(NetEvent::ClientConnected(peer)).await;

                let reason = handle_client(
                    stream,
                    &decoder_backend,
                    &event_tx,
                    &mut cmd_rx,
                    &counters,
                    &mut shutdown_rx,
                ).await;

                counters.connected.store(false, Ordering::Relaxed);
                info!("[INFO] Client {peer} disconnected: {reason}");
                let _ = event_tx.send(NetEvent::ClientDisconnected { reason }).await;

                if *shutdown_rx.borrow() {
                    return Ok(());
                }
            }
        }
    }
}

fn configure_socket(stream: &TcpStream) {
    if let Err(e) = stream.set_nodelay(true) {
        warn!("[WARN] Failed to set TCP_NODELAY: {e}");
    }
    let sock = SockRef::from(stream);
    if let Err(e) = sock.set_recv_buffer_size(RECV_BUF_BYTES) {
        warn!("[WARN] Failed to set SO_RCVBUF: {e}");
    }
}

async fn handle_client(
    stream: TcpStream,
    decoder_backend: &str,
    event_tx: &mpsc::Sender<NetEvent>,
    cmd_rx: &mut mpsc::Receiver<NetCommand>,
    counters: &Arc<NetCounters>,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> String {
    let (read_half, write_half) = stream.into_split();
    let mut reader = BufReader::with_capacity(64 * 1024, read_half);
    let mut writer = BufWriter::with_capacity(16 * 1024, write_half);

    // Cancel-safe reader task: `read_packet` performs two sequential `read_exact` calls,
    // so running it outside `tokio::select!` prevents partial-read stream corruption.
    let (pkt_tx, mut pkt_rx) = mpsc::channel::<Result<Packet, ProtocolError>>(256);
    let reader_task = tokio::spawn(async move {
        loop {
            let res = read_packet(&mut reader).await;
            let is_err = res.is_err();
            if pkt_tx.send(res).await.is_err() || is_err {
                break;
            }
        }
    });

    let session_start = Instant::now();
    let mut last_activity = Instant::now();
    let idle_timeout = Duration::from_secs(10);
    let mut ping_ticker = tokio::time::interval(PING_INTERVAL);
    ping_ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    let reason = loop {
        tokio::select! {
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    break "server shutdown".to_string();
                }
            }
            cmd = cmd_rx.recv() => {
                match cmd {
                    Some(NetCommand::RequestKeyframe) => {
                        if let Ok(pkt) = Packet::json(PacketType::Control, 0, &ControlMessage::RequestKeyframe) {
                            if let Err(e) = write_packet(&mut writer, &pkt).await {
                                break format!("control write error: {e}");
                            }
                        }
                    }
                    Some(NetCommand::SetBitrate { bps }) => {
                        if let Ok(pkt) = Packet::json(PacketType::Control, 0, &ControlMessage::SetBitrate { bps }) {
                            if let Err(e) = write_packet(&mut writer, &pkt).await {
                                break format!("control write error: {e}");
                            }
                        }
                    }
                    Some(NetCommand::Control(msg)) => {
                        if let Ok(pkt) = Packet::json(PacketType::Control, 0, &msg) {
                            if let Err(e) = write_packet(&mut writer, &pkt).await {
                                break format!("control write error: {e}");
                            }
                        }
                    }
                    Some(NetCommand::DisconnectClient) => {
                        break "disconnected by user".to_string();
                    }
                    None => break "command channel closed".to_string(),
                }
            }
            _ = ping_ticker.tick() => {
                if last_activity.elapsed() > idle_timeout {
                    break "connection idle timeout (no response from phone)".to_string();
                }
                let now_us = session_start.elapsed().as_micros() as u64;
                let ping = Packet::ping(now_us);
                if let Err(e) = write_packet(&mut writer, &ping).await {
                    break format!("ping write error: {e}");
                }
            }
            maybe_pkt = pkt_rx.recv() => {
                let pkt = match maybe_pkt {
                    Some(Ok(p)) => p,
                    Some(Err(ProtocolError::Io(ref e))) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                        break "peer closed connection".to_string();
                    }
                    Some(Err(e)) => break format!("read error: {e}"),
                    None => break "reader closed".to_string(),
                };
                last_activity = Instant::now();

                let total_bytes = (livora_protocol::HEADER_LEN + pkt.payload.len()) as u64;
                counters.bytes_received.fetch_add(total_bytes, Ordering::Relaxed);

                match pkt.header.packet_type {
                    PacketType::SessionHello => {
                        match serde_json::from_slice::<SessionHello>(&pkt.payload) {
                            Ok(hello) => {
                                info!(
                                    "[INFO] SessionHello: {} {}x{}@{}fps ({}, {})",
                                    hello.device_model, hello.width, hello.height, hello.fps,
                                    hello.video_mime, hello.transport_mode
                                );
                                let ack = SessionAck {
                                    accepted: true,
                                    receiver_version: env!("CARGO_PKG_VERSION").to_string(),
                                    decoder_backend: decoder_backend.to_string(),
                                    supports_keyframe_request: true,
                                };
                                if let Ok(ack_pkt) = Packet::json(PacketType::SessionAck, 0, &ack) {
                                    let _ = write_packet(&mut writer, &ack_pkt).await;
                                }
                                let _ = event_tx.send(NetEvent::SessionStarted(hello)).await;
                                // Ask for a clean IDR immediately.
                                if let Ok(kf_pkt) = Packet::json(PacketType::Control, 0, &ControlMessage::RequestKeyframe) {
                                    let _ = write_packet(&mut writer, &kf_pkt).await;
                                }
                            }
                            Err(e) => {
                                warn!("[WARN] Invalid SessionHello JSON: {e}");
                            }
                        }
                    }
                    PacketType::VideoConfig => {
                        let _ = event_tx.send(NetEvent::VideoConfig {
                            data: pkt.payload,
                            pts_us: pkt.header.pts_us,
                        }).await;
                    }
                    PacketType::VideoFrame => {
                        counters.video_frames_received.fetch_add(1, Ordering::Relaxed);
                        let _ = event_tx.send(NetEvent::VideoFrame {
                            is_keyframe: pkt.header.is_keyframe(),
                            data: pkt.payload,
                            pts_us: pkt.header.pts_us,
                        }).await;
                    }
                    PacketType::AudioGame => {
                        if let Ok(codec) = AudioCodec::from_flags(pkt.header.flags) {
                            counters.audio_game_packets.fetch_add(1, Ordering::Relaxed);
                            let _ = event_tx.send(NetEvent::AudioGame {
                                data: pkt.payload,
                                pts_us: pkt.header.pts_us,
                                codec,
                            }).await;
                        }
                    }
                    PacketType::AudioMic => {
                        if let Ok(codec) = AudioCodec::from_flags(pkt.header.flags) {
                            counters.audio_mic_packets.fetch_add(1, Ordering::Relaxed);
                            let _ = event_tx.send(NetEvent::AudioMic {
                                data: pkt.payload,
                                pts_us: pkt.header.pts_us,
                                codec,
                            }).await;
                        }
                    }
                    PacketType::Ping => {
                        if pkt.payload.len() == 8 {
                            let echoed = u64::from_be_bytes([
                                pkt.payload[0], pkt.payload[1], pkt.payload[2], pkt.payload[3],
                                pkt.payload[4], pkt.payload[5], pkt.payload[6], pkt.payload[7],
                            ]);
                            let pong = Packet::pong(echoed);
                            let _ = write_packet(&mut writer, &pong).await;
                        }
                    }
                    PacketType::Pong => {
                        if pkt.payload.len() == 8 {
                            let sent_us = u64::from_be_bytes([
                                pkt.payload[0], pkt.payload[1], pkt.payload[2], pkt.payload[3],
                                pkt.payload[4], pkt.payload[5], pkt.payload[6], pkt.payload[7],
                            ]);
                            let now_us = session_start.elapsed().as_micros() as u64;
                            let rtt_us = now_us.saturating_sub(sent_us);
                            counters.rtt_us.store(rtt_us, Ordering::Relaxed);
                            let _ = event_tx.try_send(NetEvent::RttUpdated {
                                rtt_ms: rtt_us as f32 / 1000.0,
                            });
                        }
                    }
                    PacketType::Eos => {
                        break "end of stream".to_string();
                    }
                    PacketType::SessionAck | PacketType::Control => {
                        // Unexpected direction on receiver; ignore safely.
                    }
                }
            }
        }
    };

    reader_task.abort();
    reason
}
