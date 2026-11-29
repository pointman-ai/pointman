//! SF Symbols by name, as the Swift app's `Image(systemName:)`: `icon("tray").size(14.).color(p.dim)`. SF Symbols
//! aren't glyphs in the system font, so each is drawn once through AppKit's NSImage into a bitmap, 4× its size (the
//! whole-app zoom goes to 200% on a 2× screen), in its colour, and kept. A name AppKit doesn't know keeps its room,
//! empty, and says so once on stderr.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use gpui::{App, FontWeight, IntoElement, RenderImage, RenderOnce, Rgba, SharedString, Window, div, img, prelude::*};

use crate::tokens::{TypeStyle, pt};

/// how much bigger than its size an icon is drawn
const OVERSAMPLE: f64 = 4.;

/// An SF Symbol, at a size in points (its point size, as a font's: the body's 14 unless set), a weight, and a colour
/// (the theme's text unless set).
#[derive(IntoElement)]
pub struct Icon {
    name: SharedString,
    size: f32,
    weight: FontWeight,
    color: Option<Rgba>,
}

/// The SF Symbol `name` (from Apple's catalog: "tray", "number", "chevron.right").
pub fn icon(name: impl Into<SharedString>) -> Icon {
    Icon { name: name.into(), size: TypeStyle::Body.size(), weight: FontWeight::NORMAL, color: None }
}

impl Icon {
    /// its point size, as a font's (Swift's `.font(.caption)` on an Image: `TypeStyle::Caption.size()`)
    pub fn size(mut self, points: f32) -> Self {
        self.size = points;
        self
    }

    pub fn weight(mut self, weight: FontWeight) -> Self {
        self.weight = weight;
        self
    }

    pub fn color(mut self, color: Rgba) -> Self {
        self.color = Some(color);
        self
    }
}

impl RenderOnce for Icon {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = self.color.unwrap_or(crate::palette(cx).text);
        match drawn(&self.name, self.size, self.weight, color) {
            Some(d) => img(d.image.clone()).flex_none().w(pt(d.width)).h(pt(d.height)).into_any_element(),
            None => div().flex_none().size(pt(self.size)).into_any_element(),
        }
    }
}

/// A symbol drawn: its bitmap, and its size in points.
pub struct Drawn {
    pub image: Arc<RenderImage>,
    pub width: f32,
    pub height: f32,
}

type Key = (SharedString, u32, u16, u32);

fn kept() -> &'static Mutex<HashMap<Key, Option<Arc<Drawn>>>> {
    static KEPT: OnceLock<Mutex<HashMap<Key, Option<Arc<Drawn>>>>> = OnceLock::new();
    KEPT.get_or_init(Default::default)
}

/// The symbol drawn at a size, weight and colour (once; kept after). None: AppKit has no symbol by that name.
pub fn drawn(name: &SharedString, size: f32, weight: FontWeight, color: Rgba) -> Option<Arc<Drawn>> {
    let c = |x: f32| (x.clamp(0., 1.) * 255.).round() as u32;
    let key: Key = (name.clone(), (size * 100.).round() as u32, weight.0.round() as u16, c(color.r) << 24 | c(color.g) << 16 | c(color.b) << 8 | c(color.a));
    if let Some(d) = kept().lock().ok().and_then(|k| k.get(&key).cloned()) {
        return d;
    }
    let d = draw(name, size, weight, color).map(|(bgra, w, h, width, height)| {
        let buffer = image::RgbaImage::from_raw(w, h, bgra).expect("a bitmap of w × h × 4 bytes");
        Arc::new(Drawn { image: Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])), width, height })
    });
    if d.is_none() {
        eprintln!("next-theme: no SF Symbol named {name:?}");
    }
    if let Ok(mut k) = kept().lock() {
        k.insert(key, d.clone());
    }
    d
}

