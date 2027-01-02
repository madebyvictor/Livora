# Livora (`v0.2.8`)

Free, ad-free, watermark-free **Windows + Android** screen/game streaming and facecam platform with zero capture card required.

Connect your Android device to Windows over **USB (`adb reverse`)** or **Wi-Fi 5/6 LAN** for low-latency H.264/HEVC video, separate Game + Microphone audio tracks, Camera2 facecam controls, OBS Spout2 bridge, 0% CPU MP4 recording, 60s instant replay hotkey, multistream fan-out, and Win11 virtual camera bridge.

## Roadmap & Status

| Milestone | Status | Description |
|---|---|---|
| Legacy Phases 0-5 | Done | Android probe, OpenGL ES zero-copy pipeline, state machine, thermal governor, RTMP, MP4, replay clips, multistream engine |
| **Livora 2.0 M1** | Done (PC verified) | Android `AudioPlaybackCapture` (game + mic) + `TcpLanMuxer` (`LVR1`) + Rust Windows receiver (`wgpu` NV12->RGB preview, WASAPI audio, live HUD) |
| **Livora 2.0 M2** | Implemented | Android `CameraCaptureManager` (Camera2 facecam + live PC controls) + `livora-spout` SHM publisher (native DXGI shared handle pending) + real Game/Mic peak meters |
| **Livora 2.0 M3** | Implemented | `livora-record`: `-c:v copy` (0% video re-encode) MP4 recording + mixed Game/Mic 192k AAC-LC software audio, 60s keyframe-aligned replay buffer + `Ctrl+Shift+F9` global hotkey, RTMP/RTMPS/SRT multistream fan-out (`ffmpeg` required) |
| **Livora 2.0 M4** | Stub / Bridge Ready | `livora-vcam` SHM bridge + cached Win11 build/COM probe + companion C++17 `native/vcam-source/` stub (`DllGetClassObject`/`DllRegisterServer` return `E_NOTIMPL` until COM source is completed) |
| **USB Plug-and-Play & Quality** | Done (Device verified) | `UsbAutoWatcher`, Capture Card view (`Tab` drawer, `H` HUD, `F11` Fullscreen, `R` Rotate), Android 14/15 single-app capture + live portrait/landscape rotation, SPS-locked decoder, stereo `AudioSource.MIC` + BT Hands-Free warning |
| **Phase 4A -- Unlocked Perf** | Done (Build verified) | User-unlocked `30/60/90/120` FPS, **HEVC (H.265)** toggle + HEVC SPS parser, `5–100 Mbps` USB/LAN bitrate slider & PC chips, fixed `ThermalGovernor` scale + **Max / Balanced / Cool** modes |
| **OLED Obsidian UI & Guide** | Implemented | Pure `#000000` monochrome redesign across Android & Windows, zero dots/pulsing animations/colored stamps/emojis, "The Bridge" emblem (Android adaptive icon + Windows titlebar/taskbar icon), hairline segmented controls & toggles, built-in offline **User Guide** (`F1` on PC, `Guide` on phone) |
| **Direct RTMP Platform Setup** | Done (YouTube verified live) | Real **YouTube**, **Kick**, **Twitch**, and **Custom RTMP/RTMPS** picker, encrypted per-platform keys, redacted logs, zero-based A/V PTS rebasing, fixed 16:9 canvas, H.264 CBR lock, platform bitrate caps |
| **Floating Gaming Overlay (Phases 1–3)** | Done (device verified) | Round movable Livora button, tap-outside dismiss, `Mic`/`Game Audio`/`Clip`/`Pause` (`STREAM PAUSED` OLED slate)/`Stats`, native login-free **YouTube InnerTube Chat** + desktop-UA Kick/Twitch chat, live gain & bitrate `More` drawer, saved Profiles, Share-to-Livora, Quick Settings tile |
| **Action-First Studio Home Screen** | Done (device verified) | Zero-duplicate OLED Obsidian **Go Live** launcher, single-row real-icon **Destinations** (`YouTube`, `Kick`, `Twitch`, `PC Capture`), Saved Profiles, live **System** checklist, and collapsible **Device** hardware details |
| **Broadcast Audio Smoothness Fix** | Implemented | Eliminated rhythmic audio cutting ("railway track" stutter): sample-accurate AAC/video PTS rebasing (zero coroutine jitter), zero-alloc `ShortArray` ring-buffer `AudioMixer` with 40 ms pre-buffer + smooth underrun decay, dedicated `THREAD_PRIORITY_AUDIO` capture threads, 1024-frame AAC-aligned buffers, 192 kbps stereo AAC-LC, and `micCaptureActive` guard |
| **Bug Hunt & Honesty Hardening** | Implemented | Fixed race conditions & leaks across `LocalMp4Muxer`, `RtmpStreamMuxer`, `MediaCodecVideoEncoder`, `MediaCodecAudioEncoder`, `TcpLanMuxer`, `StreamSession`, `OverlayControllerService`, `YouTubeLiveChatClient`, `CameraCaptureManager`, `Mp4Recorder`, `MultistreamEngine`, and `remux_annexb_to_mp4`; added OS mic-silenced detection (`MIC BLOCKED` overlay telemetry); removed dead code/deps/permissions; aligned docs & built-in guides with exact runtime behavior |
| **Livora PC Studio (Phase 1)** | Implemented (Device verified) | Native low-RAM OLED OBS replacement for AAA & multiplayer PC games: real Win32 display/window capture, hardware encoder auto-probe (`NVENC` / `AMF` / `QSV` / `x264`), single-encode `-f tee` stream + local MP4 record, **WASAPI Loopback + Mic mixer with Noise Gate**, Windows **DPAPI** encrypted platform keys, real live CPU/RAM telemetry, **Low-RAM Game Mode (`F9`)**, and seamless top-bar switch to **Phone Capture** |
| **PC Studio UI Overhaul** | Implemented | Pure frameless `#000000` OLED title bar with vector emblem & OBS-style menus (`File`, `Panels`, `Tools`, `Settings`, `Guide`), fixed high-contrast `pill_button()` controls, zero-overlap partitioned layout, resizable dock & vertical column splitters, per-panel **Pop Out / Dock** floating windows, lazy `ReceiverEngine` init, and 640px lightweight preview |
| **PC Studio Phase 3 (No-Limit Engine)** | Implemented | Unlocked **H.264 / HEVC / AV1** probe, **720p/1080p/1440p/4K/Custom**, **30–240 fps**, **1.5–150 Mbps**, **CBR / VBR / CQP**, **P1–P7**, **Ultra-Low / Balanced / Max Quality**, **Lanczos/Bicubic/Bilinear**, **BT.709/BT.601**, **Limited/Full**, **MKV/MP4/MOV**, **128–320k AAC**, Windows process priority, 7-tab `Settings`, plus **Quality Presets**, **Scene Manager**, **Console Log** (redacted), **Stats & Hardware**, and **About** dialogs |
| **PC Studio Phase 4 (Modular Dock & Quality Fix)** | Implemented | Unified **10-panel** workspace where **Settings, Presets, Scenes, Console, Stats, About, Preview, Sources, Audio, and Stream** can ALL dock into **Center Tabs, Left, Right, Bottom**, **Float**, or detach as **true standalone OS windows** (multi-monitor ready), with drag-and-drop drop zones, dynamic splitters, 5 layout presets, and custom layout save/load. Fixed sharp **1080p / Native 1:1 `BitBlt` preview** (up to 60 fps), explicit **BT.709/BT.601** matrix conversion, monotonic **`ddagrab` `fps=` + zero-copy `nv12`**, clean `-b:v 0` CQP, and **3s Quality Test** clip |
| **PC Studio Phase 5 (Isolated Window & Fluid Dock)** | Implemented | True isolated **Single Window** preview via **`PrintWindow` (`PW_RENDERFULLCONTENT`)**, DWM cloaked/overlay/self-PID window filtering, tofu-free display titles, **`Entire Screen` / `Single Window`** controls, hold-and-drag docking with **live sliding gaps**, drag-out **OS Window** detach, vector header icons, and **60–144 Hz micro-animations** (panel reflow glide, sliding tab underline, pill transitions, damped ghost card, smooth audio peak decay) |
| **Sprint 1 Hardening (Security, Deadlocks, A/V)** | Implemented | Fixed `-f tee`/`srt://` key redaction, `onfail=abort` on primary outputs (replay ring buffer keeps `onfail=ignore`), AV1 CQP qindex scale, odd-dimension rounding, `timeBeginPeriod(1)` deadline-paced PC audio, `LoopbackPcmSender` leak & startup lag, atomic config backup, `GetDIBits` deselect + DX12/Vulkan black-frame fallback, hotkey guards, `LivePcmSink` stop deadlock, sparse-mic stall, `adb` `kill_on_drop`, `Flip Cam` revert, Android `Connecting` hang, `Idle` leak, mic-stall game audio guard, `LocalMp4Muxer` header race, and offline LAN/USB exemption |
| **Sprint 2 & 3 (DSP, Overlays, Dual Canvas, Replay)** | Implemented | PC audio device pickers, 80 Hz high-pass, 7.1/5.1/quad downmix, word-boundary BT call-mode warning, wired `StudioScene` audio flags, VBR/CQP-aware platform warnings, single auto-reconnect supervisor, close-while-live confirmation modal, Win32 folder picker, 6s USB fast-replug check, rolling **Stats sparklines**, **60s PC Instant Replay** (in-app `Ctrl+Shift+F10`, background export), optional **Text/PNG Overlays** (explicit Windows `fontfile=`, unified `gdigrab` + `ddagrab`), **Dual-Canvas 9:16 vertical MKV**, `*.rtmps.youtube.com` TLS fix, FFmpeg 9.1 `tcp://` fix, full stderr secret redaction |
| **Live-Switch Pipe, Health, Console & Deep Audit** | Done (CI verified) | Reusable **`PrintWindow`/BitBlt BGRA TCP pipe** (0 ms live switching, zero File Explorer black bar / `error 8`, OLED fallback slate), **`Apply Live`** mismatch guard on GPU `ddagrab`, dockable **`Stream Health`** panel (`FPS`, `Speed x`, `q`, `dup/drop`, `capture_fps`, audio stats, 60s sparklines), unified timestamped redacted **`Console Log`** (`LogSource` App/FFmpeg split, `Copy Filtered`, rotating 5 MB `%APPDATA%\Livora\pc_studio.log`), plus full PC + Android audit hardening |
| **`v0.1.0` Baseline, Updaters & Support** | Done (Released & Live) | Unified `0.1.0` version line across Android, Windows, and web manifest; in-app update checkers backed by `https://livora.atlasresearchlabs.online/api/version.json`; BT Hands-Free manual fix; subtle `About` / `System` links to optional UPI, Ko-fi, and GitHub Sponsors support; first tagged GitHub Release (`v0.1.0`) |
| **`v0.2.0` Headless Engine, Thin Client & Touch Deck** | Done (Released) | Full `livora-engine` media worker (`PcAudioCapture` + `PcStreamEngine` + live scene switch + replay + logs) bundled in CI/releases, `livora-desktop` `EngineClient` with **`Keep Engine Live`** exit option, and Android **PC Touch Deck** (`LivoraIpcClient.kt` + `TouchDeckScreen.kt`) over USB/LAN |
| **`v0.2.1` Live Pipe Pacing, FLV DTS & Window Fixes** | Done (Released) | Decoupled double-buffered `RawVideoSender` (1.0x wall-clock pacing + `COLORONCOLOR`), resilient 30s startup TCP writes, `-bf 0` + `-avoid_negative_ts make_zero` + `-flvflags no_duration_filesize`, Alt+Tab window filters + 1.2s auto-refresh, plain-English `0x80070005` mic privacy fix, and live UI alerts |
| **`v0.2.2` Zero-Copy AMD `vsrc_amf` & Live CPU Fix** | Done (Released) | Native zero-copy `vsrc_amf` -> `h264_amf` (`7.8%` CPU / `88.6 MB` RAM vs `250%` CPU / `685 MB` on hybrid laptops), `-filler_data 1` true CBR, removed `-max_interleave_delta 0` muxer stalling, skipped redundant `ddagrab` scale/pad, throttled live dashboard preview to `5 fps / 640px`, clean shutdown pipe flags, and 5s `[HB]` audio/video telemetry heartbeat |
| **`v0.2.3` Studio Audio DSP & RDNA3 Zero-Copy AV1** | Done (Released) | 40 ms WASAPI jitter pre-buffer + smooth underrun decay, 180 ms BT ceiling, 4-point Catmull-Rom cubic Hermite resampler, live WASAPI error forwarding + auto-recovery on default output switch, `-aac_coder twoloop` (256–320k), and zero-copy `AV1` / `HEVC` / `H.264 120 fps` AMD presets |
| **`v0.2.4` Android Happy-Eyeballs RTMP & Windows Icon** | Done (Released) | Loopback Happy-Eyeballs TCP/TLS relay (`RtmpTlsRelay`) with proper SNI, HTTPS cert verification, `tcUrl` rewrite, and instant cancel on broken-IPv6 Wi-Fi; real failure reasons on `Session Ended`; embedded 7-frame "The Bridge" `livora.ico` in `livora-desktop.exe` |
| **`v0.2.5` IPv4 Loopback Bind Hotfix** | Done (Released) | Fixed Android `InetAddress.getLoopbackAddress()` returning `::1` vs `127.0.0.1` (`ECONNREFUSED`) by binding the local relay explicitly to IPv4 `127.0.0.1` (backlog `4`); verified live 1080p60 YouTube streaming (`463 ms` connect) |
| **`v0.2.6` Android `CLOCK_MONOTONIC` Audio Sync** | Done (Released) | Anchored `MediaCodecAudioEncoder` and muxers (`RtmpStreamMuxer`, `LocalMp4Muxer`) to video's `CLOCK_MONOTONIC` clock with `80 ms` deadband snap, drop compensation, sync diagnostics, `RtmpSender.setLogs(false)`, and tighter `100 ms` `AudioMixer` cap |
| **`v0.2.7` Android Locked 60 FPS & GC Fix** | Done (Released) | Nanosecond deadline-paced display-priority GL thread, `ReplayBuffer` capped to `15 s / 16 MB` (`largeHeap="true"`), and real-time `KEY_PRIORITY=0` + `KEY_OPERATING_RATE` on RTMP video encoders; verified live `59.9 fps` median & `+5..69 ms` `avDiffMs` |
| **`v0.2.8` Priority Audio Encoder Queue** | Done (CI Pending) | Dedicated `THREAD_PRIORITY_AUDIO` `MediaCodec` callback thread and `32`-chunk (`~680 ms`) timestamped `PendingPcm` staging queue eliminating software AAC input-buffer cutouts |

