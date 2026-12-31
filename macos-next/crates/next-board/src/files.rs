//! Files on the board: the fixture behind `Board`'s file methods (fixtures/files.json, its bytes in fixtures/media), and
//! the few readings of the API's file types that every view makes the same way.
//!
//! The fixture has two kinds of file: the real ones the Planning and Updates threads attach (as their posts' `linked`
//! summaries describe them; their pictures are fixtures/img's), and four made for the files screen, posted in
//! "Spike results": an image with two versions and pinned notes, a video with timed notes, a PDF and a CSV.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::json;

use crate::pb::__buffa::oneof::block::Family as F;
use crate::pb::__buffa::oneof::file::Kind as K;
use crate::pb::{
    CreateNoteRequest, File, FilePost, FileSummary, FileVersion, Folder, Linked, ListPostsResponse,
    ChannelFile as ThreadFile, ListChannelFilesResponse as ListThreadFilesResponse, Note, Post, Rendition,
};
use crate::{FixtureBoard, from};

const FILES: &str = include_str!("../fixtures/files.json");

/// What a file is, by the name the API's summaries use: image, video, audio, page, model, document, timeline, other.
pub fn kind_name(f: &File) -> &'static str {
    match &f.kind {
        Some(K::Image(_)) => "image",
        Some(K::Video(_)) => "video",
        Some(K::Audio(_)) => "audio",
        Some(K::Page(_)) => "page",
        Some(K::Model(_)) => "model",
        Some(K::Document(_)) => "document",
        Some(K::Timeline(_)) => "timeline",
        Some(K::Custom(_)) => "custom",
        Some(K::Other(_)) | None => "other",
    }
}

/// What a version shows as: its file's kind, or for one shared as it is (kind "other", its original with role "file"),
/// what that file is (Swift's `version?.asIs?.kind ?? asset.kind`).
pub fn shown_kind(f: &File, v: Option<&FileVersion>) -> &'static str {
    match (kind_name(f), v.and_then(main)) {
        ("other", Some(r)) if r.role == "file" => as_is(&r.mime, &r.name),
        (kind, _) => kind,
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

/// The version a post or a link names, else the latest.
pub fn version<'a>(f: &'a File, id: Option<&str>) -> Option<&'a FileVersion> {
    id.and_then(|id| f.versions.iter().find(|v| v.id == id)).or_else(|| f.versions.first()).or(f.latest.as_option())
}

/// What a viewer loads: the first rendition that isn't a thumbnail, a poster or a waveform.
pub fn main(v: &FileVersion) -> Option<&Rendition> {
    v.renditions.iter().find(|r| !matches!(r.role.as_str(), "thumb" | "thumbnail" | "poster" | "waveform"))
}

/// A member's picture (their `avatar_url`: `/media/<sha>/avatar.webp…` on the board's address, a 512 px square) as a
/// rendition `Board::media` fetches and keeps by its sha; None without one (their initials, then).
pub fn avatar(avatar_url: Option<&str>) -> Option<Rendition> {
    let url = avatar_url.filter(|u| !u.is_empty())?;
    let sha = url.split("/media/").nth(1).and_then(|s| s.split('/').next()).unwrap_or_default();
    Some(Rendition { url: url.into(), sha256: sha.into(), name: "avatar.webp".into(), mime: "image/webp".into(), ..Default::default() })
}

/// A member's picture on this Mac, for their face (`avatar` of their `avatar_url`); None: they have none (their
/// initials), or it's on its way (the board fetches it the first time it's asked, then the screens draw again).
pub fn member_picture(board: &(impl crate::Board + ?Sized), avatar_url: Option<&str>) -> Option<PathBuf> {
    board.media(&avatar(avatar_url)?)
}

/// The face of the one with this handle among `members`, for a face that knows only a handle (a pin's author, a
/// project's lead, a card's owner): their picture (`member_picture`) and whether they're an agent (a rounded square).
pub fn handle_face(board: &(impl crate::Board + ?Sized), members: &[crate::Member], handle: &str) -> (Option<PathBuf>, bool) {
    let Some(m) = members.iter().find(|m| !handle.is_empty() && m.handle == handle) else { return (None, false) };
    let agent = matches!(m.kind.as_known(), Some(crate::pb::member::Kind::KIND_AGENT | crate::pb::member::Kind::KIND_ROBOT));
    (member_picture(board, m.avatar_url.as_deref()), agent)
}

