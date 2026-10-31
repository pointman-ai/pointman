//! The node's own uv, so a machine needs nothing installed first (James, thread 13661 [14112]; loupe, thread 1018
//! [14114]). Python extensions get their Python from it (extensions/pyenv.rs), and the docs build with it
//! (docs_publish.rs).
//!
//! - **The pin:** uv [`VERSION`] for each platform the node runs on, as Astral's release archive and its sha-256
//!   (github.com/astral-sh/uv/releases): musl's on Linux, which NixOS runs too. macos/Tools/release.sh reads the
//!   Mac arm64 line from here, so a pin changes in one place.
//! - **Where:** `~/.local/share/message-board/bin/uv` ([`ours_in`]), with a stamp of the archive it came from beside
//!   it; never `~/.local/bin/uv`, where Astral's installer puts a person's own.
//! - **When:** `pointman init` and `upgrade` fetch it ([`place`]), and the node at its start when it's missing or
//!   another pin's ([`at_start`]), which covers core's self-update too (health/report.rs). The app's node has one in
//!   its bundle, `Contents/MacOS/uv`, and fetches none.
//! - **Which runs:** [`find`]: the bundle's, else the node's own. Never one on PATH, which is the person's.
//! - **Tests:** `$POINTMAN_UV` is the uv a test's node runs, and fetches none; `$POINTMAN_UV_FROM` (`<url>
//!   <sha-256>`) is the archive init and upgrade fetch in place of Astral's.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tracing::{info, warn};

use crate::fetch;

pub const VERSION: &str = "0.13.5";

/// Each platform's archive (`uv-<target>.tar.gz`) and its sha-256, from Astral's release.
pub const PINS: [(&str, &str); 4] = [
    ("aarch64-apple-darwin", "743f85035a1996ecb350659e01cd9faea9709829be09b1b4b03c73eaf3c9cd73"),
    ("x86_64-apple-darwin", "b0f52b0e3945b4107d89024ea38e625683011fbfc05a0d98f9fa2d6dcee28c66"),
    ("aarch64-unknown-linux-musl", "7906c79adb21c81abd559841ba76bb1d9af9d791acac7a041b2972e03ae16538"),
    ("x86_64-unknown-linux-musl", "57ef9d9ccb01fb1bd998df995b0dd221b52f7d7841fbea93f2d4463bf61fb7a9"),
];

/// Where uv comes from: an archive and its sha-256.
#[derive(Clone, Debug)]
pub struct Source {
    pub url: String,
    pub sha256: String,
}

impl Source {
    /// This machine's pin, from Astral's release on GitHub; `$POINTMAN_UV_FROM`'s stand-in in its place (tests).
    pub fn here() -> Result<Source, String> {
        if let Some(from) = crate::config::env("UV_FROM") {
            let from = from.to_string_lossy();
            let (url, sha256) = from.split_once(' ').ok_or("$POINTMAN_UV_FROM isn't `<url> <sha-256>`")?;
            return Ok(Source { url: url.to_string(), sha256: sha256.trim().to_string() });
        }
        let target = match (std::env::consts::OS, std::env::consts::ARCH) {
            ("macos", arch) => format!("{arch}-apple-darwin"),
            ("linux", arch) => format!("{arch}-unknown-linux-musl"),
            (os, arch) => format!("{arch}-{os}"),
        };
        let (_, sha) = PINS.iter().find(|(t, _)| *t == target).ok_or_else(|| format!("there's no uv for {target}"))?;
        let url = format!("https://github.com/astral-sh/uv/releases/download/{VERSION}/uv-{target}.tar.gz");
        Ok(Source { url, sha256: sha.to_string() })
    }
}

/// The node's own uv in `home`, whether or not it's there.
pub fn ours_in(home: &Path) -> PathBuf {
    home.join(".local/share/message-board/bin/uv")
}

/// The file beside it that says which archive it came from (that archive's sha-256).
fn stamp(uv: &Path) -> PathBuf {
    uv.with_file_name(".uv.sha256")
}

