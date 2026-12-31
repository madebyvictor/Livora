# Chapter 06 -- Livora 2.0 M2, M3 & M4: Camera2 Facecam, Spout2 Bridge, 0% CPU Record/Replay, Multistream & Win11 Virtual Camera

**Milestones:** Livora 2.0 M2, M3, M4
**Scope:** Windows + Android only (zero capture card)

---

## M2 -- Camera2 Facecam, PC Controls, Spout2 Bridge & Peak Meters

### Android (`dev.livora`)
- **`CameraCaptureManager.kt`**: Real Camera2 capture directly into the existing OpenGL ES compositor `Surface` (zero CPU frame copies). Probes real hardware capabilities (`hasFront`, `hasBack`, `minZoom`, `maxZoom`, `evMin`, `evMax`, `hasTorch`) and reports them in `SESSION_HELLO.camera_capabilities`.
- **`CaptureMode` (`SCREEN` / `CAMERA`)**: Toggleable in `StreamConfigScreen.kt` (skips `MediaProjection` dialog in facecam mode) and dynamically switchable from PC over `LVR1` `CONTROL` packets.
- **Live PC Control Handlers in `TcpLanMuxer.kt` & `StreamSession.kt`**: `set_camera_facing`, `set_camera_zoom`, `set_exposure_comp`, `set_torch`, `trigger_autofocus`, and `set_capture_mode`.

### Windows (`repo/livora-pc/`)
- **`livora-audio` Peak Meters**: Lock-free post-gain/post-mute peak level tracking (`peak_level`, `peak_dbfs`) with smooth decay for both Game and Mic tracks, rendered as live meters in `livora-desktop`.
- **`crates/livora-spout`**: Implements the documented Spout2 v2 Win32 shared-memory registry (`SpoutSenderNames`, named mutex, 280-byte `SharedTextureInfo` ABI, and `Livora 2.0_BGRA` shared buffer with integer BT.709 NV12->BGRA conversion). Ready to accept native DXGI shared handles (`publish_shared_handle`) with zero CPU copy once built with an MSVC D3D11 zero-copy decoder.

---

## M3 -- 0% CPU MP4 Recording, 60s Instant Replay & Multistream Fan-Out

### `crates/livora-record`
- **`EncodedReplayBuffer`**: Keyframe-aligned ring buffer storing raw encoded H.264/HEVC packets (default 60s window / 256 MiB ceiling). Trims cleanly to the earliest IDR keyframe before remuxing via `ffmpeg -c:v copy -movflags +faststart`.
- **`Mp4Recorder`**: Live 0% video re-encode MP4 writer saving to `%USERPROFILE%\Videos\Livora\`.
- **`MultistreamEngine`**: Concurrent `-c:v copy` fan-out to multiple RTMP/RTMPS/SRT targets (stream keys masked in UI and never logged).
- **Global Hotkey (`livora-desktop`)**: Win32 `RegisterHotKey` (`Ctrl+Shift+F9`) triggers instant 60s replay clip export even when a full-screen game is focused.

---

## M4 -- Windows 11 Media Foundation Virtual Camera Bridge

- **`crates/livora-vcam`**: Publishes live NV12 frames into the named shared memory segment `LivoraVirtualCamFrame`, probes the real OS build number via `RtlGetVersion` (`>= 22000`), and verifies real COM CLSID registration state in `HKCU`/`HKLM\Software\Classes\CLSID\{8F42B910-7C4E-4A12-9B31-5D1A8E2C60F4}`.
- **`native/vcam-source/`**: Companion C++17 CMake skeleton (`LivoraVirtualCam.dll`, `.def`, `register.ps1`, `unregister.ps1`) reading `LivoraVirtualCamFrame` for `MFCreateVirtualCamera` once compiled with MSVC Build Tools + CMake and registered as Administrator.
