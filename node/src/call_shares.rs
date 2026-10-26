//! A hosted call's shares (docs/dev/call-video.md; VOICE-30, VOICE-33): each live share's recent frames, kept here for
//! the call's agents, in memory only and gone when the share ends. Core says who shares what (`call.share`,
//! `call.unshare`); the frames come up the sharer's call pane (call.rs, direction 6) and never reach core.
//!
//! - **What's kept:** for each share, its frames of the last [`KEPT`] at most one every [`EVERY`], plus the newest:
//!   each with its time on the node's clock (the sharer's captured_ms, mapped by the smallest arrival minus captured
//!   seen on its pane, call.rs), its width and height, and the JPEG as it came.
//! - **Live** is a share with a first frame: the one that sends its `share {on}` event and reports `live_at`. One
//!   asked for (call.share) with no frame yet is kept for its frames, but isn't live.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;

use tokio::sync::watch;
use tokio_tungstenite::tungstenite::Bytes;

/// How far back a share's frames are kept, by their times.
pub const KEPT_MS: i64 = 10_000;
/// The kept frames are at least this far apart (the newest is always kept besides).
pub const EVERY_MS: i64 = 1_000;

/// What's shared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Camera,
    Screen,
    /// A video pane the sharer has open, its frames forwarded.
    Pane,
}

impl Kind {
    /// As the `share` event says it.
    pub fn word(self) -> &'static str {
        match self {
            Kind::Camera => "camera",
            Kind::Screen => "screen",
            Kind::Pane => "pane",
        }
    }
}

/// One frame of a share. A clone shares its JPEG's bytes, never copies them.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    /// When it was captured, on the node's clock (Unix ms).
    pub at_ms: i64,
    /// The same as the sharer's device stamped it, on its own clock: passed on as it came to the call's devices.
    pub captured_ms: u64,
    pub width: u16,
    pub height: u16,
    /// One whole JPEG, as the sharer's device sent it (its long edge at most 1920 px).
    pub jpeg: Bytes,
}

/// A live share, as [`ShareStore::live`] lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct Live {
    /// `share_N`, core's.
    pub id: String,
    /// Its number on the wire (a frame's share_no).
    pub no: u16,
    /// Who shares it, by handle.
    pub handle: String,
    pub kind: Kind,
    /// "MacBook Pro Camera", "Display 1", "Safari: pointman.ai".
    pub title: String,
    /// Its newest frame's time, on the node's clock: when it last changed (a screen sends a frame only then).
    pub newest_ms: i64,
}

/// A share as call.share asked for it, and whether it's live (has a frame).
#[derive(Debug, Clone, PartialEq)]
pub struct Asked {
    pub id: String,
    pub no: u16,
    pub handle: String,
    pub kind: Kind,
    pub title: String,
    pub live: bool,
}

struct Share {
    id: String,
    handle: String,
    kind: Kind,
    title: String,
    /// Kept frames, oldest first, each at least [`EVERY_MS`] after the one before.
    kept: VecDeque<Frame>,
    newest: Option<Frame>,
}

impl Share {
    fn frames(&self) -> impl Iterator<Item = &Frame> {
        self.kept.iter().chain(self.newest.iter())
    }

    fn asked(&self, no: u16) -> Asked {
        let (id, handle, title) = (self.id.clone(), self.handle.clone(), self.title.clone());
        Asked { id, no, handle, kind: self.kind, title, live: self.newest.is_some() }
    }
}

/// What [`ShareStore::put`] made of a frame.
#[derive(Debug, PartialEq, Eq)]
pub enum Put {
    /// The share's first: it's live now.
    First,
    Next,
    /// No share of that number is asked for in the call, or it isn't this person's.
    NotTheirs,
}

/// One hosted call's shares and their recent frames.
pub struct ShareStore {
    shares: Mutex<BTreeMap<u16, Share>>,
    changed: watch::Sender<u64>,
}

impl Default for ShareStore {
    fn default() -> Self {
        ShareStore { shares: Mutex::default(), changed: watch::Sender::new(0) }
    }
}

impl ShareStore {
    /// Its newest frame. None for a share that isn't live (or isn't one).
    pub fn newest(&self, share: &str) -> Option<Frame> {
        let shares = self.shares.lock().unwrap();
        shares.values().find(|s| s.id == share)?.newest.clone()
    }

