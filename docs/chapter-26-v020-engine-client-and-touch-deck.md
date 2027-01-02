# Chapter 26 — `v0.2.0` Headless Media Worker, Desktop Thin Client & Android Touch Deck

## Summary

This chapter completes the three core slices of Livora `v0.2.0`, turning the initial `livora-ipc` + `livora-engine` foundation from Chapter 25 into a working split-process streaming architecture while keeping the native Rust `eframe`/`wgpu` desktop UI (Option A).

## 1. Full Media Worker inside `livora-engine` & Release Packaging

- Added `livora-audio` to [`livora-pc/apps/livora-engine/Cargo.toml`](../livora-pc/apps/livora-engine/Cargo.toml).
- Wired full pipeline ownership inside [`livora-pc/apps/livora-engine/src/main.rs`](../livora-pc/apps/livora-engine/src/main.rs):
  - `PcAudioCapture::start_with_devices` and `PcAudioControls` (desktop loopback + microphone capture, high-pass filter, gain, mute, noise gate, PCM sink forwarding directly into `PcStreamEngine` audio queues).
  - Real `probe_encoders()`, `enumerate_monitors()`, `enumerate_windows()`, `StreamJobSpec`, and `start_with_video_source()` for `StartStream` and `StartRecord`.
  - Live `SwitchScene` support using `switch_live_source()` when the live-switch pipe is active plus per-scene desktop/mic audio mute flags.
  - Background instant replay export via `save_replay_from_segments()` guarded by an atomic in-flight flag.
  - Clean `StopStream` / `StopRecord` / `Shutdown` teardown dropping both the FFmpeg subprocess and audio capture handles.
  - Incremental `GetLogs` backed by `PcStreamEngine::recent_logs()` and real `GetHealth` backed by `PcStreamStats` + `sample_system_metrics()`.
  - Unit test `enforces_auth_and_updates_audio_controls` verifying unauthenticated rejection, `Ping`, constant-time `Auth`, gain clamping, mute toggles, `GetHealth`, and `Shutdown`.
- Updated [`.github/workflows/build.yml`](../.github/workflows/build.yml) to compile, upload, bundle (`Livora-2.0-Windows-Bundle.zip`), and release `livora-engine.exe` alongside `livora-desktop.exe` and `Livora.apk`.

## 2. Thin Restartable `EngineClient` Bridge in `livora-desktop`

- Added `livora-ipc` dependency in [`livora-pc/apps/livora-desktop/Cargo.toml`](../livora-pc/apps/livora-desktop/Cargo.toml).
- Added [`livora-pc/apps/livora-desktop/src/engine_client.rs`](../livora-pc/apps/livora-desktop/src/engine_client.rs):
  - Token discovery via `LIVORA_ENGINE_TOKEN` or `%APPDATA%\Livora\engine.token`.
  - Detached `spawn_engine_exe(lan_bind)` with `CREATE_NO_WINDOW` (loopback `127.0.0.1:19874` by default, optional `--bind 0.0.0.0:19874` for LAN Touch Deck).
  - Fast 450 ms connect / 1200 ms I/O timeout polling (`poll_engine_snapshot()`) and command dispatch (`send_engine_command()`).
- Wired async non-blocking polling (`poll_engine_async`) and command execution (`send_engine_cmd_async`) into [`livora-pc/apps/livora-desktop/src/studio_ui.rs`](../livora-pc/apps/livora-desktop/src/studio_ui.rs), adding the **Headless Engine (v0.2.0)** panel inside **About** with:
  - Live `PID`, `RAM`, `FPS`, `Drop`, and masked session token readout.
  - `Launch Headless Engine`, `Allow LAN Touch Deck` toggle, `Check Token Path`.
  - Remote actions: `Go Live via Engine`, `Record`, `Save Replay`, `Stop`, `Shutdown Engine`.
- Updated [`livora-pc/apps/livora-desktop/src/main.rs`](../livora-pc/apps/livora-desktop/src/main.rs) so the close-confirmation dialog recognizes an active headless broadcast and offers **`Keep Engine Live`** (closing only the UI while the engine keeps broadcasting) alongside `Cancel` and `Stop & Exit` (synchronously stopping the headless engine before closing).

## 3. Android Touch Deck (`livora-ipc` Client)

- Added [`app/src/main/java/dev/livora/core/ipc/LivoraIpcClient.kt`](../app/src/main/java/dev/livora/core/ipc/LivoraIpcClient.kt):
  - Pure JVM `Socket` + `DataInputStream`/`DataOutputStream` + `org.json.JSONObject` implementation matching the `livora-ipc` wire format (4-byte big-endian length prefix + UTF-8 JSON envelope).
  - `TouchDeckPrefs` storing host, port, and session token via `EncryptedSharedPreferences` (`AES256_SIV` / `AES256_GCM`).
- Added [`app/src/main/java/dev/livora/ui/screens/TouchDeckScreen.kt`](../app/src/main/java/dev/livora/ui/screens/TouchDeckScreen.kt):
  - OLED Obsidian interface for USB (`adb reverse tcp:19874 tcp:19874`, host `127.0.0.1`) or tokenized LAN control.
  - Live `Go Live` / `Stop Stream`, `Record` / `Stop Rec`, `Save Replay`, `Disconnect`, `Health` bar (`FPS`, `Speed`, `Drop`, `RAM`), dynamic `Scenes` `FlowRow`, and `Desktop / Game` + `Microphone` mute toggles and gain sliders (0%–200%).
- Wired the **PC Touch Deck** row under **System** in [`HomeScreen.kt`](../app/src/main/java/dev/livora/ui/screens/HomeScreen.kt) and navigation state in [`MainActivity.kt`](../app/src/main/java/dev/livora/ui/MainActivity.kt).

## Verification Notes

- Verified pure OLED monochrome styling with zero emojis, zero glowing dots, and zero mock/fallback telemetry.
- Pushed as `4639408` and verified green on GitHub Actions run `53284855717` (`Test & Build Windows Receiver EXE`, `Build Android APK`, and `Package Plug-and-Play Windows Bundle`).
- Unified release version strings bumped to `0.2.0` (`versionCode = 2`, `CURRENT_WINDOWS_BUILD = 2`), tagged `v0.2.0`, and published alongside `livora-engine.exe` on GitHub Releases and `livora.atlasresearchlabs.online`.
