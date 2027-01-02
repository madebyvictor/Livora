# Livora 2.0 — User Manual

Free, ad-free, watermark-free **Android + Windows** USB/LAN capture card and streaming platform. Zero capture card hardware required.

---

## 1. Compatibility Matrix (Honest Current Status)

| Feature | Status | Notes |
|---|---|---|
| **Livora PC Studio (AAA / Multiplayer PC Streaming)** | **Implemented (Sprint 3 + Stream Health)** | Direct Windows PC capture & streaming with no OBS needed: **`Entire Screen`** (zero-copy GPU **`DXGI ddagrab`**, 60–240 fps) or isolated **`Single Window`** (**`PrintWindow` live-switch pipe** — zero black title bars, OLED fallback slate when closed, 0 ms live source switching), unified **11-panel** hold-and-drag workspace including dedicated **`Stream Health`** telemetry and filtered timestamped **`Console Log`** (rotating `%APPDATA%\Livora\pc_studio.log`), sharp **1080p / Native 1:1** preview, probed **H.264 / HEVC / AV1**, **CBR / VBR / CQP**, **P1–P7**, WASAPI Loopback + Mic mixer with Noise Gate / 80 Hz HPF / 7.1 downmix, DPAPI-encrypted keys, optional **Text/PNG Overlays**, **Dual-Canvas 9:16**, **60s Replay** (`Ctrl+Shift+F10`), and Low-RAM Game Mode (`F9`). Requires `ffmpeg`. |
| **USB Plug-and-Play Capture Card (`livora-desktop`)** | Ready (needs tools/compile) | Auto-detects phone, installs bundled APK if present, runs `adb reverse`, auto-launches app, clean full-bleed preview |
| **Game + Mic Separate Audio (PC)** | Ready (Android 10+ for Game audio) | Independent WASAPI volume sliders, mute toggles, and real peak meters on PC |
| **OBS Studio (Window / Game Capture)** | **Works today** | Use clean full-bleed Capture Card view (`Tab` hides panel, `H` hides HUD) |
| **OBS Studio (`obs-spout2-plugin`)** | Partial | Spout2 v2 registry + BGRA SHM implemented; native D3D11 DXGI GPU shared handle pending Phase 4 |
| **YouTube Live via OBS** | **Works today** | Best setup for alerts, overlays, mic processing, and full Game+Mic audio |
| **YouTube / Kick / Twitch direct from Android** | **Verified live (YouTube)** | Platform picker with real icons, encrypted per-platform keys, rebased zero-based A/V PTS, fixed 16:9 canvas, H.264 CBR + 48 kHz stereo AAC-LC + 2s keyframes |
| **Floating Gaming Overlay (All 3 Phases)** | **Implemented** | Round movable Livora button, tap-outside dismiss, `Mic`/`Game Audio`/`Clip`/`Pause` (OLED slate)/`Stats`, touch-passthrough **YouTube/Kick/Twitch Live Chat**, live gain & bitrate `More` drawer, saved Profiles, Share-to-Livora, Quick Settings tile |
| **YouTube / Twitch / SRT Multistream from PC** | **Implemented (video copy + AAC audio)** | `-c:v copy` (0% video re-encode) + mixed Game/Mic 192 kbps AAC-LC software audio via loopback TCP (`ffmpeg` required; stream key passed via child process argv) |
| **PC MP4 Recording & 60s Instant Replay** | **Implemented (video copy + AAC audio)** | Requires `ffmpeg`; saves to `%USERPROFILE%\Videos\Livora\` with live Game/Mic gain & mute applied |
| **Android Local MP4 Recording & Clips** | **Works today** | Includes mixed AAC-LC audio track for full recordings (instant clips are video-only) |
| **Windows 11 Virtual Camera (Zoom / Discord / Teams)** | Stub only | SHM bridge exists, but C++17 COM factory & registration (`native/vcam-source/`) return `E_NOTIMPL` until implemented |
| **YouTube OAuth / Stream Key Auto-Fetch** | Not built yet | Use manual stream key from YouTube Studio |

---

## 2. Which Cable Should You Use?

- **Best choice: USB-C to USB-C data cable** (if your PC has a real USB-C port). Better charging while gaming, tight reversible fit, rarely charge-only.
- **Also great: USB-A ("big USB") to USB-C data cable** plugged directly into a **rear motherboard USB 3.x port** (avoid unpowered front-panel hubs).
- **Important:** Do **not** use a charge-only cable. Even USB 2.0 data (480 Mbps) has more than enough bandwidth for Livora (~15–50 Mbps). Latency comes from encode/decode and display refresh, not USB 2.0 vs 3.x.

---

## 3. One-Time Setup

### A. On Your Android Phone (one time per phone)
1. Open **Settings -> About phone**.
2. Tap **Build number** 7 times until Developer Options is enabled.
3. Open **Settings -> System -> Developer options** (location varies slightly by brand).
4. Turn ON **USB debugging**.
5. *(Recommended for gaming)* Turn ON **Stay awake** or disable aggressive battery optimization for **Livora**.
6. First time you plug into your PC, tap **Always allow from this computer -> Allow / OK** on the USB debugging popup.

> **Android OS security note:** Android requires **one tap on "Start now"** on the *"Start recording or casting?"* screen-capture prompt whenever a new capture session starts.

### B. On Your Windows PC (developer/pre-release build setup)
Until a packaged installer ships, install these once:

```powershell
# C++/MSVC linker (needed to build livora-pc + future zero-copy D3D11 decoder)
winget install Microsoft.VisualStudio.2022.BuildTools --override "--wait --quiet --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"

