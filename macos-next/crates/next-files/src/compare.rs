//! Comparing two versions of a file (AssetDetailView.compareTarget and compareFile, MediaViews.CompareView): the
//! version shown beside the one before it (else the one after), each as a picture, a divider you drag between them.

use next_board::{FileVersion, Rendition};

/// The version to compare `v` with: the first in the file's list (newest first) older than it, else the first newer.
/// Only an image, a 3D model, a video or a timeline compares.
pub fn target<'a>(kind: &str, versions: &'a [FileVersion], v: &FileVersion) -> Option<&'a FileVersion> {
    if !matches!(kind, "image" | "model" | "video" | "timeline") {
        return None;
    }
    versions.iter().find(|o| o.number < v.number).or_else(|| versions.iter().find(|o| o.number > v.number))
}

/// What a version compares as: its image, else its preview render, else its poster frame.
pub fn picture(v: &FileVersion) -> Option<&Rendition> {
    ["image", "preview", "poster"].iter().find_map(|role| v.renditions.iter().find(|r| r.role == *role))
}

/// Where the divider is for a press at `x` across a box `width` wide: 0 to 1, clamped. None in a box with no width.
pub fn split(x: f32, width: f32) -> Option<f32> {
    (width > 0.).then(|| (x / width).clamp(0., 1.))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ver(number: i32, roles: &[&str]) -> FileVersion {
        FileVersion {
            id: format!("ver_{number}"),
            number,
            renditions: roles.iter().map(|r| Rendition { role: r.to_string(), ..Default::default() }).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn the_one_before_else_the_one_after() {
        // newest first, as GetFile lists them
        let vs = [ver(3, &["image"]), ver(2, &["image"]), ver(1, &["image"])];
        assert_eq!(target("image", &vs, &vs[0]).map(|v| v.number), Some(2), "v3 with v2");
        assert_eq!(target("image", &vs, &vs[1]).map(|v| v.number), Some(1), "v2 with v1");
        assert_eq!(target("image", &vs, &vs[2]).map(|v| v.number), Some(3), "v1 with the first newer in the list: v3");
        for kind in ["model", "video", "timeline"] {
            assert!(target(kind, &vs, &vs[0]).is_some(), "{kind} compares");
        }
        for kind in ["document", "audio", "page", "other", "custom", ""] {
            assert!(target(kind, &vs, &vs[0]).is_none(), "{kind} doesn't");
        }
        assert!(target("image", &vs[..1], &vs[0]).is_none(), "one version: nothing to compare");
    }

    #[test]
    fn image_then_preview_then_poster() {
        assert_eq!(picture(&ver(1, &["poster", "image"])).map(|r| r.role.as_str()), Some("image"));
        assert_eq!(picture(&ver(1, &["video", "poster", "preview"])).map(|r| r.role.as_str()), Some("preview"));
        assert_eq!(picture(&ver(1, &["video", "poster"])).map(|r| r.role.as_str()), Some("poster"));
        assert_eq!(picture(&ver(1, &["video", "thumb"])), None, "a thumbnail doesn't");
        assert_eq!(picture(&ver(1, &["usdz"])), None);
    }

    #[test]
    fn the_divider_stays_in_the_box() {
        assert_eq!(split(200., 800.), Some(0.25));
        assert_eq!(split(-50., 800.), Some(0.));
        assert_eq!(split(900., 800.), Some(1.));
        assert_eq!(split(10., 0.), None);
    }
}
