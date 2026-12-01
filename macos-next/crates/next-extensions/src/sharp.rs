//! An icon file drawn at the slot's own pixels (VEL-221). GPUI samples a picture with one bilinear tap and no
//! mipmaps, so a 256 px icon in an 88 px slot skips most of its pixels (jagged lines), and it blends straight alpha, so
//! an edge picks up the colour hidden under see-through pixels (fringes). Shrunk here once, premultiplied, with a proper
//! filter, to exactly the slot's pixels, each pixel is drawn as it is.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

use gpui::RenderImage;
use image::imageops::{self, FilterType};
use image::{Frame, RgbaImage};

type Key = (PathBuf, Option<SystemTime>, u32);

fn kept() -> &'static Mutex<HashMap<Key, Option<Arc<RenderImage>>>> {
    static KEPT: OnceLock<Mutex<HashMap<Key, Option<Arc<RenderImage>>>>> = OnceLock::new();
    KEPT.get_or_init(Default::default)
}

/// The icon at `path`, `side` pixels square, made once per file version and size. None: not a picture we can read.
pub fn icon(path: &Path, side: u32) -> Option<Arc<RenderImage>> {
    let key = (path.to_path_buf(), std::fs::metadata(path).and_then(|m| m.modified()).ok(), side.clamp(1, 1024));
    if let Some(got) = kept().lock().ok().and_then(|k| k.get(&key).cloned()) {
        return got;
    }
    let made = image::open(path).ok().map(|i| {
        let mut bgra = shrink(&i.into_rgba8(), key.2);
        bgra.pixels_mut().for_each(|p| p.0.swap(0, 2));
        Arc::new(RenderImage::new(vec![Frame::new(bgra)]))
    });
    if let Ok(mut k) = kept().lock() {
        k.insert(key, made.clone());
    }
    made
}

/// `rgba` fitted into `side` × `side` (its aspect kept, centred), shrunk with premultiplied alpha so a see-through
/// pixel's hidden colour never bleeds into its neighbours; straight alpha again after, as GPUI blends.
pub fn shrink(rgba: &RgbaImage, side: u32) -> RgbaImage {
    let (w, h) = rgba.dimensions();
    let k = side as f32 / w.max(h).max(1) as f32;
    let (nw, nh) = (((w as f32 * k).round() as u32).max(1), ((h as f32 * k).round() as u32).max(1));
    let mut pre = rgba.clone();
    for p in pre.pixels_mut() {
        let a = p[3] as u32;
        for c in 0..3 {
            p[c] = ((p[c] as u32 * a + 127) / 255) as u8;
        }
    }
    let small = imageops::resize(&pre, nw, nh, FilterType::CatmullRom);
    let mut out = RgbaImage::new(side, side);
    imageops::overlay(&mut out, &small, ((side - nw) / 2) as i64, ((side - nh) / 2) as i64);
    for p in out.pixels_mut() {
        let a = p[3] as u32;
        for c in 0..3 {
            p[c] = if a == 0 { 0 } else { ((p[c] as u32 * 255 + a / 2) / a).min(255) as u8 };
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use image::Rgba;

    use super::*;

    #[test]
    fn a_see_through_pixels_hidden_colour_never_reaches_its_edge() {
        // black opaque left half, white see-through right half: shrunk, nothing may come out lighter than black
        let big = RgbaImage::from_fn(64, 64, |x, _| if x < 32 { Rgba([0, 0, 0, 255]) } else { Rgba([255, 255, 255, 0]) });
        let small = shrink(&big, 16);
        assert_eq!(small.dimensions(), (16, 16));
        assert!(small.pixels().filter(|p| p[3] > 0).all(|p| p[0] < 8 && p[1] < 8 && p[2] < 8), "a white fringe");
    }

    #[test]
    fn a_wide_picture_keeps_its_aspect_centred_in_the_square() {
        let small = shrink(&RgbaImage::from_pixel(100, 50, Rgba([10, 20, 30, 255])), 20);
        assert_eq!(small.get_pixel(10, 2)[3], 0);
        assert_eq!(small.get_pixel(10, 10).0, [10, 20, 30, 255]);
    }
}
