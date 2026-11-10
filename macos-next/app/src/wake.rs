//! Live updates again as soon as this Mac wakes (VEL-87). A connection that died while the Mac slept says nothing:
//! the stream would only notice after three missed pings (up to a minute), and one waiting to try again would wait
//! out its wait. On NSWorkspace's didWake the board connects again at once (`Board::reconnect`), and goes on after the
//! last event it had. Each wake leaves two lines in next.log (crashlog.rs): "woke: reconnecting", then how long until
//! the board was live again, so a night's sleeps can be read back.

use std::time::Duration;

use gpui::{App, WindowHandle};

use crate::root::Root;

/// How long a wake is watched for the board to be live again.
const WATCHED: Duration = Duration::from_secs(120);
/// A board still live this long after the reconnect was asked never dropped (its reconnect was quick, or it has none).
const NO_DROP: Duration = Duration::from_secs(2);

/// One wake, watched: the board's `live` read now and then, and the line to write once it's settled.
#[derive(Debug, Default)]
pub struct Woke {
    went_down: bool,
}

impl Woke {
    /// The board read `live` at `since` after waking: the line to write, once it's live again (or it's given up).
    pub fn seen(&mut self, live: bool, since: Duration) -> Option<String> {
        self.went_down |= !live;
        if live && (self.went_down || since >= NO_DROP) {
            Some(format!("woke: live again after {:.1} s", since.as_secs_f64()))
        } else if !live && since >= WATCHED {
            Some(format!("woke: not live {} s after waking", WATCHED.as_secs()))
        } else {
            None
        }
    }
}

/// Reconnects the window's board each time this Mac wakes, for the app's life.
#[cfg(target_os = "macos")]
pub fn follow(window: WindowHandle<Root>, cx: &mut App) {
    use std::ptr::NonNull;
    use std::time::Instant;

    use futures::StreamExt;
    use objc2_app_kit::{NSWorkspace, NSWorkspaceDidWakeNotification};
    use objc2_foundation::NSNotification;

    let (woke, mut wakes) = futures::channel::mpsc::unbounded::<()>();
    let block = block2::RcBlock::new(move |_: NonNull<NSNotification>| {
        let _ = woke.unbounded_send(());
    });
    // SAFETY: the name is AppKit's constant; the block only sends on a channel, from whichever thread posts it
    let observer = unsafe {
        NSWorkspace::sharedWorkspace().notificationCenter().addObserverForName_object_queue_usingBlock(
            Some(NSWorkspaceDidWakeNotification),
            None,
            None,
            &block,
        )
    };
    cx.spawn(async move |cx| {
        // (kept while it listens: the observer is the app's for its life)
        let _observer = observer;
        while wakes.next().await.is_some() {
            let at = Instant::now();
            eprintln!("{} woke: reconnecting", jiff::Timestamp::now());
            if window.update(cx, |root, _, _| root.board.borrow().reconnect()).is_err() {
                return;
            }
            let mut watch = Woke::default();
            loop {
                cx.background_executor().timer(Duration::from_millis(200)).await;
                let Ok(live) = window.update(cx, |root, _, _| root.board.borrow().connection().live) else { return };
                if let Some(line) = watch.seen(live, at.elapsed()) {
                    eprintln!("{} {line}", jiff::Timestamp::now());
                    break;
                }
            }
        }
    })
    .detach();
}

#[cfg(not(target_os = "macos"))]
pub fn follow(_window: WindowHandle<Root>, _cx: &mut App) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn a_wake_says_how_long_until_the_board_was_live_again() {
        // the reconnect drops it, then it's back
        let mut w = Woke::default();
        assert_eq!(w.seen(true, ms(200)), None, "still the old connection: not yet");
        assert_eq!(w.seen(false, ms(400)), None);
        assert_eq!(w.seen(true, ms(1600)).as_deref(), Some("woke: live again after 1.6 s"));
        // never seen down: live again by the time it's looked for a while
        let mut w = Woke::default();
        assert_eq!(w.seen(true, ms(1800)), None);
        assert_eq!(w.seen(true, ms(2000)).as_deref(), Some("woke: live again after 2.0 s"));
        // no network on waking: said once it's given up
        let mut w = Woke::default();
        assert_eq!(w.seen(false, ms(60_000)), None);
        assert_eq!(w.seen(false, WATCHED).as_deref(), Some("woke: not live 120 s after waking"));
    }
}