## Project Structure

```
app/src/main/java/dev/livora/
  core/
    probe/        -- DeviceCapabilityProbe, DeviceProfile, DeviceProfileStore
    pipeline/     -- GameAudioCapture, MicAudioCapture, AudioMixer
                  -- ClipExporter, ReplayBuffer, StreamMuxer (Rtmp/LocalFile/TcpLanEndpoint)
      impl/       -- MediaCodecVideoEncoder, MediaCodecAudioEncoder, OpenGLCompositorImpl
                  -- TcpLanMuxer (LVR1), RtmpStreamMuxer, LocalMp4Muxer, PauseSlateRenderer
    reliability/  -- StreamState, StreamSessionStateMachine
    service/      -- StreamingForegroundService (API 34+ split types), OverlayControllerService
    session/      -- StreamSession, ScreenCaptureManager, CameraCaptureManager, StreamSessionConfig
    network/      -- ConnectivityMonitor
    thermal/      -- ThermalGovernor
  data/prefs/     -- StreamKeyStore (EncryptedSharedPreferences)
  ui/             -- HomeScreen, ProbeScreen, StreamConfigScreen, StreamingScreen

livora-pc/        -- Rust workspace (Windows receiver)
  crates/
    livora-protocol/ -- LVR1 framing, CameraCapabilities, ControlMessage, unit tests
    livora-net/      -- tokio TCP server, RTT ping/pong, UsbAutoWatcher, LAN IP enum, adb helper
    livora-audio/    -- cpal WASAPI mixer, PC loopback + mic capture, noise gate, peak meters
    livora-capture/  -- Win32 monitors/windows/metrics, HW encoder probe, DPAPI keys, PcStreamEngine
    livora-video/    -- D3D11VA/SW Annex-B -> NV12 decoder wrapper
    livora-spout/    -- Spout2 v2 SHM registry + BT.709 NV12->BGRA bridge for OBS
    livora-record/   -- 60s EncodedReplayBuffer, 0% CPU Mp4Recorder, MultistreamEngine
    livora-vcam/     -- Win11 VirtualCam SHM publisher + RtlGetVersion/COM registry probe
    livora-core/     -- ReceiverEngine orchestrator + live TelemetrySnapshot + E2E test
  apps/
    livora-desktop/  -- Native eframe/wgpu preview, WGSL NV12->RGB shader, HUD, EngineClient & controls
    livora-engine/   -- Headless micro-service daemon owning capture, WASAPI audio, FFmpeg & IPC
  native/
    vcam-source/     -- Companion C++17 CMake skeleton for Windows 11 MF Virtual Camera DLL
```

