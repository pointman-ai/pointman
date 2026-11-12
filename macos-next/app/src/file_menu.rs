//! A file tile's own menu (VEL-102), as the Mac app's attachment menu (MessageViews.swift:639), with what Next has of it:
//! Open as Panel (the file beside the thread, as a click on the tile opens it), Copy Link (`pointman://asset/<n>?v=<n>`,
//! Swift's AppModel.link), and Show in Finder while the file is on this Mac too. It opens on a right-click on the tile
//! and from VoiceOver's Show Menu on its node, drawn and keyed as a post's menu is (post_menu.rs's `open_items_menu`).
//! Open as Panel on a page opens it as an artifact (artifact.rs). Not in Next yet: Open in New Window (a file's own
//! window) and Show in Call.
//!
//! A child module of root.rs, so it reaches the window's own fields.

use gpui::{ClipboardItem, Context, EntityId};

use super::Root;
use super::panels::Panel;
use super::post_menu::{Item, MenuCall, Run, item};

/// The menu's titles, in Swift's order, for a file on this Mac (`local`) or not.
#[cfg(test)]
pub(crate) fn titles(local: bool) -> Vec<&'static str> {
    let mut t = vec!["Open as Panel", "Copy Link"];
    if local {
        t.push("Show in Finder");
    }
    t
}

impl Root {
    /// The thread whose posts the posts view `view` shows: the window's open one while the window has the view, else
    /// that of the thread panel holding it now (a split leaves the window's view in the panel it was in).
    pub(crate) fn thread_of_view(&self, view: EntityId) -> Option<String> {
        if self.posts_view.as_ref().is_some_and(|v| v.entity_id() == view) {
            return self.current_thread();
        }
        self.panels.held.values().find_map(|h| match h {
            Panel::Thread(Some(s)) if s.posts_view.as_ref().is_some_and(|v| v.entity_id() == view) => s.thread.clone(),
            _ => None,
        })
    }

    /// A file tile's `FileMenu` from the posts of `thread`: its menu there.
    pub(crate) fn file_menu_event(&mut self, e: next_posts::PostEvent, thread: Option<String>, cx: &mut Context<Self>) {
        let next_posts::PostEvent::FileMenu { post, file, version, page, at } = e else { return };
        let Some(thread) = thread.or_else(|| self.current_thread()) else { return };
        let local = {
            let b = self.board.borrow();
            b.file(&file).and_then(|f| next_files::local::find(&*b, &f))
        };
        let items = self.file_menu_items(&thread, &file, version, page, local);
        self.open_items_menu(&thread, &post, at, items, cx);
    }

    fn file_menu_items(&self, thread: &str, file: &str, version: Option<String>, page: bool, local: Option<std::path::PathBuf>) -> Vec<Item> {
        let mut items = vec![];
        let (f, v, t) = (file.to_string(), version.clone(), thread.to_string());
        // beside the thread: a page live, as an artifact (its newest version), else the file at its post's version
        items.push(item(
            "Open as Panel",
            Run::Call(MenuCall::new(move |r, w, cx| {
                if page {
                    r.open_artifact(&f, Some(t.clone()), w, cx);
                } else {
                    r.open_post_file(&f, v.clone(), Some(t.clone()), cx);
                }
            })),
        ));
        let link = next_files::more::link(file, version.as_deref(), None);
        items.push(item(
            "Copy Link",
            Run::Call(MenuCall::new(move |r, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(link.clone()));
                r.status = "Copied the file's link".into();
                cx.notify();
            })),
        ));
        if let Some(path) = local {
            items.push(item(
                "Show in Finder",
                Run::Call(MenuCall::new(move |r, _, cx| {
                    if !next_files::local::reveal(&path) {
                        r.status = "That file isn't on this Mac".into();
                        cx.notify();
                    }
                })),
            ));
        }
        items
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::root::post_menu::A_POST_MENU;
    use crate::root::post_writes::tests::{draw, emit, status, window};
    use gpui::{VisualTestContext, px};
    use next_ui::a11y::Screen;
    use next_ui::accesskit::{Action as A11yAction, ActionRequest, NodeId, TreeId};

    #[test]
    fn the_menu_is_swifts_with_what_next_has() {
        assert_eq!(titles(false), ["Open as Panel", "Copy Link"]);
        assert_eq!(titles(true), ["Open as Panel", "Copy Link", "Show in Finder"], "on this Mac too");
    }

    fn labels(root: &gpui::Entity<Root>, cx: &mut VisualTestContext) -> Vec<String> {
        let tree = root.read_with(cx, |r, cx| r.fragment(cx));
        let Some(m) = tree.nodes.iter().find(|(id, _)| id.0 == A_POST_MENU).map(|(_, n)| n.clone()) else { return vec![] };
        m.children().iter().filter_map(|c| tree.nodes.iter().find(|(id, _)| id == c)).map(|(_, n)| n.label().unwrap_or_default().to_string()).collect()
    }

    /// A file tile's right-click opens its own menu, not its post's, and Copy Link copies the file's link at the version
    /// its post attached (Swift's AppModel.link).
    #[gpui::test]
    fn a_file_tiles_menu_is_its_own_and_copy_link_copies_its_link(cx: &mut gpui::TestAppContext) {
        let (root, cx, _, _, decision) = window(cx);
        let at = gpui::point(px(200.), px(150.));
        emit(&root, cx, next_posts::PostEvent::FileMenu { post: decision, file: "file_9001".into(), version: Some("ver_9101".into()), page: false, at });
        assert_eq!(labels(&root, cx), titles(false), "the file's items, in Swift's order");
        let ix = labels(&root, cx).iter().position(|l| l == "Copy Link").unwrap();
        let req = ActionRequest { action: A11yAction::Click, target_tree: TreeId::ROOT, target_node: NodeId(A_POST_MENU + 1 + ix as u64), data: None };
        assert!(root.update(cx, |r, cx| Screen::act(r, &req, cx)));
        draw(cx);
        let clip = cx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
        assert_eq!(clip.as_deref(), Some(next_files::more::link("file_9001", Some("ver_9101"), None).as_str()));
        assert_eq!(status(&root, cx), "Copied the file's link");
    }
}
