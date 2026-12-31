//! Your settings' writes (VEL-46): the Settings rows kept in your config (GetConfig's `app.*` keys) change on the board,
//! as the Swift app's `setConfig` (ios/MessageBoard/Support/AppConfig.swift): General › Open web links in
//! (`app.links.open`), Today's sections (`app.today.sections`), the Terminals page's When a terminal ends, Terminal theme
//! and Terminal opacity (`app.panes.terminal.*`), Appearance's Vignette, Pane bar and Pane opacity (`app.vignette`,
//! `app.panes.bar`, `app.panes.opacity`), Updates' checks (`app.mac.updates`) and Keys' (`app.keys.<id>`, VEL-108).
//! Each shows at once (`links_open`, `today_sections`, `terminal_config`, `look_config`, `mac_updates`, `your_keys`
//! read the new values), then core is told. A value
//! of null takes the key off: back to its default. One core turns down is put back, unless it's been changed again
//! since, and its line ("Couldn't save that: …", in core's words) waits in `take_refused`, as Swift's notice.
//!
//! `app.mac.updates` (and `app.mac.node`) is each Mac's own: it goes on this Mac's own layer (app.<device>.toml), so
//! your other Macs keep theirs (AppConfig.ownLayer); with no name for this device from core, nothing is sent, since it
//! would go to every device.
//!
//! The fixture applies each change at once and keeps what it asked of core (`acts`): `UpdateConfig app.links.open=
//! "browser"`, with ` on=mac-m4` for this Mac's own. With `refuse_writes` set, core turns them down, each put back at
//! the app's next look (`take_refused`), as writes.rs's pins.

use serde_json::{Map, Value};

use crate::writes::Back;
use crate::{
    EXT_PREFIX, FixtureBoard, HINTS_KEY, KEYS_PREFIX, LINKS_KEY, LinksOpen, LookConfig, MAC_UPDATES_KEY, OnExit, PANES_BAR_KEY, PANES_BLUR_KEY, PANES_OPACITY_KEY, TERMINAL_ON_EXIT_KEY,
    TERMINAL_OPACITY_KEY, TERMINAL_THEME_AUTO, TERMINAL_THEME_KEY, TODAY_KEY, TerminalConfig, VIGNETTE_KEY, today_from_config,
};

/// What a change core turned down says first (Swift's notice, "Couldn't save that: <core's words>"); this Mac's own
/// says "Couldn't save that for this Mac: …", as Swift's Updates does. The app hands Settings each line starting so.
pub const CONFIG_REFUSED: &str = "Couldn't save that";
/// Three saves in a row came after another device's (409 each time): Swift's words.
pub const CONFIG_CONFLICT: &str = "Another device kept saving first: try again";
/// A change to this Mac's own setting before core has said this Mac's name (Swift's setMacUpdates).
pub const NO_DEVICE: &str = "core hasn't said this Mac's name yet";
/// Settings that go on this device's own layer, whatever it reads now (AppConfig.ownLayer).
pub const OWN_LAYER: [&str; 2] = ["app.mac.node", MAC_UPDATES_KEY];

/// The settings these rows change, as they show (what the board's readers give).
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub links_open: LinksOpen,
    pub today_sections: Vec<String>,
    pub terminal_config: TerminalConfig,
    pub look_config: LookConfig,
    pub mac_updates: bool,
    /// Settings › Agents & Extensions › "Let agents arrange my panes" (`app.panes.agents`; dd-panes)
    pub panes_agents: bool,
    /// VEL-105: the agents held back from your panes (`app.panes.blocked`), as core reads the list
    pub panes_blocked: Vec<String>,
    /// your keys: each `app.keys.<id>` that's a list, its strings (Keys.swift's `keys(_:for:)`; anything else is the
    /// action's own keys)
    pub keys: std::collections::HashMap<String, Vec<String>>,
    /// EXT-190: your extensions' own settings, `app.ext.<id>.<key>`, as they come (an extension's Settings page)
    pub ext: std::collections::BTreeMap<String, Value>,
}

