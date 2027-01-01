# Chapter 08 -- Live Dynamic Rotation, Multi-Agent Bug Hunt & Hardening

**Date:** 2027-01-01
**Device Verified:** Motorola Edge 40 Neo (Android 15 / API 35, MediaTek Dimensity 7030, `c2.mtk.avc.encoder`)

---

## Overview

Following the first real-device end-to-end streaming test (`RTT ~4.5 ms`, `DROP: 0`), two parallel codebase audits (Android Kotlin + Windows Rust) hunted down and resolved 20+ real bugs, crashes, deadlocks, and quality bottlenecks -- most notably seamless live portrait <-> landscape rotation for mobile games (BGMI/PUBG/CODM).

---

## Key Fixes & Improvements

### 1. Live Portrait <-> Landscape Rotation (Zero Black Bars)
- **`ScreenCaptureManager.kt`**: Added `resize(width, height, newSurface)` reusing the active `MediaProjection` token with zero user re-prompt.
- **`TcpLanMuxer.kt`**: Added `sendSessionHelloUpdate(width, height)` over the existing TCP socket.
- **`StreamSession.kt`**: Added debounced `DisplayManager.DisplayListener` (300 ms). Rotating between portrait (`848x1920`) and landscape (`1920x848`) smoothly reconfigures the encoder, OpenGL ES compositor, and `VirtualDisplay` on the thread-affine `glHandler`, sends updated `SESSION_HELLO`, and triggers an immediate IDR keyframe.
- **`livora-core`**: Cleanly stops the old `FfmpegNv12Decoder` and clears stale `FrameSlot` before spawning the new size.

### 2. Android Hardening
- **Startup ANR fix** (`LivoraApp.kt`, `MainViewModel.kt`, `StreamViewModel.kt`): Moved `EncryptedSharedPreferences` off the main thread; rewrote `DeviceCapabilityProbe.kt` to continuously drain `MediaCodec` output buffers and trust real hardware `VideoCapabilities`.
- **Android 14/15 `MediaProjection` race** (`StreamingForegroundService.kt`, `MainActivity.kt`): Awaits `isForegroundReady` before calling `getMediaProjection()`.
- **Dedicated EGL render thread & FIFO muxing** (`StreamSession.kt`, `EglCore.kt`, `OpenGLCompositorImpl.kt`, `ScreenTextureRenderer.kt`): Added `HandlerThread("livora-gl-render")`, `EGL_RECORDABLE_ANDROID`, strictly increasing monotonic PTS, single-threaded `muxScope` FIFO dispatcher, cached `codecConfig` replay on connect, and Game-only audio forwarding when mic is disabled.
- **Safety & leaks**: Guarded `teardown()` (`tornDown`), cancelled `StreamViewModel` session observer `Job`s, added `openGeneration` token in `CameraCaptureManager.kt`, added safe `getOutputBuffer` + baseline fallback in `MediaCodecVideoEncoder.kt`, batched `TcpLanMuxer` flushes, wired `BackHandler` + `hasStreamKey` key in `StreamConfigScreen.kt`, guarded `StreamingScreen` uptime, cleared pending auto-USB intent when already streaming, fixed `[CLIP] Replay` UI-thread `Toast`, and removed per-frame `ReplayBuffer` eviction log spam.

### 3. Windows Rust Hardening (`livora-pc`)
- **Cancel-safe TCP framing** (`livora-net/src/lib.rs`): Moved `read_packet` into a dedicated `reader_task` outside `tokio::select!`, added 10s idle timeout, drained stale `cmd_rx`, and passed `-s <serial>` in `setup_adb_reverse`.
- **USB watcher hardening** (`usb_watcher.rs`): Prioritizes authorized `"device"` entries, wraps `adb` calls in a 20s timeout, and pauses on APK install failure instead of overwriting the error.
- **FFmpeg 9.1 & D3D11VA fixes** (`livora-video/src/lib.rs`): Removed `-fflags nobuffer` (which returned 0 frames on FFmpeg 9.1 raw Annex-B pipes), added `-threads 1` + `-fps_mode passthrough`, bounded timestamp queue to 8 frames, cached initial IDR keyframe for SW fallback without duplicate SPS/PPS.
- **Audio correctness** (`livora-audio/src/lib.rs`): Frame-aligned ring buffer writes (`vacant_len() & !1`) preventing permanent L/R channel swap, plus time-based peak meter decay (`150 ms` constant).
- **Record / Replay / Multistream hardening** (`livora-record/src/lib.rs`, `livora-core/src/lib.rs`): Eliminated `LivePcmSink::stop()` accept deadlock via non-blocking poll, moved replay MP4 remux outside `replay_buffer` mutex, redacted `stream_key` from `StreamTarget::Debug`, added PID+seq unique filenames, reaped dead multistream children, and cached `probe_vcam_status()` off the 120 Hz UI loop.
- **Desktop Capture Card polish** (`livora-desktop`): Defaulted `wgpu` backend to OpenGL on Windows (avoiding Vulkan ICD `0xC0000005` crash), added **`F11` Fullscreen**, **`R` Rotate 90 deg** (GPU shader UV rotation), **`15M`/`30M`/`45M`** live bitrate buttons, `COLOR` HUD line, clean disconnect ghost-frame clearing, quieted `wgpu_core` log spam, and anchored the quick bar cleanly to `RIGHT_TOP`.

