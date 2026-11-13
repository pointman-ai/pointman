//! Show in Finder (LocalFiles.swift). A board file's path is relative to the watched folder of the machine that shared
//! it, and core keeps that folder (GetFolder's `root`, from the list the Mac's node last sent). The file here is
//! root/path, offered only when it's there with one of its versions' sizes (no hashing): ⇧F on a selected post
//! (post.show_in_finder) and on the file's page (files.show_in_finder). Another machine's root isn't found here.
//!
//! Finder is opened by `reveal`; a test records instead (`record_reveals`), as keys-smoke's LocalFiles.reveal does.

use std::cell::RefCell;
use std::path::{Component, Path, PathBuf};

use next_board::{Board, File};

thread_local! {
    /// what's been shown in Finder while recording (a test's), else None: Finder opens
    static REVEALED: RefCell<Option<Vec<PathBuf>>> = const { RefCell::new(None) };
    /// what ~ is in core's root, when a test has its own folder for it
    static HOME: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// From now on (on this thread) `reveal` records, and Finder is never opened: what's been revealed is `revealed()`.
/// Started over each time.
pub fn record_reveals() {
    REVEALED.with(|r| *r.borrow_mut() = Some(vec![]));
}

/// What's been shown in Finder since `record_reveals`.
pub fn revealed() -> Vec<PathBuf> {
    REVEALED.with(|r| r.borrow().clone().unwrap_or_default())
}

/// What ~ is in core's root (on this thread): a test's own folder, None for your home.
pub fn set_home(home: Option<PathBuf>) {
    HOME.with(|h| *h.borrow_mut() = home);
}

fn home() -> PathBuf {
    HOME.with(|h| h.borrow().clone()).or_else(|| std::env::var_os("HOME").map(PathBuf::from)).unwrap_or_default()
}

/// root/path on this Mac: `root` as core has it (~ is your home), `path` a file's, under it. None for a path that would
/// leave the folder (.., or a full path of its own), none at all, or a root that isn't a full path.
pub fn place(path: &str, root: &str, home: &Path) -> Option<PathBuf> {
    let base = if root == "~" {
        home.to_path_buf()
    } else if let Some(rest) = root.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(root)
    };
    if !base.is_absolute() || path.is_empty() || path.starts_with('/') || path.starts_with('~') {
        return None;
    }
    let rel = Path::new(path);
    if !rel.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir)) {
        return None;
    }
    Some(base.join(rel))
}

/// Whether `p` is a file here (not a folder or a link) of one of `sizes`; any size when none is known.
pub fn present(p: &Path, sizes: &[i64]) -> bool {
    let Ok(m) = std::fs::symlink_metadata(p) else { return false };
    m.file_type().is_file() && (sizes.is_empty() || sizes.contains(&(m.len() as i64)))
}

/// The sizes a file had as shared: each version's, as its machine read it (`source.size`), or its original's (its first
/// rendition) when it was shared as it is.
pub fn sizes(f: &File) -> Vec<i64> {
    use buffa_types::google::protobuf::__buffa::oneof::value::Kind;
    let mut out = vec![];
    for v in f.versions.iter().chain(f.latest.as_option()) {
        let source = v.source.as_option().and_then(|s| s.fields.get("size")).and_then(|v| match &v.kind {
            Some(Kind::NumberValue(n)) => Some(*n as i64),
            Some(Kind::StringValue(s)) => s.parse().ok(),
            _ => None,
        });
        if let Some(n) = source.or_else(|| v.renditions.first().map(|r| r.size))
            && !out.contains(&n)
        {
            out.push(n);
        }
    }
    out
}

/// Where file `f` is on this Mac, if it's there: under the watched folder core says, with one of its sizes.
pub fn find(board: &dyn Board, f: &File) -> Option<PathBuf> {
    let root = board.folder("").and_then(|r| r.root).filter(|r| !r.is_empty())?;
    let p = place(&f.path, &root, &home())?;
    present(&p, &sizes(f)).then_some(p)
}

/// Shows `p` in Finder, selected (or records it, while recording): false when it isn't there.
pub fn reveal(p: &Path) -> bool {
    let recorded = REVEALED.with(|r| {
        r.borrow_mut().as_mut().map(|seen| {
            seen.push(p.to_path_buf());
        })
    });
    recorded.is_some() || crate::native::reveal(p)
}

/// VEL-120: where Show in Finder puts a file that isn't on this Mac yet, as a browser's download: ~/Downloads.
pub fn downloads() -> PathBuf {
    home().join("Downloads")
}

/// VEL-120: where Copy keeps a file under its own name for the clipboard (the board's bytes are kept by their hash, in
/// `offline`): a folder of its own for each, by `key` (its hash), so its name is the file's as it is.
pub fn named_dir(key: &str) -> PathBuf {
    let key: String = key.chars().filter(|c| c.is_ascii_alphanumeric()).take(64).collect();
    let key = if key.is_empty() { "file".to_string() } else { key };
    home().join("Library/Application Support/Pointman Next/named").join(key)
}

