//! A file's picture in a post's tile (VEL-102), as Swift's FileStill draws it: the board's own bytes for it where it
//! holds them (the fixture's), else the picture of the version the post attached (the image, else a poster or a
//! thumbnail), fetched as a copy at the tile's size (`Board::media_sized`: the server's `?w=` copy, never the whole
//! file where the server makes copies). A tile whose copy isn't in yet draws as waiting; the board says when it's in
//! (its version moves, and the posts are drawn again), and the tile asks again as it draws.
//!
//! The rendition comes from the thread's linked summary of the file (core sends each file's renditions there, a summary
//! for each version a post pinned), else, when the summary has none (the fixture's), from the file as the board has it.

use std::path::PathBuf;
use std::sync::Arc;

use next_board::Rendition;

use crate::ctx::PostCtx;

/// The most pixels on its long side a tile in a strip of files asks for (FileStill's `maxPixel: 320` in Swift's tiles).
pub const TILE_PX: u32 = 320;
/// The same for a file alone in its block, drawn large (Swift's card: `maxPixel: 900`).
pub const CARD_PX: u32 = 900;

/// A tile's picture, as it can be drawn now.
#[derive(Clone)]
pub enum Picture {
    /// the board's own bytes for it (the fixture's)
    Image(Arc<gpui::Image>),
    /// its copy on this Mac, at the size asked
    Path(PathBuf),
    /// on its way
    Waiting,
    /// none to draw: no picture in its version, or its fetch failed
    Nothing,
}

impl PostCtx {
    /// `file`'s picture for a tile at most `max_px` on its long side, at the version its post attached (none: the
    /// latest).
    pub fn picture(&self, file: &str, version: Option<&str>, max_px: u32) -> Picture {
        match self.picture_rendition(file, version) {
            Some(r) => self.picture_of_rendition(file, &r, max_px),
            None => self.image(file).map(Picture::Image).unwrap_or(Picture::Nothing),
        }
    }

    /// `r` drawn for `file`'s tile, at most `max_px` on its long side: the board's own bytes for the file where it holds
    /// them (the fixture's), else its copy fetched at that size. A waveform's file is "" (its bytes aren't the file's).
    pub fn picture_of_rendition(&self, file: &str, r: &Rendition, max_px: u32) -> Picture {
        if !file.is_empty()
            && let Some(i) = self.image(file)
        {
            return Picture::Image(i);
        }
        let board = self.board.borrow();
        match board.media_sized(r, max_px) {
            Some(path) => Picture::Path(path),
            None if board.media_problem(r).is_some() => Picture::Nothing,
            None => Picture::Waiting,
        }
    }

    /// A member's picture on this Mac, for their face; None: they have none (their initials), or it's on its way (the
    /// board fetches it the first time it's asked, then the posts are drawn again).
    pub fn member_picture(&self, id: &str) -> Option<PathBuf> {
        let url = self.linked().members.iter().find(|m| m.id == id)?.avatar_url.clone();
        next_board::files::member_picture(&*self.board.borrow(), url.as_deref())
    }

    /// Its picture's width and height in pixels, as its rendition says (for a tile's shape before it's drawn).
    pub fn picture_size(&self, file: &str, version: Option<&str>) -> Option<(u32, u32)> {
        let r = self.picture_rendition(file, version)?;
        match (r.width, r.height) {
            (Some(w), Some(h)) if w > 0 && h > 0 => Some((w as u32, h as u32)),
            _ => None,
        }
    }

