//! Automatic USB plug-and-play watcher using `adb`.
//!
//! Periodically probes for an attached Android device, verifies authorization,
//! optionally installs a bundled `Livora.apk` placed beside the receiver binary,
//! configures `adb reverse tcp:<port> tcp:<port>`, and launches the Android app
//! directly into USB Capture Card mode (`dev.livora.ACTION_USB_CAPTURE`).
//!
//! All reported states reflect real subprocess results -- no simulated states.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;
use tokio::sync::watch;
use tracing::{info, warn};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const POLL_INTERVAL_IDLE: Duration = Duration::from_secs(1);
const POLL_INTERVAL_CONNECTED: Duration = Duration::from_secs(2);
const POLL_INTERVAL_NO_ADB: Duration = Duration::from_secs(4);
const LAUNCH_ACTION: &str = "dev.livora.ACTION_USB_CAPTURE";
const CANDIDATE_PACKAGES: &[&str] = &["dev.livora.debug", "dev.livora"];
const MAIN_ACTIVITY: &str = "dev.livora.ui.MainActivity";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UsbDeviceState {
    Disabled,
    AdbMissing,
    WaitingForPhone,
    Unauthorized { serial: String },
    Offline { serial: String },
    InstallingApk { serial: String },
    Tunneling { serial: String },
    LaunchingApp { serial: String },
    Ready { serial: String, package: String },
    Error { message: String },
}

impl UsbDeviceState {
    pub fn short_status(&self) -> String {
        match self {
            Self::Disabled => "Auto-USB disabled".to_string(),
            Self::AdbMissing => {
                "adb.exe not found (place beside executable or install platform-tools)".to_string()
            }
            Self::WaitingForPhone => "Plug in your phone with a USB data cable".to_string(),
            Self::Unauthorized { serial } => {
                format!("Tap 'Allow USB debugging' on {serial}")
            }
            Self::Offline { serial } => {
                format!("Phone {serial} is offline -- reconnect USB cable")
            }
            Self::InstallingApk { serial } => {
                format!("Installing Livora APK on {serial}...")
            }
            Self::Tunneling { serial } => {
                format!("Creating USB tunnel on {serial}...")
            }
            Self::LaunchingApp { serial } => {
                format!("Opening Livora on {serial}...")
            }
            Self::Ready { serial, package } => {
                format!("USB ready: {serial} ({package})")
            }
            Self::Error { message } => format!("USB error: {message}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdbDeviceEntry {
    pub serial: String,
    pub status: String,
}

/// Parse real output of `adb devices`.
pub fn parse_adb_devices(output: &str) -> Vec<AdbDeviceEntry> {
    output
        .lines()
        .skip(1)
        .filter_map(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('*') {
                return None;
            }
            let mut parts = trimmed.split_whitespace();
            let serial = parts.next()?;
            let status = parts.next()?;
            Some(AdbDeviceEntry {
                serial: serial.to_string(),
                status: status.to_string(),
            })
        })
        .collect()
}

/// Locate `adb` binary without requiring end users to modify global PATH.
/// Search order:
/// 1. Adjacent to the running `livora-desktop` executable (portable bundle)
/// 2. `adb` on system PATH
/// 3. Standard Android SDK install locations
pub async fn locate_adb() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let bundled = dir.join(if cfg!(windows) { "adb.exe" } else { "adb" });
            if bundled.is_file() {
                return Some(bundled);
            }
            let nested = dir
                .join("platform-tools")
                .join(if cfg!(windows) { "adb.exe" } else { "adb" });
            if nested.is_file() {
                return Some(nested);
            }
        }
    }

    for env_key in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        if let Ok(sdk) = std::env::var(env_key) {
            let candidate = PathBuf::from(sdk)
                .join("platform-tools")
                .join(if cfg!(windows) { "adb.exe" } else { "adb" });
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    #[cfg(windows)]
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let candidate = PathBuf::from(local_app_data)
            .join("Android")
            .join("Sdk")
            .join("platform-tools")
            .join("adb.exe");
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    if probe_adb_on_path().await {
        return Some(PathBuf::from("adb"));
    }

    None
}

