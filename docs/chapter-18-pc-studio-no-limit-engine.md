# Chapter 18 — PC Studio Phase 3: No-Limit Quality, Ultra-Low Latency & Dialog Suite

This chapter documents the Phase 3 upgrade to **Livora PC Studio** (`livora-capture` and `livora-desktop`), removing artificial caps on encoding quality and latency while adding a full draggable/resizable studio dialog suite.

## What Changed

### 1. Unlocked Hardware Encoder & Quality Engine (`livora-capture`)
- **Multi-Codec Hardware Probe (`encoder.rs`):** Probes real local FFmpeg support across **H.264**, **HEVC (H.265)**, and **AV1** on NVIDIA **NVENC**, AMD **AMF**, and Intel **QSV**, plus software fallbacks (`libx264`, `libx265`).
- **Expanded Video Settings (`config.rs`):**
  - Output resolutions: `1280x720`, `1920x1080`, `2560x1440`, `3840x2160`, or **Custom WxH**.
  - Frame rates: unlocked from **15 to 240 fps** (quick selectors: `30 / 60 / 90 / 120 / 144 / 165 / 240` plus drag adjustment).
  - Scale filters: **Bilinear**, **Bicubic**, and **Lanczos**.
  - Color pipeline: **BT.709 / BT.601** matrix and **Limited / Full** range tagging.
  - Preview controls: independent **15 / 30 / 60 fps** preview refresh and **capture cursor** toggle.
- **No-Limit Encoder Tuning:**
  - Bitrate unlocked up to **150,000 kbps (150 Mbps)** via a logarithmic slider (`1.5–150 Mbps`) and quick presets (`6M` through `120M`).
  - Rate control modes: **CBR**, **VBR**, and **CQP** (constant quantizer for master local recordings).
  - Latency tuning: **Ultra-Low**, **Balanced**, and **Max Quality**.
  - Encoder presets: **Fastest (`p1`)** through **Max Quality (`p7`)** with NVENC `ll`/`zerolatency`/`multipass=fullres`/`spatial-aq`/`temporal-aq` flags, B-frame count, and configurable keyframe interval.
  - Windows child process priority: **Normal**, **Above Normal** (`ABOVE_NORMAL_PRIORITY_CLASS`), or **High** (`HIGH_PRIORITY_CLASS`) applied directly to the spawned `ffmpeg` process.
- **Recording & Audio Output:**
  - Container formats: **MKV** (crash-safe master recording), **MP4**, and **MOV**.
  - Custom recordings directory saved to config and shared with the **File -> Open Recordings** menu.
  - AAC audio bitrate selector: **128 / 192 / 256 / 320 kbps**.
  - Backup ingest server URL helper (`PlatformId::backup_url()`) on supported platforms.
- **Redacted Live FFmpeg Console (`engine.rs`):**
  - Bounded `VecDeque<String>` ring buffer storing the redacted startup command and live FFmpeg stderr lines via `redact_stream_secrets()`.

### 2. Full Dialog Suite & Title Bar `Tools` Menu (`livora-desktop`)
- **7-Tab `Settings` Dialog:** `Stream Keys`, `Video`, `Encoder`, `Audio`, `Recording`, `Layout`, and `Hotkeys`.
- **New `Tools` Menu (Title Bar):**
  - **Quality Presets** — 6 one-click encoding profiles.
  - **Scene Manager** — create, switch, and delete scenes.
  - **Console Log** — live redacted FFmpeg log viewer with `Copy All` and `Clear`.
  - **Stats & Hardware** — real runtime state, FPS, bitrate, dropped frames, RAM/CPU, noise gate status, and full list of probed HW/SW encoders.
  - **About Livora** — real config/recordings paths, FFmpeg status, and DXGI `ddagrab` readiness.
- **Quick Entry Points:** `Presets` button on the action strip, `Manage` in `SOURCES`, and `Encoder` in `STREAM`.

### 3. Honest Platform Limits vs. Local Recording
While Livora unlocks **up to 240 fps / 150 Mbps / CQP / AV1 / HEVC**, live streaming platforms still enforce their own ingest caps (for example, Twitch and Kick cap H.264 ingest at ~8 Mbps, while YouTube accepts higher bitrates and HEVC/AV1). Use the high-bitrate / CQP **MKV** settings for crash-safe local master recordings.

### 4. Unit Tests (`livora-capture/src/lib.rs`)
- `builds_nvenc_120fps_ultra_low_args`
- `builds_nvenc_max_quality_cqp_mkv_tee`
- `dpapi_round_trip_protects_stream_key`
- `samples_real_windows_metrics_and_monitors`