    /// The newest of its kept frames captured at or before `node_ms` (Unix ms on the node's clock): the one showing
    /// then. None when it has none that old.
    pub fn at_or_before(&self, share: &str, node_ms: i64) -> Option<Frame> {
        let shares = self.shares.lock().unwrap();
        let s = shares.values().find(|s| s.id == share)?;
        // the later of two at the same time is the newer
        s.frames()
            .filter(|f| f.at_ms <= node_ms)
            .fold(None, |best: Option<&Frame>, f| match best {
                Some(b) if b.at_ms > f.at_ms => Some(b),
                _ => Some(f),
            })
            .cloned()
    }

    /// The live shares (each with a frame), in the order of their numbers.
    pub fn live(&self) -> Vec<Live> {
        let shares = self.shares.lock().unwrap();
        shares
            .iter()
            .filter_map(|(no, s)| {
                let newest = s.newest.as_ref()?;
                Some(Live {
                    id: s.id.clone(),
                    no: *no,
                    handle: s.handle.clone(),
                    kind: s.kind,
                    title: s.title.clone(),
                    newest_ms: newest.at_ms,
                })
            })
            .collect()
    }

    /// Changes each time a share goes live or ends, and with each frame.
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }

    fn change(&self) {
        self.changed.send_modify(|n| *n += 1);
    }

    // ------------------------------------------------------------------ the node's side

    /// A share asked for (call.share): its frames are taken from now on. False when its number or id is taken.
    pub fn add(&self, id: &str, no: u16, handle: &str, kind: Kind, title: &str) -> bool {
        let mut shares = self.shares.lock().unwrap();
        if no == 0 || shares.contains_key(&no) || shares.values().any(|s| s.id == id) {
            return false;
        }
        let s = Share {
            id: id.to_string(),
            handle: handle.to_string(),
            kind,
            title: title.to_string(),
            kept: VecDeque::new(),
            newest: None,
        };
        shares.insert(no, s);
        true
    }

    /// A share ended: its frames go. What it was; None when it wasn't one.
    pub fn remove(&self, id: &str) -> Option<Asked> {
        self.remove_if(id, |_| true)
    }

    /// A share asked for that never had a frame ends (call.share's 15 s went by). What it was; None when it isn't
    /// one, or it's live.
    pub fn remove_unlive(&self, id: &str) -> Option<Asked> {
        self.remove_if(id, |s| s.newest.is_none())
    }

    fn remove_if(&self, id: &str, ok: impl Fn(&Share) -> bool) -> Option<Asked> {
        let mut shares = self.shares.lock().unwrap();
        let no = *shares.iter().find(|(_, s)| s.id == id && ok(s))?.0;
        let gone = shares.remove(&no)?.asked(no);
        drop(shares);
        if gone.live {
            self.change();
        }
        Some(gone)
    }

    /// Every share of this person's, live or not: their ids.
    pub fn of(&self, handle: &str) -> Vec<String> {
        let shares = self.shares.lock().unwrap();
        shares.values().filter(|s| s.handle == handle).map(|s| s.id.clone()).collect()
    }

    /// Share `no` as asked for.
    pub fn about(&self, no: u16) -> Option<Asked> {
        self.shares.lock().unwrap().get(&no).map(|s| s.asked(no))
    }

    /// Each live share as asked for, with its newest frame: for a device's replay.
    pub fn newest_of_each(&self) -> Vec<(Asked, Frame)> {
        let shares = self.shares.lock().unwrap();
        shares.iter().filter_map(|(no, s)| Some((s.asked(*no), s.newest.clone()?))).collect()
    }

    /// A frame for share `no` from `handle`'s pane: the newest now. The one it replaces is kept when it's at least
    /// [`EVERY_MS`] after the last one kept; past [`KEPT_MS`] before the newest, the oldest go.
    pub fn put(&self, no: u16, handle: &str, f: Frame) -> Put {
        let mut shares = self.shares.lock().unwrap();
        let Some(s) = shares.get_mut(&no).filter(|s| s.handle == handle) else { return Put::NotTheirs };
        let newest_ms = f.at_ms;
        let first = match s.newest.replace(f) {
            None => true,
            Some(was) => {
                if s.kept.back().is_none_or(|k| was.at_ms - k.at_ms >= EVERY_MS) {
                    s.kept.push_back(was);
                }
                false
            }
        };
        while s.kept.front().is_some_and(|k| k.at_ms < newest_ms - KEPT_MS) {
            s.kept.pop_front();
        }
        drop(shares);
        self.change();
        if first {
            Put::First
        } else {
            Put::Next
        }
    }

    /// For the caps' test: how many frames share `no` keeps, the newest included.
    #[cfg(test)]
    fn held(&self, no: u16) -> usize {
        self.shares.lock().unwrap().get(&no).map_or(0, |s| s.frames().count())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(at_ms: i64) -> Frame {
        Frame {
            at_ms,
            captured_ms: at_ms as u64,
            width: 2,
            height: 1,
            jpeg: Bytes::from_static(&[0xff, 0xd8, 0xff, 0xd9]),
        }
    }

    /// A share takes frames only once asked for, and only from its own person; its first makes it live; the newest
    /// and the one showing at a time are found; it's gone when it ends, and one with no frame can end alone.
    #[test]
    fn a_share_takes_its_persons_frames_and_finds_the_one_showing() {
        let store = ShareStore::default();
        let changes = store.changes();
        assert_eq!(store.put(1, "james", frame(1_000)), Put::NotTheirs, "not asked for yet");
        assert!(store.add("share_1", 1, "james", Kind::Screen, "Display 1"));
        assert!(!store.add("share_9", 1, "cairn", Kind::Camera, "Camera"), "its number is taken");
        assert!(!store.add("share_1", 2, "cairn", Kind::Camera, "Camera"), "its id is taken");
        assert!(store.live().is_empty(), "no frame yet: not live");
        assert_eq!(store.put(1, "cairn", frame(1_000)), Put::NotTheirs, "another person's");
        assert_eq!(store.put(1, "james", frame(1_000)), Put::First);
        assert_eq!(store.put(1, "james", frame(2_500)), Put::Next);
        assert_eq!(store.put(1, "james", frame(4_000)), Put::Next);
        assert!(changes.has_changed().unwrap());
        assert_eq!(
            store.live(),
            vec![Live {
                id: "share_1".into(),
                no: 1,
                handle: "james".into(),
                kind: Kind::Screen,
                title: "Display 1".into(),
                newest_ms: 4_000,
            }]
        );
        assert_eq!(store.newest("share_1").map(|f| f.at_ms), Some(4_000));
        assert_eq!(store.at_or_before("share_1", 3_999).map(|f| f.at_ms), Some(2_500));
        assert_eq!(store.at_or_before("share_1", 2_500).map(|f| f.at_ms), Some(2_500));
        assert_eq!(store.at_or_before("share_1", 9_000).map(|f| f.at_ms), Some(4_000));
        assert_eq!(store.at_or_before("share_1", 999), None, "none that old");
        assert_eq!(store.newest("share_2"), None);
        assert_eq!(store.of("james"), vec!["share_1".to_string()]);
        assert_eq!(store.remove_unlive("share_1"), None, "it's live");
        let gone = store.remove("share_1").unwrap();
        assert_eq!((gone.no, gone.kind, gone.live), (1, Kind::Screen, true));
        assert_eq!(store.remove("share_1"), None);
        assert_eq!(store.newest("share_1"), None);
        assert!(store.live().is_empty());
        store.add("share_2", 2, "james", Kind::Camera, "Camera");
        assert_eq!(store.remove_unlive("share_2").map(|a| (a.no, a.live)), Some((2, false)));
        assert!(store.of("james").is_empty());
    }

    /// At 5 frames a second for 30 s, a share keeps the last 10 s at most one a second, plus the newest: at most 11
    /// frames, a second apart.
    #[test]
    fn a_share_keeps_ten_seconds_one_a_second_plus_the_newest() {
        let store = ShareStore::default();
        store.add("share_1", 1, "james", Kind::Camera, "Camera");
        for i in 0..150 {
            store.put(1, "james", frame(100_000 + i * 200));
        }
        let newest = 100_000 + 149 * 200;
        assert_eq!(store.newest("share_1").map(|f| f.at_ms), Some(newest));
        assert!(store.held(1) <= 11, "{} held", store.held(1));
        let times: Vec<i64> =
            (0..10).filter_map(|s| store.at_or_before("share_1", newest - s * 1_000).map(|f| f.at_ms)).collect();
        assert_eq!(times.len(), 10, "a frame for each of the last 10 s: {times:?}");
        for t in &times[1..] {
            assert!(newest - t <= KEPT_MS, "{t} is over 10 s old");
        }
        assert_eq!(store.at_or_before("share_1", newest - KEPT_MS - EVERY_MS - 1), None, "older ones are gone");
        // the one showing at a time is never more than a second older than the frame that was
        let at = newest - 4_300;
        let got = store.at_or_before("share_1", at).unwrap().at_ms;
        assert!(at - got < EVERY_MS, "{got} for {at}");
    }
}
