//! A video's facts and poster as the Mac app sends them (VEL-84; macos/…/Support/Uploader.swift's `video`): AVFoundation
//! reads the clip on disk once: its length, its picture's size as it plays (its track turned by its transform), and a
//! frame at 1 s (half way, for a shorter clip) at most 1600 px, upright, made a poster JPEG at 0.85 and a 640 px thumbnail
//! at 0.8. The clip itself goes up as it is: Swift's 1080p HEVC export isn't made. Not a Mac, or a clip AVFoundation
//! can't read: no facts, and it goes up alone.

use std::path::Path;

/// What's known of a clip.
#[derive(Debug, Default)]
pub(crate) struct Facts {
    /// its length in seconds
    pub duration: Option<f64>,
    /// its picture's size as it plays, in pixels
    pub size: Option<(u32, u32)>,
    /// its poster (a JPEG) and the poster's size
    pub poster: Option<(Vec<u8>, (u32, u32))>,
    /// the poster's 640 px thumbnail
    pub thumb: Option<(Vec<u8>, (u32, u32))>,
}

/// Swift's poster: at 1 s, or half way; at most 1600 px; JPEG 0.85
pub(crate) fn poster_at(duration: f64) -> f64 {
    (duration / 2.).min(1.)
}

/// core's Duration in protobuf's JSON: "12.500s"
pub(crate) fn duration_json(secs: f64) -> String {
    format!("{secs:.3}s")
}

pub(crate) fn read(path: &Path) -> Facts {
    imp::read(path)
}

#[cfg(target_os = "macos")]
mod imp {
    use std::path::Path;

    use objc2_av_foundation::{AVAssetImageGenerator, AVMediaTypeVideo, AVURLAsset};
    use objc2_core_foundation::CGSize;
    use objc2_core_media::CMTime;
    use objc2_foundation::{NSString, NSURL};

    use super::{Facts, poster_at};
    use crate::image_prep;

    pub(super) fn read(path: &Path) -> Facts {
        objc2::rc::autoreleasepool(|_| facts(path))
    }

    #[allow(deprecated)] // the synchronous reads: this runs on the upload's own thread, which waits for them anyway
    fn facts(path: &Path) -> Facts {
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        // SAFETY: a file URL, no options
        let asset = unsafe { AVURLAsset::URLAssetWithURL_options(&url, None) };
        let secs = unsafe { asset.duration().seconds() };
        let duration = (secs.is_finite() && secs > 0.).then_some(secs);
        // its size as it plays: the track's natural size, turned (a portrait phone clip is stored on its side)
        let size = unsafe { AVMediaTypeVideo }.and_then(|video| {
            let track = unsafe { asset.tracksWithMediaType(video) }.firstObject()?;
            let (n, t) = unsafe { (track.naturalSize(), track.preferredTransform()) };
            let w = (t.a * n.width + t.c * n.height).abs().round();
            let h = (t.b * n.width + t.d * n.height).abs().round();
            (w >= 1. && h >= 1.).then_some((w as u32, h as u32))
        });
        let poster = duration.and_then(|d| {
            let generator = unsafe { AVAssetImageGenerator::assetImageGeneratorWithAsset(&asset) };
            unsafe {
                generator.setAppliesPreferredTrackTransform(true);
                generator.setMaximumSize(CGSize::new(1600., 1600.));
            }
            let at = unsafe { CMTime::with_seconds(poster_at(d), 600) };
            // SAFETY: no actual time asked back
            let frame = unsafe { generator.copyCGImageAtTime_actualTime_error(at, std::ptr::null_mut()) }.ok()?;
            image_prep::jpeg_of(&frame, 0.85)
        });
        let thumb = poster.as_ref().and_then(|(jpeg, _)| image_prep::shrink(jpeg, image_prep::THUMB_PX, 0.8));
        Facts { duration, size, poster, thumb }
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    pub(super) fn read(_: &std::path::Path) -> super::Facts {
        super::Facts::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_poster_is_at_one_second_or_half_way() {
        assert_eq!(poster_at(30.), 1.);
        assert_eq!(poster_at(1.2), 0.6);
        assert_eq!(duration_json(12.5), "12.500s");
    }

    /// The fixture's clip: its length, size, poster and thumbnail, as Swift's Uploader reads them.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_clips_facts_and_poster_are_read_from_disk() {
        let clip = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../next-board/fixtures/media/demo-cut.mp4");
        let f = read(&clip);
        let d = f.duration.expect("its length");
        assert!(d > 0.1 && d < 600., "{d}");
        let (w, h) = f.size.expect("its size");
        assert!(w >= 16 && h >= 16, "{w}x{h}");
        let (poster, (pw, ph)) = f.poster.expect("a poster");
        assert_eq!(&poster[..3], &[0xff, 0xd8, 0xff], "a JPEG");
        assert!(pw <= 1600 && ph <= 1600 && pw > 0);
        assert_eq!((pw > ph), (w > h), "the poster's the clip's shape");
        let (thumb, (tw, th)) = f.thumb.expect("its thumbnail");
        assert_eq!(&thumb[..3], &[0xff, 0xd8, 0xff]);
        assert!(tw <= 640 && th <= 640);
        let none = read(std::path::Path::new("/nowhere/clip.mov"));
        assert!(none.duration.is_none() && none.poster.is_none(), "a clip that isn't there: no facts");
    }
}
