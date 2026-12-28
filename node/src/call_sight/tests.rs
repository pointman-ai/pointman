//! What agents see (call_sight.rs): the right frame once per agent, the seen rule (text-only changes count), the caps,
//! look and its crop, and what goes through core.

use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

// ------------------------------------------------------------------ stand-ins

fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// A stand-in screen, 1920×1080 as a retina Mac sends it: dark 5×7 glyphs on a light page, a line of them for each
/// seed (0: a blank line), 8 px a glyph, 18 px a line.
fn page(lines: &[u64]) -> Picture {
    let (w, h) = (1920, 1080);
    let mut rgb = vec![235u8; w * h * 3];
    for (i, seed) in lines.iter().enumerate().filter(|(_, s)| **s != 0) {
        let y0 = 20 + i * 18;
        for c in 0..230 {
            let bits = mix(seed.wrapping_mul(1000).wrapping_add(c as u64));
            if bits >> 60 == 0 {
                continue; // a space
            }
            for gy in 0..7 {
                for gx in 0..5 {
                    if bits >> (gy * 5 + gx) & 1 == 1 {
                        let (x, y) = (20 + c * 8 + gx, y0 + gy);
                        if x < w && y < h {
                            rgb[(y * w + x) * 3..(y * w + x) * 3 + 3].copy_from_slice(&[40, 40, 40]);
                        }
                    }
                }
            }
        }
    }
    Picture { w, h, rgb }
}

/// `n` lines of text, line i from seed i + 1.
fn text(n: usize) -> Vec<u64> {
    (1..=n as u64).collect()
}

/// A stand-in camera frame: a smooth light-to-dark gradient one way or the other, with ±`noise` on every pixel.
fn camera(left_to_right: bool, noise: u8, seed: u64) -> Picture {
    let (w, h) = (1280, 720);
    let mut rgb = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            let g = if left_to_right { 40 + x * 170 / w } else { 210 - x * 170 / w } as i32;
            let r = mix(seed ^ (y * w + x) as u64);
            let n = (r % (2 * u64::from(noise) + 1)) as i32 - i32::from(noise);
            let v = (g + n + (y as i32 / 90)).clamp(0, 255) as u8;
            rgb.extend_from_slice(&[v, v, v]);
        }
    }
    Picture { w, h, rgb }
}

fn noisy(p: &Picture, noise: u8) -> Picture {
    let rgb = p
        .rgb
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let n = (mix(i as u64) % (2 * u64::from(noise) + 1)) as i32 - i32::from(noise);
            (i32::from(*v) + n).clamp(0, 255) as u8
        })
        .collect();
    Picture { w: p.w, h: p.h, rgb }
}

fn jpeg(p: &Picture) -> Bytes {
    p.jpeg(90).unwrap().into()
}

/// A call's shares as the store keeps them, and which frames were asked for.
#[derive(Default)]
struct Store {
    live: Mutex<Vec<Live>>,
    frames: Mutex<HashMap<String, Vec<Frame>>>,
    /// While it's set, `live` waits (a turn that's still being worked on).
    hold: AtomicBool,
}

impl Store {
    fn share(&self, id: &str, handle: &str, kind: Kind, title: &str) {
        let s = Live { id: id.into(), handle: handle.into(), kind, title: title.into(), changed_ms: None };
        self.live.lock().unwrap().push(s);
    }

    fn frame(&self, id: &str, ms: i64, p: &Picture) {
        self.frames.lock().unwrap().entry(id.into()).or_default().push(Frame { ms, jpeg: jpeg(p) });
        for s in self.live.lock().unwrap().iter_mut().filter(|s| s.id == id) {
            s.changed_ms = Some(ms);
        }
    }

    fn end(&self, id: &str) {
        self.live.lock().unwrap().retain(|s| s.id != id);
        self.frames.lock().unwrap().remove(id);
    }
}

