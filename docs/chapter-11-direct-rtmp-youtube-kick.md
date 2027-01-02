# Chapter 11 — Direct RTMP/RTMPS Streaming: YouTube, Kick, Twitch & Custom Setup

This chapter documents the fixes and UI upgrade that turn Livora's direct Android `RTMP_ONLY` path into a simple, safe, ready-to-use live broadcaster for YouTube, Kick, Twitch, and any custom RTMP/RTMPS server.

## 1. Root-Cause Fixes in the RTMP Engine

An audit of `RtmpStreamMuxer.kt`, `StreamSession.kt`, and `StreamKeyStore.kt` uncovered four real issues blocking live ingest:

1. **Missing codec and audio handshake:** `StreamSession.kt` never called `RtmpStreamMuxer.setVideoResolution(width, height, fps)`, `setAudioInfo(48_000, true)`, or `setVideoInfo(sps, pps)` before sending encoded frames.
2. **Stream key exposure in logcat:** `RtmpStreamMuxer.connect()` logged the raw `rtmpUrl/streamKey` string and did not normalize trailing `/` slashes or validate the `rtmp://` / `rtmps://` scheme.
3. **Unenforced codec compatibility:** Sending HEVC frames with an empty VPS buffer broke RTMP ingest. Kick and Twitch require H.264, so `StreamSessionConfig.fromPreset()` now enforces H.264 CBR with 2-second keyframes for `RTMP_ONLY`.
4. **Single-slot key storage:** `StreamKeyStore` only stored one URL and key globally, forcing users to retype credentials when switching platforms.

### What changed

- **[StreamPlatform.kt](../app/src/main/java/dev/livora/core/session/StreamPlatform.kt):** Defines official defaults, URL placeholders, setup instructions, and bitrate limits for **YouTube** (`rtmps://a.rtmps.youtube.com:443/live2`, backup available), **Kick** (account-specific `rtmps://...` URL, 8 Mbps CBR max), **Twitch** (`rtmps://ingest.global-contribute.live-video.net/app`, 8 Mbps CBR max), and **Custom**.
- **[StreamKeyStore.kt](../app/src/main/java/dev/livora/data/prefs/StreamKeyStore.kt):** Encrypted per-platform storage backed by Android Keystore (`EncryptedSharedPreferences`) with transparent migration from legacy single-key entries.
- **[RtmpStreamMuxer.kt](../app/src/main/java/dev/livora/core/pipeline/impl/RtmpStreamMuxer.kt):**
  - URL normalization and scheme validation (`rtmp://` or `rtmps://`).
  - Redaction of stream keys in every log line (`redactUrl()`).
  - Cached metadata (`width`, `height`, `fps`, `sampleRate`, `isStereo`, raw H.264 `sps`/`pps` with Annex-B start codes stripped) automatically applied before/on connect and reconnect.
  - `setVideoInfoFromFormat(MediaFormat)` and `setVideoInfoFromAnnexB(ByteArray)` extractors wired from `StreamSession`.
  - Gating of `sendVideo` until `sps`/`pps` are registered and `sendAudio` until `setAudioInfo` is registered.
- **[StreamSession.kt](../app/src/main/java/dev/livora/core/session/StreamSession.kt):** Calls `setVideoResolution`, `setAudioInfo(48_000, true)`, `setVideoInfoFromFormat`, and `setVideoInfoFromAnnexB`; updates resolution on live resize; requests an IDR keyframe immediately on connect; exposes `lastError` for clear UI reporting.

## 2. Simple Platform Picker UI & Real Icons

Added compile-time verified Android vector drawables in `app/src/main/res/drawable/`:

- `ic_platform_youtube.xml` (YouTube rounded red mark + white play glyph)
- `ic_platform_kick.xml` (Kick `#53FC18` pixel `K` mark)
- `ic_platform_twitch.xml` (Twitch `#9146FF` mark)
- `ic_platform_custom.xml` (minimal monochrome server glyph)

Updated `StreamConfigScreen.kt` to provide:

- A clean 4-tile platform row matching Livora's OLED Obsidian surfaces.
- One-line instructions showing where to copy the Server URL and Stream Key.
- **Paste** buttons for Server URL and Stream Key, **Show / Hide** for the key, **Use Backup server** toggle for YouTube, **Edit / Clear** actions when saved, and automatic save when tapping **Go Live**.
- Platform-aware CBR bitrate slider (`2–51 Mbps` YouTube, `2–8 Mbps` Kick/Twitch, `1–50 Mbps` Custom), `30 / 60` FPS selector, and explicit H.264 compatibility note.
- Notification subtitle now displays the active platform name (e.g., `YouTube · 1920x1080 · 60fps`).

## 3. Documentation & User Manual

Updated both the built-in offline [UserGuideScreen.kt](../app/src/main/java/dev/livora/ui/screens/UserGuideScreen.kt) and [user-manual.md](user-manual.md) with step-by-step instructions and recommended encoder limits for YouTube, Kick, Twitch, and Custom RTMP.

## 4. Live YouTube Studio Verification Fix (A/V Timestamp Rebasing & Fixed 16:9 Canvas)

During the first live YouTube RTMPS test on Motorola Edge 40 Neo, YouTube accepted the stream (`Excellent`) and acknowledged >32 MB of H.264/AAC data, yet rendered a black preview. Diagnostics uncovered two root causes:

1. **112-hour A/V PTS offset:** `MediaCodec` Surface video emitted `CLOCK_MONOTONIC` uptime timestamps (`~406,030s`), while `MediaCodecAudioEncoder` started at `0 us`. YouTube dropped video frames against the mismatched audio clock.
2. **Mid-stream resolution flips:** `resizeCaptureLocked()` rebuilt the encoder mid-stream from `1920x1080` to `848x1920` and back on rotation, changing SPS/PPS during an active FLV/RTMP broadcast.

### Fix applied

- **`RtmpStreamMuxer.kt`:** Rebased both video and audio onto a shared zero-based monotonic clock (`nextMonotonicPtsUs()`), gated initial video transmission until the first clean IDR keyframe (`sentFirstKeyframe`), and logged the first rebased video/audio packets once for verification.
- **`StreamSession.kt`:** Locked `RTMP_ONLY` sessions to a single fixed 16:9 canvas (`resizeCaptureLocked()` skipped when `!isLanMode`) while keeping full dynamic portrait/landscape resize for USB/Wi-Fi PC capture.
