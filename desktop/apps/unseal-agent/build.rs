//! Compiles the SwiftUI part of the UI (`swift/ChooseMethod.swift`) into a static library.
use std::{path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=swift");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let arch = if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("aarch64") { "arm64" } else { "x86_64" };
    let lib = out.join("libunseal_ui.a");
    let status = Command::new("swiftc")
        .args(["-O", "-parse-as-library", "-emit-library", "-static", "-module-name", "UnsealUI", "-target"])
        .arg(format!("{arch}-apple-macos13.0"))
        .arg("-o")
        .arg(&lib)
        .arg("swift/ChooseMethod.swift")
        .status()
        .expect("swiftc not found (install Command Line Tools)");
    assert!(status.success(), "swiftc failed");
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=unseal_ui");
}
