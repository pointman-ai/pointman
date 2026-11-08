//! The Files list's thumbnails (MediaCache.swift's `image(_:url:maxPixel:)` and its prefetch queue, for a row's
//! badge): an image file's picture made small, off the main thread, for the rows on screen only, and kept by its file
//! and version.
//!
//! A row shown with no thumbnail asks the board for its picture's bytes (`Board::media`). They're decoded, turned as
//! their EXIF says, and made to fill at most twice the badge in pixels (`MAX`: a Retina screen's), in BGRA as GPUI
//! draws, on the background executor, a few at a time (`WORKERS`). A wish whose row has gone off screen before it's
//! started is dropped. Those kept are the most recently shown: at most `KEEP` of them and `KEEP_BYTES` decoded, the
//! least recently used going first (and their textures with them: `FilesView`), never one on screen (it would only be
//! made again, and again). One that can't be decoded shows the kind's badge and isn't tried again. None is kept on disk: one is made again from the bytes the board keeps.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::RenderImage;
use image::{DynamicImage, Frame, ImageDecoder, ImageReader};

/// The badge, in points (2.5 × 2 rems).
pub const BADGE: (u32, u32) = (40, 32);
/// The most pixels a thumbnail has across and down: twice the badge, for a Retina screen.
pub const MAX: (u32, u32) = (BADGE.0 * 2, BADGE.1 * 2);
/// How many are kept at most.
pub const KEEP: usize = 128;
/// Their decoded bytes at most (one is at most 80 × 64 × 4 bytes, 20 KB: 2.5 MB in all).
pub const KEEP_BYTES: usize = KEEP * (MAX.0 * MAX.1 * 4) as usize;
/// How many are made at once.
pub const WORKERS: usize = 4;
/// How many that couldn't be decoded are remembered (so not tried again) before they're forgotten.
const FAILED: usize = 4096;

/// A thumbnail's file and version.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub file: String,
    pub version: String,
}

struct Kept {
    image: Arc<RenderImage>,
    bytes: usize,
    /// when it was last used: the smallest is the least recently used
    used: u64,
}

/// The thumbnails kept, and those waiting to be made.
#[derive(Default)]
pub struct Thumbs {
    kept: HashMap<Key, Kept>,
    bytes: usize,
    tick: u64,
    /// waiting for a worker, the oldest wish first, with where its bytes are
    queue: VecDeque<(Key, PathBuf)>,
    making: HashSet<Key>,
    /// the rows shown last frame: a wish not among them is dropped
    wanted: HashSet<Key>,
    failed: HashSet<Key>,
    /// a row shown last frame whose bytes aren't on this Mac yet (a live board fetches them): the list asks again when
    /// the board moves
    pub(crate) waiting: bool,
    made: usize,
}

impl Thumbs {
    /// The thumbnail, if it's kept.
    pub fn get(&self, key: &Key) -> Option<Arc<RenderImage>> {
        self.kept.get(key).map(|k| k.image.clone())
    }

    /// How many are kept.
    pub fn len(&self) -> usize {
        self.kept.len()
    }

    pub fn is_empty(&self) -> bool {
        self.kept.is_empty()
    }

    /// Their decoded bytes.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// How many have been made in all, those since let go too.
    pub fn made(&self) -> usize {
        self.made
    }

    /// The rows shown now: wishes for any other are dropped.
    pub fn want(&mut self, keys: HashSet<Key>) {
        self.queue.retain(|(k, _)| keys.contains(k));
        self.wanted = keys;
    }

    pub fn is_wanted(&self, key: &Key) -> bool {
        self.wanted.contains(key)
    }

    /// Kept (it counts as used now), being made, waiting, or one that couldn't be: nothing to ask the board for.
    pub fn has(&mut self, key: &Key) -> bool {
        self.tick += 1;
        if let Some(k) = self.kept.get_mut(key) {
            k.used = self.tick;
            return true;
        }
        self.making.contains(key) || self.failed.contains(key) || self.queue.iter().any(|(k, _)| k == key)
    }