impl Shares for Store {
    fn live(&self) -> Vec<Live> {
        while self.hold.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(2));
        }
        self.live.lock().unwrap().clone()
    }

    fn at_or_before(&self, share: &str, ms: i64) -> Option<Frame> {
        let frames = self.frames.lock().unwrap();
        frames.get(share)?.iter().filter(|f| f.ms <= ms).max_by_key(|f| f.ms).cloned()
    }

    fn newest(&self, share: &str) -> Option<Frame> {
        self.frames.lock().unwrap().get(share)?.iter().max_by_key(|f| f.ms).cloned()
    }
}

/// Each line of a turn: its caption, and the frame's size when one went.
fn read(shown: &[cr::Shown]) -> Vec<(String, Option<(usize, usize)>)> {
    shown
        .iter()
        .map(|s| {
            let size = s.jpeg.as_ref().map(|j| {
                let p = Picture::decode(j).unwrap();
                (p.w, p.h)
            });
            (s.caption.clone(), size)
        })
        .collect()
}

fn grey_of(jpeg: &[u8]) -> Grey {
    Picture::decode(jpeg).unwrap().grey()
}

/// Which of `pages` a frame an agent was given shows: the one its 1280 px grey copy is nearest (it went through two
/// JPEGs, so it never matches any exactly).
fn which(jpeg: &[u8], pages: &[&Picture]) -> usize {
    let shown = grey_of(jpeg);
    let apart = |p: &Picture| {
        let g = p.clone_shrunk().grey();
        shown.px.iter().zip(&g.px).map(|(a, b)| u64::from(a.abs_diff(*b))).sum::<u64>()
    };
    (0..pages.len()).min_by_key(|i| apart(pages[*i])).unwrap()
}

// ------------------------------------------------------------------ the seen rule

/// A screen changed when only its text did is seen as changed (voicelab [22582]: a 9×8 hash calls a failing test 3
/// bits apart), and the small noise of a frame encoded again isn't.
#[test]
fn a_screen_changes_with_its_text_and_not_with_noise() {
    let before = page(&text(30)).shrink(LONG_EDGE);
    assert_eq!((before.w, before.h), (1280, 720));
    let failed = page(&text(41)).shrink(LONG_EDGE);
    let mut one = text(30);
    one[12] = 999; // one line edited
    let edited = page(&one).shrink(LONG_EDGE);
    let same = noisy(&before, 2);

    let print = |p: &Picture| Print::of(Kind::Screen, p);
    assert!(print(&failed).moved(&print(&before)), "eleven new lines");
    assert!(print(&edited).moved(&print(&before)), "one line edited");
    assert!(!print(&same).moved(&print(&before)), "noise of ±2 levels");
    assert!(!print(&before).moved(&print(&before)));

    // what a hash alone would have missed
    let hash = |p: &Picture| p.grey().dhash();
    assert!((hash(&edited) ^ hash(&before)).count_ones() <= HASH_MOVED, "the hash can't see one line");

    // a different size (a window resized) is a change
    let small = page(&text(30)).shrink(1000);
    assert!(print(&small).moved(&print(&before)));
}

/// A camera's every frame differs a little: it's seen by its hash, within 4 bits.
#[test]
fn a_camera_is_seen_by_its_hash() {
    let print = |p: &Picture| Print::of(Kind::Camera, p);
    let a = camera(true, 6, 1);
    let b = camera(true, 6, 2);
    assert!(!print(&b).moved(&print(&a)), "the same scene, its noise moved");
    assert!(Print::of(Kind::Screen, &b).moved(&Print::of(Kind::Screen, &a)) || a.rgb != b.rgb);
    let other = camera(false, 6, 3);
    assert!(print(&other).moved(&print(&a)), "another scene");
}

