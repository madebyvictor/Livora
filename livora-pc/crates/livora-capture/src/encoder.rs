//! Real hardware video encoder probe (H.264 / HEVC / AV1) & no-limit FFmpeg builder.

use crate::config::{
    CaptureSourceKind, ColorMatrix, ColorRange, EncoderPreset, LatencyTune, ProcessPriority,
    RateControl, RecordFormat, ScaleFilter,
};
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
    pub codec_family: String,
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

/// Probe real installed FFmpeg hardware encoders (H.264, HEVC, AV1) & `ddagrab`.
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
        ("h264_nvenc", "NVIDIA NVENC H.264", "H.264", true),
        ("hevc_nvenc", "NVIDIA NVENC HEVC", "HEVC", true),
        ("av1_nvenc", "NVIDIA NVENC AV1", "AV1", true),
        ("h264_amf", "AMD AMF H.264", "H.264", true),
        ("hevc_amf", "AMD AMF HEVC", "HEVC", true),
        ("av1_amf", "AMD AMF AV1", "AV1", true),
        ("h264_qsv", "Intel QSV H.264", "H.264", true),
        ("hevc_qsv", "Intel QSV HEVC", "HEVC", true),
        ("av1_qsv", "Intel QSV AV1", "AV1", true),
        ("libx264", "CPU x264 (Fallback)", "H.264", false),
        ("libx265", "CPU x265 (Fallback)", "HEVC", false),
    ];

    let mut found = Vec::new();
    for (id, label, fam, is_hw) in candidates {
        if text.contains(id) {
            found.push(EncoderInfo {
                id: id.to_string(),
                label: label.to_string(),
                codec_family: fam.to_string(),
                is_hardware: is_hw,
            });
        }
    }

    // Prefer fastest widely-compatible hardware H.264 encoder for Auto.
    let recommended_id = ["h264_nvenc", "h264_amf", "h264_qsv", "hevc_nvenc", "libx264"]
        .iter()
        .find(|&&id| found.iter().any(|e| e.id == id))
        .map(|s| (*s).to_string())
        .unwrap_or_else(|| "libx264".to_string());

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
    pub capture_cursor: bool,
    pub encoder_id: String,
    pub output_width: u32,
    pub output_height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub keyframe_secs: u32,
    pub rate_control: RateControl,
    pub cqp_qp: u32,
    pub latency_tune: LatencyTune,
    pub encoder_preset: EncoderPreset,
    pub b_frames: u32,
    pub scale_filter: ScaleFilter,
    pub color_matrix: ColorMatrix,
    pub color_range: ColorRange,
    pub record_format: RecordFormat,
    pub audio_bitrate_kbps: u32,
    pub process_priority: ProcessPriority,
    pub audio_tcp_endpoint: Option<String>,
    pub stream_endpoints: Vec<String>,
    pub record_path: Option<std::path::PathBuf>,
    // Sprint 3 overlays, dual-canvas vertical (9:16), and rolling segment replay buffer
    pub overlay_text: String,
    pub overlay_text_x: u32,
    pub overlay_text_y: u32,
    pub overlay_font_size: u32,
    pub overlay_image_path: String,
    pub overlay_image_x: u32,
    pub overlay_image_y: u32,
    pub vertical_output: Option<(u32, u32, std::path::PathBuf)>,
    pub replay_segment_dir: Option<std::path::PathBuf>,
}

