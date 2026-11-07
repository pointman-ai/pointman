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
        if let Some(n) = source.or_else(|| v.renditions.first().map(|r| r.size)) {
            if !out.contains(&n) {
                out.push(n);
            }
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

#[cfg(test)]
mod tests {
    use super::*;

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
