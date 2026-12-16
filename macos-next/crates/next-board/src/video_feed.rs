//! A video pane's pictures (docs/dev/video.md): live frames from a node, a camera's or a screen's, which only the app
//! that opened the pane can see (its key is this app's). `Board::video_feed(pane)` gives one: the newest picture,
//! decoded, newest wins, and how its path is doing; and the way back for what the view wants (its size, or paused).
//! The fixture's is one still picture (`still`).

use std::sync::{Arc, Mutex};

/// One picture, decoded: BGRA, top row first, `width` × `height`.
#[derive(Clone, PartialEq, Eq)]
pub struct VideoPicture {
    /// its place in the pane's count (newest wins: a lower one is never shown after a higher)
    pub seq: u64,
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

impl std::fmt::Debug for VideoPicture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "VideoPicture {{ seq: {}, {}×{} }}", self.seq, self.width, self.height)
    }
}

/// How a video pane's path is doing, as its view says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VideoPhase {
    /// opened; its node hasn't said where to reach it yet
    Opening,
    /// knocking on its paths
    Attaching,
    /// a path is attached: `path` is where (this Mac, or one of the machine's addresses)
    Live { path: String },
    /// none attached in 10 s: still trying, as Swift says it
    NoPath { machine: String },
    /// it's closed, and why
    Closed(String),
}

/// What the view wants: its width in pixels, and whether it's in sight (out of sight, the node pauses it). The feed
/// tells the node (`video_ctl hint`) as Swift's does: the pane's own rate while in sight, 0 out of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoHint {
    pub width: u32,
    pub visible: bool,
}

/// One video pane's feed. Read from the UI's thread; written by the path's.
pub trait VideoFeed: Send + Sync {
    /// the newest picture not taken yet; older ones were dropped unseen
    fn take(&self) -> Option<VideoPicture>;
    /// how its path is doing
    fn phase(&self) -> VideoPhase;
    /// a count that moves with each new picture or phase: the view draws again when it does
    fn version(&self) -> u64;
    /// what the view wants now: sent to the node when it changes
    fn hint(&self, hint: VideoHint);
    /// whether the pane has sound (its speaker button shows)
    fn has_sound(&self) -> bool {
        false
    }
    /// its speaker: on until it's turned off
    fn speaker(&self) -> bool {
        true
    }
    /// Off, the node stops sending sound, and the extension its microphone once no one wants it.
    fn set_speaker(&self, _on: bool) {}
    /// pictures wait for their moment in the sound: the view looks for one each frame, not only when the count moves
    fn pacing(&self) -> bool {
        false
    }
    /// its `opened` said people may control it (`control`, EXT-156)
    fn controllable(&self) -> bool {
        false
    }
}

/// The fixture's feed: one picture (a test card), as a live pane on this Mac would show it.
pub struct StillFeed {
    picture: Mutex<Option<VideoPicture>>,
    pub hints: Mutex<Vec<VideoHint>>,
}

impl VideoFeed for StillFeed {
    fn take(&self) -> Option<VideoPicture> {
        self.picture.lock().unwrap().take()
    }
    fn phase(&self) -> VideoPhase {
        VideoPhase::Live { path: "this Mac".into() }
    }
    fn version(&self) -> u64 {
        1
    }
    fn hint(&self, hint: VideoHint) {
        let mut h = self.hints.lock().unwrap();
        if h.last() != Some(&hint) {
            h.push(hint);
        }
    }
}

/// A test card of `width` × `height`: seven bars, as a camera's colour bars.
pub fn test_card(width: u32, height: u32) -> VideoPicture {
    // BGRA: white, yellow, cyan, green, magenta, red, blue
    const BARS: [[u8; 4]; 7] = [
        [235, 235, 235, 255],
        [16, 235, 235, 255],
        [235, 235, 16, 255],
        [16, 235, 16, 255],
        [235, 16, 235, 255],
        [16, 16, 235, 255],
        [235, 16, 16, 255],
    ];
    let mut bgra = Vec::with_capacity((width * height * 4) as usize);
    for _ in 0..height {
        for x in 0..width {
            bgra.extend_from_slice(&BARS[(x * 7 / width.max(1)) as usize % 7]);
        }
    }
    VideoPicture { seq: 0, width, height, bgra }
}

/// The fixture's video pane's feed: its test card once.
pub fn still() -> Arc<StillFeed> {
    Arc::new(StillFeed { picture: Mutex::new(Some(test_card(640, 360))), hints: Mutex::new(vec![]) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fixtures_still_is_taken_once_and_its_hints_kept_as_they_change() {
        let f = still();
        let p = f.take().expect("its picture");
        assert_eq!((p.width, p.height, p.bgra.len()), (640, 360, 640 * 360 * 4));
        assert_eq!(&p.bgra[..4], &[235, 235, 235, 255], "white first");
        assert_eq!(&p.bgra[(639 * 4)..(640 * 4)], &[235, 16, 16, 255], "blue last");
        assert_eq!(f.take(), None, "taken");
        let h = VideoHint { width: 1280, visible: true };
        f.hint(h);
        f.hint(h);
        f.hint(VideoHint { width: 1280, visible: false });
        assert_eq!(f.hints.lock().unwrap().len(), 2, "a hint only when it changes");
    }
}