impl Shown {
    /// From GetConfig's values: each one not set, or not of its kind, is its default (AppConfig.swift's readers).
    pub fn of(values: &Map<String, Value>) -> Shown {
        Shown {
            links_open: LinksOpen::from_config(values.get(LINKS_KEY).and_then(Value::as_str)),
            today_sections: today_from_config(values.get(TODAY_KEY)),
            terminal_config: TerminalConfig::from_config(values),
            look_config: LookConfig::from_config(values),
            // as the Mac app reads it: a bool, else on
            mac_updates: values.get(MAC_UPDATES_KEY).and_then(Value::as_bool).unwrap_or(true),
            // unset is on, as core reads it (pane_agents.allowed)
            panes_agents: values.get(crate::arranged::AGENTS_KEY).and_then(Value::as_bool).unwrap_or(true),
            panes_blocked: crate::agents_writes::blocked_of(values.get(crate::arranged::BLOCKED_KEY)),
            keys: values
                .iter()
                .filter(|(k, _)| k.starts_with(KEYS_PREFIX))
                .filter_map(|(k, v)| Some((k.clone(), v.as_array()?.iter().filter_map(|t| Some(t.as_str()?.to_string())).collect())))
                .collect(),
            ext: values.iter().filter(|(k, _)| k.starts_with(EXT_PREFIX)).map(|(k, v)| (k.clone(), v.clone())).collect(),
        }
    }

    /// One key as it reads now, as a value (AppConfig.reads); None: a key these rows don't show.
    pub fn value(&self, key: &str) -> Option<Value> {
        Some(match key {
            LINKS_KEY => Value::from(self.links_open.word()),
            TODAY_KEY => Value::from(self.today_sections.clone()),
            TERMINAL_ON_EXIT_KEY => Value::from(self.terminal_config.on_exit.word()),
            TERMINAL_THEME_KEY => Value::from(self.terminal_config.theme.clone()),
            TERMINAL_OPACITY_KEY => Value::from(self.terminal_config.opacity),
            PANES_BAR_KEY => Value::from(self.look_config.bar.word()),
            PANES_OPACITY_KEY => Value::from(self.look_config.opacity),
            PANES_BLUR_KEY => Value::from(self.look_config.blur),
            VIGNETTE_KEY => Value::from(self.look_config.vignette),
            HINTS_KEY => Value::from(self.look_config.hints),
            MAC_UPDATES_KEY => Value::from(self.mac_updates),
            crate::arranged::AGENTS_KEY => Value::from(self.panes_agents),
            crate::arranged::BLOCKED_KEY => Value::from(self.panes_blocked.clone()),
            // not set: null, so a refused first key is taken off again
            k if k.starts_with(KEYS_PREFIX) => self.keys.get(k).map_or(Value::Null, |l| Value::from(l.clone())),
            k if k.starts_with(EXT_PREFIX) => self.ext.get(k).cloned().unwrap_or(Value::Null),
            _ => return None,
        })
    }

    /// One key set to `v` (null: off, so its default), read as the board reads it.
    pub fn set(&mut self, key: &str, v: &Value) {
        let mut one = Map::new();
        if !v.is_null() {
            one.insert(key.to_string(), v.clone());
        }
        let read = Shown::of(&one);
        match key {
            LINKS_KEY => self.links_open = read.links_open,
            TODAY_KEY => self.today_sections = read.today_sections,
            TERMINAL_ON_EXIT_KEY => self.terminal_config.on_exit = read.terminal_config.on_exit,
            TERMINAL_THEME_KEY => self.terminal_config.theme = read.terminal_config.theme,
            TERMINAL_OPACITY_KEY => self.terminal_config.opacity = read.terminal_config.opacity,
            PANES_BAR_KEY => self.look_config.bar = read.look_config.bar,
            PANES_OPACITY_KEY => self.look_config.opacity = read.look_config.opacity,
            PANES_BLUR_KEY => self.look_config.blur = read.look_config.blur,
            VIGNETTE_KEY => self.look_config.vignette = read.look_config.vignette,
            HINTS_KEY => self.look_config.hints = read.look_config.hints,
            MAC_UPDATES_KEY => self.mac_updates = read.mac_updates,
            crate::arranged::AGENTS_KEY => self.panes_agents = read.panes_agents,
            crate::arranged::BLOCKED_KEY => self.panes_blocked = read.panes_blocked,
            k if k.starts_with(KEYS_PREFIX) => match read.keys.get(k) {
                Some(l) => {
                    self.keys.insert(k.to_string(), l.clone());
                }
                None => {
                    self.keys.remove(k);
                }
            },
            k if k.starts_with(EXT_PREFIX) => match read.ext.get(k) {
                Some(v) => {
                    self.ext.insert(k.to_string(), v.clone());
                }
                None => {
                    self.ext.remove(k);
                }
            },
            _ => {}
        }
    }
}

