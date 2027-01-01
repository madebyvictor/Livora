# Chapter 17 — PC Studio UI Overhaul: Frameless OLED Title Bar, Resizable/Floatable Docks & High-Contrast Controls

Following live Windows screenshots of PC Studio Phase 1 (`h264_nvenc`, WASAPI Loopback, Microphone Array, and live preview all verified working), this chapter fixes every visual/layout issue and upgrades the dashboard to OBS-style adjustable ergonomics:

## 1. Fixed Unreadable White Pills
- Removed `visuals.override_text_color = Some(marble)` in `main.rs`, which previously overrode selected buttons' black foreground color and caused white-on-white pills.
- Added a dedicated `pill_button()` helper in `studio_ui.rs` explicitly rendering black text on marble (`#F5F3EE`) when selected and marble text on basalt (`#141414`) with a hairline stroke when unselected.

## 2. Eliminated Preview / Action Bar Overlap
- Replaced manual `allocate_ui` + `painter.rect_filled` stacking with strictly partitioned `egui::TopBottomPanel`s:
  1. Frameless OLED title bar (`36px`)
  2. Preview stage (`CentralPanel`, guaranteed 0% overlap)
  3. Dedicated Action Strip (`46px` directly beneath the preview)
  4. Resizable Bottom Studio Dock (drag horizontal edge up/down)

## 3. Unified Frameless OLED Title Bar & Popup Menus
- Enabled `with_decorations(false)` so the unmatched gray OS title bar is gone completely.
- The single `#000000` top bar combines:
  - Vector **"The Bridge"** emblem + `LIVORA` wordmark
  - High-contrast `PC Studio` / `Phone Capture` switcher
  - Real OBS-style popup menus: **`File`**, **`Panels`** (show/hide/pop-out/reset), **`Settings`**, **`Guide`**
  - Live telemetry (`RAM MB | CPU % | encoder`) and `Game Mode (F9)`
  - Frameless drag handle, double-click maximize, bottom-right resize grip, and `_` / `[ ]` / `X` controls

## 4. Resizable, Collapsible & Pop-Out Floating Windows
- Drag the top edge of the bottom dock to resize height (persisted in `studio_config.json`).
- Drag the vertical splitters between **Scenes & Sources**, **Audio Mixer**, and **Destinations & Output** to resize columns (persisted).
- Click **`Pop`** on any panel header to detach it as a draggable, resizable, collapsible floating window, or **`Dock`** to snap it back.
- Added draggable, resizable **`Settings`** dialog (Output, Audio, Stream Keys, Performance, Hotkeys) and **`Stats`** window.

## 5. Lower PC Studio Memory Usage
- Lazy-initializes `ReceiverEngine` only when the user switches to **Phone Capture** (saving background threads, Tokio runtime, and receiver buffers during PC AAA game sessions).
- Reduced dashboard thumbnail preview cap from `960px` to `640px` (~2.25x lower pixel footprint).