#[test]
fn shrinking_averages_and_never_grows() {
    // a 4×2 picture of two colours, halved: each pixel the mean of its 2×2
    let rgb = [0, 0, 0, 100, 100, 100, 200, 200, 200, 40, 40, 40].repeat(2);
    let p = Picture { w: 4, h: 2, rgb }.shrink(2);
    assert_eq!((p.w, p.h), (2, 1));
    assert_eq!(p.rgb, [50, 50, 50, 120, 120, 120]);
    let small = Picture { w: 3, h: 2, rgb: vec![9; 18] }.shrink(1280);
    assert_eq!((small.w, small.h), (3, 2), "never made bigger");
    // 1920 × 1080 to 1280 × 720, and 1080 × 1920 to 720 × 1280
    let tall = Picture { w: 1080, h: 1920, rgb: vec![128; 1080 * 1920 * 3] }.shrink(LONG_EDGE);
    assert_eq!((tall.w, tall.h), (720, 1280));
    assert!(tall.rgb.iter().all(|v| *v == 128));
}

// ------------------------------------------------------------------ turns

const SEEN: &str = "[james's screen: unchanged since you last saw it]";

/// A turn gets the frame showing as the person finished speaking (the newest at or before `to_ms`), scaled to 1280 px,
/// once for each agent: the next turn on the same picture gets a line.
#[test]
fn a_turn_gets_the_frame_showing_as_they_finished_and_each_agent_gets_it_once() {
    let store = Store::default();
    store.share("share_1", "james", Kind::Screen, "Display 1");
    let pages = [page(&text(10)), page(&text(20)), page(&text(30))];
    for (i, p) in pages.iter().enumerate() {
        store.frame("share_1", 1000 * (i as i64 + 1), p);
    }
    let sight = Sight::new();
    let t0 = Instant::now();
    let turn = sight.turn(7, &store, Some(2500), t0);
    let got = read(&turn);
    assert_eq!(got.len(), 1);
    let (caption, size) = &got[0];
    assert!(caption.starts_with("[james's screen, \"Display 1\" (share_1), as they spoke at "), "{caption}");
    assert_eq!(*size, Some((1280, 720)));
    // the 2000 frame: what it shows is the second page
    let all: Vec<&Picture> = pages.iter().collect();
    assert_eq!(which(turn[0].jpeg.as_ref().unwrap(), &all), 1, "the frame at 2000");

    // the same frame again: a line; another agent: its own frame
    assert_eq!(read(&sight.turn(7, &store, Some(2900), t0 + EVERY * 2)), [(SEEN.to_string(), None)]);
    let other = read(&sight.turn(8, &store, Some(2500), t0));
    assert_eq!(other[0].1, Some((1280, 720)), "another agent gets it too");

    // the newest when the turn has no times (a greeting)
    let greet = sight.turn(9, &store, None, t0);
    assert!(read(&greet)[0].0.contains(" at "), "{:?}", read(&greet));
    assert_eq!(which(greet[0].jpeg.as_ref().unwrap(), &all), 2, "the newest");
}

/// A frame that moved goes at most once every 2 s for each share and agent; one that didn't move never does.
#[test]
fn a_share_s_frames_go_at_most_every_2_s_and_only_when_changed() {
    let store = Store::default();
    store.share("share_1", "james", Kind::Screen, "Display 1");
    store.frame("share_1", 1000, &page(&text(10)));
    let sight = Sight::new();
    let t0 = Instant::now();
    assert!(sight.turn(7, &store, Some(1000), t0)[0].jpeg.is_some());
    // the same picture again, encoded anew with a little noise: unchanged
    store.frame("share_1", 1500, &noisy(&page(&text(10)), 1));
    assert_eq!(read(&sight.turn(7, &store, Some(1500), t0 + EVERY * 3)), [(SEEN.to_string(), None)]);
    // a test fails a second later: changed, but inside 2 s of the last it was given
    store.frame("share_1", 2000, &page(&text(21)));
    let soon = read(&sight.turn(7, &store, Some(2000), t0 + Duration::from_secs(1)));
    assert_eq!(soon.len(), 1);
    assert!(soon[0].0.contains("changed since you last saw it") && soon[0].1.is_none(), "{soon:?}");
    // past 2 s: it goes
    let later = sight.turn(7, &store, Some(2000), t0 + EVERY + Duration::from_millis(1));
    assert!(later[0].jpeg.is_some(), "{:?}", read(&later));
}

