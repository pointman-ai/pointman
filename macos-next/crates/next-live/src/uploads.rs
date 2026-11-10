//! A reply's files going up from the box (VEL-84), as the Mac app sends them (Uploader.swift, API.swift's `upload` and
//! `createAttachment`). Each starts on a thread of its own as its chip is added: its bytes read and hashed (sha256),
//! sent as core says (pointman-client's `upload`: through core, or to the bucket in parts), then a file made of them
//! (CreateFile {name, kind, renditions: [the bytes, by their sha256], requestId}). The chip reads how far it's got;
//! once every one's done, the reply goes as CreatePost with its words and a Files block naming each file at its
//! first version. Unlike Swift's, the bytes go as they are: an image isn't made a 4096 px JPEG, a video isn't made
//! 1080p, and nothing gets a thumbnail (core makes an image's copies at sizes itself).
//!
//! Every request is held as the board is (VEL-44): with writes only in one thread, for a post in that thread only.
//! The uploads under way are kept here by their tickets, which no two boards share.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use next_board::uploads::{IMAGE_HEAD, image_size, kind_of, post_blocks, waiting};
use next_board::{Attachment, Outgoing, Source, UploadState, io_reason};
use pointman_client::{Client, FileBytes, For};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{LiveBoard, Shared, image_prep, video_prep};

/// One upload under way, or ended and not yet sent or removed.
struct Going {
    state: UploadState,
    stop: Arc<AtomicBool>,
}

fn going() -> &'static Mutex<HashMap<u64, Going>> {
    static GOING: OnceLock<Mutex<HashMap<u64, Going>>> = OnceLock::new();
    GOING.get_or_init(Mutex::default)
}

static TICKETS: AtomicU64 = AtomicU64::new(0);

/// A pasted image's bytes, in hand.
struct Held(Arc<[u8]>);

impl pointman_client::Bytes for Held {
    fn len(&self) -> u64 {
        self.0.len() as u64
    }
    fn read(&self, range: Range<u64>) -> std::io::Result<Vec<u8>> {
        Ok(self.0[range.start as usize..range.end as usize].to_vec())
    }
}

/// How much is read at once to hash it.
const HASH_PIECE: u64 = 1 << 20;

/// Starts `file` going up for a post in `thread`: its ticket. Each change of its state bumps the board's version.
pub(crate) fn start(shared: &Arc<Shared>, client: &Client, thread: &str, file: &Attachment) -> u64 {
    let ticket = TICKETS.fetch_add(1, Ordering::Relaxed) + 1;
    let stop = Arc::new(AtomicBool::new(false));
    going().lock().unwrap().insert(ticket, Going { state: UploadState::Preparing, stop: stop.clone() });
    let (shared, client, thread, file) = (shared.clone(), client.clone(), thread.to_string(), file.clone());
    let spawned = std::thread::Builder::new().name("live-upload".into()).spawn(move || {
        let set = |state: UploadState| {
            if let Some(g) = going().lock().unwrap().get_mut(&ticket) {
                g.state = state;
            }
            shared.changed();
        };
        let made = up(&client, &thread, &file, &|sent, of| set(UploadState::Going { sent, of }), &stop);
        if stop.load(Ordering::Relaxed) {
            return;
        }
        set(match made {
            Ok((file, version)) => UploadState::Done { file, version },
            Err(why) => UploadState::Failed(why),
        });
    });
    if let Err(e) = spawned {
        set_state(ticket, UploadState::Failed(e.to_string()));
    }
    ticket
}

fn set_state(ticket: u64, state: UploadState) {
    if let Some(g) = going().lock().unwrap().get_mut(&ticket) {
        g.state = state;
    }
}

pub(crate) fn state(ticket: u64) -> Option<UploadState> {
    going().lock().unwrap().get(&ticket).map(|g| g.state.clone())
}

/// Stops it between requests, and lets it go.
pub(crate) fn cancel(ticket: u64) {
    if let Some(g) = going().lock().unwrap().remove(&ticket) {
        g.stop.store(true, Ordering::Relaxed);
    }
}