impl LinksOpen {
    /// its word in GetConfig's values
    pub fn word(self) -> &'static str {
        match self {
            LinksOpen::Pane => "pane",
            LinksOpen::Browser => "browser",
        }
    }
}

/// "work" for app.work.toml; None for app.toml or a name that isn't a file's (AppConfig.layer(of:)).
pub fn layer_of(file: &str) -> Option<String> {
    let on = file.strip_prefix("app.")?.strip_suffix(".toml")?;
    (!on.is_empty() && !on.contains('.')).then(|| on.to_string())
}

/// The layer a change to `key` goes on, so it changes what this device sees (AppConfig.layer): this device's own for
/// `OWN_LAYER`'s, else the one its value comes from (`from`: each key's file), or None (every device) for app.toml's and
/// one at its default.
pub fn layer(key: &str, from: &std::collections::HashMap<String, String>, device: Option<&str>) -> Option<String> {
    if OWN_LAYER.contains(&key) {
        return device.map(str::to_string);
    }
    from.get(key).and_then(|f| layer_of(f))
}

/// The keys grouped by their layer, every device's first, then by name (one UpdateConfig each: core takes one `on`).
pub fn by_layer<'a>(keys: impl IntoIterator<Item = &'a str>, layer: impl Fn(&str) -> Option<String>) -> Vec<(Option<String>, Vec<String>)> {
    let mut out: Vec<(Option<String>, Vec<String>)> = vec![];
    for k in keys {
        let on = layer(k);
        match out.iter_mut().find(|(l, _)| *l == on) {
            Some((_, v)) => v.push(k.to_string()),
            None => out.push((on, vec![k.to_string()])),
        }
    }
    out.sort_by(|a, b| (a.0.is_some(), &a.0).cmp(&(b.0.is_some(), &b.0)));
    out
}

/// What a refusal says for these keys: this Mac's own alone, "for this Mac", as Swift's Updates.
pub fn refused_line(keys: &[String]) -> &'static str {
    if !keys.is_empty() && keys.iter().all(|k| OWN_LAYER.contains(&k.as_str())) { "Couldn't save that for this Mac" } else { CONFIG_REFUSED }
}

impl OnExit {
    /// The choices, in the Mac's order: Close its pane, then Back to Open a terminal.
    pub const ALL: [OnExit; 2] = [OnExit::Close, OnExit::Retry];
}

impl TerminalConfig {
    /// "auto" (as it's read: an empty theme is "auto")
    pub fn automatic(&self) -> bool {
        self.theme == TERMINAL_THEME_AUTO
    }
}

impl FixtureBoard {
    pub(crate) fn shown(&self) -> Shown {
        Shown {
            links_open: self.links_open,
            today_sections: self.today_sections.clone(),
            terminal_config: self.terminal_config.clone(),
            look_config: self.look_config.clone(),
            mac_updates: self.mac_updates,
            panes_agents: crate::arranged::fixture_agents(),
            panes_blocked: crate::arranged::fixture_blocked(),
            keys: self.your_keys.clone(),
            ext: self.ext_config.clone(),
        }
    }

    fn show(&mut self, s: Shown) {
        self.links_open = s.links_open;
        self.today_sections = s.today_sections;
        self.terminal_config = s.terminal_config;
        self.look_config = s.look_config;
        self.mac_updates = s.mac_updates;
        self.your_keys = s.keys;
        self.ext_config = s.ext;
        crate::arranged::fixture_agents_set(s.panes_agents);
        crate::arranged::fixture_blocked_set(s.panes_blocked);
        self.changes += 1;
    }

