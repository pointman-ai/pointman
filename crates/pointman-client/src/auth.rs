//! The client's sign-in (VEL-87): the token it sends, and where it gets one again when core refuses it. Core answers a
//! call with a token it doesn't know with 401, and refuses the stream's handshake (it closes 4401 before accepting,
//! which reaches a client as HTTP 403). Either way the client asks its [`Refresh`] once (the app's reads the Keychain
//! again: a pairing since, or another copy of Next that kept a new token) and, given a token other than the refused
//! one, goes on with it: the call is sent again once, the stream reconnects. Given none, it's signed out
//! ([`crate::Client::signed_out`]) until it's handed a token ([`crate::Client::set_token`]) or a later refresh finds
//! one, and its stream waits for that rather than ending, so nothing needs a relaunch.

use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::watch;

/// Where a client gets its token again after core refused the one it has: the app reads its Keychain item again. None:
/// there's none, or it's the same.
pub type Refresh = Arc<dyn Fn() -> Option<String> + Send + Sync>;

struct State {
    token: String,
    /// the token core refused that the refresh couldn't better: signed out while it's the one held
    refused: Option<String>,
}

pub(crate) struct Auth {
    state: Mutex<State>,
    refresh: Mutex<Option<Refresh>>,
    /// one refresh at a time: calls refused together read the Keychain once
    refreshing: Mutex<()>,
    /// counts the tokens it has held, so a stream waiting for one hears of it
    changed: watch::Sender<u64>,
}