    /// The rendition its tile draws, as `shown` finds it (tiles.rs): from the thread's linked summary of that version
    /// (none named: its newest summary), else from the file as the board has it at that version (no such summary, or
    /// one with no renditions); for an image shared as it is, the image itself.
    fn picture_rendition(&self, file: &str, version: Option<&str>) -> Option<Rendition> {
        self.shown(file, version).picture
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::TestAppContext;

    use super::*;
    use crate::ThreadView;

    /// file_9001's newest picture (render-v2.jpg, 960 × 540): a file the fixture holds no bytes for in `image()`, as
    /// a live board holds none for any file.
    const V2: &str = "6ca5991d98816767f5e81964aca1c084c48509bde2524cc8b3bd3bad5877bcc8";

    /// A picture in a post on a board that gives no `image()` bytes (a live board) is fetched as its rendition, at the
    /// tile's size: before, the tile asked nothing and said "Loading…" for good. While its copy is coming it waits;
    /// once it's in, the tile drawn again has it.
    #[gpui::test]
    fn a_tile_fetches_its_picture_at_the_tiles_size(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let fixture = Rc::new(RefCell::new(next_board::FixtureBoard::new()));
        let log = fixture.borrow_mut().log_media();
        fixture.borrow_mut().media_held.insert(V2.into());
        let board: next_board::SharedBoard = fixture.clone();
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(board, "ch_30003", cx));
        let draw = |cx: &mut gpui::VisualTestContext| {
            view.update(cx, |_, cx| cx.notify());
            cx.update(|window, cx| window.draw(cx).clear());
        };
        // post_70008, with file_9001 alone in its last block, on screen
        view.update(cx, |v, cx| v.select_post("post_70008", cx));
        draw(cx);
        let asks = |log: &next_board::files::AskedLog| log.lock().unwrap().iter().filter(|(s, _)| s == V2).map(|(_, px)| *px).collect::<Vec<_>>();
        let first = asks(&log);
        assert!(!first.is_empty(), "the tile asks for its picture");
        assert!(first.iter().all(|px| *px == Some(CARD_PX)), "a copy at the tile's size, never the original: {first:?}");
        let ctx = view.read_with(cx, |v, _| v.ctx().clone());
        assert!(matches!(ctx.picture("file_9001", None, CARD_PX), Picture::Waiting), "its copy isn't in: it waits");
        // in: the next draw has it
        fixture.borrow_mut().media_held.clear();
        let before = asks(&log).len();
        draw(cx);
        assert!(asks(&log).len() > before, "drawn again, the tile asked again");
        match ctx.picture("file_9001", None, CARD_PX) {
            Picture::Path(p) => assert!(p.ends_with("render-v2.jpg"), "{p:?}"),
            _ => panic!("its copy is in: drawn from it"),
        }
        // the fixture's own pictures still come from its bytes, as before (stills don't change)
        assert!(matches!(ctx.picture("file_3711", None, TILE_PX), Picture::Image(_)));
    }

    /// A member with a picture (`avatar_url`) has it fetched for their face, by the sha in its link; one without has
    /// none, and nothing is asked (their initials).
    #[test]
    fn a_members_face_asks_for_their_picture() {
        let fixture = Rc::new(RefCell::new(next_board::FixtureBoard::new()));
        let log = fixture.borrow_mut().log_media();
        let ctx = PostCtx::new(fixture, "ch_30003");
        let mut m: next_board::pb::MemberSummary = Default::default();
        m.id = "mem_9901".into();
        ctx.linked.borrow_mut().members.push(m.clone());
        assert_eq!(ctx.member_picture("mem_9901"), None);
        assert!(log.lock().unwrap().is_empty(), "no picture: nothing asked");
        m.id = "mem_9902".into();
        m.avatar_url = Some("/media/ab12/avatar.webp?v=3".into());
        ctx.linked.borrow_mut().members.push(m);
        ctx.member_picture("mem_9902");
        assert_eq!(*log.lock().unwrap(), vec![("ab12".to_string(), None)], "its original, by the sha in its link");
    }

    /// The version a post attached is the one whose picture it draws; a file with no picture has none to draw.
    #[test]
    fn a_tile_draws_the_version_its_post_attached() {
        let board = next_board::fixture();
        let ctx = PostCtx::new(board, "ch_30003");
        let older = ctx.picture_rendition("file_9001", Some("ver_9101")).expect("v1's picture");
        let newest = ctx.picture_rendition("file_9001", None).expect("v2's picture");
        assert_eq!(newest.sha256, V2);
        assert_ne!(older.sha256, newest.sha256, "the older version's own picture");
        assert_eq!(ctx.picture_size("file_9001", None), Some((960, 540)));
        assert!(ctx.picture_rendition("file_404", None).is_none(), "no such file: nothing");
    }
}
