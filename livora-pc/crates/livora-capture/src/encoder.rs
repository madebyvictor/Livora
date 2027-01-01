//! Real hardware video encoder probe & FFmpeg command builder.

use crate::config::CaptureSourceKind;
use crate::win32_sys::MonitorInfo;
use std::path::Path;
use std::process::{Command, Stdio};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncoderInfo {
    pub id: String,
    pub label: String,
    pub is_hardware: bool,
}

#[derive(Debug, Clone)]
pub struct EncoderProbeResult {
    pub ffmpeg_ready: bool,
    pub has_ddagrab: bool,
    pub encoders: Vec<EncoderInfo>,
    pub recommended_id: String,
}

impl Default for EncoderProbeResult {
    fn default() -> Self {
        Self {
            ffmpeg_ready: false,
            has_ddagrab: false,
            encoders: Vec::new(),
            recommended_id: "libx264".to_string(),
        }
    }
}

/// Probe real installed FFmpeg encoders & DXGI `ddagrab` filter support.
pub fn probe_encoders() -> EncoderProbeResult {
    let mut enc_cmd = Command::new("ffmpeg");
    enc_cmd
        .args(["-hide_banner", "-encoders"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    enc_cmd.creation_flags(CREATE_NO_WINDOW);

    let Ok(out) = enc_cmd.output() else {
        return EncoderProbeResult::default();
    };
    if !out.status.success() {
        return EncoderProbeResult::default();
    }
    let text = String::from_utf8_lossy(&out.stdout);

    let candidates = [
        ("h264_nvenc", "NVIDIA NVENC (H.264)", true),
        ("h264_amf", "AMD AMF (H.264)", true),
        ("h264_qsv", "Intel QuickSync (H.264)", true),
        ("libx264", "CPU x264 (Fallback)", false),
    ];

    let mut found = Vec::new();
    for (id, label, is_hw) in candidates {
        if text.contains(id) {
            found.push(EncoderInfo {
                id: id.to_string(),
                label: label.to_string(),
                is_hardware: is_hw,
            });
        }
    }

    let recommended_id = found
        .first()
        .map(|e| e.id.clone())
        .unwrap_or_else(|| "libx264".to_string());

    // Probe ddagrab (Windows DXGI Desktop Duplication filter)
    let mut flt_cmd = Command::new("ffmpeg");
    flt_cmd
        .args(["-hide_banner", "-filters"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    flt_cmd.creation_flags(CREATE_NO_WINDOW);
    let has_ddagrab = flt_cmd
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains("ddagrab"))
        .unwrap_or(false);

    EncoderProbeResult {
        ffmpeg_ready: true,
        has_ddagrab,
        encoders: found,
        recommended_id,
    }
}

#[derive(Debug, Clone)]
pub struct StreamJobSpec {
    pub source_kind: CaptureSourceKind,
    pub monitor: Option<MonitorInfo>,
    pub window_title: String,
    pub use_dxgi: bool,
    pub encoder_id: String,
    pub output_width: u32,
    pub output_height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub keyframe_secs: u32,
    pub audio_tcp_endpoint: Option<String>,
    pub stream_endpoints: Vec<String>,
    pub record_path: Option<std::path::PathBuf>,
}

/// Build low-latency, single-encode FFmpeg arguments for streaming and/or recording.
pub fn build_ffmpeg_args(spec: &StreamJobSpec) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "info".into(),
        "-stats_period".into(),
        "1".into(),
        "-y".into(),
    ];

    let fps = spec.fps.clamp(15, 120);
    let gop = (fps * spec.keyframe_secs.clamp(1, 4)).max(fps);
    let bitrate_k = spec.bitrate_kbps.clamp(1000, 51_000);
    let bufsize_k = bitrate_k * 2;

    // Video capture input
    let using_ddagrab = spec.source_kind == CaptureSourceKind::Display && spec.use_dxgi;
    if using_ddagrab {
        let idx = spec.monitor.as_ref().map(|m| m.index).unwrap_or(0);
        let scale_part = if spec.output_width > 0 && spec.output_height > 0 {
            format!(",scale={}:{}", spec.output_width & !1, spec.output_height & !1)
        } else {
            String::new()
        };
        args.extend([
            "-filter_complex".into(),
            format!(
                "ddagrab=output_idx={idx}:framerate={fps}:draw_mouse=1,hwdownload,format=bgra{scale_part},format=nv12[vout]"
            ),
        ]);
    } else {
        args.extend([
            "-f".into(),
            "gdigrab".into(),
            "-framerate".into(),
            fps.to_string(),
            "-draw_mouse".into(),
            "1".into(),
        ]);
        match spec.source_kind {
            CaptureSourceKind::Display => {
                if let Some(ref m) = spec.monitor {
                    args.extend([
                        "-offset_x".into(),
                        m.x.to_string(),
                        "-offset_y".into(),
                        m.y.to_string(),
                        "-video_size".into(),
                        format!("{}x{}", m.width & !1, m.height & !1),
                    ]);
                }
                args.extend(["-i".into(), "desktop".into()]);
            }
            CaptureSourceKind::Window => {
                let target = format!("title={}", spec.window_title.trim());
                args.extend(["-i".into(), target]);
            }
        }
    }

    // Audio input (48 kHz stereo PCM-16LE from Livora's real WASAPI Loopback + Mic mixer)
    let audio_idx = if let Some(ref tcp_url) = spec.audio_tcp_endpoint {
        let idx = if using_ddagrab { 0 } else { 1 };
        args.extend([
            "-thread_queue_size".into(),
            "512".into(),
            "-f".into(),
            "s16le".into(),
            "-ar".into(),
            "48000".into(),
            "-ac".into(),
            "2".into(),
            "-i".into(),
            tcp_url.clone(),
        ]);
        Some(idx)
    } else {
        None
    };

    // Map streams
    if using_ddagrab {
        args.extend(["-map".into(), "[vout]".into()]);
    } else {
        args.extend(["-map".into(), "0:v:0".into()]);
        if spec.output_width > 0 && spec.output_height > 0 {
            let w = spec.output_width & !1;
            let h = spec.output_height & !1;
            args.extend([
                "-vf".into(),
                format!("scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,format=yuv420p"),
            ]);
        } else {
            args.extend(["-vf".into(), "format=yuv420p".into()]);
        }
    }

    if let Some(aidx) = audio_idx {
        args.extend(["-map".into(), format!("{aidx}:a:0")]);
    }

    // Hardware encoder tuning (CBR, 0 B-frames / low-latency, exact GOP)
    args.extend(["-c:v".into(), spec.encoder_id.clone()]);
    match spec.encoder_id.as_str() {
        "h264_nvenc" => {
            args.extend([
                "-preset".into(), "p4".into(),
                "-tune".into(), "ll".into(),
                "-rc".into(), "cbr".into(),
                "-bf".into(), "0".into(),
                "-zerolatency".into(), "1".into(),
                "-pix_fmt".into(), "yuv420p".into(),
            ]);
        }
        "h264_amf" => {
            args.extend([
                "-usage".into(), "lowlatency".into(),
                "-rc".into(), "cbr".into(),
                "-quality".into(), "speed".into(),
                "-bf".into(), "0".into(),
                "-pix_fmt".into(), "yuv420p".into(),
            ]);
        }
        "h264_qsv" => {
            args.extend([
                "-preset".into(), "veryfast".into(),
                "-async_depth".into(), "1".into(),
                "-bf".into(), "0".into(),
                "-pix_fmt".into(), "yuv420p".into(),
            ]);
        }
        _ => {
            args.extend([
                "-preset".into(), "veryfast".into(),
                "-tune".into(), "zerolatency".into(),
                "-bf".into(), "0".into(),
                "-pix_fmt".into(), "yuv420p".into(),
            ]);
        }
    }

    args.extend([
        "-b:v".into(), format!("{bitrate_k}k"),
        "-maxrate".into(), format!("{bitrate_k}k"),
        "-bufsize".into(), format!("{bufsize_k}k"),
        "-g".into(), gop.to_string(),
        "-keyint_min".into(), gop.to_string(),
        "-r".into(), fps.to_string(),
    ]);

    if audio_idx.is_some() {
        args.extend([
            "-c:a".into(), "aac".into(),
            "-b:a".into(), "192k".into(),
            "-ar".into(), "48000".into(),
            "-ac".into(), "2".into(),
        ]);
    }

    // Outputs: single direct output OR single-encode `-f tee` fan-out
    let mut tee_parts: Vec<String> = Vec::new();
    for url in &spec.stream_endpoints {
        let fmt = if url.starts_with("srt://") { "mpegts" } else { "flv" };
        tee_parts.push(format!("[f={fmt}:onfail=ignore]{}", escape_tee_path(url)));
    }
    if let Some(ref rec) = spec.record_path {
        let rec_str = rec.to_string_lossy().replace('\\', "/");
        tee_parts.push(format!(
            "[f=mp4:movflags=+faststart:onfail=ignore]{}",
            escape_tee_path(&rec_str)
        ));
    }

    if tee_parts.len() == 1 {
        if let Some(url) = spec.stream_endpoints.first() {
            let fmt = if url.starts_with("srt://") { "mpegts" } else { "flv" };
            args.extend(["-f".into(), fmt.into(), url.clone()]);
        } else if let Some(ref rec) = spec.record_path {
            args.extend([
                "-movflags".into(),
                "+faststart".into(),
                rec.to_string_lossy().into_owned(),
            ]);
        }
    } else if tee_parts.len() > 1 {
        args.extend(["-flags".into(), "+global_header".into(), "-f".into(), "tee".into(), tee_parts.join("|")]);
    }

    args
}

pub fn escape_tee_path(s: &str) -> String {
    s.replace(':', "\\:")
}

pub fn default_pc_recordings_dir() -> std::path::PathBuf {
    if let Ok(profile) = std::env::var("USERPROFILE") {
        Path::new(&profile).join("Videos").join("Livora")
    } else {
        std::path::PathBuf::from("LivoraRecordings")
    }
}