/// The widths the server makes copies of an image at (`/media/…?w=`): server/renditions.py's `WIDTHS`, MediaCache.swift's
/// `Rendition.widths`.
pub const WIDTHS: [u32; 6] = [160, 320, 640, 1280, 1920, 2560];
/// The most pixels on its long side a tile in a strip of files asks for (FileStill's `maxPixel: 320` in Swift's tiles).
pub const TILE_PX: u32 = 320;
/// The same for a file alone in its block, drawn large (Swift's card: `maxPixel: 900`).
pub const CARD_PX: u32 = 900;
/// The types the server makes copies of (renditions.py's `RESIZABLE`), and the extensions that say so when a file has no
/// type (Swift's `Rendition.extensions`).
const RESIZABLE: [&str; 6] = ["image/png", "image/jpeg", "image/webp", "image/gif", "image/tiff", "image/bmp"];
const RESIZABLE_EXTENSIONS: [&str; 8] = ["png", "jpg", "jpeg", "webp", "gif", "tif", "tiff", "bmp"];

/// The smallest of `WIDTHS` at least `px` wide, the largest when it's bigger than all (Swift's `Rendition.snap`).
pub fn snap(px: u32) -> u32 {
    WIDTHS.into_iter().find(|w| *w >= px).unwrap_or(WIDTHS[WIDTHS.len() - 1])
}

