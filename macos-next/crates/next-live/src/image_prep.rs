//! A picture made ready to go up as the Mac app makes it (VEL-84; macos/…/Support/Uploader.swift's `image`): ImageIO
//! reads it once and makes two JPEGs from it, turned upright by its EXIF orientation: the picture at most 4096 px on its
//! long side, at quality 0.88, and a 640 px thumbnail at 0.8 (other clients draw the thumbnail; Swift's `downsample` and
//! `jpeg`). The file's name keeps its stem with `.jpg`, as Swift's `jpgName`. Anything ImageIO can't read goes up as it
//! is. Not a Mac: as it is.

/// The two JPEGs, and each one's size in pixels.
#[derive(Debug)]
pub(crate) struct Prepared {
    pub big: Vec<u8>,
    pub big_size: (u32, u32),
    pub thumb: Vec<u8>,
    pub thumb_size: (u32, u32),
}

/// Swift's sizes and qualities
pub(crate) const BIG_PX: i64 = 4096;
pub(crate) const THUMB_PX: i64 = 640;
const BIG_QUALITY: f64 = 0.88;
const THUMB_QUALITY: f64 = 0.8;

/// `shot.png` → `shot.jpg` (Swift's `jpgName`: the stem, `.jpg`)
pub(crate) fn jpg_name(name: &str) -> String {
    let stem = match name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem,
        _ => name,
    };
    format!("{stem}.jpg")
}

/// The picture's two JPEGs; None when ImageIO can't read it (it goes up as it is).
pub(crate) fn prepare(bytes: &[u8]) -> Option<Prepared> {
    imp::prepare(bytes)
}

/// A picture made a JPEG at most `max` px on its long side at `quality`, and its size (a video's poster's thumbnail).
pub(crate) fn shrink(bytes: &[u8], max: i64, quality: f64) -> Option<(Vec<u8>, (u32, u32))> {
    imp::shrink(bytes, max, quality)
}

#[cfg(target_os = "macos")]
pub(crate) use imp::jpeg_of;

#[cfg(target_os = "macos")]
mod imp {
    use objc2_core_foundation::{CFBoolean, CFData, CFDictionary, CFMutableData, CFNumber, CFRetained, CFString, CFType};
    use objc2_core_graphics::CGImage;
    use objc2_image_io::{
        CGImageDestination, CGImageSource, kCGImageDestinationLossyCompressionQuality, kCGImageSourceCreateThumbnailFromImageAlways,
        kCGImageSourceCreateThumbnailWithTransform, kCGImageSourceThumbnailMaxPixelSize,
    };

    use super::{BIG_PX, BIG_QUALITY, Prepared, THUMB_PX, THUMB_QUALITY};

    pub(super) fn prepare(bytes: &[u8]) -> Option<Prepared> {
        objc2::rc::autoreleasepool(|_| {
            let data = CFData::from_bytes(bytes);
            // SAFETY: no options
            let source = unsafe { CGImageSource::with_data(&data, None) }?;
            let big = downsample(&source, BIG_PX)?;
            let thumb = downsample(&source, THUMB_PX)?;
            Some(Prepared {
                big: jpeg(&big, BIG_QUALITY)?,
                big_size: size(&big),
                thumb: jpeg(&thumb, THUMB_QUALITY)?,
                thumb_size: size(&thumb),
            })
        })
    }

    pub(super) fn shrink(bytes: &[u8], max: i64, quality: f64) -> Option<(Vec<u8>, (u32, u32))> {
        objc2::rc::autoreleasepool(|_| {
            let data = CFData::from_bytes(bytes);
            let source = unsafe { CGImageSource::with_data(&data, None) }?;
            let small = downsample(&source, max)?;
            Some((jpeg(&small, quality)?, size(&small)))
        })
    }

    /// A CGImage (a video's frame) as a JPEG at `quality`, and its size.
    pub(crate) fn jpeg_of(image: &CGImage, quality: f64) -> Option<(Vec<u8>, (u32, u32))> {
        Some((jpeg(image, quality)?, size(image)))
    }

