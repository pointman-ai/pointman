//! What the node downloads for itself, so a machine needs nothing installed first (James, thread 13661 [14112]):
//! its own uv (uv.rs), and the harnesses' standalone builds and its own Node.js (harnesses.rs). Each over HTTPS with the
//! node's TLS (or from `file://`, for tests), checked against the sha-256 its vendor publishes or this source pins,
//! and unpacked from its .tar.gz without a `tar` on the machine.

use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256, Sha512};

/// How long one download may take: Codex's is ~100 MB, Claude Code's ~200 MB.
pub const WAIT: Duration = Duration::from_secs(600);

/// The most one download may be.
const LIMIT: u64 = 1 << 30;

/// A URL's bytes: `https://` (or `http://`) with the node's TLS, following redirects (GitHub's downloads), or a
/// `file://` path's (tests).
pub fn get(url: &str, timeout: Duration) -> Result<Vec<u8>, String> {
    if let Some(path) = url.strip_prefix("file://") {
        return std::fs::read(path).map_err(|e| format!("{url}: {e}"));
    }
    let mut config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(timeout))
        .user_agent(format!("pointman/{}", env!("CARGO_PKG_VERSION")));
    if url.starts_with("https://") {
        config = config.tls_config(crate::cli::api::tls().map_err(|e| e.to_string())?);
    }
    let mut r = config.build().new_agent().get(url).call().map_err(|e| format!("can't reach {url}: {e}"))?;
    let status = r.status().as_u16();
    if status != 200 {
        return Err(format!("{url} answered {status}"));
    }
    r.body_mut().with_config().limit(LIMIT).read_to_vec().map_err(|e| format!("{url}: {e}"))
}

/// [`get`], and its sha-256 checked: nothing comes back that isn't what was pinned or published.
pub fn get_checked(url: &str, sha256: &str, timeout: Duration) -> Result<Vec<u8>, String> {
    let bytes = get(url, timeout)?;
    let got = sha256_hex(&bytes);
    if !got.eq_ignore_ascii_case(sha256.trim()) {
        return Err(format!("{url}'s sha-256 is {got}, not {}: not used", sha256.trim()));
    }
    Ok(bytes)
}

/// [`get`], and its sha-512 checked, for a maker that publishes only that (Antigravity CLI's update manifest).
pub fn get_checked_sha512(url: &str, sha512: &str, timeout: Duration) -> Result<Vec<u8>, String> {
    let bytes = get(url, timeout)?;
    let got = format!("{:x}", Sha512::digest(&bytes));
    if !got.eq_ignore_ascii_case(sha512.trim()) {
        return Err(format!("{url}'s sha-512 is {got}, not {}: not used", sha512.trim()));
    }
    Ok(bytes)
}

/// A big download (Claude Code's ~270 MB build) straight into `dest`, mode 0755, hashed as it comes: renamed there
/// only when its sha-256 is `sha256`, and nothing left behind when it isn't.
pub fn save_checked(url: &str, sha256: &str, dest: &Path, timeout: Duration) -> Result<(), String> {
    if let Some(path) = url.strip_prefix("file://") {
        let bytes = std::fs::read(path).map_err(|e| format!("{url}: {e}"))?;
        let got = sha256_hex(&bytes);
        if !got.eq_ignore_ascii_case(sha256.trim()) {
            return Err(format!("{url}'s sha-256 is {got}, not {}: not used", sha256.trim()));
        }
        return write_program(&bytes, dest);
    }
    let mut config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(timeout))
        .user_agent(format!("pointman/{}", env!("CARGO_PKG_VERSION")));
    if url.starts_with("https://") {
        config = config.tls_config(crate::cli::api::tls().map_err(|e| e.to_string())?);
    }
    let r = config.build().new_agent().get(url).call().map_err(|e| format!("can't reach {url}: {e}"))?;
    let status = r.status().as_u16();
    if status != 200 {
        return Err(format!("{url} answered {status}"));
    }
    let body = r.into_body().into_with_config().limit(LIMIT).reader();
    write_streamed(body, dest, Some((url, sha256)))
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// A path in an archive with its first `strip` parts dropped, when what's left stays inside the folder it's
/// unpacked into: no `..`, nothing absolute. None for the folders that are stripped.
fn inside(path: &Path, strip: usize) -> Result<Option<PathBuf>, String> {
    let mut out = PathBuf::new();
    for c in path.components().skip(strip) {
        match c {
            Component::Normal(p) => out.push(p),
            Component::CurDir => {}
            _ => return Err(format!("{} would be outside the folder it's unpacked into", path.display())),
        }
    }
    Ok((!out.as_os_str().is_empty()).then_some(out))
}