/// Build unlocked, no-limit low-latency or max-quality FFmpeg args.
pub fn build_ffmpeg_args(spec: &StreamJobSpec) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "info".into(),
        "-stats_period".into(),
        "1".into(),
        "-y".into(),
    ];

    let fps = spec.fps.clamp(15, 240);
    let gop = (fps * spec.keyframe_secs.clamp(1, 4)).max(fps);
    let bitrate_k = spec.bitrate_kbps.clamp(1000, 150_000);
    let bufsize_k = if spec.rate_control == RateControl::Vbr {
        bitrate_k * 2
    } else {
        bitrate_k
    };
    let cursor_flag = if spec.capture_cursor { "1" } else { "0" };
    let sws = spec.scale_filter.ffmpeg_flag();
    let (out_cs, out_cp, out_ct) = match spec.color_matrix {
        ColorMatrix::Bt709 => ("bt709", "bt709", "bt709"),
        ColorMatrix::Bt601 => ("smpte170m", "smpte170m", "smpte170m"),
    };
    let out_cr = match spec.color_range {
        ColorRange::Limited => "tv",
        ColorRange::Full => "pc",
    };

    // Video capture input
    let using_ddagrab = spec.source_kind == CaptureSourceKind::Display && spec.use_dxgi;
    if using_ddagrab {
        let idx = spec.monitor.as_ref().map(|m| m.index).unwrap_or(0);
        // Always enforce fps={fps} for monotonic PTS/DTS and exact target frame cadence,
        // and explicitly convert sRGB BGRA -> requested BT.709/BT.601 matrix & range.
        let scale_part = if spec.output_width > 0 && spec.output_height > 0 {
            let w = spec.output_width & !1;
            let h = spec.output_height & !1;
            format!(
                "scale={w}:{h}:force_original_aspect_ratio=decrease:flags={sws}:out_color_matrix={out_cs}:out_range={out_cr},pad={w}:{h}:(ow-iw)/2:(oh-ih)/2"
            )
        } else {
            format!("scale=trunc(iw/2)*2:trunc(ih/2)*2:flags={sws}:out_color_matrix={out_cs}:out_range={out_cr}")
        };
        args.extend([
            "-filter_complex".into(),
            format!(
                "ddagrab=output_idx={idx}:framerate={fps}:draw_mouse={cursor_flag},hwdownload,format=bgra,fps={fps},{scale_part},format=nv12[vout]"
            ),
        ]);
    } else {
        args.extend([
            "-f".into(),
            "gdigrab".into(),
            "-framerate".into(),
            fps.to_string(),
            "-draw_mouse".into(),
            cursor_flag.into(),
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
                args.extend(["-i".into(), format!("title={}", spec.window_title.trim())]);
            }
        }
    }

    // Optional Sprint 3 text overlay filter (`drawtext`).
    // Explicit Windows fontfile prevents FFmpeg 9.1 Fontconfig access violation crashes (0xC0000005).
    let drawtext_clause = if !spec.overlay_text.trim().is_empty() {
        let safe_txt = escape_drawtext(spec.overlay_text.trim());
        let fs = spec.overlay_font_size.clamp(12, 96);
        let font_opt = resolve_drawtext_fontfile()
            .map(|f| format!("fontfile='{f}':"))
            .unwrap_or_default();
        format!(
            ",drawtext={font_opt}text='{safe_txt}':expansion=none:x={}:y={}:fontsize={fs}:fontcolor=white:box=1:boxcolor=black@0.45:boxborderw=6",
            spec.overlay_text_x, spec.overlay_text_y
        )
    } else {
        String::new()
    };

    // Audio input (48 kHz stereo PCM-16LE from WASAPI Loopback + Mic mixer)
    // Do NOT pass `-thread_queue_size`: FFmpeg 9.1 rejects it on `tcp://` s16le inputs (Invalid argument).
    let audio_idx = if let Some(ref tcp_url) = spec.audio_tcp_endpoint {
        let idx = if using_ddagrab { 0 } else { 1 };
        args.extend([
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

    // Optional PNG image overlay input
    let has_img_overlay = !spec.overlay_image_path.trim().is_empty()
        && Path::new(spec.overlay_image_path.trim()).is_file();
    if has_img_overlay {
        args.extend(["-i".into(), spec.overlay_image_path.trim().to_string()]);
    }
    let img_idx = if has_img_overlay {
        Some(if using_ddagrab {
            usize::from(audio_idx.is_some())
        } else {
            1 + usize::from(audio_idx.is_some())
        })
    } else {
        None
    };

    let enc = spec.encoder_id.as_str();
    let is_nvenc = enc.contains("nvenc");
    let is_amf = enc.contains("amf");
    let is_qsv = enc.contains("qsv");
    let enc_pix_fmt = if using_ddagrab && (is_nvenc || is_qsv || is_amf) {
        "nv12"
    } else {
        "yuv420p"
    };

    // Build unified filtergraph cleanly for BOTH ddagrab and gdigrab/Window.
    // Never mutate `[vout]` via `.replace()` because overlay text may literally contain `[vout]`.
    let scale_part = if spec.output_width > 0 && spec.output_height > 0 {
        let w = spec.output_width & !1;
        let h = spec.output_height & !1;
        format!(
            "scale={w}:{h}:force_original_aspect_ratio=decrease:flags={sws}:out_color_matrix={out_cs}:out_range={out_cr},pad={w}:{h}:(ow-iw)/2:(oh-ih)/2"
        )
    } else {
        format!(
            "scale=trunc(iw/2)*2:trunc(ih/2)*2:flags={sws}:out_color_matrix={out_cs}:out_range={out_cr}"
        )
    };
    let vert_chain = spec.vertical_output.as_ref().map(|(vw, vh, _)| {
        let w = (*vw).max(360) & !1;
        let h = (*vh).max(640) & !1;
        // Safe crop for both landscape and narrow/portrait sources (never negative offset / invalid width).
        format!(
            "crop=w='min(iw\\,trunc(ih*9/16/2)*2)':h='min(ih\\,trunc(iw*16/9/2)*2)':x='(iw-ow)/2':y='(ih-oh)/2',scale={w}:{h}:flags={sws}:out_color_matrix={out_cs}:out_range={out_cr},format=yuv420p"
        )
    });
    let need_fc = using_ddagrab || img_idx.is_some() || vert_chain.is_some();

    if need_fc {
        // Remove the preliminary `-filter_complex` inserted in the ddagrab branch above and emit one complete graph.
        if let Some(fc_pos) = args.iter().position(|a| a == "-filter_complex") {
            args.remove(fc_pos + 1);
            args.remove(fc_pos);
        }
        let base_src = if using_ddagrab {
            let idx = spec.monitor.as_ref().map(|m| m.index).unwrap_or(0);
            format!(
                "ddagrab=output_idx={idx}:framerate={fps}:draw_mouse={cursor_flag},hwdownload,format=bgra,fps={fps},{scale_part},format={enc_pix_fmt}"
            )
        } else {
            format!("[0:v:0]{scale_part},format={enc_pix_fmt}")
        };
        let post_fmt = if enc_pix_fmt == "nv12" { "nv12" } else { "yuv420p" };
        let mut fc = if let Some(iidx) = img_idx {
            format!(
                "{base_src}[vbase];[vbase][{iidx}:v]overlay={}:{}:format=auto{drawtext_clause},format={post_fmt}",
                spec.overlay_image_x, spec.overlay_image_y
            )
        } else {
            format!("{base_src}{drawtext_clause},format={post_fmt}")
        };
        if let Some(ref vc) = vert_chain {
            fc.push_str(&format!(",split=2[vout][vvert_in];[vvert_in]{vc}[vvert]"));
        } else {
            fc.push_str("[vout]");
        }
        args.extend(["-filter_complex".into(), fc, "-map".into(), "[vout]".into()]);
    } else {
        args.extend([
            "-map".into(),
            "0:v:0".into(),
            "-vf".into(),
            format!("{scale_part}{drawtext_clause},format=yuv420p"),
        ]);
    }

    if let Some(aidx) = audio_idx {
        args.extend(["-map".into(), format!("{aidx}:a:0")]);
    }

    let bf = if spec.latency_tune == LatencyTune::UltraLow {
        0
    } else {
        spec.b_frames.min(4)
    };
    let qp = spec.cqp_qp.clamp(12, 36);
    let is_av1 = enc.contains("av1");
    let effective_qp = if is_av1 { (qp * 2).clamp(16, 120) } else { qp };

    push_video_encoder_args(
        &mut args,
        spec,
        enc,
        enc_pix_fmt,
        bitrate_k,
        bufsize_k,
        qp,
        effective_qp,
        bf,
        out_cs,
        out_cp,
        out_ct,
        out_cr,
        gop,
        fps,
    );

    if audio_idx.is_some() {
        let ab = spec.audio_bitrate_kbps.clamp(96, 320);
        args.extend([
            "-c:a".into(), "aac".into(),
            "-b:a".into(), format!("{ab}k"),
            "-ar".into(), "48000".into(),
            "-ac".into(), "2".into(),
        ]);
    }

    // Outputs
    let mut tee_parts: Vec<String> = Vec::new();
    let has_srt = spec.stream_endpoints.iter().any(|u| u.starts_with("srt://"));
    for url in &spec.stream_endpoints {
        let fmt = if url.starts_with("srt://") { "mpegts" } else { "flv" };
        // Use onfail=abort so dead streams/keys surface as real errors instead of silently faking Live.
        tee_parts.push(format!("[f={fmt}:onfail=abort]{}", escape_tee_path(url)));
    }
    if let Some(ref rec) = spec.record_path {
        let rec_str = rec.to_string_lossy().replace('\\', "/");
        match spec.record_format {
            RecordFormat::Mkv => tee_parts.push(format!("[f=matroska:onfail=abort]{}", escape_tee_path(&rec_str))),
            RecordFormat::Mov => tee_parts.push(format!("[f=mov:onfail=abort]{}", escape_tee_path(&rec_str))),
            RecordFormat::Mp4 => tee_parts.push(format!("[f=mp4:movflags=+faststart:onfail=abort]{}", escape_tee_path(&rec_str))),
        }
    }
    if let Some(ref seg_dir) = spec.replay_segment_dir {
        let seg_pat = seg_dir.join("seg_%02d.mkv").to_string_lossy().replace('\\', "/");
        // Keep onfail=ignore on the optional replay ring buffer so a transient disk issue never kills a live broadcast.
        tee_parts.push(format!(
            "[f=segment:segment_time=10:segment_wrap=6:reset_timestamps=1:segment_format=matroska:onfail=ignore]{}",
            escape_tee_path(&seg_pat)
        ));
    }

    if tee_parts.len() == 1 {
        if let Some(url) = spec.stream_endpoints.first() {
            let fmt = if url.starts_with("srt://") { "mpegts" } else { "flv" };
            args.extend(["-f".into(), fmt.into(), url.clone()]);
        } else if let Some(ref rec) = spec.record_path {
            if spec.record_format == RecordFormat::Mp4 {
                args.extend(["-movflags".into(), "+faststart".into()]);
            }
            args.push(rec.to_string_lossy().into_owned());
        } else if let Some(ref seg_dir) = spec.replay_segment_dir {
            args.extend([
                "-f".into(), "segment".into(),
                "-segment_time".into(), "10".into(),
                "-segment_wrap".into(), "6".into(),
                "-reset_timestamps".into(), "1".into(),
                "-segment_format".into(), "matroska".into(),
                seg_dir.join("seg_%02d.mkv").to_string_lossy().into_owned(),
            ]);
        }
    } else if tee_parts.len() > 1 {
        if !has_srt {
            args.extend(["-flags".into(), "+global_header".into()]);
        }
        args.extend(["-f".into(), "tee".into(), tee_parts.join("|")]);
    }

    // Optional Sprint 3 center-cut 9:16 vertical secondary output (e.g. YouTube Shorts recording)
    // Mirrors exact encoder preset/tune/RC/color/GOP settings (including CQP -b:v 0!).
    if let Some((_, _, ref vpath)) = spec.vertical_output {
        args.extend(["-map".into(), "[vvert]".into()]);
        if let Some(aidx) = audio_idx {
            args.extend(["-map".into(), format!("{aidx}:a:0")]);
        }
        let vert_br = (bitrate_k / 2).max(4000);
        let vert_buf = if spec.rate_control == RateControl::Vbr { vert_br * 2 } else { vert_br };
        push_video_encoder_args(
            &mut args,
            spec,
            enc,
            "yuv420p",
            vert_br,
            vert_buf,
            qp,
            effective_qp,
            bf,
            out_cs,
            out_cp,
            out_ct,
            out_cr,
            gop,
            fps,
        );
        if audio_idx.is_some() {
            args.extend([
                "-c:a".into(), "aac".into(),
                "-b:a".into(), "192k".into(),
                "-ar".into(), "48000".into(),
                "-ac".into(), "2".into(),
            ]);
        }
        args.push(vpath.to_string_lossy().into_owned());
    }

    args
}

#[allow(clippy::too_many_arguments)]
fn push_video_encoder_args(
    args: &mut Vec<String>,
    spec: &StreamJobSpec,
    enc: &str,
    enc_pix_fmt: &str,
    bitrate_k: u32,
    bufsize_k: u32,
    qp: u32,
    effective_qp: u32,
    bf: u32,
    out_cs: &str,
    out_cp: &str,
    out_ct: &str,
    out_cr: &str,
    gop: u32,
    fps: u32,
) {
    let is_nvenc = enc.contains("nvenc");
    let is_amf = enc.contains("amf");
    let is_qsv = enc.contains("qsv");

    args.extend(["-c:v".into(), enc.to_string()]);
    if is_nvenc {
        let preset = match spec.encoder_preset {
            EncoderPreset::Fastest => "p1",
            EncoderPreset::Fast => "p3",
            EncoderPreset::Balanced => "p4",
            EncoderPreset::Quality => "p6",
            EncoderPreset::MaxQuality => "p7",
        };
        args.extend(["-preset".into(), preset.into()]);
        match spec.latency_tune {
            LatencyTune::UltraLow => {
                args.extend(["-tune".into(), "ll".into(), "-zerolatency".into(), "1".into(), "-rc-lookahead".into(), "0".into()]);
            }
            LatencyTune::Balanced => {
                args.extend(["-tune".into(), "hq".into(), "-rc-lookahead".into(), "16".into()]);
            }
            LatencyTune::MaxQuality => {
                args.extend([
                    "-tune".into(), "hq".into(),
                    "-multipass".into(), "fullres".into(),
                    "-spatial-aq".into(), "1".into(),
                    "-temporal-aq".into(), "1".into(),
                    "-rc-lookahead".into(), "24".into(),
                ]);
            }
        }
        match spec.rate_control {
            RateControl::Cbr => {
                args.extend(["-rc".into(), "cbr".into(), "-b:v".into(), format!("{bitrate_k}k"), "-maxrate".into(), format!("{bitrate_k}k"), "-bufsize".into(), format!("{bufsize_k}k")]);
            }
            RateControl::Vbr => {
                args.extend(["-rc".into(), "vbr".into(), "-b:v".into(), format!("{bitrate_k}k"), "-maxrate".into(), format!("{}k", (bitrate_k * 3) / 2), "-bufsize".into(), format!("{bufsize_k}k")]);
            }
            RateControl::Cqp => {
                args.extend(["-rc".into(), "constqp".into(), "-b:v".into(), "0".into(), "-qp".into(), effective_qp.to_string()]);
            }
        }
        args.extend(["-bf".into(), bf.to_string(), "-pix_fmt".into(), enc_pix_fmt.into()]);
    } else if is_amf {
        let quality = match spec.encoder_preset {
            EncoderPreset::Fastest | EncoderPreset::Fast => "speed",
            EncoderPreset::Balanced => "balanced",
            EncoderPreset::Quality | EncoderPreset::MaxQuality => "quality",
        };
        let usage = if spec.latency_tune == LatencyTune::UltraLow { "lowlatency" } else { "transcoding" };
        args.extend(["-usage".into(), usage.into(), "-quality".into(), quality.into()]);
        match spec.rate_control {
            RateControl::Cbr => {
                args.extend(["-rc".into(), "cbr".into(), "-b:v".into(), format!("{bitrate_k}k"), "-maxrate".into(), format!("{bitrate_k}k"), "-bufsize".into(), format!("{bufsize_k}k")]);
            }
            RateControl::Vbr => {
                args.extend(["-rc".into(), "vbr_latency".into(), "-b:v".into(), format!("{bitrate_k}k"), "-maxrate".into(), format!("{}k", (bitrate_k * 3) / 2), "-bufsize".into(), format!("{bufsize_k}k")]);
            }
            RateControl::Cqp => {
                args.extend(["-rc".into(), "cqp".into(), "-qp_i".into(), effective_qp.to_string(), "-qp_p".into(), effective_qp.to_string()]);
            }
        }
        args.extend(["-bf".into(), bf.to_string(), "-pix_fmt".into(), enc_pix_fmt.into()]);
    } else if is_qsv {
        let preset = match spec.encoder_preset {
            EncoderPreset::Fastest => "veryfast",
            EncoderPreset::Fast => "faster",
            EncoderPreset::Balanced => "medium",
            EncoderPreset::Quality => "slow",
            EncoderPreset::MaxQuality => "veryslow",
        };
        args.extend(["-preset".into(), preset.into()]);
        if spec.latency_tune == LatencyTune::UltraLow {
            args.extend(["-async_depth".into(), "1".into()]);
        }
        match spec.rate_control {
            RateControl::Cqp => {
                args.extend(["-global_quality".into(), effective_qp.to_string()]);
            }
            RateControl::Vbr => {
                args.extend(["-b:v".into(), format!("{bitrate_k}k"), "-maxrate".into(), format!("{}k", (bitrate_k * 3) / 2), "-bufsize".into(), format!("{bufsize_k}k")]);
            }
            RateControl::Cbr => {
                args.extend(["-b:v".into(), format!("{bitrate_k}k"), "-maxrate".into(), format!("{bitrate_k}k"), "-bufsize".into(), format!("{bufsize_k}k")]);
            }
        }
        args.extend(["-bf".into(), bf.to_string(), "-pix_fmt".into(), enc_pix_fmt.into()]);
    } else {
        let preset = match spec.encoder_preset {
            EncoderPreset::Fastest => "ultrafast",
            EncoderPreset::Fast => "superfast",
            EncoderPreset::Balanced => "veryfast",
            EncoderPreset::Quality => "fast",
            EncoderPreset::MaxQuality => "medium",
        };
        args.extend(["-preset".into(), preset.into()]);
        if spec.latency_tune == LatencyTune::UltraLow {
            args.extend(["-tune".into(), "zerolatency".into()]);
        }
        match spec.rate_control {
            RateControl::Cqp => args.extend(["-crf".into(), qp.to_string()]),
            RateControl::Vbr => args.extend(["-b:v".into(), format!("{bitrate_k}k"), "-maxrate".into(), format!("{}k", (bitrate_k * 3) / 2), "-bufsize".into(), format!("{bufsize_k}k")]),
            RateControl::Cbr => args.extend(["-b:v".into(), format!("{bitrate_k}k"), "-maxrate".into(), format!("{bitrate_k}k"), "-bufsize".into(), format!("{bufsize_k}k")]),
        }
        args.extend(["-bf".into(), bf.to_string(), "-pix_fmt".into(), "yuv420p".into()]);
    }

    // Color tagging (matches exact out_color_matrix / out_range conversion above!)
    args.extend([
        "-colorspace".into(), out_cs.into(),
        "-color_primaries".into(), out_cp.into(),
        "-color_trc".into(), out_ct.into(),
        "-color_range".into(), out_cr.into(),
        "-g".into(), gop.to_string(),
        "-keyint_min".into(), gop.to_string(),
        "-r".into(), fps.to_string(),
    ]);
}

pub fn resolve_drawtext_fontfile() -> Option<String> {
    let win_dir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".to_string());
    let candidates = [
        format!("{win_dir}\\Fonts\\segoeui.ttf"),
        format!("{win_dir}\\Fonts\\arial.ttf"),
        r"C:\Windows\Fonts\segoeui.ttf".to_string(),
        r"C:\Windows\Fonts\arial.ttf".to_string(),
    ];
    for c in &candidates {
        if Path::new(c).is_file() {
            return Some(c.replace('\\', "/").replace(':', "\\:"));
        }
    }
    None
}

pub fn escape_drawtext(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '\r' | '\n' => out.push(' '),
            '\\' => out.push_str("\\\\"),
            ':' => out.push_str("\\:"),
            // Inside single-quoted FFmpeg filter options, `'` closes the token even with `\'`.
            // Use typographic apostrophe (rendered cleanly by Segoe UI/Arial) so filtergraphs never break.
            '\'' => out.push('\u{2019}'),
            '%' => out.push_str("\\%"),
            ',' => out.push_str("\\,"),
            ';' => out.push_str("\\;"),
            _ => out.push(c),
        }
    }
    out
}

