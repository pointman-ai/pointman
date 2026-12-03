//! A post's files as Swift's AttachmentsView draws them (MessageViews.swift:663, VEL-102): a file alone in its block is
//! a card (its picture at its shape, its kind's badge, a video's or a sound's length, a play mark on what plays, and a
//! bar with its name and version under it); several are a grid of square tiles, four to a row, the eighth a "+n" for
//! the rest. What each file is drawn as is `Shown` (Swift's `Attachment.shows` and `fileCard`).
//!
//! Not yet as Swift's: a video doesn't play in its card (that waits for the native video view), a card's Open (Quick
//! Look) isn't there (the card opens the file's panel, as a tile does), the bar has no folder path (a post's summary of
//! a file has none), and "+n" shows the rest in place (Next has no page of one post's files).

use gpui::{AnyElement, FontWeight, ObjectFit, Rgba, SharedString, StyledImage, div, img, prelude::*};
use next_board::Rendition;
use next_board::pb::Files;
use next_theme::tokens::{Space, TypeStyle, Typed, alpha, pt};
use next_theme::{Palette, icon};
use next_ui::track;

use crate::blocks::{Bx, FILE_NODES, OFF_FILE, png_size};
use crate::ctx::{FileNode, PostCtx, PostEvent};
use crate::picture::{CARD_PX, Picture, TILE_PX};

/// tiles to a row (`AttachmentsView.columns`)
pub const COLUMNS: usize = 4;
/// a tile's side, in points (`AttachmentsView.side`), at most: in a row narrower than four of them, a quarter of it
pub const SIDE: f32 = 118.;
/// the most tiles drawn before the last says "+n" (`atts.prefix(8)`)
pub const MOST: usize = 8;
/// a card's widest, in points (`AttachmentCard`'s `maxWidth: 420`)
pub const CARD_WIDE: f32 = 420.;

/// dd-files (VEL-120): the ringed file's ⋯ (its menu), and a failed card's Retry (the first drawn), for VoiceOver
pub const A_TILE_MORE: u64 = 109_997;
pub const A_TILE_RETRY: u64 = 109_998;

/// VEL-120: how long a download its menu item waits for goes before the card shows how it's going
pub const PROGRESS_AFTER: std::time::Duration = std::time::Duration::from_millis(400);
/// what a card says when the download its menu item waited for failed, with Retry under it
pub const COULDNT: &str = "Couldn't download the file";

/// VEL-120: what a file's card says for a while after its menu acted: "Copied" (about a second), how its download is
/// going (after `PROGRESS_AFTER`), or that it failed, with Retry.
#[derive(Clone, Debug, PartialEq)]
pub enum FileState {
    Copied,
    /// a download the item waits for: since when, and its bytes so far and in all (0: not known)
    Fetching { since: std::time::Instant, got: u64, total: u64 },
    Failed,
}

/// Every post's files' states, by (post, file): the app sets them (file_menu.rs), every posts view draws them.
#[derive(Clone, Debug, Default)]
pub struct FileStates(pub std::collections::HashMap<(String, String), FileState>);

impl gpui::Global for FileStates {}

/// A file's card's state set (None: gone), for every view of its post.
pub fn set_state(cx: &mut gpui::App, post: &str, file: &str, state: Option<FileState>) {
    let key = (post.to_string(), file.to_string());
    let all = cx.default_global::<FileStates>();
    match state {
        Some(s) => {
            all.0.insert(key, s);
        }
        None => {
            all.0.remove(&key);
        }
    }
}

/// A file's card's state, as the app last set it.
pub fn state_of(cx: &gpui::App, post: &str, file: &str) -> Option<FileState> {
    cx.try_global::<FileStates>()?.0.get(&(post.to_string(), file.to_string())).cloned()
}

/// A post's files' states, as it's drawn (post.rs): what its tiles say (`ctx.file_states`).
pub fn take_states(ctx: &PostCtx, post: &str, cx: &gpui::App) {
    let mut mine = ctx.file_states.borrow_mut();
    mine.retain(|(p, _), _| p != post);
    if let Some(all) = cx.try_global::<FileStates>() {
        for ((p, f), s) in all.0.iter().filter(|((p, _), _)| p == post) {
            mine.insert((p.clone(), f.clone()), s.clone());
        }
    }
}

/// What a file's tile draws, at the version its post attached.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown {
    /// what it's drawn as: image, video, audio, timeline, page, model, document, other; for a file shared as it is,
    /// what the file is (Swift's `Attachment.shows`)
    pub kind: String,
    /// its picture: the image, else a poster or a thumbnail; for an image shared as it is, the image itself
    pub picture: Option<Rendition>,
    /// a sound's waveform
    pub waveform: Option<Rendition>,
    /// drawn as a file card (its symbol, name and size), having no picture: one shared as it is that's no image, video
    /// or sound this Mac plays, or any other "other" file without a thumbnail (Swift's `fileCard`)
    pub card: bool,
    /// the one file of a file shared as it is (role "file"), else its first: what a card says the size and sort of
    pub original: Option<Rendition>,
    /// a video's or a sound's length, in seconds
    pub duration: Option<f64>,
    /// its version's number
    pub number: Option<i32>,
}

