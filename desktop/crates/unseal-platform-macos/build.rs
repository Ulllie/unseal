use std::{path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=swift/UnsealSE");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let obj = out.join("unseal_se.o");
    let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        _ => "x86_64",
    };
    let status = Command::new("swiftc")
        .args(["-O", "-whole-module-optimization", "-parse-as-library", "-emit-object", "-module-name", "UnsealSE", "-target"])
        .arg(format!("{arch}-apple-macos13.0"))
        .arg("-o")
        .arg(&obj)
        .args(["swift/UnsealSE/se.swift", "swift/UnsealSE/bio.swift", "swift/UnsealSE/system.swift"])
        .status()
        .expect("swiftc not found (install Command Line Tools)");
    assert!(status.success(), "swiftc failed");
    let lib = out.join("libunseal_se.a");
    let _ = std::fs::remove_file(&lib);
    assert!(Command::new("ar").args(["crs"]).arg(&lib).arg(&obj).status().unwrap().success());
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=unseal_se");
    // Swift runtime + overlays (ABI-stable, shipped with macOS)
    println!("cargo:rustc-link-search=native=/usr/lib/swift");
    if let Ok(o) = Command::new("xcrun").args(["--show-sdk-path"]).output() {
        let sdk = String::from_utf8_lossy(&o.stdout).trim().to_string();
        println!("cargo:rustc-link-search=native={sdk}/usr/lib/swift");
    }
    println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
}
