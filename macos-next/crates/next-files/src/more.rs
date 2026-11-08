//! The file page's More menu, as the Mac app has it (AssetDetailView.swift:385-421): Save As…, Open in Browser, Copy
//! Link (and Copy Link at the playhead's moment on a video or audio file), Copy Path, and Render a Fresh Preview on a
//! Resolve timeline or Republish from the Mac on a file the Mac published. Each is an action (files.save_as, …) and a
//! row in the page's More menu.
//!
//! Not here: Quick Look (the page's viewer is Quick Look's already, `native`) and Open in New Window (Pointman Next has
//! no file windows). Share… and Delete… are buttons of their own beside More (`share`).

use next_board::FileVersion;

/// One of the More menu's rows, in the Mac menu's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum More {
    SaveAs,
    OpenInBrowser,
    CopyLink,
    CopyLinkAt,
    CopyPath,
    Render,
    Republish,
}

impl More {
    pub const ALL: [More; 7] = [
        More::SaveAs,
        More::OpenInBrowser,
        More::CopyLink,
        More::CopyLinkAt,
        More::CopyPath,
        More::Render,
        More::Republish,
    ];

    /// Its action, as Jump To and the menus have it.
    pub fn action(self) -> &'static str {
        match self {
            More::SaveAs => "files.save_as",
            More::OpenInBrowser => "files.open_in_browser",
            More::CopyLink => "files.copy_link",
            More::CopyLinkAt => "files.copy_link_at",
            More::CopyPath => "files.copy_path",
            More::Render => "files.render",
            More::Republish => "files.republish",
        }
    }

    /// Its action's name in Jump To and the menus.
    pub fn title(self) -> &'static str {
        match self {
            More::SaveAs => "Save As…",
            More::OpenInBrowser => "Open in Browser",
            More::CopyLink => "Copy Link to the File",
            More::CopyLinkAt => "Copy Link at the Playhead",
            More::CopyPath => "Copy Path",
            More::Render => "Render a Fresh Preview",
            More::Republish => "Republish from the Mac",
        }
    }

    /// Its row's accessibility node.
    pub fn node(self) -> u64 {
        match self {
            More::SaveAs => crate::A_SAVE_AS,
            More::OpenInBrowser => crate::A_OPEN_IN_BROWSER,
            More::CopyLink => crate::A_COPY_LINK,
            More::CopyLinkAt => crate::A_COPY_LINK_AT,
            More::CopyPath => crate::A_COPY_PATH,
            More::Render => crate::A_RENDER,
            More::Republish => crate::A_REPUBLISH,
        }
    }

    pub fn of_action(id: &str) -> Option<More> {
        More::ALL.into_iter().find(|m| m.action() == id)
    }

    pub fn of_node(id: u64) -> Option<More> {
        More::ALL.into_iter().find(|m| m.node() == id)
    }
}

/// A typed id's number, as the board's links carry it ("file_9001" is 9001); one that isn't as it is.
fn number(id: &str) -> &str {
    match id.split_once('_') {
        Some((_, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => n,
        _ => id,
    }
}

/// A link to a file, at a version and a moment past half a second (Swift's `AppModel.link(asset:version:time:)`):
/// `pointman://asset/9001?v=9102&t=83.4`. Pasted in a post, agents get the file (and the moment) with it.
pub fn link(file: &str, version: Option<&str>, time: Option<f64>) -> String {
    let mut q = vec![];
    if let Some(v) = version {
        q.push(format!("v={}", number(v)));
    }
    if let Some(t) = time.filter(|t| t.is_finite() && *t > 0.5) {
        q.push(format!("t={t:.1}"));
    }
    let base = format!("pointman://asset/{}", number(file));
    if q.is_empty() { base } else { format!("{base}?{}", q.join("&")) }
}

/// A timeline version's name in Resolve (its `timeline`'s `name`), for Render a Fresh Preview.
pub fn timeline_name(v: &FileVersion) -> Option<String> {
    let t = serde_json::to_value(v.timeline.as_option()?).ok()?;
    t.get("name")?.as_str().filter(|n| !n.is_empty()).map(str::to_string)
}

/// Whether the Mac can publish the file again from where it came: not one Resolve rendered or the board made.
pub fn republishable(path: &str) -> bool {
    !path.starts_with("resolve/") && !path.starts_with("board/")
}

/// A request's words, with " (when it's back online)" when the Mac's offline, as Swift's `request` says it.
pub fn said(words: &str, mac_online: bool) -> String {
    if mac_online { words.to_string() } else { format!("{words} (when it's back online)") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_names_the_file_its_version_and_a_moment_past_half_a_second() {
        assert_eq!(link("file_9001", None, None), "pointman://asset/9001");
        assert_eq!(link("file_9001", Some("ver_9102"), None), "pointman://asset/9001?v=9102");
        assert_eq!(link("file_9002", Some("ver_9201"), Some(83.44)), "pointman://asset/9002?v=9201&t=83.4");
        assert_eq!(link("file_9002", None, Some(0.5)), "pointman://asset/9002", "half a second: no moment");
        assert_eq!(link("file_9002", None, Some(f64::NAN)), "pointman://asset/9002", "nor one the player can't seek to");
        assert_eq!(link("file_9002", None, Some(12.0)), "pointman://asset/9002?t=12.0");
        assert_eq!(link("abc", Some("v2"), None), "pointman://asset/abc?v=v2", "an id that isn't typed, as it is");
    }

    #[test]
    fn each_row_is_an_action_and_a_node_of_its_own() {
        for m in More::ALL {
            assert_eq!(More::of_action(m.action()), Some(m));
            assert_eq!(More::of_node(m.node()), Some(m));
            assert!(m.action().starts_with("files."));
        }
        let mut nodes: Vec<u64> = More::ALL.iter().map(|m| m.node()).collect();
        nodes.sort_unstable();
        nodes.dedup();
        assert_eq!(nodes.len(), 7);
    }

    #[test]
    fn what_the_mac_publishes_again_and_what_it_says() {
        assert!(republishable("renders/render.jpg"));
        assert!(!republishable("resolve/Edit 3.mov") && !republishable("board/upload.png"));
        assert_eq!(said("Asked the Mac to republish", true), "Asked the Mac to republish");
        assert_eq!(said("Render queued on the Mac", false), "Render queued on the Mac (when it's back online)");
    }
}