/// The uv in the Pointman app's bundle that `exe` runs from (`…/Contents/MacOS/uv`), when it's in one.
pub fn bundled(exe: &Path) -> Option<PathBuf> {
    let exe = std::fs::canonicalize(exe).ok()?;
    let dir = exe.parent().filter(|d| d.ends_with("Contents/MacOS"))?;
    Some(dir.join("uv")).filter(|uv| uv.is_file())
}

/// The uv a test's node is given, `$POINTMAN_UV`.
fn given() -> Option<PathBuf> {
    crate::config::env("UV").map(PathBuf::from).filter(|uv| uv.is_file())
}

/// The uv this node runs: the app bundle's beside `exe`, else the node's own in `home` (a test's, `$POINTMAN_UV`).
/// Never PATH's.
pub fn find(exe: Option<&Path>, home: &Path) -> Option<PathBuf> {
    given().or_else(|| exe.and_then(bundled)).or_else(|| Some(ours_in(home)).filter(|uv| uv.is_file()))
}

/// Whether `dest` is there from `source`'s archive.
fn current(source: &Source, dest: &Path) -> bool {
    dest.is_file() && std::fs::read_to_string(stamp(dest)).is_ok_and(|s| s.trim() == source.sha256)
}

/// The node's own uv at `dest` from `source`, unless it's there from that archive already: fetched, checked against
/// its sha-256 and unpacked over what was there. Whether it fetched one.
pub fn ensure(source: &Source, dest: &Path) -> Result<bool, String> {
    if current(source, dest) {
        return Ok(false);
    }
    let archive = fetch::get_checked(&source.url, &source.sha256, fetch::WAIT)?;
    fetch::unpack_file(&archive, "uv", dest)?;
    let stamp = stamp(dest);
    std::fs::write(&stamp, &source.sha256).map_err(|e| format!("writing {}: {e}", stamp.display()))?;
    Ok(true)
}

/// `pointman init`'s and `upgrade`'s line for uv: the app's, the pin's already, or fetched now. Err (its line) when
/// it couldn't be.
pub fn place(source: &Result<Source, String>, home: &Path, exe: Option<&Path>) -> Result<String, String> {
    if let Some(uv) = exe.and_then(bundled) {
        return Ok(format!("uv: the Pointman app's, {}", uv.display()));
    }
    let dest = ours_in(home);
    let source = source.as_ref().map_err(|why| format!("uv: {why}, so Python extensions can't run here"))?;
    match ensure(source, &dest) {
        Ok(true) => Ok(format!("uv {VERSION} → {}", dest.display())),
        Ok(false) => Ok(format!("uv {VERSION}: up to date")),
        Err(e) => Err(format!("uv {VERSION}: couldn't fetch it: {e}")),
    }
}

/// The node's uv as its extensions find it: where it is, or why there's none.
#[derive(Clone)]
pub struct Uv(Arc<Mutex<Result<PathBuf, String>>>);

impl Uv {
    pub fn at(uv: PathBuf) -> Uv {
        Uv(Arc::new(Mutex::new(Ok(uv))))
    }

    pub fn none(why: impl Into<String>) -> Uv {
        Uv(Arc::new(Mutex::new(Err(why.into()))))
    }

    pub fn get(&self) -> Result<PathBuf, String> {
        self.0.lock().unwrap().clone()
    }

    fn set(&self, got: Result<PathBuf, String>) {
        *self.0.lock().unwrap() = got;
    }
}

