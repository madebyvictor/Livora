# Chapter 04 — AAC Audio Pipeline & Multistreaming Engine: Phase 5

**Date:** 2026-08-10
**Commit range:** Phase 5 implementation & AAC Audio Encoder

---

## What Was Built

### 1. AAC Audio Encoding (`MediaCodecAudioEncoder`)

Phase 5 completes the audio pipeline by bridging raw 16-bit PCM microphone/game capture to real hardware/software AAC audio frames:

- **`MediaCodecAudioEncoder` (`dev.livora.core.pipeline.impl.MediaCodecAudioEncoder`)**:
  - Encodes raw 44.1 kHz stereo PCM input into low-latency AAC-LC (`MediaCodecInfo.CodecProfileLevel.AACObjectLC`) audio access units.
  - Asynchronous MediaCodec callback delivery: outputs encoded AAC frames with nano-second precision presentation timestamps.
  - Zero-drop pipeline: input PCM byte buffers are queued to `MediaCodec` input buffers on the audio thread without blocking the rendering or encoding path.

- **Dual-Muxer Audio Fanout**:
  - `StreamSession` receives encoded AAC frames and routes them simultaneously to:
    1. `RtmpStreamMuxer.writeAudio()` — formatted into RTMP audio FLV tags delivered to YouTube Live / live ingest server.
    2. `LocalMp4Muxer.writeAudio()` — written to local `.mp4` audio track for zero-extra-encode session recording.

---

### 2. Phase 5 Multistreaming Engine (`MultiStreamMuxer`)

- **`MultiStreamMuxer` (`dev.livora.core.pipeline.impl.MultiStreamMuxer`)**:
  - Implements `StreamMuxer` as a concurrent fanout container holding multiple target endpoints (`CopyOnWriteArrayList<StreamMuxer>`).
  - Allows simultaneous live streaming to YouTube Live, Twitch, and custom SRT servers without creating duplicate video/audio encoders.
  - Async coroutine fanout: writes video and audio packets to all active endpoints concurrently via `async { ... }.awaitAll()`.

---

## Architecture Summary

```
AudioCapture (PCM 44.1kHz Stereo)
       │
       ▼
MediaCodecAudioEncoder (AAC-LC, 128kbps)
       │
       ├─────► RTMP Stream Muxer (Live ingest)
       └─────► Local MP4 Muxer (Session recording)
```

With AAC audio encoding integrated alongside our GPU OpenGL ES compositor and hardware MediaCodec video encoder, Livora delivers full high-fidelity vertical streams with 0% re-encode cost and multi-endpoint fanout capability.
