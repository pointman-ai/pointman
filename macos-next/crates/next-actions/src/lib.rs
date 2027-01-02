//! Every action in keys/keys.toml and its keys: the same file the SwiftUI app and the docs read, built in, with the
//! user's own keys over the defaults (settings.rs). Chords and sequences work as the Swift key monitor does them
//! (ios/MessageBoard/Support/Keys.swift): a key is modifiers+key ("opt+cmd+up"), a sequence joins keys with ">"
//! ("ctrl+w>h"), the next key comes within a second, a key does one thing.

pub mod hints;

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

pub const KEYS_TOML: &str = include_str!("../../../../keys/keys.toml");

/// how long a sequence waits for its next press
pub const WAIT: Duration = Duration::from_secs(1);

/// where a place's actions apply, keyed by the id's first part
pub const PLACES: [&str; 14] = [
    "sidebar", "list", "needs", "post", "files", "extensions", "trace", "workflows", "graph", "instructions", "voice",
    "pinned", "call", "form",
];

pub const CTRL: u8 = 1;
pub const OPT: u8 = 2;
pub const SHIFT: u8 = 4;
pub const CMD: u8 = 8;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Stroke {
    pub mods: u8,
    /// a lowercase letter, a digit, one of ` - = [ ] \ ; ' , . / or a name (up, enter, f1…)
    pub key: String,
}

const NAMES: [&str; 13] =
    ["up", "down", "left", "right", "enter", "escape", "tab", "space", "delete", "home", "end", "pageup", "pagedown"];

fn is_key(k: &str) -> bool {
    if NAMES.contains(&k) {
        return true;
    }
    if let Some(n) = k.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()) {
        return (1..=12).contains(&n);
    }
    let mut cs = k.chars();
    match (cs.next(), cs.next()) {
        (Some(c), None) => c.is_lowercase() || c.is_ascii_digit() || "`-=[]\\;',./".contains(c),
        _ => false,
    }
}

impl Stroke {
    pub fn new(mods: u8, key: &str) -> Option<Stroke> {
        is_key(key).then(|| Stroke { mods, key: key.to_string() })
    }

    /// "opt+cmd+up": the modifiers (any order, each once), then the key, in any case.
    pub fn parse(text: &str) -> Option<Stroke> {
        let lower = text.to_lowercase();
        let mut parts: Vec<&str> = lower.split('+').collect();
        // "cmd++" is cmd and "+"? not a key in this format; a trailing empty part is a bad key
        let key = parts.pop()?;
        let mut mods = 0;
        for p in parts {
            let m = match p {
                "ctrl" => CTRL,
                "opt" => OPT,
                "shift" => SHIFT,
                "cmd" => CMD,
                _ => return None,
            };
            if mods & m != 0 {
                return None;
            }
            mods |= m;
        }
        Stroke::new(mods, key)
    }

    pub fn is_command(&self) -> bool {
        self.mods & (CTRL | OPT | CMD) != 0
    }

    pub fn is_function(&self) -> bool {
        self.key.strip_prefix('f').is_some_and(|n| n.parse::<u8>().is_ok())
    }

    /// as saved: "opt+cmd+up"
    pub fn text(&self) -> String {
        let mut s = String::new();
        for (m, n) in [(CTRL, "ctrl"), (OPT, "opt"), (SHIFT, "shift"), (CMD, "cmd")] {
            if self.mods & m != 0 {
                s += n;
                s.push('+');
            }
        }
        s + &self.key
    }

    /// as shown: "⌥⌘↑"
    pub fn symbol(&self) -> String {
        let mut s = String::new();
        for (m, n) in [(CTRL, "⌃"), (OPT, "⌥"), (SHIFT, "⇧"), (CMD, "⌘")] {
            if self.mods & m != 0 {
                s += n;
            }
        }
        s += match self.key.as_str() {
            "up" => "↑",
            "down" => "↓",
            "left" => "←",
            "right" => "→",
            "enter" => "↩",
            "escape" => "⎋",
            "tab" => "⇥",
            "space" => "Space",
            "delete" => "⌫",
            "home" => "↖",
            "end" => "↘",
            "pageup" => "⇞",
            "pagedown" => "⇟",
            k => return s + &k.to_uppercase(),
        };
        s
    }