    fn size(image: &CGImage) -> (u32, u32) {
        (CGImage::width(Some(image)) as u32, CGImage::height(Some(image)) as u32)
    }

    /// The picture at most `max` px on its long side, upright (Swift's `downsample`: a thumbnail made from the image
    /// always, with its transform).
    fn downsample(source: &CGImageSource, max: i64) -> Option<CFRetained<CGImage>> {
        let yes: &CFType = CFBoolean::new(true);
        let max = CFNumber::new_i64(max);
        // SAFETY: ImageIO's option keys, with the CFBoolean and CFNumber values they take
        let keys = unsafe {
            [kCGImageSourceCreateThumbnailFromImageAlways, kCGImageSourceCreateThumbnailWithTransform, kCGImageSourceThumbnailMaxPixelSize]
        };
        let options = CFDictionary::<CFString, CFType>::from_slices(&keys, &[yes, yes, &max]);
        let image = unsafe { source.thumbnail_at_index(0, Some(options.as_opaque())) }?;
        (CGImage::width(Some(&image)) > 0 && CGImage::height(Some(&image)) > 0).then_some(image)
    }

    /// Swift's `jpeg`: a JPEG of `image` at `quality`.
    fn jpeg(image: &CGImage, quality: f64) -> Option<Vec<u8>> {
        let out = CFMutableData::new(None, 0)?;
        let kind = CFString::from_static_str("public.jpeg");
        // SAFETY: one image, no options
        let dest = unsafe { CGImageDestination::with_data(&out, &kind, 1, None) }?;
        let q = CFNumber::new_f64(quality);
        let keys = unsafe { [kCGImageDestinationLossyCompressionQuality] };
        let props = CFDictionary::<CFString, CFType>::from_slices(&keys, &[&q]);
        // SAFETY: the destination's property key, with the CFNumber it takes
        unsafe { dest.add_image(image, Some(props.as_opaque())) };
        if !unsafe { dest.finalize() } {
            return None;
        }
        Some(out.to_vec())
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    pub(super) fn prepare(_: &[u8]) -> Option<super::Prepared> {
        None
    }
    pub(super) fn shrink(_: &[u8], _: i64, _: f64) -> Option<(Vec<u8>, (u32, u32))> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pictures_name_keeps_its_stem_with_jpg() {
        assert_eq!(jpg_name("shot.png"), "shot.jpg");
        assert_eq!(jpg_name("Screenshot 2026-11-10 at 16.20.11.png"), "Screenshot 2026-11-10 at 16.20.11.jpg");
        assert_eq!(jpg_name("photo.jpg"), "photo.jpg");
        assert_eq!(jpg_name("noext"), "noext.jpg");
        assert_eq!(jpg_name(".hidden"), ".hidden.jpg");
    }

    /// A big picture comes out a 4096 px JPEG and a 640 px thumbnail; a small one stays its size (never enlarged).
    #[cfg(target_os = "macos")]
    #[test]
    fn a_picture_becomes_swifts_two_jpegs() {
        let wide = image::RgbaImage::from_pixel(5120, 2880, image::Rgba([40, 120, 200, 255]));
        let mut png = vec![];
        image::DynamicImage::ImageRgba8(wide).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let p = prepare(&png).expect("ImageIO reads a PNG");
        assert_eq!(p.big_size, (4096, 2304));
        assert_eq!(p.thumb_size, (640, 360));
        assert_eq!(&p.big[..3], &[0xff, 0xd8, 0xff], "a JPEG");
        assert_eq!(&p.thumb[..3], &[0xff, 0xd8, 0xff]);
        assert!(p.thumb.len() < p.big.len());
        assert_eq!(next_board::uploads::image_size(&p.big), Some((4096, 2304)), "its size, as the rendition says");
        let small = include_bytes!("../../next-board/fixtures/img/file_2610.png");
        let s = prepare(small).unwrap();
        let (w, h) = next_board::uploads::image_size(small).unwrap();
        assert_eq!(s.big_size, (w, h), "never enlarged");
        assert!(prepare(b"%PDF-1.7 not a picture").is_none());
    }
}