/// VEL-120: `src` (a file's bytes on this Mac) as `name` in `dir`. A file there already with the same bytes is used as
/// it is; else it's copied in under the first name no other file has ("render 2.jpg", as a browser numbers a download),
/// written aside and moved in, so a half file never shows. Where it is.
pub fn place_copy(dir: &Path, name: &str, src: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let name = safe_name(name);
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() => (stem.to_string(), format!(".{ext}")),
        _ => (name.clone(), String::new()),
    };
    for n in 1..1000 {
        let candidate = if n == 1 { name.clone() } else { format!("{stem} {n}{ext}") };
        let at = dir.join(&candidate);
        match std::fs::symlink_metadata(&at) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let part = dir.join(format!(".{candidate}.{}.part", std::process::id()));
                std::fs::copy(src, &part)?;
                if let Err(e) = std::fs::rename(&part, &at) {
                    let _ = std::fs::remove_file(&part);
                    return Err(e);
                }
                return Ok(at);
            }
            Err(e) => return Err(e),
            Ok(m) if m.file_type().is_file() && same_bytes(&at, src)? => return Ok(at),
            Ok(_) => {}
        }
    }
    Err(std::io::Error::other("no free name for the file"))
}

/// A file's name as a name in a folder: its last part, no slash or colon, not hidden; "file" when nothing's left.
fn safe_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let clean: String = last.chars().map(|c| if c == ':' || c.is_control() { '-' } else { c }).collect();
    let clean = clean.trim().trim_start_matches('.').trim().to_string();
    if clean.is_empty() { "file".into() } else { clean }
}

/// Whether two files have the same bytes: their sizes, then their bytes a piece at a time.
fn same_bytes(a: &Path, b: &Path) -> std::io::Result<bool> {
    use std::io::Read;
    if std::fs::metadata(a)?.len() != std::fs::metadata(b)?.len() {
        return Ok(false);
    }
    let (mut x, mut y) = (std::fs::File::open(a)?, std::fs::File::open(b)?);
    let (mut bx, mut by) = (vec![0u8; 64 * 1024], vec![0u8; 64 * 1024]);
    loop {
        let n = x.read(&mut bx)?;
        if n == 0 {
            return Ok(true);
        }
        y.read_exact(&mut by[..n])?;
        if bx[..n] != by[..n] {
            return Ok(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// VEL-120: a download goes in under its own name; the same file again is the one there; another file of that name
    /// goes in as "name 2"; a name with a path or a leading dot is made a plain one.
    #[test]
    fn a_copy_goes_in_under_its_name_reusing_only_the_same_bytes() {
        let dir = std::env::temp_dir().join(format!("next-files-place-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let src = std::env::temp_dir().join(format!("next-files-place-src-{}", std::process::id()));
        std::fs::create_dir_all(&src).unwrap();
        let (a, b) = (src.join("a"), src.join("b"));
        std::fs::write(&a, b"render one").unwrap();
        std::fs::write(&b, b"render two").unwrap();
        let downloads = dir.join("Downloads");
        let first = place_copy(&downloads, "render.jpg", &a).unwrap();
        assert_eq!(first, downloads.join("render.jpg"));
        assert_eq!(std::fs::read(&first).unwrap(), b"render one");
        assert_eq!(place_copy(&downloads, "render.jpg", &a).unwrap(), first, "the same bytes: the one there");
        let second = place_copy(&downloads, "render.jpg", &b).unwrap();
        assert_eq!(second, downloads.join("render 2.jpg"), "another file of that name");
        assert_eq!(std::fs::read(&first).unwrap(), b"render one", "not written over");
        assert_eq!(place_copy(&downloads, "render.jpg", &b).unwrap(), second, "and that one found again");
        assert_eq!(place_copy(&downloads, "../../.hidden/notes", &a).unwrap(), downloads.join("notes"));
        assert_eq!(place_copy(&downloads, ".env", &a).unwrap(), downloads.join("env"));
        assert_eq!(place_copy(&downloads, "", &a).unwrap(), downloads.join("file"));
        let left: Vec<_> = std::fs::read_dir(&downloads).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string()).collect();
        assert!(!left.iter().any(|n| n.ends_with(".part")), "no half file left: {left:?}");
        assert!(named_dir("ab12/../..").ends_with("named/ab12"), "a key is a plain name");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&src);
    }

    #[test]
    fn root_and_path_under_a_full_root_and_under_home() {
        let home = Path::new("/Users/you");
        let want = Some(PathBuf::from("/Users/you/youtube/eng/publish/captions.srt"));
        assert_eq!(place("eng/publish/captions.srt", "/Users/you/youtube", home), want);
        assert_eq!(place("eng/publish/captions.srt", "~/youtube", home), want);
        assert_eq!(place("youtube/eng/publish/captions.srt", "~", home), want);
    }

    #[test]
    fn a_path_that_leaves_the_folder_or_a_root_that_isnt_full_is_refused() {
        let home = Path::new("/Users/you");
        for p in ["../secret.txt", "eng/../../secret.txt", "/etc/hosts", "~/secret.txt", ""] {
            assert_eq!(place(p, "~/youtube", home), None, "{p}");
        }
        assert_eq!(place("a.srt", "youtube", home), None);
        assert_eq!(place("a.srt", "~james/youtube", home), None);
    }

    #[test]
    fn there_with_one_of_its_sizes_not_another_missing_or_a_folder() {
        let dir = std::env::temp_dir().join(format!("next-files-local-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("captions.srt");
        std::fs::write(&file, b"12345").unwrap();
        assert!(present(&file, &[5]) && present(&file, &[1, 5]) && present(&file, &[]));
        assert!(!present(&file, &[6]) && !present(&dir.join("gone.srt"), &[5]) && !present(&dir, &[]));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