/// The width to ask the server for a copy of `r` at most `max_px` on its long side (`?w=`, snapped), or None for the
/// original: it's that small already, or isn't an image the server makes copies of (Swift's `Rendition.width(for:
/// maxPixel:)`).
pub fn sized_width(r: &Rendition, max_px: u32) -> Option<u32> {
    let w = snap(max_px);
    if let (Some(fw), Some(fh)) = (r.width, r.height)
        && i64::from(fw.max(fh)) <= i64::from(w)
    {
        return None;
    }
    let resizable = if r.mime.is_empty() {
        let ext = Path::new(&r.name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        RESIZABLE_EXTENSIONS.contains(&ext.as_str())
    } else {
        RESIZABLE.contains(&r.mime.as_str())
    };
    resizable.then_some(w)
}

/// A picture of it: the image itself, else a poster or a thumbnail.
pub fn picture(v: &FileVersion) -> Option<&Rendition> {
    picture_of(&v.renditions)
}

/// `picture`, from a version's renditions as a summary of it has them (a post's linked files).
pub fn picture_of(renditions: &[Rendition]) -> Option<&Rendition> {
    renditions
        .iter()
        .find(|r| r.role == "image")
        .or_else(|| renditions.iter().find(|r| matches!(r.role.as_str(), "poster" | "thumb" | "thumbnail")))
}

/// What a Files block draws for a file, at a version (the latest when unset).
pub fn summary(f: &File, version_id: Option<&str>) -> FileSummary {
    let v = version(f, version_id);
    let renditions = v.map(|v| serde_json::to_value(&v.renditions).unwrap()).unwrap_or(json!([]));
    let main = v.and_then(main).map(|r| serde_json::to_value(r).unwrap());
    from(json!({"id": f.id, "name": f.name, "kind": kind_name(f), "version": v.map(|v| json!({"id": v.id})),
                "number": v.map(|v| v.number), "main": main, "renditions": renditions}))
}

/// A file as GetFile has it, from what a post's `linked` says of it: one version, the one it names.
fn file_of(s: &FileSummary) -> File {
    let ver = json!({"id": s.version.as_option().map(|v| v.id.clone()).unwrap_or_default(), "number": s.number.unwrap_or(1),
                     "renditions": serde_json::to_value(&s.renditions).unwrap()});
    let main = s.main.as_option();
    let kind = match s.kind.as_str() {
        "image" => json!({"width": main.and_then(|m| m.width), "height": main.and_then(|m| m.height)}),
        _ => json!({}),
    };
    let kind_key = match s.kind.as_str() {
        k @ ("image" | "video" | "audio" | "page" | "model" | "document" | "timeline") => k,
        _ => "other",
    };
    from(json!({"id": s.id, "name": s.name, "path": s.name, "project": "board", "versionCount": 1, "latest": ver,
                "versions": [ver], kind_key: kind}))
}

#[derive(serde::Deserialize)]
struct Doc {
    files: Vec<serde_json::Value>,
    notes: Vec<serde_json::Value>,
    posts: HashMap<String, Vec<serde_json::Value>>,
    folders: Vec<serde_json::Value>,
}

pub(crate) struct Fixture {
    files: Vec<File>,
    notes: Vec<Note>,
    folders: Vec<Folder>,
    /// the real threads' files, as their posts' `linked` describes them
    linked: Vec<FileSummary>,
    /// where each rendition's bytes are, by sha256
    media: HashMap<String, PathBuf>,
    next_note: u64,
    /// set (`log_media`): every rendition `media` and `media_sized` are asked for, in order: its sha256, and the size
    /// asked (`media_sized`'s; None: `media`'s, the original)
    asked: Option<AskedLog>,
}

/// The renditions a screen asked bytes of (`FixtureBoard::log_media`), in order: each one's sha256, and the most pixels
/// on its long side it asked for (`Board::media_sized`), None for the original (`Board::media`).
pub type AskedLog = std::sync::Arc<std::sync::Mutex<Vec<(String, Option<u32>)>>>;

fn dir() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

impl Fixture {
    /// The fixture, and the posts it adds to threads (thread id, posts).
    pub(crate) fn new() -> (Fixture, Vec<(String, Vec<Post>)>) {
        let doc: Doc = serde_json::from_str(FILES).expect("fixtures/files.json");
        let files: Vec<File> = doc.files.into_iter().map(from).collect();
        let notes: Vec<Note> = doc.notes.into_iter().map(from).collect();
        let folders: Vec<Folder> = doc.folders.into_iter().map(from).collect();
        let posts = doc.posts.into_iter().map(|(t, ps)| (t, ps.into_iter().map(from).collect())).collect();
        let mut linked: Vec<FileSummary> = vec![];
        for text in [crate::PLANNING, crate::UPDATES] {
            let r: ListPostsResponse = serde_json::from_str(text).expect("posts the API's types read");
            linked.extend(r.linked.as_option().map(|l| l.files.clone()).unwrap_or_default());
        }
        let mut media = HashMap::new();
        for f in &files {
            for r in f.versions.iter().flat_map(|v| &v.renditions) {
                media.insert(r.sha256.clone(), dir().join("fixtures/media").join(&r.name));
            }
        }
        for s in &linked {
            let img = crate::fixture_image(&s.id);
            if img.exists() && s.kind == "image" {
                for r in &s.renditions {
                    media.insert(r.sha256.clone(), img.clone());
                }
            }
        }
        (Fixture { files, notes, folders, linked, media, next_note: 800, asked: None }, posts)
    }

    fn summary(&self, id: &str, version: Option<&str>) -> Option<FileSummary> {
        if let Some(f) = self.files.iter().find(|f| f.id == id) {
            return Some(summary(f, version));
        }
        self.linked.iter().find(|s| s.id == id).cloned()
    }

    pub(crate) fn file(&self, id: &str) -> Option<File> {
        let mut f = match self.files.iter().find(|f| f.id == id) {
            Some(f) => f.clone(),
            None => file_of(self.linked.iter().find(|s| s.id == id)?),
        };
        f.open_notes =
            self.notes.iter().filter(|n| n.file.as_option().is_some_and(|r| r.id == id) && !n.resolved).count() as i32;
        if f.latest.as_option().is_none()
            && let Some(v) = f.versions.first().cloned()
        {
            f.latest = v.into();
        }
        Some(f)
    }

    pub(crate) fn notes(&self, file: &str) -> Vec<Note> {
        let mut ns: Vec<Note> =
            self.notes.iter().filter(|n| n.file.as_option().is_some_and(|r| r.id == file)).cloned().collect();
        // in time order, those without a timecode last (ListNotes)
        let at = |n: &Note| n.timecode.as_option().map(|d| d.seconds as f64 + d.nanos as f64 / 1e9);
        ns.sort_by(|a, b| match (at(a), at(b)) {
            (Some(x), Some(y)) => x.total_cmp(&y),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => {
                a.created_at.as_option().map(|t| t.seconds).cmp(&b.created_at.as_option().map(|t| t.seconds))
            }
        });
        ns
    }

    pub(crate) fn add_note(&mut self, me: &str, req: CreateNoteRequest) -> Option<Note> {
        let file = req.file.as_option()?.id.clone();
        if self.file(&file).is_none() || req.text.trim().is_empty() {
            return None;
        }
        self.next_note += 1;
        let tc = req.timecode.as_option().map(|d| format!("{}.{:09}s", d.seconds, d.nanos));
        let note: Note = from(json!({"id": format!("note_{}", self.next_note), "file": {"id": file},
            "version": req.version.as_option().map(|v| json!({"id": v.id})), "text": req.text.trim(), "timecode": tc,
            "x": req.x, "y": req.y, "author": {"id": "mem_2", "name": me}, "createdAt": "2026-11-07T09:00:00Z"}));
        self.notes.push(note.clone());
        Some(note)
    }

    pub(crate) fn resolve_note(&mut self, id: &str, resolved: bool) -> Option<Note> {
        let n = self.notes.iter_mut().find(|n| n.id == id)?;
        n.resolved = resolved;
        Some(n.clone())
    }

    pub(crate) fn folder(&self, path: &str) -> Option<Folder> {
        let path = path.trim_matches('/');
        self.folders.iter().find(|f| f.path == path).cloned()
    }

    pub(crate) fn media(&self, r: &Rendition) -> Option<PathBuf> {
        self.media.get(&r.sha256).filter(|p| p.exists()).cloned()
    }

    /// A rendition asked for (`Board::media`, or `media_sized` at `max_px`), noted when a test logs them.
    pub(crate) fn asked(&self, r: &Rendition, max_px: Option<u32>) {
        if let Some(log) = &self.asked {
            log.lock().unwrap().push((r.sha256.clone(), max_px));
        }
    }

    /// Whether the board has the file: one of the fixture's, or a real thread's.
    pub(crate) fn has(&self, id: &str) -> bool {
        self.files.iter().any(|f| f.id == id) || self.linked.iter().any(|s| s.id == id)
    }

    /// A file deleted (DeleteFile, file_writes.rs): it, its versions and notes go, and the Mac's folder no longer says
    /// it's on the board (the file there isn't touched). What went, each where it was, to put back.
    pub(crate) fn remove(&mut self, id: &str) -> Removed {
        fn take<T>(list: &mut Vec<T>, gone: impl Fn(&T) -> bool) -> Vec<(usize, T)> {
            let mut out = vec![];
            for (i, x) in std::mem::take(list).into_iter().enumerate() {
                if gone(&x) { out.push((i, x)) } else { list.push(x) }
            }
            out
        }
        let mut entries = vec![];
        for (i, folder) in self.folders.iter_mut().enumerate() {
            for (j, e) in folder.entries.iter_mut().enumerate() {
                if e.file.as_option().is_some_and(|f| f.id == id) {
                    e.file = Default::default();
                    entries.push((i, j));
                }
            }
        }
        Removed {
            files: take(&mut self.files, |f| f.id == id),
            notes: take(&mut self.notes, |n| n.file.as_option().is_some_and(|r| r.id == id)),
            linked: take(&mut self.linked, |s| s.id == id),
            entries,
        }
    }

    /// A deletion core turned down, put back where each thing was.
    pub(crate) fn restore(&mut self, id: &str, r: Removed) {
        fn put<T>(list: &mut Vec<T>, items: Vec<(usize, T)>) {
            for (i, x) in items {
                let at = i.min(list.len());
                list.insert(at, x);
            }
        }
        put(&mut self.files, r.files);
        put(&mut self.notes, r.notes);
        put(&mut self.linked, r.linked);
        for (i, j) in r.entries {
            if let Some(e) = self.folders.get_mut(i).and_then(|f| f.entries.get_mut(j)) {
                e.file = from::<crate::pb::FileRef>(json!({"id": id})).into();
            }
        }
    }
}

/// What deleting a file took out of the fixture's files, each with where it was.
#[derive(Debug, Default)]
pub(crate) struct Removed {
    files: Vec<(usize, File)>,
    notes: Vec<(usize, Note)>,
    linked: Vec<(usize, FileSummary)>,
    /// (folder, entry) whose `file` named it
    entries: Vec<(usize, usize)>,
}

/// The files a post attaches, in order: (file, the version it pins).
pub fn attached(p: &Post) -> impl Iterator<Item = (String, Option<String>)> + '_ {
    p.blocks
        .iter()
        .filter_map(|b| match &b.family {
            Some(F::Files(f)) => Some(f.files.iter()),
            _ => None,
        })
        .flatten()
        .filter_map(|x| {
            let file = x.file.as_option()?.id.clone();
            Some((file, x.version.as_option().map(|v| v.id.clone())))
        })
}

