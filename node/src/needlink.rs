//! Where session statuses (status.rs) and terminals' program statuses (osc7501.rs) become "Needs you" records
//! (boardsmith's needs spec, #board-eng [7940], A and B): the node's record registry takes `set(key, need)` and
//! `clear(prefix)`; this is the one place that talks to it, so the rest only says what each reporter needs now.
//!
//! - [`NeedSink`] is the registry as these modules see it. [`NeedSet`] keeps what one reporter raised under its
//!   prefix and turns "what's needed now" into the sets and clears that make it so (a clear takes every record
//!   under its key, so records still needed under a cleared one are set again).
//! - The registry is needs.rs's `Needs`, which sends core the node's whole set.

use std::collections::BTreeMap;

/// A record as a reporter raises it: needs.rs's `Need` (core's `NeedIn`), less what these never say (`for`,
/// a post or thread, actions).
#[derive(Debug, Clone, PartialEq)]
pub struct NeedRecord {
    /// The reporter's stable id under the machine: segments of `[A-Za-z0-9_.+-]{1,32}` joined by `/`, at most
    /// [`MAX_KEY`] bytes and [`MAX_KEY_DEPTH`] deep, so a program's own OSC 7501 id (128 bytes, 8 deep) fits
    /// under its terminal's `terminals/<term>/id/`.
    pub key: String,
    /// `blocked`, `error` or `done`.
    pub state: &'static str,
    /// With `blocked`: `permission`, `question` or `auth`. With `error` or `done`: a word, or none.
    pub kind: Option<String>,
    /// The program: `claude-code`, or what a terminal's program called itself.
    pub app: Option<String>,
    /// At most 192 characters, no control characters.
    pub title: String,
    /// At most 2048 characters, no control characters, plain text.
    pub msg: Option<String>,
}

/// The node's record registry, as reporters see it.
pub trait NeedSink: Send + Sync {
    fn set(&self, need: NeedRecord);
    /// Removes the record at `prefix` and every one under it.
    fn clear(&self, prefix: &str);
    /// The shells a node before this one left are carried on, with what their programs said: the registry's
    /// first set can go (terminals.rs's adopt says so, once, whatever it found).
    fn adopted(&self) {}
}

/// A key's bounds: core's for a record's whole id (256 bytes, 12 deep), less the machine's segment in front.
pub const MAX_KEY: usize = 256 - 33;
pub const MAX_KEY_DEPTH: usize = 11;

/// A key the registry takes (`.` and `..` aren't: they'd be lost from a record's URL).
pub fn valid_key(key: &str) -> bool {
    let segments: Vec<&str> = key.split('/').collect();
    key.len() <= MAX_KEY
        && segments.len() <= MAX_KEY_DEPTH
        && segments.iter().all(|s| {
            !s.is_empty()
                && s.len() <= 32
                && *s != "."
                && *s != ".."
                && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'+' | b'-'))
        })
}

/// Text as the registry takes it: one line, no control characters, at most `max` bytes of UTF-8 (core counts
/// bytes, as OSC 7501 does: a title of 192 characters in another script is far more), cut at a character with
/// "…" when it's longer.
pub fn clean(s: &str, max: usize) -> String {
    let line = crate::hooks::one_line(s, usize::MAX);
    if line.len() <= max {
        return line;
    }
    let mut end = max.saturating_sub('…'.len_utf8());
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &line[..end])
}

/// What one reporter raised, by key.
#[derive(Debug, Default)]
pub struct NeedSet {
    raised: BTreeMap<String, NeedRecord>,
}

impl NeedSet {
    #[cfg(test)]
    pub fn raised(&self) -> &BTreeMap<String, NeedRecord> {
        &self.raised
    }

    /// Makes the registry hold `now` in place of what this set raised before: what's gone is cleared, what's
    /// new or changed is set, and so is anything still needed under a key that was cleared.
    pub fn sync(&mut self, sink: &dyn NeedSink, now: Vec<NeedRecord>) {
        let now: BTreeMap<String, NeedRecord> =
            now.into_iter().filter(|n| valid_key(&n.key)).map(|n| (n.key.clone(), n)).collect();
        let gone: Vec<String> = self.raised.keys().filter(|k| !now.contains_key(*k)).cloned().collect();
        for k in &gone {
            sink.clear(k);
        }
        for (k, n) in &now {
            let under_gone = gone.iter().any(|g| k.starts_with(&format!("{g}/")));
            if under_gone || self.raised.get(k) != Some(n) {
                sink.set(n.clone());
            }
        }
        self.raised = now;
    }

