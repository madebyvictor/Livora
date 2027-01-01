# Chapter 12 — Floating Gaming Overlay (Phase 1): Distraction-Free Controls & Privacy Pause

This chapter documents Phase 1 of Livora's distraction-free Android gaming overlay: a crash-isolated, ultra-lightweight `SYSTEM_ALERT_WINDOW` controller designed specifically for mobile gamers who cannot afford blocked touch zones, accidental stream stops, or leaked private screens.

## 1. Why Native Android Views Inside a Separate Service

- **Crash isolation:** Runs inside `OverlayControllerService.kt`, decoupled from `StreamingForegroundService.kt`. Any overlay issue cannot bring down the active broadcast.
- **Minimal game impact:** Uses lightweight native Android `View` widgets (`FLAG_NOT_FOCUSABLE | FLAG_LAYOUT_IN_SCREEN`) instead of spinning up a second Jetpack Compose runtime over the game.
- **Viewer invisibility:** When paired with Android 14/15 **Share a single app**, the overlay renders above the game window while remaining invisible to viewers on YouTube, Kick, Twitch, or PC capture.

## 2. Core Controls Implemented

- **Slim edge-snapped tab:** Collapses to a translucent `20dp x 64dp` OLED Obsidian handle with a vertical marble grip bar. Draggable along both edges with separate saved anchors for portrait and landscape.
- **Mic / Mic off:** Zero-latency PCM silence toggle wired directly into `StreamSession.toggleMicMute()`.
- **Game / Game off:** Zero-latency game audio PCM silence toggle wired into `StreamSession.toggleGameMute()`.
- **Clip:** Triggers `StreamViewModel.triggerInstantClip()` without leaving the game.
- **Pause / Resume (Privacy Mode):** Switches `OpenGLCompositorImpl.paused = true` (renders a pure black frame while keeping encoder PTS advancing continuously so RTMP servers stay connected) and mutes both mic and game audio.
- **Stats / Stats on:** Toggles an ultra-slim `FLAG_NOT_TOUCHABLE` text strip displaying live uptime, bitrate (Mbps), target FPS, and real battery temperature (`BatteryManager.EXTRA_TEMPERATURE`).
- **Stop -> Confirm:** Misclick-proof 2-tap stop with a 3-second auto-reset timer.

## 3. Setup Integration & Permissions

- Added persisted **Floating Overlay** toggle to `StreamConfigScreen.kt`.
- Added lifecycle-aware (`ON_RESUME`) `Settings.canDrawOverlays()` check with an inline **Allow Display Over Other Apps** button that opens Android's overlay settings directly when missing.
- Updated `UserGuideScreen.kt` and `docs/user-manual.md`.

## 4. Next Planned Milestone (Phase 2)

Touch-passthrough floating live chat overlay (`FLAG_NOT_TOUCHABLE` toggle, opacity/size controls, dark transparent CSS popout `WebView`) for **YouTube Live**, **Kick**, and **Twitch** — zero API keys or paywalls required.