/// With `calls_pictures` at a minute, a share's first frame goes at once, one that changed inside the minute is a line,
/// and the next goes once it's over; a look in between is still answered, and counts. Under 2 s it's 2 s.
#[test]
fn a_changing_share_s_frames_go_once_a_minute() {
    let store = Store::default();
    store.share("share_1", "james", Kind::Screen, "Display 1");
    let sight = Sight::new();
    sight.set_pictures(Box::new(|| Duration::from_secs(60)));
    let t0 = Instant::now();
    let at = |s: u64| t0 + Duration::from_secs(s);
    // a turn `s` seconds in, on a screen that has just changed: whether its frame went
    let turn = |s: u64| {
        let ms = 1000 * (s as i64 + 1);
        store.frame("share_1", ms, &page(&text(5 + s as usize % 50)));
        let got = read(&sight.turn(7, &store, Some(ms), at(s)));
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].1.is_none(), got[0].0.contains("look to see it now"), "{got:?}");
        got[0].1.is_some()
    };
    assert!(turn(0), "the first at once");
    assert!(!turn(3) && !turn(59));
    assert!(turn(60), "a minute on");
    assert!(sight.look(7, Some(&store), None, None, at(90)).unwrap()[0].jpeg.is_some(), "a look inside the minute");
    assert!(!turn(121), "a minute from the look");
    assert!(turn(150));

    let quick = Sight::new();
    quick.set_pictures(Box::new(|| Duration::ZERO));
    assert!(quick.turn(7, &store, Some(1000), t0)[0].jpeg.is_some());
    assert!(quick.turn(7, &store, Some(4000), at(1))[0].jpeg.is_none(), "never under 2 s");
    assert!(quick.turn(7, &store, Some(4000), at(2))[0].jpeg.is_some());
}

/// A still screen sent again (the app resends its newest frame each second until `share {on}`) is seen: the rule
/// compares the device's frames with each other at 1280 px, never with the q75 copy the agent was sent (shipwright,
/// 22556 [22877]). The same dense screen encoded again by the device at another quality is seen too.
#[test]
fn a_still_screen_sent_again_is_seen() {
    let store = Store::default();
    store.share("share_1", "james", Kind::Screen, "Display 1");
    let dense = page(&text(55));
    let bytes = jpeg(&dense);
    store.frames.lock().unwrap().insert("share_1".into(), vec![Frame { ms: 1000, jpeg: bytes.clone() }]);
    store.live.lock().unwrap()[0].changed_ms = Some(1000);
    let sight = Sight::new();
    let t0 = Instant::now();
    assert!(sight.turn(7, &store, Some(1000), t0)[0].jpeg.is_some());
    // the same bytes again, a second later and a second after that
    for (i, ms) in [2000, 3000].into_iter().enumerate() {
        store.frames.lock().unwrap().get_mut("share_1").unwrap().push(Frame { ms, jpeg: bytes.clone() });
        let got = read(&sight.turn(7, &store, Some(ms), t0 + EVERY * (2 + i as u32)));
        assert_eq!(got, [(SEEN.to_string(), None)], "resent at {ms}");
    }
    // the device encoding the same picture at 75 in place of 90
    let lower: Bytes = dense.jpeg(75).unwrap().into();
    store.frames.lock().unwrap().get_mut("share_1").unwrap().push(Frame { ms: 4000, jpeg: lower });
    let got = read(&sight.turn(7, &store, Some(4000), t0 + EVERY * 5));
    assert_eq!(got, [(SEEN.to_string(), None)], "the same screen at another quality");
}

