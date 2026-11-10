//! A reply's files going up from the box (VEL-84), as the Mac app's composer sends them (Uploader.swift): each starts
//! going up when its chip is added (`Board::start_upload`), its chip shows how far it's got (`Board::upload_state`), and
//! the reply goes once they're all up, the post naming the files they made (`Board::send_uploaded`).

use serde_json::{Value, json};

/// How one of a reply's files is going up.
#[derive(Clone, Debug, PartialEq)]
pub enum UploadState {
    /// being read and hashed: nothing sent yet (Swift's chip shows its loader, not the ring)
    Preparing,
    /// how many bytes core has so far, of all of them
    Going { sent: u64, of: u64 },
    /// up, and a file made of it at its first version: what the post names
    Done { file: String, version: String },
    /// why it didn't go up
    Failed(String),
}

impl UploadState {
    /// still on its way (the reply waits for it)
    pub fn going(&self) -> bool {
        matches!(self, UploadState::Preparing | UploadState::Going { .. })
    }

    /// every byte is up, and core is still making them a file (a big one's parts stitched, then CreateFile)
    pub fn finishing(&self) -> bool {
        matches!(self, UploadState::Going { sent, of } if *of > 0 && sent >= of)
    }

    /// how far, 0 to 1: a done one is all the way
    pub fn fraction(&self) -> f32 {
        match self {
            UploadState::Going { sent, of } if *of > 0 => (*sent as f64 / *of as f64).clamp(0., 1.) as f32,
            UploadState::Going { .. } | UploadState::Done { .. } => 1.,
            _ => 0.,
        }
    }

    /// whole percent, as the chip writes it ("42%"): 100 only once it's done, so a file core is still making says 99
    pub fn percent(&self) -> u32 {
        match self {
            UploadState::Done { .. } => 100,
            s => ((s.fraction() * 100.).floor() as u32).min(99),
        }
    }
}

/// The file kind (core's FileKind) and its rendition's role a reply's file goes up as, by its type, as the Mac's
/// Uploader sorts them (`kind(for:)`, and `file`'s role): images and videos as themselves, PDFs and text as
/// documents, USDZ as a model, anything else as a file. Next sends the bytes as they are: no resize, no re-encode.
pub fn kind_of(mime: &str, name: &str) -> (&'static str, &'static str) {
    let mime = mime.to_ascii_lowercase();
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    if mime.starts_with("image/") {
        ("FILE_KIND_IMAGE", "image")
    } else if mime.starts_with("video/") {
        ("FILE_KIND_VIDEO", "video")
    } else if mime == "application/pdf" || mime.starts_with("text/") {
        ("FILE_KIND_DOCUMENT", "document")
    } else if ext == "usdz" || mime == "model/vnd.usdz+zip" {
        ("FILE_KIND_MODEL", "usdz")
    } else {
        ("FILE_KIND_OTHER", "file")
    }
}

/// How much of a file's start `image_size` needs: a JPEG's size comes after its EXIF, which can hold a thumbnail.
pub const IMAGE_HEAD: u64 = 256 * 1024;

