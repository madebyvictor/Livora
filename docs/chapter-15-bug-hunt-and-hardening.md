# Chapter 15 — Full-Stack Bug Hunt, Dead-Code Cleanup & Honesty Hardening

This chapter documents the multi-agent audit and hardening pass across the Android app, Rust Windows receiver, companion C++17 virtual camera stub, build scripts, and user documentation.

## 1. Android Core Fixes

- **Audio & Mic Contention Awareness:**
  - `GameAudioCapture.kt` and `MicAudioCapture.kt` mark `audioRecord` `@Volatile` for safe cross-thread stop and clean `join(500)`.
  - `GameAudioCapture.kt` adds `AudioAttributes.USAGE_UNKNOWN` matching so additional game engines route audio properly on Android 10+.
  - `MicAudioCapture.kt` registers `AudioManager.AudioRecordingCallback` on Android 10+ to detect `isClientSilenced` (for example when Discord or in-game voice chat preempts the microphone) and notifies `StreamSession` and the floating overlay (`MIC BLOCKED`).
  - `AudioMixer.kt` decays smoothly on single-frame underruns instead of aggressively resetting pre-buffering on every momentary dip.
- **Encoder & Muxer Thread Safety:**
  - `MediaCodecAudioEncoder.kt` reads `this@MediaCodecAudioEncoder.listener` instead of capturing a stale local parameter and releases dequeued input buffers on null/error paths.
  - `MediaCodecVideoEncoder.kt` synchronizes `release()`, `handleOutputBuffer()`, `requestKeyFrame()`, `signalEndOfInput()`, and `requestBitrateChange()` under `codecLock`.
  - `LocalMp4Muxer.kt` synchronizes all operations under `lock`, separates `stop()` and `release()`, rebases video and audio PTS onto a shared 0-based session clock, and deletes empty/failed output files on teardown.
  - `RtmpStreamMuxer.kt` synchronizes `rtmpClient` lifecycle under `clientLock` and holds initial audio until the first video IDR arrives so A/V start aligned near 0 ms.
  - `TcpLanMuxer.kt` synchronizes socket/channel teardown, sends `PKT_PONG` reliably, deduplicates `request_keyframe` bursts with `compareAndSet`, periodically sends `PKT_PING` for live phone-side RTT, and adds `release()` to cancel its coroutine scope.
- **Session, Overlay, Chat & Hardware Helpers:**
  - `StreamSession.kt` tracks a single `reconnectAttemptJob`, defers RTMP replay flush and `onResumed()` until `RtmpConnectionEvent.Connected`, checks `initLatch.await(3, TimeUnit.SECONDS)` return status, fixes `gameAudioEnabled()` to reflect mute state, cancels `scope`/`muxScope`/`stateMachine` on teardown, and surfaces honest thermal warnings when FPS capping is not dynamically applied.
  - `StreamSessionStateMachine.kt` adds `@Synchronized` transitions, handles `onConnected()` from `Reconnecting`, ignores duplicate `onNetworkLost()` bursts while a reconnect timer is active, and adds `release()`.
  - `OverlayControllerService.kt` cancels delayed CSS retry callbacks on teardown, closes chat when `ACTION_REFRESH_CHAT` sees `ChatPlatform.NONE`, handles `MotionEvent.ACTION_CANCEL` on bubble/chat/resize listeners, handles WebView `onRenderProcessGone`, and displays `MIC BLOCKED` when silenced by the OS.
  - `YouTubeLiveChatClient.kt` tracks `@Volatile activeConnection` so coroutine cancellation aborts blocked HTTP sockets and tightens Private-stream detection (`"reason":"Private video"`).
  - `CameraCaptureManager.kt`, `ThermalGovernor.kt`, `ConnectivityMonitor.kt`, `ClipExporter.kt`, `ReplayBuffer.kt`, `EglCore.kt`, `DeviceProfileStore.kt`, `DeviceCapabilityProbe.kt`, and `StreamingForegroundService.kt` hardened for null/exception safety, monotonic timing (`elapsedRealtime`), API 29+ `isSoftwareOnly`, safe enum parsing, and resource cleanup.
- **Removed Dead Core Files:** Deleted unused `AudioCapture.kt` and `MultiStreamMuxer.kt`.

