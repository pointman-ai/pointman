//! Live updates again as soon as this Mac wakes (VEL-87). A connection that died while the Mac slept says nothing:
//! the stream would only notice after three missed pings (up to a minute), and one waiting to try again would wait
//! out its wait. On NSWorkspace's didWake the board connects again at once (`Board::reconnect`), and goes on after the
//! last event it had.

use gpui::{App, WindowHandle};

use crate::root::Root;

/// Reconnects the window's board each time this Mac wakes, for the app's life.
#[cfg(target_os = "macos")]
pub fn follow(window: WindowHandle<Root>, cx: &mut App) {
    use std::ptr::NonNull;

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
            if window.update(cx, |root, _, _| root.board.borrow().reconnect()).is_err() {
                return;
            }
        }
    })
    .detach();
}

#[cfg(not(target_os = "macos"))]
pub fn follow(_window: WindowHandle<Root>, _cx: &mut App) {}
