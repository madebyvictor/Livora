# Chapter 13 — Action-First OLED Studio Home Screen

This chapter replaces the previous diagnostic-table Home screen with a calm, action-first **Livora Studio Launcher** built strictly from live runtime APIs and persisted user configuration (zero mock data, zero pulsing dots, zero emojis).

## What changed in `HomeScreen.kt` (v2 — zero duplicates)

1. **Removed the duplicate Hero card** that previously repeated and contradicted the active destination status (`READY` vs `Set up key`).
2. **Clean `Go Live` header:** Single concise headline + subtitle.
3. **Single-source-of-truth Destination rows:** Each destination (**YouTube**, **Kick**, **Twitch**, **PC Capture**) appears exactly once with its real vector icon, crisp selection border, and honest live status (`Ready` vs `Set up key` / `USB / Wi-Fi`).
4. **Saved Profiles:** Shown only when the user has saved at least one profile; tapping applies and opens Setup immediately.
5. **Compact System checklist:** Live `ON_RESUME` checks for **Floating Overlay**, **Microphone**, **Live Chat**, **Saved Clips** (`MediaStore` count), and collapsible **Device** hardware specs.
6. **Honest bottom CTA:** Adapts strictly to real state (`Set Up YouTube`, `Continue to YouTube`, `Start USB Capture`, or `Open Setup`).
