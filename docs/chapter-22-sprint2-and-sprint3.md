# Chapter 22 — Sprint 2 & Sprint 3: Production Reliability, Audio DSP, Overlays, Dual Canvas & Instant Replay

This chapter documents the combined Sprint 2 (core usability & reliability) and Sprint 3 (flagship streaming features) upgrade across **PC Studio**, **PC Receiver**, and **Android**.

## 1. Sprint 2 — Core Usability & Production Reliability
- **PC Audio Device Pickers, Surround Downmix & DSP (`livora-audio/pc_capture.rs`, `studio_ui.rs`):**
  - Wired `list_output_devices()` and `list_input_devices()` into `Settings -> Audio` with persisted `selected_output_device` / `selected_input_device`.
  - Added 1-pole **80 Hz mic high-pass filter** (`mic_high_pass`) to remove fan/desk rumble.
  - Added proper **7.1 / 5.1 / quad surround downmix** preserving Center dialogue and all rear/side channels without pre-limiter clipping.
  - Wired word-boundary `is_call_mode_label()` Bluetooth Hands-Free warning (no false positives on `"Discord"` / `"Scope"` / `"Cisco"`) and real WASAPI init/fallback error display in the Audio panel.
  - Drops old WASAPI streams before opening new ones on device switches (`restart_audio()`) to prevent exclusive-driver busy errors.
  - Fixed Noise Gate label at `-80 dB` to display `"off"` instead of `"open"`.
- **Wired `StudioScene` Fields (`studio_ui.rs`):**
  - Switching scenes now applies `show_desktop_audio` and `show_mic_audio` via `apply_scene()`, restarting audio cleanly when changed.
  - Scene Manager exposes `Desk`, `Mic`, and `Phone (saved)` checkboxes (`show_phone_source` is saved for the future PC Phone PiP compositor and labeled accordingly).
- **Platform Ingest Warnings (`studio_ui.rs`):**
  - Wired `PlatformId::max_bitrate_kbps()` into both `STREAM` summary and `Stats & Hardware`, accounting for VBR `1.5x` peak maxrate and reporting all active platform warnings (including HEVC/AV1 on Twitch/Kick).
- **Auto-Reconnect Supervision (`studio_ui.rs`):**
  - Single exponential backoff reconnect loop (up to 5 attempts, `2s -> 30s`) when a genuine live PC Studio stream drops unexpectedly (`config.auto_reconnect`), resetting retry count only after 10s of sustained healthy encoding.
- **Close-While-Live Protection & Native Folder Picker (`main.rs`, `win32_sys.rs`):**
  - Intercepts `close_requested()` when any PC Studio (including pending auto-reconnect) or Phone Capture session is live/recording and displays a clean **`Cancel` / `Stop & Exit`** modal.
  - Added STA-COM-guarded, owner-window-attached Win32 `pick_folder_dialog()` (`SHBrowseForFolderW`) wired to **`Browse...`** in `Settings -> Recording`.
- **UI Polish (`studio_ui.rs`):**
  - Removed duplicate title bar on in-app `Float` windows and fixed asymmetric `Native` display checks in `Settings -> Video`.
- **USB Fast-Replug Tunnel Verification (`livora-net/usb_watcher.rs`):**
  - Periodically verifies `adb reverse --list` (every ~6s) with exact token matching (`tcp:<port>` on both local and remote columns) and 2-strike tolerance so active high-bitrate USB streams are never disrupted by transient `adb` timeouts.
- **Android Hardening (`AudioMixer.kt`, `ThermalGovernor.kt`, `ReplayBuffer.kt`, `RtmpStreamMuxer.kt`, `StreamSession.kt`, `StreamSessionStateMachine.kt`, `OverlayControllerService.kt`, `StreamConfigScreen.kt`):**
  - Replaced hard PCM clipping with a transparent knee soft limiter (`0.95` threshold + `tanh` knee) in `AudioMixer`.
  - Added upward cool-down thermal recovery (after 3 consecutive cool evaluations) in `ThermalGovernor`, paired with `StreamSession`'s idempotent `baseBitrateBps` restoration and `StreamSessionStateMachine.onRecovered()` (prevents downward bitrate compounding and clears `Degraded` state).
  - Upgraded `ReplayBuffer` default to **`30s / 80 MB`** with `bufferedSeconds()` and synced docs & in-app `UserGuideScreen` honestly (`video-only`).
  - Added lock-synchronized generation-counter stale callback protection in `RtmpStreamMuxer` (`connect()`, `disconnect()`, and `onAuthSuccess()`).
  - Hardened Kick/Twitch chat `WebView` (`allowFileAccess = false`, `allowContentAccess = false`).
  - Fixed integer truncation in `StreamConfigScreen` (`0.8 Mbps` instead of `0 Mbps`).