/// An image's width and height in pixels, read from its first bytes (PNG, JPEG, GIF, WebP), as Swift's Uploader
/// gives them with its rendition; None for anything else, or a size core wouldn't take (1 to 16384 a side). A JPEG's
/// EXIF turn (portrait photos) isn't read: its stored size is given.
pub fn image_size(head: &[u8]) -> Option<(u32, u32)> {
    let be16 = |b: &[u8], i: usize| -> Option<u32> { Some(u16::from_be_bytes([*b.get(i)?, *b.get(i + 1)?]) as u32) };
    let le16 = |b: &[u8], i: usize| -> Option<u32> { Some(u16::from_le_bytes([*b.get(i)?, *b.get(i + 1)?]) as u32) };
    let be32 = |b: &[u8], i: usize| -> Option<u32> { Some(u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?)) };
    let size = if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        (be32(head, 16)?, be32(head, 20)?)
    } else if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        (le16(head, 6)?, le16(head, 8)?)
    } else if head.len() >= 30 && &head[0..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        match &head[12..16] {
            b"VP8X" => {
                let w = u32::from_le_bytes([head[24], head[25], head[26], 0]) + 1;
                let h = u32::from_le_bytes([head[27], head[28], head[29], 0]) + 1;
                (w, h)
            }
            b"VP8 " => (le16(head, 26)? & 0x3fff, le16(head, 28)? & 0x3fff),
            b"VP8L" => {
                let b = u32::from_le_bytes(head.get(21..25)?.try_into().ok()?);
                ((b & 0x3fff) + 1, ((b >> 14) & 0x3fff) + 1)
            }
            _ => return None,
        }
    } else if head.starts_with(&[0xff, 0xd8]) {
        // JPEG: the segments to the first frame header (SOF0..SOF15, not DHT, JPG or DAC)
        let mut i = 2;
        loop {
            while head.get(i) == Some(&0xff) && head.get(i + 1) == Some(&0xff) {
                i += 1;
            }
            if head.get(i) != Some(&0xff) {
                return None;
            }
            let marker = *head.get(i + 1)?;
            if (0xc0..=0xcf).contains(&marker) && ![0xc4, 0xc8, 0xcc].contains(&marker) {
                break (be16(head, i + 7)?, be16(head, i + 5)?);
            }
            i += 2 + be16(head, i + 2)? as usize;
        }
    } else {
        return None;
    };
    let ok = |n: u32| (1..=16384).contains(&n);
    (ok(size.0) && ok(size.1)).then_some(size)
}

/// A post's blocks: its words (none when there are none, so a reply of files alone is its files), then one Files
/// block naming each file at its version.
pub fn post_blocks(text: &str, files: &[(String, String)]) -> Value {
    let mut blocks = vec![];
    if !text.is_empty() || files.is_empty() {
        blocks.push(json!({"text": {"markdown": text}}));
    }
    if !files.is_empty() {
        let refs: Vec<Value> = files.iter().map(|(f, v)| json!({"file": {"id": f}, "version": {"id": v}})).collect();
        blocks.push(json!({"files": {"files": refs}}));
    }
    Value::Array(blocks)
}

/// Why a reply can't go yet for one of its files: still on its way, or it didn't go up. None: every one's up.
pub fn waiting(names_states: &[(String, Option<UploadState>)]) -> Option<String> {
    let going: Vec<&str> = names_states.iter().filter(|(_, s)| s.as_ref().is_some_and(UploadState::going)).map(|(n, _)| n.as_str()).collect();
    if let Some((name, Some(UploadState::Failed(why)))) = names_states.iter().find(|(_, s)| matches!(s, Some(UploadState::Failed(_)))) {
        return Some(format!("{name} didn't upload: {why}"));
    }
    match going.len() {
        0 => None,
        1 => Some(format!("{} is still uploading", going[0])),
        n => Some(format!("{n} files are still uploading")),
    }
}

// ---- the fixture's

/// The fixture's uploads, staged by the file's name so a test or a still can show each state: `…-uploading-42…` stays
/// at 42%, `…-preparing…` stays before its first byte, `…-failed…` didn't go up; anything else is up at once. Kept for
/// the thread (the fixture is one thread's, as its board is), by ticket.
#[derive(Default)]
struct Staged {
    next: u64,
    states: std::collections::HashMap<u64, UploadState>,
    cancelled: Vec<u64>,
}

thread_local! {
    static STAGED: std::cell::RefCell<Staged> = std::cell::RefCell::default();
}