    /// From what GPUI says was pressed. None for a key that isn't one keys.toml can name.
    pub fn from_gpui(k: &gpui::Keystroke) -> Option<Stroke> {
        let mut mods = 0;
        if k.modifiers.control {
            mods |= CTRL;
        }
        if k.modifiers.alt {
            mods |= OPT;
        }
        if k.modifiers.shift {
            mods |= SHIFT;
        }
        if k.modifiers.platform {
            mods |= CMD;
        }
        let key = match k.key.as_str() {
            "backspace" => "delete",
            "pgup" => "pageup",
            "pgdn" => "pagedown",
            other => other,
        };
        Stroke::new(mods, &key.to_lowercase())
    }

    /// GPUI's spelling of it ("alt-cmd-up"), for the menus' key equivalents.
    pub fn gpui(&self) -> String {
        let mut s = String::new();
        for (m, n) in [(CTRL, "ctrl"), (OPT, "alt"), (SHIFT, "shift"), (CMD, "cmd")] {
            if self.mods & m != 0 {
                s += n;
                s.push('-');
            }
        }
        s + if self.key == "delete" { "backspace" } else { &self.key }
    }
}

/// A key as an action has it: one press, or two or three one after the other ("ctrl+w>h").
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Trigger {
    pub steps: Vec<Stroke>,
}

impl Trigger {
    pub const LONGEST: usize = 3;

    pub fn parse(text: &str) -> Option<Trigger> {
        let steps: Option<Vec<Stroke>> = text.split('>').map(Stroke::parse).collect();
        let steps = steps?;
        (1..=Self::LONGEST).contains(&steps.len()).then_some(Trigger { steps })
    }

    pub fn first(&self) -> &Stroke {
        &self.steps[0]
    }

    pub fn single(&self) -> Option<&Stroke> {
        (self.steps.len() == 1).then(|| &self.steps[0])
    }

    pub fn text(&self) -> String {
        self.steps.iter().map(Stroke::text).collect::<Vec<_>>().join(">")
    }

    pub fn symbol(&self) -> String {
        self.steps.iter().map(Stroke::symbol).collect::<Vec<_>>().join(" ")
    }

    /// whether `steps` are where it starts, and it has more
    pub fn continues(&self, steps: &[Stroke]) -> bool {
        self.steps.len() > steps.len() && self.steps[..steps.len()] == *steps
    }
}

/// keys.toml's `[[action]]`.
#[derive(Clone, Debug)]
pub struct Action {
    pub id: String,
    pub name: String,
    pub defaults: Vec<Trigger>,
    pub doc: String,
    pub on: HashSet<String>,
    /// acts only with two or more panels open, so it may share a key with one that doesn't
    pub several: bool,
}

impl Action {
    /// A screen crate's action: its id (`group.name`), the name its menu item says, its default keys ("cmd+n").
    pub fn custom(id: &str, name: &str, keys: &[&str]) -> Action {
        Action {
            id: id.into(),
            name: name.into(),
            defaults: keys.iter().filter_map(|k| Trigger::parse(k)).collect(),
            doc: String::new(),
            on: ["mac".to_string()].into(),
            several: false,
        }
    }

    /// the id's first part: new, thread, view, go, focus, sidebar, list, post, …
    pub fn group(&self) -> &str {
        self.id.split('.').next().unwrap_or("")
    }

    /// the place whose view alone takes its keys; None for the window's
    pub fn place(&self) -> Option<&str> {
        PLACES.contains(&self.group()).then(|| self.group())
    }