/// `Shown` from a file's kind (by the API's name) and the renditions of the version drawn (Swift's `Attachment.shows`,
/// `Version.original`, `Version.asIs` and `Attachment.fileCard`).
pub fn shown_of(kind: &str, renditions: &[Rendition], number: Option<i32>) -> Shown {
    let role = |name: &str| renditions.iter().find(|r| r.role == name);
    let thumb = ["thumb", "thumbnail", "poster", "preview", "image"].into_iter().find_map(role);
    // shared as it is: its one original, in its real type, with no picture or player's copy made from it
    let as_is_file = if thumb.is_none() && role("video").is_none() && role("audio").is_none() { role("file") } else { None };
    let as_is = as_is_file.map(|f| as_is(&f.mime, &f.name));
    let kind = as_is.map(str::to_string).unwrap_or_else(|| if kind.is_empty() { "other".into() } else { kind.to_string() });
    let picture = match as_is {
        Some("image") => as_is_file.cloned(),
        // a video shared as it is: Swift makes a poster from its first frame on the device; Next draws none yet
        Some(_) => None,
        None => next_board::files::picture_of(renditions).cloned(),
    };
    let duration = role("video").or_else(|| role("audio")).or_else(|| renditions.iter().find(|r| r.duration.as_option().is_some())).and_then(|r| r.duration.as_option()).map(|d| d.seconds as f64 + d.nanos as f64 / 1e9);
    Shown {
        card: kind == "other" && thumb.is_none(),
        original: as_is_file.or_else(|| renditions.first()).cloned(),
        waveform: role("waveform").cloned(),
        kind,
        picture,
        duration,
        number,
    }
}

/// What a file shared as it is shows as, from its type (its name's extension when that's missing or generic): a video
/// or a sound only of a type the Mac plays, an image only of one the window draws, and a file card for anything else (a
/// .webm, a .heic, a .zip), never an empty box (Swift's `AsIs.of`).
pub fn as_is(mime: &str, name: &str) -> &'static str {
    let mut m = mime.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
    if m.is_empty() || m == "application/octet-stream" {
        let ext = std::path::Path::new(name).extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        m = match ext.as_str() {
            "mp4" => "video/mp4",
            "mov" => "video/quicktime",
            "m4v" => "video/x-m4v",
            "mp3" => "audio/mpeg",
            "m4a" => "audio/x-m4a",
            "aac" => "audio/aac",
            "wav" => "audio/wav",
            "aif" | "aiff" => "audio/aiff",
            "flac" => "audio/flac",
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "webp" => "image/webp",
            "bmp" => "image/bmp",
            "tif" | "tiff" => "image/tiff",
            _ => "",
        }
        .to_string();
    }
    match m.as_str() {
        // AVFoundation's own containers
        "video/mp4" | "video/quicktime" | "video/x-m4v" | "video/3gpp" => "video",
        "audio/mpeg" | "audio/mp3" | "audio/mp4" | "audio/x-m4a" | "audio/aac" | "audio/wav" | "audio/x-wav" | "audio/wave" | "audio/aiff"
        | "audio/x-aiff" | "audio/flac" | "audio/x-caf" => "audio",
        // what gpui's image loader decodes
        "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/bmp" | "image/tiff" => "image",
        _ => "other",
    }
}

/// A kind's SF Symbol (Format.swift `Kind.icon`).
pub fn symbol(kind: &str) -> &'static str {
    match kind {
        "video" => "film",
        "image" => "photo",
        "audio" => "waveform",
        "page" => "doc.richtext",
        "model" => "cube.transparent",
        "document" => "doc.text",
        "timeline" => "timeline.selection",
        _ => "doc",
    }
}

/// A kind in words, as its badge says it (Format.swift `Kind.label`): "Image", "Review page", "3D", "Resolve cut".
pub fn label(kind: &str) -> String {
    match kind {
        "page" => "Review page".into(),
        "model" => "3D".into(),
        "timeline" => "Resolve cut".into(),
        k => {
            let mut c = k.chars();
            c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
        }
    }
}

/// A file card's symbol, by its file's type (FileCard.symbol).
pub fn file_symbol(mime: &str, name: &str) -> &'static str {
    let ext = std::path::Path::new(name).extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let m = mime.to_ascii_lowercase();
    if m == "application/pdf" || ext == "pdf" {
        "doc.richtext"
    } else if m.contains("zip") || m.contains("tar") || m.contains("compressed") || ["zip", "tar", "gz", "tgz", "7z", "rar", "xz", "bz2"].contains(&ext.as_str()) {
        "doc.zipper"
    } else if m.starts_with("video/") {
        "film"
    } else if m.starts_with("audio/") {
        "waveform"
    } else if m.starts_with("image/") {
        "photo"
    } else if m.starts_with("model/") || ["usdz", "usd", "obj", "glb", "gltf", "stl", "blend", "fbx"].contains(&ext.as_str()) {
        "cube.transparent"
    } else if m.starts_with("text/") || m == "application/json" || ["txt", "md", "csv", "json", "rs", "py", "swift", "js", "ts", "toml", "yaml", "yml"].contains(&ext.as_str()) {
        "doc.plaintext"
    } else {
        "doc"
    }
}

