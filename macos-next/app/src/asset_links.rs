//! A file link tapped in a post (VEL-84): `pointman://asset/2610?v=70&t=12.5` opens the file in Files at that version,
//! a video or audio at that moment once its player has it (next-files' asset_link.rs). Files' view is made as it's
//! first drawn: until then the file waits in `file_wanted`, and its version and moment here.
//!
//! A child module of root.rs, so it reaches the window's own fields.

use gpui::Context;

use super::{Place, Root};

/// A file link's version and moment, for its file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct At {
    pub file: String,
    pub version: Option<String>,
    pub seek: Option<f64>,
}

/// The version and moment kept for `file` (taken), or none when they're another file's.
pub fn at_for(kept: &mut Option<At>, file: &str) -> At {
    match kept.take() {
        Some(at) if at.file == file => at,
        _ => At { file: file.to_string(), ..Default::default() },
    }
}

impl Root {
    /// Files, at the file, its version and its moment.
    pub(super) fn open_asset(&mut self, file: &str, version: Option<String>, seek: Option<f64>, cx: &mut Context<Self>) {
        if self.place != Place::Files {
            self.open_place(Place::Files);
        }
        match self.files.clone() {
            Some(f) => f.update(cx, |f, cx| f.open_file_at(file, version, seek, cx)),
            None => {
                self.file_wanted = Some(file.to_string());
                self.asset_at = Some(At { file: file.to_string(), version, seek });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_links_version_and_moment_go_with_its_file_only() {
        let mut kept = Some(At { file: "file_7".into(), version: Some("ver_70".into()), seek: Some(3.) });
        assert_eq!(at_for(&mut kept, "file_8"), At { file: "file_8".into(), ..Default::default() }, "another file's");
        assert_eq!(kept, None, "taken either way");
        let mut kept = Some(At { file: "file_7".into(), version: Some("ver_70".into()), seek: Some(3.) });
        assert_eq!(at_for(&mut kept, "file_7").version.as_deref(), Some("ver_70"));
    }

    /// A file link in a post opens Files at the file and the version it names, its moment waiting for the player.
    #[gpui::test]
    fn an_asset_link_opens_files_at_its_file_and_version(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let (root, cx) = cx.add_window_view(|window, cx| Root::new(next_board::fixture(), next_theme::settings::Settings::default(), window, cx));
        root.update(cx, |r, cx| r.open_link("pointman://asset/9001?v=9101", cx));
        cx.update(|window, cx| window.draw(cx).clear());
        assert!(root.read_with(cx, |r, _| r.place == Place::Files), "Files is open");
        let files = root.read_with(cx, |r, _| r.files_view()).expect("Files was made");
        let (file, version) = files.read_with(cx, |f, _| (f.file().map(|f| f.id.clone()), f.shown_version().map(|v| v.id.clone())));
        assert_eq!((file.as_deref(), version.as_deref()), (Some("file_9001"), Some("ver_9101")), "its older version, as the link says");
        // once Files is there: a video at a moment
        root.update(cx, |r, cx| r.open_link("pointman://asset/9002?t=12.5", cx));
        let (file, seek) = files.read_with(cx, |f, _| (f.file().map(|f| f.id.clone()), f.seek_wanted().map(|s| (s.file.clone(), s.at))));
        assert_eq!(file.as_deref(), Some("file_9002"));
        assert_eq!(seek, Some(("file_9002".to_string(), 12.5)), "the moment waits for its player");
        assert!(root.read_with(cx, |r, _| r.status.is_empty()), "no line saying it can't");
    }
}
