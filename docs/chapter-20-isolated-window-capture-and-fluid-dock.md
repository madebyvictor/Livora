# Chapter 20 — PC Studio Phase 5: Isolated Single-Window Capture & Fluid Drag-to-Dock Animations

This chapter documents the fixes for **Single Window** preview capture and the upgrade from menu-based docking to **hold-and-drag magnetic reflow with smooth micro-animations**.

## 1. Real Isolated Single-Window Preview (`win32_sys.rs`)
- **Root Cause:** `capture_window_thumbnail()` previously called `capture_region_thumbnail()` on `GetWindowRect()` (desktop DC), so any window behind Livora showed whatever was on top of it instead of the chosen app. Meanwhile `enumerate_windows()` included Livora's own windows, its console (`livora-desktop.exe`), cloaked background UWP windows, and `NVIDIA GeForce Overlay`.
- **Fixes:**
  - Switched `capture_window_thumbnail()` to **`PrintWindow(hwnd, src_dc, PW_RENDERFULLCONTENT)`**, rendering ONLY that window's real surface even when covered behind Livora, with clean fallback to screen region only if `PrintWindow` fails.
  - Filtered `enumerate_windows()` using `GetCurrentProcessId()`, `DwmGetWindowAttribute(DWMWA_CLOAKED)`, `DWMWA_EXTENDED_FRAME_BOUNDS` (accurate shadow-free dimensions), window class checks, and system overlay exclusions (`NVIDIA GeForce Overlay`, `Program Manager`, `Windows Input Experience`, `Settings`, `Livora`, `livora-desktop.exe`).
  - Added `WindowInfo::display_title()` to strip unrenderable emoji tofu glyphs (`□□□`) in the UI while preserving the exact original window title for FFmpeg `gdigrab title=...`.
  - Renamed source mode buttons clearly to **`Entire Screen`** and **`Single Window`**, and tracked selection by exact **`HWND`** (falling back to title across restarts).

## 2. Hold-and-Drag Magnetic Docking & Live Reflow (`studio_ui.rs`)
- Removed the bulky `Dock` text dropdown from panel headers; replaced with a full draggable header bar (subtle grip ticks on hover), a minimal drawn vector **Pop Out OS Window** icon, and a drawn vector close icon.
- Hold & drag ANY panel header or Center tab:
  - **Between panels** inside `Bottom`, `Left`, or `Right` -> **sibling panels smoothly slide apart** to open a live insertion gap right where the panel will drop.
  - **Outer empty edges** -> subtle `LEFT`, `RIGHT`, `BOTTOM`, and `CENTER TAB` edge strips appear on demand.
  - **Top pill (`Drop for OS Window`) or past any edge of the main window** -> automatically detaches into a standalone multi-monitor OS window.
  - **Press `Escape`** anytime during drag to cancel cleanly.
- Dragging a floating in-app window header docks it straight back into any zone.

## 3. Smooth 60–144 Hz Micro-Animations (`studio_ui.rs`, `main.rs`)
- Frame-rate independent exponential damping (`1.0 - (-18.0 * dt).exp()`) across:
  - Docked panel rect glide on dock, reorder, hide, show, and layout preset switch (1:1 zero-lag override while directly dragging a splitter).
  - Smooth opening of drag insertion gaps and damped ghost preview card tracking.
  - Sliding marble underline indicator across `Center` tabs.
  - `animate_bool_with_time` hover/selection color interpolation on `pill_button`, `nav_tab`, and drawn header icon buttons.
  - Fast-attack, silky-decay audio peak meters.
- `main.rs` requests immediate per-frame repaints ONLY while animations or drags are active (zero wasted CPU when idle; `1000 ms` in `Game Mode`).