/// What a fixture's file named so goes up as.
pub fn staged_state(name: &str, n: u64) -> UploadState {
    let lower = name.to_ascii_lowercase();
    if let Some(rest) = lower.split("-uploading-").nth(1) {
        let pct: u64 = rest.chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap_or(50);
        return UploadState::Going { sent: pct.min(100), of: 100 };
    }
    if lower.contains("-preparing") {
        return UploadState::Preparing;
    }
    if lower.contains("-failed") {
        return UploadState::Failed("core: 413 files are at most 5 GB here".into());
    }
    UploadState::Done { file: format!("file_up{n}"), version: format!("ver_up{n}") }
}

impl crate::FixtureBoard {
    pub(crate) fn fixture_start_upload(&mut self, file: &crate::Attachment) -> Option<u64> {
        Some(STAGED.with(|s| {
            let mut s = s.borrow_mut();
            s.next += 1;
            let t = s.next;
            s.states.insert(t, staged_state(&file.name, t));
            t
        }))
    }

    pub(crate) fn fixture_upload_state(&self, ticket: u64) -> Option<UploadState> {
        STAGED.with(|s| s.borrow().states.get(&ticket).cloned())
    }

    pub(crate) fn fixture_cancel_upload(&mut self, ticket: u64) {
        STAGED.with(|s| {
            let mut s = s.borrow_mut();
            s.states.remove(&ticket);
            s.cancelled.push(ticket);
        });
    }

    /// Every staged upload still going is up now (a test's moment where they finish).
    pub fn finish_uploads(&mut self) {
        STAGED.with(|s| {
            for (t, st) in s.borrow_mut().states.iter_mut() {
                if st.going() {
                    *st = UploadState::Done { file: format!("file_up{t}"), version: format!("ver_up{t}") };
                }
            }
        });
    }