/// One file's bytes up and a file made of them, blocking: (the file, its version). `sent(bytes, of)` hears how far. A
/// picture goes as Swift's Uploader sends it (image_prep.rs): its 4096 px JPEG and a 640 px thumbnail, both up, then one
/// file of the two; a GIF keeps its frames, and one ImageIO can't read goes as it is.
pub(crate) fn up(client: &Client, thread: &str, file: &Attachment, sent: &dyn Fn(u64, u64), stop: &AtomicBool) -> Result<(String, String), String> {
    let unreadable = |e: std::io::Error| format!("couldn't read {}: {}", file.name, io_reason(&e));
    let bytes: Box<dyn pointman_client::Bytes> = match &file.source {
        Source::Path(p) => Box::new(FileBytes::open(p).map_err(unreadable)?),
        Source::Bytes(b) => Box::new(Held(b.clone())),
    };
    let (kind, role) = kind_of(&file.mime, &file.name);
    if role == "image" && !file.mime.eq_ignore_ascii_case("image/gif") {
        let whole = bytes.read(0..bytes.len()).map_err(unreadable)?;
        if let Some(p) = image_prep::prepare(&whole) {
            return up_picture(client, thread, file, &p, sent, stop);
        }
    }
    // a video on disk: its length, size and poster, as Swift reads them (video_prep.rs)
    let facts = match (&file.source, role) {
        (Source::Path(p), "video") => video_prep::read(p),
        _ => video_prep::Facts::default(),
    };
    let extras: u64 = [&facts.poster, &facts.thumb].iter().filter_map(|x| x.as_ref()).map(|(b, _)| b.len() as u64).sum();
    let of = bytes.len() + extras;
    sent(0, of);
    let sha = put_up(client, thread, &file.name, &*bytes, &file.mime, &|n| sent(n, of), stop)?;
    let mut rendition = json!({"sha256": sha, "name": file.name, "role": role, "mime": file.mime});
    if let Some((w, h)) = facts.size {
        rendition["width"] = json!(w);
        rendition["height"] = json!(h);
    }
    if let Some(d) = facts.duration {
        rendition["duration"] = json!(video_prep::duration_json(d));
    }
    let mut renditions = vec![];
    let mut done = bytes.len();
    for (part, role, name) in [(&facts.poster, "poster", "poster.jpg"), (&facts.thumb, "thumb", "thumb.jpg")] {
        if let Some((jpeg, (w, h))) = part {
            let at = done;
            let psha = put_up(client, thread, &file.name, &jpeg.as_slice(), "image/jpeg", &|n| sent(at + n, of), stop)?;
            done += jpeg.len() as u64;
            renditions.push(json!({"sha256": psha, "name": name, "role": role, "mime": "image/jpeg", "width": w, "height": h}));
        }
    }
    // an image's size, as Swift's Uploader gives it (posts draw the picture at it before its bytes come)
    if role == "image"
        && let Some((w, h)) = bytes.read(0..of.min(IMAGE_HEAD)).ok().and_then(|head| image_size(&head))
    {
        rendition["width"] = json!(w);
        rendition["height"] = json!(h);
    }
    renditions.insert(0, rendition);
    make_file(client, thread, &file.name, kind, renditions, stop)
}

/// A picture's two JPEGs up, the picture then its thumbnail (Swift's ring follows the picture alone; here both count),
/// then one file of them named `<stem>.jpg`.
fn up_picture(client: &Client, thread: &str, file: &Attachment, p: &image_prep::Prepared, sent: &dyn Fn(u64, u64), stop: &AtomicBool) -> Result<(String, String), String> {
    let (big, thumb) = (p.big.as_slice(), p.thumb.as_slice());
    let of = (big.len() + thumb.len()) as u64;
    sent(0, of);
    let sha = put_up(client, thread, &file.name, &big, "image/jpeg", &|n| sent(n, of), stop)?;
    let done = big.len() as u64;
    let tsha = put_up(client, thread, &file.name, &thumb, "image/jpeg", &|n| sent(done + n, of), stop)?;
    let name = image_prep::jpg_name(&file.name);
    let renditions = vec![
        json!({"sha256": sha, "name": name, "role": "image", "mime": "image/jpeg", "width": p.big_size.0, "height": p.big_size.1}),
        json!({"sha256": tsha, "name": "thumb.jpg", "role": "thumb", "mime": "image/jpeg", "width": p.thumb_size.0, "height": p.thumb_size.1}),
    ];
    make_file(client, thread, &name, "FILE_KIND_IMAGE", renditions, stop)
}