/// Only the 2 most recently changed shares bring frames; a share that starts or ends says so in one line.
#[test]
fn the_two_most_recently_changed_shares_and_a_line_for_one_that_starts_or_ends() {
    let store = Store::default();
    store.share("share_1", "james", Kind::Screen, "Display 1");
    store.share("share_2", "james", Kind::Camera, "FaceTime HD Camera");
    store.share("share_3", "sam", Kind::Pane, "Lobby \"cam\"\n");
    store.frame("share_3", 1000, &camera(true, 0, 1));
    store.frame("share_1", 2000, &page(&text(5)));
    store.frame("share_2", 3000, &camera(true, 4, 2));
    let sight = Sight::new();
    let t0 = Instant::now();
    let got = read(&sight.turn(7, &store, Some(3000), t0));
    let captions: Vec<&str> = got.iter().map(|(c, _)| c.split(" as they").next().unwrap()).collect();
    assert_eq!(
        captions,
        [
            "[james's camera, \"FaceTime HD Camera\" (share_2),",
            "[james's screen, \"Display 1\" (share_1),",
            "[sam started sharing their video, \"Lobby 'cam'\"]",
        ]
    );
    assert_eq!(got.iter().filter(|(_, s)| s.is_some()).count(), 2);
    // it ends: one line, then nothing more of it
    store.end("share_3");
    let got = read(&sight.turn(7, &store, Some(3000), t0 + EVERY * 2));
    assert_eq!(got[0].0, "[sam stopped sharing their video]");
    let again = read(&sight.turn(7, &store, Some(3000), t0 + EVERY * 4));
    assert!(again.iter().all(|(c, _)| !c.contains("sam")), "{again:?}");
}

/// An agent its frames can't reach gets a line for each share, and never a frame.
#[test]
fn an_agent_frames_can_t_reach_gets_a_line() {
    let store = Store::default();
    store.share("share_1", "james", Kind::Screen, "Display 1");
    store.frame("share_1", 1000, &page(&text(3)));
    let sight = Sight::new();
    let got = read(&sight.unreachable(7, &store));
    assert_eq!(got, [("[james is sharing their screen, but it can't reach you right now]".to_string(), None)]);
}

// ------------------------------------------------------------------ looks

/// look gives each live share's newest frame, or a part of the full-size one at its own size (never made bigger), at
/// most once every 2 s; with nothing shared it says so.
#[test]
fn look_gives_the_newest_frames_and_a_region_up_close() {
    let sight = Sight::new();
    let t0 = Instant::now();
    assert_eq!(sight.look(7, None, None, None, t0), Err(NOTHING.to_string()));
    let store = Store::default();
    assert_eq!(sight.look(7, Some(&store), None, None, t0), Err(NOTHING.to_string()));
    store.share("share_1", "james", Kind::Screen, "Display 1");
    store.frame("share_1", 1000, &page(&text(5)));
    store.frame("share_1", 2000, &page(&text(9)));

    let got = sight.look(7, Some(&store), None, None, t0).unwrap();
    assert_eq!(got.len(), 1);
    assert!(got[0].caption.starts_with("[james's screen, \"Display 1\" (share_1), at "), "{}", got[0].caption);
    let shown = grey_of(got[0].jpeg.as_ref().unwrap());
    assert_eq!((shown.w, shown.h), (1280, 720));
    let (older, newest) = (page(&text(5)), page(&text(9)));
    assert_eq!(which(got[0].jpeg.as_ref().unwrap(), &[&older, &newest]), 1, "the newest");
    assert_eq!(sight.look(7, Some(&store), None, None, t0 + Duration::from_secs(1)), Err(TOO_SOON.to_string()));

    // a quarter of the bottom right, at the frame's own pixels
    let region = Region::new(0.5, 0.5, 0.25, 0.25).unwrap();
    let close = sight.look(7, Some(&store), Some("share_1"), Some(region), t0 + EVERY).unwrap();
    let part = Picture::decode(close[0].jpeg.as_ref().unwrap()).unwrap();
    assert_eq!((part.w, part.h), (480, 270));
    assert!(close[0].caption.contains("the part at x 0.50 y 0.50"), "{}", close[0].caption);
    assert_eq!(sight.look(7, Some(&store), Some("share_9"), None, t0 + EVERY * 2), Err(NO_SUCH.to_string()));

    // what a look showed counts as seen: the next turn on it is a line
    let turn = sight.turn(7, &store, Some(2000), t0 + EVERY * 5);
    assert_eq!(read(&turn), [(SEEN.to_string(), None)]);
}