/// The uv at the node's start: the app bundle's, else the node's own. With `fetch` (the node that runs from this
/// machine's own config, never a test's) one that's missing or another pin's is fetched from `source` in the
/// background; until it's in, the old one is used, or extensions are told it's being fetched.
pub fn at_start(home: &Path, exe: Option<&Path>, fetch: bool, source: Result<Source, String>) -> Uv {
    if let Some(uv) = given().or_else(|| exe.and_then(bundled)) {
        return Uv::at(uv);
    }
    let dest = ours_in(home);
    let had = dest.is_file();
    let uv = if had { Uv::at(dest.clone()) } else { Uv::none(format!("{} isn't there", dest.display())) };
    if !fetch {
        return uv;
    }
    let source = match source {
        Ok(s) if !current(&s, &dest) => s,
        Ok(_) => return uv,
        Err(why) => {
            warn!("uv: {why}");
            if !had {
                uv.set(Err(why));
            }
            return uv;
        }
    };
    if !had {
        uv.set(Err(format!("it's being fetched ({})", source.url)));
    }
    let got = uv.clone();
    std::thread::spawn(move || match ensure(&source, &dest) {
        Ok(_) => {
            info!("uv {VERSION} → {}", dest.display());
            got.set(Ok(dest));
        }
        Err(e) => {
            warn!("uv {VERSION}: couldn't fetch it: {e}");
            if !had {
                got.set(Err(format!("couldn't fetch it: {e}")));
            }
        }
    });
    uv
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fetch::tests::tar_gz;

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mbn-uv-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A stand-in for Astral's archive in `d`, as a `file://` source with its sha-256.
    fn stand_in(d: &Path, body: &[u8]) -> Source {
        let file = d.join("uv-aarch64-apple-darwin.tar.gz");
        std::fs::write(
            &file,
            tar_gz(&[("uv-aarch64-apple-darwin/uvx", b"uvx", 0o755), ("uv-aarch64-apple-darwin/uv", body, 0o755)], &[]),
        )
        .unwrap();
        Source { url: format!("file://{}", file.display()), sha256: fetch::sha256_hex(&std::fs::read(&file).unwrap()) }
    }

    #[test]
    fn every_platform_has_a_pin_and_this_one_is_github_s() {
        for (target, sha) in PINS {
            assert!(sha.len() == 64 && sha.chars().all(|c| c.is_ascii_hexdigit()), "{target}");
        }
        let here = Source::here().unwrap();
        assert!(here.url.starts_with("https://github.com/astral-sh/uv/releases/download/0.13.5/uv-"), "{}", here.url);
        assert!(PINS.iter().any(|(t, sha)| here.url.ends_with(&format!("uv-{t}.tar.gz")) && here.sha256 == *sha));
        if cfg!(target_os = "linux") {
            assert!(here.url.ends_with("-unknown-linux-musl.tar.gz"), "musl's, which NixOS runs");
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_uv_is_the_app_bundles_else_the_nodes_own_and_never_paths() {
        let d = scratch("find");
        let home = d.join("home");
        // a person's own uv, where Astral's installer puts it and on PATH: never the node's
        std::fs::create_dir_all(home.join(".local/bin")).unwrap();
        std::fs::write(home.join(".local/bin/uv"), "a person's").unwrap();
        let exe = d.join("bin/pointman-node");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, "node").unwrap();
        std::fs::write(d.join("bin/uv"), "beside, not in a bundle").unwrap();
        assert_eq!(find(Some(&exe), &home), None);
        // the node's own
        let ours = ours_in(&home);
        assert_eq!(ours, home.join(".local/share/message-board/bin/uv"));
        std::fs::create_dir_all(ours.parent().unwrap()).unwrap();
        std::fs::write(&ours, "the node's").unwrap();
        assert_eq!(find(Some(&exe), &home), Some(ours.clone()));
        assert_eq!(find(None, &home), Some(ours.clone()));
        // the app's: beside the node in Pointman.app/Contents/MacOS, found through a link to it too
        let macos = d.join("Pointman.app/Contents/MacOS");
        std::fs::create_dir_all(&macos).unwrap();
        std::fs::write(macos.join("pointman-node"), "node").unwrap();
        let app_exe = macos.join("pointman-node");
        assert_eq!(find(Some(&app_exe), &home), Some(ours.clone()), "a bundle without its uv: the node's own");
        std::fs::write(macos.join("uv"), "the app's").unwrap();
        let bundled = std::fs::canonicalize(macos.join("uv")).unwrap();
        assert_eq!(find(Some(&app_exe), &home), Some(bundled.clone()));
        let link = d.join("pointman");
        std::os::unix::fs::symlink(&app_exe, &link).unwrap();
        assert_eq!(find(Some(&link), &home), Some(bundled));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn its_uv_is_fetched_checked_and_stamped_once_per_archive() {
        let d = scratch("ensure");
        let dest = ours_in(&d.join("home"));
        let source = stand_in(&d, b"#!/bin/sh\necho uv 0.13.5");
        assert_eq!(ensure(&source, &dest), Ok(true));
        assert_eq!(std::fs::read(&dest).unwrap(), b"#!/bin/sh\necho uv 0.13.5");
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&dest).unwrap().permissions().mode() & 0o777, 0o755);
        assert_eq!(std::fs::read_to_string(stamp(&dest)).unwrap(), source.sha256);
        // the same archive: nothing fetched (the stand-in can go)
        std::fs::remove_file(source.url.strip_prefix("file://").unwrap()).unwrap();
        assert_eq!(ensure(&source, &dest), Ok(false));
        // another pin's: fetched over it
        let newer = stand_in(&d, b"#!/bin/sh\necho uv 0.14.0");
        assert_eq!(ensure(&newer, &dest), Ok(true));
        assert_eq!(std::fs::read(&dest).unwrap(), b"#!/bin/sh\necho uv 0.14.0");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn an_archive_that_isnt_the_pins_is_never_unpacked() {
        let d = scratch("mismatch");
        let dest = ours_in(&d.join("home"));
        let mut source = stand_in(&d, b"uv");
        let got = std::mem::replace(&mut source.sha256, "0".repeat(64));
        let err = ensure(&source, &dest).unwrap_err();
        assert_eq!(err, format!("{}'s sha-256 is {got}, not {}: not used", source.url, "0".repeat(64)));
        assert!(!dest.exists() && !stamp(&dest).exists());
        // init's and upgrade's line says so
        let line = place(&Ok(source), &d.join("home"), None).unwrap_err();
        assert_eq!(line, format!("uv 0.13.5: couldn't fetch it: {err}"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn init_and_upgrade_place_it_and_say_so() {
        let d = scratch("place");
        let home = d.join("home");
        let source = Ok(stand_in(&d, b"uv"));
        let ours = ours_in(&home);
        assert_eq!(place(&source, &home, None), Ok(format!("uv 0.13.5 → {}", ours.display())));
        assert!(ours.is_file());
        assert_eq!(place(&source, &home, None), Ok("uv 0.13.5: up to date".into()));
        assert_eq!(
            place(&Err("there's no uv for riscv64-linux".into()), &d.join("other"), None),
            Err("uv: there's no uv for riscv64-linux, so Python extensions can't run here".into())
        );
        // the app's node has its own in its bundle, and fetches none
        let macos = d.join("Pointman.app/Contents/MacOS");
        std::fs::create_dir_all(&macos).unwrap();
        std::fs::write(macos.join("pointman-node"), "node").unwrap();
        std::fs::write(macos.join("uv"), "the app's").unwrap();
        let elsewhere = d.join("elsewhere");
        let said = place(&source, &elsewhere, Some(&macos.join("pointman-node"))).unwrap();
        assert!(said.starts_with("uv: the Pointman app's, ") && said.ends_with("Contents/MacOS/uv"), "{said}");
        assert!(!ours_in(&elsewhere).exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_node_fetches_a_missing_uv_at_its_start_in_the_background() {
        let d = scratch("start");
        let home = d.join("home");
        let ours = ours_in(&home);
        // a test's node never fetches
        let uv = at_start(&home, None, false, Ok(stand_in(&d, b"uv")));
        assert_eq!(uv.get(), Err(format!("{} isn't there", ours.display())));
        assert!(!ours.exists());
        // the machine's: fetched, and its extensions find it once it's in
        let uv = at_start(&home, None, true, Ok(stand_in(&d, b"uv")));
        let start = std::time::Instant::now();
        while uv.get().is_err() && start.elapsed() < std::time::Duration::from_secs(10) {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(uv.get(), Ok(ours.clone()));
        // one that can't be fetched says why
        let other = d.join("other");
        let mut bad = stand_in(&d, b"uv");
        bad.url = format!("file://{}", d.join("gone.tar.gz").display());
        let uv = at_start(&other, None, true, Ok(bad));
        let start = std::time::Instant::now();
        while !uv.get().is_err_and(|e| e.starts_with("couldn't fetch it: "))
            && start.elapsed() < std::time::Duration::from_secs(10)
        {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let why = uv.get().unwrap_err();
        assert!(why.starts_with("couldn't fetch it: file://") && why.contains("gone.tar.gz"), "{why}");
        let _ = std::fs::remove_dir_all(&d);
    }
}