/// Bytes hashed (sha256, a piece at a time) and sent up as core says: their sha256.
fn put_up(client: &Client, thread: &str, name: &str, bytes: &dyn pointman_client::Bytes, mime: &str, sent: &dyn Fn(u64), stop: &AtomicBool) -> Result<String, String> {
    let of = bytes.len();
    let mut hash = Sha256::new();
    let mut at = 0;
    while at < of {
        if stop.load(Ordering::Relaxed) {
            return Err("stopped".into());
        }
        let end = (at + HASH_PIECE).min(of);
        hash.update(bytes.read(at..end).map_err(|e| format!("couldn't read {name}: {}", io_reason(&e)))?);
        at = end;
    }
    let sha: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    client.upload(bytes, &sha, mime, thread, sent, stop).map_err(|e| e.to_string())?;
    Ok(sha)
}

/// CreateFile of uploaded bytes, for a post in `thread`: (the file, its version).
fn make_file(client: &Client, thread: &str, name: &str, kind: &str, renditions: Vec<Value>, stop: &AtomicBool) -> Result<(String, String), String> {
    // removed while its last bytes went: nothing's made of them
    if stop.load(Ordering::Relaxed) {
        return Err("stopped".into());
    }
    let req = json!({"name": name, "kind": kind, "requestId": crate::create::request_id(), "renditions": renditions});
    let made: Value = futures::executor::block_on(client.call_for::<Value, Value>("CreateFile", &req, For::Thread(thread.to_string())))
        .map_err(|e| e.to_string())?;
    let f = &made["file"];
    let version = f["latest"]["id"].as_str().or_else(|| f["versions"][0]["id"].as_str());
    match (f["id"].as_str(), version) {
        (Some(id), Some(v)) => Ok((id.to_string(), v.to_string())),
        _ => Err("core made the file without a version".into()),
    }
}

/// A reply's blocks (LiveBoard's send): its words, and its files once they're up. A file whose upload `tickets` names
/// must be done (Err says why not: still uploading, or why it didn't go up); one with no upload started goes up now,
/// on this thread.
pub(crate) fn blocks(board: &LiveBoard, thread: &str, out: &Outgoing, tickets: &[u64]) -> Result<Value, String> {
    if out.files.is_empty() {
        return Ok(json!([{"text": {"markdown": out.text}}]));
    }
    let states: Vec<(String, Option<UploadState>)> =
        out.files.iter().enumerate().map(|(i, f)| (f.name.clone(), tickets.get(i).and_then(|t| state(*t)))).collect();
    if let Some(why) = waiting(&states) {
        return Err(why);
    }
    let mut files = vec![];
    for (f, (_, s)) in out.files.iter().zip(&states) {
        match s {
            Some(UploadState::Done { file, version }) => files.push((file.clone(), version.clone())),
            _ => files.push(up(&board.client, thread, f, &|_, _| {}, &AtomicBool::new(false))?),
        }
    }
    Ok(post_blocks(&out.text, &files))
}