/// One file from a .tar.gz, the first whose name (its path's last part) is `name`, as `dest` (mode 0755): written
/// beside it first and renamed over it, so a program running from `dest` never sees half of the new one.
pub fn unpack_file(tar_gz: &[u8], name: &str, dest: &Path) -> Result<(), String> {
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(tar_gz));
    let entries = archive.entries().map_err(|e| format!("not a .tar.gz: {e}"))?;
    for entry in entries {
        let mut entry = entry.map_err(|e| format!("reading the .tar.gz: {e}"))?;
        let path = entry.path().map_err(|e| e.to_string())?.into_owned();
        if !entry.header().entry_type().is_file() || path.file_name().is_none_or(|n| n != name) {
            continue;
        }
        // a quarter of a gigabyte for Codex: copied through, never held whole
        return write_streamed(&mut entry, dest, None);
    }
    Err(format!("the .tar.gz has no {name}"))
}

/// `bytes` as the program `dest`, mode 0755, by a rename from beside it (its folder made first).
pub fn write_program(bytes: &[u8], dest: &Path) -> Result<(), String> {
    write_streamed(bytes, dest, None)
}

/// What `from` reads, as the program `dest` (mode 0755): written beside it and renamed over it, and with `check`
/// ((its url, the sha-256 it must have)) only when it has it. Nothing is left beside it either way.
fn write_streamed(mut from: impl Read, dest: &Path, check: Option<(&str, &str)>) -> Result<(), String> {
    use std::io::Write;
    let dir = dest.parent().ok_or_else(|| format!("{} has no folder", dest.display()))?;
    std::fs::create_dir_all(dir).map_err(|e| format!("making {}: {e}", dir.display()))?;
    let name = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let new = dir.join(format!(".{name}.new-{}", std::process::id()));
    let written = (|| {
        let mut f = std::fs::File::create(&new).map_err(|e| format!("writing {}: {e}", new.display()))?;
        let (mut hash, mut buf) = (Sha256::new(), vec![0u8; 1 << 16]);
        loop {
            let n = match from.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(format!("reading it: {e}")),
            };
            hash.update(&buf[..n]);
            f.write_all(&buf[..n]).map_err(|e| format!("writing {}: {e}", new.display()))?;
        }
        if let Some((url, want)) = check {
            let got = format!("{:x}", hash.finalize());
            if !got.eq_ignore_ascii_case(want.trim()) {
                return Err(format!("{url}'s sha-256 is {got}, not {}: not used", want.trim()));
            }
        }
        f.sync_all().map_err(|e| format!("writing {}: {e}", new.display()))?;
        crate::compat::set_mode(&new, 0o755).map_err(|e| e.to_string())?;
        std::fs::rename(&new, dest).map_err(|e| format!("moving it to {}: {e}", dest.display()))
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    written
}

/// A whole .tar.gz into `dest` (made if it isn't there), the first `strip` parts of each path dropped (Node.js's
/// `node-v24.22.1-darwin-arm64/`), its files' modes and its links kept. Anything that would land outside `dest`
/// stops it.
pub fn unpack_all(tar_gz: &[u8], dest: &Path, strip: usize) -> Result<(), String> {
    std::fs::create_dir_all(dest).map_err(|e| format!("making {}: {e}", dest.display()))?;
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(tar_gz));
    archive.set_preserve_permissions(true);
    let entries = archive.entries().map_err(|e| format!("not a .tar.gz: {e}"))?;
    for entry in entries {
        let mut entry = entry.map_err(|e| format!("reading the .tar.gz: {e}"))?;
        let path = entry.path().map_err(|e| e.to_string())?.into_owned();
        let Some(rel) = inside(&path, strip)? else { continue };
        if let Some(link) = entry.link_name().map_err(|e| e.to_string())? {
            // a link points within what's unpacked: relative, and never above `dest`
            let up = rel.parent().map_or(0, |p| p.components().count());
            let climbs = link.components().filter(|c| matches!(c, Component::ParentDir)).count();
            if link.is_absolute() || climbs > up {
                return Err(format!("{} links outside the folder it's unpacked into", path.display()));
            }
        }
        let at = dest.join(&rel);
        if let Some(dir) = at.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("making {}: {e}", dir.display()))?;
        }
        entry.unpack(&at).map_err(|e| format!("unpacking {}: {e}", rel.display()))?;
    }
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A .tar.gz of `files` ((path, body, mode)) and `links` ((path, target)), as a vendor's release is.
    pub fn tar_gz(files: &[(&str, &[u8], u32)], links: &[(&str, &str)]) -> Vec<u8> {
        let mut b = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
        for (path, body, mode) in files {
            let mut h = tar::Header::new_gnu();
            h.set_size(body.len() as u64);
            h.set_mode(*mode);
            h.set_entry_type(tar::EntryType::Regular);
            b.append_data(&mut h, path, *body).unwrap();
        }
        for (path, target) in links {
            let mut h = tar::Header::new_gnu();
            h.set_entry_type(tar::EntryType::Symlink);
            h.set_size(0);
            h.set_mode(0o777);
            b.append_link(&mut h, path, target).unwrap();
        }
        b.into_inner().unwrap().finish().unwrap()
    }

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mbn-fetch-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_download_is_used_only_when_its_sha_256_is_what_was_pinned() {
        let d = scratch("sha");
        let file = d.join("uv.tar.gz");
        std::fs::write(&file, b"uv's release").unwrap();
        let url = format!("file://{}", file.display());
        let sha = sha256_hex(b"uv's release");
        assert_eq!(get_checked(&url, &sha, WAIT).unwrap(), b"uv's release");
        assert_eq!(get_checked(&url, &sha.to_uppercase(), WAIT).unwrap(), b"uv's release", "either case");
        let wrong = "0".repeat(64);
        assert_eq!(
            get_checked(&url, &wrong, WAIT).unwrap_err(),
            format!("{url}'s sha-256 is {sha}, not {wrong}: not used")
        );
        assert!(get(&format!("file://{}", d.join("gone").display()), WAIT).unwrap_err().contains("gone"));
        // straight to a file: there when it matches, and nothing at all when it doesn't
        let dest = d.join("bin/claude");
        save_checked(&url, &sha, &dest, WAIT).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"uv's release");
        let other = d.join("bin/other");
        assert!(save_checked(&url, &wrong, &other, WAIT).unwrap_err().ends_with("not used"));
        assert!(!other.exists());
        assert_eq!(std::fs::read_dir(d.join("bin")).unwrap().count(), 1, "no half-written file beside it");
        let mut from: &[u8] = b"streamed";
        write_streamed(&mut from, &other, Some(("stand-in", &wrong))).unwrap_err();
        assert!(!other.exists());
    }

    #[cfg(unix)]
    #[test]
    fn one_program_comes_out_of_a_release_s_tar_gz() {
        let d = scratch("one");
        let tgz = tar_gz(
            &[
                ("uv-aarch64-apple-darwin/uvx", b"uvx", 0o755),
                ("uv-aarch64-apple-darwin/uv", b"#!/bin/sh\necho uv", 0o755),
            ],
            &[],
        );
        let dest = d.join("bin/uv");
        unpack_file(&tgz, "uv", &dest).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"#!/bin/sh\necho uv");
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&dest).unwrap().permissions().mode() & 0o777, 0o755);
        // again over it: replaced, and nothing left beside it
        unpack_file(&tgz, "uvx", &dest).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"uvx");
        assert_eq!(std::fs::read_dir(d.join("bin")).unwrap().count(), 1);
        assert_eq!(unpack_file(&tgz, "codex", &dest).unwrap_err(), "the .tar.gz has no codex");
        assert!(unpack_file(b"not gzip", "uv", &dest).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_whole_tar_gz_unpacks_stripped_with_its_links_and_never_outside() {
        let d = scratch("all");
        let tgz = tar_gz(
            &[
                ("node-v24/bin/node", b"node", 0o755),
                ("node-v24/lib/node_modules/npm/bin/npm-cli.js", b"npm", 0o755),
                ("node-v24/README.md", b"read me", 0o644),
            ],
            &[("node-v24/bin/npm", "../lib/node_modules/npm/bin/npm-cli.js")],
        );
        let dest = d.join("node");
        unpack_all(&tgz, &dest, 1).unwrap();
        assert_eq!(std::fs::read(dest.join("bin/npm")).unwrap(), b"npm", "the link followed");
        assert!(std::fs::symlink_metadata(dest.join("bin/npm")).unwrap().file_type().is_symlink());
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(dest.join("bin/node")).unwrap().permissions().mode() & 0o777, 0o755);
        assert_eq!(std::fs::read(dest.join("README.md")).unwrap(), b"read me");

        let out = tar_gz(&[], &[("node-v24/bin/evil", "../../../etc/passwd")]);
        assert!(unpack_all(&out, &d.join("evil"), 1).unwrap_err().contains("links outside"));
        let abs = tar_gz(&[], &[("node-v24/bin/evil", "/etc/passwd")]);
        assert!(unpack_all(&abs, &d.join("abs"), 1).unwrap_err().contains("links outside"));
        assert!(inside(Path::new("a/../../b"), 1).is_err());
        assert_eq!(inside(Path::new("node-v24/"), 1).unwrap(), None);
    }
}
