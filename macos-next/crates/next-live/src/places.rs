//! Your folders on this Mac, as the app's launch names them (`keep_in`, from main.rs, with next-theme's
//! `settings::yours()`): the app's folder (`~/Library/Application Support/Pointman Next`: the offline copies, this Mac's
//! device mark) and its caches (`~/Library/Caches/Pointman Next`: images' copies). With none named (a test, in any
//! crate), both are scratch folders of this process's in the temp folder, so no test reads or writes yours (VEL-150).

use std::path::PathBuf;
use std::sync::OnceLock;

static NAMED: OnceLock<(PathBuf, PathBuf, Option<String>)> = OnceLock::new();

/// Names the app's folder and its caches folder, once, at launch before any board opens. `board`: the workspace they're
/// for (workspaces.rs's `folder`), when it isn't this Mac's first.
pub fn keep_in(folder: PathBuf, caches: PathBuf, board: Option<String>) {
    let _ = NAMED.set((folder, caches, board));
}

fn scratch() -> PathBuf {
    std::env::temp_dir().join(format!("pointman-next-unlaunched-{}", std::process::id()))
}

/// Whether a launch named the folders: only then is anything of a board kept in them (MB-1125, disk.rs).
pub(crate) fn named() -> bool {
    NAMED.get().is_some()
}

/// The app's folder the launch named, else the scratch one.
pub fn folder() -> PathBuf {
    NAMED.get().map(|n| n.0.clone()).unwrap_or_else(scratch)
}

/// The workspace the launch named them for; None: this Mac's first, or none named.
pub(crate) fn board() -> Option<String> {
    NAMED.get().and_then(|n| n.2.clone())
}

/// The caches folder the launch named, else the scratch one's `Caches`.
pub fn caches() -> PathBuf {
    NAMED.get().map(|n| n.1.clone()).unwrap_or_else(|| scratch().join("Caches"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn with_no_launch_the_folders_are_scratch_ones() {
        let home = std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Library");
        for (f, offline) in [(super::folder(), crate::media::Media::default().dir()), (super::caches(), super::caches())] {
            assert!(!f.starts_with(&home) && f.starts_with(std::env::temp_dir()), "{f:?}");
            assert!(!offline.starts_with(&home), "{offline:?}");
        }
        use crate::test_board::Here;
        assert_eq!(crate::test_board::ThisMac.folder(), super::folder(), "this Mac's device mark goes in the scratch folder too");
    }
}