# USB tunnel, current decoder, and Android build JDK
winget install Google.PlatformTools
winget install Gyan.FFmpeg
winget install Microsoft.OpenJDK.17
```

You also need **Android SDK 35** (update `repo/local.properties` to point `sdk.dir=` at your SDK path).

**Portable plug-and-play folder layout (optional):**
Place these next to `livora-desktop.exe` so Livora finds them automatically without needing global `PATH`:
- `adb.exe` (and its companion DLLs from `platform-tools`)
- `Livora.apk` (so Livora auto-installs onto any newly plugged-in phone)

---

## 4. Daily Workflow — USB Plug-and-Play Capture Card

1. Launch **Livora 2.0 Receiver** on Windows:
   ```powershell
   cargo run --manifest-path livora-pc/Cargo.toml -p livora-desktop
   ```
   It opens straight into clean **Capture Card Mode** showing: *"Connect your phone"*.
2. Plug your phone in with a USB data cable.
3. Livora automatically:
   - Detects the phone (`adb devices`)
   - Installs `Livora.apk` if missing and bundled beside the exe
   - Creates the low-latency tunnel (`adb reverse tcp:19870 tcp:19870`)
   - Launches Livora on your phone in **USB Capture Card** mode at the highest sustained quality preset (up to **1080p60 @ 45 Mbps**, VBR, 0 B-frames)
4. Tap **Start now** on your phone when Android asks to start casting.
5. Your phone screen + separate **Game** and **Mic** audio appear on your PC immediately.
6. Unplugging returns PC cleanly to *"Connect your phone"*. Replugging reconnects automatically.

---

## 5. Wireless Mode (Wi-Fi 5/6 LAN)

Use this when you don't want a cable (expect ~25–45 ms latency vs ~15–25 ms over USB):

1. Put both PC and Android phone on the **same 5 GHz / Wi-Fi 6 router**.
2. On Windows Livora, press **`Tab`** to open **Controls** -> expand **Local LAN IPs** -> copy your PC's IPv4 address (e.g. `192.168.1.42:19870`).
3. On Android Livora, choose **PC LAN**, enter your PC's IP and port (`19870`), select quality preset, and tap **Go Live**.

---

## 6. Controls & Keyboard Shortcuts (Windows Receiver)

| Control / Key | Action |
|---|---|
| **`F8`** | PC Studio: start / stop local recording (record-only) |
| **`Ctrl + Shift + F10`** | PC Studio: save **60s Instant Replay** MKV clip (while Livora is focused and Replay buffer is enabled) |
| **`F9`** | PC Studio: toggle **Low-RAM Game Mode** (pauses preview & docks, drops UI refresh to 1 Hz) |
| **`Tab`** | Phone Capture: show / hide the full Menu side panel |
| **`H`** | Show / hide the live Latency / FPS / Bitrate / Audio Stats overlay |
| **`F11`** | Toggle Fullscreen capture card view |
| **`R`** | Rotate video 90° clockwise (0° / 90° / 180° / 270°) |
| **`F1`** | Show / hide the built-in offline User Guide |
| **`Ctrl + Shift + F9`** | Global hotkey — save last **60s Instant Replay** MP4 clip (works while a game is focused) |
| **Top-right quick bar** | One-click `Menu`, `Stats`, `Rotate`, `Full`, `Game` mute, `Mic` mute, `Guide` |
| **Audio Mixer (in panel)** | Independent `Game` and `Mic` gain sliders (`0x`–`2x`), mute toggles, and real peak meters |
| **Camera2 Controls (in panel)** | Switch `Screen` / `Camera` mode, Flip Front/Back, Zoom, EV exposure, Torch, Autofocus |
| **Request IDR Keyframe** | Force an immediate clean keyframe if you ever notice visual corruption |

---

## 7. Using Livora with OBS Studio

### Recommended Method Today (Clean Capture Card via Window / Game Capture)
1. Start streaming your phone to **Livora 2.0 Receiver** on Windows.
2. Press **`Tab`** to hide the side panel and **`H`** to hide the HUD so only clean phone video is visible.
3. In **OBS Studio**:
   - Add **Sources -> + -> Window Capture** (or **Game Capture** -> Mode: *Capture specific window*).
   - Select **`Livora`**.
   - *(Optional, Windows 10/11)* In Window Capture, set **Capture Method** to *Windows 10 (1903 and up)* for crisp capture even behind other windows.
   - *(Optional)* Add **Application Audio Capture (BETA)** targeting `Livora` so phone audio gets its own OBS mixer fader (use the Game/Mic sliders in Livora to balance them).
4. Arrange your phone feed inside your horizontal (16:9) or vertical (9:16) OBS canvas and click **Start Streaming** to YouTube / Twitch / Kick.

### About Spout2 (`obs-spout2-plugin`)
- Enabling **Publish 'Livora 2.0'** in Controls registers the Spout2 v2 shared-memory sender name and publishes BGRA frames.
- **Current limitation:** It does not yet publish a native D3D11 DXGI shared GPU texture handle, so `obs-spout2-plugin` will not show the live texture until Phase 4 upgrades the decoder to native in-process D3D11 zero-copy. Use **Window / Game Capture** above until then.

---

## 8. Direct Live Streaming (YouTube, Kick, Twitch & Custom RTMP)

You can stream directly from your Android phone to **YouTube**, **Kick**, **Twitch**, or any **Custom RTMP/RTMPS** server with **no PC needed** — or send your phone screen to your PC first and go live through OBS Studio.

### Method A — Direct from Phone (`Setup -> Link -> RTMP`) *(No PC Required)*

1. On your phone, open **Livora -> Setup**.
2. Under **Link**, tap **RTMP**.
3. Under **Platform**, pick **YouTube**, **Kick**, **Twitch**, or **Custom**.
4. Enter your server URL and stream key using the **Paste** buttons (each platform saves its own key separately using Android Keystore encryption, and stream keys are never logged):

| Platform | Server URL | Where to Copy Stream Key | Codec & Bitrate Limit |
|---|---|---|---|
| **YouTube Live** | Pre-filled: `rtmps://a.rtmps.youtube.com:443/live2` (backup: `rtmps://b.rtmps.youtube.com:443/live2?backup=1`) | **YouTube Studio -> Go Live -> Stream** | H.264 CBR, **4–9 Mbps** recommended for 1080p60 (max 51 Mbps) |
| **Kick** | **Account-specific** — copy your own `rtmps://...` URL | **Kick.com -> Creator Dashboard -> Settings -> Stream** (copy both **Stream URL** and **Stream Key**) | H.264 CBR, **up to 8 Mbps** max, 1080p60 max, 2s keyframes |
| **Twitch** | Pre-filled: `rtmps://ingest.global-contribute.live-video.net/app` (legacy: `rtmp://live.twitch.tv/app`) | **Twitch Creator Dashboard -> Settings -> Stream -> Primary Stream Key** | H.264 CBR, **up to 8 Mbps** max, 1080p60 max, 2s keyframes |
| **Custom RTMP** | Any `rtmp://` or `rtmps://` ingest URL | Your streaming host / server dashboard | H.264 CBR, 1–50 Mbps, 2s keyframes |

