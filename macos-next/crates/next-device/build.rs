//! Compiles swift/DeviceKey.swift (the Secure Enclave's key and the Keychain, as the SwiftUI app keeps them, through
//! CryptoKit) into a static library and links it, with the Swift runtime the OS has. Nothing on other systems: there's
//! no enclave there, and src/lib.rs says so.

use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=swift/DeviceKey.swift");
    println!("cargo:rerun-if-env-changed=MACOSX_DEPLOYMENT_TARGET");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").unwrap().as_str() {
        "aarch64" => "arm64".to_string(),
        other => other.to_string(),
    };
    let min = std::env::var("MACOSX_DEPLOYMENT_TARGET").unwrap_or_else(|_| "13.0".into());
    let target = format!("{arch}-apple-macosx{min}");
    let lib = out.join("libnext_device_key.a");
    let ok = Command::new("swiftc")
        .args(["-parse-as-library", "-emit-library", "-static", "-O", "-module-name", "NextDeviceKey", "-target", &target])
        .arg("-module-cache-path")
        .arg(out.join("module-cache"))
        .arg("-o")
        .arg(&lib)
        .arg("swift/DeviceKey.swift")
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    assert!(ok, "swiftc couldn't build swift/DeviceKey.swift (Xcode or its Command Line Tools are needed)");
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=next_device_key");
    // the Swift runtime: the OS's own, and the toolchain's compatibility libraries the objects ask for by name
    let info = Command::new("swiftc").args(["-print-target-info", "-target", &target]).output().expect("swiftc's target info");
    let info: serde_json::Value = serde_json::from_slice(&info.stdout).expect("swiftc's target info as JSON");
    for path in info["paths"]["runtimeLibraryPaths"].as_array().into_iter().flatten().filter_map(|p| p.as_str()) {
        println!("cargo:rustc-link-search=native={path}");
    }
    for fw in ["CryptoKit", "Security", "Foundation", "SystemConfiguration", "LocalAuthentication"] {
        println!("cargo:rustc-link-lib=framework={fw}");
    }
}