/// Check for a bundled APK placed beside `livora-desktop.exe` for zero-setup phone install.
pub fn locate_bundled_apk() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    for name in ["Livora.apk", "livora.apk", "Livora-debug.apk", "app-debug.apk"] {
        let path = dir.join(name);
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

async fn probe_adb_on_path() -> bool {
    let mut cmd = Command::new("adb");
    cmd.arg("version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    tokio::time::timeout(Duration::from_secs(3), cmd.status())
        .await
        .ok()
        .and_then(|r| r.ok())
        .map(|s| s.success())
        .unwrap_or(false)
}

async fn run_adb(adb: &Path, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new(adb);
    cmd.args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let timeout_secs = if args.contains(&"install") { 60 } else { 20 };
    let out = tokio::time::timeout(Duration::from_secs(timeout_secs), cmd.output())
        .await
        .map_err(|_| "adb command timed out".to_string())?
        .map_err(|e| format!("failed to execute adb: {e}"))?;

    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        let msg = if !stderr.trim().is_empty() {
            stderr.trim().to_string()
        } else {
            stdout.trim().to_string()
        };
        Err(msg)
    }
}

async fn detect_installed_package(adb: &Path, serial: &str) -> Option<String> {
    for pkg in CANDIDATE_PACKAGES {
        if let Ok(out) = run_adb(adb, &["-s", serial, "shell", "pm", "path", pkg]).await {
            if out.lines().any(|l| l.starts_with("package:")) {
                return Some((*pkg).to_string());
            }
        }
    }
    None
}

async fn ensure_usb_tunnel(adb: &Path, serial: &str, port: u16) -> Result<(), String> {
    let spec = format!("tcp:{port}");
    run_adb(adb, &["-s", serial, "reverse", &spec, &spec])
        .await
        .map(|_| ())
}

async fn launch_livora_app(adb: &Path, serial: &str, package: &str, port: u16) -> Result<(), String> {
    let component = format!("{package}/{MAIN_ACTIVITY}");
    let port_str = port.to_string();
    run_adb(
        adb,
        &[
            "-s",
            serial,
            "shell",
            "am",
            "start",
            "-a",
            LAUNCH_ACTION,
            "-n",
            &component,
            "--ei",
            "livora_port",
            &port_str,
            "--ez",
            "livora_auto_usb",
            "true",
            "--activity-single-top",
        ],
    )
    .await
    .map(|_| ())
}

/// Continuously watches for Android USB plug/unplug events and automatically sets up
/// APK install (when bundled), `adb reverse`, and app auto-launch.
pub async fn run_usb_watcher(
    port: u16,
    mut enabled_rx: watch::Receiver<bool>,
    status_tx: watch::Sender<UsbDeviceState>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let mut prepared_serial: Option<String> = None;
    let mut reverse_check_tick: u32 = 0;
    let mut missing_tunnel_strikes: u32 = 0;
    let mut install_attempts: u32 = 0;
    let mut install_failed_serial: Option<String> = None;
    let mut cached_adb: Option<PathBuf> = locate_adb().await;

    loop {
        if *shutdown_rx.borrow() {
            return;
        }

        if !*enabled_rx.borrow() {
            prepared_serial = None;
            reverse_check_tick = 0;
            missing_tunnel_strikes = 0;
            let _ = status_tx.send_if_modified(|s| {
                if *s != UsbDeviceState::Disabled {
                    *s = UsbDeviceState::Disabled;
                    true
                } else {
                    false
                }
            });
            tokio::select! {
                r = shutdown_rx.changed() => { if r.is_err() { return; } continue; },
                r = enabled_rx.changed() => { if r.is_err() { return; } continue; },
            }
        }

        if cached_adb.is_none() {
            cached_adb = locate_adb().await;
        }
        let Some(adb_path) = cached_adb.clone() else {
            let _ = status_tx.send_if_modified(|s| {
                if *s != UsbDeviceState::AdbMissing {
                    *s = UsbDeviceState::AdbMissing;
                    true
                } else {
                    false
                }
            });
            tokio::select! {
                _ = tokio::time::sleep(POLL_INTERVAL_NO_ADB) => {},
                r = shutdown_rx.changed() => { if r.is_err() { return; } },
                r = enabled_rx.changed() => { if r.is_err() { return; } },
            }
            continue;
        };

        let devices_res = run_adb(&adb_path, &["devices"]).await;
        let devices = match devices_res {
            Ok(text) => parse_adb_devices(&text),
            Err(e) => {
                warn!("[WARN] adb devices failed: {e}");
                // Keep prepared_serial on transient timeout if we already have an active device tunnel.
                if !e.contains("timed out") {
                    cached_adb = None;
                    prepared_serial = None;
                    reverse_check_tick = 0;
                    missing_tunnel_strikes = 0;
                }
                let _ = status_tx.send(UsbDeviceState::Error { message: e });
                tokio::select! {
                    _ = tokio::time::sleep(POLL_INTERVAL_NO_ADB) => {},
                    r = shutdown_rx.changed() => { if r.is_err() { return; } },
                    r = enabled_rx.changed() => { if r.is_err() { return; } },
                }
                continue;
            }
        };

        if devices.is_empty() {
            prepared_serial = None;
            reverse_check_tick = 0;
            missing_tunnel_strikes = 0;
            install_attempts = 0;
            install_failed_serial = None;
            let _ = status_tx.send_if_modified(|s| {
                if *s != UsbDeviceState::WaitingForPhone {
                    *s = UsbDeviceState::WaitingForPhone;
                    true
                } else {
                    false
                }
            });
            tokio::select! {
                _ = tokio::time::sleep(POLL_INTERVAL_IDLE) => {},
                r = shutdown_rx.changed() => { if r.is_err() { return; } },
                r = enabled_rx.changed() => { if r.is_err() { return; } },
            }
            continue;
        }

        let first = if let Some(active) = &prepared_serial {
            devices
                .iter()
                .find(|d| &d.serial == active && d.status == "device")
                .or_else(|| devices.iter().find(|d| d.status == "device"))
                .unwrap_or(&devices[0])
        } else {
            devices
                .iter()
                .find(|d| d.status == "device")
                .unwrap_or(&devices[0])
        };

        match first.status.as_str() {
            "unauthorized" => {
                prepared_serial = None;
                reverse_check_tick = 0;
                missing_tunnel_strikes = 0;
                let next = UsbDeviceState::Unauthorized {
                    serial: first.serial.clone(),
                };
                let _ = status_tx.send_if_modified(|s| {
                    if *s != next {
                        *s = next.clone();
                        true
                    } else {
                        false
                    }
                });
            }
            "offline" => {
                prepared_serial = None;
                reverse_check_tick = 0;
                missing_tunnel_strikes = 0;
                let next = UsbDeviceState::Offline {
                    serial: first.serial.clone(),
                };
                let _ = status_tx.send_if_modified(|s| {
                    if *s != next {
                        *s = next.clone();
                        true
                    } else {
                        false
                    }
                });
            }
            "device" => {
                let serial = first.serial.clone();
                // Even if `prepared_serial` matches (e.g. a fast <2s USB replug), periodically verify
                // the adb reverse mapping because Android clears it on every USB drop.
                // Check every 3rd poll (~6s) with exact token matching and tolerate transient timeouts
                // so active high-bitrate streaming never gets interrupted mid-game.
                if prepared_serial.as_deref() == Some(serial.as_str()) {
                    reverse_check_tick = reverse_check_tick.wrapping_add(1);
                    if reverse_check_tick % 3 == 0 {
                        let needle = format!("tcp:{port}");
                        match run_adb(&adb_path, &["-s", &serial, "reverse", "--list"]).await {
                            Ok(out) => {
                                let still_mapped = out.lines().any(|line| {
                                    let parts: Vec<&str> = line.split_whitespace().collect();
                                    parts.len() >= 3 && parts[1] == needle && parts[2] == needle
                                });
                                if still_mapped {
                                    missing_tunnel_strikes = 0;
                                } else {
                                    missing_tunnel_strikes += 1;
                                    if missing_tunnel_strikes >= 2 {
                                        info!("[INFO] USB tunnel lost on {serial} (fast replug) -- re-establishing");
                                        prepared_serial = None;
                                        missing_tunnel_strikes = 0;
                                        reverse_check_tick = 0;
                                    }
                                }
                            }
                            Err(_) => {
                                // Ignore transient adb timeout during heavy USB traffic.
                            }
                        }
                    }
                }
                if prepared_serial.as_deref() != Some(serial.as_str()) {
                    info!("[INFO] Detected authorized USB Android device: {serial}");

                    // 1. Ensure Livora APK is installed if bundled beside the PC receiver.
                    let mut pkg = detect_installed_package(&adb_path, &serial).await;
                    if pkg.is_none() {
                        if let Some(apk_path) = locate_bundled_apk() {
                            if install_failed_serial.as_deref() != Some(serial.as_str()) {
                                install_attempts = 0;
                                install_failed_serial = Some(serial.clone());
                            }
                            if install_attempts < 3 {
                                install_attempts += 1;
                                let _ = status_tx.send(UsbDeviceState::InstallingApk {
                                    serial: serial.clone(),
                                });
                                let apk_str = apk_path.to_string_lossy().to_string();
                                match run_adb(&adb_path, &["-s", &serial, "install", "-r", &apk_str])
                                    .await
                                {
                                    Ok(_) => {
                                        info!("[INFO] Installed bundled APK on {serial}");
                                        install_attempts = 0;
                                        install_failed_serial = None;
                                        pkg = detect_installed_package(&adb_path, &serial).await;
                                    }
                                    Err(e) => {
                                        warn!("[WARN] APK install failed on {serial} ({install_attempts}/3): {e}");
                                        let _ = status_tx.send(UsbDeviceState::Error {
                                            message: format!("APK install failed ({install_attempts}/3): {e}"),
                                        });
                                        tokio::select! {
                                            _ = tokio::time::sleep(Duration::from_secs(5)) => {},
                                            r = shutdown_rx.changed() => { if r.is_err() { return; } },
                                            r = enabled_rx.changed() => { if r.is_err() { return; } },
                                        }
                                        continue;
                                    }
                                }
                            }
                        }
                    }

                    // 2. Always configure adb reverse tunnel.
                    let _ = status_tx.send(UsbDeviceState::Tunneling {
                        serial: serial.clone(),
                    });
                    if let Err(e) = ensure_usb_tunnel(&adb_path, &serial, port).await {
                        warn!("[WARN] adb reverse failed on {serial}: {e}");
                        let _ = status_tx.send(UsbDeviceState::Error { message: e });
                        tokio::select! {
                            _ = tokio::time::sleep(POLL_INTERVAL_CONNECTED) => {},
                            r = shutdown_rx.changed() => { if r.is_err() { return; } },
                            r = enabled_rx.changed() => { if r.is_err() { return; } },
                        }
                        continue;
                    }

                    // 3. Auto-launch Livora into USB capture mode if installed.
                    let pkg_label = if let Some(ref installed_pkg) = pkg {
                        let _ = status_tx.send(UsbDeviceState::LaunchingApp {
                            serial: serial.clone(),
                        });
                        if let Err(e) =
                            launch_livora_app(&adb_path, &serial, installed_pkg, port).await
                        {
                            warn!("[WARN] Could not auto-launch {installed_pkg}: {e}");
                        }
                        installed_pkg.clone()
                    } else {
                        "tunnel ready (install Livora APK)".to_string()
                    };

                    prepared_serial = Some(serial.clone());
                    let _ = status_tx.send(UsbDeviceState::Ready {
                        serial,
                        package: pkg_label,
                    });
                }
            }
            other => {
                prepared_serial = None;
                reverse_check_tick = 0;
                missing_tunnel_strikes = 0;
                let _ = status_tx.send_if_modified(|s| {
                    let next = UsbDeviceState::Error {
                        message: format!("USB device in unexpected state: {other}"),
                    };
                    if *s != next {
                        *s = next;
                        true
                    } else {
                        false
                    }
                });
            }
        }

        let delay = if prepared_serial.is_some() {
            POLL_INTERVAL_CONNECTED
        } else {
            POLL_INTERVAL_IDLE
        };
        tokio::select! {
            _ = tokio::time::sleep(delay) => {},
            r = shutdown_rx.changed() => { if r.is_err() { return; } },
            r = enabled_rx.changed() => { if r.is_err() { return; } },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_adb_devices_output() {
        let sample = "\
List of devices attached
* daemon not running; starting now at tcp:5037
R5CR12345AB\tdevice
emulator-5554\tunauthorized
XYZ999\toffline
";
        let list = parse_adb_devices(sample);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].serial, "R5CR12345AB");
        assert_eq!(list[0].status, "device");
        assert_eq!(list[1].status, "unauthorized");
        assert_eq!(list[2].status, "offline");
    }

    #[test]
    fn parses_empty_adb_devices() {
        let sample = "List of devices attached\n\n";
        assert!(parse_adb_devices(sample).is_empty());
    }
}