    /// Everything this set raised, cleared.
    pub fn clear_all(&mut self, sink: &dyn NeedSink) {
        self.sync(sink, Vec::new());
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::sync::Mutex;

    /// A registry that writes down what it's told.
    #[derive(Default)]
    pub struct Recorder {
        pub calls: Mutex<Vec<String>>,
        pub held: Mutex<BTreeMap<String, NeedRecord>>,
    }

    impl NeedSink for Recorder {
        fn set(&self, need: NeedRecord) {
            self.calls.lock().unwrap().push(format!("set {}", need.key));
            self.held.lock().unwrap().insert(need.key.clone(), need);
        }
        fn clear(&self, prefix: &str) {
            self.calls.lock().unwrap().push(format!("clear {prefix}"));
            let under = format!("{prefix}/");
            self.held.lock().unwrap().retain(|k, _| k != prefix && !k.starts_with(&under));
        }
    }

    impl Recorder {
        pub fn take(&self) -> Vec<String> {
            std::mem::take(&mut *self.calls.lock().unwrap())
        }
        pub fn keys(&self) -> Vec<String> {
            self.held.lock().unwrap().keys().cloned().collect()
        }
    }

    fn need(key: &str, title: &str) -> NeedRecord {
        NeedRecord { key: key.into(), state: "blocked", kind: None, app: None, title: title.into(), msg: None }
    }

    #[test]
    fn text_is_cut_to_bytes_at_a_character() {
        for (s, max) in
            [("é".repeat(150), 192), ("日本語".repeat(100), 192), ("🦀".repeat(600), 2048), ("a".repeat(500), 192)]
        {
            let c = clean(&s, max);
            assert!(c.len() <= max && c.ends_with('…'), "{} bytes", c.len());
            assert!(c.len() > max - 8, "it keeps what fits: {} of {max}", c.len());
        }
        assert_eq!(clean("two\nlines\tand\u{85}more", 192), "two lines and more");
        assert_eq!(clean("short", 192), "short");
    }

    #[test]
    fn keys() {
        assert!(valid_key("sessions/loupe/permission") && valid_key("terminals/term_5/id/a/b"));
        assert!(!valid_key("") && !valid_key("a//b") && !valid_key("a b") && !valid_key(&"a/".repeat(9)));
        assert!(!valid_key(&"x".repeat(33)) && valid_key(&"x".repeat(32)));
        assert!(!valid_key("terminals/term_5/id/../x") && !valid_key("terminals/term_5/id/./x"));
        // the longest and deepest id a program may give (OSC 7501: 128 bytes, 8 deep) fits under its terminal
        let deepest = ["a"; 8].join("/");
        let longest = [&"b".repeat(32)[..], &"c".repeat(32), &"d".repeat(32), &"e".repeat(29)].join("/");
        assert_eq!(longest.len(), 128);
        for id in [deepest, longest] {
            assert!(valid_key(&format!("terminals/term_{}/id/{id}", "9".repeat(18))), "{id}");
        }
        assert!(!valid_key(&format!("terminals/term_5/id/{}", ["a"; 9].join("/"))));
    }

    #[test]
    fn a_set_raises_what_changed_and_clears_what_went() {
        let r = Recorder::default();
        let mut s = NeedSet::default();
        s.sync(&r, vec![need("t/a", "A"), need("t/a/b", "B")]);
        assert_eq!(r.take(), vec!["set t/a", "set t/a/b"]);
        // nothing changed: nothing said
        s.sync(&r, vec![need("t/a", "A"), need("t/a/b", "B")]);
        assert!(r.take().is_empty());
        // t/a goes: clearing it takes t/a/b too, so t/a/b is set again
        s.sync(&r, vec![need("t/a/b", "B")]);
        assert_eq!(r.take(), vec!["clear t/a", "set t/a/b"]);
        assert_eq!(r.keys(), vec!["t/a/b"]);
        // changed: set
        s.sync(&r, vec![need("t/a/b", "B2")]);
        assert_eq!(r.take(), vec!["set t/a/b"]);
        // a key the registry wouldn't take is left out
        s.sync(&r, vec![need("t/a/b", "B2"), need("bad key", "x")]);
        assert!(r.take().is_empty());
        s.clear_all(&r);
        assert_eq!(r.take(), vec!["clear t/a/b"]);
        assert!(r.keys().is_empty());
    }
}