## 2. Android UI, ViewModel, Manifest & Gradle Cleanup

- `MainActivity.kt` switches navigation flags to `rememberSaveable`, verifies Camera FGS readiness and `startCameraSession()` return value, preserves `PC_LAN` mode when tapping `PC Capture`, cleans up mic prewarm FGS on early return, and removes unused `HomeScreen` parameters.
- `StreamViewModel.kt` returns `Boolean` from `saveStreamKey()` and `startCameraSession()`, eliminates the `applyProfile()`/`selectPlatform()` async race, syncs FPS/bitrate on init and USB auto-launch, wraps `startService` calls in `runCatching`, stops overlay/FGS in `onCleared()`, forwards `StreamState.Degraded.reason` and `micSilenced`, updates notifications on `TOGGLE_GAME`, preserves existing port when input is empty, and removes dead `clearError()`.
- `StreamConfigScreen.kt` validates non-empty RTMP hosts, only closes the key editor when save succeeds, keys `portInput` on `pcPort`, formats `USB`/`Wi-Fi` in Saved Profiles, disables 90/120 FPS options above the real display refresh rate, and pins validation errors above the bottom button.
- `HomeScreen.kt` removes unused parameters and dead click handlers, changes `"Start USB Capture"` to `"Open USB Setup"`, and aligns API 26-28 clip directory lookup with `ClipExporter.kt`.
- `StreamingScreen.kt` adds `BackHandler` so pressing Back while live minimizes the app instead of abandoning the session screen.
- `StreamKeyStore.kt` validates non-empty RTMP hosts, cleans up legacy keys during migration, and removes unused helpers.
- Removed unused Gradle dependencies (`kapt`, Room, WorkManager, `play-services-auth`, `material-icons-extended`, `ui-tooling-preview`), unused manifest permissions (`CHANGE_NETWORK_STATE`, `READ_MEDIA_VIDEO`), unused `strings.xml` entries, and dead color tokens in `Color.kt`.

## 3. Rust Windows Receiver & Native C++ Stub Hardening

- `livora-record`: Fixed `Mp4Recorder::stop()` shutdown order with a 3s finalize timeout, killed leaked `ffmpeg` processes when `stdin` is missing, drained `stderr` concurrently in `remux_annexb_to_mp4()` to prevent pipe deadlocks, dropped `+nobuffer` from `MultistreamEngine`, verified `audio_sink.is_some()` for status labels, and guarded paired audio mixing against <2-sample drains.
- `livora-video`: Replaced unchecked arithmetic in `read_se()` and H.264/HEVC SPS width/height/crop calculations with checked operations to prevent overflow panics on malformed streams.
- `nv12_renderer.rs`: Moved color/rotation uniform upload ahead of the `frame.generation` early return so pressing `R` rotates static or paused frames immediately.
- `livora-desktop/src/main.rs`: Synced `cam_facing` from live `camera_caps`, converted the HUD frame to pure OLED monochrome, and updated the built-in Guide text honestly for Spout2 and PC Multistream.
- `livora-vcam` & `native/vcam-source`: Cached registry/OS status inside `VirtualCamPublisher` instead of polling the Windows registry every frame, and updated `DllRegisterServer`/`DllUnregisterServer` in `livora_vcam_source.cpp` to return `E_NOTIMPL` honestly until the COM factory is implemented.
- `livora-core`: Reset all session fields (`game_audio_enabled`, `mic_audio_enabled`, `capture_mode`, `dropped_frames`, `color_standard`, `color_range`) on `ClientDisconnected`, avoided calling `ffmpeg_available()` twice on default snapshot creation, and removed unused `thiserror` from `Cargo.toml`.

## 4. Documentation Honesty Alignment

- Fixed duplicate Chapter 08 listing and sorted chapters 01-15 in `README.md`.
- Updated `README.md`, `docs/user-manual.md`, and `UserGuideScreen.kt` to match exact UI labels (`Livora`, `Connect your phone`, `Menu`, `Stats`, `Rotate`, `Full`, `Game`, `Mic`, `Guide`, `Clip`), note `ffmpeg` requirements and software AAC audio encoding, clarify Spout2 DXGI handle pending status, and note the Virtual Camera COM stub status.