impl FixtureBoard {
    /// The Mac's watched folder as core says it (GetFolder's `root`), for a test with a folder of its own.
    pub fn set_watched_root(&mut self, root: &str) {
        for f in &mut self.files.folders {
            f.root = Some(root.to_string());
        }
    }

    /// A file of a test's own (a timeline, one published by the board), to open by its id: in no thread's list, its
    /// bytes not on this Mac.
    pub fn add_file(&mut self, file: File) {
        self.files.files.retain(|f| f.id != file.id);
        self.files.files.push(file);
        self.changes += 1;
    }

    /// dd-files: a post of a test's own in `thread`, or one there already put back as given (an agent's update_block):
    /// the board changes, as with a post coming in or changing.
    pub fn put_post(&mut self, thread: &str, post: Post) {
        match self.posts.iter_mut().find(|(t, _)| t == thread) {
            Some((_, ps)) => {
                let ps = std::sync::Arc::make_mut(ps);
                match ps.iter_mut().find(|p| p.id == post.id) {
                    Some(p) => *p = post,
                    None => ps.push(post),
                }
            }
            None => self.posts.push((thread.to_string(), std::sync::Arc::new(vec![post]))),
        }
        self.changes += 1;
    }

    /// dd-files (VEL-121): a post's activity of a test's own in `thread` (its reactions, side thread and core's
    /// references in its words), in place of what the fixture has for that post: the board changes.
    pub fn put_activity(&mut self, thread: &str, activity: crate::PostActivity) {
        let post = activity.post.as_option().map(|p| p.id.clone()).unwrap_or_default();
        let at = match self.context.iter().position(|(t, _)| t == thread) {
            Some(at) => at,
            None => {
                self.context.push((thread.to_string(), crate::ListPostsResponse::default()));
                self.context.len() - 1
            }
        };
        let list = &mut self.context[at].1.activity;
        list.retain(|a| a.post.as_option().is_none_or(|p| p.id != post));
        list.push(activity);
        self.changes += 1;
    }