5. Choose **Screen** (game/app capture) or **Camera** (facecam), pick resolution (**720p / 1080p**) and frame rate (**30 / 60**), and set **Bitrate (CBR)**.
6. Toggle **Game Audio** and **Microphone** as desired (mixed into crisp 48 kHz stereo AAC-LC).
7. Tap **Go Live on YouTube / Kick / Twitch**. When Android prompts for screen capture, pick **Share a single app** (for privacy) or **Entire screen** and tap **Start now**.
8. Use the **notification shade** mid-game to monitor uptime/bitrate, save a **Clip**, toggle **Mute Mic**, or **Stop**.

> **Safety reminder:** Never share your Stream Key or show it on stream. Livora masks it by default, encrypts it with Android Keystore, and redacts it from all logs.

### Method B — Phone -> PC Livora -> OBS -> YouTube / Kick / Twitch *(Best for Overlays)*
- Best visual quality (up to **100 Mbps** into PC over USB, OBS encodes cleanly for your platform), full independent **Game + Mic** faders, alerts, overlays, chat, and webcam scenes.

### Method C — PC Multistream Fan-Out (`Multistream` in Menu)
- Sends incoming H.264/HEVC straight to multiple RTMP/RTMPS/SRT URLs (e.g. YouTube + Kick + Twitch simultaneously) with **0% video re-encoding** (`-c:v copy`) plus mixed **Game + Mic 192 kbps AAC-LC software audio** (respecting your live PC volume sliders and mute buttons). Requires `ffmpeg` on `PATH`.
- Note: Falls back cleanly to video-only if neither Game nor Mic audio is enabled on the phone. Stream keys are passed to the local `ffmpeg` child process via command-line arguments.