    /// One to make from the bytes at `path`, once a worker's free.
    pub fn queue(&mut self, key: Key, path: PathBuf) {
        self.queue.push_back((key, path));
    }

    /// The next to make, taken by a worker if one's free: the oldest wish.
    pub fn start(&mut self) -> Option<(Key, PathBuf)> {
        if self.making.len() >= WORKERS {
            return None;
        }
        let (key, path) = self.queue.pop_front()?;
        self.making.insert(key.clone());
        Some((key, path))
    }

    /// One made (None: its bytes couldn't be decoded), and kept. Over the bounds, the least recently used go, but not
    /// those on screen (were more than `KEEP` rows ever on screen, they'd all stay): they're returned, for their
    /// textures to go too.
    pub fn done(&mut self, key: Key, image: Option<Arc<RenderImage>>) -> Vec<Arc<RenderImage>> {
        self.making.remove(&key);
        let Some(image) = image else {
            if self.failed.len() >= FAILED {
                self.failed.clear();
            }
            self.failed.insert(key);
            return vec![];
        };
        self.made += 1;
        self.tick += 1;
        let bytes = image.as_bytes(0).map_or(0, <[u8]>::len);
        let mut gone = vec![];
        if let Some(old) = self.kept.insert(key, Kept { image, bytes, used: self.tick }) {
            self.bytes -= old.bytes;
            gone.push(old.image);
        }
        self.bytes += bytes;
        while self.kept.len() > KEEP || self.bytes > KEEP_BYTES {
            let oldest = self.kept.iter().filter(|(key, _)| !self.wanted.contains(key)).min_by_key(|(_, k)| k.used);
            let Some(oldest) = oldest.map(|(key, _)| key.clone()) else { break };
            let k = self.kept.remove(&oldest).expect("kept");
            self.bytes -= k.bytes;
            gone.push(k.image);
        }
        gone
    }
}

/// A picture's thumbnail: decoded, turned as its EXIF says, made to fill `MAX` (`fill`), in BGRA. None: not a picture
/// the image crate reads.
pub fn make(path: &Path) -> Option<Arc<RenderImage>> {
    let mut decoder = ImageReader::open(path).ok()?.with_guessed_format().ok()?.into_decoder().ok()?;
    let orientation = decoder.orientation().ok();
    let mut picture = DynamicImage::from_decoder(decoder).ok()?;
    if let Some(o) = orientation {
        picture.apply_orientation(o);
    }
    let mut bgra = fill(picture, MAX).into_rgba8();
    for px in bgra.pixels_mut() {
        px.0.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![Frame::new(bgra)])))
}

