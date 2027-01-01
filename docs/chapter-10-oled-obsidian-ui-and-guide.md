# Chapter 10 -- OLED Obsidian UI, Greek Lambda-Aperture Emblem & Built-In User Guide

**Date:** 2027-01-01

---

## Overview

Redesigned both the Android and Windows applications around a pure OLED Obsidian monochrome design system (`#000000` black, `#0A0A0A` onyx, `#242424` hairlines, `#F5F3EE` marble white, `#8F8B84` stone gray). Removed all indicator dots, pulsing animations, colored badges, bracket tags, and emojis while keeping every screen and control label plain and immediately understandable.

---

## Key Changes

### 1. Brand Emblem & Icons
- Replaced the legacy blue/red-dot launcher icon with the minimalist monochrome **"The Bridge"** emblem (portrait phone frame linked directly into a landscape PC display bracket).
- **Android:** Updated `ic_launcher_background.xml` (`#000000`), `ic_launcher_foreground.xml`, `ic_stream_notification.xml`, and `ic_stop.xml`, plus added reusable `LivoraEmblem` Compose vector canvas component.
- **Windows:** Added procedural `64x64` RGBA `build_livora_icon()` wired directly into `eframe::ViewportBuilder::with_icon(...)`.

### 2. Minimalist OLED Component Kit (`LivoraComponents.kt`)
- `ObsidianSegmentedControl`: flat monochrome segmented selector (active option inverts cleanly to solid `#F5F3EE` with `#000000` text).
- `ObsidianToggle` / `ObsidianToggleRow`: architectural hairline toggle switch replacing bright Material blue switches.
- `ObsidianSliderRow`, `ObsidianKeyValueRow`, `ObsidianHairlineDivider`, `ObsidianSectionLabel`, `ObsidianPrimaryButton`, `ObsidianSecondaryButton`.

### 3. Redesigned Screens & Built-In User Guide
- **Android:**
  - `ProbeScreen.kt`: pure `#000000`, centered `LivoraEmblem`, hairline progress bar.
  - `HomeScreen.kt`: clean `Device` spec table divided by 1 px hairlines + `Guide` button.
  - `StreamConfigScreen.kt`: clean `Setup` screen with monochrome segmented controls (`USB / Wi-Fi / RTMP`, `Screen / Camera`, `H.264 / HEVC`, `30 / 60 / 90 / 120`, `Max / Balanced / Cool`), bitrate slider, and clean hairline toggles.
  - `StreamingScreen.kt`: removed pulsing `live_dot` animation and `[CLIP]` stamps; clean tabular uptime + `Save Clip` / `Stop`.
  - `UserGuideScreen.kt`: new offline built-in User Guide accessible from both `HomeScreen` and `StreamConfigScreen`.
- **Windows (`livora-desktop/src/main.rs`):**
  - Full pure `#000000` / `#0A0A0A` / `#242424` / `#F5F3EE` monochrome `egui::Visuals`.
  - Stripped all `(M1)/(M2)/(M3)/(M4)` stamps, neon progress bars, and colored borders.
  - Minimal top-right bar (`Menu`, `Stats`, `Rotate`, `Full`, `Game`, `Mic`, `Guide`).
  - New built-in offline **User Guide** window toggled via `Guide` or `F1`.

### 4. Upgraded Live Foreground Notification (`StreamingForegroundService.kt`)
- Pure monochrome styling (`#000000` accent), native live ticking chronometer (`setUsesChronometer`), silent updates (`setOnlyAlertOnce`).
- Real-time collapsed summary (`USB · 1872x848 · 60fps` / `42.4 Mbps · 4 ms · Mic on`) and expanded `BigTextStyle` detail (codec, game audio, mic state).
- 3 clean mid-game actions without leaving the app: **Clip** (saves 60s Instant Replay), **Mute Mic / Unmute Mic** (zero-latency PCM silence mute), and **Stop** (full session teardown).