/// "0:06", "1:02:03": whole seconds (Fmt.timecode); "–" for none to say.
pub fn timecode(seconds: f64) -> String {
    if !seconds.is_finite() || seconds.abs() >= 1e9 {
        return "–".into();
    }
    let s = seconds.max(0.).floor() as i64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// "312 bytes", "22 KB", "4.2 MB": as Finder counts, in 1000s (Fmt.bytes).
pub fn bytes(n: i64) -> String {
    let n = n.max(0) as f64;
    match n {
        n if n < 1000. => format!("{n} bytes"),
        n if n < 1e6 => format!("{:.0} KB", n / 1e3),
        n if n < 1e9 => format!("{:.1} MB", n / 1e6),
        n => format!("{:.1} GB", n / 1e9),
    }
}

/// How many of a block's `count` files its grid draws, and the "+n" its last says (0: none): the first eight, the last
/// of them "+n" for itself and those not drawn, until "+n" is clicked and all are.
pub fn grid_count(count: usize, all: bool) -> (usize, usize) {
    if all || count <= MOST { (count, 0) } else { (MOST, count - MOST + 1) }
}

/// The key a block's "+n" keeps in the posts' UiState once it's clicked (all its files shown).
pub fn more_key(post: &str, block_ix: usize) -> String {
    format!("files {post}-{block_ix}")
}

impl PostCtx {
    /// What `file`'s tile draws at `version` (none: its newest): from the thread's linked summary of that version, else
    /// from the file as the board has it (no such summary, or one with no renditions: the fixture's).
    pub fn shown(&self, file: &str, version: Option<&str>) -> Shown {
        let linked = self.linked();
        let mut of = linked.files.iter().filter(|f| f.id == file);
        let summary = match version {
            Some(v) => of.find(|f| f.version.as_option().is_some_and(|x| x.id == v)),
            None => of.max_by_key(|f| f.number.unwrap_or(0)),
        };
        if let Some(s) = summary.filter(|s| !s.renditions.is_empty()) {
            return shown_of(&s.kind, &s.renditions, s.number);
        }
        // a picture the board holds the bytes of (the fixture's screens; a live board holds none): drawn from them, before
        // asking for the file
        if self.image(file).is_some() {
            return shown_of("image", &[], summary.and_then(|s| s.number));
        }
        if let Some(f) = self.board.borrow().file(file) {
            let v = next_board::files::version(&f, version);
            return shown_of(next_board::files::kind_name(&f), v.map(|v| v.renditions.as_slice()).unwrap_or_default(), v.map(|v| v.number));
        }
        shown_of(summary.map(|s| s.kind.as_str()).unwrap_or_default(), &[], summary.and_then(|s| s.number))
    }
}

// ---- drawing

/// One file of a block, as its tile needs it.
struct Entry {
    /// its place among the block's files (the tile's id)
    ix: usize,
    /// its place among the post's files (its accessibility node's)
    n: usize,
    file: String,
    version: Option<String>,
    name: String,
    shown: Shown,
    /// the block's own size for it (width, height), if it says
    size: Option<(u32, u32)>,
}

/// A Files block.
pub fn files_view(f: &Files, bx: &Bx, block_ix: usize) -> AnyElement {
    let ctx = bx.ctx;
    // this block's files come after those of the post's blocks drawn before it, in its nodes too
    let first = bx.files.get();
    bx.files.set(first + f.files.len());
    let entries: Vec<Entry> = f
        .files
        .iter()
        .enumerate()
        .filter_map(|(ix, fr)| {
            let file = fr.file.as_option()?.id.clone();
            let version = fr.version.as_option().map(|v| v.id.clone());
            let name = ctx.file_name(&file).unwrap_or_else(|| file.clone());
            let shown = ctx.shown(&file, version.as_deref());
            let size = fr.width.zip(fr.height).map(|(w, h)| (w as u32, h as u32));
            Some(Entry { ix, n: first + ix, file, version, name, shown, size })
        })
        .collect();
    match entries.as_slice() {
        [only] if f.files.len() == 1 => card(only, bx, block_ix),
        _ => grid(&entries, bx, block_ix),
    }
}

/// A tile's accessibility node, kept with what it is: the post's base + OFF_FILE + its place among the post's files.
/// None past the first FILE_NODES: no two tiles share a node.
fn node_of(bx: &Bx, e: &Entry, what: FileNode) -> Option<u64> {
    let n = e.n as u64;
    if n >= FILE_NODES {
        return None;
    }
    let node = bx.base + OFF_FILE + n;
    bx.ctx.file_nodes.borrow_mut().insert(node, what);
    Some(node)
}

fn file_node(e: &Entry) -> FileNode {
    FileNode::File { file: e.file.clone(), version: e.version.clone(), name: e.name.clone() }
}

/// What a right-click on a tile asks: its own menu there, not its post's (the post's own right-click doesn't see it).
fn menu(ctx: &std::rc::Rc<PostCtx>, post: &str, e: &Entry) -> impl Fn(&gpui::MouseDownEvent, &mut gpui::Window, &mut gpui::App) + 'static {
    let (c, post, file, version, page) = (ctx.clone(), post.to_string(), e.file.clone(), e.version.clone(), e.shown.kind == "page");
    move |ev, _, cx| {
        cx.stop_propagation();
        c.emit(PostEvent::FileMenu { post: post.clone(), file: file.clone(), version: version.clone(), page, at: ev.position }, cx)
    }
}

/// what a click on a tile asks: its file, at the version its post attached
fn opens(ctx: &std::rc::Rc<PostCtx>, e: &Entry) -> impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static {
    let (c, file, version) = (ctx.clone(), e.file.clone(), e.version.clone());
    move |_, _, cx| c.emit(PostEvent::OpenFile { file: file.clone(), version: version.clone() }, cx)
}

/// `rgba` of a grey at `white` (0 to 1), at `a` (Swift's `Color(white:)`, `.black.opacity()`)
fn grey(white: f32, a: f32) -> Rgba {
    Rgba { r: white, g: white, b: white, a }
}

