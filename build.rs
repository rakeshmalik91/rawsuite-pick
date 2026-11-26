use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=resources/icons/smart-cull.ico");
    println!("cargo:rerun-if-changed=resources/icons/smart-cull-256.png");
    println!("cargo:rerun-if-changed=resources/icons/smart-cull-512.png");
    println!("cargo:rerun-if-changed=src/shader_viewport.wgsl");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let ico_path = manifest_dir.join("resources/icons/smart-cull.ico");
    if !ico_path.is_file() {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let rc_path = out_dir.join("smart_cull_icon.rc");
    let res_obj = out_dir.join("smart_cull_icon.o");

    let ico_escaped = ico_path.to_string_lossy().replace('\\', "/");
    let rc_content = format!("1 ICON \"{ico_escaped}\"\n");
    if fs::write(&rc_path, rc_content).is_err() {
        return;
    }

    let windres_candidates = [
        "windres".to_string(),
        "x86_64-w64-mingw32-windres".to_string(),
    ];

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
        {
            if status.success() {
                println!("cargo:rustc-link-arg-bin=smart-cull={}", res_obj.display());
                return;
            }
        }
    }
}
