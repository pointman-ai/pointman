//! What the keyboard hints bar says for a place (MB-1254): each screen names its own keys from what's selected in it, so
//! the bar never guesses. Most used first; keys.toml's by the keys they have now, the screen's own as it takes them.

use crate::{Keys, Stroke};

/// One hint: its keycaps, what they do, and the keys a click on it presses (as gpui spells them; none: only said).
#[derive(Clone, Debug, PartialEq)]
pub struct Hint {
    pub caps: Vec<String>,
    pub what: String,
    pub press: Vec<String>,
}

/// A key as its cap says it: `?` rather than ⇧/, and esc in letters.
fn cap(symbol: &str) -> String {
    if symbol == "⇧/" { "?".into() } else { symbol.replace('⎋', "esc") }
}

/// A place's name and its hints.
pub struct Hints<'k> {
    keys: &'k Keys,
    pub place: String,
    pub here: Vec<Hint>,
}

impl<'k> Hints<'k> {
    pub fn new(place: impl Into<String>, keys: &'k Keys) -> Hints<'k> {
        Hints { keys, place: place.into(), here: vec![] }
    }

    /// keys.toml's actions, by the first key each has now; left out when none has one. A click presses the first.
    pub fn act(mut self, ids: &[&str], what: &str) -> Self {
        let first: Vec<_> = ids.iter().filter_map(|id| self.keys.keys(id).into_iter().next()).collect();
        if let Some(t) = first.first() {
            let press = t.steps.iter().map(Stroke::gpui).collect();
            self.here.push(Hint { caps: first.iter().map(|t| cap(&t.symbol())).collect(), what: what.into(), press });
        }
        self
    }

    /// Keys that aren't keys.toml's, spelled as it would ("enter", "cmd+delete"). A click presses the first.
    pub fn key(mut self, keys: &[&str], what: &str) -> Self {
        let strokes: Vec<Stroke> = keys.iter().filter_map(|k| Stroke::parse(k)).collect();
        debug_assert_eq!(strokes.len(), keys.len(), "{keys:?}");
        if let Some(s) = strokes.first() {
            self.here.push(Hint { caps: strokes.iter().map(|s| cap(&s.symbol())).collect(), what: what.into(), press: vec![s.gpui()] });
        }
        self
    }

    /// As `act`, for what acts at once and can't be taken back by the same key (deletes, approves, answers, clears, ends):
    /// said, never pressed by a click, as the bar moves under the pointer when what's selected does.
    pub fn act_said(self, ids: &[&str], what: &str) -> Self {
        let n = self.here.len();
        self.act(ids, what).said_from(n)
    }

    /// As `key`, only said: see `act_said`.
    pub fn key_said(self, keys: &[&str], what: &str) -> Self {
        let n = self.here.len();
        self.key(keys, what).said_from(n)
    }

    fn said_from(mut self, n: usize) -> Self {
        self.here[n..].iter_mut().for_each(|h| h.press.clear());
        self
    }

    /// A character that's typed, as gpui spells it: `@`.
    pub fn typed(mut self, c: &str, what: &str) -> Self {
        self.here.push(Hint { caps: vec![c.into()], what: what.into(), press: vec![c.into()] });
        self
    }

    /// A key only said, as 1–9 for a row's number: there's no one key to press.
    pub fn say(mut self, caps: &str, what: &str) -> Self {
        self.here.push(Hint { caps: vec![caps.into()], what: what.into(), press: vec![] });
        self
    }

    pub fn when(self, on: bool, more: impl FnOnce(Self) -> Self) -> Self {
        if on { more(self) } else { self }
    }

    /// A question or a picker's three.
    pub fn picker(self, choose: &str) -> Self {
        self.key(&["down", "up"], "Move").key(&["enter"], choose).key(&["escape"], "Close")
    }

    /// The hints a screen already words for its own foot ("Return", "turn on or off").
    pub fn worded(self, words: &[(&str, &str)]) -> Self {
        words.iter().fold(self, |h, (k, what)| {
            let mut c = what.chars();
            let what = c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default();
            match *k {
                "Return" => h.key(&["enter"], &what),
                "Esc" => h.key(&["escape"], &what),
                "Space" => h.key(&["space"], &what),
                "Tab" => h.key(&["tab"], &what),
                "↑↓" => h.key(&["down", "up"], &what),
                "←→" => h.key(&["right", "left"], &what),
                "→" => h.key(&["right"], &what),
                "⌃Tab" => h.key(&["ctrl+tab"], &what),
                "⌘↩" => h.key(&["cmd+enter"], &what),
                k => h.say(k, &what),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_as_their_caps_say_them_and_as_a_click_presses_them() {
        let k = Keys::builtin();
        let h = Hints::new("Pinned", &k).act(&["pinned.next", "pinned.previous"], "Move").key(&["cmd+delete"], "Delete").key(&["escape"], "Close").say("1–9", "Pick");
        let got: Vec<_> = h.here.iter().map(|h| (h.caps.join(" "), h.press.join(" "))).collect();
        assert_eq!(got, [("J K".into(), "j".into()), ("⌘⌫".into(), "cmd-backspace".into()), ("esc".into(), "escape".into()), ("1–9".into(), String::new())]);
        let d = Hints::new("", &k).key(&["enter"], "Open").key_said(&["cmd+delete"], "Delete").act_said(&["list.deny"], "Deny").act_said(&["no.such"], "None");
        let got: Vec<_> = d.here.iter().map(|h| (h.caps.join(" "), h.press.len())).collect();
        assert_eq!(got, [("↩".into(), 1), ("⌘⌫".into(), 0), ("⌫".into(), 0)], "said with their keys, and a click does nothing");
        let w = Hints::new("", &k).worded(&[("Return", "turn on or off"), ("1–4", "mode")]);
        assert_eq!((w.here[0].what.as_str(), w.here[0].press.clone(), w.here[1].press.len()), ("Turn on or off", vec!["enter".to_string()], 0));
    }
}