// ------------------------------------------------------------------ into the session, and through core

/// The user message: each caption, its image after it, then the words (call-video.md).
#[test]
fn the_user_message_is_captions_images_then_words() {
    let shown = vec![
        cr::Shown { caption: "[james's screen, …]".into(), jpeg: Some(vec![0xff, 0xd8, 0xff, 0xd9]), ..Default::default() },
        cr::Shown { caption: "[sam stopped sharing their camera]".into(), ..Default::default() },
    ];
    let line: Value = serde_json::from_str(&crate::runs::user_line_shown("james: what's wrong?", &shown)).unwrap();
    assert_eq!(
        line,
        json!({"type": "user", "message": {"role": "user", "content": [
            {"type": "text", "text": "[james's screen, …]"},
            {"type": "image", "source": {"type": "base64", "media_type": "image/jpeg", "data": "/9j/2Q=="}},
            {"type": "text", "text": "[sam stopped sharing their camera]"},
            {"type": "text", "text": "james: what's wrong?"}]}})
    );
    // nothing shared: the words as before
    assert_eq!(crate::runs::user_line_shown("hi", &[]), crate::runs::user_line("hi"));
}

/// Through core a frame never goes: its caption becomes the line that it can't reach the agent.
#[test]
fn through_core_a_frame_becomes_a_line() {
    let shown = vec![
        cr::Shown {
            caption: "[james's screen, \"Display 1\" (share_1), as they spoke at 12:03:05]".into(),
            jpeg: Some(vec![1]),
            ..Default::default()
        },
        cr::Shown { caption: SEEN.replace("screen", "camera"), ..Default::default() },
    ];
    assert_eq!(
        for_core("james: and this?".into(), shown),
        "[james is sharing their screen, but it can't reach you right now]\n\
         [james's camera: unchanged since you last saw it]\njames: and this?"
    );
    assert_eq!(for_core("words".into(), vec![]), "words");
}

#[test]
fn captions_stay_within_300_chars() {
    let long = format!("[{}]", "é".repeat(400));
    let c = caption(long);
    assert!(c.len() <= CAPTION_MOST && c.ends_with(']'));
    let many: Vec<cr::Shown> = (0..6).map(|i| line(format!("[{i}]"))).collect();
    let fitted = fit(many);
    assert_eq!(fitted.len(), 1);
    assert_eq!(fitted[0].caption, "[0] [1] [2] [3] [4] [5]");
    assert!(clock(1_760_576_400_123).chars().filter(|c| *c == ':').count() == 2);
}

// ------------------------------------------------------------------ say

/// One say as a session took it: its words, and each caption with whether a frame came with it.
type Said = (String, Vec<(String, bool)>);

/// A live session as the waker has it: what each say brought, and whether frames reach it.
#[derive(Default)]
struct Session {
    said: Mutex<Vec<Said>>,
    away: AtomicBool,
    /// Its says and interrupts, in the order they reached it.
    order: Mutex<Vec<String>>,
}

impl LiveCalls for Session {
    fn join(
        &self,
        _: crate::wakes::LiveJoin,
        _: crate::runs::LiveOut,
    ) -> BoxFuture<'_, Result<crate::extensions::wire::AgentsJoinResponse, String>> {
        Box::pin(async { Err("not here".into()) })
    }
    fn say(&self, _live: i64, text: String, shown: Vec<cr::Shown>) -> BoxFuture<'_, Result<(), String>> {
        self.order.lock().unwrap().push(format!("say {text}"));
        let shown = shown.into_iter().map(|s| (s.caption, s.jpeg.is_some())).collect();
        self.said.lock().unwrap().push((text, shown));
        Box::pin(async { Ok(()) })
    }
    fn sees(&self, _live: i64) -> bool {
        !self.away.load(Ordering::SeqCst)
    }
    fn interrupt(&self, _live: i64) -> BoxFuture<'_, Result<(), String>> {
        self.order.lock().unwrap().push("interrupt".into());
        Box::pin(async { Ok(()) })
    }
    fn leave(&self, _live: i64, _why: String) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }
}

