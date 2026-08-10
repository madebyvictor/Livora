# Livora

Native Android vertical streaming platform. Built for creators who stream mobile gameplay.

## Current Status

**Phases 0-3 implemented — core pipeline complete.**

| Phase | Status | Description |
|---|---|---|
| Phase 0 | Done | Device capability probe — hardware encoder benchmark, thermal headroom, device tier |
| Phase 1 | Done | Core pipeline — MediaProjection, OpenGL ES compositor, MediaCodec, RTMP muxer |
| Phase 2 | Done | Reliability — state machine, ConnectivityManager reconnect, thermal degradation ladder |
| Phase 3 | Done | Creator features — stream config, stream key storage, live screen, local recording |
| Phase 4 | In Progress | Recording & clip replay buffer (buffer implemented, UI pending) |
| Phase 5 | Planned | Multistreaming, backend, analytics |

## Architecture

Native Kotlin + Jetpack Compose. No cross-platform runtime.

```
Screen/Game Surface (MediaProjection VirtualDisplay)
        |
        v
OpenGL ES Compositor
  - Screen frame (OES external texture blit)
  - Facecam PiP (Phase 3 spike)
  - Overlay layers: text, alerts, counters (Phase 3)
        |
        v
MediaCodec (hardware H.264/HEVC, CBR, device-profile-tuned)
        |
        +-> RTMP Muxer (pedroSG94 RootEncoder transport) --> YouTube Live
        |
        +-> Local MP4 Muxer (MediaMuxer, zero extra encode cost)
```

Key architectural decisions:

- **Phase 0 first.** Hardware encoder is benchmarked on first launch. Only presets the device can actually sustain are shown in the UI.
- **GPU compositing.** Overlays are blended via an OpenGL ES render pass writing directly into the encoder input surface. The EGL context is bound to the encoder surface so `eglSwapBuffers()` = frame delivery. No CPU copy.
- **Async MediaCodec.** Callback API, not `dequeueOutputBuffer()` polling. Frames are pushed on the codec's callback thread.
- **Dual muxer fan-out.** Same encoded bytes go to RTMP and (if enabled) local MP4. No second encode pass.
- **Formal state machine.** IDLE -> CONNECTING -> LIVE -> DEGRADED -> RECONNECTING -> RESUMED/ENDED. Application-layer rejections never trigger the network reconnect loop.
- **Active thermal governance.** Degradation ladder walks down as thermal headroom drops. Never silently drops the stream.
- **Event-driven reconnect.** `ConnectivityManager.NetworkCallback` triggers immediate retry — no backoff wait when network returns.

## Requirements

- Android SDK 26+ (minSdk)
- Target SDK 35
- Java 21 / Kotlin 2.0
- Physical device for testing (encoder benchmark requires real hardware)

## Build

Open the `repo/` directory in Android Studio (Hedgehog or newer). SDK 35 required.

```bash
./gradlew assembleDebug
```

## Project Structure

```
app/src/main/java/dev/livora/
  core/
    probe/        -- Phase 0: DeviceCapabilityProbe, DeviceProfile, DeviceProfileStore
    pipeline/     -- Interfaces + implementations
      impl/       -- MediaCodecVideoEncoder, OpenGLCompositorImpl, RtmpStreamMuxer, LocalMp4Muxer
                  -- EglCore, GlShader, ScreenTextureRenderer
    reliability/  -- StreamState, StreamSessionStateMachine
    service/      -- StreamingForegroundService, OverlayControllerService
    session/      -- StreamSession, ScreenCaptureManager, StreamSessionConfig
    network/      -- ConnectivityMonitor
    thermal/      -- ThermalGovernor
  data/
    prefs/        -- StreamKeyStore (EncryptedSharedPreferences)
  ui/
    screens/      -- HomeScreen, ProbeScreen, StreamConfigScreen, StreamingScreen
    viewmodel/    -- MainViewModel, StreamViewModel
    theme/        -- Color, Typography, Theme
```

## Docs

Development blog: [`docs/`](docs/)

- [Chapter 01 — Foundation](docs/chapter-01-foundation.md)
- [Chapter 02 — Full Pipeline](docs/chapter-02-pipeline.md)

## License

Proprietary. All rights reserved.
