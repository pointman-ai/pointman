//! A file's own menu in a post (VEL-102, VEL-120): every picture, video, sound and file card has it, in this order:
//!   - Show in Finder: the file selected in a Finder window. One in this Mac's watched folder is shown where it is;
//!     else it's downloaded first, into ~/Downloads under its own name (a file there already is used only when it has
//!     the same bytes; else "render 2.jpg"), then shown.
//!   - Copy: the file itself on the clipboard under its own name (a copy kept in Next's folder, `local::named_dir`),
//!     so ⌘V in Finder, Mail or Slack pastes the file, and a picture pastes as a picture where an app takes one.
//!   - Copy ID: its link as text, the number form at the version the post shows (`pointman://asset/5711?v=9199`), the
//!     text core and the apps draw as the file's pill. It works offline.
//!   - a line, then Open as Panel: the file beside the thread (a page live, as an artifact: artifact.rs).
//!
//! It opens on a right-click on the file, its ⋯ (on hover, or while it's ringed), `.` (post.menu) with it ringed, and
//! VoiceOver's Show Menu on its node, drawn and keyed as a post's menu is (post_menu.rs's `open_items_menu`).
//!
//! The card says what an item is doing (next-posts tiles.rs's `FileState`): "Copied" for about a second; a download
//! the item waits for, its progress after 400 ms, the item finishing by itself once the bytes are here; or "Couldn't
//! download the file" with Retry. The waits are `FileJobs`, looked at every `POLL` while any is under way.
//!
//! A child module of root.rs, so it reaches the window's own fields.

use std::time::{Duration, Instant};

use gpui::{ClipboardItem, Context, EntityId, Pixels, Point, Window};
use next_board::Rendition;
use next_posts::tiles::{FileState, set_state, state_of};

use super::Root;
use super::panels::Panel;
use super::post_menu::{Item, MenuCall, Run, item};

/// The menu's titles, in its order (a line above Open as Panel).
#[cfg(test)]
pub(crate) fn titles() -> Vec<&'static str> {
    vec![SHOW_IN_FINDER, COPY, COPY_ID, OPEN_AS_PANEL]
}

const SHOW_IN_FINDER: &str = "Show in Finder";
const COPY: &str = "Copy";
const COPY_ID: &str = "Copy ID";
const OPEN_AS_PANEL: &str = "Open as Panel";

/// How often a download an item waits for is looked at.
const POLL: Duration = Duration::from_millis(150);
/// How long a card says "Copied".
const COPIED_FOR: Duration = Duration::from_millis(1100);

/// What an item waits for the file's bytes to do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Want {
    Finder,
    Copy,
}

/// A menu item waiting for a file's bytes: its post and file (its card's state), the rendition it fetches, the name it
/// goes by, whether it's a picture, and since when.
#[derive(Clone, Debug)]
pub(crate) struct FileJob {
    post: String,
    file: String,
    want: Want,
    rendition: Rendition,
    name: String,
    picture: bool,
    since: Instant,
    failed: bool,
}

/// The items waiting, for every window (one Mac, one Downloads), and whether they're being looked at.
#[derive(Default)]
pub(crate) struct FileJobs {
    jobs: Vec<FileJob>,
    looking: bool,
}