pub fn escape_tee_path(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '\\' | ':' | '[' | ']' | '|' | '\'' => {
                out.push('\\');
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

fn redact_single_endpoint(part: &str) -> String {
    // Handle optional tee prefix `[f=...]`
    let (prefix, rest) = if let Some(end_bracket) = part.find(']') {
        (&part[..=end_bracket], &part[end_bracket + 1..])
    } else {
        ("", part)
    };
    // Match both raw (`rtmps://`) and tee-escaped (`rtmps\://`) schemes!
    let is_rtmp = rest.contains("rtmp://")
        || rest.contains("rtmps://")
        || rest.contains("rtmp\\://")
        || rest.contains("rtmps\\://");
    if is_rtmp {
        if let Some(idx) = rest.rfind('/') {
            if idx > 10 {
                return format!("{prefix}{}/[REDACTED]", &rest[..idx]);
            }
        }
    }
    let is_srt = rest.contains("srt://") || rest.contains("srt\\://");
    if is_srt {
        let mut sanitized = rest.to_string();
        for key in ["passphrase=", "streamid="] {
            if let Some(pos) = sanitized.find(key) {
                let val_start = pos + key.len();
                let val_end = sanitized[val_start..]
                    .find('&')
                    .map(|off| val_start + off)
                    .unwrap_or(sanitized.len());
                sanitized.replace_range(val_start..val_end, "[REDACTED]");
            }
        }
        return format!("{prefix}{sanitized}");
    }
    part.to_string()
}

pub fn redact_stream_secrets(args: &[String]) -> String {
    let mut out = Vec::with_capacity(args.len());
    for a in args {
        if a.contains("rtmp://")
            || a.contains("rtmps://")
            || a.contains("rtmp\\://")
            || a.contains("rtmps\\://")
            || a.contains("srt://")
            || a.contains("srt\\://")
        {
            let parts: Vec<String> = a.split('|').map(redact_single_endpoint).collect();
            out.push(parts.join("|"));
        } else {
            out.push(a.clone());
        }
    }
    out.join(" ")
}

/// Redact any RTMP/RTMPS/SRT stream keys or passphrases appearing inside arbitrary FFmpeg stderr lines
/// (such as `Output #0, flv, to 'rtmps://a.rtmps.youtube.com:443/live2/<KEY>':`).
pub fn redact_line_secrets(line: &str) -> String {
    let schemes = [
        "rtmps\\://",
        "rtmp\\://",
        "srt\\://",
        "rtmps://",
        "rtmp://",
        "srt://",
    ];
    let mut result = String::with_capacity(line.len());
    let mut pos = 0;
    while pos < line.len() {
        let slice = &line[pos..];
        let next_match = schemes
            .iter()
            .filter_map(|sch| slice.find(sch).map(|off| (off, *sch)))
            .min_by_key(|(off, _)| *off);
        let Some((off, _)) = next_match else {
            result.push_str(slice);
            break;
        };
        result.push_str(&slice[..off]);
        let url_start = pos + off;
        let url_slice = &line[url_start..];
        let url_end_rel = url_slice
            .find(|c: char| c.is_whitespace() || matches!(c, '\'' | '"' | '|'))
            .unwrap_or(url_slice.len());
        let raw_url = &url_slice[..url_end_rel];
        result.push_str(&redact_single_endpoint(raw_url));
        pos = url_start + url_end_rel;
    }
    result
}

pub fn default_pc_recordings_dir() -> std::path::PathBuf {
    if let Ok(profile) = std::env::var("USERPROFILE") {
        Path::new(&profile).join("Videos").join("Livora")
    } else {
        std::path::PathBuf::from("LivoraRecordings")
    }
}