/// its picture drawn, at most `max_px` on its long side: an image, or None while it's coming or has none
fn source(ctx: &PostCtx, r: Option<&Rendition>, file: &str, max_px: u32) -> (Option<gpui::ImageSource>, bool) {
    let picture = match r {
        Some(r) => ctx.picture_of_rendition(file, r, max_px),
        None => match ctx.image(file) {
            Some(i) => Picture::Image(i),
            None => Picture::Nothing,
        },
    };
    match picture {
        Picture::Image(i) => (Some(i.into()), false),
        Picture::Path(p) => (Some(p.into()), false),
        Picture::Waiting => (None, true),
        Picture::Nothing => (None, false),
    }
}

/// The grid: rows of four square tiles, 4 pt apart, its outer corners rounded 10 (Swift clips the whole grid). Each
/// tile is SIDE wide, or a quarter of a row narrower than four of them, so a narrow panel shrinks them all alike and
/// never cuts the row off at its edge (Swift's fixed frames run past it).
fn grid(entries: &[Entry], bx: &Bx, block_ix: usize) -> AnyElement {
    let ctx = bx.ctx;
    let key = more_key(bx.post, block_ix);
    let all = ctx.state.borrow().expanded.contains(&key);
    let (count, more) = grid_count(entries.len(), all);
    let rows = count.div_ceil(COLUMNS);
    let at = format!("file-grid {}-f{block_ix}", bx.post);
    let mut col = div().debug_selector(move || at).flex().flex_col().gap(pt(Space::XS));
    for (r, chunk) in entries[..count].chunks(COLUMNS).enumerate() {
        let mut row = div().flex().items_start().gap(pt(Space::XS));
        for (c, e) in chunk.iter().enumerate() {
            // the grid's corners: Swift's rows are as wide as a full one, so a short last row's right corner is empty
            let corners = Corners { tl: r == 0 && c == 0, tr: r == 0 && c == COLUMNS - 1, bl: r == rows - 1 && c == 0, br: r == rows - 1 && c == COLUMNS - 1 };
            let plus = (more > 0 && r * COLUMNS + c == count - 1).then_some(more);
            row = row.child(slot().child(tile(e, bx, block_ix, corners, plus, &key)));
        }
        // the row as wide as a full one (Swift's clear frames), so every row's tiles are the same size
        row = row.children((chunk.len()..COLUMNS).map(|_| slot()));
        col = col.child(row);
    }
    col.into_any_element()
}

/// A tile's place in its row: a quarter of it at most SIDE wide, sharing the row with the others. The tile in it is
/// as wide as it and as high as wide: taffy gives a box its aspect ratio only from a width of its own, so the slot
/// takes the row's share and the tile its `w_full`.
fn slot() -> gpui::Div {
    div().flex().flex_col().flex_1().min_w_0().max_w(pt(SIDE))
}

#[derive(Clone, Copy)]
struct Corners {
    tl: bool,
    tr: bool,
    bl: bool,
    br: bool,
}

impl Corners {
    fn on<E: Styled>(self, mut e: E, radius: f32) -> E {
        if self.tl {
            e = e.rounded_tl(pt(radius));
        }
        if self.tr {
            e = e.rounded_tr(pt(radius));
        }
        if self.bl {
            e = e.rounded_bl(pt(radius));
        }
        if self.br {
            e = e.rounded_br(pt(radius));
        }
        e
    }
}