impl gpui::Global for FileJobs {}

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

    /// A file's `FileMenu` from the posts of `thread`: its menu there.
    pub(crate) fn file_menu_event(&mut self, e: next_posts::PostEvent, thread: Option<String>, cx: &mut Context<Self>) {
        let next_posts::PostEvent::FileMenu { post, file, version, page, at } = e else { return };
        let Some(thread) = thread.or_else(|| self.current_thread()) else { return };
        let items = file_menu_items(&thread, &post, &file, version, page);
        self.open_items_menu(&thread, &post, at, items, cx);
    }

    /// VEL-166: a file panel's menu (a right-click on its image or video, `.`, VoiceOver's Show Menu): the same items, in
    /// the same order, as on the file in a thread, from the same `file_menu_items`. There's no post, so no card: Show in
    /// Finder and Copy fetch and finish as there, "Copied" is in the status line as ever, a download that fails says so
    /// there too (its card's Retry is the item again), Copy ID needs no post, and Open as Panel brings this panel forward.
    pub(crate) fn file_panel_menu(&mut self, thread: &str, file: &str, version: Option<String>, at: Point<Pixels>, cx: &mut Context<Self>) {
        let items = file_menu_items(thread, "", file, version, false);
        self.open_items_menu(thread, "", at, items, cx);
    }

    /// `.` (post.menu) on the window's posts: a ringed file's menu, else the selected post's; none selected, the newest
    /// is selected first, as the post keys do.
    pub(super) fn menu_key(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(v) = self.posts_view.clone() else { return false };
        if self.post_ix.is_none() {
            return self.run("thread.select_post", window, cx);
        }
        v.update(cx, |v, cx| v.menu_key(cx))
    }

    /// Show in Finder: the watched folder's copy where it is; else the bytes, then a copy in Downloads, shown.
    fn show_file_in_finder(&mut self, post: &str, file: &str, version: Option<&str>, cx: &mut Context<Self>) {
        let here = {
            let b = self.board.borrow();
            b.file(file).and_then(|f| next_files::local::find(&*b, &f))
        };
        if let Some(p) = here
            && next_files::local::reveal(&p)
        {
            return;
        }
        self.start_file_job(post, file, version, Want::Finder, cx);
    }

    /// An item that needs the file's bytes: done at once when they're here, else waited for, its card saying how it's
    /// going.
    fn start_file_job(&mut self, post: &str, file: &str, version: Option<&str>, want: Want, cx: &mut Context<Self>) {
        let Some((rendition, name, picture)) = self.original_of(file, version) else {
            self.status = "That file isn't on the board".into();
            set_state(cx, post, file, Some(FileState::Failed));
            cx.notify();
            return;
        };
        let job = FileJob { post: post.into(), file: file.into(), want, rendition, name, picture, since: Instant::now(), failed: false };
        let jobs = cx.default_global::<FileJobs>();
        jobs.jobs.retain(|j| !(j.post == job.post && j.file == job.file));
        jobs.jobs.push(job);
        self.poll_file_jobs(cx);
        self.keep_looking(cx);
    }

    /// A file card's Retry: its item again, its failed download forgotten so it's fetched at once.
    pub(crate) fn retry_file(&mut self, post: &str, file: &str, cx: &mut Context<Self>) {
        let Some(job) = cx.try_global::<FileJobs>().and_then(|j| j.jobs.iter().find(|j| j.post == post && j.file == file && j.failed).cloned())
        else {
            set_state(cx, post, file, None);
            return;
        };
        self.board.borrow().media_again(&job.rendition);
        if let Some(j) = cx.default_global::<FileJobs>().jobs.iter_mut().find(|j| j.post == post && j.file == file) {
            j.failed = false;
            j.since = Instant::now();
        }
        set_state(cx, post, file, Some(FileState::Fetching { since: Instant::now(), got: 0, total: job.rendition.size.max(0) as u64 }));
        self.poll_file_jobs(cx);
        self.keep_looking(cx);
    }

    /// Each waiting item's bytes looked at: here, it's done; failed, its card says so; else its card says how far it's
    /// got. Whether any is still waiting.
    pub(crate) fn poll_file_jobs(&mut self, cx: &mut Context<Self>) -> bool {
        let jobs = cx.try_global::<FileJobs>().map(|j| j.jobs.clone()).unwrap_or_default();
        let mut done = vec![];
        for job in jobs.iter().filter(|j| !j.failed) {
            let (path, problem, got) = {
                let b = self.board.borrow();
                let path = b.media_now(&job.rendition);
                let problem = if path.is_none() { b.media_problem(&job.rendition) } else { None };
                (path, problem, b.media_progress(&job.rendition))
            };
            if let Some(p) = path {
                done.push((job.post.clone(), job.file.clone()));
                self.finish_file_job(job, &p, cx);
            } else if problem.is_some() {
                if let Some(j) = cx.default_global::<FileJobs>().jobs.iter_mut().find(|j| j.post == job.post && j.file == job.file) {
                    j.failed = true;
                }
                set_state(cx, &job.post, &job.file, Some(FileState::Failed));
                // VEL-166: a file panel's (no post, so no card to say it, with its Retry): the status line says it
                if job.post.is_empty() {
                    self.status = format!("Couldn't download {}", job.name);
                }
            } else {
                let total = job.rendition.size.max(0) as u64;
                set_state(cx, &job.post, &job.file, Some(FileState::Fetching { since: job.since, got: got.unwrap_or(0), total }));
            }
        }
        let jobs = cx.default_global::<FileJobs>();
        jobs.jobs.retain(|j| !done.contains(&(j.post.clone(), j.file.clone())));
        let waiting = jobs.jobs.iter().any(|j| !j.failed);
        cx.notify();
        waiting
    }

    /// The bytes are here: a copy in Downloads shown in Finder, or one under its own name on the clipboard.
    fn finish_file_job(&mut self, job: &FileJob, bytes: &std::path::Path, cx: &mut Context<Self>) {
        let placed = match job.want {
            Want::Finder => next_files::local::place_copy(&next_files::local::downloads(), &job.name, bytes),
            Want::Copy => {
                let key = if job.rendition.sha256.is_empty() { bytes.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default() } else { job.rendition.sha256.clone() };
                next_files::local::place_copy(&next_files::local::named_dir(&key), &job.name, bytes)
            }
        };
        let at = match placed {
            Ok(at) => at,
            Err(e) => {
                self.status = format!("Couldn't keep {}: {e}", job.name);
                set_state(cx, &job.post, &job.file, None);
                return;
            }
        };
        match job.want {
            Want::Finder => {
                set_state(cx, &job.post, &job.file, None);
                if !next_files::local::reveal(&at) {
                    self.status = format!("Couldn't show {} in Finder", job.name);
                }
            }
            Want::Copy => {
                if next_ui::pasteboard::put_file(&at, job.picture) {
                    self.copied(&job.post, &job.file, cx);
                } else {
                    set_state(cx, &job.post, &job.file, None);
                    self.status = format!("Couldn't copy {}", job.name);
                }
            }
        }
    }

    /// While any item waits, its bytes looked at every POLL.
    fn keep_looking(&mut self, cx: &mut Context<Self>) {
        let jobs = cx.default_global::<FileJobs>();
        if jobs.looking || !jobs.jobs.iter().any(|j| !j.failed) {
            return;
        }
        jobs.looking = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                let waiting = this.update(cx, |r, cx| r.poll_file_jobs(cx)).unwrap_or(false);
                if !waiting {
                    let _ = cx.update(|cx| cx.default_global::<FileJobs>().looking = false);
                    break;
                }
            }
        })
        .detach();
    }

    /// The card says "Copied" for about a second.
    fn copied(&mut self, post: &str, file: &str, cx: &mut Context<Self>) {
        set_state(cx, post, file, Some(FileState::Copied));
        self.status = "Copied".into();
        let (post, file) = (post.to_string(), file.to_string());
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            let _ = cx.update(|cx| {
                if state_of(cx, &post, &file) == Some(FileState::Copied) {
                    set_state(cx, &post, &file, None);
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// The file's original at `version` (its newest when None, or when the post's isn't one of its versions): the
    /// rendition, the name it goes by, and whether it's a picture.
    fn original_of(&self, file: &str, version: Option<&str>) -> Option<(Rendition, String, bool)> {
        let f = self.board.borrow().file(file)?;
        let v = next_board::files::version(&f, version)?;
        let r = next_board::files::main(v)?.clone();
        let name = if r.name.is_empty() { f.name.clone() } else { r.name.clone() };
        let picture = r.mime.starts_with("image/");
        Some((r, name, picture))
    }
}

/// The menu's items for `file` on `post`, at the version the post attached.
fn file_menu_items(thread: &str, post: &str, file: &str, version: Option<String>, page: bool) -> Vec<Item> {
    let (p, f, v, t) = (post.to_string(), file.to_string(), version.clone(), thread.to_string());
    let mut items = vec![];
    let (p1, f1, v1) = (p.clone(), f.clone(), v.clone());
    items.push(item(SHOW_IN_FINDER, Run::Call(MenuCall::new(move |r, _, cx| r.show_file_in_finder(&p1, &f1, v1.as_deref(), cx)))));
    let (p2, f2, v2) = (p.clone(), f.clone(), v.clone());
    items.push(item(COPY, Run::Call(MenuCall::new(move |r, _, cx| r.start_file_job(&p2, &f2, v2.as_deref(), Want::Copy, cx)))));
    // the number form core and the apps draw as the file's pill, at the version the post shows: never offline
    let link = next_files::more::link(file, version.as_deref(), None);
    let (p3, f3) = (p.clone(), f.clone());
    items.push(item(
        COPY_ID,
        Run::Call(MenuCall::new(move |r, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(link.clone()));
            r.copied(&p3, &f3, cx);
        })),
    ));
    // beside the thread: a page live, as an artifact (its newest version), else the file at its post's version
    let mut open = item(
        OPEN_AS_PANEL,
        Run::Call(MenuCall::new(move |r, w, cx| {
            if page {
                r.open_artifact(&f, Some(t.clone()), w, cx);
            } else {
                r.open_post_file(&f, v.clone(), Some(t.clone()), cx);
            }
        })),
    );
    open.line = true;
    items.push(open);
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::root::post_menu::A_POST_MENU;
    use crate::root::post_writes::tests::{draw, emit, status, window};
    use gpui::{VisualTestContext, px};
    use next_ui::a11y::Screen;
    use next_ui::accesskit::{Action as A11yAction, ActionRequest, NodeId, TreeId};

    fn labels(root: &gpui::Entity<Root>, cx: &mut VisualTestContext) -> Vec<String> {
        let tree = root.read_with(cx, |r, cx| r.fragment(cx));
        let Some(m) = tree.nodes.iter().find(|(id, _)| id.0 == A_POST_MENU).map(|(_, n)| n.clone()) else { return vec![] };
        m.children().iter().filter_map(|c| tree.nodes.iter().find(|(id, _)| id == c)).map(|(_, n)| n.label().unwrap_or_default().to_string()).collect()
    }

    /// The menu's item `title` pressed, as VoiceOver or a click does.
    fn pick(root: &gpui::Entity<Root>, cx: &mut VisualTestContext, title: &str) {
        let ix = labels(root, cx).iter().position(|l| l == title).unwrap_or_else(|| panic!("{title} in {:?}", labels(root, cx)));
        let req = ActionRequest { action: A11yAction::Click, target_tree: TreeId::ROOT, target_node: NodeId(A_POST_MENU + 1 + ix as u64), data: None };
        assert!(root.update(cx, |r, cx| Screen::act(r, &req, cx)));
        draw(cx);
    }

    fn menu(root: &gpui::Entity<Root>, cx: &mut VisualTestContext, post: &str, file: &str, version: Option<&str>) {
        let at = gpui::point(px(200.), px(150.));
        emit(root, cx, next_posts::PostEvent::FileMenu { post: post.into(), file: file.into(), version: version.map(Into::into), page: false, at });
    }

    fn card(cx: &mut VisualTestContext, post: &str, file: &str) -> Option<FileState> {
        cx.update(|_, cx| state_of(cx, post, file))
    }

    /// A scratch home for the test: its Downloads, Next's folder for copies, and no watched folder there.
    fn home(name: &str) -> std::path::PathBuf {
        let home = std::env::temp_dir().join(format!("next-file-menu-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        next_files::local::set_home(Some(home.clone()));
        next_files::local::record_reveals();
        next_ui::pasteboard::record_puts();
        home
    }

    /// VEL-120's order: Show in Finder, Copy, Copy ID, then under a line Open as Panel; VEL-102's Copy Link is Copy ID
    /// now (they copied the same text).
    #[gpui::test]
    fn a_files_menu_is_show_in_finder_copy_copy_id_then_open_as_panel(cx: &mut gpui::TestAppContext) {
        let (root, cx, _, _, decision) = window(cx);
        menu(&root, cx, &decision, "file_9001", Some("ver_9101"));
        assert_eq!(labels(&root, cx), titles());
        let items = file_menu_items("thr_1", &decision, "file_9001", None, false);
        assert_eq!(items.iter().map(|i| i.line).collect::<Vec<_>>(), [false, false, false, true], "a line above Open as Panel");
    }

    /// Copy ID: the file's link in the number form at the version its post attached, the card saying "Copied" for about
    /// a second; it needs nothing from the network.
    #[gpui::test]
    fn copy_id_copies_the_files_link_at_its_posts_version_and_the_card_says_copied(cx: &mut gpui::TestAppContext) {
        let (root, cx, _, _, decision) = window(cx);
        menu(&root, cx, &decision, "file_9001", Some("ver_9101"));
        pick(&root, cx, COPY_ID);
        let clip = cx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
        assert_eq!(clip.as_deref(), Some("pointman://asset/9001?v=9101"));
        assert_eq!(card(cx, &decision, "file_9001"), Some(FileState::Copied));
        assert_eq!(status(&root, cx), "Copied");
        cx.executor().advance_clock(COPIED_FOR + Duration::from_millis(50));
        draw(cx);
        assert_eq!(card(cx, &decision, "file_9001"), None, "for about a second");
    }

    /// Show in Finder on a file that isn't in the watched folder: its bytes into Downloads under its own name, shown in
    /// Finder; again, the same file there is shown, not a second copy; another file of that name goes in as "name 2".
    #[gpui::test]
    fn show_in_finder_downloads_the_file_into_downloads_by_its_name_then_shows_it(cx: &mut gpui::TestAppContext) {
        let home = home("finder");
        let (root, cx, _, _, decision) = window(cx);
        let (rendition, name, _) = root.read_with(cx, |r, _| r.original_of("file_9001", Some("ver_9101"))).expect("render.jpg's original");
        let bytes = root.read_with(cx, |r, _| r.board.borrow().media_now(&rendition)).expect("its bytes in the fixture");
        menu(&root, cx, &decision, "file_9001", Some("ver_9101"));
        pick(&root, cx, SHOW_IN_FINDER);
        let want = home.join("Downloads").join(&name);
        assert_eq!(next_files::local::revealed(), std::slice::from_ref(&want));
        assert_eq!(std::fs::read(&want).unwrap(), std::fs::read(&bytes).unwrap(), "the file itself");
        menu(&root, cx, &decision, "file_9001", Some("ver_9101"));
        pick(&root, cx, SHOW_IN_FINDER);
        assert_eq!(next_files::local::revealed().last(), Some(&want), "the same file: the one there");
        std::fs::write(&want, b"someone else's").unwrap();
        menu(&root, cx, &decision, "file_9001", Some("ver_9101"));
        pick(&root, cx, SHOW_IN_FINDER);
        let (stem, ext) = name.rsplit_once('.').unwrap();
        assert_eq!(next_files::local::revealed().last(), Some(&home.join("Downloads").join(format!("{stem} 2.{ext}"))), "not written over");
        assert_eq!(card(cx, &decision, "file_9001"), None, "nothing left on the card");
        next_files::local::set_home(None);
        let _ = std::fs::remove_dir_all(home);
    }

    /// Copy: the file itself on the clipboard under its own name (a copy in Next's folder, the bytes kept by their
    /// hash), as a picture too when it is one; the card says "Copied".
    #[gpui::test]
    fn copy_puts_the_file_itself_on_the_clipboard_under_its_name(cx: &mut gpui::TestAppContext) {
        let home = home("copy");
        let (root, cx, _, _, decision) = window(cx);
        let (rendition, name, picture) = root.read_with(cx, |r, _| r.original_of("file_9001", Some("ver_9101"))).unwrap();
        menu(&root, cx, &decision, "file_9001", Some("ver_9101"));
        pick(&root, cx, COPY);
        let put = next_ui::pasteboard::puts();
        assert_eq!(put.len(), 1, "{put:?}");
        let (path, as_picture) = &put[0];
        assert_eq!(path.file_name().map(|n| n.to_string_lossy().to_string()), Some(name), "under its own name");
        assert!(path.starts_with(next_theme::settings::folder().join("named")), "Next's folder, a test's scratch one: {path:?}");
        assert_eq!(*as_picture, picture);
        assert!(picture, "render.jpg is a picture");
        let bytes = root.read_with(cx, |r, _| r.board.borrow().media_now(&rendition)).unwrap();
        assert_eq!(std::fs::read(path).unwrap(), std::fs::read(bytes).unwrap());
        assert_eq!(card(cx, &decision, "file_9001"), Some(FileState::Copied));
        next_files::local::set_home(None);
        let _ = std::fs::remove_dir_all(home);
    }

    /// A download that fails: its card says so, with Retry; Retry fetches again, and the item finishes by itself once
    /// the bytes come. Copy ID works all the while.
    #[gpui::test]
    fn a_failed_download_says_so_and_retry_finishes_the_item(cx: &mut gpui::TestAppContext) {
        let home = home("retry");
        let (root, cx, fixture, _, decision) = window(cx);
        let (rendition, name, _) = root.read_with(cx, |r, _| r.original_of("file_9001", Some("ver_9101"))).unwrap();
        fixture.borrow_mut().media_problems.insert(rendition.sha256.clone(), "The board isn't answering.".into());
        menu(&root, cx, &decision, "file_9001", Some("ver_9101"));
        pick(&root, cx, SHOW_IN_FINDER);
        assert_eq!(card(cx, &decision, "file_9001"), Some(FileState::Failed));
        assert!(next_files::local::revealed().is_empty(), "nothing shown");
        menu(&root, cx, &decision, "file_9001", Some("ver_9101"));
        pick(&root, cx, COPY_ID);
        assert_eq!(cx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text())).as_deref(), Some("pointman://asset/9001?v=9101"), "offline too");
        // the board answers again: Retry, and it's done
        fixture.borrow_mut().media_problems.clear();
        emit(&root, cx, next_posts::PostEvent::FileRetry { post: decision.clone(), file: "file_9001".into() });
        assert_eq!(next_files::local::revealed(), [home.join("Downloads").join(&name)]);
        assert_eq!(card(cx, &decision, "file_9001"), None);
        next_files::local::set_home(None);
        let _ = std::fs::remove_dir_all(home);
    }

    /// A download under way: the card shows how far it's got (drawn after 400 ms), and the item finishes by itself once
    /// the bytes are here.
    #[gpui::test]
    fn a_download_under_way_shows_its_progress_and_finishes_by_itself(cx: &mut gpui::TestAppContext) {
        let home = home("progress");
        let (root, cx, fixture, _, decision) = window(cx);
        let (rendition, name, _) = root.read_with(cx, |r, _| r.original_of("file_9001", Some("ver_9101"))).unwrap();
        fixture.borrow_mut().media_coming.insert(rendition.sha256.clone(), 1_000);
        menu(&root, cx, &decision, "file_9001", Some("ver_9101"));
        pick(&root, cx, SHOW_IN_FINDER);
        let Some(FileState::Fetching { got, .. }) = card(cx, &decision, "file_9001") else { panic!("fetching: {:?}", card(cx, &decision, "file_9001")) };
        assert_eq!(got, 1_000);
        fixture.borrow_mut().media_coming.clear();
        cx.executor().advance_clock(POLL * 2);
        draw(cx);
        assert_eq!(next_files::local::revealed(), [home.join("Downloads").join(&name)], "done by itself");
        assert_eq!(card(cx, &decision, "file_9001"), None);
        next_files::local::set_home(None);
        let _ = std::fs::remove_dir_all(home);
    }
}
