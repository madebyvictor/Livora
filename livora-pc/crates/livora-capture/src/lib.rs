//! Livora PC Game Streaming Studio crate.
//!
//! Provides real Win32 display/window enumeration, hardware GPU encoder probing
//! (H.264 / HEVC / AV1 via NVENC / AMF / QSV / x264), Windows DPAPI encrypted
//! destination storage, lightweight dashboard thumbnail preview, and unlocked
//! single-encode FFmpeg streaming/recording.

pub mod config;
pub mod encoder;
pub mod engine;
pub mod updater;
pub mod win32_sys;

pub use config::{
    CaptureSourceKind, ColorMatrix, ColorRange, DockPosition, EncoderPreset, LatencyTune,
    LayoutPreset, OutputResolution, PanelId, PanelPlacement, PlatformId, ProcessPriority,
    RateControl, RecordFormat, SavedDestination, SavedLayoutSnapshot, ScaleFilter, StudioConfig,
    StudioScene,
};
pub use encoder::{
    build_ffmpeg_args, default_pc_recordings_dir, escape_tee_path, probe_encoders,
    redact_line_secrets, redact_stream_secrets, EncoderInfo, EncoderProbeResult, StreamJobSpec,
};
pub use engine::{
    save_replay_from_segments, ActiveSourceMeta, LiveVideoTarget, LogEntry, LogLevel, LogSource,
    PcStreamEngine, PcStreamStats, SharedPcmSender,
};
pub use updater::{
    check_windows_update_blocking, parse_manifest_for_update, UpdateCheckState,
    CURRENT_WINDOWS_BUILD, CURRENT_WINDOWS_VERSION, UPDATE_DOWNLOAD_PAGE_URL, UPDATE_MANIFEST_URL,
};
pub use win32_sys::{
    capture_region_thumbnail, capture_window_thumbnail, enumerate_monitors, enumerate_windows,
    fill_oled_slate_bgra, get_work_area, is_window_alive, is_window_minimized, local_time_hms,
    pick_folder_dialog, sample_system_metrics, MonitorInfo, PreviewFrame, RawCaptureOutcome,
    ReusableBgraCapturer, SystemMetrics, WindowInfo,
};

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_spec() -> StreamJobSpec {
        StreamJobSpec {
            source_kind: CaptureSourceKind::Display,
            monitor: Some(MonitorInfo {
                index: 0,
                name: "DISPLAY1".into(),
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
                is_primary: true,
            }),
            window_title: String::new(),
            use_dxgi: false,
            use_vsrc_amf: false,
            capture_cursor: true,
            encoder_id: "h264_nvenc".into(),
            output_width: 1920,
            output_height: 1080,
            fps: 120,
            bitrate_kbps: 18000,
            keyframe_secs: 2,
            rate_control: RateControl::Cbr,
            cqp_qp: 18,
            latency_tune: LatencyTune::UltraLow,
            encoder_preset: EncoderPreset::Balanced,
            b_frames: 0,
            scale_filter: ScaleFilter::Lanczos,
            color_matrix: ColorMatrix::Bt709,
            color_range: ColorRange::Limited,
            record_format: RecordFormat::Mkv,
            audio_bitrate_kbps: 192,
            process_priority: ProcessPriority::AboveNormal,
            video_tcp_endpoint: None,
            audio_tcp_endpoint: Some("tcp://127.0.0.1:45123".into()),
            stream_endpoints: vec!["rtmps://a.rtmps.youtube.com:443/live2/SECRET_KEY".into()],
            record_path: None,
            overlay_text: String::new(),
            overlay_text_x: 24,
            overlay_text_y: 24,
            overlay_font_size: 28,
            overlay_image_path: String::new(),
            overlay_image_x: 24,
            overlay_image_y: 24,
            vertical_output: None,
            replay_segment_dir: None,
        }
    }

    #[test]
    fn builds_nvenc_120fps_ultra_low_args() {
        let args = build_ffmpeg_args(&sample_spec());
        assert!(args.contains(&"h264_nvenc".to_string()));
        assert!(args.contains(&"ll".to_string()));
        assert!(args.contains(&"cbr".to_string()));
        assert!(args.contains(&"240".to_string())); // 120 fps * 2s GOP
        assert!(args.contains(&"flv".to_string()));
        assert!(redact_stream_secrets(&args).contains("[REDACTED]"));
        assert!(!redact_stream_secrets(&args).contains("SECRET_KEY"));
    }

    #[test]
    fn builds_nvenc_max_quality_cqp_mkv_tee() {
        let mut spec = sample_spec();
        spec.encoder_id = "hevc_nvenc".into();
        spec.encoder_preset = EncoderPreset::MaxQuality;
        spec.latency_tune = LatencyTune::MaxQuality;
        spec.rate_control = RateControl::Cqp;
        spec.cqp_qp = 16;
        spec.b_frames = 2;
        spec.record_path = Some(std::path::PathBuf::from(r"C:\Videos\Livora\master.mkv"));
        let args = build_ffmpeg_args(&spec);
        assert!(args.contains(&"p7".to_string()));
        // NVENC multipass fullres is intentionally disabled under RateControl::Cqp.
        assert!(!args.contains(&"fullres".to_string()));
        assert!(args.contains(&"constqp".to_string()));
        assert!(args.contains(&"16".to_string()));
        assert!(args.contains(&"tee".to_string()));
        assert!(args.last().unwrap().contains("matroska"));
        assert!(args.iter().any(|a| a.contains("out_color_matrix=bt709")));
    }

    #[test]
    fn builds_ddagrab_nv12_with_monotonic_fps() {
        let mut spec = sample_spec();
        spec.use_dxgi = true;
        spec.encoder_id = "av1_nvenc".into();
        spec.rate_control = RateControl::Cqp;
        spec.record_path = Some(std::path::PathBuf::from(r"C:\Videos\Livora\av1.mkv"));
        spec.stream_endpoints.clear();
        let args = build_ffmpeg_args(&spec);
        let fc = args.iter().find(|a| a.contains("ddagrab=")).unwrap();
        assert!(fc.contains("fps=120"));
        assert!(!fc.contains("pad="));
        assert!(fc.contains("format=nv12"));
        assert!(args.contains(&"nv12".to_string()));
        // When scaling IS needed (1280x720 output from 1920x1080 monitor), apply explicit color matrix.
        spec.output_width = 1280;
        spec.output_height = 720;
        let scaled_args = build_ffmpeg_args(&spec);
        let scaled_fc = scaled_args.iter().find(|a| a.contains("ddagrab=")).unwrap();
        assert!(scaled_fc.contains("out_color_matrix=bt709"));
    }

    #[test]
    fn redacts_secrets_in_tee_and_srt_urls() {
        let mut spec = sample_spec();
        spec.stream_endpoints = vec![
            "rtmps://a.rtmps.youtube.com:443/live2/ULTRA_SECRET_YT".into(),
            "srt://ingest.example.com:9000?passphrase=SRT_PASS&streamid=SRT_ID".into(),
        ];
        spec.record_path = Some(std::path::PathBuf::from(r"C:\Videos\Livora\out.mkv"));
        let args = build_ffmpeg_args(&spec);
        let redacted = redact_stream_secrets(&args);
        assert!(!redacted.contains("ULTRA_SECRET_YT"));
        assert!(!redacted.contains("SRT_PASS"));
        assert!(!redacted.contains("SRT_ID"));
        assert!(redacted.contains("[REDACTED]"));
        assert!(redacted.contains("onfail=abort"));

        let stderr_line = "Output #0, flv, to 'rtmps://a.rtmps.youtube.com:443/live2/ULTRA_SECRET_YT':";
        let safe_stderr = crate::encoder::redact_line_secrets(stderr_line);
        assert!(!safe_stderr.contains("ULTRA_SECRET_YT"));
        assert!(safe_stderr.contains("rtmps://a.rtmps.youtube.com:443/live2/[REDACTED]':"));
    }

    #[test]
    fn maps_av1_cqp_to_qindex_and_rounds_native_even() {
        let mut spec = sample_spec();
        spec.encoder_id = "av1_nvenc".into();
        spec.output_width = 0;
        spec.output_height = 0;
        spec.rate_control = RateControl::Cqp;
        spec.cqp_qp = 16;
        let args = build_ffmpeg_args(&spec);
        let qp_idx = args.iter().position(|a| a == "-qp").unwrap();
        assert_eq!(args[qp_idx + 1], "32");
        assert!(args.iter().any(|a| a.contains("trunc(iw/2)*2")));
    }

    #[test]
    fn builds_overlay_drawtext_and_vertical_dual_canvas_and_replay() {
        let mut spec = sample_spec();
        spec.overlay_text = "LIVE: BGMI [vout] it's on".into();
        spec.vertical_output = Some((1080, 1920, std::path::PathBuf::from(r"C:\Videos\Livora\vert.mkv")));
        spec.replay_segment_dir = Some(std::path::PathBuf::from(r"C:\Videos\Livora\replay"));
        let args = build_ffmpeg_args(&spec);
        let fc = args.iter().find(|a| a.contains("drawtext=")).unwrap();
        assert!(fc.contains("text='LIVE\\: BGMI [vout] it\u{2019}s on'"));
        assert!(fc.contains("expansion=none"));
        assert!(fc.contains("crop=w='min(iw\\,trunc(ih*9/16/2)*2)'"));
        assert!(fc.contains("[vvert_in]"));
        assert!(args.iter().any(|a| a.contains("segment_wrap=6")));
    }

    #[test]
    fn builds_gdigrab_png_overlay_and_cqp_vertical_encoder_flags() {
        let tmp_png = std::env::temp_dir().join("livora_test_overlay_unit.png");
        let _ = std::fs::write(&tmp_png, [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]);
        let mut spec = sample_spec();
        spec.use_dxgi = false;
        spec.rate_control = RateControl::Cqp;
        spec.cqp_qp = 18;
        spec.overlay_image_path = tmp_png.to_string_lossy().into_owned();
        spec.vertical_output = Some((1080, 1920, std::path::PathBuf::from(r"C:\Videos\Livora\vert.mkv")));
        let args = build_ffmpeg_args(&spec);
        let _ = std::fs::remove_file(&tmp_png);
        assert!(args.iter().any(|a| a == "-filter_complex"));
        let fc = args.iter().find(|a| a.contains("overlay=")).unwrap();
        assert!(fc.contains("[vbase]"));
        assert!(fc.contains("overlay=24:24:format=auto"));
        assert!(fc.contains("[vvert]"));
        let qp_count = args.iter().filter(|a| a.as_str() == "constqp").count();
        assert_eq!(qp_count, 2);
    }

    #[test]
    fn dpapi_round_trip_protects_stream_key() {
        #[cfg(windows)]
        {
            let mut dest = SavedDestination::empty(PlatformId::YouTube);
            dest.set_stream_key("abcd-1234-efgh-5678");
            assert!(dest.has_key());
            assert!(!dest.encrypted_key_hex.contains("abcd-1234"));
            assert_eq!(dest.decrypt_stream_key().as_deref(), Some("abcd-1234-efgh-5678"));
        }
    }

    #[test]
    fn hardens_secret_redaction_and_qsv_and_parsers() {
        let evil = "Output #0, flv, to 'rtmp://host/app/user/sec\\'ret|tail':";
        let safe = redact_line_secrets(evil);
        assert!(!safe.contains("user/"));
        assert!(!safe.contains("tail"));
        let srt = "srt://h:9000?Passphrase=P1&token=T1&passphrase=P2";
        let s_safe = redact_line_secrets(srt);
        assert!(!s_safe.contains("P1") && !s_safe.contains("T1") && !s_safe.contains("P2"));

        let mut spec = sample_spec();
        spec.encoder_id = "av1_qsv".into();
        spec.rate_control = RateControl::Cqp;
        spec.cqp_qp = 20;
        let args = build_ffmpeg_args(&spec);
        let gq = args.iter().position(|a| a == "-global_quality").unwrap();
        assert_eq!(args[gq + 1], "20");
        assert!(args.contains(&"nv12".to_string()));

        assert_eq!(engine::parse_kv_f32("frame=10 q=-1.0 fps=60", "q="), Some(-1.0));
        assert!((engine::parse_size_mb("size=512B time=0").unwrap() - 512.0 / (1024.0 * 1024.0)).abs() < 0.0001);
        assert!((engine::parse_bitrate_kbps("bitrate=500bits/s").unwrap() - 0.5).abs() < 0.001);

        // Verify NVENC MaxQuality still enables multipass fullres under VBR.
        let mut vbr_spec = sample_spec();
        vbr_spec.encoder_id = "hevc_nvenc".into();
        vbr_spec.encoder_preset = EncoderPreset::MaxQuality;
        vbr_spec.latency_tune = LatencyTune::MaxQuality;
        vbr_spec.rate_control = RateControl::Vbr;
        assert!(build_ffmpeg_args(&vbr_spec).contains(&"fullres".to_string()));
    }

    #[test]
    fn samples_real_windows_metrics_and_monitors() {
        let m = sample_system_metrics();
        #[cfg(windows)]
        {
            assert!(m.ram_total_mb > 0);
            assert!(m.process_ram_mb > 0.0);
            assert!(!enumerate_monitors().is_empty());
        }
        let _ = m;
    }

    #[test]
    fn parses_windows_update_manifest_honestly() {
        let sample = r#"{
            "schema": 1,
            "commit": "abc1234",
            "releaseNotes": "Test build",
            "windows": {
                "version": "0.1.1",
                "build": 2,
                "url": "https://livora.atlasresearchlabs.online/downloads/livora-desktop.exe",
                "bundleUrl": "https://livora.atlasresearchlabs.online/downloads/Livora-2.0-Windows-Bundle.zip",
                "sha256": "deadbeef"
            }
        }"#;
        assert!(matches!(
            parse_manifest_for_update(sample, 1),
            UpdateCheckState::Available { build: 2, .. }
        ));
        assert!(matches!(
            parse_manifest_for_update(sample, 2),
            UpdateCheckState::UpToDate { .. }
        ));
    }

    #[test]
    fn cleans_discord_unrenderable_dividers_keeps_small_caps() {
        let w = WindowInfo {
            hwnd: 1,
            title: "#\u{256D}\u{3022}\u{1F4AC}\u{FE31}\u{0262}\u{1D07}\u{0274}\u{1D07}\u{0280}\u{1D00}\u{029F}-\u{1D04}\u{029C}\u{1D00}\u{1D1B} | JACK \u{2022} PIRATES - Discord".into(),
            width: 1920,
            height: 1020,
            is_minimized: false,
        };
        let d = w.display_title();
        assert!(d.contains("\u{256D}")); // box drawing rendered by seguisym
        assert!(d.contains("\u{0262}\u{1D07}\u{0274}")); // small caps rendered by segoeui
        assert!(!d.contains('\u{3022}')); // dropped CJK tofu
        assert!(!d.contains('\u{FE31}')); // dropped CJK vertical tofu
        assert!(!d.contains('\u{1F4AC}')); // dropped emoji
    }

    #[test]
    fn builds_rawvideo_pipe_args_without_gdigrab_or_tqs() {
        let mut spec = sample_spec();
        spec.source_kind = CaptureSourceKind::Window;
        spec.b_frames = 2;
        spec.latency_tune = LatencyTune::MaxQuality;
        spec.video_tcp_endpoint = Some(("tcp://127.0.0.1:50001".into(), 1920, 1080));
        let args = build_ffmpeg_args(&spec);
        assert!(args.contains(&"rawvideo".to_string()));
        assert!(args.contains(&"bgra".to_string()));
        assert!(args.contains(&"nv12".to_string()));
        assert!(args.iter().any(|a| a.contains("flags=fast_bilinear")));
        assert!(!args.contains(&"gdigrab".to_string()));
        assert!(!args.contains(&"-thread_queue_size".to_string()));
        assert!(args.contains(&"tcp://127.0.0.1:50001".to_string()));
        // Live RTMP/FLV must disable B-frames and avoid negative DTS / header errors.
        let bf_idx = args.iter().position(|a| a == "-bf").unwrap();
        assert_eq!(args[bf_idx + 1], "0");
        assert!(args.contains(&"-avoid_negative_ts".to_string()));
        assert!(!args.contains(&"-max_interleave_delta".to_string()));
        assert!(args.contains(&"no_duration_filesize".to_string()));
    }

    #[test]
    fn builds_zero_copy_vsrc_amf_cbr_args() {
        let mut spec = sample_spec();
        spec.use_dxgi = true;
        spec.use_vsrc_amf = true;
        spec.encoder_id = "h264_amf".into();
        spec.output_width = 0;
        spec.output_height = 0;
        spec.fps = 60;
        spec.bitrate_kbps = 9000;
        spec.rate_control = RateControl::Cbr;
        spec.latency_tune = LatencyTune::UltraLow;
        let args = build_ffmpeg_args(&spec);
        let fc = args.iter().find(|a| a.contains("vsrc_amf=")).unwrap();
        assert!(fc.contains("capture_mode=keep_framerate"));
        assert!(!fc.contains("hwdownload"));
        assert!(args.contains(&"-filler_data".to_string()));
        assert!(args.contains(&"cfr".to_string()));
        assert!(!args.contains(&"-pix_fmt".to_string()));
    }
}
