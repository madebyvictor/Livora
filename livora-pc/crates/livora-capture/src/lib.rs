//! Livora PC Game Streaming Studio crate.
//!
//! Provides real Win32 display/window enumeration, hardware GPU encoder probing
//! (H.264 / HEVC / AV1 via NVENC / AMF / QSV / x264), Windows DPAPI encrypted
//! destination storage, lightweight dashboard thumbnail preview, and unlocked
//! single-encode FFmpeg streaming/recording.

pub mod config;
pub mod encoder;
pub mod engine;
pub mod win32_sys;

pub use config::{
    CaptureSourceKind, ColorMatrix, ColorRange, DockPosition, EncoderPreset, LatencyTune,
    LayoutPreset, OutputResolution, PanelId, PanelPlacement, PlatformId, ProcessPriority,
    RateControl, RecordFormat, SavedDestination, SavedLayoutSnapshot, ScaleFilter, StudioConfig,
    StudioScene,
};
pub use encoder::{
    build_ffmpeg_args, default_pc_recordings_dir, escape_tee_path, probe_encoders,
    redact_stream_secrets, EncoderInfo, EncoderProbeResult, StreamJobSpec,
};
pub use engine::{PcStreamEngine, PcStreamStats};
pub use win32_sys::{
    capture_region_thumbnail, capture_window_thumbnail, enumerate_monitors, enumerate_windows,
    get_work_area, sample_system_metrics, MonitorInfo, PreviewFrame, SystemMetrics, WindowInfo,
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
            audio_tcp_endpoint: Some("tcp://127.0.0.1:45123".into()),
            stream_endpoints: vec!["rtmps://a.rtmp.youtube.com:443/live2/SECRET_KEY".into()],
            record_path: None,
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
        assert!(args.contains(&"fullres".to_string()));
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
        assert!(fc.contains("out_color_matrix=bt709"));
        assert!(fc.contains("format=nv12"));
        assert!(args.contains(&"nv12".to_string()));
    }

    #[test]
    fn redacts_secrets_in_tee_and_srt_urls() {
        let mut spec = sample_spec();
        spec.stream_endpoints = vec![
            "rtmps://a.rtmp.youtube.com:443/live2/ULTRA_SECRET_YT".into(),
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
    fn dpapi_round_trip_protects_stream_key() {
        let mut dest = SavedDestination::empty(PlatformId::YouTube);
        dest.set_stream_key("abcd-1234-efgh-5678");
        assert!(dest.has_key());
        assert!(!dest.encrypted_key_hex.contains("abcd-1234"));
        assert_eq!(dest.decrypt_stream_key().as_deref(), Some("abcd-1234-efgh-5678"));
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
}
