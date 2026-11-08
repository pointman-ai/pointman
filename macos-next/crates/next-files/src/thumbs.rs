//! The Files list's thumbnails (MediaCache.swift's `image(_:url:maxPixel:)` and its prefetch queue, for a row's
//! badge): an image file's picture made small, off the main thread, for the rows on screen only, and kept by its file
//! and version.
//!
//! A row shown with no thumbnail asks the board for its picture's bytes at `ASK` pixels (`Board::media_sized`: the
//! server's small copy where it makes one, as Swift's Files rows ask `maxPixel: 160`). They're decoded, turned as
//! their EXIF says, and made to fill at most twice the badge in pixels (`MAX`: a Retina screen's), in BGRA as GPUI
//! draws, on the background executor, a few at a time (`WORKERS`): on a Mac by ImageIO, at about that size, as
//! MediaCache.swift's `decode` does; elsewhere, or where ImageIO can't, by the image crate, whole. A wish whose row has
//! gone off screen before it's started is dropped. Those kept are the most recently shown: at most `KEEP` of them and `KEEP_BYTES` decoded, the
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
/// The most pixels on its long side a thumbnail's bytes are asked at (`Board::media_sized`): `MAX`'s 80, snapped up to
/// the server's smallest copy, as Swift's rows ask.
pub const ASK: u32 = 160;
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

/// A picture's thumbnail: decoded, turned as its EXIF says, made to fill `MAX` (`fill`), in BGRA. On a Mac, ImageIO's
/// (`image_io::make`), else the image crate's (`decoded`). None: not a picture either reads.
pub fn make(path: &Path) -> Option<Arc<RenderImage>> {
    #[cfg(target_os = "macos")]
    if let Some(bgra) = image_io::make(path, MAX) {
        return Some(Arc::new(RenderImage::new(vec![Frame::new(bgra)])));
    }
    decoded(path)
}

/// The image crate's thumbnail: the whole picture decoded, turned as its EXIF says, then made to fill `MAX`. None: not
/// a picture the image crate reads.
fn decoded(path: &Path) -> Option<Arc<RenderImage>> {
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

/// How a picture of `pw` × `ph` fills a box of `w` × `h` (cover): the scale at which it just covers the box (at most 1:
/// never enlarged), its size at that scale, and the size it's cropped to (the box, or less where it's smaller).
fn cover((pw, ph): (u32, u32), (w, h): (u32, u32)) -> (f64, (u32, u32), (u32, u32)) {
    let (pw, ph) = (pw.max(1), ph.max(1));
    let s = (w as f64 / pw as f64).max(h as f64 / ph as f64).min(1.);
    let (sw, sh) = (((pw as f64 * s).round() as u32).max(1), ((ph as f64 * s).round() as u32).max(1));
    (s, (sw, sh), (sw.min(w), sh.min(h)))
}

/// `picture` made to fill a box of `w` × `h` pixels, as the badge draws it (cover): scaled down until it just covers
/// the box, then cropped to it about its middle. A smaller one isn't enlarged, only cropped where it's bigger.
pub fn fill(picture: DynamicImage, (w, h): (u32, u32)) -> DynamicImage {
    let (s, (sw, sh), _) = cover((picture.width(), picture.height()), (w, h));
    let scaled = if s < 1. { picture.thumbnail_exact(sw, sh) } else { picture };
    let (cw, ch) = (scaled.width().min(w), scaled.height().min(h));
    if (cw, ch) == (scaled.width(), scaled.height()) {
        return scaled;
    }
    scaled.crop_imm((scaled.width() - cw) / 2, (scaled.height() - ch) / 2, cw, ch)
}

/// The longest side to ask ImageIO for, for a picture stored `pw` × `ph` with this EXIF orientation (5 to 8 turn it a
/// quarter, so its sides swap) to fill a box of `w` × `h`: its long side at the scale where it just covers the box,
/// rounded up so that its short side, which ImageIO rounds, still covers it. The picture's sides as shown, too.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn max_pixel((pw, ph): (u32, u32), orientation: u32, (w, h): (u32, u32)) -> (u32, (u32, u32)) {
    let shown = if (5..=8).contains(&orientation) { (ph, pw) } else { (pw, ph) };
    let (s, _, _) = cover(shown, (w, h));
    (((shown.0.max(shown.1) as f64 * s).ceil() as u32).max(1), shown)
}

