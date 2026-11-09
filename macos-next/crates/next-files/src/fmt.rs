//! How the files screen says things and where it puts them: sizes, times, a picture fitted in its box, a pin's spot.

use buffa_types::google::protobuf::{Duration, Timestamp};

/// "22 KB", "1.2 MB": as Finder counts (1000s).
pub fn bytes(n: i64) -> String {
    let n = n.max(0) as f64;
    match n {
        n if n < 1000. => format!("{n} bytes"),
        n if n < 1e6 => format!("{:.0} KB", n / 1e3),
        n if n < 1e9 => format!("{:.1} MB", n / 1e6),
        n => format!("{:.1} GB", n / 1e9),
    }
}

pub fn secs(d: &Duration) -> f64 {
    d.seconds as f64 + d.nanos as f64 / 1e9
}

/// "0:04", "1:02:03", "0:01.5" (tenths when it has them).
pub fn timecode(t: f64) -> String {
    let t = t.max(0.);
    let whole = t.floor() as i64;
    let tenth = ((t - t.floor()) * 10.).round() as i64;
    let (whole, tenth) = if tenth == 10 { (whole + 1, 0) } else { (whole, tenth) };
    let (h, m, s) = (whole / 3600, whole % 3600 / 60, whole % 60);
    let base = if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") };
    if tenth > 0 { format!("{base}.{tenth}") } else { base }
}

/// "6 Nov 15:00"
pub fn day(t: &Timestamp) -> String {
    let iso = next_board::iso(t.seconds);
    let month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let m: usize = iso[5..7].parse().unwrap_or(1);
    let d: u32 = iso[8..10].parse().unwrap_or(1);
    format!("{d} {} {}", month[m.clamp(1, 12) - 1], &iso[11..16])
}

/// A picture of `w`×`h` fitted inside a box of `bw`×`bh`, centred: its (x, y, width, height) in the box.
pub fn fit(bw: f32, bh: f32, w: f32, h: f32) -> (f32, f32, f32, f32) {
    if w <= 0. || h <= 0. || bw <= 0. || bh <= 0. {
        return (0., 0., bw.max(0.), bh.max(0.));
    }
    let k = (bw / w).min(bh / h);
    let (fw, fh) = (w * k, h * k);
    ((bw - fw) / 2., (bh - fh) / 2., fw, fh)
}

/// Where a click at (`x`, `y`) in the box lands on the fitted picture, 0 to 1 across and down; None off it.
pub fn spot(fitted: (f32, f32, f32, f32), x: f32, y: f32) -> Option<(f64, f64)> {
    let (fx, fy, fw, fh) = fitted;
    if fw <= 0. || fh <= 0. {
        return None;
    }
    let (u, v) = ((x - fx) / fw, (y - fy) / fh);
    ((0. ..=1.).contains(&u) && (0. ..=1.).contains(&v)).then_some((u as f64, v as f64))
}

/// A kind's SF Symbol (Format.swift `Kind.icon`); a folder's is folder.fill (MacView.swift:483).
pub fn symbol(kind: &str) -> &'static str {
    match kind {
        "video" => "film",
        "image" => "photo",
        "audio" => "waveform",
        "page" => "doc.richtext",
        "model" => "cube.transparent",
        "document" => "doc.text",
        "timeline" => "timeline.selection",
        "dir" => "folder.fill",
        _ => "doc",
    }
}

/// A kind in words, as its badge says it (Format.swift `Kind.label`): "Image", "Review page", "3D", "Resolve cut".
pub fn label(kind: &str) -> String {
    match kind {
        "page" => "Review page".into(),
        "model" => "3D".into(),
        "timeline" => "Resolve cut".into(),
        _ => {
            let mut c = kind.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        }
    }
}

/// A kind's colour (Format.swift `Kind.color`): the system's blue, orange, pink, teal, purple, indigo or grey.
pub fn kind_color(kind: &str, dark: bool) -> gpui::Rgba {
    let name = match kind {
        "video" => "system.blue",
        "image" => "system.orange",
        "audio" => "system.pink",
        "page" => "system.teal",
        "model" => "system.purple",
        "timeline" => "system.indigo",
        _ => "system.gray",
    };
    next_theme::theme::color(name, dark).unwrap_or(gpui::Rgba { r: 0.56, g: 0.56, b: 0.58, a: 1. })
}

/// One letter and a word for a kind, where the Mac app has a symbol.
pub fn badge(kind: &str) -> &'static str {
    match kind {
        "image" => "IMG",
        "video" => "VID",
        "audio" => "AUD",
        "page" => "WEB",
        "model" => "3D",
        "document" => "PDF",
        "timeline" => "TL",
        "dir" => "DIR",
        _ => "FILE",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_times() {
        assert_eq!(bytes(49), "49 bytes");
        assert_eq!(bytes(22_721), "23 KB");
        assert_eq!(bytes(165_274), "165 KB");
        assert_eq!(bytes(1_250_000), "1.2 MB");
        assert_eq!(timecode(4.), "0:04");
        assert_eq!(timecode(1.5), "0:01.5");
        assert_eq!(timecode(3723.), "1:02:03");
        assert_eq!(timecode(59.96), "1:00");
        assert_eq!(day(&Timestamp { seconds: 1_793_000_000, nanos: 0, ..Default::default() }), "26 Oct 07:33");
    }

    #[test]
    fn a_picture_fits_its_box_and_a_click_finds_its_spot() {
        // 960×540 in 800×600: full width, bars above and below
        let f = fit(800., 600., 960., 540.);
        assert_eq!(f, (0., 75., 800., 450.));
        assert_eq!(spot(f, 400., 300.), Some((0.5, 0.5)));
        assert_eq!(spot(f, 400., 50.), None, "on the bar above");
        // tall picture: bars at the sides
        assert_eq!(fit(800., 400., 100., 200.), (300., 0., 200., 400.));
        assert_eq!(fit(0., 0., 100., 100.), (0., 0., 0., 0.));
    }
}