- **YouTube RTMPS TLS Hostname Fix & Persistent PC Log (`config.rs`, `engine.rs`, `studio_ui.rs`, `StreamPlatform.kt`, `StreamConfigScreen.kt`):**
  - Fixed default/backup YouTube RTMPS endpoints from `rtmps://a.rtmp.youtube.com` / `b.rtmp.youtube.com` to **`rtmps://a.rtmps.youtube.com:443/live2`** / **`b.rtmps.youtube.com:443/live2?backup=1`** to match YouTube's TLS certificate SAN (`*.rtmps.youtube.com`, which caused FFmpeg 9.1 `gnutls` hostname verification failure). Added automatic URL migration in `StudioConfig::load()`.
  - Persisted redacted FFmpeg console output to `%APPDATA%\Livora\pc_studio.log` (reset on each session start) so live stream errors can always be inspected.
  - Removed `-thread_queue_size 1024` from the `tcp://` `s16le` audio input in `encoder.rs` (rejected by FFmpeg 9.1 with `Invalid argument`).
  - Added CQP-while-streaming warning in `ingest_warning()` (`YouTube/Kick/Twitch prefer CBR`).

## 2. Sprint 3 — Flagship Differentiators (Free Forever)
- **Rolling Live Stats Graphs (`studio_ui.rs`):** Crisp monochrome sparklines for **FPS**, **Mbps**, **CPU %**, and **RAM MB** (60-second history) inside `Stats & Hardware`.
- **PC Studio 60s Instant Replay (`encoder.rs`, `engine.rs`, `studio_ui.rs`, `main.rs`):** Optional rolling `-f segment` (`6 x 10s` MKV wrap, `onfail=ignore` so disk hiccups never drop a live stream) cleared on session start, tracked by active session directory, with non-blocking background `Save Replay` export (skipping the currently-open newest MKV segment) and in-app **`Ctrl+Shift+F10`** hotkey (works while Livora is focused; listed in `Settings -> Hotkeys` and `User Guide`).
- **Optional Text & PNG Image Overlays (`encoder.rs`, `studio_ui.rs`):** New **`Overlays`** tab in `Settings` (empty/off by default, zero forced Livora branding) with explicit Windows `fontfile=` probing (preventing FFmpeg 9.1 Fontconfig access violation crashes), `:expansion=none`, safe apostrophe/delimiter escaping, missing-image warning, and unified `-filter_complex` PNG `overlay=` (`format=auto`) compositing on **both** `ddagrab` and `gdigrab`/Window.
- **Dual-Canvas `9:16` Vertical Recording (`encoder.rs`, `studio_ui.rs`):** Center-cropped `9:16` vertical MKV secondary output for Shorts/Reels via unified `split=2` on both `ddagrab` and `gdigrab`/Window, using safe narrow/portrait crop clamping and mirroring exact encoder preset/tune/RC/CQP/color/GOP flags.

## 3. Honest Remaining Roadmap (Native D3D11 / Service / OAuth)
The following major architecture items remain intentionally unimplemented (no stubs masked as working):
- **Spout2 DXGI shared handle** (requires replacing `WGPU_BACKEND=gl` with native D3D11 interop)
- **Windows 11 Virtual Camera COM DLL** (`native/vcam-source/` returns `E_NOTIMPL`)
- **Moving Android `StreamSession` ownership into `StreamingForegroundService`**
- **PC Studio live Phone Facecam PiP compositor** (currently separate Studio / Phone modes)
- **PC Studio system tray, global OS-wide `Ctrl+Shift+F10` hook, automatic `backup_url` failover, `hwnd`-pinned window capture, and weighted dock drop-gap math**
- **Android SRT/Enhanced RTMP HEVC/ABR & optional YouTube OAuth**