    /// A test's own images, on a new post in `thread` (made if the fixture hasn't it): each an image file at one
    /// version, its bytes at its path. Their ids, in order.
    pub fn post_images(&mut self, thread: &str, paths: &[PathBuf]) -> Vec<String> {
        let mut ids = vec![];
        let mut attached = vec![];
        for (i, path) in paths.iter().enumerate() {
            let n = 70_000 + i;
            let (id, ver) = (format!("file_{n}"), format!("ver_{n}"));
            let name = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| format!("{n}.png"));
            let sha = format!("{n:064x}");
            let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
            let file: File = from(json!({"id": id, "name": name, "path": name, "project": "board", "versionCount": 1,
                "image": {}, "versions": [{"id": ver, "number": 1, "renditions": [{"role": "image", "mime": "image/png",
                "size": size.to_string(), "sha256": sha, "name": name, "url": format!("/media/{sha}/{name}")}]}]}));
            self.files.media.insert(sha, path.clone());
            self.files.files.retain(|f| f.id != id);
            self.files.files.push(file);
            attached.push(json!({"file": {"id": id}, "version": {"id": ver}}));
            ids.push(id);
        }
        self.next_post += 1;
        let post: Post = from(json!({"id": format!("post_{}", self.next_post), "channel": {"id": thread},
            "author": {"id": "mem_30", "name": "vel29-files"}, "createdAt": "2026-11-08T00:00:00Z",
            "blocks": [{"id": format!("block_{}", self.next_post), "files": {"files": attached}}]}));
        match self.posts.iter_mut().find(|(t, _)| t == thread) {
            Some((_, ps)) => std::sync::Arc::make_mut(ps).push(post),
            None => self.posts.push((thread.to_string(), std::sync::Arc::new(vec![post]))),
        }
        self.changes += 1;
        ids
    }

    /// From now on, every rendition `Board::media` and `media_sized` are asked for, in order, each with the size asked
    /// (None: the original): what a screen asked bytes of.
    pub fn log_media(&mut self) -> AskedLog {
        self.files.asked.get_or_insert_with(Default::default).clone()
    }

    pub(crate) fn fixture_thread_files(&self, thread: &str) -> ListThreadFilesResponse {
        let mut out: Vec<ThreadFile> = vec![];
        let mut linked: Vec<FileSummary> = vec![];
        for p in self.posts.iter().filter(|(t, _)| t == thread).flat_map(|(_, ps)| ps.iter()) {
            for (file, ver) in attached(p) {
                let Some(s) = self.files.summary(&file, ver.as_deref()) else { continue };
                let v = s.version.as_option().map(|v| v.id.clone());
                out.push(from(
                    json!({"post": {"id": p.id}, "file": {"id": file}, "version": v.as_ref().map(|v| json!({"id": v})),
                                     "number": s.number}),
                ));
                if !linked.iter().any(|l| l.id == s.id && l.version.as_option().map(|v| &v.id) == v.as_ref()) {
                    linked.push(s);
                }
            }
        }
        let mut r = ListThreadFilesResponse { channel_files: out, ..Default::default() };
        r.linked = Linked { files: linked, ..Default::default() }.into();
        r
    }

    pub(crate) fn fixture_file_posts(&self, file: &str) -> Vec<FilePost> {
        let mut out: Vec<(i64, FilePost)> = vec![];
        for (thread, ps) in &self.posts {
            let Some(t) = self.channels.iter().find(|t| &t.id == thread) else { continue };
            for p in ps.iter().filter(|p| attached(p).any(|(f, _)| f == file)) {
                let at = p.created_at.as_option().map(|t| t.seconds).unwrap_or(0);
                let mut fp: FilePost = from(json!({"channel": {"id": t.id, "kind": t.kind.to_i32(), "name": t.name}}));
                fp.post = p.clone().into();
                out.push((at, fp));
            }
        }
        out.sort_by_key(|p| std::cmp::Reverse(p.0));
        out.into_iter().map(|(_, p)| p).collect()
    }
}

