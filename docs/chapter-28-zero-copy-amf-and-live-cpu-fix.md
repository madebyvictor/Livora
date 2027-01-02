# Chapter 28 — `v0.2.2`: Zero-Copy AMD `vsrc_amf` Capture, Removing Muxer Stalls & Preview CPU Fix

## Root Causes Proven by Live Benchmarks on Hybrid Optimus Laptop (AMD Radeon 740M + RTX 4050)

1. **`ddagrab` + `hwdownload` + CPU `bicubic`/`pad` + `-max_interleave_delta 0` caused `83.3%` FFmpeg CPU, `481 MB` RAM, and `6.22 Mbps` effective throughput**
   - On hybrid laptops where the internal display is wired to the AMD Radeon 740M iGPU while PUBG runs on the RTX 4050 dGPU, `ddagrab` + `hwdownload` pays cross-adapter PCIe readback every frame, and `v0.2.1`'s `-max_interleave_delta 0` forced FFmpeg's muxer to buffer heavily whenever frame gaps occurred.
2. **`livora-desktop` burned `47.9%–60.9%` CPU on Dashboard Preview even during DXGI or Idle**
   - `eco_while_live` only engaged for `RawVideoSender` (`Window` mode), so during `DXGI ddagrab` the preview thread still executed `1920x1080` `BitBlt` + `GetDIBits` at 15 fps (`124 MB/s`).
3. **False `audio (0 kbps)` YouTube Suggestion & Silent AAC Analysis**
   - Verified directly with FFmpeg: feeding pure digital silence (`anullsrc`) into native `aac -b:a 192k` compresses to `9.4 kbps` (`Qavg: 120.000`), which YouTube reports as `audio stream's current bitrate (0)`. Active 440 Hz sine encodes at `186.4 kbps` (`Qavg: 0.080`).
4. **Spurious `[FAIL] Audio/Video pipe closed: os error 10054` on normal Stop**
   - `PcStreamEngine::stop()` closed FFmpeg before setting sender `stop_flag`s.

## Measured Live Improvement

| Pipeline | FFmpeg CPU | UI CPU | Combined RAM | 1080p60 CBR Throughput |
|---|---:|---:|---:|---|
| `PrintWindow` BGRA + `h264_nvenc` P7 CQP | `129.2%` | `121.4%` | `685 MB` | `2.6 Mbps` (YouTube Poor) |
| `ddagrab` `hwdownload` + `bicubic`/`pad` + `h264_nvenc` P6 | `83.3%` | `47.9%` | `575 MB` | `6.22 Mbps` (YouTube Poor) |
| **`vsrc_amf` -> `h264_amf` (`ultralowlatency`, `filler_data=1`, `cfr`)** | **`7.8%`** | **~3%** | **`88.6 MB`** | **`8.64 Mbps` (`240/240`, `drop=0`)** |

## Changes

- [`encoder.rs`](../livora-pc/crates/livora-capture/src/encoder.rs): Probed `vsrc_amf`; added native zero-copy `vsrc_amf=monitor_index=..:framerate=..:capture_mode=keep_framerate` + `-fps_mode cfr` path for `*_amf` encoders; enabled `-filler_data 1` on AMF CBR; skipped redundant `scale`/`pad` on matching-resolution `ddagrab`; removed `-max_interleave_delta 0`.
- [`engine.rs`](../livora-pc/crates/livora-capture/src/engine.rs): Set sender `stop_flag` before sending `q\n` to eliminate false shutdown `os error 10054` errors.
- [`studio_ui.rs`](../livora-pc/apps/livora-desktop/src/studio_ui.rs): Throttled preview to `5 fps / 640px` while live (and `15 fps / 1280px` idle cap); added **`YouTube 1080p60 Zero-Copy (AMD)`** one-click preset; updated `YouTube` & `Kick/Twitch` presets to `P4 / Ultra-Low / 0 B-frames`; added 5-second `[HB]` telemetry heartbeat logging (`fps`, `cap`, `spd`, `br`, `drop`, `dup`, `a_drop`, `a_q`, `d_pk`, `m_pk`, `d_und`, `d_ovr`).
- [`livora-engine/src/main.rs`](../livora-pc/apps/livora-engine/src/main.rs) & [`lib.rs`](../livora-pc/crates/livora-capture/src/lib.rs): Wired `use_vsrc_amf` and added `builds_zero_copy_vsrc_amf_cbr_args` unit test.