/// One square tile (AttachmentTile): its picture filling it, a sound's waveform, or a file card; the kind's symbol in
/// its corner for what isn't a picture; the last a "+n" when there are more than it shows.
fn tile(e: &Entry, bx: &Bx, block_ix: usize, corners: Corners, plus: Option<usize>, more_key: &str) -> AnyElement {
    let (p, ctx) = (bx.p, bx.ctx);
    let s = &e.shown;
    let what = match plus {
        Some(more) => FileNode::More { key: more_key.to_string(), more },
        None => file_node(e),
    };
    let node = node_of(bx, e, what);
    let id = SharedString::from(format!("{}-f{block_ix}-{}", bx.post, e.ix));
    let selector = format!("file-tile {id}");
    let mut t = div().id(id).debug_selector(move || selector).relative().w_full().cursor_pointer().children(node.map(|n| track(&ctx.rects, n)));
    // square: as high as its slot makes it wide
    t.style().aspect_ratio = Some(1.);
    t = match plus {
        // "+n": all of them shown, here (Swift opens the post's page of them)
        Some(_) => {
            let (c2, k, index) = (ctx.clone(), more_key.to_string(), bx.index);
            t.on_click(move |_, _, cx| {
                c2.state.borrow_mut().expanded.insert(k.clone());
                (c2.refresh)(index, cx);
            })
        }
        None => t.on_click(opens(ctx, e)),
    };
    t = t.on_mouse_down(gpui::MouseButton::Right, menu(ctx, bx.post, e));
    let fill = corners.on(div().absolute().top_0().left_0().size_full().overflow_hidden(), 10.);
    let content = if s.card {
        let (mime, file_name, size) = s.original.as_ref().map(|o| (o.mime.as_str(), o.name.as_str(), Some(o.size))).unwrap_or(("", e.name.as_str(), None));
        fill.bg(alpha(p.quaternary, 0.5)).flex().flex_col().items_center().justify_center().gap(pt(Space::XS)).p(pt(Space::S)).child(icon(file_symbol(mime, file_name)).size(TypeStyle::Title2.size()).color(p.dim)).child(
            div().typed(TypeStyle::Caption2, p).font_weight(FontWeight::SEMIBOLD).text_center().line_clamp(2).child(e.name.clone()),
        )
        .children(size.filter(|n| *n > 0).map(|n| div().mono(TypeStyle::Caption2).text_color(p.dim).truncate().child(bytes(n))))
    } else if s.kind == "audio" {
        let (src, _) = source(ctx, s.waveform.as_ref(), "", TILE_PX);
        let inner = match src {
            Some(src) => corners.on(img(src).size_full().object_fit(ObjectFit::Contain), 10.).into_any_element(),
            None => div().size_full().flex().items_center().justify_center().child(icon("waveform").size(TypeStyle::LargeTitle.size()).color(grey(1., 0.45))).into_any_element(),
        };
        fill.bg(grey(0.1, 1.)).p(pt(Space::XS)).child(inner)
    } else {
        let (src, waiting) = source(ctx, s.picture.as_ref(), &e.file, TILE_PX);
        match src {
            Some(src) => fill.child(corners.on(img(src).size_full().object_fit(ObjectFit::Cover), 10.)),
            None => fill.bg(p.quaternary).flex().items_center().justify_center().when(waiting, |d| d.child(div().typed(TypeStyle::Caption2, p).text_color(p.dim).child("Loading…"))),
        }
    };
    t = t.child(content);
    if s.kind != "image" && !s.card {
        t = t.child(
            div()
                .absolute()
                .left(pt(Space::XS))
                .bottom(pt(Space::XS))
                .p(pt(Space::XS))
                .rounded(pt(4.))
                .bg(grey(0., 0.5))
                .child(icon(symbol(&s.kind)).size(TypeStyle::Caption2.size()).weight(FontWeight::BOLD).color(grey(1., 1.))),
        );
    }
    if let Some(n) = plus {
        t = t.child(
            corners
                .on(div().absolute().top_0().left_0().size_full(), 10.)
                .bg(grey(0., 0.55))
                .flex()
                .items_center()
                .justify_center()
                .child(div().typed(TypeStyle::Title3, p).font_weight(FontWeight::BOLD).text_color(grey(1., 1.)).child(format!("+{n}"))),
        );
    }
    // VEL-120: what its menu's item is doing (Copied, its download, a failure with Retry), and its ⋯ while it's ringed
    let ringed = plus.is_none() && crate::ring::is_ringed(ctx, bx.post, &format!("file {}", e.file));
    t.children(state_layer(e, bx, 10.))
        .when(crate::ring::is_ringed(ctx, bx.post, &format!("file {}", e.file)), |d| d.child(crate::ring::mark(ctx, p, false, 0.)))
        .when(ringed, |d| d.child(more_on(e, bx, block_ix)))
        .into_any_element()
}

/// VEL-120: a ringed file's ⋯ in its top-right corner (a hovered one's is drawn over the row: hover.rs), its menu
/// under it, as a right-click on it opens.
fn more_on(e: &Entry, bx: &Bx, block_ix: usize) -> AnyElement {
    let (c, post, file, version, page) = (bx.ctx.clone(), bx.post.to_string(), e.file.clone(), e.version.clone(), e.shown.kind == "page");
    more_button(SharedString::from(format!("{}-f{block_ix}-{}-more", bx.post, e.ix)), bx.p)
        .absolute()
        .top(pt(6.))
        .right(pt(6.))
        .child(track(&bx.ctx.rects, A_TILE_MORE))
        .on_click(move |ev, _, cx| {
            cx.stop_propagation();
            c.emit(PostEvent::FileMenu { post: post.clone(), file: file.clone(), version: version.clone(), page, at: ev.position() }, cx)
        })
        .into_any_element()
}

/// VEL-120: a file's More: a 24 pt round button, a dark veil with a white ⋯ that reads on any picture, darker under the
/// pointer. Its click is its caller's.
pub fn more_button(id: SharedString, p: &Palette) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .size(pt(24.))
        .rounded_full()
        .bg(grey(0., 0.55))
        .hover(|d| d.bg(grey(0., 0.78)))
        .cursor_pointer()
        .typed(TypeStyle::Body, p)
        .font_weight(FontWeight::BOLD)
        .text_color(grey(1., 1.))
        .line_height(gpui::relative(1.))
        .child("⋯")
}

