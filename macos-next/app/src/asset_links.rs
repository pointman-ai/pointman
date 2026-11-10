//! A file link tapped in a post (VEL-84): `pointman://asset/2610?v=70&t=12.5` opens the file in a panel beside the
//! thread, as the Mac app's do (Navigator.open's `.asset`, MB-737; task_panels.rs's `open_file_panel`), at that version,
//! a video or audio at that moment once its player has it (next-files' asset_link.rs). A panel needs the window, so the
//! link waits for the frame, as a task ref's card does.
//!
//! A child module of root.rs, so it reaches the window's own fields.

use gpui::{Context, Window};

use super::Root;

/// A file link: its file, version and moment.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct At {
    pub file: String,
    pub version: Option<String>,
    pub seek: Option<f64>,
}

impl Root {
    /// The file's panel, as the frame draws.
    pub(super) fn open_asset(&mut self, file: &str, version: Option<String>, seek: Option<f64>, cx: &mut Context<Self>) {
        self.asset_at = Some(At { file: file.to_string(), version, seek });
        cx.notify();
    }

    /// The frame: a file link waiting, opened in its panel (one already showing the file comes forward at the version).
    pub(super) fn open_asset_waiting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(at) = self.asset_at.take()
            && self.open_file_panel(&at.file, at.version, at.seek, None, window, cx).is_none()
        {
            self.status = "Couldn't open that file".into();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::panels::{self, task_panels::Card};
    use super::*;

    /// A file link in a post opens the file in a panel beside the thread, at the version it names; another link to it,
    /// with a moment, brings the same panel forward, the moment waiting for its player.
    #[gpui::test]
    fn an_asset_link_opens_its_file_in_a_panel_at_its_version(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let (root, cx) = cx.add_window_view(|window, cx| Root::new(next_board::fixture(), next_theme::settings::Settings::default(), window, cx));
        let panel = |cx: &mut gpui::VisualTestContext| {
            root.read_with(cx, |r, cx| {
                r.panels.held.values().find_map(|p| match p {
                    panels::Panel::Card(Card::File(v, _)) => {
                        Some((v.read(cx).file().map(|f| f.id.clone()), v.read(cx).shown_version().map(|v| v.id.clone())))
                    }
                    _ => None,
                })
            })
        };
        // tapped in a post: a thread is open
        root.update(cx, |r, cx| {
            r.open_link("pointman://thread/28818", cx);
        });
        cx.update(|window, cx| window.draw(cx).clear());
        root.update(cx, |r, cx| r.open_link("pointman://asset/9001?v=9101", cx));
        cx.update(|window, cx| window.draw(cx).clear());
        assert_eq!(panel(cx), Some((Some("file_9001".into()), Some("ver_9101".into()))), "its older version, as the link says");
        let count = root.read_with(cx, |r, _| r.panels.count());
        root.update(cx, |r, cx| r.open_link("pointman://asset/9001?t=12.5", cx));
        cx.update(|window, cx| window.draw(cx).clear());
        assert_eq!(root.read_with(cx, |r, _| r.panels.count()), count, "the same panel, forward");
        let seek = root.read_with(cx, |r, cx| {
            r.panels.held.values().find_map(|p| match p {
                panels::Panel::Card(Card::File(v, _)) => v.read(cx).seek_wanted().map(|s| (s.file.clone(), s.at)),
                _ => None,
            })
        });
        assert_eq!(seek, Some(("file_9001".to_string(), 12.5)), "the moment waits for its player");
        assert!(root.read_with(cx, |r, _| r.status.is_empty()), "no line saying it can't: {:?}", root.read_with(cx, |r, _| r.status.clone()));
    }

    /// `POINTMAN_NEXT_OPEN=asset-panel`, as main.rs opens it, for stills: a thread, and the link's panel beside it.
    #[gpui::test]
    fn asset_panel_opens_a_thread_with_a_file_links_panel(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            next_theme::install(cx, "day");
            next_ui::text_input::bind_keys(cx);
        });
        let (root, cx) = cx.add_window_view(|window, cx| Root::new(next_board::fixture(), next_theme::settings::Settings::default(), window, cx));
        let action = crate::opens_at_launch(Some("asset-panel")).expect("a value it knows");
        root.update_in(cx, |r, window, cx| assert!(crate::open_at_launch(r, action, window, cx)));
        cx.update(|window, cx| window.draw(cx).clear());
        assert!(root.read_with(cx, |r, _| r.current_thread()).is_some(), "a thread's open");
        let shown = root.read_with(cx, |r, cx| {
            r.panels.held.values().find_map(|p| match p {
                panels::Panel::Card(Card::File(v, _)) => v.read(cx).shown_version().map(|v| v.id.clone()),
                _ => None,
            })
        });
        assert_eq!(shown.as_deref(), Some("ver_9101"), "{}", crate::ASSET_PANEL_LINK);
    }
}
