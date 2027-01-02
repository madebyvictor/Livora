# Chapter 23 — Live-Switch Video Pipe, Stream Health Telemetry & Unified Console

This chapter resolves three real-world streaming failures discovered during live YouTube PC Studio testing:
1. **Live Source Desync (`Entire Screen` shown in UI while `File Explorer` remained live):** Switching `Sources` while broadcasting previously updated only the preview, leaving FFmpeg locked to the old `gdigrab -i title=...` window.
2. **File Explorer Black Title Bar, `gdigrab` `error 8`, and Window-Close Freeze:** `gdigrab` captured Win11 File Explorer with a solid black header, hit `ERROR_NOT_ENOUGH_MEMORY` (`error 8`) at 60 fps, and stalled YouTube buffering when the window closed.
3. **Fragmented Console Logs & Missing Stream Health Window:** App events (`tracing`) did not appear inside the in-app Console, `pc_studio.log` was wiped on every session start, and there was no dedicated telemetry panel for encode speed, frame duplication, window liveness, or audio pipe queue pressure.

## 1. Live-Switchable `PrintWindow` / BitBlt Raw Video Pipe (`win32_sys.rs`, `encoder.rs`, `engine.rs`)
- Added **`ReusableBgraCapturer`**: caches Win32 memory DCs, bitmaps, cursor hotspot (`GetIconInfo` only when `hCursor` changes, avoiding 120 kernel GDI alloc/free syscalls/sec), and the pre-allocated BGRA frame buffer (removed wasted 8.3 MB memset before `GetDIBits`), draws the mouse cursor via `GetCursorInfo` + `DrawIconEx`, uses `PrintWindow(PW_RENDERFULLCONTENT)` with all-black DX12/Vulkan `DWMWA_EXTENDED_FRAME_BOUNDS` fallback, and cleanly releases all GDI handles on `Drop`.
- Added **`RawVideoSender`** (`rawvideo -pix_fmt bgra` over local loopback TCP with `timeBeginPeriod(1)` deadline pacing) used for **Single Window** and non-DXGI **Display** captures:
  - **0 ms live source switching** between open windows or displays via `switch_live_source()` with zero RTMP disconnect.
  - **Zero `gdigrab` black title bars or `error 8` memory leaks.**
  - **Fast NV12 path (`encoder.rs`):** Since `ReusableBgraCapturer` already scales & letterboxes to target dimensions, FFmpeg skips redundant Lanczos resampling and runs `scale=out_color_matrix=bt709:out_range=tv:flags=fast_bilinear,format=nv12` (**+21% encode speed** on RTX 4050: `6.17x` vs `5.10x`).
  - **Reduced contention:** `RawVideoSender` only takes `stats_arc.write()` on state change or every `0.5s`, and the dashboard preview thread drops to `10 fps` eco mode while `RawVideoSender` is live (eliminating duplicate 60 fps `PrintWindow` calls).
  - **Clean OLED fallback slate** (`SOURCE CLOSED` / `WINDOW MINIMIZED` / `CAPTURE LOST`, built-in 5x7 pixel font, zero extra crates) streamed at exact target FPS when a captured window closes or minimizes so YouTube never buffers or drops.
- **GPU `DXGI ddagrab`** remains the zero-copy fast path for **Entire Screen** (`60-240 fps`). When preview selection diverges from an active `ddagrab` broadcast, **Sources** and **Stream Health** display an unmistakable **`SOURCE MISMATCH`** banner with a 1-click **`Apply Live`** button.
- Flushes trailing FFmpeg `stderr` line buffers on EOF so final error messages are never lost.

