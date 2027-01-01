# Chapter 12 — Floating Gaming Overlay (Phases 1–3): Controls, Live Chat & Instant Setup

This chapter documents all three phases of Livora's distraction-free Android gaming overlay: crash-isolated controls, touch-passthrough live chat for YouTube/Kick/Twitch, live audio/bitrate tuning, branded privacy slate, saved profiles, Share-to-Livora, and Quick Settings tile integration.

## 1. Phase 1 — Core Controls & UX Refinements

- **Round freely-movable Livora button:** `44dp` circular translucent OLED Obsidian button carrying the monochrome **The Bridge** logo (`ic_stream_notification.xml`), freely placable anywhere on screen with separate saved `(x, y)` coordinates for portrait and landscape.
- **Tap-outside dismissal:** Removed the `Hide` button; a temporary transparent scrim behind the expanded panel dismisses it cleanly when tapping anywhere outside (removed immediately on collapse so zero game touches are blocked).
- **3x3 action grid:** `Mic` / `Mic off`, `Game Audio` / `Audio off` (mutes outgoing stream audio only — headphones keep hearing the game), `Clip`, `Pause` / `Resume`, `Stats` / `Stats on` (`FLAG_NOT_TOUCHABLE` strip with uptime, Mbps, FPS, and real battery °C), `Chat`, `Chat Lock` / `Chat Move`, `More`, and misclick-proof 2-tap `Stop` -> `Confirm`.
- **Viewer invisibility:** Automatically hidden from viewers when paired with Android 14/15 **Share a single app** capture mode.

## 2. Phase 2 — Touch-Passthrough Live Chat (YouTube, Kick, Twitch)

- **[ChatOverlayConfig.kt](../app/src/main/java/dev/livora/core/session/ChatOverlayConfig.kt):** Auto-extracts 11-character YouTube Video IDs from any `youtu.be`, `youtube.com/live`, `watch?v=`, `studio.youtube.com/video`, or `shorts/` link, and builds popout chat URLs for YouTube, Kick, and Twitch.
- **[YouTubeLiveChatClient.kt](../app/src/main/java/dev/livora/core/session/YouTubeLiveChatClient.kt):** Native zero-login, zero-API-key YouTube InnerTube `get_live_chat` JSON client (~200 KB RAM vs 80 MB WebView). Renders crisp pure-OLED native chat lines with zero browser chrome or error pages, and reports Private/Unlisted status clearly (Public or Unlisted required for login-free chat).
- **Desktop-UA `WebView` for Kick & Twitch:** Instantiated lazily only when `Chat` is toggled on, using a desktop Chrome `User-Agent`, injected OLED CSS, and proper detach-before-destroy cleanup (`removeView` before `WebView.destroy()`).
- **`Chat Lock` (`FLAG_NOT_TOUCHABLE`):** Lets 100% of aiming, scoping, and fire inputs pass directly through the chat window; **`Chat Move`** reveals the draggable header (`Reload` / `Close`) and bottom-right resize grip, saving bounds separately for portrait and landscape.
- **Android Share Sheet (`ACTION_SEND`):** Sharing any YouTube live link directly to Livora extracts and persists the chat Video ID immediately (and refreshes live chat if already streaming).

## 3. Phase 3 — Branded Pause Slate, Mid-Game Tuning & Instant Setup

- **[PauseSlateRenderer.kt](../app/src/main/java/dev/livora/core/pipeline/impl/PauseSlateRenderer.kt):** Renders a cached pure-OLED **`STREAM PAUSED / BE RIGHT BACK`** GL texture (zero per-frame CPU allocation) while muting both mic and game audio and keeping encoder PTS advancing so RTMP connections never drop.
- **Expandable `More` drawer:** Mid-game **Mic Gain** (`50%–200%`), **Game Gain** (`50%–150%`), **Emergency Bitrate** (`3M/6M/8M` RTMP or `15M/30M/45M` USB/LAN), and **Chat Opacity** (`35%/60%/85%`). Real PCM scaling and live `MediaCodec` bitrate changes run directly inside `StreamSession.kt`.
- **[StreamProfiles.kt](../app/src/main/java/dev/livora/core/session/StreamProfiles.kt):** Save and apply up to 6 reusable setups in one tap right at the top of `Setup`.
- **[LivoraTileService.kt](../app/src/main/java/dev/livora/core/service/LivoraTileService.kt):** Android Quick Settings tile (`ACTION_OPEN_SETUP`, API 34+ `PendingIntent` safe) for one-tap access from anywhere.
