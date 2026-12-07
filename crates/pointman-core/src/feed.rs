//! What Postgres NOTIFYs at commit (pg.py's triggers), for whatever in this core waits on it: one LISTEN connection
//! of its own, outside the pool, as Python's change feed has (pg.py `feed`, app.py `Changes`). A burst of commits
//! wakes once, when it's over, so a waiter sees a post whole. Each channel's clock moves on every burst it's in, and
//! a channel whose payloads are workspace ids (mb_events) has a clock per workspace too.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::Instant;

const QUIET: Duration = Duration::from_millis(20); // pg.py QUIET: a burst ends after this long without a commit
const BURST_MAX: Duration = Duration::from_millis(100); // pg.py BURST_MAX: ... or after this long at most
const AGAIN: Duration = Duration::from_secs(1); // between tries to reconnect

/// A channel the feed LISTENs to.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Channel {
    /// mb_events: an event was written, its workspace the payload
    Events,
    /// mb_vault: a vault item, version, grant or seal changed, its workspace the payload
    Vault,
    /// mb_notes: a note on a file changed, its workspace the payload (0 for a file whose workspace is gone)
    Notes,
    /// mb_syncs: the syncs changed
    Syncs,
}

impl Channel {
    const ALL: [Channel; 4] = [Channel::Events, Channel::Vault, Channel::Notes, Channel::Syncs];

    fn name(self) -> &'static str {
        match self {
            Channel::Events => "mb_events",
            Channel::Vault => "mb_vault",
            Channel::Notes => "mb_notes",
            Channel::Syncs => "mb_syncs",
        }
    }
}

pub struct Feed {
    any: HashMap<Channel, watch::Sender<u64>>,
    within: Mutex<HashMap<(Channel, i64), watch::Sender<u64>>>,
    up: AtomicBool,
    closing: AtomicBool,
}

impl Feed {
    /// LISTENs on `url` (MB_DATABASE_LISTEN_URL, else the database's own: PgBouncer can't LISTEN), from now on.
    pub fn start(url: String) -> Arc<Feed> {
        let feed = Arc::new(Feed {
            any: Channel::ALL.iter().map(|c| (*c, watch::channel(0).0)).collect(),
            within: Mutex::default(),
            up: AtomicBool::new(false),
            closing: AtomicBool::new(false),
        });
        tokio::spawn(listen(feed.clone(), url));
        feed
    }

    /// Moves whenever `ch` is notified, in any workspace.
    pub fn watch(&self, ch: Channel) -> watch::Receiver<u64> {
        self.any[&ch].subscribe()
    }

    /// Moves whenever `ch` is notified for `workspace_id`.
    pub fn watch_in(&self, ch: Channel, workspace_id: i64) -> watch::Receiver<u64> {
        let mut within = self.within.lock().unwrap_or_else(|e| e.into_inner());
        within.entry((ch, workspace_id)).or_insert_with(|| watch::channel(0).0).subscribe()
    }

    /// False while the LISTEN reconnects: what's committed meanwhile wakes nobody, so waiters read again on their own.
    pub fn up(&self) -> bool {
        self.up.load(Ordering::SeqCst)
    }

    pub fn closing(&self) -> bool {
        self.closing.load(Ordering::SeqCst)
    }

    /// Shutting down: every waiter wakes (Python's `changes.close`), and answers with what it has.
    pub fn close(&self) {
        self.closing.store(true, Ordering::SeqCst);
        self.moved(None);
    }

    /// Each clock that moved: those of the notified channels and workspaces, or every one (`None`: after a reconnect,
    /// or at shutdown). Clocks nobody watches any more go.
    fn moved(&self, got: Option<&HashMap<Channel, HashSet<String>>>) {
        for (ch, tx) in &self.any {
            if got.is_none_or(|g| g.contains_key(ch)) {
                tx.send_modify(|v| *v += 1);
            }
        }
        let mut within = self.within.lock().unwrap_or_else(|e| e.into_inner());
        within.retain(|_, tx| tx.receiver_count() > 0);
        for ((ch, ws), tx) in within.iter() {
            if got.is_none_or(|g| g.get(ch).is_some_and(|p| p.contains(&ws.to_string()))) {
                tx.send_modify(|v| *v += 1);
            }
        }
    }
}

async fn listen(feed: Arc<Feed>, url: String) {
    loop {
        match tokio_postgres::connect(&url, tokio_postgres::NoTls).await {
            Ok((client, mut conn)) => {
                let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(String, String)>();
                let driver = tokio::spawn(async move {
                    while let Some(Ok(m)) = std::future::poll_fn(|cx| conn.poll_message(cx)).await {
                        if let tokio_postgres::AsyncMessage::Notification(n) = m {
                            let _ = tx.send((n.channel().to_string(), n.payload().to_string()));
                        }
                    }
                });
                let listens: Vec<String> = Channel::ALL.iter().map(|c| format!("LISTEN {};", c.name())).collect();
                match client.batch_execute(&listens.concat()).await {
                    Ok(()) => {
                        feed.up.store(true, Ordering::SeqCst);
                        feed.moved(None); // what was committed while it was down: everyone looks again
                        while let Some(first) = rx.recv().await {
                            let (mut burst, end) = (vec![first], Instant::now() + BURST_MAX);
                            while let Ok(Some(n)) =
                                tokio::time::timeout(QUIET.min(end - Instant::now()), rx.recv()).await
                            {
                                burst.push(n);
                            }
                            let mut got: HashMap<Channel, HashSet<String>> = HashMap::new();
                            for (name, payload) in burst {
                                if let Some(ch) = Channel::ALL.iter().find(|c| c.name() == name) {
                                    // (no workspace, a note whose file's is gone: 0, as Python's feed counts it)
                                    let payload = if payload.is_empty() { "0".into() } else { payload };
                                    got.entry(*ch).or_default().insert(payload);
                                }
                            }
                            feed.moved(Some(&got));
                        }
                        eprintln!("feed: the LISTEN connection closed; again in 1 s");
                    }
                    Err(e) => eprintln!("feed: LISTEN failed ({e}); again in 1 s"),
                }
                feed.up.store(false, Ordering::SeqCst);
                driver.abort();
            }
            Err(e) => eprintln!("feed: couldn't connect to LISTEN ({e}); again in 1 s"),
        }
        tokio::time::sleep(AGAIN).await;
    }
}
