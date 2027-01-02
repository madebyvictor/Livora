# Chapter 21 — Sprint 1 Hardening: Security, Deadlocks & Audio/Video Correctness

Following the full 3-agent deep audit across PC Studio, PC Receiver & Bridges, and Android, Sprint 1 resolves the highest-severity security, deadlock, resource-leak, and audio/video bugs across the entire codebase.

## 1. PC Studio & Audio (`livora-capture`, `livora-audio`, `livora-desktop`)
- **`-f tee` & `srt://` Stream-Key Redaction (`encoder.rs`):** Split tee arguments on `|`, strip `[f=...]` prefixes, redact RTMP/RTMPS keys per branch (preventing local filenames after `|` from defeating `rfind('/')`), and redact `passphrase=` / `streamid=` in `srt://` URLs. Added unit test `redacts_secrets_in_tee_and_srt_urls`.
- **Fail-Loud Outputs (`encoder.rs`):** Replaced silent `onfail=ignore` with `onfail=abort`, hardened `escape_tee_path()` (`\`, `:`, `[`, `]`, `|`, `'`), and skipped `-flags +global_header` when an `srt://` (`mpegts`) branch is present.
- **AV1 CQP & Native Even Rounding (`encoder.rs`):** Mapped UI `12..=36` QP scale cleanly to AV1 qindex (`* 2`, clamped `16..=120`), gave QSV/x264/x265 real `VBR` maxrate (`1.5x`), and rounded Native scaling to `trunc(iw/2)*2:trunc(ih/2)*2` so odd-sized windows never crash FFmpeg. Added unit test `maps_av1_cqp_to_qindex_and_rounds_native_even`.
- **Audio Drift & Gate Fixes (`pc_capture.rs`):** Replaced drifting `sleep(20ms)` with deadline-paced `Instant` scheduling + Win32 `timeBeginPeriod(1)` / `timeEndPeriod(1)`, added `SampleFormat::I32` support, rejected unsupported formats cleanly instead of casting to `f32`, switched noise gate hold & smoothing to stereo-symmetric time-based coefficients, and changed meter decay to time-based exponential damping.
- **Engine Lifecycle & Progress (`engine.rs`):** Added `Drop` on `LoopbackPcmSender`, published `audio_tx_slot` only **after** `cmd.spawn()` succeeds, reduced `sync_channel` from `256` (~5.1s!) to `24` (~480 ms), switched stderr parsing to handle `\r` and `\n`, joined `stderr_thread` on unexpected exits, used explicit `NORMAL_PRIORITY_CLASS`, and extended stop finalize timeout to `6s`.
- **Config Safety (`config.rs`):** Atomic `tmp -> rename` saves, `.json.bak` backup on corrupt parse (never silently wipes encrypted keys), `has_key()` accepts keyless `srt://` URLs, and `set_stream_key()` returns `bool` so UI reports real DPAPI failures.
- **Preview GDI Contract & Fallback (`win32_sys.rs`):** Deselects bitmaps before `GetDIBits` in both capture paths, detects all-black `PrintWindow` surfaces (DX12/Vulkan/protected games), and falls back using shadow-free `DWMWA_EXTENDED_FRAME_BOUNDS`.
- **Studio UI & Hotkeys (`studio_ui.rs`, `main.rs`):** Millisecond recording filenames (no same-second overwrite), accurate `Recording` vs `Live` status, verified 3s test clip file existence before opening Explorer, reset `show_key_text` on save, disabled misleading `B-Frames` pills under `Ultra-Low`, fixed asymmetric `Native` display (`width == 0 || height == 0`), guarded PC Studio hotkeys (`F1`, `F8`, `F9`, `F11`, `Escape`) with `!wants_keyboard_input()`, and scoped `F8` to stop only record-only sessions.

## 2. PC Receiver & Bridges (`livora-record`, `livora-net`, `livora-spout`, `livora-video`, `main.rs`)
- **`LivePcmSink` Stop Deadlock Fixed (`livora-record`):** Signaled `stop_flag`, closed video stdin, waited/terminated FFmpeg (8s finalize timeout for MP4 `+faststart`), and only **then** joined `LivePcmSink`. Also prevented sparse mic packets from trapping Game audio beyond ~200 ms.
- **USB Watcher Timeout Leak (`livora-net`):** Added `kill_on_drop(true)` to `run_adb` and raised `adb install` timeout to `60s`.
- **Decoder & Spout Safety (`livora-video`, `livora-spout`):** Increased `-probesize` to `262144`, enabled multi-threaded SW fallback (`-threads 0`), and guarded `nv12_to_bgra_bt709` against odd-width out-of-bounds reads.
- **Phone Capture UI Fixes (`main.rs`):** Fixed `Flip Cam` reverting to stale `SessionHello` capabilities, fixed `File -> Open Recordings` to open the Phone Capture folder in Phone mode, and lowered idle Phone Capture repaint from `8 ms` (125 Hz spin) to `150 ms`.

## 3. Android App (`app/`)
- **`Connecting` Hang Fixed (`StreamSessionStateMachine.kt`):** `onNetworkLost()` now transitions cleanly from `Connecting` -> `Ended(CONNECTION_TIMEOUT)` instead of hanging forever.
- **Startup Leak Fixed (`StreamSession.kt`):** `stop()` calls `teardown()` directly when still in `Idle`.
- **Mic-Stall Game Audio Guard (`StreamSession.kt`):** Tracks `lastMicPacketMs`; if Discord/VoIP/BT stalls mic delivery for >150 ms, Game audio encodes directly to AAC instead of freezing silent.
- **Local MP4 Format Race Fixed (`LocalMp4Muxer.kt`):** Caches `pendingVideoFormat` and `pendingAudioFormat` so formats emitted before async `connect()` finishes are immediately registered when the muxer opens.
- **Offline LAN / USB Stability (`StreamSession.kt`):** Skips `ConnectivityMonitor` internet checks in USB/LAN mode so offline hotspots and `adb reverse` are never falsely dropped.
- **Overlay & Thread Safety (`StreamSession.kt`, `OverlayControllerService.kt`, `user-manual.md`):** Marked `currentBitrateBps` `@Volatile`, reset `isLive = false` in `OverlayControllerService.onDestroy()`, and updated `user-manual.md` honestly for instant clip duration/audio (`<=10s / 50 MB`, video-only).
