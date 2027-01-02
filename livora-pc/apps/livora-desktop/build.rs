//! Embeds `assets/livora.ico` into `livora-desktop.exe` on Windows MSVC builds
//! using the Windows SDK `rc.exe` resource compiler (zero extra crates).

use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=livora.rc");
    println!("cargo:rerun-if-changed=assets/livora.ico");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let rc_file = manifest_dir.join("livora.rc");
    let ico_file = manifest_dir.join("assets").join("livora.ico");
    if !rc_file.is_file() || !ico_file.is_file() {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let res_file = out_dir.join("livora.res");

    let rc_exe = find_rc_exe();
    let Some(rc) = rc_exe else {
        println!("cargo:warning=rc.exe not found; skipping Windows EXE icon embedding");
        return;
    };

    let status = Command::new(rc)
        .args(["/nologo", "/fo"])
        .arg(&res_file)
        .arg(&rc_file)
        .status();

    match status {
        Ok(s) if s.success() && res_file.is_file() => {
            println!("cargo:rustc-link-arg-bins={}", res_file.display());
        }
        Ok(s) => {
            println!("cargo:warning=rc.exe exited with {s}; skipping icon embedding");
        }
        Err(e) => {
            println!("cargo:warning=Could not invoke rc.exe ({e}); skipping icon embedding");
        }
    }
}

fn find_rc_exe() -> Option<PathBuf> {
    if let Ok(path) = Command::new("rc.exe").arg("/?").output() {
        if path.status.success() || !path.stdout.is_empty() || !path.stderr.is_empty() {
            return Some(PathBuf::from("rc.exe"));
        }
    }
    let kits_root = PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\bin");
    if let Ok(entries) = std::fs::read_dir(&kits_root) {
        let mut versions: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path().join("x64").join("rc.exe"))
            .filter(|p| p.is_file())
            .collect();
        versions.sort();
        if let Some(latest) = versions.pop() {
            return Some(latest);
        }
    }
    None
}