/// VEL-120: what a file's menu item is doing, over its picture: "Copied"; its download's progress once it has taken
/// `PROGRESS_AFTER` (a bar along its foot); or that it failed, with Retry. None when it says nothing.
fn state_layer(e: &Entry, bx: &Bx, radius: f32) -> Option<AnyElement> {
    let state = bx.ctx.file_states.borrow().get(&(bx.post.to_string(), e.file.clone())).cloned()?;
    let p = bx.p;
    let capsule = || {
        div().px(pt(10.)).py(pt(4.)).rounded_full().bg(grey(0., 0.72)).typed(TypeStyle::Caption, p).font_weight(FontWeight::SEMIBOLD).text_color(grey(1., 1.)).text_center()
    };
    let layer = div().absolute().top_0().left_0().size_full().rounded(pt(radius)).flex().flex_col().items_center().justify_center().gap(pt(Space::XS)).p(pt(Space::XS));
    Some(match state {
        FileState::Copied => layer.child(capsule().child("Copied")).into_any_element(),
        FileState::Fetching { since, got, total } => {
            if since.elapsed() < PROGRESS_AFTER {
                return None;
            }
            let share = (total > 0).then(|| (got as f32 / total as f32).clamp(0., 1.));
            let words = match share {
                Some(s) => format!("Downloading… {}%", (s * 100.).round() as u32),
                None => "Downloading…".to_string(),
            };
            layer
                .child(capsule().child(words))
                .child(
                    div().absolute().left_0().right_0().bottom_0().h(pt(3.)).bg(grey(1., 0.3)).child(div().h_full().bg(p.accent).w(gpui::relative(share.unwrap_or(0.)))),
                )
                .into_any_element()
        }
        FileState::Failed => {
            let key = (bx.post.to_string(), e.file.clone());
            let first = {
                let mut r = bx.ctx.retry_node.borrow_mut();
                if r.is_none() {
                    *r = Some(key.clone());
                }
                r.as_ref() == Some(&key)
            };
            let (c, (post, file)) = (bx.ctx.clone(), key);
            layer
                .bg(grey(0., 0.45))
                .child(capsule().child(COULDNT))
                .child(
                    div()
                        .id(SharedString::from(format!("{}-{}-retry", bx.post, e.file)))
                        .relative()
                        .px(pt(12.))
                        .py(pt(3.))
                        .rounded_full()
                        .bg(grey(1., 0.92))
                        .typed(TypeStyle::Caption, p)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(grey(0., 1.))
                        .cursor_pointer()
                        .when(first, |d| d.child(track(&bx.ctx.rects, A_TILE_RETRY)))
                        .child("Retry")
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            c.emit(PostEvent::FileRetry { post: post.clone(), file: file.clone() }, cx)
                        }),
                )
                .into_any_element()
        }
    })
}

/// A file alone in its block (AttachmentCard): its picture at its own shape (a sound's waveform, three times as wide as
/// high; a file with no picture, a card of its sort and size), then a bar with its name and version; at most 420 pt
/// wide, its corners rounded 12, edged. It sits in a row of its own: there its 420 pt cap is on the row's main axis,
/// which taffy clamps before it measures the card's height. As an item of the post's column, its height was measured
/// at the column's full width (taffy 0.9 takes an item's `w_full` there without its `max_w`), so its picture's box,
/// sized from its width, made the card taller than what it drew, and its edge ran on below its name.
fn card(e: &Entry, bx: &Bx, block_ix: usize) -> AnyElement {
    let (p, ctx) = (bx.p, bx.ctx);
    let s = &e.shown;
    let node = node_of(bx, e, file_node(e));
    let id = SharedString::from(format!("{}-f{block_ix}-{}", bx.post, e.ix));
    let media = if s.card {
        let (mime, file_name, size) = s.original.as_ref().map(|o| (o.mime.as_str(), o.name.as_str(), Some(o.size))).unwrap_or(("", e.name.as_str(), None));
        div()
            .flex()
            .items_center()
            .gap(pt(Space::M))
            .p(pt(Space::M))
            .bg(alpha(p.quaternary, 0.5))
            .rounded_t(pt(12.))
            .child(div().flex_none().w(pt(40.)).flex().justify_center().child(icon(file_symbol(mime, file_name)).size(TypeStyle::Title.size()).color(p.dim)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .gap(pt(2.))
                    .child(div().typed(TypeStyle::Subheadline, p).font_weight(FontWeight::SEMIBOLD).truncate().child(sort(mime, file_name)))
                    .children(size.filter(|n| *n > 0).map(|n| div().typed(TypeStyle::Caption, p).text_color(p.dim).truncate().child(bytes(n)))),
            )
            .into_any_element()
    } else {
        media(e, bx)
    };
    let (card_at, bar_at) = (format!("file-card {id}"), format!("file-bar {id}"));
    let card = div()
        .id(id)
        .debug_selector(move || card_at)
        .relative()
        .flex()
        .flex_col()
        .w_full()
        .max_w(pt(CARD_WIDE))
        .rounded(pt(12.))
        .border_1()
        .border_color(p.quaternary)
        .cursor_pointer()
        .on_click(opens(ctx, e))
        .on_mouse_down(gpui::MouseButton::Right, menu(ctx, bx.post, e))
        .children(node.map(|n| track(&ctx.rects, n)))
        .child(media)
        .child(title_bar(e, p, bar_at))
        // VEL-120: what its menu's item is doing, and its ⋯ while it's ringed
        .children(state_layer(e, bx, 12.))
        .when(crate::ring::is_ringed(ctx, bx.post, &format!("file {}", e.file)), |d| d.child(crate::ring::mark(ctx, p, false, 1.)).child(more_on(e, bx, block_ix)));
    div().flex().w_full().child(card).into_any_element()
}

/// "CSV", "PDF": a file card's sort, by its extension (Swift says the type's own name: "ZIP archive").
fn sort(mime: &str, name: &str) -> String {
    let ext = std::path::Path::new(name).extension().map(|e| e.to_string_lossy().to_ascii_uppercase()).unwrap_or_default();
    match (ext.is_empty(), mime) {
        (false, _) => ext,
        (true, "application/pdf") => "PDF".into(),
        _ => "File".into(),
    }
}

/// A card's picture: filling a box of its shape (its width over its height, kept between 0.75 and 2.2; a sound's, 3),
/// its kind's badge top left, a video's or a sound's length bottom right, and a play mark on what plays.
fn media(e: &Entry, bx: &Bx) -> AnyElement {
    let (p, ctx) = (bx.p, bx.ctx);
    let s = &e.shown;
    let aspect = if s.kind == "audio" {
        3.
    } else {
        let size = e.size.or_else(|| ctx.board.borrow().image(&e.file).and_then(|b| png_size(&b))).or_else(|| s.picture.as_ref().and_then(|r| r.width.zip(r.height)).map(|(w, h)| (w.max(0) as u32, h.max(0) as u32)));
        match size {
            Some((w, h)) if w > 0 && h > 0 => (w as f32 / h as f32).clamp(0.75, 2.2),
            _ => 16. / 9.,
        }
    };
    let mut boxed = div().relative().w_full().overflow_hidden().rounded_t(pt(12.));
    boxed.style().aspect_ratio = Some(aspect);
    let fill = div().absolute().top_0().left_0().size_full().rounded_t(pt(12.));
    let picture = if s.kind == "audio" {
        let (src, _) = source(ctx, s.waveform.as_ref(), "", CARD_PX);
        fill.bg(grey(0.1, 1.)).px(pt(10.)).children(src.map(|src| img(src).size_full().object_fit(ObjectFit::Contain)))
    } else {
        let (src, waiting) = source(ctx, s.picture.as_ref(), &e.file, CARD_PX);
        match src {
            Some(src) => fill.child(img(src).size_full().object_fit(ObjectFit::Cover).rounded_t(pt(12.))),
            None => fill.bg(p.quaternary).flex().items_center().justify_center().when(waiting, |d| d.child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child("Loading…"))),
        }
    };
    boxed = boxed.child(picture);
    if matches!(s.kind.as_str(), "video" | "timeline" | "audio") {
        boxed = boxed.child(
            div().absolute().top_0().left_0().size_full().flex().items_center().justify_center().child(
                div().p(pt(14.)).rounded_full().bg(grey(0., 0.45)).child(icon("play.fill").size(TypeStyle::Title2.size()).color(grey(1., 1.))),
            ),
        );
    }
    // KindBadge: its words and symbol, caption2 semibold, on a capsule of the window's material
    boxed = boxed.child(
        div()
            .absolute()
            .top(pt(Space::S))
            .left(pt(Space::S))
            .flex()
            .items_center()
            .gap(pt(Space::XS))
            .px(pt(7.))
            .py(pt(3.))
            .rounded_full()
            .bg(alpha(p.surface, 0.85))
            .text_color(p.text)
            .typed(TypeStyle::Caption2, p)
            .font_weight(FontWeight::SEMIBOLD)
            .child(icon(symbol(&s.kind)).size(TypeStyle::Caption2.size()).weight(FontWeight::SEMIBOLD).color(p.text))
            .child(label(&s.kind)),
    );
    if let Some(d) = s.duration.filter(|_| s.kind != "image") {
        boxed = boxed.child(
            div()
                .absolute()
                .right(pt(Space::S))
                .bottom(pt(Space::S))
                .px(pt(6.))
                .py(pt(3.))
                .rounded_full()
                .bg(grey(0., 0.6))
                .text_color(grey(1., 1.))
                .mono(TypeStyle::Caption2)
                .font_weight(FontWeight::SEMIBOLD)
                .child(timecode(d)),
        );
    }
    boxed.into_any_element()
}