---

## 8.5 Floating Gaming Overlay, Live Chat & Instant Setup (Android)

Keep total control during BGMI, Free Fire, CODM, or any mobile game without leaving the match:

1. In **Setup**, turn ON **Floating Overlay** and tap **Allow Display Over Other Apps** (one-time Android permission).
2. *(Optional Live Chat)* Under **Live Chat Overlay**, choose **YouTube**, **Kick**, or **Twitch**:
   - **YouTube:** Paste your live video URL or 11-character Video ID — or tap **Share -> Livora** directly from YouTube / Chrome.
   - **Kick / Twitch:** Enter your username once (saved automatically).
   - Set **Chat Opacity** (`25% – 95%`) and **Chat Text Size** (`S / M / L`).
3. *(Optional Instant Setup)* Save your favorite configuration under **Profiles** at the top of Setup for 1-tap loading, and add the **Livora** Quick Settings tile in Android's pull-down shade.
4. When Android asks what to share, choose **Share a single app** -> pick your game so Livora's floating button, controls, chat, and stats stay **completely invisible to viewers**.
5. Drag the small round **Livora** button anywhere on screen (exact positions are saved **separately for portrait and landscape**).
6. Tap the button to open the 3×3 control panel (**tap anywhere outside to close it**):
   - **Mic / Mic off**: Zero-latency microphone silence.
   - **Game Audio / Audio off**: Mutes game audio sent to viewers/PC (**you still hear the game in your own headphones**).
   - **Clip**: Saves up to the last **15 seconds / 16 MB** (video-only) highlight clip in the background.
   - **Pause / Resume**: Displays a clean **`STREAM PAUSED / BE RIGHT BACK`** OLED slate and mutes both audio tracks while you type passwords, read OTPs, or answer a call.
   - **Stats / Stats on**: Toggles a **touch-passthrough** telemetry strip (`time · Mbps · FPS · battery °C`).
   - **Chat / Chat on**: Opens your floating translucent YouTube, Kick, or Twitch live chat.
   - **Chat Lock / Chat Move**: When **Locked**, 100% of game touches pass right through the chat box; switch to **Move** to drag the header or resize the bottom-right corner.
   - **More / Less**: Expands live **Mic Gain** (`50%–200%`), **Game Gain** (`50%–150%`), **Emergency Bitrate** (`3M/6M/8M` or `15M/30M/45M` USB), and **Chat Opacity** (`35%/60%/85%`).
   - **Stop -> Confirm**: 2-tap safety confirm (auto-resets after 3 seconds).

