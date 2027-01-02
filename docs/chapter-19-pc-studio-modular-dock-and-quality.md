# Chapter 19 — PC Studio Phase 4: Unified Modular Dock, Multi-Monitor OS Windows & Real Quality Fix

This chapter documents the two major upgrades made after real-hardware testing on an **NVIDIA GeForce RTX 4050 Laptop GPU + AMD Radeon 740M (1920x1080 @ 144 Hz)** running **FFmpeg 9.1**.

## 1. Root Causes of Poor Quality (Fixed & Benchmarked)
1. **Preview was stuck at 640px GDI thumbnails @ ~11.7 fps:**
   - `studio_ui.rs` hardcoded `max_width = 640`, and `main.rs` throttled repaints to `85 ms` (`~11.7 fps`) regardless of `preview_fps`.
   - Fixed by adding selectable **Preview Resolution** (`640p Eco`, `720p HD`, `1080p Sharp`, **`Native 1:1`** — default `1920`), matching the repaint loop to `1000 / preview_fps` (down to **`16 ms`** for 60 fps), and switching `capture_region_thumbnail()` in `win32_sys.rs` to lossless **`BitBlt`** whenever destination equals source size (zero scaling blur).
2. **Color matrix shift & `ddagrab` DTS/pixel-format overhead (`encoder.rs`):**
   - `gdigrab` and `ddagrab` deliver sRGB BGR/BGRA; previously FFmpeg converted with its default BT.601 matrix while headers were tagged BT.709.
   - Added explicit `scale=...:out_color_matrix=bt709:out_range=tv` (or `smpte170m` / `pc` matching config) on both capture paths, including Native resolution (`scale=iw:ih`).
   - Added `,fps={fps}` after `hwdownload,format=bgra` in `ddagrab`, eliminating `non monotonically increasing dts` warnings (verified `120 / 120` exact frames in 2.00s @ 60 fps and 1.00s @ 120 fps on RTX 4050).
   - Kept hardware `nv12` output format for `ddagrab` + NVENC/AMF/QSV instead of forcing an extra CPU `yuv420p` pass, and added `-b:v 0` for clean NVENC `constqp` CPB metadata.
   - Changed fresh-config default `prefer_dxgi` to `true` (`ddagrab` tested at **60–120 fps** vs `gdigrab` at **38 fps** on the same laptop).
3. **In-app 3-second Quality Test:**
   - Added **Record 3s Quality Test** in `Settings -> Encoder`, `Settings -> Recording`, `Quality Presets`, and `Tools` so users can immediately inspect a real hardware-encoded MKV/MP4 clip (verified `h264_nvenc`, `hevc_nvenc`, and `av1_nvenc` `p7 + hq + multipass fullres + spatial-aq + temporal-aq + lookahead 24 + constqp -qp 16` all succeed on RTX 4050).

## 2. Unified 10-Panel Modular Workspace & True OS Windows
- Every panel and dialog (`Preview`, `Sources`, `Audio`, `Stream`, `Settings`, `Presets`, `Scenes`, `Console`, `Stats`, `About`) now shares a single `PanelId` & `PanelPlacement` system persisted in `studio_config.json`:
  - **`Center`** — Tabbed inside the main canvas alongside `Preview`.
  - **`Left` / `Right` / `Bottom`** — Docked into resizable edge zones with draggable outer splitters **and** draggable per-panel weight splitters between every adjacent pair.
  - **`Float`** — Draggable, resizable in-app window.
  - **`OsWindow`** — **True standalone OS window** (`ctx.show_viewport_immediate`) that can be dragged anywhere on the desktop or onto a second monitor, with 1-click dock buttons back to `Center`, `Left`, `Right`, `Bottom`, or `Float`.
- **Drag-and-Drop Zone Docking:** Drag any docked panel's header label over the `LEFT`, `RIGHT`, `BOTTOM`, or `CENTER TAB` drop overlays to rearrange immediately.
- **Workspace Layout Presets & Custom Save:** Added `Default Studio`, `OBS Sidebars`, `Pro Tuning Desk`, `Multi-Monitor (OS Pop Out)`, `Compact Bar`, plus **`Save Custom Layout` / `Load Custom Layout`**, **`Pop All to OS Windows`**, and **`Dock All Back`**.
- **Backwards-Compatible Config:** Existing DPAPI-encrypted stream keys remain intact via `#[serde(default)]` defaults.

## 3. Unit Tests
Added `builds_ddagrab_nv12_with_monotonic_fps` in `livora-capture/src/lib.rs`, alongside checks for explicit `out_color_matrix=bt709` conversion.
