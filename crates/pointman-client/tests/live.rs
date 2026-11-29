//! One read-only check against a live board, with TEST_RUNNER_MB_SERVER and TEST_RUNNER_MB_TOKEN; skipped (it passes,
//! saying so) when they aren't set.

use futures::StreamExt;
use pointman_client::{pb, Client};
use serde_json::Value;

fn live() -> Option<Client> {
    let (server, token) = (std::env::var("TEST_RUNNER_MB_SERVER").ok()?, std::env::var("TEST_RUNNER_MB_TOKEN").ok()?);
    (!server.is_empty() && !token.is_empty()).then(|| Client::new(&server, &token))
}

#[test]
fn reads_me_and_threads_and_the_events_start() {
    let Some(client) = live() else {
        eprintln!("skipped: TEST_RUNNER_MB_SERVER / TEST_RUNNER_MB_TOKEN aren't set");
        return;
    };
    futures::executor::block_on(async {
        // typed, and as plain JSON
        let me: pb::GetMeResponse = client.call("GetMe", &pb::GetMeRequest::default()).await.unwrap();
        assert!(!me.me.id.is_empty(), "{me:?}");
        let channels: Value = client.call("ListChannels", &serde_json::json!({"page": {"limit": 3}})).await.unwrap();
        assert!(channels["channels"].is_array(), "{channels}");
        // the stream connects and hello is welcomed: nothing may come, but an error would
        let mut events = Box::pin(client.events(None));
        let waited = futures::future::select(events.next(), Box::pin(futures_timer_free_sleep())).await;
        if let futures::future::Either::Left((Some(item), _)) = waited {
            assert!(item.is_ok(), "{item:?}");
        }
    });
}

/// A sleep that needs no executor of its own: a thread and a channel.
async fn futures_timer_free_sleep() {
    let (tx, rx) = futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(4));
        let _ = tx.send(());
    });
    let _ = rx.await;
}
