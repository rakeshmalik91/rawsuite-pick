use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=RAWSUITE_VERSION");
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    for rel in ["../.git/HEAD", "../.git/refs/tags", "../.git/packed-refs"] {
        let p = manifest_dir.join(rel);
        if p.exists() {
            println!("cargo:rerun-if-changed={}", p.display());
        }
    }

    let mut build_version: Option<String> = None;
    if let Ok(ver) = env::var("RAWSUITE_VERSION") {
        let trimmed = ver.trim().trim_start_matches('v');
        if !trimmed.is_empty() {
            build_version = Some(trimmed.to_string());
        }
    }
    if build_version.is_none()
        && let Ok(out) = Command::new("git")
            .args(["describe", "--tags", "--always", "--abbrev=0"])
            .output()
        && out.status.success()
    {
        let tag = String::from_utf8_lossy(&out.stdout)
            .trim()
            .trim_start_matches('v')
            .to_string();
        if !tag.is_empty() {
            build_version = Some(tag);
        }
    }
    if let Some(ver) = build_version {
        println!("cargo:rustc-env=RAWSUITE_BUILD_VERSION={ver}");
    }

    println!("cargo:rerun-if-changed=../resources/icons/rawsuite-pick.ico");
    println!("cargo:rerun-if-changed=../resources/icons/rawsuite-pick-256.png");
    println!("cargo:rerun-if-changed=../resources/icons/rawsuite-pick-512.png");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let ico_path = manifest_dir.join("../resources/icons/rawsuite-pick.ico");
    if !ico_path.is_file() {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let rc_path = out_dir.join("rawsuite_pick_icon.rc");
    let res_obj = out_dir.join("rawsuite_pick_icon.o");

    let ico_escaped = ico_path.to_string_lossy().replace('\\', "/");
    let rc_content = format!("1 ICON \"{ico_escaped}\"\n");
    if fs::write(&rc_path, rc_content).is_err() {
        return;
    }

    let mut windres_candidates = vec![
        "windres".to_string(),
        "x86_64-w64-mingw32-windres".to_string(),
    ];
    if let Ok(local_appdata) = env::var("LOCALAPPDATA") {
        windres_candidates.push(format!(
            "{local_appdata}/Microsoft/WinGet/Packages/BrechtSanders.WinLibs.POSIX.MSVCRT_Microsoft.Winget.Source_8wekyb3d8bbwe/mingw64/bin/windres.exe"
        ));
    }

    for tool in &windres_candidates {
        if let Ok(status) = Command::new(tool)
            .args([
                "-i",
                &rc_path.to_string_lossy(),
                "-O",
                "coff",
                "-o",
                &res_obj.to_string_lossy(),
            ])
            .status()
            && status.success() {
                println!(
                    "cargo:rustc-link-arg-bin=rawsuite-pick={}",
                    res_obj.display()
                );
                return;
            }
    }
}