    /// Shown at once; then core is told, a call per layer (every device's first), each put back if core turns it down.
    pub(crate) fn write_config(&mut self, values: Vec<(String, Value)>) -> Result<(), String> {
        if values.iter().any(|(k, _)| OWN_LAYER.contains(&k.as_str())) && self.config_device.is_none() {
            return Err(NO_DEVICE.into());
        }
        if values.is_empty() {
            return Ok(());
        }
        let was = self.shown();
        let mut now = was.clone();
        for (k, v) in &values {
            now.set(k, v);
        }
        self.show(now.clone());
        let none = std::collections::HashMap::new();
        let device = self.config_device.clone();
        for (on, keys) in by_layer(values.iter().map(|(k, _)| k.as_str()), |k| layer(k, &none, device.as_deref())) {
            let mut sent: Vec<&(String, Value)> = values.iter().filter(|(k, _)| keys.contains(k)).collect();
            sent.sort_by(|a, b| a.0.cmp(&b.0));
            let mut act = "UpdateConfig".to_string();
            if let Some(on) = &on {
                act += &format!(" on={on}");
            }
            for (k, v) in &sent {
                act += &format!(" {k}={v}");
            }
            let back: Vec<(String, Value, Value)> =
                keys.iter().filter_map(|k| Some((k.clone(), was.value(k)?, now.value(k)?))).collect();
            self.answer(act, Some(Back::Config(back)), refused_line(&keys));
        }
        Ok(())
    }