/// ImageIO's thumbnail (MediaCache.swift's `decode`): made from the file at about the size it's shown (a JPEG's
/// blocks decoded small), turned as its EXIF says, then drawn into a bitmap of the box and cropped to it as `fill`
/// does. In GPUI's BGRA, with straight alpha (CoreGraphics draws premultiplied: divided out again).
#[cfg(target_os = "macos")]
mod image_io {
    use std::path::Path;

    use image::RgbaImage;
    use objc2_core_foundation::{CFBoolean, CFDictionary, CFNumber, CFString, CFType, CGPoint, CGRect, CGSize, CFURL};
    use objc2_core_graphics::{
        kCGColorSpaceSRGB, CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo,
        CGImageByteOrderInfo, CGInterpolationQuality,
    };
    use objc2_image_io::{
        kCGImagePropertyOrientation, kCGImagePropertyPixelHeight, kCGImagePropertyPixelWidth,
        kCGImageSourceCreateThumbnailFromImageAlways, kCGImageSourceCreateThumbnailWithTransform,
        kCGImageSourceShouldCacheImmediately, kCGImageSourceThumbnailMaxPixelSize, CGImageSource,
    };

    use super::{cover, max_pixel};

    /// The thumbnail of the picture at `path`, filling a box of `w` × `h` pixels, in BGRA. None: not a picture ImageIO
    /// reads, or one whose size it doesn't say. In a pool of its own: it's made on a background thread, and what
    /// ImageIO autoreleases goes with it.
    pub(super) fn make(path: &Path, size: (u32, u32)) -> Option<RgbaImage> {
        objc2::rc::autoreleasepool(|_| thumbnail(path, size))
    }