    /// Whether it can have this key: a place's any; the window's only if it starts with ctrl, opt or cmd, or f1–f12.
    pub fn takes(&self, key: &Trigger) -> bool {
        self.place().is_some() || key.first().is_command() || key.first().is_function()
    }

    /// its setting in your settings
    pub fn setting(&self) -> String {
        format!("app.keys.{}", self.id)
    }
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Act(String),
    /// a key spent on a sequence: it waits for the next, or it's the Esc that dropped one
    Hold,
    /// nothing here: the key goes on
    Pass,
}

#[derive(Clone, Debug)]
pub struct Pending {
    pub scope: String,
    pub steps: Vec<Stroke>,
    pub at: Instant,
}

pub struct Keys {
    pub actions: Vec<Action>,
    by_id: HashMap<String, usize>,
    yours: HashMap<String, Vec<Trigger>>,
    pub pending: Option<Pending>,
    pub platform: String,
}

impl Keys {
    pub fn builtin() -> Keys {
        let (actions, problems) = Keys::load(KEYS_TOML);
        debug_assert!(problems.is_empty(), "{problems:?}");
        Keys::new(actions)
    }

    pub fn new(actions: Vec<Action>) -> Keys {
        let by_id = actions.iter().enumerate().map(|(i, a)| (a.id.clone(), i)).collect();
        Keys { actions, by_id, yours: HashMap::new(), pending: None, platform: "mac".into() }
    }

    /// keys.toml's actions, and what's wrong with it
    pub fn load(text: &str) -> (Vec<Action>, Vec<String>) {
        let mut problems = vec![];
        let root: toml::Value = match toml::from_str(text) {
            Ok(v) => v,
            Err(e) => return (vec![], vec![e.to_string()]),
        };
        if root.get("format").and_then(|f| f.as_integer()).is_some_and(|f| f != 1) {
            problems.push("format: this app reads format 1".into());
        }
        let Some(list) = root.get("action").and_then(|a| a.as_array()) else {
            return (vec![], vec!["no [[action]]".into()]);
        };
        let mut out = vec![];
        for t in list {
            let s = |k: &str| t.get(k).and_then(|v| v.as_str()).map(str::to_string);
            let (Some(id), Some(name)) = (s("id"), s("name")) else {
                problems.push("an action without id and name".into());
                continue;
            };
            let defaults: Vec<Trigger> = t
                .get("keys")
                .and_then(|k| k.as_array())
                .map(|a| a.iter().filter_map(|k| k.as_str()).filter_map(Trigger::parse).collect())
                .unwrap_or_default();
            let on = t
                .get("on")
                .and_then(|a| a.as_array())
                .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            let several = t.get("several").and_then(|v| v.as_bool()).unwrap_or(false);
            out.push(Action { id, name, defaults, doc: s("doc").unwrap_or_default(), on, several });
        }
        (out, problems)
    }

    /// A screen crate's own actions (its menu items and keys): added after keys.toml's, under the same rules. An id
    /// already there is left as it is. Returns the ids added.
    pub fn register(&mut self, actions: Vec<Action>) -> Vec<String> {
        let mut added = vec![];
        for a in actions {
            if self.by_id.contains_key(&a.id) {
                continue;
            }
            added.push(a.id.clone());
            self.by_id.insert(a.id.clone(), self.actions.len());
            self.actions.push(a);
        }
        added
    }

    pub fn action(&self, id: &str) -> Option<&Action> {
        self.by_id.get(id).map(|i| &self.actions[*i])
    }

    pub fn actions_here(&self) -> impl Iterator<Item = &Action> {
        self.actions.iter().filter(|a| a.on.contains(&self.platform))
    }

    /// An action's keys in force: yours, else its defaults.
    pub fn keys(&self, id: &str) -> Vec<Trigger> {
        self.yours.get(id).cloned().or_else(|| self.action(id).map(|a| a.defaults.clone())).unwrap_or_default()
    }

