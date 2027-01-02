# Chapter 24 — `v0.1.0` Release Line, In-App Updaters & Optional Support

## Summary

Resets Livora cleanly onto a unified **`v0.1.0`** version line across Android (`app/build.gradle.kts`), Windows (`livora-pc/Cargo.toml`), and the web manifest (`livora.atlasresearchlabs.online/api/version.json`), ships non-blocking in-app update checks on both platforms, updates troubleshooting documentation for Bluetooth Hands-Free stereo loss, and adds subtle optional support links (`UPI`, `Ko-fi`, `GitHub Sponsors`) with zero ads, paywalls, or nagging popups.

## Changes

- **Unified Version (`0.1.0`)**
  - `livora-pc/Cargo.toml`: `[workspace.package]` bumped from `2.0.0-alpha.1` to `0.1.0` so `livora-desktop` reports `0.1.0` matching `app/build.gradle.kts` (`versionName = "0.1.0"`, `versionCode = 1`).
  - `livora-pc/apps/livora-desktop/src/studio_ui.rs`: updated `About` heading from `LIVORA 2.0` to `LIVORA` with live `Version: {CURRENT_WINDOWS_VERSION} (build {CURRENT_WINDOWS_BUILD})`.
- **In-App Update Checkers**
  - Android: `app/src/main/java/dev/livora/core/update/UpdateChecker.kt` fetches `https://livora.atlasresearchlabs.online/api/version.json` on `Dispatchers.IO` and surfaces `App Version` / `Update <version>` inside `HomeScreen.kt` when remote `versionCode` is strictly newer.
  - Windows: `livora-pc/crates/livora-capture/src/updater.rs` calls built-in `curl.exe` (`CREATE_NO_WINDOW`) off the UI thread, checks `windows.build`, adds `Check for Updates` inside `About`, and displays an `Update <version>` pill in the bottom bar when a newer build is published.
- **Optional Support Links (Free Forever)**
  - Android `HomeScreen.kt`: added subtle `Support Livora` row under `System` linking to `https://livora.atlasresearchlabs.online/#support`.
  - Windows `studio_ui.rs`: added subtle `Support Livora`, `Ko-fi`, and `GitHub Sponsors` buttons plus `atlasresearchlabs@slc` UPI reference inside `About`.
- **Documentation**
  - `docs/user-manual.md`: added Bluetooth Hands-Free (`HFP/SCO`) stereo troubleshooting row.
  - Updated `README.md` with `v0.1.0` status and Chapter 24 index entry.