#[cfg(test)]
mod tests {
    use crate::{Board, FixtureBoard};

    use super::*;

    #[test]
    fn a_threads_files_come_from_its_posts() {
        let b = FixtureBoard::new();
        let r = b.thread_files("ch_30002");
        let ids: Vec<&str> = r.channel_files.iter().map(|f| f.file.as_option().unwrap().id.as_str()).collect();
        assert_eq!(ids, ["file_9001", "file_9002", "file_9003", "file_9004", "file_9001"]);
        assert_eq!(r.channel_files[0].number, Some(2));
        let linked = r.linked.as_option().unwrap();
        assert_eq!(linked.files.len(), 4, "one summary per file and version");
        let updates = b.thread_files("ch_17421");
        assert_eq!(updates.channel_files.len(), 3);
        assert_eq!(updates.linked.as_option().unwrap().files[0].kind, "image");
        assert!(b.thread_files("ch_nope").channel_files.is_empty());
    }

    /// A face known only by a handle (a pin's author, a project's lead, a card's owner) has their picture, and an
    /// agent's is a rounded square (VEL-224): these drew a person's initials.
    #[test]
    fn a_handles_face_has_its_picture_and_kind() {
        let dir = std::env::temp_dir().join(format!("next-board-face-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("loupe.png");
        std::fs::write(&path, b"png").unwrap();
        let mut b = FixtureBoard::new();
        b.post_images("ch_thumbs", std::slice::from_ref(&path));
        let members: Vec<crate::Member> = vec![
            from(json!({"id": "mem_1", "handle": "loupe", "kind": "KIND_AGENT", "avatarUrl": format!("/media/{:064x}/avatar.webp", 70_000)})),
            from(json!({"id": "mem_2", "handle": "james", "kind": "KIND_PERSON"})),
        ];
        assert_eq!(handle_face(&b, &members, "loupe"), (Some(path), true));
        assert_eq!(handle_face(&b, &members, "james"), (None, false), "no picture: their initials, in a circle");
        assert_eq!(handle_face(&b, &members, ""), (None, false), "no one");
    }

    #[test]
    fn a_tests_images_on_a_post_and_the_media_asked_for() {
        let dir = std::env::temp_dir().join(format!("next-board-images-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let paths: Vec<PathBuf> = (0..3).map(|i| dir.join(format!("{i}.png"))).collect();
        for p in &paths {
            std::fs::write(p, b"png").unwrap();
        }
        let mut b = FixtureBoard::new();
        let was = b.version();
        let ids = b.post_images("ch_thumbs", &paths);
        assert_eq!(ids, ["file_70000", "file_70001", "file_70002"]);
        assert!(b.version() > was, "the board moved");
        let r = b.thread_files("ch_thumbs");
        assert_eq!(r.channel_files.len(), 3);
        let linked = &r.linked.as_option().unwrap().files;
        assert!(linked.iter().all(|s| s.kind == "image" && s.version.as_option().is_some()));
        let log = b.log_media();
        let r = &linked[1].renditions[0];
        assert_eq!(b.media(r), Some(paths[1].clone()), "its bytes are where the test put them");
        assert_eq!(*log.lock().unwrap(), [(r.sha256.clone(), None)], "and the ask is logged");
        // a copy at a size: the fixture has none, so the original's bytes, the ask logged with its size
        assert_eq!(b.media_sized(r, 160), Some(paths[1].clone()));
        assert_eq!(*log.lock().unwrap(), [(r.sha256.clone(), None), (r.sha256.clone(), Some(160))]);
        // held, failed or coming: none, as `media` gives
        b.media_held.insert(r.sha256.clone());
        assert_eq!(b.media_sized(r, 160), None);
        b.media_held.clear();
        b.media_coming.insert(r.sha256.clone(), 10);
        assert_eq!(b.media_sized(r, 160), None);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_size_asked_of_the_server_is_swifts() {
        assert_eq!([1, 80, 160, 161, 900, 2560, 9000].map(snap), [160, 160, 160, 320, 1280, 2560, 2560], "snapped up");
        let png = |w: Option<i32>, h: Option<i32>| Rendition { mime: "image/png".into(), width: w, height: h, ..Default::default() };
        assert_eq!(sized_width(&png(None, None), 80), Some(160), "size unknown: asked");
        assert_eq!(sized_width(&png(Some(4032), Some(3024)), 80), Some(160));
        assert_eq!(sized_width(&png(Some(4032), Some(3024)), 700), Some(1280));
        assert_eq!(sized_width(&png(Some(160), Some(90)), 80), None, "that small already: the original");
        assert_eq!(sized_width(&png(Some(90), Some(160)), 80), None, "on its long side");
        assert_eq!(sized_width(&png(Some(161), Some(90)), 80), Some(160));
        assert_eq!(sized_width(&png(Some(4032), None), 80), Some(160), "one side unknown: asked");
        let typed = |mime: &str, name: &str| Rendition { mime: mime.into(), name: name.into(), ..Default::default() };
        for mime in ["image/jpeg", "image/webp", "image/gif", "image/tiff", "image/bmp"] {
            assert_eq!(sized_width(&typed(mime, "x.bin"), 80), Some(160), "{mime}");
        }
        for mime in ["image/heic", "image/svg+xml", "video/mp4", "application/pdf"] {
            assert_eq!(sized_width(&typed(mime, "x.png"), 80), None, "{mime}: its type says, not its name");
        }
        assert_eq!(sized_width(&typed("", "Render.JPG"), 80), Some(160), "no type: its extension");
        assert_eq!(sized_width(&typed("", "cut.mov"), 80), None);
        assert_eq!(sized_width(&typed("", "notes"), 80), None);
    }

    #[test]
    fn a_file_has_its_versions_newest_first_and_its_open_notes() {
        let b = FixtureBoard::new();
        let f = b.file("file_9001").unwrap();
        assert_eq!(kind_name(&f), "image");
        assert_eq!(f.versions.iter().map(|v| v.number).collect::<Vec<_>>(), [2, 1]);
        assert_eq!(f.open_notes, 2);
        assert_eq!(version(&f, Some("ver_9101")).unwrap().number, 1);
        assert_eq!(version(&f, None).unwrap().number, 2);
        let v = b.file("file_9002").unwrap();
        assert_eq!(main(v.versions.first().unwrap()).unwrap().role, "video");
        assert_eq!(picture(v.versions.first().unwrap()).unwrap().role, "poster");
        // a real thread's file, from its summary
        let real = b.file("file_2610").unwrap();
        assert_eq!(kind_name(&real), "image");
        assert_eq!(real.latest.as_option().unwrap().number, 1);
        assert!(b.file("file_1").is_none());
    }

    #[test]
    fn notes_in_time_order_then_added_and_resolved() {
        let mut b = FixtureBoard::new();
        let ns = b.notes("file_9002");
        assert_eq!(ns.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(), ["note_704", "note_705", "note_706"]);
        let req: CreateNoteRequest =
            from(json!({"file": {"id": "file_9002"}, "version": {"id": "ver_9201"}, "text": " At 3s ",
                                                  "timecode": "3s"}));
        let n = b.add_note(req).unwrap();
        assert_eq!(n.text, "At 3s");
        assert_eq!(n.timecode.as_option().unwrap().seconds, 3);
        assert_eq!(b.notes("file_9002")[1].id, n.id, "in time order: after 1.5s, before 4s");
        let open = b.file("file_9002").unwrap().open_notes;
        b.resolve_note(&n.id, true).unwrap();
        assert_eq!(b.file("file_9002").unwrap().open_notes, open - 1);
        let empty: CreateNoteRequest = from(json!({"file": {"id": "file_9002"}, "text": "  "}));
        assert!(b.add_note(empty).is_none());
    }

    #[test]
    fn posts_a_file_is_on_folders_and_bytes() {
        let b = FixtureBoard::new();
        let ps = b.file_posts("file_9001");
        // two in the spike thread, and the "Every block" thread's file block names it too
        assert_eq!(ps.len(), 3);
        assert_eq!(ps[0].post.as_option().unwrap().id, "post_70008", "newest first");
        assert_eq!(ps[1].post.as_option().unwrap().id, "post_50402");
        assert_eq!(ps[1].channel.as_option().unwrap().name.as_deref(), Some("Spike results"));
        let root = b.folder("").unwrap();
        assert_eq!(root.root.as_deref(), Some("/Users/james/Pointman"));
        assert!(root.entries[0].dir);
        let renders = b.folder("renders/").unwrap();
        assert_eq!(renders.entries[0].file.as_option().unwrap().id, "file_9001");
        assert!(b.folder("nope").is_none());
        let f = b.file("file_9002").unwrap();
        let mp4 = b.media(main(f.versions.first().unwrap()).unwrap()).unwrap();
        assert!(mp4.ends_with("demo-cut.mp4") && mp4.exists());
        let real = b.file("file_2610").unwrap();
        assert!(b.media(main(real.latest.as_option().unwrap()).unwrap()).is_some(), "fixtures/img's picture");
        let tgz = b.file("file_3791").unwrap();
        assert!(b.media(main(tgz.latest.as_option().unwrap()).unwrap()).is_none(), "bytes this Mac hasn't got");
    }

    /// A thread's posts' files come summed up in its linked, as core sends them: by name and kind, not only their ids.
    #[test]
    fn a_threads_files_are_in_its_linked_by_name() {
        let b = crate::fixture();
        let linked = b.borrow().linked("ch_30002");
        let named: Vec<(String, String)> = linked.files.iter().map(|f| (f.name.clone(), f.kind.clone())).collect();
        assert!(named.contains(&("render.jpg".to_string(), "image".to_string())), "{named:?}");
        assert!(linked.files.iter().all(|f| !f.name.is_empty()));
    }
}