/// The post went: its uploads are let go.
pub(crate) fn sent(tickets: &[u64]) {
    let mut g = going().lock().unwrap();
    for t in tickets {
        g.remove(t);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use next_board::{Attachment, Board, Outgoing, Source, UploadState};
    use pointman_client::Writes;
    use serde_json::{Value, json};

    use crate::LiveBoard;

    fn until(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The stand-in's switches: hold each PUT until `go`, refuse CreateFile.
    #[derive(Clone, Default)]
    struct Core {
        hold: Arc<AtomicBool>,
        refuse_file: Arc<AtomicBool>,
        files: Arc<AtomicUsize>,
    }

    /// A stand-in core with the scratch thread (thr_43983) and another (thr_28818), taking uploads through itself.
    fn core(c: Core) -> (String, next_device::stand_in::Seen) {
        next_device::stand_in::core_parallel(move |method, path, req| {
            let (route, _) = path.split_once('?').unwrap_or((path, ""));
            let ws = "/v1/workspaces/ws_1";
            match (method, route.strip_prefix(ws).unwrap_or(route)) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/channels") => (200, json!({"channels": [{"id": "ch_2", "kind": "KIND_CHANNEL", "name": "pm-velocity"}]})),
                ("GET", "/threads") => (200, json!({"threads": [{"id": "thr_43983", "title": "Scratch", "channel": {"id": "ch_2"}},
                    {"id": "thr_28818", "title": "Planning", "channel": {"id": "ch_2"}}]})),
                ("POST", "/uploads") => (201, json!({"upload": {"id": format!("upl_{}", req["sha256"].as_str().unwrap_or("")[..32].to_string()), "via": "VIA_CORE"}})),
                ("PUT", r) if r.starts_with("/uploads/") => {
                    while c.hold.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    (200, json!({"done": true}))
                }
                ("POST", "/files") => {
                    if c.refuse_file.load(Ordering::SeqCst) {
                        return (413, json!({"error": {"code": "too_big", "message": "files are at most 5 GB here"}}));
                    }
                    let n = c.files.fetch_add(1, Ordering::SeqCst) + 1;
                    (201, json!({"file": {"id": format!("file_{n}"), "name": req["name"], "latest": {"id": format!("ver_{n}0")}}}))
                }
                ("POST", "/posts") => (201, json!({"post": {"id": "post_5", "thread": req["thread"], "author": {"id": "mem_1", "name": "james"}, "blocks": req["blocks"]}})),
                _ => (200, json!({})),
            }
        })
    }

    fn board(c: &Core, writes: Writes) -> (LiveBoard, next_device::stand_in::Seen) {
        let (url, seen) = core(c.clone());
        let b = LiveBoard::open(&url, "tok").with_writes(writes);
        until("the first load", || b.loaded());
        (b, seen)
    }

    fn png(n: u8) -> Attachment {
        Attachment { name: format!("shot-{n}.png"), mime: "image/png".into(), bytes: 3, source: Source::Bytes(Arc::from(&[n, 2, 3][..])) }
    }

    fn writes(seen: &next_device::stand_in::Seen) -> Vec<(String, String, Value)> {
        let mut w: Vec<_> = seen.lock().unwrap().iter().filter(|(m, _, _)| m != "GET").cloned().collect();
        for x in &mut w {
            x.1 = x.1.split('?').next().unwrap_or("").to_string();
        }
        w
    }

    /// A chip's file goes up as it's added: its bytes by their sha256, then a file of them; the reply then names it.
    #[test]
    fn a_file_goes_up_as_its_chip_is_added_and_the_reply_names_the_file_it_made() {
        let c = Core::default();
        c.hold.store(true, Ordering::SeqCst);
        let (mut b, seen) = board(&c, Writes::All);
        let t = b.start_upload("thr_28818", &png(1)).expect("a live board uploads ahead");
        until("it's going", || matches!(b.upload_state(t), Some(UploadState::Going { .. })));
        let out = Outgoing { text: "the render".into(), files: vec![png(1)], ..Default::default() };
        let early = b.send_uploaded("thr_28818", out.clone(), &[t]).unwrap_err();
        assert_eq!(early.0, "shot-1.png is still uploading", "the reply waits for it");
        assert!(!writes(&seen).iter().any(|(_, p, _)| p.ends_with("/posts")), "nothing posted yet");
        c.hold.store(false, Ordering::SeqCst);
        until("it's up", || matches!(b.upload_state(t), Some(UploadState::Done { .. })));
        assert_eq!(b.upload_state(t), Some(UploadState::Done { file: "file_1".into(), version: "ver_10".into() }));
        let post = b.send_uploaded("thr_28818", out, &[t]).unwrap();
        assert_eq!(post.id, "post_5");
        let w = writes(&seen);
        let paths: Vec<&str> = w.iter().map(|(m, p, _)| if m == "PUT" { "PUT" } else { p.as_str() }).collect();
        assert_eq!(paths, ["/v1/workspaces/ws_1/uploads", "PUT", "/v1/workspaces/ws_1/files", "/v1/workspaces/ws_1/posts"]);
        // sha256 of [1, 2, 3]
        assert_eq!(w[0].2["sha256"], "039058c6f2c0cb492c533b0a4d14ef77cc0f78abccced5287d84a1a2011cfb81");
        assert_eq!((w[0].2["mime"].as_str(), w[0].2["size"].as_str()), (Some("image/png"), Some("3")));
        let file = &w[2].2;
        assert_eq!((file["name"].as_str(), file["kind"].as_str()), (Some("shot-1.png"), Some("FILE_KIND_IMAGE")));
        assert_eq!(file["renditions"][0]["role"], "image");
        assert_eq!(file["renditions"][0]["sha256"], w[0].2["sha256"]);
        assert_eq!(
            w[3].2["blocks"],
            json!([{"text": {"markdown": "the render"}}, {"files": {"files": [{"file": {"id": "file_1"}, "version": {"id": "ver_10"}}]}}])
        );
        assert_eq!(b.upload_state(t), None, "let go once sent");
    }

    /// One that didn't go up says why on its chip, and the reply says it rather than going without it.
    #[test]
    fn a_file_that_didnt_go_up_keeps_the_reply_back_saying_why() {
        let c = Core::default();
        c.refuse_file.store(true, Ordering::SeqCst);
        let (mut b, seen) = board(&c, Writes::All);
        let t = b.start_upload("thr_28818", &png(2)).unwrap();
        until("it fails", || matches!(b.upload_state(t), Some(UploadState::Failed(_))));
        let Some(UploadState::Failed(why)) = b.upload_state(t) else { unreachable!() };
        assert!(why.contains("files are at most 5 GB here"), "{why}");
        let out = Outgoing { text: "x".into(), files: vec![png(2)], ..Default::default() };
        let e = b.send_uploaded("thr_28818", out, &[t]).unwrap_err();
        assert!(e.0.starts_with("shot-2.png didn't upload: "), "{}", e.0);
        assert!(!writes(&seen).iter().any(|(_, p, _)| p.ends_with("/posts")));
    }

    /// A chip removed while its file's going up: it stops, and no file is made of it.
    #[test]
    fn a_removed_chips_upload_stops_and_makes_nothing() {
        let c = Core::default();
        c.hold.store(true, Ordering::SeqCst);
        let (mut b, seen) = board(&c, Writes::All);
        let t = b.start_upload("thr_28818", &png(3)).unwrap();
        until("it's going", || writes(&seen).iter().any(|(m, _, _)| m == "PUT"));
        b.cancel_upload(t);
        assert_eq!(b.upload_state(t), None);
        c.hold.store(false, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(300));
        assert!(!writes(&seen).iter().any(|(_, p, _)| p.ends_with("/files")), "no file made: {:?}", writes(&seen));
    }

    /// `send` with files and no uploads started (a caller that doesn't start them) puts them up first, then posts.
    #[test]
    fn a_reply_whose_files_werent_started_puts_them_up_as_it_goes() {
        let c = Core::default();
        let (mut b, seen) = board(&c, Writes::All);
        let out = Outgoing { text: String::new(), files: vec![png(4), png(5)], ..Default::default() };
        b.send("thr_28818", out).unwrap();
        let w = writes(&seen);
        let post = w.iter().find(|(_, p, _)| p.ends_with("/posts")).unwrap();
        assert_eq!(
            post.2["blocks"],
            json!([{"files": {"files": [{"file": {"id": "file_1"}, "version": {"id": "ver_10"}}, {"file": {"id": "file_2"}, "version": {"id": "ver_20"}}]}}]),
            "files alone: no empty words"
        );
    }

    /// Writes only in the scratch thread (VEL-44): a reply's files go up there, and nowhere else, before anything's sent.
    #[test]
    fn a_scratch_only_board_uploads_for_the_scratch_thread_only() {
        let c = Core::default();
        let (mut b, seen) = board(&c, Writes::Thread("thr_43983".into()));
        let t = b.start_upload("thr_28818", &png(6)).unwrap();
        until("it's refused", || matches!(b.upload_state(t), Some(UploadState::Failed(_))));
        assert_eq!(b.upload_state(t), Some(UploadState::Failed("CreateUpload not sent: Next writes only in thr_43983".into())));
        assert!(writes(&seen).is_empty(), "nothing left the machine: {:?}", writes(&seen));
        let out = Outgoing { text: "x".into(), files: vec![png(6)], ..Default::default() };
        assert!(b.send("thr_28818", out).is_err());
        assert!(writes(&seen).is_empty());
        let t = b.start_upload("thr_43983", &png(7)).unwrap();
        until("it's up", || matches!(b.upload_state(t), Some(UploadState::Done { .. })));
        let out = Outgoing { text: "x".into(), files: vec![png(7)], ..Default::default() };
        b.send_uploaded("thr_43983", out, &[t]).unwrap();
        assert_eq!(writes(&seen).len(), 4, "upload, its bytes, the file, the post");
    }

    /// A picture goes as Swift's Uploader sends it: its JPEG and a thumbnail up, then one file of both, named .jpg.
    #[test]
    fn a_picture_goes_up_as_a_jpeg_and_its_thumbnail() {
        let c = Core::default();
        let (mut b, seen) = board(&c, Writes::All);
        let png = include_bytes!("../../next-board/fixtures/img/file_2610.png");
        let (w, h) = next_board::uploads::image_size(png).unwrap();
        let shot = Attachment { name: "Screenshot at 16.20.png".into(), mime: "image/png".into(), bytes: png.len(), source: Source::Bytes(Arc::from(&png[..])) };
        let t = b.start_upload("thr_28818", &shot).unwrap();
        until("it's up", || matches!(b.upload_state(t), Some(UploadState::Done { .. })));
        let w_ = writes(&seen);
        let creates: Vec<&Value> = w_.iter().filter(|(_, p, _)| p.ends_with("/uploads")).map(|(_, _, r)| r).collect();
        assert_eq!(creates.len(), 2, "the picture, then its thumbnail");
        assert!(creates.iter().all(|r| r["mime"] == "image/jpeg"));
        let file = &w_.iter().find(|(_, p, _)| p.ends_with("/files")).unwrap().2;
        assert_eq!((file["name"].as_str(), file["kind"].as_str()), (Some("Screenshot at 16.20.jpg"), Some("FILE_KIND_IMAGE")));
        let r = &file["renditions"];
        assert_eq!((r[0]["role"].as_str(), r[0]["mime"].as_str(), r[0]["name"].as_str()), (Some("image"), Some("image/jpeg"), Some("Screenshot at 16.20.jpg")));
        assert_eq!((r[0]["width"].as_u64(), r[0]["height"].as_u64()), (Some(w as u64), Some(h as u64)), "a small one stays its size");
        assert_eq!((r[1]["role"].as_str(), r[1]["name"].as_str()), (Some("thumb"), Some("thumb.jpg")));
        assert!(r[1]["width"].as_u64().unwrap() <= 640 && r[1]["height"].as_u64().unwrap() <= 640);
        assert_eq!(r[0]["sha256"], creates[0]["sha256"]);
        assert_eq!(r[1]["sha256"], creates[1]["sha256"]);
        // a GIF keeps its frames: up as it is (a real one, that ImageIO could make a JPEG of)
        let mut gif = vec![];
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(2, 2, image::Rgba([200, 30, 30, 255])))
            .write_to(&mut std::io::Cursor::new(&mut gif), image::ImageFormat::Gif)
            .unwrap();
        assert!(crate::image_prep::prepare(&gif).is_some(), "a picture ImageIO reads, so only the rule keeps it a GIF");
        let anim = Attachment { name: "loop.gif".into(), mime: "image/gif".into(), bytes: gif.len(), source: Source::Bytes(Arc::from(gif)) };
        let t = b.start_upload("thr_28818", &anim).unwrap();
        until("it's up", || matches!(b.upload_state(t), Some(UploadState::Done { .. })));
        let file = &writes(&seen).into_iter().filter(|(_, p, _)| p.ends_with("/files")).last().unwrap().2;
        assert_eq!((file["name"].as_str(), file["renditions"][0]["mime"].as_str()), (Some("loop.gif"), Some("image/gif")));
        assert_eq!((file["renditions"][0]["width"].as_u64(), file["renditions"].as_array().unwrap().len()), (Some(2), 1));
    }

    /// A clip on disk goes as Swift's Uploader sends it: the clip as it is with its size and length, then its poster and
    /// thumbnail, one file of the three.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_clip_goes_up_with_its_poster_length_and_size() {
        let c = Core::default();
        let (mut b, seen) = board(&c, Writes::All);
        let clip = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../next-board/fixtures/media/demo-cut.mp4");
        let len = std::fs::metadata(&clip).unwrap().len() as usize;
        let cut = Attachment { name: "demo-cut.mp4".into(), mime: "video/mp4".into(), bytes: len, source: Source::Path(clip) };
        let t = b.start_upload("thr_28818", &cut).unwrap();
        until("it's up", || matches!(b.upload_state(t), Some(UploadState::Done { .. })));
        let w = writes(&seen);
        let creates: Vec<&Value> = w.iter().filter(|(_, p, _)| p.ends_with("/uploads")).map(|(_, _, r)| r).collect();
        assert_eq!(creates.iter().map(|r| r["mime"].as_str().unwrap()).collect::<Vec<_>>(), ["video/mp4", "image/jpeg", "image/jpeg"]);
        assert_eq!(creates[0]["size"].as_str(), Some(len.to_string().as_str()), "the clip as it is");
        let file = &w.iter().find(|(_, p, _)| p.ends_with("/files")).unwrap().2;
        assert_eq!((file["name"].as_str(), file["kind"].as_str()), (Some("demo-cut.mp4"), Some("FILE_KIND_VIDEO")));
        let r = file["renditions"].as_array().unwrap();
        assert_eq!(r.iter().map(|x| x["role"].as_str().unwrap()).collect::<Vec<_>>(), ["video", "poster", "thumb"]);
        assert!(r[0]["width"].as_u64().unwrap() > 0 && r[0]["height"].as_u64().unwrap() > 0, "its size");
        assert!(r[0]["duration"].as_str().unwrap().ends_with('s'), "its length, as core's Duration: {}", r[0]["duration"]);
        assert_eq!((r[1]["name"].as_str(), r[2]["name"].as_str()), (Some("poster.jpg"), Some("thumb.jpg")));
        assert!(r[2]["width"].as_u64().unwrap() <= 640);
    }

    /// The bytes as the chip's progress reads them: `sent` only goes up, to all of them.
    #[test]
    fn progress_goes_up_to_all_the_bytes() {
        let c = Core::default();
        let (b, _) = board(&c, Writes::All);
        let heard = Mutex::new(vec![]);
        let file = Attachment { name: "a.bin".into(), mime: "application/octet-stream".into(), bytes: 5000, source: Source::Bytes(Arc::from(vec![9u8; 5000])) };
        let made = super::up(&b.client, "thr_28818", &file, &|n, of| heard.lock().unwrap().push((n, of)), &AtomicBool::new(false)).unwrap();
        assert_eq!(made.0, "file_1");
        let heard = heard.into_inner().unwrap();
        assert_eq!(heard.first(), Some(&(0, 5000)));
        assert_eq!(heard.last(), Some(&(5000, 5000)));
        assert!(heard.windows(2).all(|w| w[0].0 <= w[1].0), "{heard:?}");
    }
}
