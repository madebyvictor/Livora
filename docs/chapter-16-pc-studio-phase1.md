# Chapter 16 — Livora PC Studio (Phase 1): Low-RAM AAA Game Streaming Dashboard

Livora on Windows now opens directly into **PC Studio** — a native, lightweight, pure OLED Obsidian dashboard designed to stream and record AAA and competitive multiplayer PC games without OBS's Chromium/CEF RAM footprint, while preserving one-click access to **Phone Capture** (`LVR1` USB/LAN receiver) in the top bar.

## 1. New `livora-capture` Crate (Zero Extra Dependencies)

Located in `livora-pc/crates/livora-capture/`, built strictly on existing workspace crates (`parking_lot`, `serde`, `serde_json`, `thiserror`, `tracing`) plus direct Win32 FFI (`user32`, `gdi32`, `kernel32`, `crypt32`):

- **`win32_sys.rs`**:
  - Real display enumeration (`EnumDisplayMonitors` / `GetMonitorInfoW`) with exact coordinates and primary flag.
  - Real visible window enumeration (`EnumWindows` / `GetWindowRect`) for Game Window capture.
  - Real OS telemetry (`GetSystemTimes` CPU %, `GlobalMemoryStatusEx` RAM used/total MB, and `K32GetProcessMemoryInfo` Livora working-set RAM MB).
  - Lightweight scaled RGBA thumbnail capture (`StretchBlt` / `GetDIBits`) strictly for the Studio preview when enabled (**0 overhead when hidden or in Game Mode**).
  - Windows **DPAPI** encryption (`CryptProtectData` / `CryptUnprotectData`) for stream keys stored at rest.
- **`config.rs`**:
  - Persists `StudioConfig` (scenes, monitor/window selection, encoder, resolution, FPS, bitrate, audio gains/mutes/noise gate, preview toggle, recording toggle, and DPAPI hex-encrypted per-platform keys for YouTube, Kick, Twitch, and Custom RTMP/SRT) to `%APPDATA%\Livora\studio_config.json`.
- **`encoder.rs`**:
  - Real probe of `ffmpeg -hide_banner -encoders` detecting `h264_nvenc`, `h264_amf`, `h264_qsv`, and `libx264` fallback, plus `ddagrab` DXGI Desktop Duplication filter availability.
  - Pure `build_ffmpeg_args()` generating low-latency CBR arguments (0 B-frames, exact 2s GOP) and single-encode `-f tee` fan-out whenever streaming + recording or multiple destinations run simultaneously.
- **`engine.rs`**:
  - `PcStreamEngine` managing a non-blocking loopback TCP PCM audio bridge (`recv_timeout(50ms)` for instant clean shutdown), graceful `q\n` finalization with 3s timeout, and real-time `ffmpeg` stderr stat parsing (`fps`, `bitrate_kbps`, `dropped_frames`, errors).

## 2. PC Audio Capture & Noise Gate (`livora-audio/src/pc_capture.rs`)

- Native Windows **WASAPI Loopback** (`cpal` output device opened as an input stream) for Desktop/Game audio.
- Native **WASAPI Microphone** capture with independent `0.0x-2.0x` gain, mute toggles, live peak meters, soft limiter, and a hold-smoothed **Noise Gate** (`-80 dB` to `-10 dB`) to suppress keyboard clicks and fan noise.
- Outputs 48 kHz stereo PCM-16LE chunks straight into `PcStreamEngine` with automatic latency trimming (120 ms ceiling).

## 3. Unified OLED Obsidian Studio Dashboard (`livora-desktop`)

- **Top Unified Bar:** `LIVORA` | `PC Studio` / `Phone Capture` switcher | live real telemetry (`RAM`, `CPU %`, active encoder) | `Game Mode (F9)` | `Guide (F1)`.
- **Center Stage:** Live preview (or paused Game Mode message to save GPU/VRAM/RAM for games), `Go Live` / `Stop`, `Record MP4 (F8)`, `Hide/Show Preview`, `Open Videos`, and real live encoder status line.
- **Bottom 3-Column OBS-Style Dock:**
  1. **Scenes & Sources:** Scene chips (`Gameplay`, `Game Window`, `Just Chatting`), `Display` / `Game Window` selector with `Refresh`, optional DXGI `ddagrab` toggle, and live system RAM/CPU readout.
  2. **Audio Mixer:** Desktop/Game Loopback + PC Microphone sliders, mutes, peak meters, active device names, and Noise Gate threshold slider.
  3. **Destinations & Output:** Per-platform tabs (`YouTube`, `Kick`, `Twitch`, `Custom`) with DPAPI-encrypted stream keys, encoder picker (`Auto`, probed GPU encoders, `libx264`), resolution (`Native`, `1080p`, `720p`, `1440p`), FPS (`30`/`60`/`120`), bitrate slider, and simultaneous local MP4 recording toggle.
- **Low-RAM Game Mode (`F9`):** Pauses background preview capture completely, hides the 3-column dock, and drops UI repaints to 1 Hz.