    /// A change core turned down, put back key by key unless that key's been changed again since: true, something was.
    pub(crate) fn put_config_back(&mut self, keys: Vec<(String, Value, Value)>) -> bool {
        let mut s = self.shown();
        let mut any = false;
        for (k, was, made) in keys {
            if s.value(&k).as_ref() == Some(&made) {
                s.set(&k, &was);
                any = true;
            }
        }
        if any {
            self.show(s);
        }
        any
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::Board;

    fn set(b: &mut FixtureBoard, k: &str, v: Value) -> Result<(), String> {
        b.set_config(vec![(k.to_string(), v)])
    }

    #[test]
    fn each_row_s_setting_shows_at_once_and_core_hears_it() {
        let mut b = FixtureBoard::new();
        let before = b.version();
        set(&mut b, LINKS_KEY, json!("browser")).unwrap();
        assert!(b.version() > before, "the screens draw it again");
        assert_eq!(b.links_open(), LinksOpen::Browser);
        set(&mut b, TODAY_KEY, json!(["todos", "ext:github/reviews"])).unwrap();
        assert_eq!(b.today_sections(), ["todos", "ext:github/reviews"]);
        set(&mut b, TERMINAL_ON_EXIT_KEY, json!("retry")).unwrap();
        set(&mut b, TERMINAL_THEME_KEY, json!("amber")).unwrap();
        set(&mut b, TERMINAL_OPACITY_KEY, json!(0.6)).unwrap();
        assert_eq!(b.terminal_config(), TerminalConfig { on_exit: OnExit::Retry, theme: "amber".into(), opacity: 0.6 });
        set(&mut b, MAC_UPDATES_KEY, json!(false)).unwrap();
        assert!(!b.mac_updates());
        assert_eq!(b.acts(), [
            r#"UpdateConfig app.links.open="browser""#,
            r#"UpdateConfig app.today.sections=["todos","ext:github/reviews"]"#,
            r#"UpdateConfig app.panes.terminal.on_exit="retry""#,
            r#"UpdateConfig app.panes.terminal.theme="amber""#,
            "UpdateConfig app.panes.terminal.opacity=0.6",
            "UpdateConfig on=mac-m4 app.mac.updates=false",
        ], "this Mac's own on its own layer, the rest on every device's");
        assert!(b.take_refused().is_empty(), "core took them all");
    }

    #[test]
    fn null_takes_a_key_off_back_to_its_default() {
        let mut b = FixtureBoard::new();
        b.links_open = LinksOpen::Browser;
        b.terminal_config = TerminalConfig { on_exit: OnExit::Retry, theme: "amber".into(), opacity: 0.4 };
        b.mac_updates = false;
        b.today_sections = vec!["done".into()];
        let keys = [LINKS_KEY, TODAY_KEY, TERMINAL_ON_EXIT_KEY, TERMINAL_THEME_KEY, TERMINAL_OPACITY_KEY, MAC_UPDATES_KEY];
        b.set_config(keys.iter().map(|k| (k.to_string(), Value::Null)).collect()).unwrap();
        assert_eq!((b.links_open(), b.today_sections(), b.terminal_config(), b.mac_updates()),
            (LinksOpen::Pane, crate::TODAY_DEFAULT.map(String::from).to_vec(), TerminalConfig::default(), true));
        assert_eq!(b.acts().len(), 2, "a call for every device's layer, one for this Mac's: {:?}", b.acts());
        assert!(b.acts()[0].contains("app.links.open=null") && b.acts()[1] == "UpdateConfig on=mac-m4 app.mac.updates=null", "{:?}", b.acts());
    }

    #[test]
    fn an_extensions_own_setting_is_kept_as_it_comes_and_read_by_its_key() {
        let mut b = FixtureBoard::new();
        assert_eq!(b.config_value("app.ext.ambient.movie"), None, "not set");
        set(&mut b, "app.ext.ambient.movie", json!("/m/rain.mp4")).unwrap();
        assert_eq!(b.config_value("app.ext.ambient.movie"), Some(json!("/m/rain.mp4")));
        assert_eq!(b.acts(), [r#"UpdateConfig app.ext.ambient.movie="/m/rain.mp4""#], "on every device's layer");
        assert_eq!(b.config_value(PANES_BLUR_KEY), Some(json!(0.0)), "a built-in one reads as its row shows it");
        set(&mut b, "app.ext.ambient.movie", Value::Null).unwrap();
        assert_eq!(b.config_value("app.ext.ambient.movie"), None, "null takes it off");
        b.refuse_writes(Some("no"));
        set(&mut b, "app.ext.ambient.movie", json!("/m/sea.mp4")).unwrap();
        assert_eq!(b.take_refused(), ["Couldn't save that: no"]);
        assert_eq!(b.config_value("app.ext.ambient.movie"), None, "put back");
    }

    #[test]
    fn one_core_turns_down_goes_back_at_the_next_look_saying_why_unless_changed_since() {
        let mut b = FixtureBoard::new();
        b.refuse_writes(Some("app.links.open takes pane or browser"));
        set(&mut b, LINKS_KEY, json!("browser")).unwrap();
        assert_eq!(b.links_open(), LinksOpen::Browser, "shown at once, before core's answer");
        assert_eq!(b.take_refused(), ["Couldn't save that: app.links.open takes pane or browser"]);
        assert_eq!(b.links_open(), LinksOpen::Pane, "put back");
        assert!(b.take_refused().is_empty(), "said once");
        // this Mac's own says so
        set(&mut b, MAC_UPDATES_KEY, json!(false)).unwrap();
        assert_eq!(b.take_refused(), ["Couldn't save that for this Mac: app.links.open takes pane or browser"]);
        assert!(b.mac_updates());
        // changed again before core's answer: the newest stands, nothing put back nor said
        set(&mut b, TERMINAL_OPACITY_KEY, json!(0.5)).unwrap();
        b.refuse_writes(None);
        set(&mut b, TERMINAL_OPACITY_KEY, json!(0.7)).unwrap();
        assert!(b.take_refused().is_empty());
        assert_eq!(b.terminal_config().opacity, 0.7);
        // one key of two put back, the other changed since stays
        b.refuse_writes(Some("no"));
        b.set_config(vec![(TERMINAL_ON_EXIT_KEY.into(), json!("retry")), (TERMINAL_THEME_KEY.into(), json!("amber"))]).unwrap();
        b.refuse_writes(None);
        set(&mut b, TERMINAL_THEME_KEY, json!("synthwave")).unwrap();
        assert_eq!(b.take_refused(), ["Couldn't save that: no"]);
        assert_eq!((b.terminal_config().on_exit, b.terminal_config().theme.as_str()), (OnExit::Close, "synthwave"));
    }

    #[test]
    fn your_keys_are_lists_shown_at_once_and_a_refused_first_one_comes_off() {
        let mut b = FixtureBoard::new();
        set(&mut b, "app.keys.go.inbox", json!(["opt+cmd+9", 7])).unwrap();
        set(&mut b, "app.keys.go.search", json!([])).unwrap();
        set(&mut b, "app.keys.view.sidebar", json!("cmd+b")).unwrap();
        let mine = b.your_keys();
        assert_eq!(mine["app.keys.go.inbox"], ["opt+cmd+9"], "a list's strings");
        assert_eq!(mine["app.keys.go.search"], Vec::<String>::new(), "[]: none");
        assert!(!mine.contains_key("app.keys.view.sidebar"), "not a list: its own keys");
        assert_eq!(b.acts()[0], r#"UpdateConfig app.keys.go.inbox=["opt+cmd+9",7]"#, "every device's, as Swift's setKeys");
        set(&mut b, "app.keys.go.inbox", Value::Null).unwrap();
        assert!(!b.your_keys().contains_key("app.keys.go.inbox"), "null: its own again");
        // core turns down one that wasn't set: it comes off again
        b.refuse_writes(Some("no"));
        set(&mut b, "app.keys.go.today", json!(["ctrl+cmd+t"])).unwrap();
        assert_eq!(b.take_refused(), ["Couldn't save that: no"]);
        assert!(!b.your_keys().contains_key("app.keys.go.today"));
    }

    #[test]
    fn this_macs_own_waits_for_its_name_and_sends_nothing_without() {
        let mut b = FixtureBoard::new();
        b.config_device = None;
        assert_eq!(set(&mut b, MAC_UPDATES_KEY, json!(false)), Err(NO_DEVICE.into()));
        assert!(b.mac_updates(), "nothing changed");
        assert!(b.acts().is_empty(), "nothing sent");
        // the rest go to every device's anyway
        set(&mut b, LINKS_KEY, json!("browser")).unwrap();
        assert_eq!(b.acts().len(), 1);
    }

    #[test]
    fn layers_are_swifts() {
        assert_eq!((layer_of("app.work.toml"), layer_of("app.toml"), layer_of("app.a.b.toml"), layer_of("work.toml")),
            (Some("work".into()), None, None, None));
        let from: std::collections::HashMap<String, String> =
            [("app.links.open".to_string(), "app.mobile.toml".to_string()), (MAC_UPDATES_KEY.into(), "app.toml".into())].into();
        assert_eq!(layer(LINKS_KEY, &from, Some("mac-m4")), Some("mobile".into()), "the file its value comes from");
        assert_eq!(layer(TODAY_KEY, &from, Some("mac-m4")), None, "at its default: every device's");
        assert_eq!(layer(MAC_UPDATES_KEY, &from, Some("mac-m4")), Some("mac-m4".into()), "this Mac's own, whatever it reads");
        let grouped = by_layer(["app.mac.updates", "app.links.open", "app.today.sections"], |k| layer(k, &from, Some("mac-m4")));
        assert_eq!(grouped, [
            (None, vec!["app.today.sections".to_string()]),
            (Some("mac-m4".into()), vec!["app.mac.updates".into()]),
            (Some("mobile".into()), vec!["app.links.open".into()]),
        ], "every device's first");
    }

    #[test]
    fn a_board_without_config_writes_says_so() {
        use crate::*;
        struct Bare;
        impl Board for Bare {
            fn me(&self) -> String { String::new() }
            fn counts(&self) -> Counts { Counts::default() }
            fn projects(&self) -> Vec<Project> { vec![] }
            fn channels(&self) -> Vec<Channel> { vec![] }
            fn groups(&self) -> Vec<Group> { vec![] }
            fn inbox(&self) -> Vec<Thread> { vec![] }
            fn needs_you(&self) -> Vec<Thread> { vec![] }
            fn tasks(&self, _: &str) -> Vec<Task> { vec![] }
            fn panes(&self) -> Vec<Pane> { vec![] }
            fn posts(&self, _: &str) -> Vec<Post> { vec![] }
            fn reply(&mut self, _: &str, _: &str) -> Option<Post> { None }
            fn read(&mut self, _: &str) {}
        }
        assert_eq!(Bare.set_config(vec![(LINKS_KEY.into(), json!("browser"))]), Err(crate::writes::CANT.into()));
        assert_eq!(Bare.links_open(), LinksOpen::Pane);
    }
}