/// Its name, and its version's number from v2, with a chevron: what opens it (AttachmentCard.titleBar).
fn title_bar(e: &Entry, p: &Palette, at: String) -> AnyElement {
    div()
        .debug_selector(move || at)
        .flex()
        .items_center()
        .gap(pt(Space::S))
        .px(pt(10.))
        .py(pt(Space::S))
        .bg(alpha(p.quaternary, 0.5))
        .rounded_b(pt(12.))
        .child(div().flex_1().min_w_0().typed(TypeStyle::Callout, p).font_weight(FontWeight::SEMIBOLD).truncate().child(e.name.clone()))
        .children(e.shown.number.filter(|n| *n > 1).map(|n| div().typed(TypeStyle::Caption, p).font_weight(FontWeight::SEMIBOLD).text_color(p.dim).child(format!("v{n}"))))
        .child(icon("chevron.right").size(TypeStyle::Caption.size()).color(p.faint))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(role: &str, mime: &str, name: &str) -> Rendition {
        serde_json::from_value(serde_json::json!({"role": role, "mime": mime, "name": name, "size": "4200"})).unwrap()
    }

    /// Each kind draws as Swift's tile does: a video its poster, its length from its player's copy; a sound its
    /// waveform; an "other" with no thumbnail a file card; one with a thumbnail its picture.
    #[test]
    fn a_file_shows_as_its_kind_with_its_picture() {
        let video: Rendition = serde_json::from_value(serde_json::json!({"role": "video", "mime": "video/mp4", "name": "cut.mp4", "duration": "75.500s"})).unwrap();
        let poster = r("poster", "image/jpeg", "cut.jpg");
        let s = shown_of("video", &[video, poster.clone()], Some(2));
        assert_eq!((s.kind.as_str(), s.picture.as_ref(), s.card, s.duration, s.number), ("video", Some(&poster), false, Some(75.5), Some(2)));
        assert_eq!(timecode(s.duration.unwrap()), "1:15");

        let wave = r("waveform", "image/png", "take.png");
        let s = shown_of("audio", &[r("audio", "audio/mpeg", "take.mp3"), wave.clone()], None);
        assert_eq!((s.kind.as_str(), s.waveform.as_ref(), s.card), ("audio", Some(&wave), false));

        let s = shown_of("other", &[r("file", "text/csv", "timings.csv")], None);
        assert!(s.card, "an other with no thumbnail: a file card");
        assert_eq!(s.original.as_ref().map(|o| o.name.as_str()), Some("timings.csv"));
        assert_eq!(file_symbol("text/csv", "timings.csv"), "doc.plaintext");

        let thumb = r("thumb", "image/png", "scene.png");
        let s = shown_of("other", &[r("file", "application/octet-stream", "scene.blend"), thumb.clone()], None);
        assert_eq!((s.card, s.picture.as_ref()), (false, Some(&thumb)), "an other with a thumbnail: its picture");
    }

    /// A file shared as it is shows as what the file is, by its type, else its name's extension (James, 1018 [10831]:
    /// an mp4 shared so was an empty box): an image draws itself, a video or a sound the Mac plays is one, anything
    /// else (a .webm, a .zip) is a file card.
    #[test]
    fn a_file_shared_as_it_is_shows_as_what_it_is() {
        let png = r("file", "image/png", "shot.png");
        let s = shown_of("other", std::slice::from_ref(&png), None);
        assert_eq!((s.kind.as_str(), s.picture.as_ref(), s.card), ("image", Some(&png), false));
        let s = shown_of("other", &[r("file", "application/octet-stream", "demo.mp4")], None);
        assert_eq!((s.kind.as_str(), s.picture.is_none(), s.card), ("video", true, false));
        assert_eq!(shown_of("other", &[r("file", "audio/x-m4a", "memo.m4a")], None).kind, "audio");
        for (mime, name) in [("video/webm", "clip.webm"), ("application/zip", "build.zip"), ("image/heic", "IMG_1.heic")] {
            let s = shown_of("other", &[r("file", mime, name)], None);
            assert_eq!((s.kind.as_str(), s.card), ("other", true), "{name}");
        }
        assert_eq!(file_symbol("application/zip", "build.zip"), "doc.zipper");
    }

    #[test]
    fn its_words_are_swifts() {
        assert_eq!(label("video"), "Video");
        assert_eq!(label("page"), "Review page");
        assert_eq!(label("timeline"), "Resolve cut");
        assert_eq!(symbol("audio"), "waveform");
        assert_eq!(timecode(6.), "0:06");
        assert_eq!(timecode(3723.9), "1:02:03");
        assert_eq!(timecode(f64::NAN), "–");
        assert_eq!(bytes(312), "312 bytes");
        assert_eq!(bytes(4_200_000), "4.2 MB");
    }

    /// Eight tiles at most, the last "+n" for itself and the rest; clicked, all of them.
    #[test]
    fn the_grid_shows_eight_the_last_saying_how_many_more() {
        assert_eq!(grid_count(5, false), (5, 0));
        assert_eq!(grid_count(8, false), (8, 0));
        assert_eq!(grid_count(9, false), (8, 2));
        assert_eq!(grid_count(12, false), (8, 5));
        assert_eq!(grid_count(12, true), (12, 0));
    }

    /// h/l ring the tiles drawn: with more than eight, the eighth is its "+n" ("3 more files"), whose ↩ shows them all
    /// (PostKeys.swift); once they are, each is its own.
    #[test]
    fn the_ring_takes_the_eight_drawn_the_last_its_more() {
        use crate::ring::{Kind, items};
        let ctx = PostCtx::new(next_board::fixture(), "ch_30003");
        let files: Vec<_> = (1..=10).map(|i| serde_json::json!({"file": {"id": format!("file_{}", 500 + i)}})).collect();
        let post: next_board::Post = serde_json::from_value(serde_json::json!({"id": "post_1", "blocks": [{"id": "b0", "files": {"files": files}}]})).unwrap();
        let ring = items(&post, false, &ctx);
        assert_eq!(ring.len(), 8, "{ring:?}");
        assert_eq!(ring[7].label, "3 more files");
        assert_eq!(ring[7].kind, Kind::More(more_key("post_1", 0)));
        assert_eq!(ring[7].id, "file file_508", "ringed on its tile");
        ctx.state.borrow_mut().expanded.insert(more_key("post_1", 0));
        let ring = items(&post, false, &ctx);
        assert_eq!(ring.len(), 10);
        assert!(ring.iter().all(|i| i.kind == Kind::File));
    }

    /// The fixture's files, as their posts draw them: the video its poster and length, the PDF its kind, the CSV a
    /// file card; a picture with two versions draws the one its post attached.
    #[test]
    fn the_fixtures_files_show_as_their_kinds() {
        let ctx = PostCtx::new(next_board::fixture(), "ch_30003");
        let v = ctx.shown("file_9002", None);
        assert_eq!((v.kind.as_str(), v.picture.as_ref().map(|r| r.role.as_str()), v.duration), ("video", Some("poster"), Some(6.)));
        assert_eq!(ctx.shown("file_9003", None).kind, "document");
        let csv = ctx.shown("file_9004", None);
        assert!(csv.card && csv.kind == "other", "{csv:?}");
        assert_eq!(ctx.shown("file_9001", Some("ver_9101")).number, Some(1));
        assert!(ctx.shown("file_9001", None).number.unwrap_or(0) > 1, "its newest");
        // a screen the fixture holds only as bytes: a picture
        assert_eq!(ctx.shown("file_3711", None).kind, "image");
    }
}
