# Chapter 02 — Full Pipeline: Phases 1-3

**Date:** 2026-08-10
**Commit range:** Phase 1-3 implementation

---

## What Was Built

### Phase 1 — Core Pipeline (Implementations)

The interfaces defined in Chapter 01 now have full implementations.

**EGL / OpenGL ES compositor:**

- `EglCore` — manages the EGL display, context, and window surfaces. The encoder's input surface becomes an EGL window surface so `eglSwapBuffers()` delivers rendered frames directly to MediaCodec with zero CPU copy.
- `GlShader` — GLSL compile/link helper with full info-log error reporting.
- `ScreenTextureRenderer` — full-screen quad shader that blits the VirtualDisplay's OES external texture to the encoder surface. Uses `SurfaceTexture.getTransformMatrix()` to handle display rotation and vertical flip automatically.
- `OpenGLCompositorImpl` — implements `GpuCompositor`. Binds the EGL context, initializes the renderer, and runs `renderFrame()` on each frame tick. Extension points for facecam PiP and overlay layers are structured but empty (Phase 3).

**Encoder:**

- `MediaCodecVideoEncoder` — async MediaCodec using the callback API. No `dequeueOutputBuffer()` polling — frames are pushed to `EncoderOutputListener` immediately on the codec's callback thread. CBR bitrate mode enforced (VBR causes rebuffering at RTMP ingest). `requestBitrateChange()` allows mid-session adjustments by the thermal governor.

**RTMP transport:**

- `RtmpStreamMuxer` — uses pedroSG94's RootEncoder RTMP transport layer only. Our pipeline owns everything upstream. `RtmpConnectionEvent` sealed class separates `AuthRejected` from `Disconnected` so the state machine never retries on a bad stream key.

**Local recording:**

- `LocalMp4Muxer` — `MediaMuxer` MP4 writer. Receives the same encoded bytes as the RTMP muxer from the same encoder surface — zero extra encode cost. Defers `MediaMuxer.start()` until the codec output format is available (hard API requirement).

**Audio:**

- `AudioCapture` — `AudioRecord` microphone wrapper. Buffer size floored at 8192 to avoid underruns on Mediatek mid-range chips. AAC encoding deferred to Phase 3.

**Replay buffer:**

- `ReplayBuffer` — bounded ring buffer of already-compressed frames. Drop-oldest eviction on size (50 MB) and time (10s) limits. `drainForFlush()` checks the staleness window before handing frames back to the RTMP muxer.

---

### Phase 2 — Reliability Wiring

**`ConnectivityMonitor`** wraps `ConnectivityManager.NetworkCallback`. When network returns, `onNetworkAvailable()` is called immediately — the state machine skips the current backoff wait and retries within 1s instead of waiting up to 15s.

**`ScreenCaptureManager`** manages the `MediaProjection` + `VirtualDisplay` lifecycle. The self-capture problem (§5 of the architecture spec) is documented inline with the exact fix (private VirtualDisplay + Presentation) marked as a required Phase 3 spike.

**`StreamSession`** is the full orchestrator:
- Wires: screen capture → compositor → encoder → RTMP muxer + (optional) MP4 muxer
- `EncoderOutputListener` fans encoder output to all active muxers simultaneously
- During `RECONNECTING` state: encoder output goes into `ReplayBuffer`, not RTMP
- On reconnect success: buffer is drained and flushed before returning to `LIVE`
- `ThermalGovernor` degradation steps are applied: bitrate via `requestBitrateChange()`, FPS cap via render throttle (Phase 3), overlay reduction via compositor (Phase 3)
- `ConnectivityMonitor` drives immediate reconnect on network restore

---

### Phase 3 — Creator Features & UI

**`StreamKeyStore`** — `EncryptedSharedPreferences` + Android Keystore AES-256-GCM. Stream key is never written in plaintext, never logged, cleared from memory when session ends.

**`StreamSessionConfig`** — `availablePresets()` returns only what the Phase 0 benchmark validated. A flagship device gets 1080p options; a low-tier device only sees 480p/360p. No option exists that exceeds hardware capability.

**`StreamConfigScreen`**:
- Preset list populated entirely from `DeviceProfile` — no hardcoded quality options
- Stream key entry saved via `StreamKeyStore`
- Local recording toggle
- Go Live disabled until both a preset and a key are configured

**`StreamingScreen`**:
- Live status bar with pulsing dot animation
- Thermal warning banner (animated appearance/disappearance)
- Reconnect status with attempt count and next-retry countdown
- `EndCause` enum maps to specific, actionable user messages — not generic errors
- Uptime counter ticked every second via `LaunchedEffect`

**`StreamViewModel`** — owns `StreamSession` lifecycle. MediaProjection permission is requested via `ActivityResultContracts.StartActivityForResult()` — the only API-compliant approach. Session observes `StreamState` via `StateFlow`.

**`MainActivity`** — state-driven navigation: probe screen → home → config → live. No navigation library overhead for this phase.

---

## Architecture Decisions This Chapter

**Why async MediaCodec callback API vs polling?**
`dequeueOutputBuffer()` with a timeout blocks the calling thread. With the async callback API, frames are delivered on the codec's dedicated callback thread without any blocked waits. This is the right approach for a pipeline where multiple components need to run concurrently.

**Why fan out to multiple muxers at the encoder output listener level?**
Alternative was a second encode pass for local recording. That would double CPU/GPU load and thermal pressure on every session with recording enabled. Fanning out at the encoded byte level costs essentially nothing.

**Why defer AAC audio encoding to Phase 3?**
Audio setup (AAC encoder, AudioRecord, MediaMuxer audio track, RTMP audio packets) adds ~200 lines of code and a separate encoding thread. The video pipeline needs to be stable first. Video-only RTMP streams are valid on YouTube Live — the stream shows with no audio, which is a known testing condition.

---

## Open Items for Phase 3 Spike

1. **Private VirtualDisplay** — the self-capture fix. This must happen before Game Mode overlay controller goes to production. Risk: some devices may not support `DISPLAY_FLAG_PRIVATE` for app-created VirtualDisplays.
2. **AAC audio encoder** — wire `AudioCapture` → `MediaCodec AAC` → both muxers.
3. **FPS throttle** — the render loop needs a controlled frame rate governor so the 30fps thermal cap actually works. Currently the VirtualDisplay drives the render rate.
4. **Game Mode overlay controller** — `OverlayControllerService` implementation using `WindowManager` + `SYSTEM_ALERT_WINDOW`.
