//! Livora PC Game Streaming Studio crate.
//!
//! Provides real Win32 display/window enumeration, hardware GPU encoder probing
//! (NVENC / AMF / QSV / x264), Windows DPAPI encrypted destination storage,
//! lightweight dashboard thumbnail preview, and single-encode FFmpeg streaming/recording.

pub mod config;
pub mod encoder;
pub mod engine;
pub mod win32_sys;

pub use config::{
    CaptureSourceKind, DockPosition, OutputResolution, PanelId, PlatformId, SavedDestination,
    StudioConfig, StudioScene,
};
pub use encoder::{build_ffmpeg_args, default_pc_recordings_dir, escape_tee_path, probe_encoders, EncoderInfo, EncoderProbeResult, StreamJobSpec};
pub use engine::{PcStreamEngine, PcStreamStats};
pub use win32_sys::{
    capture_region_thumbnail, capture_window_thumbnail, enumerate_monitors, enumerate_windows,
    get_work_area, sample_system_metrics, MonitorInfo, PreviewFrame, SystemMetrics, WindowInfo,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_nvenc_single_rtmp_args() {
        let spec = StreamJobSpec {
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
            encoder_id: "h264_nvenc".into(),
            output_width: 1920,
            output_height: 1080,
            fps: 60,
            bitrate_kbps: 6000,
            keyframe_secs: 2,
            audio_tcp_endpoint: Some("tcp://127.0.0.1:45123".into()),
            stream_endpoints: vec!["rtmps://a.rtmp.youtube.com:443/live2/TEST".into()],
            record_path: None,
        };
        let args = build_ffmpeg_args(&spec);
        assert!(args.contains(&"h264_nvenc".to_string()));
        assert!(args.contains(&"cbr".to_string()));
        assert!(args.contains(&"120".to_string())); // 60 fps * 2s GOP
        assert!(args.contains(&"flv".to_string()));
    }

    #[test]
    fn builds_single_encode_tee_for_stream_and_record() {
        let spec = StreamJobSpec {
            source_kind: CaptureSourceKind::Window,
            monitor: None,
            window_title: "Counter-Strike 2".into(),
            use_dxgi: false,
            encoder_id: "libx264".into(),
            output_width: 1280,
            output_height: 720,
            fps: 60,
            bitrate_kbps: 4500,
            keyframe_secs: 2,
            audio_tcp_endpoint: None,
            stream_endpoints: vec!["rtmps://a.rtmp.youtube.com:443/live2/K1".into()],
            record_path: Some(std::path::PathBuf::from(r"C:\Videos\Livora\test.mp4")),
        };
        let args = build_ffmpeg_args(&spec);
        assert!(args.contains(&"tee".to_string()));
        let tee_arg = args.last().unwrap();
        assert!(tee_arg.contains("flv"));
        assert!(tee_arg.contains("mp4"));
        assert!(tee_arg.contains("title=Counter-Strike 2") || args.contains(&"title=Counter-Strike 2".to_string()));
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
}
