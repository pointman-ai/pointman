//! The pane beside a thread (the terminal, for now) and the divider between them: how much of the column the pane
//! takes, dragged, kept per thread in `layouts.json` beside the settings file and taken up again when the thread
//! opens. Neither side goes narrower than [`MIN_REMS`]; a column too narrow for both is half each.
//! (The SwiftUI app's pane layout synced through core is the pane area's later work: this is the window's own.)

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// the pane's share of the column until you drag: half each, as before
pub const PANE_SHARE: f32 = 0.5;
/// neither the thread nor the pane narrower than this
pub const MIN_REMS: f32 = 20.;
/// the divider's own width, in rems: what you grab
pub const DIVIDER_REMS: f32 = 0.375;
/// how far one step of the accessibility tree's increment and decrement moves it
pub const STEP: f32 = 0.05;

/// What a drag on the divider carries (its type is what the column listens for).
#[derive(Clone, Copy, Debug)]
pub struct DividerDrag;

/// The pane's share of a column `width` wide with the divider at `x` (from the column's left edge): each side at least
/// `min`. A column too narrow for both is half each.
pub fn share_at(x: f32, width: f32, min: f32) -> f32 {
    if !(width > 2. * min) {
        return 0.5;
    }
    (width - x).clamp(min, width - min) / width
}

/// A share kept to the minimums in a column `width` wide (none yet: as it is).
pub fn clamp(share: f32, width: Option<f32>, min: f32) -> f32 {
    match width {
        Some(w) if w > 0. => share_at(w - share * w, w, min),
        _ => share.clamp(0., 1.),
    }
}

/// The file beside the settings: `POINTMAN_NEXT_LAYOUTS`, else `layouts.json` in the settings' folder.
pub fn path() -> PathBuf {
    if let Ok(p) = std::env::var("POINTMAN_NEXT_LAYOUTS") {
        return PathBuf::from(p);
    }
    next_theme::settings::path().with_file_name("layouts.json")
}

/// Each thread's layout, by its id: `{"threads": {"thr_1": {"pane": 0.42}}}`. One with no file is kept only while the
/// app runs (tests, a window that never loads one).
#[derive(Debug, Default)]
pub struct Layouts {
    file: Option<PathBuf>,
    panes: BTreeMap<String, f32>,
    /// changed since it was last written
    dirty: bool,
}

impl Layouts {
    /// The file's, or none if it isn't there or isn't one; written back to it.
    pub fn load_from(p: &Path) -> Layouts {
        let mut l = Layouts { file: Some(p.to_path_buf()), ..Default::default() };
        let v: serde_json::Value = std::fs::read(p).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        if let Some(threads) = v.get("threads").and_then(|t| t.as_object()) {
            for (id, t) in threads {
                if let Some(s) = t.get("pane").and_then(|s| s.as_f64()).filter(|s| (0.0..=1.0).contains(s)) {
                    l.panes.insert(id.clone(), s as f32);
                }
            }
        }
        l
    }

    /// The pane's share beside this thread: what you left it at, else half.
    pub fn pane(&self, thread: &str) -> f32 {
        self.panes.get(thread).copied().unwrap_or(PANE_SHARE)
    }

    pub fn set_pane(&mut self, thread: &str, share: f32) {
        let share = share.clamp(0., 1.);
        if self.panes.get(thread) != Some(&share) {
            self.panes.insert(thread.to_string(), share);
            self.dirty = true;
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Writes what changed into the file (a new file, then renamed over the old). Nothing without a file.
    pub fn save(&mut self) {
        if !self.dirty {
            return;
        }
        self.dirty = false;
        let Some(p) = &self.file else { return };
        let threads: serde_json::Map<String, serde_json::Value> =
            self.panes.iter().map(|(id, s)| (id.clone(), serde_json::json!({"pane": (*s as f64 * 1000.).round() / 1000.}))).collect();
        let text = serde_json::to_vec_pretty(&serde_json::json!({ "threads": threads })).unwrap_or_default();
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = p.with_extension("json.tmp");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_divider_keeps_both_sides_wide_enough() {
        // a 1000 px column, 320 px (20 rems at 16 px) each at least
        assert_eq!(share_at(400., 1000., 320.), 0.6, "the pane is what's right of the divider");
        assert_eq!(share_at(100., 1000., 320.), 0.68, "the thread keeps its 320");
        assert_eq!(share_at(900., 1000., 320.), 0.32, "the pane keeps its 320");
        assert_eq!(share_at(300., 600., 320.), 0.5, "too narrow for both: half each");
        assert_eq!(clamp(0.9, Some(1000.), 320.), 0.68);
        assert_eq!(clamp(0.9, None, 320.), 0.9, "no width yet: as it was");
    }

    #[test]
    fn layouts_are_kept_per_thread_in_their_file() {
        let dir = std::env::temp_dir().join(format!("next-layouts-{}", std::process::id()));
        let p = dir.join("layouts.json");
        let _ = std::fs::remove_file(&p);
        let mut l = Layouts::load_from(&p);
        assert_eq!(l.pane("thr_1"), PANE_SHARE, "nothing saved: half");
        l.set_pane("thr_1", 0.3);
        l.set_pane("thr_2", 0.7);
        assert!(l.is_dirty());
        l.save();
        assert!(!l.is_dirty());
        let back = Layouts::load_from(&p);
        assert_eq!((back.pane("thr_1"), back.pane("thr_2"), back.pane("thr_3")), (0.3, 0.7, 0.5));
        std::fs::write(&p, "{\"threads\": {\"thr_1\": {\"pane\": 7}, \"thr_2\": {\"pane\": 0.25}}}").unwrap();
        let odd = Layouts::load_from(&p);
        assert_eq!((odd.pane("thr_1"), odd.pane("thr_2")), (0.5, 0.25), "a share that isn't one is left out");
        std::fs::write(&p, "not json").unwrap();
        assert_eq!(Layouts::load_from(&p).pane("thr_2"), 0.5);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