## 2. Unified Timestamped Redacted Console & Rotating File (`engine.rs`, `studio_ui.rs`)
- Replaced plain strings with structured `LogEntry { time_hms, level, text }` (`MAX_LOG_LINES = 600`) using Win32 `GetLocalTime` (`HH:MM:SS`).
- Every app event (startup, audio init/errors, BT warning, source switches, window close/minimize fallbacks, reconnect retries, scene switches, replay results) and every FFmpeg stderr line passes through `redact_line_secrets()` and writes to **both** the in-app **Console Log** and append-only rotating `%APPDATA%\Livora\pc_studio.log` (rotates to `pc_studio.log.prev` at 5 MB; never wipes prior crash logs).
- Pinned toolbar in **Console Log** (no nested scroll areas): filter pills (`All`, `Warn`, `Error`, `FFmpeg`, `App`), text search, `Auto-scroll` toggle, `Copy All`, `Open Log File`, and `Clear View`.

## 3. Dedicated `Stream Health` Panel (`PanelId::Health`)
- Dockable into **Center / Left / Right / Bottom**, **Float**, or detached **OS Window** (accessible via the **`Health`** toolbar button, `Panels`, and `Tools`).
- Computes a real runtime verdict (`IDLE`, `HEALTHY`, `PIPELINE ERROR`, `BOTTLENECKED`, `DROPPING FRAMES`, `SOURCE STALLED`, `WINDOW CLOSED`, `FALLBACK SLATE`, `RECOVERING`, `AUDIO RISK`, `SOURCE MISMATCH`), distinguishing disabled audio tracks as `OFF`.
- Displays real FFmpeg progress telemetry (`PID`, `frame`, `fps`, `capture_fps`, `speed_x`, `q`, `bitrate`, `total_size_mb`, `out_time`, `dup`, `drop`, `reconnects`, redacted endpoint, last error), real WASAPI/pipe audio telemetry (`format`, `peak dBFS`, `overruns`, `underruns`, `queue X/32`, `dropped chunks`), and rolling 60s monochrome sparklines (`FPS`, `Mbps`, `Speed x`, `CPU %`, `RAM MB`).
- Fixed **Stats & Hardware** to report the actual active backend/source instead of hardcoded labels.

## 4. Deep Audit & Cross-Platform Smoothness Hardening (PC + Android)
Following a 3-agent read-only audit across capture, audio DSP, desktop UI, USB watcher, and Android:
- **PC Encoder & Security (`encoder.rs`, `config.rs`, `engine.rs`, `win32_sys.rs`):**
  - Fixed Intel QSV `nv12` forcing across all paths and `av1_qsv` QP clamping (`1..=51` instead of doubling).
  - Kept `-flags +global_header` when muxing SRT alongside file outputs and added `:bsfs/v=dump_extra` on the MPEG-TS SRT tee slave (verified live on FFmpeg 9.1).
  - Switched local `record_path` tee slave to `onfail=ignore` during live broadcasts so disk-full errors never kill an active stream.
  - Gated NVENC multipass/AQ/lookahead off under `RateControl::Cqp`; removed `\%` double-escaping in `escape_drawtext` with `:expansion=none`; capped vertical secondary bitrate.
  - Hardened secret redaction for keys containing `/`, escaped `\'`/`\|`, and repeated/case-insensitive SRT query parameters.
  - Verified live FFmpeg 9.1: `bsfs/v=dump_extra` tee (`EXIT=0`), `drawtext` literal `%` with Windows `fontfile=` (`EXIT=0`; without `fontfile=`, FFmpeg 9.1 Gyan builds crash with `0xC0000005`), and `rawvideo` BGRA `fast_bilinear` `nv12` + `split=2` 9:16 vertical (`EXIT=0`).
  - Wrapped `timeBeginPeriod(1)` in RAII `TimerPeriodGuard`, added `LogSource` (`App`/`Ffmpeg`) separation on `LogEntry`, replaced `BufReader` in stderr reader with raw byte line splitting, hardened `dpapi_protect`/`dpapi_unprotect` non-Windows failure, and removed dead `ddagrab` / `sample_buf` leftovers.
  - Added PID-unique atomic config saves with retry + `sync_all()`, `NaN`/0 clamps, and `PanelId::Health` layout backfill.
