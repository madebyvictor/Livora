# Chapter 30 — `v0.2.4`: Android Happy-Eyeballs RTMP/RTMPS Relay & Embedded Windows Icon

## Summary

`v0.2.4` resolves a critical Android direct-streaming failure against YouTube and Kick on dual-stack Wi-Fi networks with broken IPv6 routing, surfaces exact RTMP connection failure messages on the `Session Ended` screen, and ships the embedded Windows "The Bridge" executable icon (`livora.ico` compiled into `livora-desktop.exe` via `build.rs` + MSVC `rc.exe`).

## Root Cause (Live Device Logcat Verification)

Captured PID logcat from the connected Motorola Edge 40 Neo (`dev.livora.debug`, `0.2.0-debug`) during a live YouTube stream attempt (`rtmps://a.rtmps.youtube.com:443/live2/[REDACTED]`):

- `19:30:32.916`: `RtmpClient` emitted `onConnectionStarted` for YouTube RTMPS.
- `19:30:47.205`: `StreamSessionStateMachine` fired its 15-second connecting watchdog (`Connecting -> Ended`) and tore down capture and encoders with zero RTMP handshake progress.
- `19:31:12.965` (**40.05 seconds** after start): `Handshake: writing C0` finally ran, completing `connect`, `createStream`, and `NetStream.Publish.Start` in `0.98s`, before immediately aborting with `JobCancellationException` because teardown had already run.

Network checks on the device confirmed why:

- `a.rtmps.youtube.com` returns 4 IPv6 `AAAA` records and 16 IPv4 `A` records (Kick's `global-contribute.live-video.net` returns 8 IPv6 `AAAA` records and 8 IPv4 `A` records).
- IPv4 ping and TCP port 443 (`nc -4`) succeeded in ~50 ms with 0% packet loss.
- IPv6 ping returned `Destination unreachable: Address unreachable` (100% packet loss) and `nc -6` timed out.
- RootEncoder `2.4.8`'s `TcpSocket.connect()` calls `TLSSocketFactory.createSocket(host, port)` directly with no connect timeout and no IPv6-to-IPv4 fallback, stalling ~40 s while still requiring TLS SNI (`CN=invalid2.invalid, OU=No SNI provided` when connecting by raw IPv4 without SNI).
- RootEncoder `2.8.2` adds multi-address fallback, but requires AGP `9.3.2` and Kotlin `2.4.10`, which would force an unrelated toolchain upgrade.

## Changes in `v0.2.4`

### 1. Loopback Happy-Eyeballs TCP/TLS Relay (`RtmpTlsRelay.kt`)
- Added `app/src/main/java/dev/livora/core/pipeline/impl/RtmpTlsRelay.kt` and `ParsedRtmpEndpoint`:
  - Resolves all `A`/`AAAA` addresses for the ingest host and interleaves IPv6 and IPv4 candidates (up to 8).
  - Races candidates using Happy-Eyeballs staggering (`150 ms` dual-stack stagger, `250 ms` subsequent, `3 s` per attempt, `8 s` total cap). Healthy IPv6 still wins in ~50 ms; broken IPv6 falls over to IPv4 in ~200 ms instead of 40 s.
  - Wraps winning `rtmps://` sockets in `SSLSocket` with explicit `SNIHostName(host)` and `endpointIdentificationAlgorithm = "HTTPS"`, `TCP_NODELAY = true`, `256 KiB` send buffer, and `soTimeout = 0` post-handshake.
  - Binds a loopback-only single-accept `ServerSocket` (`127.0.0.1:0`), closes the listener after accepting `RtmpClient`, rewrites the `tcUrl` origin prefix inside the initial chunked AMF0 `connect` packet back to the real host/port/scheme, then switches to raw buffered streaming copy.
  - Closes all in-flight, local, and upstream sockets immediately on `disconnect()` so blocked connects cancel cleanly.

### 2. Stream Muxer & Error Reporting
- Wired `RtmpTlsRelay` into `RtmpStreamMuxer.kt` for both `rtmps://` and `rtmp://`, keeping all logged URLs redacted and preserving `connectGeneration` cancellation guards.
- Propagated connection exception messages into `StreamSession._lastError` inside `StreamSession.connectTransport()`.
- Passed `lastError` from `MainActivity` to `StreamingScreen.EndedPanel` so real failure reasons appear instead of the generic timeout message.

### 3. Embedded Windows Icon (Included from `252dbc8`)
- `livora-pc/apps/livora-desktop/assets/livora.ico` (7-frame PNG-in-ICO, `16..256` px), `livora.rc`, and zero-dependency `build.rs` invoking MSVC `rc.exe` permanently embed "The Bridge" icon inside `livora-desktop.exe` for Windows Start Menu, taskbar, and Alt+Tab.

## `v0.2.5` Hotfix: Explicit IPv4 Loopback Bind

On the first live device test of `v0.2.4-debug`, the Happy-Eyeballs relay connected upstream to YouTube over IPv4 (`192.178.173.134:443`) in **295 ms** (down from 40.05 s), but `RtmpClient` immediately got `ECONNREFUSED` on `127.0.0.1:<port>`.

- **Root cause:** On Android `libcore`, `InetAddress.getLoopbackAddress()` returns IPv6 `::1`, so `ServerSocket(0, 1, InetAddress.getLoopbackAddress())` listened on `[::1]:<port>` while `RtmpClient` dialed IPv4 `127.0.0.1:<port>`.
- **Fix:** Bind explicitly to `InetAddress.getByAddress(byteArrayOf(127, 0, 0, 1))` with backlog `4`, and log local accept and `tcUrl` origin rewrite for traceability.

## Verification Plan

- Confirm GitHub Actions `build-android` and `build-windows` (tests + release EXEs) pass on tag `v0.2.5`.
- Sync `livora-desktop.exe`, `livora-engine.exe`, `Livora.apk`, `Livora-2.0-Windows-Bundle.zip`, and updated `version.json` to `livora.atlasresearchlabs.online` and local `Livora-2.0/`.
- Upgrade the connected Android device and confirm `RTMP upstream connected via IPv4`, `Local RTMP relay accepted client`, `Rewrote RTMP connect tcUrl origin`, and live `NetStream.Publish.Start` on YouTube.
