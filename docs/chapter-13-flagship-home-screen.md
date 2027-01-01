# Chapter 13 — Action-First OLED Studio Home Screen

This chapter replaces the previous diagnostic-table Home screen with a calm, action-first **Livora Studio Launcher** built strictly from live runtime APIs and persisted user configuration (zero mock data, zero pulsing dots, zero emojis).

## What changed in `HomeScreen.kt`

1. **Hero Launch Card:** Shows the currently active destination (`USB Capture Card`, `Wi-Fi PC Link`, `YouTube Live`, `Kick Live`, `Twitch Live`, or `Custom Live`), live configuration summary (`resolution / fps / Mbps / codec`), and primary **Open Setup** CTA.
2. **Quick Launch Destinations (2x2 Grid):** Real vector marks for **YouTube**, **Kick**, **Twitch**, and **PC Capture** showing live credential state (`Key saved` / `Set up key` / `USB / Wi-Fi`). Tapping any tile jumps directly into Setup pre-selected for that destination.
3. **Saved Profiles:** Shown only when the user has saved at least one profile; tapping applies the profile and opens Setup immediately.
4. **Live Readiness Checklist:** Refreshes on `ON_RESUME`:
   - **Floating Overlay:** Real `Settings.canDrawOverlays()` check (tap opens Android overlay permission directly).
   - **Microphone:** Real `RECORD_AUDIO` permission check (tap launches runtime request).
   - **Live Chat:** Active chat target (`YouTube <id>`, `Kick @name`, `Twitch @name`, or `Off`).
   - **Saved Clips:** Real `MediaStore.Video.Media` count from `Movies/Livora/Clips`.
5. **Collapsible Device Details:** Raw encoder/codec/thermal probe metrics are tucked cleanly behind a single **`Device  ·  Details / Hide`** row at the bottom so the first screen stays focused on streaming.