async fn until(what: &str, ok: impl Fn() -> bool) {
    for _ in 0..500 {
        if ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never: {what}");
}

/// say is answered before its frame is picked (the engine waits on it); the words go in after, with the frame, and an
/// agent's turns keep their order. One its frames can't reach gets the line instead.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_say_is_answered_at_once_and_its_turns_go_in_order() {
    let store = Arc::new(Store::default());
    store.share("share_1", "james", Kind::Screen, "Display 1");
    store.frame("share_1", 1000, &page(&text(4)));
    let session = Arc::new(Session::default());
    let sight = Sight::new();
    store.hold.store(true, Ordering::SeqCst);
    let calls: Arc<dyn LiveCalls> = session.clone();
    let shares: Arc<dyn Shares> = store.clone();
    sight.say(calls.clone(), 7, "james: what's this?".into(), Some(1000), Some(shares.clone()));
    sight.say(calls.clone(), 7, "james: and now?".into(), Some(1000), Some(shares.clone()));
    // both answered while the first's frame is still being picked
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(session.said.lock().unwrap().is_empty());
    store.hold.store(false, Ordering::SeqCst);
    until("both said", || session.said.lock().unwrap().len() == 2).await;
    let said = session.said.lock().unwrap().clone();
    assert_eq!(said[0].0, "james: what's this?");
    assert!(said[0].1[0].0.starts_with("[james's screen, \"Display 1\" (share_1), as they spoke at ") && said[0].1[0].1);
    assert_eq!(said[1], ("james: and now?".to_string(), vec![(SEEN.to_string(), false)]));

    // on another machine with no direct stream: a line, no frame
    session.away.store(true, Ordering::SeqCst);
    sight.say(calls, 8, "james: see it?".into(), Some(1000), Some(shares));
    until("said", || session.said.lock().unwrap().len() == 3).await;
    let line = "[james is sharing their screen, but it can't reach you right now]";
    assert_eq!(session.said.lock().unwrap()[2].1, [(line.to_string(), false)]);

    // gone: what it saw goes with it
    sight.left(7);
    assert!(!sight.agents.lock().unwrap().contains_key(&7));
}

/// An interrupt goes on the agent's queue: one sent while a say's frame is still being picked reaches the session
/// after that say's words, so it stops the answer to it (shipwright, 22556 [22940]). It's answered once it's done.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_interrupt_lands_after_a_say_still_waiting() {
    let store = Arc::new(Store::default());
    store.share("share_1", "james", Kind::Screen, "Display 1");
    store.frame("share_1", 1000, &page(&text(4)));
    let session = Arc::new(Session::default());
    let sight = Sight::new();
    let calls: Arc<dyn LiveCalls> = session.clone();
    let shares: Arc<dyn Shares> = store.clone();
    store.hold.store(true, Ordering::SeqCst);
    sight.say(calls.clone(), 7, "james: what's this?".into(), Some(1000), Some(shares));
    let (s, c) = (sight.clone(), calls.clone());
    let interrupted = tokio::spawn(async move { s.interrupt(c, 7).await });
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(session.order.lock().unwrap().is_empty(), "both wait on the say's frame");
    assert!(!interrupted.is_finished(), "answered once it's done, not before");
    store.hold.store(false, Ordering::SeqCst);
    assert_eq!(interrupted.await.unwrap(), Ok(()));
    assert_eq!(*session.order.lock().unwrap(), ["say james: what's this?", "interrupt"]);
    // nothing waiting: at once
    assert_eq!(sight.interrupt(calls, 7).await, Ok(()));
    assert_eq!(session.order.lock().unwrap().len(), 3);
}

impl Picture {
    fn clone_shrunk(&self) -> Picture {
        Picture { w: self.w, h: self.h, rgb: self.rgb.clone() }.shrink(LONG_EDGE)
    }
}