    /// The key a menu item shows: the action's first that's one press (a menu can't take a sequence). None for a
    /// place's action, and for a `several` one whose key one that isn't has.
    pub fn menu_key(&self, id: &str) -> Option<Stroke> {
        let a = self.action(id)?;
        if a.place().is_some() {
            return None;
        }
        let first = self.keys(id).into_iter().find_map(|t| t.single().cloned())?;
        if a.several
            && self.actions_here().any(|o| {
                !o.several && o.place().is_none() && self.keys(&o.id).iter().any(|t| t.single() == Some(&first))
            })
        {
            return None;
        }
        Some(first)
    }

    pub fn label(&self, id: &str) -> String {
        self.keys(id).iter().map(Trigger::symbol).collect::<Vec<_>>().join(" or ")
    }

    /// Takes yours from your settings: `app.keys.<id>` is a list of keys, which is the action's keys (one that isn't
    /// a key, or one it can't have, is left out). Anything else is its defaults. Returns whether they changed.
    pub fn adopt(&mut self, values: &HashMap<String, Vec<String>>) -> bool {
        let mut got = HashMap::new();
        for a in &self.actions {
            if let Some(list) = values.get(&a.setting()).or_else(|| values.get(&a.id)) {
                let mut unique: Vec<Trigger> = vec![];
                for t in list.iter().filter_map(|k| Trigger::parse(k)) {
                    if a.takes(&t) && !unique.contains(&t) {
                        unique.push(t);
                    }
                }
                if unique != a.defaults {
                    got.insert(a.id.clone(), unique);
                }
            }
        }
        if got == self.yours {
            return false;
        }
        self.yours = got;
        self.pending = None;
        true
    }

    /// The window's action `trigger` does here: one of the `several` ones while `several` panels are open, else one
    /// that acts with any number.
    pub fn action_for(&self, trigger: &Trigger, several: bool) -> Option<&Action> {
        let here: Vec<&Action> =
            self.actions_here().filter(|a| a.place().is_none() && self.keys(&a.id).contains(trigger)).collect();
        (if several { here.iter().find(|a| a.several).copied() } else { None })
            .or_else(|| here.iter().find(|a| !a.several).copied())
    }

    /// Whether one of `scope`'s own actions starts with this press: a place's key with ⌃, ⌥ or ⌘ (⌥⇧P, the posts'
    /// post.pin_side), which the place takes before the window.
    pub fn place_starts(&self, scope: &str, stroke: &Stroke) -> bool {
        self.actions_here().filter(|a| a.place() == Some(scope)).any(|a| self.keys(&a.id).iter().any(|k| k.first() == stroke))
    }

    /// whether a sequence of `scope` is waiting for its next press now
    pub fn waiting(&self, scope: &str, now: Instant) -> bool {
        self.pending.as_ref().is_some_and(|p| p.scope == scope && now.duration_since(p.at) < WAIT)
    }

    /// Drops a waiting sequence (the app went to the back, or its second is up).
    pub fn drop_pending(&mut self) {
        self.pending = None;
    }

