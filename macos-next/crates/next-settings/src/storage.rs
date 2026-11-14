//! Settings › Advanced › Storage: what Pointman Next keeps on this Mac, measured: its own folder (the settings file's,
//! where layouts.json, drafts.json and the downloads sit), and the images' copies and downloaded files the board keeps
//! (`Board::media_folders`, VEL-105). The view measures them on the background executor, never on the main thread.

use std::path::{Path, PathBuf};

/// A folder, measured: how much is in it and in how many files.
#[derive(Clone, Debug, PartialEq)]
pub struct Storage {
    pub folder: PathBuf,
    pub bytes: u64,
    pub files: u64,
}

/// Everything under `folder`, its folders' too; a link is counted as itself, not what it points at. A folder that
/// isn't there holds nothing.
pub fn measure(folder: &Path) -> Storage {
    let mut s = Storage { folder: folder.to_path_buf(), bytes: 0, files: 0 };
    let mut todo = vec![folder.to_path_buf()];
    while let Some(dir) = todo.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            let Ok(m) = std::fs::symlink_metadata(e.path()) else { continue };
            if m.is_dir() {
                todo.push(e.path());
            } else {
                s.bytes += m.len();
                s.files += 1;
            }
        }
    }
    s
}

/// A size as the Mac's Finder says it (1000 to a KB): "Zero KB", "532 bytes", "12 KB", "1.2 MB", "3.45 GB".
pub fn size_words(bytes: u64) -> String {
    let b = bytes as f64;
    match bytes {
        0 => "Zero KB".into(),
        1 => "1 byte".into(),
        n if n < 1_000 => format!("{n} bytes"),
        n if n < 1_000_000 => format!("{:.0} KB", b / 1e3),
        n if n < 1_000_000_000 => format!("{:.1} MB", b / 1e6),
        _ => format!("{:.2} GB", b / 1e9),
    }
}

impl Storage {
    /// "12 KB in 3 files"
    pub fn words(&self) -> String {
        format!("{} in {} file{}", size_words(self.bytes), self.files, if self.files == 1 { "" } else { "s" })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_measured_with_its_folders_and_a_missing_one_is_empty() {
        let dir = std::env::temp_dir().join(format!("next-settings-storage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("inner")).unwrap();
        std::fs::write(dir.join("settings.toml"), vec![b'a'; 1500]).unwrap();
        std::fs::write(dir.join("inner/drafts.json"), vec![b'b'; 500]).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("/usr", dir.join("link")).unwrap();
        let s = measure(&dir);
        #[cfg(unix)]
        let (bytes, files) = (2000 + std::fs::symlink_metadata(dir.join("link")).unwrap().len(), 3);
        #[cfg(not(unix))]
        let (bytes, files) = (2000, 2);
        assert_eq!((s.bytes, s.files), (bytes, files), "the link as itself, not /usr");
        assert_eq!(measure(&dir.join("nope")), Storage { folder: dir.join("nope"), bytes: 0, files: 0 });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sizes_read_as_the_finders() {
        assert_eq!(size_words(0), "Zero KB");
        assert_eq!(size_words(532), "532 bytes");
        assert_eq!(size_words(12_345), "12 KB");
        assert_eq!(size_words(1_234_567), "1.2 MB");
        assert_eq!(size_words(3_450_000_000), "3.45 GB");
        assert_eq!(Storage { folder: PathBuf::new(), bytes: 2000, files: 1 }.words(), "2 KB in 1 file");
    }
}