---

## 9. Recording & Instant Clips

- **Windows PC (`Record & Replay` in panel):**
  - **Record MP4 (0% CPU)**: Remuxes raw video stream (`-c:v copy`) + mixed Game/Mic 192 kbps AAC-LC audio directly to `%USERPROFILE%\Videos\Livora\`.
  - **Save 60s Clip (`Ctrl+Shift+F9`)**: Exports up to the last 60 seconds aligned to a clean keyframe with synchronized mixed Game/Mic audio (falls back to video-only if no audio arrived).
- **Android Phone:**
  - Toggle **Local Recording** on the config screen, or tap **`Clip`** while live to save clips to app-private recordings storage (**full recordings include mixed AAC audio**; instant clips are **up to 15s / 16 MB, video-only**).

---

## 10. Troubleshooting

| Symptom | Cause | Fix |
|---|---|---|
| **PC says `adb.exe not found`** | `platform-tools` not installed or not beside exe | Run `winget install Google.PlatformTools` or place `adb.exe` next to `livora-desktop.exe` |
| **PC says `Connect your phone` while plugged in** | Charge-only cable, bad hub, or USB debugging OFF | Try a different data cable, plug into a rear motherboard port, verify **USB debugging** is ON |
| **PC says `Tap 'Allow USB debugging'`** | First-time phone authorization prompt | Unlock your phone and tap **Always allow -> OK** |
| **PC says `ffmpeg not found on PATH`** | Decoder binary missing | Run `winget install Gyan.FFmpeg` and restart Livora |
| **No Game audio (Mic works)** | Phone below Android 10, or game blocks capture | `AudioPlaybackCapture` requires **Android 10+ (API 29+)**; some apps opt out via manifest |
| **No Mic audio** | Permission denied or muted | Grant Microphone permission in Android app settings; check PC quick bar `Mic` isn't muted |
| **Bluetooth headphones sound muffled / like a phone call (no stereo)** | Windows switched headset into Hands-Free (HFP/SCO) mic profile | Open **Windows Sound Settings**: set **Output** to `Headphones (Stereo)` and **Input** to your laptop `Microphone Array` (not the Bluetooth headset mic). Optionally disable the Bluetooth Headset Hands-Free mic in `mmsys.cpl -> Recording`. |
| **Black preview on PC** | Capture stopped or IDR missed | Tap **Request IDR Keyframe** in Controls, or ensure `ffmpeg` is installed |
| **Colors look washed out / crushed** | Old build mismatch | Confirm Android & PC are both updated to Livora 2.0 (Chapter 15 hardening + dynamic BT.709/601/2020 shader) |
| **Frame drops / stutter** | Phone overheating or USB hub | Plug straight into rear USB port; drop preset from `1080p60 Max (45 Mbps)` to `1080p60 High (30 Mbps)` or `720p60` |
| **Battery drains while gaming** | Low-power USB-A port | Use a **USB-C to USB-C** port for higher charging current |
| **Rust build fails: `link.exe not found`** | Missing MSVC Build Tools | Install `Microsoft.VisualStudio.2022.BuildTools` with the C++ workload (`VCTools`) |