    /// One press toward the keys of `scope`'s actions ("window": the window's, else a place's): `several` panels
    /// open lets the several-panels ones act (and they come first); in a terminal only keys that start with ⌘ are the
    /// window's, and keys you set yourself. A press that goes on a waiting sequence of the same scope is its next.
    pub fn feed(&mut self, stroke: &Stroke, scope: &str, several: bool, terminal: bool, now: Instant) -> Outcome {
        let waiting = self
            .pending
            .as_ref()
            .filter(|p| p.scope == scope && now.duration_since(p.at) < WAIT)
            .cloned();
        let mut steps = waiting.as_ref().map(|p| p.steps.clone()).unwrap_or_default();
        steps.push(stroke.clone());
        let mut exact: Option<(String, bool)> = None;
        let mut more = false;
        for a in self.actions_here() {
            let applies = if scope == "window" { a.place().is_none() && (several || !a.several) } else { a.place() == Some(scope) };
            if !applies {
                continue;
            }
            for key in self.keys(&a.id) {
                if terminal && !(key.first().mods & CMD != 0 || !a.defaults.contains(&key)) {
                    continue;
                }
                if key.steps == steps && (exact.is_none() || (a.several && exact.as_ref().is_some_and(|e| !e.1))) {
                    exact = Some((a.id.clone(), a.several));
                }
                if key.continues(&steps) {
                    more = true;
                }
            }
        }
        if more {
            self.pending = Some(Pending { scope: scope.to_string(), steps, at: now });
            return Outcome::Hold;
        }
        if let Some((id, _)) = exact {
            self.pending = None;
            return Outcome::Act(id);
        }
        if waiting.is_some() {
            // a press that isn't the next of any drops the sequence: Esc only that, any other then does what it does
            // on its own (ctrl+w then a letter types the letter)
            self.pending = None;
            if stroke.key == "escape" && stroke.mods == 0 {
                return Outcome::Hold;
            }
            return self.feed(stroke, scope, several, terminal, now);
        }
        Outcome::Pass // another scope's waiting sequence stays
    }

