# Chapter 14 — Broadcast Audio Smoothness Fix (Eliminating Rhythmic Cutting)

External alpha testing on `v2.0.0-alpha.1` reported smooth video with a periodic rhythmic audio cut ("railway track" cutting-in/cutting-out rhythm) throughout the entire stream. An audit of the Android audio pipeline uncovered four compounding root causes.

## 1. Root Causes Identified

1. **Coroutine-jittered RTMP audio timestamps (`RtmpStreamMuxer.kt`):** `writeAudio()` discarded `MediaCodecAudioEncoder`'s sample-accurate `21.333 ms` AAC timestamps and stamped `System.nanoTime()` after hopping onto `Dispatchers.IO`. Scheduling and socket jitter produced uneven timestamp gaps, causing audible rhythmic cutting on viewers' players.
2. **Zero pre-buffer + hard silence step + per-sample boxing (`AudioMixer.kt`):** `ArrayDeque<Short>` boxed 96,000 objects per second and had 0 ms cushion. Any slight clock drift or thread delay between `AudioPlaybackCapture` and the hardware mic ADC drained the queue to zero and slammed straight to `0f` silence, repeating periodically.
3. **Normal-priority `10 ms` audio capture threads (`GameAudioCapture.kt`, `MicAudioCapture.kt`):** Both `AudioRecord` loops ran on normal-priority `Dispatchers.IO` with tiny `480`-frame (`10 ms`) buffers that games could easily preempt.
4. **Unchecked `micStarted` gating (`StreamSession.kt`):** Game audio routed through `AudioMixer` whenever `config.enableMicAudio` was true even if mic capture failed to start, risking silence on game audio.

## 2. Fixes Applied

- **`RtmpStreamMuxer.kt`:** Replaced wall-clock arrival stamping with `rebasePtsUs()`, preserving exact hardware/sample-accurate deltas from `MediaCodec` video and AAC audio on one shared zero-based session clock (handles the 112-hour `CLOCK_MONOTONIC` offset AND removes coroutine jitter). Removed redundant double `withContext(Dispatchers.IO)` hops in `writeVideo`/`writeAudio`.
- **`AudioMixer.kt`:** Rewrote with a zero-allocation circular `ShortArray` ring buffer, **40 ms pre-buffer**, smooth exponential fade-out on true underrun, and frame-aligned drift capping (`160 ms` max trimmed smoothly to `60 ms`).
- **`GameAudioCapture.kt` & `MicAudioCapture.kt`:** Dedicated real-time threads (`Process.THREAD_PRIORITY_AUDIO`), `1024`-frame chunks (`21.33 ms`, exact 1:1 match to 1 AAC-LC frame), `READ_BLOCKING`, and generous `maxOf(minBuf * 2, chunkBytes * 8)` kernel ring buffers.
- **`StreamSession.kt`:** Upgraded stereo AAC-LC bitrate from `128 kbps` to **`192 kbps`** and gated `AudioMixer` routing on actual `micCaptureActive` state.