- **PC Audio, Record & USB (`pc_capture.rs`, `livora-record/src/lib.rs`, `usb_watcher.rs`):**
  - Replaced stateless per-callback linear resampling with stateful phase+prev-frame resampling and pre-allocated scratch buffers; moved device lookup inside enabled checks (no false disabled-track warnings); applied 80 Hz HPF before noise gate peak detection with 3 dB hysteresis and smoothed gain/mute ramps; normalized 7.1/5.1/quad downmix and made `soft_limit` C1-smooth above `0.95`.
  - Released `statuses` mutex before reaping dead multistream targets; dropped stereo pairs cleanly; raised MP4 finalize grace window to `20s`.
  - Fixed 100% CPU busy-loop in `usb_watcher.rs` when watch channels close, made `adb` probe async with 3s timeout, and capped `install -r` retries.
- **PC Desktop UI & Responsiveness (`studio_ui.rs`, `main.rs`):**
  - Eliminated uncapped 240 FPS spin caused by audio meters / replay export; paced meter updates at `33 ms` only when `Audio` or `Health` is visible (`100 ms` during replay export).
  - Snapshotted `engine.stats()` once per frame, added 300 ms debounced `config.save()` (flushed in `on_exit`), fixed downward same-zone drag-to-reorder off-by-one, added dock/OS-window controls to `Float` panels, added `set_clip_rect` + `anim_rects` pruning, guarded `Save Replay` & `start_test_recording_3s()`, fixed `toggle_preview()` copy-paste log, fixed `ConsoleFilter::Ffmpeg`/`App` using `LogSource` + `Copy Filtered` + filtered/total count, synced active `Scenes` audio checkboxes, guarded `Output` W/H & `Overlays` validation, shrunk top-right resize zone away from Close button, and scaled the `User Guide` modal to small viewports.
- **Android Reliability, Audio, Security & Parity:**
  - `AudioMixer.kt`: C1-smooth `softLimit` and 25 ms sustained underrun threshold before re-arming prebuffer.
  - `RtmpStreamMuxer.kt`: serialized `disconnect()` resets under `clientLock`, guarded stale `connect()` sockets by generation, and redacted slash-containing keys and URLs inside `onConnectionFailed`.
  - `StreamSessionStateMachine.kt` & `StreamSession.kt`: invoked `onStateChange` outside lock, added 15s `Connecting` watchdog, coalesced `onNetworkAvailable()`, serialized mic-stall bypass with `audioRouteLock` + 2-frame hysteresis + `audioMixer.clear()`, made `baseBitrateBps` mutable via `setLiveBitrateMbps()`, applied thermal reduction in `FPS_CAPPED_30`/`USER_ACTION_REQUIRED` with separate thermal/network degradation tracking, bounded RTMP reconnect flush to 10s, removed duplicate LAN `onResumed()`, and guarded `resizeCaptureLocked()` / `start()` failure cleanup.
  - `ThermalGovernor.kt`: added `0.05f` recovery hysteresis and single-rung step-up recovery.
  - `StreamKeyStore.kt`: migrated legacy `a.rtmp.youtube.com` / `b.rtmp.youtube.com` URLs to `*.rtmps.youtube.com`.
  - `ReplayBuffer.kt`: lowered default heap cap from `80 MB` to `48 MB` to avoid OOM on standard Android heaps; fixed KDoc placement.
  - `OverlayControllerService.kt`: wrapped expanded panel in bounded `ScrollView` for landscape, added cutout mode (API 28+) & `currentWindowMetrics` (API 30+), and locked down chat `WebView` with HTTPS domain allowlist and denied file/multi-window/permission access.
  - `StreamViewModel.kt`, `StreamConfigScreen.kt`, `UserGuideScreen.kt`: fixed RTMP preset bitrate clamping, used `roundToInt()` on sliders, and aligned the built-in guide with PC Studio / Phone shortcuts, 48 MB replay cap, and USB/LAN vs RTMP differences.
