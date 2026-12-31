# Chapter 07 -- USB Plug-and-Play Engine & End-Limit Quality Tuning

**Date:** 2026-12-31
**Scope:** Windows + Android USB Capture Card UX, encoder latency, and color accuracy

---

## Overview

Turns Livora 2.0 from a manual `adb reverse` + side-panel setup into a plug-and-play USB capture card experience while lifting the bitrate/latency/color ceilings for wired USB streaming.

---

## What Was Built

### 1. Automatic USB Plug-and-Play Watcher (`crates/livora-net/src/usb_watcher.rs`)

- Runs silently in the background (`CREATE_NO_WINDOW` on Windows) alongside the `LVR1` TCP listener.
- **Portable `adb` discovery** (`locate_adb()`): checks beside `livora-desktop.exe`, `platform-tools/`, `ANDROID_HOME`/`ANDROID_SDK_ROOT`, `%LOCALAPPDATA%\Android\Sdk\platform-tools\`, and `PATH`.
- **Automatic phone onboarding** on plug-in:
  1. Detects device state from real `adb devices` output (`WaitingForPhone`, `Unauthorized`, `Offline`, `InstallingApk`, `Tunneling`, `LaunchingApp`, `Ready`, `AdbMissing`, `Error`).
  2. Checks for installed `dev.livora.debug` or `dev.livora` package; if absent and a bundled `Livora.apk` sits beside `livora-desktop.exe`, installs it via `adb install -r`.
  3. Runs `adb reverse tcp:<port> tcp:<port>` automatically.
  4. Auto-launches Android `MainActivity` via `dev.livora.ACTION_USB_CAPTURE` (`singleTop`, port & auto-USB extras).
  5. Resets cleanly on unplug and re-prepares automatically on replug.
- Shared `setup_adb_reverse()` now reuses `locate_adb()`.

### 2. Clean Capture Card UI (`apps/livora-desktop/src/main.rs`)

- Opens in a full-bleed **Capture Card View** with the advanced M1-M4 side panel collapsed (`Tab` toggles Controls, `H` toggles HUD, `Ctrl+Shift+F9` saves 60s instant replay).
- Shows real live USB watcher status cards when waiting (*Plug in your phone*, *Allow USB debugging*, *Installing Livora...*, *Setting up USB tunnel...*, *Tap 'Start now' on your phone*, or *adb.exe missing*).
- Adds a compact floating top-right quick bar (`Controls`, `HUD`, `Game` mute, `Mic` mute).

### 3. Dynamic Color-Space & Range Shader (`livora-protocol` + `nv12_renderer.rs`)

- Added backwards-compatible optional `color_standard` (`"bt709"`, `"bt601"`, `"bt2020"`) and `color_range` (`"limited"`, `"full"`) fields on `SessionHello` (with legacy JSON default unit test).
- Replaced hardcoded limited-range BT.709 math in `NV12_WGSL` with a GPU uniform buffer (`ColorUniform`) updated dynamically per stream metadata.

### 4. Android Auto-Launch & Capture-Card Encoder Tuning

- **`AndroidManifest.xml` & `MainActivity.kt`**: Registered `dev.livora.ACTION_USB_CAPTURE` (`launchMode="singleTop"`), handled both cold (`onCreate`) and warm (`onNewIntent`) launches, skipping Home/Config directly into Android's `MediaProjection` permission prompt.
- **`StreamSessionConfig.kt` & `StreamViewModel.kt`**: Added `availableUsbPresets()` tuned for wired USB (Flagship up to `1080p60 Max (45 Mbps)` / `1080p60 High (30 Mbps)`, Mid up to `720p60 High (20 Mbps)`), automatically selected in `PC_USB` mode.
- **`VideoEncoder.kt` & `MediaCodecVideoEncoder.kt`**:
  - Explicitly requests `KEY_MAX_B_FRAMES = 0` (API 29+) to eliminate B-frame reorder latency.
  - Tags consistent **BT.709 limited-range SDR** (`KEY_COLOR_STANDARD`, `KEY_COLOR_RANGE`, `KEY_COLOR_TRANSFER`, API 24+).
  - Enables `BITRATE_MODE_VBR` for high-bitrate USB capture presets and `AVCProfileHigh` / `HEVCProfileMain` with automatic fallback if a device encoder rejects the profile override.
  - Reports encoder color metadata in `SESSION_HELLO` via `TcpLanMuxer.kt`.

### 5. Dual-Track Audio Muxing for PC Record / 60s Replay / Multistream (`livora-record`)

- Added `RecordingAudioMixer` mixing 48 kHz Game + Mic PCM-16LE into stereo honoring live PC `AudioControls` gain/mute sliders (mono mic duplicated cleanly to stereo, soft-clamped).
- Added loopback TCP `LivePcmSink` (`127.0.0.1:0`) feeding raw PCM into `ffmpeg` alongside `pipe:0` video so recordings and RTMP/RTMPS/SRT multistream targets keep **0% video re-encode (`-c:v copy`)** while encoding **192 kbps AAC-LC audio** with zero pipe deadlocks or Win32 named-pipe FFI.
- Updated `EncodedReplayBuffer` to retain synchronized mixed PCM (24 MiB ceiling), trim to the earliest IDR keyframe `pts_us`, and mux AAC audio on export (falling back to video-only when no audio is present).
- `ReceiverEngine::toggle_recording()` and `start_multistream()` automatically skip the audio track if neither Game nor Mic audio is enabled on the phone.

---

## Remaining Next Step

- Install Windows/Android build tools (`adb`, `ffmpeg`, JDK 17, Android SDK 35, and VS Build Tools/MSVC for compiling `livora-pc` and unlocking the native in-process Media Foundation + D3D11 zero-copy decoder).
