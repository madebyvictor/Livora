# Chapter 05 -- Livora 2.0 M1: Dual-Track Audio, LVR1 Transport, and Rust Windows Receiver

**Milestone:** Livora 2.0 M1
**Scope:** Windows + Android only (zero capture card)

---

## Overview

Milestone 1 launches the Livora 2.0 architecture: streaming Android gameplay/screen video plus separate Game and Microphone audio tracks directly to a native Rust Windows receiver (`livora-pc`) over USB (`adb reverse`) or Wi-Fi 5/6 LAN with zero re-encoding.

---

## What Was Built

### 1. Android Dual-Track Audio Capture (`dev.livora.core.pipeline`)

- **`GameAudioCapture.kt`**: Android 10+ (API 29+) `AudioPlaybackCaptureConfiguration` bound to `MediaProjection`, capturing `USAGE_GAME` and `USAGE_MEDIA` as 48 kHz stereo PCM-16LE with monotonic sample-counted timestamps. Gracefully reports `UNSUPPORTED_API` below API 29.
- **`MicAudioCapture.kt`**: Independent 48 kHz PCM-16LE mic capture with runtime `RECORD_AUDIO` permission verification, stereo-first with automatic mono fallback (real channel count reported in `SESSION_HELLO`).
- **`AudioMixer.kt`**: Lightweight PCM-16LE stereo mixer used only to feed the single-track AAC-LC encoder for RTMP and local MP4 recording. The PC receiver always receives unmixed Game and Mic tracks separately.
- **`MediaCodecAudioEncoder.kt` fix**: Replaced illegal `dequeueInputBuffer(0L)` inside async callback mode with a lock-free `ConcurrentLinkedQueue<Int>` fed by `onInputBufferAvailable()`, forwarded `BUFFER_FLAG_CODEC_CONFIG`, and switched PTS to monotonic sample counts.

### 2. Video Encoder Low-Latency & Config Separation

- **`VideoEncoder.kt` / `MediaCodecVideoEncoder.kt`**:
  - Added explicit `onCodecConfig(data, ptsUs)` callback to distinguish SPS/PPS/VPS packets from P-frames.
  - Added `requestKeyFrame()` using `MediaCodec.PARAMETER_KEY_REQUEST_SYNC_FRAME`.
  - Applied `KEY_PRIORITY = 0`, `KEY_OPERATING_RATE = fps`, and API 30+ `KEY_LOW_LATENCY = 1` when streaming to the Windows receiver.

### 3. `LVR1` Framed TCP Transport (`TcpLanMuxer.kt` & `crates/livora-protocol`)

Fixed 20-byte big-endian header (`LVR1`, version `1`, packet type, flags, monotonic `pts_us`, `payload_len` capped at 16 MiB) with `TCP_NODELAY`:

- `0x01` `SESSION_HELLO` / `0x02` `SESSION_ACK`
- `0x03` `VIDEO_CONFIG` (Annex-B SPS/PPS/VPS)
- `0x04` `VIDEO_FRAME` (keyframe flag bit 0)
- `0x05` `AUDIO_GAME` / `0x06` `AUDIO_MIC` (48 kHz PCM-16LE, AAC/Opus reserved in flags)
- `0x07` `PING` / `0x08` `PONG` (live RTT measurement)
- `0x09` `CONTROL` (`request_keyframe`, `set_bitrate`)
- `0x0A` `EOS`

`TcpLanMuxer` uses a bounded coroutine `Channel` with keyframe-aware drop recovery so network stalls cannot block `MediaCodec` or build unbounded latency.

### 4. Android Session, Service & UI

- **`StreamDestination.TcpLanEndpoint`**: Added alongside `RtmpEndpoint` and `LocalFile`.
- **`StreamingForegroundService.kt`**: Passes explicit API 34+ `foregroundServiceType` flags on `startForeground(...)`.
- **`StreamSession.kt` / `StreamSessionConfig.kt` / `StreamViewModel.kt`**: Supports `PC_USB`, `PC_LAN`, and `RTMP_ONLY` target modes, persisted PC host/port (no hardcoded IPs), independent Game/Mic audio toggles, and live RTT readout on `StreamingScreen.kt`.

### 5. Rust Windows Receiver (`repo/livora-pc/`)

Modular Cargo workspace built for Windows:

- **`crates/livora-protocol`**: Shared `LVR1` framing, validation, JSON descriptors, and unit tests.
- **`crates/livora-net`**: `tokio` TCP listener (`TCP_NODELAY`, 2 MiB `SO_RCVBUF`), periodic `PING`/`PONG` RTT measurement, OS LAN IPv4 enumeration (`local-ip-address`), real `adb reverse` setup helper, and `ffmpeg_loopback` real H.264/PCM test sender example.
- **`crates/livora-audio`**: `cpal` WASAPI output with two lock-free `ringbuf` SPSC ring buffers (Game and Mic), independent atomic gain/mute controls, soft limiter, linear resampler, drift guard, and real buffer-fill telemetry.
- **`crates/livora-video`**: `FfmpegNv12Decoder` probing `d3d11va` hardware decode first with clean `SW` fallback, truthfully reporting the active backend. `VideoDecoder` boundary kept ready for native MSVC `IMFDXGIDeviceManager` + D3D11 zero-copy drop-in (M2 Spout2 / M4 Virtual Camera).
- **`crates/livora-core`**: `ReceiverEngine` orchestrating net -> video -> audio and live `TelemetrySnapshot`.
- **`apps/livora-desktop`**: Native `eframe`/`wgpu` desktop receiver with GPU BT.709 NV12 -> RGB WGSL shader, live FPS/RTT/decode/bitrate/audio-buffer HUD, LAN IP copy buttons, USB `adb reverse` trigger, and independent Game/Mic sliders.

---

## Architecture

```
Android (dev.livora)
  MediaProjection -> OpenGL ES -> MediaCodec H.264/HEVC --+
  GameAudioCapture (API 29+ 48kHz PCM) -------------------+--> TcpLanMuxer (LVR1, USB / Wi-Fi LAN)
  MicAudioCapture (48kHz PCM) ----------------------------+
  (AudioMixer -> MediaCodec AAC -> RTMP / Local MP4)

Windows (repo/livora-pc)
  livora-net (tokio TCP + RTT) -> livora-video (D3D11VA/SW -> NV12) -> wgpu NV12->RGB + HUD
                               -> livora-audio (cpal WASAPI, dual ringbuf + gain/mute)
```