    fn thumbnail(path: &Path, (w, h): (u32, u32)) -> Option<RgbaImage> {
        let url = CFURL::from_file_path(path)?;
        // SAFETY: no options; the properties are a dictionary of CFString keys, read as CFTypes and downcast
        let source = unsafe { CGImageSource::with_url(&url, None) }?;
        let properties = unsafe { source.properties_at_index(0, None) }?;
        let properties = unsafe { properties.cast_unchecked::<CFString, CFType>() };
        let number = |key: &CFString| properties.get(key)?.downcast::<CFNumber>().ok()?.as_i64();
        let (pw, ph) = unsafe { (number(kCGImagePropertyPixelWidth)?, number(kCGImagePropertyPixelHeight)?) };
        let orientation = unsafe { number(kCGImagePropertyOrientation) }.unwrap_or(1);
        let (max, shown) = max_pixel((u32::try_from(pw).ok()?, u32::try_from(ph).ok()?), orientation as u32, (w, h));
        let (_, _, (cw, ch)) = cover(shown, (w, h));

        let yes: &CFType = CFBoolean::new(true);
        let max = CFNumber::new_i64(max as i64);
        // SAFETY: ImageIO's option keys, with the CFBoolean and CFNumber values they take
        let keys = unsafe {
            [
                kCGImageSourceCreateThumbnailFromImageAlways,
                kCGImageSourceCreateThumbnailWithTransform,
                kCGImageSourceShouldCacheImmediately,
                kCGImageSourceThumbnailMaxPixelSize,
            ]
        };
        let options = CFDictionary::<CFString, CFType>::from_slices(&keys, &[yes, yes, yes, &max]);
        let thumb = unsafe { source.thumbnail_at_index(0, Some(options.as_opaque())) }?;
        let (tw, th) = (CGImage::width(Some(&thumb)) as f64, CGImage::height(Some(&thumb)) as f64);
        if tw < 1. || th < 1. {
            return None;
        }

        // Drawn at its own size and cropped about its middle, as `fill` does; were it short of covering the box
        // (ImageIO rounding its short side down), scaled up until it does.
        let (cw, ch) = (cw as usize, ch as usize);
        let k = (cw as f64 / tw).max(ch as f64 / th).max(1.);
        let (dw, dh) = (tw * k, th * k);
        let left = ((dw - cw as f64) / 2.).floor();
        let top = ((dh - ch as f64) / 2.).floor();
        // CoreGraphics counts y from the bottom: the picture's bottom edge sits this far below the bitmap's
        let rect = CGRect::new(CGPoint::new(-left, ch as f64 - dh + top), CGSize::new(dw, dh));

        let mut bgra = vec![0u8; cw * ch * 4];
        let srgb = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))?;
        // little-endian 32-bit with alpha first: B, G, R, A in memory
        let info = CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0;
        // SAFETY: `bgra` holds `ch` rows of `cw * 4` bytes, and outlives the context (dropped before it's read)
        let context = unsafe { CGBitmapContextCreate(bgra.as_mut_ptr().cast(), cw, ch, 8, cw * 4, Some(&srgb), info) }?;
        CGContext::set_interpolation_quality(Some(&context), CGInterpolationQuality::High);
        CGContext::draw_image(Some(&context), rect, Some(&thumb));
        drop(context);

        for px in bgra.as_chunks_mut::<4>().0 {
            let a = px[3] as u32;
            if a > 0 && a < 255 {
                for c in &mut px[..3] {
                    *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
        RgbaImage::from_raw(cw as u32, ch as u32, bgra)
    }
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

    /// A folder of this test's own (they run at once).
    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("next-files-thumb-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A picture with something to see at every size: shaded across and down, and a square right of the middle.
    #[cfg(target_os = "macos")]
    fn scene(w: u32, h: u32) -> image::RgbImage {
        image::RgbImage::from_fn(w, h, |x, y| {
            let (u, v) = (x as f64 / w as f64, y as f64 / h as f64);
            let square = (u - 0.6).abs() < 0.1 && (v - 0.45).abs() < 0.15;
            image::Rgb([(u * 255.) as u8, (v * 255.) as u8, if square { 250 } else { 30 }])
        })
    }

    /// A thumbnail's size and BGRA bytes.
    fn pixels(t: &RenderImage) -> ((u32, u32), Vec<u8>) {
        ((t.size(0).width.0 as u32, t.size(0).height.0 as u32), t.as_bytes(0).unwrap().to_vec())
    }

    /// A JPEG of `picture` whose EXIF says to turn it (`orientation`, 1 to 8).
    fn jpeg_turned(picture: &image::RgbImage, orientation: u16, path: &Path) {
        use image::ImageEncoder;
        // TIFF, big-endian: its header, then one IFD of one entry, Orientation (0x0112), a SHORT, then no next IFD
        let mut exif = b"MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01".to_vec();
        exif.extend_from_slice(&orientation.to_be_bytes());
        exif.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
        let mut bytes = vec![];
        let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 90);
        encoder.set_exif_metadata(exif).unwrap();
        encoder
            .write_image(picture.as_raw(), picture.width(), picture.height(), image::ExtendedColorType::Rgb8)
            .unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn the_longest_side_asked_of_image_io_just_covers() {
        // 4032 × 3024 covers 80 × 64 at 64/3024: 85.3 × 64, asked as 86 so the 64 isn't rounded to 63
        assert_eq!(max_pixel((4032, 3024), 1, MAX), (86, (4032, 3024)));
        // stored on its side and turned upright (6): 3024 × 4032 as shown, covering at 80/3024
        assert_eq!(max_pixel((4032, 3024), 6, MAX), (107, (3024, 4032)));
        assert_eq!(max_pixel((4032, 3024), 3, MAX).0, 86, "turned half round: its sides stay");
        // one smaller than the box one way isn't enlarged: asked at its own size
        assert_eq!(max_pixel((50, 500), 1, MAX).0, 500);
        assert_eq!(max_pixel((50, 40), 1, MAX).0, 50);
    }

    /// ImageIO's thumbnail looks as the image crate's: the same size, the same picture in the same place (cropped about
    /// its middle, the right way round), its colours within a little of each other (two decoders, two filters).
    #[cfg(target_os = "macos")]
    #[test]
    fn image_io_looks_as_the_image_crate_does() {
        let dir = folder("look");
        let sizes = [(2400, 1200), (1200, 2400), (4032, 3024), (1000, 800), (50, 40), (50, 500), (900, 30)];
        for (w, h) in sizes {
            for ext in ["png", "jpg"] {
                let path = dir.join(format!("{w}x{h}.{ext}"));
                scene(w, h).save(&path).unwrap();
                let new = image_io::make(&path, MAX).expect("ImageIO reads it");
                let (old_size, old) = pixels(&decoded(&path).expect("the image crate reads it"));
                assert_eq!((new.width(), new.height()), old_size, "{w}x{h}.{ext}: the same size");
                let new = new.into_raw();
                assert!(new.as_chunks::<4>().0.iter().all(|p| p[3] == 255), "{w}x{h}.{ext}: opaque");
                let channels = old.len() / 4 * 3;
                let mean = |f: &dyn Fn(u8, u8) -> f64| {
                    old.as_chunks::<4>()
                        .0
                        .iter()
                        .zip(new.as_chunks::<4>().0)
                        .flat_map(|(o, n)| (0..3).map(move |c| (o[c], n[c])))
                        .map(|(o, n)| f(o, n))
                        .sum::<f64>()
                        / channels as f64
                };
                let off = mean(&|o, n| (o as f64 - n as f64).abs());
                let bias = mean(&|o, n| n as f64 - o as f64);
                eprintln!("{w}x{h}.{ext}: off by {off:.2} on average, {bias:+.2} brighter");
                assert!(off < 4., "{w}x{h}.{ext}: off by {off:.2} on average");
                assert!(bias.abs() < 2., "{w}x{h}.{ext}: {bias:+.2} brighter on average");
            }
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_photo_its_exif_turns_comes_out_turned() {
        let dir = folder("turned");
        // stored wide, red on the left and blue on the right; EXIF 6: turn it a quarter clockwise to show it
        let wide =
            image::RgbImage::from_fn(
                400,
                200,
                |x, _| if x < 200 { image::Rgb([255, 0, 0]) } else { image::Rgb([0, 0, 255]) },
            );
        let path = dir.join("turned.jpg");
        jpeg_turned(&wide, 6, &path);
        // shown tall, red on top: 200 × 400 covers 80 × 64 at 80 × 160, cropped to its middle 64 rows
        for (by, t) in [("make", make(&path)), ("the image crate", decoded(&path))] {
            let ((w, h), bgra) = pixels(&t.expect("a jpeg"));
            assert_eq!((w, h), (80, 64), "{by}");
            let at = |x: u32, y: u32| {
                let i = ((y * w + x) * 4) as usize;
                (bgra[i + 2], bgra[i])
            };
            let red = |(r, b): (u8, u8)| r > 200 && b < 50;
            let blue = |(r, b): (u8, u8)| b > 200 && r < 50;
            assert!(red(at(0, 0)) && red(at(79, 0)), "{by}: red along the top: {:?} {:?}", at(0, 0), at(79, 0));
            assert!(
                blue(at(0, 63)) && blue(at(79, 63)),
                "{by}: blue along the bottom: {:?} {:?}",
                at(0, 63),
                at(79, 63)
            );
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_see_through_picture_keeps_its_colour() {
        let dir = folder("alpha");
        let path = dir.join("half.png");
        RgbaImage::from_pixel(400, 300, Rgba([255, 128, 0, 128])).save(&path).unwrap();
        let (size, bgra) = pixels(&make(&path).expect("a png"));
        assert_eq!(size, (80, 64));
        // straight alpha, as GPUI blends it: not darkened by its alpha (CoreGraphics draws premultiplied)
        let [b, g, r, a] = bgra[..4] else { unreachable!() };
        assert!(r >= 253 && (126..=130).contains(&g) && b <= 2 && (127..=129).contains(&a), "{:?}", (b, g, r, a));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A phone's photo is in Display P3: on a Mac its colours are matched to sRGB, as GPUI draws (the image crate takes
    /// the numbers as they are, so it's ImageIO that made it).
    #[cfg(target_os = "macos")]
    #[test]
    fn a_display_p3_photo_comes_out_in_srgb() {
        use image::ImageEncoder;
        let dir = folder("p3");
        let path = dir.join("p3.jpg");
        let icc = std::fs::read("/System/Library/ColorSync/Profiles/Display P3.icc").unwrap();
        let photo = image::RgbImage::from_pixel(400, 300, image::Rgb([200, 100, 50]));
        let mut bytes = vec![];
        let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 95);
        encoder.set_icc_profile(icc).unwrap();
        encoder.write_image(photo.as_raw(), 400, 300, image::ExtendedColorType::Rgb8).unwrap();
        std::fs::write(&path, bytes).unwrap();
        let rgb = |t: Arc<RenderImage>| {
            let (_, bgra) = pixels(&t);
            (bgra[2], bgra[1], bgra[0])
        };
        // P3 (200, 100, 50) is about sRGB (215, 93, 31): redder, less blue
        let (r, g, b) = rgb(make(&path).expect("a jpeg"));
        assert!(r >= 209 && (88..=97).contains(&g) && b <= 38, "matched to sRGB: {:?}", (r, g, b));
        let (r, _, b) = rgb(decoded(&path).expect("a jpeg"));
        assert!((196..=204).contains(&r) && (46..=54).contains(&b), "the image crate's, as stored: {:?}", (r, b));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn image_io_gives_nothing_for_what_isnt_a_picture() {
        let dir = folder("not");
        std::fs::write(dir.join("not.jpg"), b"not a picture").unwrap();
        std::fs::write(dir.join("empty.png"), b"").unwrap();
        assert!(image_io::make(&dir.join("not.jpg"), MAX).is_none());
        assert!(image_io::make(&dir.join("empty.png"), MAX).is_none());
        assert!(image_io::make(&dir.join("gone.png"), MAX).is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Before and after (not run with the rest: `cargo test -p next-files --release -- --ignored timing`): a 12 MP
    /// photo (4032 × 3024, a phone's) made into a thumbnail 20 times each way, in turns, the median of each. Two of them: one
    /// like a photo (soft shapes and a little grain: a phone's file size), and one of noise (four times that: its bytes
    /// take longest to read, at any size).
    #[test]
    #[ignore]
    fn timing_12mp_thumbnail() {
        use std::time::{Duration, Instant};
        let dir = folder("timing");
        let photo = image::RgbImage::from_fn(4032, 3024, |x, y| {
            let grain = ((x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263)).wrapping_mul(1_274_126_177) >> 28)
                as i32
                - 8;
            let (u, v) = (x as f32 / 4032., y as f32 / 3024.);
            let wave = ((u * 23.).sin() * (v * 17.).cos() * 40.) as i32;
            let c = |base: f32| (base as i32 + wave + grain).clamp(0, 255) as u8;
            image::Rgb([c(60. + 150. * u), c(90. + 100. * v), c(160. - 90. * u * v)])
        });
        let noise = image::RgbImage::from_fn(4032, 3024, |x, y| {
            image::Rgb([(x ^ y) as u8, (x.wrapping_mul(y) >> 3) as u8, ((x + 3 * y) % 251) as u8])
        });
        // in turns, old then new, so whatever else the Mac is doing slows both alike
        let medians = |path: &Path| {
            let time = |f: &dyn Fn(&Path) -> Option<Arc<RenderImage>>| {
                let t = Instant::now();
                assert!(f(path).is_some());
                t.elapsed()
            };
            let (mut old, mut new): (Vec<Duration>, Vec<Duration>) =
                (0..20).map(|_| (time(&decoded), time(&make))).unzip();
            old.sort();
            new.sort();
            (old[10], new[10])
        };
        for (name, picture) in [("like a photo", photo), ("of noise", noise)] {
            let path = dir.join("photo.jpg");
            image::codecs::jpeg::JpegEncoder::new_with_quality(std::fs::File::create(&path).unwrap(), 90)
                .encode_image(&picture)
                .unwrap();
            let (old, new) = medians(&path);
            eprintln!(
                "TIMING a 12 MP JPEG {name} ({} KB) to a thumbnail, median of 20: the image crate {old:.2?}, now {new:.2?}",
                std::fs::metadata(&path).unwrap().len() / 1024
            );
        }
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