impl Auth {
    pub(crate) fn new(token: &str) -> Auth {
        Auth {
            state: Mutex::new(State { token: token.to_string(), refused: None }),
            refresh: Mutex::new(None),
            refreshing: Mutex::new(()),
            changed: watch::channel(0).0,
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The token to send now.
    pub(crate) fn token(&self) -> String {
        self.state().token.clone()
    }

    /// A refresh set after core refused the token (the client's first calls and its stream start before an app sets
    /// one) is asked at the next refusal: the refused token is forgotten, and a stream waiting, signed out, tries once
    /// more. Taken in turn with a refusal being answered, so one answered without it can't sign it out after.
    pub(crate) fn set_refresh(&self, refresh: Refresh) {
        let _one = self.refreshing.lock().unwrap_or_else(PoisonError::into_inner);
        *self.refresh.lock().unwrap_or_else(PoisonError::into_inner) = Some(refresh);
        let was_out = {
            let mut st = self.state();
            let out = st.refused.as_ref() == Some(&st.token);
            st.refused = None;
            out
        };
        if was_out {
            self.changed.send_modify(|n| *n += 1);
        }
    }

    /// Holds `token` from now on, signed in again: what's waiting for one goes on with it.
    pub(crate) fn set(&self, token: &str) {
        let mut st = self.state();
        st.token = token.trim().to_string();
        st.refused = None;
        drop(st);
        self.changed.send_modify(|n| *n += 1);
    }

    /// Core refused `sent`: the token to go on with, or None, signed out. Another token held by now (a refresh for
    /// another call, [`Auth::set`]) is that one; else the refresh is asked once for `sent`, and not again while it's
    /// the token held.
    pub(crate) fn refused(&self, sent: &str) -> Option<String> {
        let _one = self.refreshing.lock().unwrap_or_else(PoisonError::into_inner);
        {
            let st = self.state();
            if st.token != sent {
                return Some(st.token.clone());
            }
            if st.refused.as_deref() == Some(sent) {
                return None;
            }
        }
        let refresh = self.refresh.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let fresh = refresh.and_then(|f| f()).map(|t| t.trim().to_string()).filter(|t| !t.is_empty() && t != sent);
        let mut st = self.state();
        match fresh {
            Some(t) => {
                st.token = t.clone();
                st.refused = None;
                drop(st);
                self.changed.send_modify(|n| *n += 1);
                Some(t)
            }
            None => {
                st.refused = Some(sent.to_string());
                None
            }
        }
    }

    /// The refresh asked now (the person signed in again): true when it gave a token other than the one held, which is
    /// held from now on.
    pub(crate) fn renew(&self) -> bool {
        let _one = self.refreshing.lock().unwrap_or_else(PoisonError::into_inner);
        let refresh = self.refresh.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let held = self.token();
        match refresh.and_then(|f| f()).map(|t| t.trim().to_string()).filter(|t| !t.is_empty() && *t != held) {
            Some(t) => {
                self.set(&t);
                true
            }
            None => false,
        }
    }

    /// Core refused the token held, and nothing has given a better one since.
    pub(crate) fn signed_out(&self) -> bool {
        let st = self.state();
        st.refused.as_ref() == Some(&st.token)
    }

    /// Hears each token held after now.
    pub(crate) fn subscribe(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    fn counting(answers: Vec<Option<&'static str>>) -> (Refresh, Arc<AtomicUsize>) {
        let asked = Arc::new(AtomicUsize::new(0));
        let a = asked.clone();
        let f: Refresh = Arc::new(move || {
            let n = a.fetch_add(1, Ordering::SeqCst);
            answers.get(n).copied().flatten().map(str::to_string)
        });
        (f, asked)
    }

    #[test]
    fn a_refused_token_is_refreshed_once_and_a_new_one_goes_on() {
        let auth = Auth::new("old");
        let (f, asked) = counting(vec![Some(" new\n")]);
        auth.set_refresh(f);
        let heard = auth.subscribe();
        assert_eq!(auth.refused("old").as_deref(), Some("new"), "trimmed, as the Keychain's item may end in a newline");
        assert_eq!(auth.token(), "new");
        assert!(!auth.signed_out());
        assert!(heard.has_changed().unwrap(), "a stream waiting for a token hears of it");
        // a call that was out with the old token when it changed goes on with the new one, asking nothing
        assert_eq!(auth.refused("old").as_deref(), Some("new"));
        assert_eq!(asked.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn with_no_better_token_it_is_signed_out_and_asks_no_more_until_given_one() {
        let auth = Auth::new("old");
        // the Keychain gives the same token back, then nothing
        let (f, asked) = counting(vec![Some("old"), None]);
        auth.set_refresh(f);
        assert_eq!(auth.refused("old"), None);
        assert!(auth.signed_out());
        // every call refused after it: no Keychain read each time
        for _ in 0..5 {
            assert_eq!(auth.refused("old"), None);
        }
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        // signed in again: it holds the new one and is signed in
        let heard = auth.subscribe();
        auth.set("fresh");
        assert!(!auth.signed_out());
        assert!(heard.has_changed().unwrap());
        assert_eq!(auth.token(), "fresh");
        // and when that's refused too, the refresh is asked again (once)
        assert_eq!(auth.refused("fresh"), None);
        assert_eq!(asked.load(Ordering::SeqCst), 2);
        assert!(auth.signed_out());
    }

    #[test]
    fn a_refresh_set_after_a_refusal_is_asked_at_the_next_one() {
        // the stream's first try turned away before the app set its refresh
        let auth = Auth::new("old");
        assert_eq!(auth.refused("old"), None);
        assert!(auth.signed_out());
        let heard = auth.subscribe();
        let (f, asked) = counting(vec![Some("new")]);
        auth.set_refresh(f);
        assert!(heard.has_changed().unwrap(), "a stream waiting, signed out, tries again");
        assert_eq!(auth.refused("old").as_deref(), Some("new"));
        assert_eq!(auth.token(), "new");
        assert!(!auth.signed_out());
        assert_eq!(asked.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn with_no_refresh_a_refusal_signs_it_out() {
        let auth = Auth::new("tok");
        assert!(!auth.signed_out());
        assert_eq!(auth.refused("tok"), None);
        assert!(auth.signed_out());
    }
}

#[cfg(test)]
mod poison {
    use crate::{Client, Writes};

    /// VEL-87: a thread that panics holding one of the client's locks doesn't take the client down with it; what
    /// they hold is set whole, so it's still sound.
    #[test]
    fn a_panic_holding_a_lock_leaves_the_client_working() {
        let client = Client::new("http://127.0.0.1:9", "tok").with_writes(Writes::Thread("thr_1".into()));
        let inner = client.inner.clone();
        let _ = std::thread::spawn(move || {
            let _w = inner.writes.lock().unwrap();
            let _ws = inner.workspace.lock().unwrap();
            let _st = inner.auth.state();
            panic!("a background panic with the locks held");
        })
        .join();
        assert!(client.inner.writes.is_poisoned());
        assert_eq!(client.writes(), Writes::Thread("thr_1".into()));
        let client = client.with_workspace("ws_1").with_writes(Writes::None);
        assert_eq!(client.writes(), Writes::None);
        assert_eq!(client.inner.auth.token(), "tok");
        assert!(!client.signed_out());
        let (_events, up) = client.stream(None);
        assert!(!up.send(&serde_json::json!({"term": {}})), "read-only: withheld, not a panic");
    }
}