    /// the uploads stopped as their chips went
    pub fn cancelled_uploads(&self) -> Vec<u64> {
        STAGED.with(|s| s.borrow().cancelled.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_files_kind_and_role_are_its_types_as_the_macs_uploader_sorts_them() {
        assert_eq!(kind_of("image/png", "shot.png"), ("FILE_KIND_IMAGE", "image"));
        assert_eq!(kind_of("video/quicktime", "clip.mov"), ("FILE_KIND_VIDEO", "video"));
        assert_eq!(kind_of("application/pdf", "report.pdf"), ("FILE_KIND_DOCUMENT", "document"));
        assert_eq!(kind_of("text/plain", "notes.txt"), ("FILE_KIND_DOCUMENT", "document"));
        assert_eq!(kind_of("application/octet-stream", "room.usdz"), ("FILE_KIND_MODEL", "usdz"));
        assert_eq!(kind_of("audio/mpeg", "take.mp3"), ("FILE_KIND_OTHER", "file"), "audio is a file on the Mac too");
        assert_eq!(kind_of("application/zip", "a.zip"), ("FILE_KIND_OTHER", "file"));
    }

    #[test]
    fn a_posts_blocks_are_its_words_then_its_files() {
        let files = [("file_7".to_string(), "ver_70".to_string()), ("file_8".to_string(), "ver_80".to_string())];
        assert_eq!(
            post_blocks("See these", &files),
            json!([{"text": {"markdown": "See these"}}, {"files": {"files": [
                {"file": {"id": "file_7"}, "version": {"id": "ver_70"}}, {"file": {"id": "file_8"}, "version": {"id": "ver_80"}}]}}])
        );
        assert_eq!(post_blocks("", &files[..1]), json!([{"files": {"files": [{"file": {"id": "file_7"}, "version": {"id": "ver_70"}}]}}]));
        assert_eq!(post_blocks("hi", &[]), json!([{"text": {"markdown": "hi"}}]));
    }

    #[test]
    fn a_chip_says_how_far_and_a_reply_waits_for_its_files() {
        let going = UploadState::Going { sent: 421, of: 1000 };
        assert_eq!((going.percent(), going.going()), (42, true));
        assert_eq!(UploadState::Going { sent: 1000, of: 1000 }.percent(), 99, "100 only once its file is made");
        assert!(UploadState::Going { sent: 1000, of: 1000 }.finishing() && !going.finishing() && !UploadState::Preparing.finishing());
        assert_eq!(UploadState::Done { file: "f".into(), version: "v".into() }.percent(), 100);
        assert_eq!((UploadState::Preparing.percent(), UploadState::Preparing.going()), (0, true));
        assert!(!UploadState::Failed("x".into()).going());
        let s = |n: &str, st: Option<UploadState>| (n.to_string(), st);
        let done = Some(UploadState::Done { file: "f".into(), version: "v".into() });
        assert_eq!(waiting(&[s("a.png", done.clone())]), None);
        assert_eq!(waiting(&[s("a.png", Some(going.clone())), s("b.png", done.clone())]), Some("a.png is still uploading".into()));
        assert_eq!(waiting(&[s("a.png", Some(going.clone())), s("b.png", Some(UploadState::Preparing))]), Some("2 files are still uploading".into()));
        assert_eq!(
            waiting(&[s("a.png", Some(going)), s("b.png", Some(UploadState::Failed("core: 413 too big".into())))]),
            Some("b.png didn't upload: core: 413 too big".into()),
            "a failure is said first: waiting won't help it"
        );
        assert_eq!(waiting(&[s("a.png", None)]), None, "no upload started: the board sends it as it is");
    }

    #[test]
    fn an_images_size_is_read_from_its_first_bytes() {
        let png = include_bytes!("../fixtures/img/file_2610.png");
        let (w, h) = image_size(png).expect("a PNG's size");
        assert_eq!((w, h), (u32::from_be_bytes(png[16..20].try_into().unwrap()), u32::from_be_bytes(png[20..24].try_into().unwrap())));
        assert!(w > 1 && h > 1);
        let gif = [b"GIF89a".as_slice(), &[0x40, 0x01, 0xf0, 0x00]].concat();
        assert_eq!(image_size(&gif), Some((320, 240)));
        // a JPEG: SOI, an APP0 of 16 bytes, then SOF0 with height 480 and width 640
        let jpeg = [&[0xffu8, 0xd8, 0xff, 0xe0, 0x00, 0x10][..], &[0u8; 14], &[0xff, 0xc0, 0x00, 0x11, 0x08, 0x01, 0xe0, 0x02, 0x80, 0x03]].concat();
        assert_eq!(image_size(&jpeg), Some((640, 480)));
        // its DHT first: not a frame
        let jpeg2 = [&[0xffu8, 0xd8, 0xff, 0xc4, 0x00, 0x04, 0, 0][..], &[0xff, 0xc2, 0x00, 0x11, 0x08, 0x00, 0x10, 0x00, 0x20]].concat();
        assert_eq!(image_size(&jpeg2), Some((32, 16)), "progressive, after its DHT");
        // WebP, extended: 1+canvas, 24 bits each
        let mut webp = b"RIFF\0\0\0\0WEBPVP8X".to_vec();
        webp.extend([0u8; 8]);
        webp.extend([0x3f, 0x01, 0x00, 0xef, 0x00, 0x00]);
        assert_eq!(image_size(&webp), Some((320, 240)));
        assert_eq!(image_size(b"%PDF-1.7"), None);
        assert_eq!(image_size(&[0xff, 0xd8, 0xff]), None, "cut short");
        let huge = [b"GIF89a".as_slice(), &[0xff, 0xff, 0x01, 0x00]].concat();
        assert_eq!(image_size(&huge), None, "more than core takes");
    }

    #[test]
    fn the_fixtures_uploads_are_staged_by_their_names() {
        assert_eq!(staged_state("render-uploading-42.png", 1), UploadState::Going { sent: 42, of: 100 });
        assert_eq!(staged_state("clip-preparing.mov", 2), UploadState::Preparing);
        assert!(matches!(staged_state("notes-failed.pdf", 3), UploadState::Failed(_)));
        assert_eq!(staged_state("shot.png", 4), UploadState::Done { file: "file_up4".into(), version: "ver_up4".into() });
    }
}
