//! A file opened from a link (VEL-84): `pointman://asset/<id>?v=<version>&t=<seconds>`, as the Mac's
//! `AppModel.route(for:)` reads it, opens the file at that version, and a video or audio at that moment once its player
//! is shown and has the file. A seek asked of a player that isn't ready is lost, so it's asked again each tick until
//! the player is there, given up after `SEEK_WAIT` or once another file's open.

use std::time::{Duration, Instant};

use gpui::Context;

use crate::{FilesView, fmt, native};

/// how long a link's moment is waited for (a live board reads the file first, then the player loads it)
pub const SEEK_WAIT: Duration = Duration::from_secs(20);
/// close enough to the moment asked for
const NEAR: f64 = 0.5;

/// A link's moment in a file, waiting for its player.
#[derive(Clone, Debug, PartialEq)]
pub struct Seek {
    pub file: String,
    pub at: f64,
    pub since: Instant,
}

/// What a tick does about a moment waited for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    /// the player isn't there yet
    Wait,
    /// ask the player to go there
    Go,
    /// it's there: done
    There,
    /// another file's open, it isn't a video or audio, or it's waited long enough
    GiveUp,
}

/// `open`: the file open or being opened; `timed`: it's a video or audio (None: not read yet); `now`: where its shown
/// player is, None when it isn't shown or has nothing.
pub fn step(s: &Seek, open: Option<&str>, timed: Option<bool>, now: Option<f64>, waited: Duration) -> Step {
    if open != Some(s.file.as_str()) || timed == Some(false) || waited > SEEK_WAIT {
        return Step::GiveUp;
    }
    match now {
        Some(t) if (t - s.at).abs() < NEAR => Step::There,
        Some(_) => Step::Go,
        None => Step::Wait,
    }
}

/// a link's `t`, as Swift takes it: a moment that's a number, not below 0 (t=nan or inf went to the player as a seek it
/// can't make)
pub fn moment(t: Option<f64>) -> Option<f64> {
    t.filter(|t| t.is_finite() && *t >= 0.)
}

impl FilesView {
    /// Opens `id` at `version` (the latest when None), and a video or audio at `seek` seconds once its player is there.
    pub fn open_file_at(&mut self, id: &str, version: Option<String>, seek: Option<f64>, cx: &mut Context<Self>) {
        self.open_file(id, version, cx);
        self.seek_wanted = moment(seek).map(|at| Seek { file: id.to_string(), at, since: Instant::now() });
    }

    /// the moment a link asked for, while it's waited for
    pub fn seek_wanted(&self) -> Option<&Seek> {
        self.seek_wanted.as_ref()
    }

    /// Each tick: the moment a link asked for, asked of the open file's player until it's there.
    pub(crate) fn seek_when_shown(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.seek_wanted.clone() else { return };
        let open = self.file.as_ref().map(|f| f.id.clone()).or_else(|| self.opening.as_ref().map(|o| o.0.clone()));
        let timed = self.file.as_ref().map(|_| self.is_timed());
        let now = if native::shown(&self.viewer) { native::time(&self.viewer) } else { None };
        match step(&s, open.as_deref(), timed, now, s.since.elapsed()) {
            Step::Wait => {}
            Step::Go => native::seek(&self.viewer, s.at, false),
            Step::There => {
                self.seek_wanted = None;
                self.status = format!("At {}", fmt::timecode(s.at));
                cx.notify();
            }
            Step::GiveUp => self.seek_wanted = None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(t: f64) -> Seek {
        Seek { file: "file_7".into(), at: t, since: Instant::now() }
    }

    #[test]
    fn a_links_moment_is_asked_of_the_player_until_its_there() {
        let s = at(12.5);
        let soon = Duration::from_secs(1);
        assert_eq!(step(&s, Some("file_7"), None, None, soon), Step::Wait, "the file's still being read");
        assert_eq!(step(&s, Some("file_7"), Some(true), None, soon), Step::Wait, "its player isn't shown yet");
        assert_eq!(step(&s, Some("file_7"), Some(true), Some(0.), soon), Step::Go);
        assert_eq!(step(&s, Some("file_7"), Some(true), Some(12.4), soon), Step::There);
        assert_eq!(step(&s, Some("file_8"), Some(true), Some(0.), soon), Step::GiveUp, "another file's open");
        assert_eq!(step(&s, Some("file_7"), Some(false), None, soon), Step::GiveUp, "an image has no moments");
        assert_eq!(step(&s, Some("file_7"), Some(true), Some(0.), SEEK_WAIT + soon), Step::GiveUp);
    }

    #[test]
    fn a_moment_is_a_number_not_below_nought() {
        assert_eq!(moment(Some(12.5)), Some(12.5));
        assert_eq!(moment(Some(0.)), Some(0.));
        assert_eq!(moment(Some(f64::NAN)), None);
        assert_eq!(moment(Some(f64::INFINITY)), None);
        assert_eq!(moment(Some(-1.)), None);
        assert_eq!(moment(None), None);
    }
}
