//! Lightweight, non-blocking in-app update checker backed by
//! `https://livora.atlasresearchlabs.online/api/version.json`.
//! Uses Windows built-in `curl.exe` (Schannel TLS, zero extra crates).

use serde::Deserialize;
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const UPDATE_MANIFEST_URL: &str = "https://livora.atlasresearchlabs.online/api/version.json";
pub const UPDATE_DOWNLOAD_PAGE_URL: &str = "https://livora.atlasresearchlabs.online/download";
pub const CURRENT_WINDOWS_BUILD: u32 = 5;
pub const CURRENT_WINDOWS_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, Deserialize)]
struct RemoteManifest {
    #[serde(default)]
    commit: String,
    #[serde(default, rename = "releaseNotes")]
    release_notes: String,
    windows: RemoteWindowsInfo,
}

#[derive(Debug, Clone, Deserialize)]
struct RemoteWindowsInfo {
    version: String,
    #[serde(default)]
    build: u32,
    #[serde(default)]
    url: String,
    #[serde(default, rename = "bundleUrl")]
    bundle_url: String,
    #[serde(default)]
    sha256: String,
}

#[derive(Debug, Clone)]
pub enum UpdateCheckState {
    Idle,
    Checking,
    UpToDate { checked_version: String },
    Available {
        version: String,
        build: u32,
        commit: String,
        url: String,
        sha256: String,
        notes: String,
    },
    Failed(String),
}

pub fn check_windows_update_blocking() -> UpdateCheckState {
    let mut cmd = Command::new(if cfg!(windows) { "curl.exe" } else { "curl" });
    cmd.args(["-fsSL", "--max-time", "6", UPDATE_MANIFEST_URL]);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let out = match cmd.output() {
        Ok(o) => o,
        Err(e) => return UpdateCheckState::Failed(format!("Update check unavailable: {e}")),
    };
    if !out.status.success() {
        return UpdateCheckState::Failed("Could not reach update server".to_string());
    }
    let body = match std::str::from_utf8(&out.stdout) {
        Ok(s) => s,
        Err(_) => return UpdateCheckState::Failed("Invalid UTF-8 in version manifest".to_string()),
    };
    parse_manifest_for_update(body, CURRENT_WINDOWS_BUILD)
}

pub fn parse_manifest_for_update(json: &str, current_build: u32) -> UpdateCheckState {
    let parsed: RemoteManifest = match serde_json::from_str(json) {
        Ok(m) => m,
        Err(e) => return UpdateCheckState::Failed(format!("Manifest parse error: {e}")),
    };
    let target_url = if parsed.windows.bundle_url.starts_with("https://") {
        parsed.windows.bundle_url
    } else if parsed.windows.url.starts_with("https://") {
        parsed.windows.url
    } else {
        UPDATE_DOWNLOAD_PAGE_URL.to_string()
    };
    if parsed.windows.build > current_build {
        UpdateCheckState::Available {
            version: parsed.windows.version,
            build: parsed.windows.build,
            commit: parsed.commit,
            url: target_url,
            sha256: parsed.windows.sha256,
            notes: parsed.release_notes,
        }
    } else {
        UpdateCheckState::UpToDate {
            checked_version: parsed.windows.version,
        }
    }
}
