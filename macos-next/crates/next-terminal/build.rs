//! Links Ghostty: GhosttyKit's static libghostty for the Mac, the same build the SwiftUI app takes through
//! libghostty-spm (macos/project.yml pins 2.2.2026102101, whose Package.swift names this zip and checksum).
//! `GHOSTTY_XCFRAMEWORK=/path/GhosttyKit.xcframework` uses one you have; otherwise the zip is fetched once into the
//! target folder, checked against the checksum, and kept.
//! It also compiles `src/layout.c` against ghostty.h, so the tests can check our structs against C's own sizes.

use std::path::{Path, PathBuf};
use std::process::Command;

/// libghostty-spm 2.2.2026102101's binary target (Package.swift)
const URL: &str = "https://github.com/Lakr233/libghostty-spm/releases/download/upstream.1e9e14af5df1-3/GhosttyKit.xcframework.zip";
const SHA256: &str = "0bf7e5e13f8e42ffca040a6cef7e985fc30bcaa81ff513bd2a93eb097398c6d8";
const SLICE: &str = "macos-arm64_x86_64";

fn main() {
    println!("cargo:rerun-if-env-changed=GHOSTTY_XCFRAMEWORK");
    println!("cargo:rerun-if-changed=src/layout.c");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let xcf = match std::env::var("GHOSTTY_XCFRAMEWORK") {
        Ok(p) => PathBuf::from(p),
        Err(_) => fetch(),
    };
    let slice = xcf.join(SLICE);
    let headers = slice.join("Headers/libghostty");
    assert!(slice.join("libghostty.a").exists(), "no libghostty.a in {}", slice.display());

    println!("cargo:rustc-link-search=native={}", slice.display());
    println!("cargo:rustc-link-lib=static=ghostty");
    println!("cargo:rustc-link-lib=dylib=c++");
    for fw in ["Carbon", "AppKit", "Metal", "MetalKit", "QuartzCore", "CoreText", "CoreGraphics", "CoreFoundation", "Foundation", "IOSurface", "CoreVideo", "UniformTypeIdentifiers", "IOKit", "Security"] {
        println!("cargo:rustc-link-lib=framework={fw}");
    }
    println!("cargo:rustc-env=GHOSTTY_HEADER={}", headers.join("ghostty.h").display());

    cc::Build::new().file("src/layout.c").include(&headers).warnings(false).compile("next_terminal_layout");
}

/// The pinned zip, unpacked into `<target>/ghostty/<checksum>/` once (it's 77 MB; only the Mac's slice is kept).
fn fetch() -> PathBuf {
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    // OUT_DIR is <target>/<profile>/build/<crate>-<hash>/out: keep it beside the profiles, shared by every build
    let target = out.ancestors().nth(4).map(Path::to_path_buf).unwrap_or(out.clone());
    let dir = target.join("ghostty").join(&SHA256[..16]);
    let xcf = dir.join("GhosttyKit.xcframework");
    if xcf.join(SLICE).join("libghostty.a").exists() {
        return xcf;
    }
    std::fs::create_dir_all(&dir).unwrap();
    let zip = dir.join("GhosttyKit.xcframework.zip");
    if !zip.exists() || sha256(&zip) != SHA256 {
        let part = dir.join("download.part");
        let ok = Command::new("curl").args(["-sSfL", "--retry", "3", "-o"]).arg(&part).arg(URL).status().map(|s| s.success()).unwrap_or(false);
        assert!(ok, "couldn't fetch {URL} (set GHOSTTY_XCFRAMEWORK to a GhosttyKit.xcframework you have)");
        std::fs::rename(&part, &zip).unwrap();
    }
    let got = sha256(&zip);
    assert_eq!(got, SHA256, "{} isn't the pinned GhosttyKit (sha256 {got})", zip.display());
    let ok = Command::new("unzip")
        .args(["-q", "-o"])
        .arg(&zip)
        .arg(format!("GhosttyKit.xcframework/{SLICE}/*"))
        .arg("-d")
        .arg(&dir)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    assert!(ok, "couldn't unzip {}", zip.display());
    let _ = std::fs::remove_file(&zip);
    xcf
}

fn sha256(path: &Path) -> String {
    let out = Command::new("shasum").args(["-a", "256"]).arg(path).output().expect("shasum");
    String::from_utf8_lossy(&out.stdout).split_whitespace().next().unwrap_or_default().to_string()
}