/// `picture` made to fill a box of `w` × `h` pixels, as the badge draws it (cover): scaled down until it just covers
/// the box, then cropped to it about its middle. A smaller one isn't enlarged, only cropped where it's bigger.
pub fn fill(picture: DynamicImage, (w, h): (u32, u32)) -> DynamicImage {
    let (pw, ph) = (picture.width().max(1), picture.height().max(1));
    let s = (w as f64 / pw as f64).max(h as f64 / ph as f64).min(1.);
    let (sw, sh) = (((pw as f64 * s).round() as u32).max(1), ((ph as f64 * s).round() as u32).max(1));
    let scaled = if s < 1. { picture.thumbnail_exact(sw, sh) } else { picture };
    let (cw, ch) = (scaled.width().min(w), scaled.height().min(h));
    if (cw, ch) == (scaled.width(), scaled.height()) {
        return scaled;
    }
    scaled.crop_imm((scaled.width() - cw) / 2, (scaled.height() - ch) / 2, cw, ch)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    fn key(i: usize) -> Key {
        Key { file: format!("file_{i}"), version: "ver_1".into() }
    }

    fn picture(w: u32, h: u32) -> Arc<RenderImage> {
        Arc::new(RenderImage::new(vec![Frame::new(RgbaImage::new(w, h))]))
    }

    #[test]
    fn a_picture_fills_twice_the_badge_and_no_more() {
        let wide = DynamicImage::ImageRgba8(RgbaImage::new(1920, 1080));
        let wh = |d: DynamicImage| (d.width(), d.height());
        assert_eq!(wh(fill(wide, MAX)), (80, 64), "scaled to cover, then cropped to the badge's shape");
        let tall = DynamicImage::ImageRgba8(RgbaImage::new(300, 3000));
        assert_eq!(wh(fill(tall, MAX)), (80, 64));
        let small = DynamicImage::ImageRgba8(RgbaImage::new(50, 40));
        assert_eq!(wh(fill(small, MAX)), (50, 40), "never enlarged");
        let thin = DynamicImage::ImageRgba8(RgbaImage::new(50, 500));
        assert_eq!(wh(fill(thin, MAX)), (50, 64), "only cropped where it's bigger");
    }

    #[test]
    fn a_file_made_small_in_bgra() {
        let dir = std::env::temp_dir().join(format!("next-files-thumb-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("red.png");
        RgbaImage::from_pixel(400, 300, Rgba([255, 0, 0, 255])).save(&path).unwrap();
        let t = make(&path).expect("a png");
        assert_eq!((t.size(0).width.0, t.size(0).height.0), (80, 64));
        assert_eq!(&t.as_bytes(0).unwrap()[..4], [0, 0, 255, 255], "red, in BGRA");
        std::fs::write(dir.join("not.png"), b"not a picture").unwrap();
        assert!(make(&dir.join("not.png")).is_none());
        assert!(make(&dir.join("gone.png")).is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_least_recently_used_go_past_the_bounds() {
        let mut t = Thumbs::default();
        for i in 0..KEEP {
            assert!(t.done(key(i), Some(picture(80, 64))).is_empty());
        }
        assert_eq!((t.len(), t.bytes()), (KEEP, KEEP_BYTES));
        assert!(t.has(&key(0)), "the first, used again");
        let gone = t.done(key(KEEP), Some(picture(80, 64)));
        assert_eq!(gone.len(), 1);
        assert!(t.get(&key(0)).is_some(), "kept: used since");
        assert!(t.get(&key(1)).is_none(), "the least recently used went");
        assert_eq!((t.len(), t.bytes(), t.made()), (KEEP, KEEP_BYTES, KEEP + 1));
        // made again over itself: the old one goes, the count stays
        assert_eq!(t.done(key(0), Some(picture(10, 10))).len(), 1);
        assert_eq!((t.len(), t.bytes()), (KEEP, KEEP_BYTES - 80 * 64 * 4 + 400));
        // those on screen stay, the least recently used of them or not
        t.want([key(2), key(3)].into_iter().collect());
        let gone = t.done(key(KEEP + 1), Some(picture(80, 64)));
        assert_eq!(gone.len(), 1);
        assert!(t.get(&key(2)).is_some() && t.get(&key(3)).is_some() && t.get(&key(4)).is_none());
    }

    #[test]
    fn a_few_at_a_time_and_only_those_still_shown() {
        let mut t = Thumbs::default();
        t.want((0..6).map(key).collect());
        for i in 0..6 {
            assert!(!t.has(&key(i)));
            t.queue(key(i), PathBuf::from(format!("{i}.png")));
            assert!(t.has(&key(i)), "waiting: not asked for again");
        }
        let started: Vec<Key> = std::iter::from_fn(|| t.start()).map(|(k, _)| k).collect();
        assert_eq!(started, (0..WORKERS).map(key).collect::<Vec<_>>());
        // scrolled on: 4 and 5 are off screen before a worker's free
        t.want((6..8).map(key).collect());
        assert!(!t.has(&key(5)), "dropped");
        t.done(key(0), None);
        assert!(t.start().is_none(), "nothing still shown is waiting");
        assert!(t.has(&key(0)), "one that couldn't be made isn't tried again");
        assert_eq!((t.len(), t.made()), (0, 0));
    }
}
