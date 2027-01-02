# Chapter 27 — `v0.2.1`: Decoupled Real-Time Video Pipe, FLV DTS Fix & Alt+Tab Window Picker

## Root Causes Diagnosed from Live YouTube Session Logs

1. **Silent 2-Second TCP Write Timeout Suicide (`audio:1KiB`, `video:23KiB`)**
   - Opening YouTube RTMPS (`rtmps://a.rtmps.youtube.com:443`) + initializing `h264_nvenc` took ~3 seconds in real sessions (`16:19:51 -> 16:19:54`, `16:23:51 -> 16:23:54`).
   - Both `RawVideoSender` and `LoopbackPcmSender` used `set_write_timeout(2s)` and silently `break`d on `TimedOut`, leaving FFmpeg streaming only video (`audio:1KiB`) or only audio (`video:23KiB`).
2. **Synchronous Capture Inside Video Pacing Loop + Slow `HALFTONE` Scaling**
   - Blocking `PrintWindow` + CPU `HALFTONE` `StretchBlt` inside the sender loop slowed video below 1.0x real-time while 48 kHz audio kept running at 1.0x wall-clock, causing YouTube buffering and muxer drift.
3. **FLV Negative DTS `-12` Crash & False Header Errors**
   - Streaming RTMP/FLV with `-bf 2` and missing timestamp flags triggered `Packets poorly interleaved, failed to avoid negative timestamp -12 in stream 0` and `Failed to update header with correct duration/filesize` on stop.
4. **Stale Window Picker, Non-App Popup Windows & Raw `0x80070005` Error**
   - `self.windows` only updated on manual refresh, allowing closed windows to linger and hiding newly opened games.
   - `enumerate_windows()` did not apply canonical Alt+Tab ownership/tool-window filters, letting transient launcher popups (`SplashScreen`, `800x450`) appear and lock the canvas size under `Native` resolution.
   - `0x80070005` (`E_ACCESSDENIED`) from Windows Microphone Privacy settings surfaced only as a raw COM error string in logs.

## Permanent Fixes

- **[`livora-pc/crates/livora-capture/src/engine.rs`](../livora-pc/crates/livora-capture/src/engine.rs)**
  - Added `write_all_resilient()` (tolerates up to 30s of startup/backpressure without killing sender threads on transient `TimedOut`/`WouldBlock`, while exiting within 500 ms on stop and explicitly logging unexpected pipe closure).
  - Rebuilt `RawVideoSender` as a decoupled **double-buffered capture thread (`livora-pc-vcap`) + strict 1.000x wall-clock pacing thread (`livora-pc-vout`)** using zero-allocation `std::mem::swap`. Slow, minimized, or closed windows now hold the last valid frame or OLED fallback slate at exact target FPS.
  - Added `video_pipe_alive`, `audio_pipe_alive`, and `pipe_error` to `PcStreamStats`.
- **[`livora-pc/crates/livora-capture/src/encoder.rs`](../livora-pc/crates/livora-capture/src/encoder.rs)**
  - Forced `-bf 0` for live RTMP/FLV endpoints (preventing negative DTS crashes) and added `-avoid_negative_ts make_zero`, `-max_interleave_delta 0`, and `-flvflags no_duration_filesize`.
- **[`livora-pc/crates/livora-capture/src/win32_sys.rs`](../livora-pc/crates/livora-capture/src/win32_sys.rs)**
  - Added canonical Alt+Tab filtering (`WS_EX_TOOLWINDOW`, `WS_EX_NOACTIVATE`, `GW_OWNER` unless `WS_EX_APPWINDOW`, plus `SplashScreen` exclusion).
  - Switched live `ReusableBgraCapturer` stretch mode from CPU-heavy `HALFTONE` to fast `COLORONCOLOR`.
- **[`livora-pc/crates/livora-audio/src/pc_capture.rs`](../livora-pc/crates/livora-audio/src/pc_capture.rs)**
  - Translated `0x80070005` / `Access is denied` into a plain-English Windows Microphone Privacy fix message.
- **[`livora-pc/apps/livora-desktop/src/studio_ui.rs`](../livora-pc/apps/livora-desktop/src/studio_ui.rs)**
  - Auto-refreshes open windows every `1.2s` in `Single Window` mode (plus instant refresh on dropdown click, tab switch, and `Go Live`).
  - Separates minimized windows below a divider, warns on closed/minimized selections, blocks starting on a closed/minimized HWND, and prevents tiny popup windows (`< 1280x720`) from shrinking a `Native` live-switch canvas below monitor size.
  - Surfaces real-time `PIPE LOST`, `WINDOW CLOSED`, `STALLED`, `SLOW`, and `MIC BLOCKED` alerts in both **Stream Health** and the **bottom action strip**, with a one-click **`Open Mic Privacy Settings`** button.
- **[`livora-pc/crates/livora-capture/src/lib.rs`](../livora-pc/crates/livora-capture/src/lib.rs)**
  - Extended `builds_rawvideo_pipe_args_without_gdigrab_or_tqs` to assert `-bf 0`, `-avoid_negative_ts`, `-max_interleave_delta`, and `no_duration_filesize` for live RTMP/FLV streams.
