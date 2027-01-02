# Chapter 33 — `v0.2.8`: Priority Audio Encoder Thread & 680 ms PCM Staging Queue

## Summary

`v0.2.8` fixes the remaining audio cutouts ("very minor delay, but sound is cutting") observed in `v0.2.7` when Android's software AAC encoder (`c2.android.aac.encoder`) momentarily exhausted its 4 input buffer slots during startup and heavy gameplay thermal load.

## Root Cause (Live `v0.2.7` Verification)

In the `6m 32s` `v0.2.7-debug` YouTube stream log (`phone_v027_test.log`):

- **What `v0.2.6` + `v0.2.7` solved:**
  - Connect dropped to `403 ms` over IPv4 Happy-Eyeballs.
  - Encoded FPS rose from `45.4` (median `47.5`) to **`58.2 fps` (median `59.9 fps`)**.
  - `avDiffMs` stayed locked between **`+5 ms` and `+69 ms`** across the entire stream (down from `-10.77 s` drift).
- **Remaining audio cutout cause:**
  - `MediaCodecAudioEncoder` dropped `673` chunks (`14.36 s` missing audio) because `freeInputBuffers.poll()` returned `null` immediately with no staging queue and callbacks ran on an unprioritized internal Looper thread.
  - Major drop bursts (`21:00:44`: `80`, `21:03:44–21:04:04`: `314`, `21:06:15–21:06:25`: `144`) coincided with viewer feedback at `21:05` ("very minor delay, sound cutting").

## Changes in `v0.2.8`

- **`MediaCodecAudioEncoder.kt`:**
  - Moved `MediaCodec.Callback` onto a dedicated `HandlerThread("livora-audio-enc", Process.THREAD_PRIORITY_AUDIO)` so gameplay CPU spikes do not starve AAC buffer recycling.
  - Added a `32`-chunk (`~680 ms`, `~128 KB`) timestamped `PendingPcm` staging queue drained immediately on both `encodePcm()` and `onInputBufferAvailable()`. Only drops the oldest chunk if a stall exceeds `680 ms`.
  - Retained `CLOCK_MONOTONIC` timestamping (`80 ms` deadband) and added queue-depth peak diagnostics (`maxQ`).
  - Stops the callback thread outside `codecLock` inside `release()` to prevent any shutdown deadlock.

## Verification Plan

- Confirm GitHub Actions `build-android` and `build-windows` pass on tag `v0.2.8`.
- Sync `v0.2.8` binaries and `version.json` to `livora.atlasresearchlabs.online` and local `Livora-2.0/`.
- Upgrade `ZD222KW5JR` and verify `droppedChunks` drops from `673` to `0` (or near-zero only under extreme >680 ms freezes) while keeping `avDiffMs` locked within `+5..70 ms` and median `~60 fps`.
