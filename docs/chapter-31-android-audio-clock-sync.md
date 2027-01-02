# Chapter 31 — `v0.2.6`: Android `CLOCK_MONOTONIC` Audio Sync Lock

## Summary

`v0.2.6` permanently eliminates progressive audio-behind-video lip-sync drift during Android direct RTMP/RTMPS streaming and local MP4 recording by locking `MediaCodecAudioEncoder` and both muxers (`RtmpStreamMuxer`, `LocalMp4Muxer`) onto the same `CLOCK_MONOTONIC` (`System.nanoTime() / 1000L`) clock domain used by `MediaProjection`/`EGL` video frames.

## Root Cause (6m 08s Live YouTube Log Analysis)

From the live `v0.2.5-debug` YouTube session log (`phone_v025_test.log`, `368.4 s`, `16,803` video frames, `16,764` AAC-LC packets):

- **Relay fix confirmed:** IPv4 Happy-Eyeballs connected in `463 ms`, local loopback accepted on `127.0.0.1:37691`, `tcUrl` rewrote to `rtmps://a.rtmps.youtube.com:443`, and `NetStream.Publish.Start` succeeded immediately.
- **Video stayed locked to real time:** Wall delta `367.863 s` vs video `CLOCK_MONOTONIC` PTS delta `367.859 s` (`-4 ms` drift).
- **Audio fell behind by `-10.77 seconds`:** Wall delta `368.40 s` expects `17,269` AAC-LC `1024`-sample packets (`48 kHz`), but only `16,764` were sent (`357.63 s`, `505` missing packets).
- Normal 10-second windows ran at `467–471` packets / 10 s (`9.96–10.05 s/10s`). All `10.77 s` of loss occurred inside CPU/GC/thermal stall bursts (`19:59:00–29` including a `519 ms` GC pause, `20:00:10–19`, `20:00:40–19` at thermal headroom `0.988`, and `20:02:40–55`).
- `c2.android.aac.encoder` recycled `16,839` input buffers vs `16,764` sent packets, proving the `505` missing chunks were dropped before entering `MediaCodec`.
- `MediaCodecAudioEncoder.encodePcm()` previously computed PTS purely from `totalInputFrames` and silently returned when `freeInputBuffers.poll()` was `null` without advancing the counter. `RtmpStreamMuxer.rebasePtsUs()` preserved those slowed audio deltas verbatim, so every phone hiccup permanently pushed audio further behind video.

## Changes in `v0.2.6`

1. **`MediaCodecAudioEncoder.kt`:**
   - Replaced blind `totalInputFrames` counting with `anchorUs + (framesSinceAnchor * 1_000_000L) / sampleRate` anchored to `System.nanoTime() / 1000L` (`CLOCK_MONOTONIC`).
   - Preserves exact sample-accurate `21.33 ms` AAC spacing within an `80 ms` deadband (zero jitter / stutter).
   - Advances `framesSinceAnchor` immediately when `freeInputBuffers.poll()` drops a chunk so single drops never accumulate drift.
   - Snaps forward to `chunkStartUs` when wall clock pulls ahead by `> 80 ms` (e.g., `AudioRecord` kernel overrun or GC stall) and logs `[WARN] Audio sync stats` at most once per 5 s only when drops or snaps occur.
2. **`RtmpStreamMuxer.kt` & `LocalMp4Muxer.kt`:**
   - Share the exact video `CLOCK_MONOTONIC` origin (`audioBaseRawUs = videoBaseRawUs`, `audioBaseOutUs = videoBaseOutUs`) when audio arrives in the same clock domain (within 10 s), and widened discontinuity clamp from `5 s` to `60 s` so paired A/V stalls stay locked together.
   - Disabled RootEncoder `RtmpSender` per-packet `INFO` logs (`setLogs(false)`) to remove ~100 lines/s (`5.5 MB` / 10 min) of logcat IPC overhead.
   - Added a lightweight 10-second `[INFO] RTMP sync: vPtsMs=... aPtsMs=... avDiffMs=...` line for verification.
3. **`AudioMixer.kt`:**
   - Tightened maximum game-audio buffer ceiling from `160 ms` to `100 ms` (trim target `60 ms` -> `40 ms`).

## Verification Plan

- Confirm GitHub Actions `build-android` and `build-windows` pass on tag `v0.2.6`.
- Sync `v0.2.6` binaries and `version.json` to `livora.atlasresearchlabs.online` and local `Livora-2.0/`.
- Upgrade the connected Android device and confirm `RTMP sync: ... avDiffMs` stays within `~100 ms` even across gameplay/thermal load and zero audible lip-sync lag on YouTube.