### 4. Wave 2 Android Safety & Storage Fixes
- **`ClipExporter.kt`**: Added Android 10-15 Scoped Storage export via `MediaStore.Video.Media` (`Movies/Livora/Clips`) with `try/finally` `MediaMuxer` and `ParcelFileDescriptor` cleanup.
- **`AudioMixer.kt`**: Replaced single overwritten game buffer with a bounded FIFO `ArrayDeque<Short>` sample queue (prevents dropped game chunks / silence gaps in RTMP/MP4 mix).
- **`StreamingForegroundService.kt` & `MainActivity.kt`**: Separated `FOREGROUND_SERVICE_TYPE_CAMERA` vs `MEDIA_PROJECTION` (fixing Android 14/15 Camera2 mode `SecurityException`), awaited `isForegroundReady` for Camera2 sessions too, and added runtime permission requests (`POST_NOTIFICATIONS`, `RECORD_AUDIO`, `CAMERA`).

### 5. Android 14/15 Single-App Screen Share Fix & Poll-Based Rotation
- **Root cause (`SecurityException`)**: Selecting **"Share a single app"** on Android 14/15 immediately switches to the chosen app before `onActivityResult` delivers `RESULT_OK`, leaving Livora in `ACTIVITY_VISIBILITY_GRACE_PERIOD`. Starting `FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION | FOREGROUND_SERVICE_TYPE_MICROPHONE` from that background state threw `SecurityException` (and crashed again on service restart when reopening Livora).
- **Fix (`StreamingForegroundService.kt`, `MainActivity.kt`)**: Pre-warm `FOREGROUND_SERVICE_TYPE_MICROPHONE` while `MainActivity` is still foreground before launching `createScreenCaptureIntent()` (stopped cleanly on cancel), and wrap combined `startForeground()` in `startForegroundSafely()` so Android 15 falls back cleanly to `MEDIA_PROJECTION` (or stops cleanly on stale OS restarts) instead of crashing.
- **Single-app resize & visibility (`ScreenCaptureManager.kt`, `StreamSession.kt`)**: Wired `MediaProjection.Callback.onCapturedContentResize(width, height)` and `onCapturedContentVisibilityChanged(isVisible)`, guarded re-entrant `stop()` and callback unregistration, detached `VirtualDisplay.surface = null` before `resize()` for MediaTek compatibility, and added a GL-thread display rotation poll (`Display.DEFAULT_DISPLAY`) when OEMs throttle `DisplayListener` for background games.
- **Additional crash & correctness fixes**:
  - `StreamViewModel.kt` / `StreamSession.kt`: Guarded `getMediaProjection()` errors and returned `Boolean` from `onProjectionGranted()`; prevented silent fallback to front camera when `SCREEN` projection is null; wired notification **Stop** button (`stopRequests`) to cleanly end `StreamSession`.
  - `MicAudioCapture.kt` & `GameAudioCapture.kt`: Wrapped `startRecording()` and `read()` loops against Android 15 background mic denial / voice-chat contention and abrupt projection stops.
  - `MediaCodecAudioEncoder.kt` & `MediaCodecVideoEncoder.kt`: Synchronized `encodePcm()` / `release()` and guarded `onOutputBufferAvailable` callbacks against post-stop races.
  - `TcpLanMuxer.kt`: Added guaranteed delivery (`enqueueReliable`) for `SESSION_HELLO` and `VIDEO_CONFIG` so live resize/SPS updates are never dropped under backpressure.
  - `LocalMp4Muxer.kt` & `StreamSession.kt`: Wired `setVideoFormat()` / `setAudioFormat()` with `expectAudio` gating so local MP4 recording starts properly once expected tracks register, and routed AAC output through single-threaded `muxScope`.
  - `StreamSession.kt`: Fixed `CAMERA -> SCREEN` control switching to use `currentWidth/currentHeight`, clear dead `activeProjection` when switching to camera, and guard against single-use projection token errors.