## Build & Run

### Cloud Builds via GitHub Actions (No Local SDK/MSVC Required)

Push to `main` (or trigger **Actions -> Build Livora 2.0 -> Run workflow**) to build both binaries automatically via [`.github/workflows/build.yml`](.github/workflows/build.yml):

- **`livora-android-apk`**: `app-debug.apk` (built on `ubuntu-latest` with JDK 17 + Android SDK 35)
- **`livora-windows-exe`**: `livora-desktop.exe` and `livora-engine.exe` (built on `windows-latest` with MSVC)
- **`Livora-2.0-Windows-Bundle.zip`**: Ready-to-use plug-and-play folder containing `livora-desktop.exe`, `livora-engine.exe`, `Livora.apk`, official `adb.exe` + DLLs, and `USER-MANUAL.md`

Pushing a tag like `v2.0.0-alpha.1` automatically publishes a GitHub Release with all three artifacts attached.

### Windows Receiver (`livora-pc`)

```powershell
# Run full workspace unit + E2E tests
cargo test -j 1 --manifest-path livora-pc/Cargo.toml --workspace -- --nocapture

# Launch Windows receiver
cargo run --manifest-path livora-pc/Cargo.toml -p livora-desktop

# Optional: send a real ffmpeg H.264 720p60 + dual PCM loopback stream
cargo run --manifest-path livora-pc/Cargo.toml -p livora-net --example ffmpeg_loopback -- 127.0.0.1:19870 15
```