    /// What's wrong with the keys these settings give every action, if two actions have one key or one's key starts
    /// another's ("g" and "g>g": the longer could never be pressed): but for one of the `several` ones and one that
    /// isn't, and for two places', which act at different times. Core's rule and wording.
    pub fn clash(&self, values: &HashMap<String, Vec<String>>) -> Option<String> {
        fn kind(a: &Action) -> String {
            if a.several { "several".into() } else { a.place().unwrap_or("anywhere").to_string() }
        }
        fn share(x: &str, y: &str) -> bool {
            (x != y && PLACES.contains(&x) && PLACES.contains(&y))
                || (x == "several" && y == "anywhere")
                || (x == "anywhere" && y == "several")
        }
        let mut seen: Vec<(Trigger, &Action)> = vec![];
        for a in &self.actions {
            let keys: Vec<Trigger> = match values.get(&a.setting()) {
                Some(l) => l.iter().filter_map(|k| Trigger::parse(k)).filter(|t| a.takes(t)).collect(),
                None => a.defaults.clone(),
            };
            for k in keys {
                if let Some((j, other)) = seen.iter().find(|(j, o)| {
                    o.id != a.id
                        && !share(&kind(a), &kind(o))
                        && (k.steps.starts_with(&j.steps) || j.steps.starts_with(&k.steps))
                }) {
                    return Some(if k == *j {
                        format!("{} would be the key of both {} and {}: a key does one thing", k.text(), other.id, a.id)
                    } else {
                        format!("{} for {} and {} for {} would overlap: one starts the other", j.text(), other.id, k.text(), a.id)
                    });
                }
                seen.push((k, a));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(t: &str) -> Stroke {
        Stroke::parse(t).unwrap()
    }

    fn feed(k: &mut Keys, t: &str, scope: &str, now: Instant) -> Outcome {
        k.feed(&s(t), scope, false, false, now)
    }

    #[test]
    fn every_action_loads_and_every_default_is_a_key() {
        let (actions, problems) = Keys::load(KEYS_TOML);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(actions.len(), KEYS_TOML.matches("[[action]]").count());
        assert!(actions.len() > 200);
        let raw: toml::Value = toml::from_str(KEYS_TOML).unwrap();
        for (a, r) in actions.iter().zip(raw["action"].as_array().unwrap()) {
            assert_eq!(a.defaults.len(), r["keys"].as_array().unwrap().len(), "{}: a default isn't a key", a.id);
        }
        let k = Keys::builtin();
        assert!(k.clash(&HashMap::new()).is_none(), "{:?}", k.clash(&HashMap::new()));
        // a credential form's keys are its own place's (MB-926): ⌥⌘A is the workflow editor's too
        assert!(k.actions.iter().any(|a| a.id.starts_with("form.")));
        assert!(k.actions.iter().filter(|a| a.id.starts_with("form.")).all(|a| a.place() == Some("form")));
    }

    #[test]
    fn parse_and_show() {
        assert_eq!(Stroke::parse("opt+cmd+up").unwrap().symbol(), "⌥⌘↑");
        assert_eq!(Stroke::parse("shift+/").unwrap().symbol(), "⇧/");
        assert_eq!(Trigger::parse("ctrl+w>h").unwrap().symbol(), "⌃W H");
        assert!(Trigger::parse("g>g>g>g").is_none());
        assert!(Stroke::parse("cmd+cmd+k").is_none());
        assert!(Stroke::parse("cmd+nope").is_none());
        assert_eq!(Stroke::parse("opt+cmd+up").unwrap().gpui(), "alt-cmd-up");
        assert_eq!(Stroke::parse("CMD+K").unwrap().text(), "cmd+k");
    }

    #[test]
    fn a_window_key_needs_a_modifier_but_a_places_does_not() {
        let k = Keys::builtin();
        assert!(k.action("go.inbox").unwrap().takes(&Trigger::parse("cmd+i").unwrap()));
        assert!(!k.action("go.inbox").unwrap().takes(&Trigger::parse("i").unwrap()));
        assert!(k.action("sidebar.next").unwrap().takes(&Trigger::parse("j").unwrap()));
    }

    #[test]
    fn single_press_and_sequence() {
        let mut k = Keys::builtin();
        let t = Instant::now();
        // g g is the sidebar's first row (a place's), j its next
        assert_eq!(feed(&mut k, "j", "sidebar", t), Outcome::Act("sidebar.next".into()));
        assert_eq!(feed(&mut k, "g", "sidebar", t), Outcome::Hold);
        assert!(k.waiting("sidebar", t));
        assert!(!k.waiting("window", t));
        assert_eq!(feed(&mut k, "g", "sidebar", t + Duration::from_millis(300)), Outcome::Act("sidebar.first".into()));
        assert!(k.pending.is_none());
    }

    #[test]
    fn a_sequence_waits_a_second() {
        let mut k = Keys::builtin();
        let t = Instant::now();
        assert_eq!(feed(&mut k, "g", "sidebar", t), Outcome::Hold);
        // too late: the g is dropped, and this g starts over
        assert_eq!(feed(&mut k, "g", "sidebar", t + Duration::from_millis(1200)), Outcome::Hold);
        assert_eq!(feed(&mut k, "g", "sidebar", t + Duration::from_millis(1300)), Outcome::Act("sidebar.first".into()));
    }

    #[test]
    fn a_stray_press_drops_the_sequence_and_acts_alone() {
        let mut k = Keys::builtin();
        let t = Instant::now();
        assert_eq!(feed(&mut k, "g", "sidebar", t), Outcome::Hold);
        assert_eq!(feed(&mut k, "j", "sidebar", t), Outcome::Act("sidebar.next".into()));
        assert_eq!(feed(&mut k, "g", "sidebar", t), Outcome::Hold);
        assert_eq!(feed(&mut k, "escape", "sidebar", t), Outcome::Hold, "Esc only drops it");
        assert!(k.pending.is_none());
    }

    #[test]
    fn ctrl_w_then_h_is_a_window_sequence() {
        let mut k = Keys::builtin();
        let t = Instant::now();
        assert_eq!(k.feed(&s("ctrl+w"), "window", false, false, t), Outcome::Hold);
        assert!(k.waiting("window", t));
        match k.feed(&s("h"), "window", false, false, t) {
            Outcome::Act(id) => assert!(id.starts_with("panels."), "{id}"),
            o => panic!("{o:?}"),
        }
    }

    #[test]
    fn a_terminal_keeps_keys_without_cmd_but_not_ones_you_set() {
        let mut k = Keys::builtin();
        let t = Instant::now();
        assert_eq!(k.feed(&s("ctrl+w"), "window", true, true, t), Outcome::Pass, "ctrl+w is the shell's in a terminal");
        let mut mine = HashMap::new();
        mine.insert("app.keys.panels.focus_left".to_string(), vec!["opt+h".to_string()]);
        assert!(k.adopt(&mine));
        assert_eq!(k.feed(&s("opt+h"), "window", true, true, t), Outcome::Act("panels.focus_left".into()));
    }

    #[test]
    fn your_keys_replace_the_defaults() {
        let mut k = Keys::builtin();
        assert_eq!(k.keys("go.inbox")[0].text(), k.action("go.inbox").unwrap().defaults[0].text());
        let mut mine = HashMap::new();
        mine.insert("app.keys.go.inbox".to_string(), vec!["opt+cmd+9".into(), "i".into(), "bad".into()]);
        assert!(k.adopt(&mine));
        // "i" can't be a window key, "bad" isn't a key
        assert_eq!(k.keys("go.inbox"), vec![Trigger::parse("opt+cmd+9").unwrap()]);
        assert_eq!(k.menu_key("go.inbox"), Stroke::parse("opt+cmd+9"));
        assert!(!k.adopt(&mine), "nothing changed");
        let t = Instant::now();
        assert_eq!(k.feed(&s("opt+cmd+9"), "window", false, false, t), Outcome::Act("go.inbox".into()));
        assert!(k.adopt(&HashMap::new()));
    }

    #[test]
    fn clashes_are_found() {
        let k = Keys::builtin();
        let mut mine = HashMap::new();
        let a = k.keys("go.inbox")[0].text();
        mine.insert("app.keys.go.workflows".to_string(), vec![a]);
        assert!(k.clash(&mine).unwrap().contains("a key does one thing"));
        let mut seq = HashMap::new();
        seq.insert("app.keys.sidebar.next".to_string(), vec!["g".to_string()]);
        assert!(k.clash(&seq).unwrap().contains("overlap"));
    }

    /// A credential form is a place (Keys.swift's): its ⌥⌘A and the workflow editor's are each only their own place's,
    /// and none of its keys are the window's.
    #[test]
    fn a_credential_forms_keys_are_its_own_places() {
        let mut k = Keys::builtin();
        let t = Instant::now();
        assert_eq!(feed(&mut k, "opt+cmd+a", "form", t), Outcome::Act("form.add_value".into()));
        assert_eq!(feed(&mut k, "opt+cmd+a", "workflows", t), Outcome::Act("workflows.add_step".into()));
        let ids: Vec<String> = k.actions.iter().filter(|a| a.group() == "form").map(|a| a.id.clone()).collect();
        assert_eq!(ids.len(), 4, "{ids:?}");
        for id in ids {
            let key = k.keys(&id)[0].text();
            assert_ne!(feed(&mut k, &key, "window", t), Outcome::Act(id.clone()), "{id}");
        }
    }

    #[test]
    fn gpui_keystrokes_map_to_strokes() {
        let k = gpui::Keystroke::parse("cmd-shift-n").unwrap();
        assert_eq!(Stroke::from_gpui(&k).unwrap().text(), "shift+cmd+n");
        let k = gpui::Keystroke::parse("backspace").unwrap();
        assert_eq!(Stroke::from_gpui(&k).unwrap().text(), "delete");
    }
}

#[cfg(test)]
mod register_tests {
    use super::*;

    #[test]
    fn a_screen_registers_its_own_action() {
        let mut k = Keys::builtin();
        let n = k.actions.len();
        assert_eq!(k.register(vec![Action::custom("example.ping", "Ping", &["ctrl+opt+cmd+p"]), Action::custom("go.inbox", "X", &[])]), vec!["example.ping"]);
        assert_eq!(k.actions.len(), n + 1);
        let t = Instant::now();
        assert_eq!(k.feed(&Stroke::parse("ctrl+opt+cmd+p").unwrap(), "window", false, false, t), Outcome::Act("example.ping".into()));
        assert_eq!(k.action("go.inbox").unwrap().name, "Inbox", "keys.toml's stays");
    }
}