/// AppKit's weight for a font weight (NSFontWeightRegular is 0, Medium 0.23, Semibold 0.3, Bold 0.4, …).
fn appkit_weight(w: FontWeight) -> f64 {
    match w.0.round() as u32 {
        0..=150 => -0.8,
        151..=250 => -0.6,
        251..=350 => -0.4,
        351..=450 => 0.,
        451..=550 => 0.23,
        551..=650 => 0.3,
        651..=750 => 0.4,
        751..=850 => 0.56,
        _ => 0.62,
    }
}

/// The symbol in its colour, OVERSAMPLE times its size: its pixels as straight-alpha BGRA (GPUI's), their width and
/// height, and its size in points.
#[cfg(target_os = "macos")]
fn draw(name: &str, size: f32, weight: FontWeight, color: Rgba) -> Option<(Vec<u8>, u32, u32, f32, f32)> {
    use objc2::AnyThread;
    use objc2_app_kit::{NSBitmapImageRep, NSColor, NSCompositingOperation, NSGraphicsContext, NSImage, NSImageSymbolConfiguration, NSRectFillUsingOperation};
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString, ns_string};

    let symbol = NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None)?;
    let config = NSImageSymbolConfiguration::configurationWithPointSize_weight(size as f64, appkit_weight(weight));
    let symbol = symbol.imageWithSymbolConfiguration(&config)?;
    let points = symbol.size();
    if points.width <= 0. || points.height <= 0. {
        return None;
    }
    let (w, h) = ((points.width * OVERSAMPLE).ceil() as isize, (points.height * OVERSAMPLE).ceil() as isize);
    // SAFETY: no planes of our own (null): AppKit allocates the bitmap
    let rep = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            w,
            h,
            8,
            4,
            true,
            false,
            ns_string!("NSDeviceRGBColorSpace"),
            0,
            32,
        )
    }?;
    let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep)?;
    let rect = NSRect::new(NSPoint::new(0., 0.), NSSize::new(w as f64, h as f64));
    NSGraphicsContext::saveGraphicsState_class();
    NSGraphicsContext::setCurrentContext(Some(&context));
    // the symbol is a template, drawn black: its colour takes its place, at the symbol's alpha times its own (SourceIn;
    // SourceAtop kept the black under a see-through colour, so `p.dim` came out near black)
    symbol.drawInRect(rect);
    NSColor::colorWithSRGBRed_green_blue_alpha(color.r as f64, color.g as f64, color.b as f64, color.a as f64).set();
    NSRectFillUsingOperation(rect, NSCompositingOperation::SourceIn);
    context.flushGraphics();
    NSGraphicsContext::restoreGraphicsState_class();

    let (data, row) = (rep.bitmapData(), rep.bytesPerRow() as usize);
    if data.is_null() {
        return None;
    }
    let (w, h) = (w as usize, h as usize);
    let mut out = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        // SAFETY: the rep's own bitmap, `row` bytes to a row and `h` rows, alive while `rep` is
        let line = unsafe { std::slice::from_raw_parts(data.add(y * row), w * 4) };
        for px in line.as_chunks::<4>().0 {
            // premultiplied RGBA to straight BGRA
            let a = px[3] as u32;
            let un = |c: u8| (c as u32 * 255 + a / 2).checked_div(a).map_or(0, |v| v.min(255) as u8);
            out.extend_from_slice(&[un(px[2]), un(px[1]), un(px[0]), px[3]]);
        }
    }
    Some((out, w as u32, h as u32, points.width as f32, points.height as f32))
}

#[cfg(not(target_os = "macos"))]
fn draw(_: &str, _: f32, _: FontWeight, _: Rgba) -> Option<(Vec<u8>, u32, u32, f32, f32)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weights_are_appkits() {
        assert_eq!(appkit_weight(FontWeight::NORMAL), 0.);
        assert_eq!(appkit_weight(FontWeight::SEMIBOLD), 0.3);
        assert_eq!(appkit_weight(FontWeight::BOLD), 0.4);
    }
}