### Android App (`app/`)

Requires JDK 17 + Android SDK 35.

```bash
./gradlew assembleDebug
```

## Docs

- **[User Manual](docs/user-manual.md)** — Setup, cables, OBS Studio, YouTube Live, controls & troubleshooting
- [Chapter 01 — Foundation](docs/chapter-01-foundation.md)
- [Chapter 02 — Full Pipeline](docs/chapter-02-pipeline.md)
- [Chapter 03 — Recording & Instant Clips](docs/chapter-03-clips-and-recording.md)
- [Chapter 04 — AAC Audio Pipeline & Multistreaming Engine](docs/chapter-04-audio-and-multistreaming.md)
- [Chapter 05 — Livora 2.0 M1: Dual-Track Audio, LVR1 Transport, and Rust Windows Receiver](docs/chapter-05-livora-2-dual-audio-and-lan-transport.md)
- [Chapter 06 — Livora 2.0 M2, M3 & M4: Camera2, Spout2, Record/Replay, Multistream & Win11 Virtual Camera](docs/chapter-06-livora-2-m2-m3-m4.md)
- [Chapter 07 — USB Plug-and-Play Engine & End-Limit Quality Tuning](docs/chapter-07-usb-plug-and-play.md)
- [Chapter 08 — Live Dynamic Rotation, Multi-Agent Bug Hunt & Hardening](docs/chapter-08-live-rotation-and-hardening.md)
- [Chapter 09 — Phase 4A: Unlocked FPS, HEVC, Power/Thermal Modes & SPS Safety](docs/chapter-09-phase4a-unlocked-fps-hevc-thermal.md)
- [Chapter 10 — OLED Obsidian UI, The Bridge Emblem & Built-In User Guide](docs/chapter-10-oled-obsidian-ui-and-guide.md)
- [Chapter 11 — Direct RTMP/RTMPS Streaming: YouTube, Kick, Twitch & Custom Setup](docs/chapter-11-direct-rtmp-youtube-kick.md)
- [Chapter 12 — Floating Gaming Overlay (Phases 1–3): Controls, Live Chat & Instant Setup](docs/chapter-12-gaming-overlay.md)
- [Chapter 13 — Action-First OLED Studio Home Screen](docs/chapter-13-flagship-home-screen.md)
- [Chapter 14 — Broadcast Audio Smoothness Fix (Eliminating Rhythmic Cutting)](docs/chapter-14-audio-smoothness-fix.md)
- [Chapter 15 — Full-Stack Bug Hunt, Dead-Code Cleanup & Honesty Hardening](docs/chapter-15-bug-hunt-and-hardening.md)
- [Chapter 16 — Livora PC Studio (Phase 1): Low-RAM AAA Game Streaming Dashboard](docs/chapter-16-pc-studio-phase1.md)
- [Chapter 17 — PC Studio UI Overhaul: Frameless OLED Title Bar, Resizable/Floatable Docks & High-Contrast Controls](docs/chapter-17-pc-studio-frameless-docks.md)
- [Chapter 23 — Live-Switch Video Pipe, Stream Health, Unified Console & Deep Audit](docs/chapter-23-live-pipe-health-and-console.md)
- [Chapter 24 — `v0.1.0` Release Line, In-App Updaters & Optional Support](docs/chapter-24-v010-release-and-updater.md)
- [Chapter 25 — `v0.2.0` Foundation: `livora-ipc` Protocol & Headless `livora-engine` Daemon](docs/chapter-25-v020-livora-ipc-and-engine.md)
- [Chapter 26 — `v0.2.0` Headless Media Worker, Desktop Thin Client & Android Touch Deck](docs/chapter-26-v020-engine-client-and-touch-deck.md)
- [Chapter 27 — `v0.2.1`: Decoupled Real-Time Video Pipe, FLV DTS Fix & Alt+Tab Window Picker](docs/chapter-27-live-pipe-pacing-and-window-fixes.md)
- [Chapter 28 — `v0.2.2`: Zero-Copy AMD `vsrc_amf` Capture, Removing Muxer Stalls & Preview CPU Fix](docs/chapter-28-zero-copy-amf-and-live-cpu-fix.md)
- [Chapter 29 — `v0.2.3`: Studio Desktop Audio DSP, Auto-Recovery & Zero-Copy RDNA3 AV1](docs/chapter-29-studio-audio-dsp-and-rdna3-av1.md)
- [Chapter 30 — `v0.2.4`: Android Happy-Eyeballs RTMP/RTMPS Relay & Embedded Windows Icon](docs/chapter-30-android-happy-eyeballs-rtmp-fix.md)
- [Chapter 31 — `v0.2.6`: Android `CLOCK_MONOTONIC` Audio Sync Lock](docs/chapter-31-android-audio-clock-sync.md)
- [Chapter 32 — `v0.2.7`: Android Locked 60 FPS Deadline Pacing & GC Thrashing Fix](docs/chapter-32-android-60fps-pacing-and-gc-fix.md)
- [Chapter 33 — `v0.2.8`: Priority Audio Encoder Thread & 680 ms PCM Staging Queue](docs/chapter-33-android-audio-queue-priority.md)
- [Chapter 18 — PC Studio Phase 3: No-Limit Quality, Ultra-Low Latency & Dialog Suite](docs/chapter-18-pc-studio-no-limit-engine.md)
- [Chapter 19 — PC Studio Phase 4: Unified Modular Dock, Multi-Monitor OS Windows & Real Quality Fix](docs/chapter-19-pc-studio-modular-dock-and-quality.md)
- [Chapter 20 — PC Studio Phase 5: Isolated Single-Window Capture & Fluid Drag-to-Dock Animations](docs/chapter-20-isolated-window-capture-and-fluid-dock.md)
- [Chapter 21 — Sprint 1 Hardening: Security, Deadlocks & Audio/Video Correctness](docs/chapter-21-sprint1-hardening.md)
- [Chapter 22 — Sprint 2 & Sprint 3: Production Reliability, Audio DSP, Overlays, Dual Canvas & Instant Replay](docs/chapter-22-sprint2-and-sprint3.md)

## License

Proprietary. All rights reserved.
