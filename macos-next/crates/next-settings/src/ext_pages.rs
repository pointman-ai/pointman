//! EXT-190: an installed extension's own page in Settings, after the built-in ones. An extension that declares a
//! `[settings_page]` (ListExtensions' `settings_page`: a title and keys, in order) gets a page under that title, its rows
//! built from each key's own schema, so nothing here is any one extension's:
//! - an `app.*` key is one of core's settings, listed in settings/app.toml: a number from `min` to `max` is a slider, a
//!   bool a switch, an enum a choice, and the row shows and writes the same value the built-in page does (Appearance's
//!   Pane opacity and Pane blur move together);
//! - a bare key is a property of the extension's own `settings` JSON Schema (enum: a choice, boolean: a switch, a number
//!   with a minimum and maximum: a slider, string: a field), kept in your settings as `app.ext.<extension>.<key>`. A
//!   string's `oneOf: [{const, title}]` is a choice too, each option shown as its title (EXT-182).
//!
//! The same rows are a pane of their own (EXT-182: the ⌘D picker's row for the extension, `SettingsView::pane`): the
//! one page, drawn and changed by this same code, so the pane and Settings show and write one value.
//!
//! A slider is a share, as every slider in Settings is: a number whose range isn't within 0–1 is a field instead.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use next_board::{EXT_PREFIX, Extension};
use serde_json::Value;

use crate::pages::{Hit, Page};
use crate::rows::{Data, Kind, Row, Tone};

/// Every `app.*` setting the apps know, with its type (settings/app.toml).
const APP_TOML: &str = include_str!("../../../../settings/app.toml");

/// At most this many extensions' pages: the sidebar's ids (lib.rs A_PAGE0) have room for 30 pages in all.
pub const MOST: usize = 20;

/// An extension page's id, and the start of its rows' ids: `ext.<extension>`, `ext.<extension>.<key>`.
pub const PREFIX: &str = "ext.";

/// One extension's page: its extension's id, its title and the keys it shows, in order.
#[derive(Clone, Debug, PartialEq)]
pub struct ExtPage {
    pub ext: String,
    pub title: String,
    pub keys: Vec<String>,
}

impl ExtPage {
    pub fn id(&self) -> String {
        format!("{PREFIX}{}", self.ext)
    }

    /// a key's row id: `ext.ambient.movie`, `ext.ambient.app.panes.blur`
    pub fn row_id(&self, key: &str) -> String {
        format!("{PREFIX}{}.{key}", self.ext)
    }
}

/// The pages the extensions declare, in the order ListExtensions gives them: only installed ones (one that's only
/// available has nothing to set yet), and only those that list a key.
pub fn pages(extensions: &[Extension]) -> Vec<ExtPage> {
    extensions
        .iter()
        .filter_map(|e| {
            let (title, keys) = next_board::extensions::settings_page(e)?;
            Some(ExtPage { ext: e.id.clone(), title, keys })
        })
        .take(MOST)
        .collect()
}

/// What a row is drawn as.
#[derive(Clone, Debug, PartialEq)]
pub enum Control {
    /// a share from `least` to 1
    Slider { least: f64 },
    Toggle,
    /// one of these: each the word it's kept as, then the words it's shown as
    Choice(Vec<(String, String)>),
    /// typed: a number (`number`) or words
    Field { number: bool },
    /// a type Settings doesn't draw a control for yet: its value, read-only
    Shown,
}

/// One row of an extension's page: the key its value is kept under, its words and its control.
#[derive(Clone, Debug, PartialEq)]
pub struct Setting {
    /// the row's id (`ext.<extension>.<key>`)
    pub id: String,
    /// in your settings: the `app.*` key itself, or `app.ext.<extension>.<key>`
    pub key: String,
    pub title: String,
    /// what it does, from app.toml's `doc` or the schema's `description`
    pub doc: String,
    pub control: Control,
    /// its value until you set one
    pub default: Value,
}

/// settings/app.toml's entries, by key.
fn app_settings() -> &'static BTreeMap<String, toml::Table> {
    static A: OnceLock<BTreeMap<String, toml::Table>> = OnceLock::new();
    A.get_or_init(|| {
        let t: toml::Table = APP_TOML.parse().unwrap_or_default();
        let list = t.get("setting").and_then(|s| s.as_array()).cloned().unwrap_or_default();
        list.into_iter()
            .filter_map(|s| {
                let s = s.as_table()?.clone();
                Some((s.get("key")?.as_str()?.to_string(), s))
            })
            .collect()
    })
}

fn json_of(v: &toml::Value) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

/// "Pane blur" for `app.panes.blur`: the built-in row's title where Settings has one (its words name the key), else the
/// key's last part as words.
fn app_title(key: &str) -> String {
    crate::pages::ITEMS
        .iter()
        .find(|i| i.words.split_whitespace().any(|w| w == key))
        .map(|i| i.title.to_string())
        .unwrap_or_else(|| words_of(key.rsplit('.').next().unwrap_or(key)))
}

/// `on_exit` as "On exit"
fn words_of(key: &str) -> String {
    let w = key.replace(['_', '-'], " ");
    let mut c = w.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// A share's slider when the range is one (within 0–1, up to 1), else None.
fn share(min: Option<f64>, max: Option<f64>) -> Option<Control> {
    let (min, max) = (min?, max?);
    ((0. ..1.).contains(&min) && (max - 1.).abs() < 1e-9).then_some(Control::Slider { least: min })
}

/// An `app.*` key's row, from its entry in settings/app.toml; None: not one of its settings.
pub fn app_setting(id: String, key: &str) -> Option<Setting> {
    let s = app_settings().get(key)?;
    let num = |k: &str| s.get(k).and_then(|v| v.as_float().or_else(|| v.as_integer().map(|i| i as f64)));
    let control = match s.get("type").and_then(|t| t.as_str()).unwrap_or_default() {
        "number" => share(num("min"), num("max")).unwrap_or(Control::Field { number: true }),
        "bool" => Control::Toggle,
        "enum" => Control::Choice(
            s.get("values").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|v| v.as_str().map(shown_as_words)).collect()).unwrap_or_default(),
        ),
        _ => Control::Shown,
    };
    Some(Setting {
        id,
        key: key.to_string(),
        title: app_title(key),
        doc: s.get("doc").and_then(|d| d.as_str()).unwrap_or_default().to_string(),
        control,
        default: s.get("default").map(json_of).unwrap_or(Value::Null),
    })
}

/// The extension's own `settings` JSON Schema, as ListExtensions gives it.
fn schema(e: &Extension) -> Value {
    serde_json::to_value(&e.settings).unwrap_or(Value::Null)
}

/// A bare key's row, from the extension's own `settings` schema; None: no such property.
pub fn ext_setting(e: &Extension, id: String, key: &str) -> Option<Setting> {
    let schema = schema(e);
    let prop = schema.get("properties")?.get(key)?;
    let f = |k: &str| prop.get(k).and_then(Value::as_f64);
    let control = match (prop.get("enum").and_then(Value::as_array), one_of(prop)) {
        (Some(values), _) => Control::Choice(values.iter().map(|v| shown_as_words(&word(v))).collect()),
        (None, Some(options)) => Control::Choice(options),
        (None, None) => match prop.get("type").and_then(Value::as_str).unwrap_or_default() {
            "boolean" => Control::Toggle,
            "number" | "integer" => share(f("minimum"), f("maximum")).unwrap_or(Control::Field { number: true }),
            "string" => Control::Field { number: false },
            _ => Control::Shown,
        },
    };
    let title = prop.get("title").and_then(Value::as_str).filter(|t| !t.trim().is_empty()).map_or_else(|| words_of(key), str::to_string);
    Some(Setting {
        id,
        key: format!("{EXT_PREFIX}{}.{key}", e.id),
        title,
        doc: prop.get("description").and_then(Value::as_str).unwrap_or_default().to_string(),
        control,
        default: prop.get("default").cloned().unwrap_or(Value::Null),
    })
}

/// A value as a choice keeps it: words as they are, anything else as JSON writes it.
fn word(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_string)
}

/// An enum's option: kept as written, shown as words ("hover" → "Hover").
fn shown_as_words(w: &str) -> (String, String) {
    (w.to_string(), words_of(w))
}

/// A property's `oneOf: [{const, title}]` as a choice's options, each shown as its title (its word when it has none);
/// None: no `oneOf`, or one that isn't all `const`s.
fn one_of(prop: &Value) -> Option<Vec<(String, String)>> {
    let list = prop.get("oneOf")?.as_array()?;
    let options: Option<Vec<(String, String)>> = list
        .iter()
        .map(|o| {
            let kept = word(o.get("const")?);
            let title = o.get("title").and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty());
            Some(match title {
                Some(t) => (kept, t.to_string()),
                None => shown_as_words(&kept),
            })
        })
        .collect();
    options.filter(|o| !o.is_empty())
}

/// A page's rows' settings, in its order: a key neither app.toml nor the extension's schema has is left out (core
/// checks them when the extension is released).
pub fn settings(data: &Data, page: &ExtPage) -> Vec<Setting> {
    let Some(e) = data.extensions.iter().find(|e| e.id == page.ext) else { return vec![] };
    page.keys
        .iter()
        .filter_map(|k| if k.starts_with("app.") { app_setting(page.row_id(k), k) } else { ext_setting(e, page.row_id(k), k) })
        .collect()
}

/// The setting a row of an extension's page changes, by its id.
pub fn setting(data: &Data, id: &str) -> Option<Setting> {
    if !id.starts_with(PREFIX) {
        return None;
    }
    data.ext_pages.iter().find_map(|p| settings(data, p).into_iter().find(|s| s.id == id))
}

/// A setting's number field in `data`, where a built-in row reads it from: its slider and the built-in one are one value.
pub fn built_in_number<'a>(data: &'a mut Data, key: &str) -> Option<&'a mut f64> {
    match key {
        next_board::TERMINAL_OPACITY_KEY => Some(&mut data.terminal_config.opacity),
        next_board::PANES_OPACITY_KEY => Some(&mut data.look_config.opacity),
        next_board::PANES_BLUR_KEY => Some(&mut data.look_config.blur),
        next_board::VIGNETTE_KEY => Some(&mut data.look_config.vignette),
        _ => None,
    }
}

/// A built-in row's number, read: as `built_in_number`.
fn built_in(data: &Data, key: &str) -> Option<f64> {
    Some(match key {
        next_board::TERMINAL_OPACITY_KEY => data.terminal_config.opacity,
        next_board::PANES_OPACITY_KEY => data.look_config.opacity,
        next_board::PANES_BLUR_KEY => data.look_config.blur,
        next_board::VIGNETTE_KEY => data.look_config.vignette,
        _ => return None,
    })
}

/// A setting's value now: the built-in row's where it has one, else yours as the board has it, else its default.
pub fn value(data: &Data, s: &Setting) -> Value {
    if let Some(n) = built_in(data, &s.key) {
        return Value::from(n);
    }
    data.config.get(&s.key).cloned().filter(|v| !v.is_null()).unwrap_or_else(|| s.default.clone())
}

/// The keys every extension page shows, as they're kept in your settings: what `Data::of` reads.
pub fn keys(pages: &[ExtPage]) -> Vec<String> {
    pages.iter().flat_map(|p| p.keys.iter().map(move |k| if k.starts_with("app.") { k.clone() } else { format!("{EXT_PREFIX}{}.{k}", p.ext) })).collect()
}

/// An extension's page, the `i`th: its rows, then a line saying whose they are.
pub fn rows(data: &Data, i: usize, out: &mut Vec<Row>) {
    let Some(page) = data.ext_pages.get(i) else { return };
    let all = settings(data, page);
    if all.is_empty() {
        out.push(Row::info(Some(page.id()), "Nothing to set yet", vec![], None));
        return;
    }
    for s in &all {
        let v = value(data, s);
        let kind = match &s.control {
            Control::Slider { least } => Kind::Slider {
                title: s.title.clone(),
                value: v.as_f64().unwrap_or(*least).clamp(*least, 1.),
                least: *least,
                caption: first_clause(&s.doc),
            },
            Control::Toggle => Kind::Toggle { title: s.title.clone(), on: v.as_bool().unwrap_or(false) },
            Control::Choice(options) => {
                let now = word(&v);
                Kind::Choice {
                    title: s.title.clone(),
                    options: options.iter().map(|(_, shown)| shown.clone()).collect(),
                    current: options.iter().position(|(kept, _)| *kept == now).unwrap_or(0),
                }
            }
            Control::Field { .. } => Kind::Field {
                title: s.title.clone(),
                value: match &v {
                    Value::Null => String::new(),
                    Value::String(t) => t.clone(),
                    v => v.to_string(),
                },
                placeholder: first_clause(&s.doc).unwrap_or_default(),
                mono: false,
            },
            Control::Shown => Kind::Info {
                title: s.title.clone(),
                lines: vec![],
                badge: Some((if v.is_null() { "Not set".into() } else { v.to_string() }, Tone::Plain)),
                mono: false,
            },
        };
        out.push(Row::stop(s.id.clone(), kind));
    }
    let name = data.extensions.iter().find(|e| e.id == page.ext).map_or(page.ext.as_str(), |e| e.name.as_str());
    out.push(Row::note(&format!(
        "{name}'s settings. They follow you to each of your devices. The ones Appearance shows too change there as here."
    )));
}

/// A doc's first clause, for a slider's line or a field's placeholder: "How much a movie behind the window blurs".
fn first_clause(doc: &str) -> Option<String> {
    // a stop followed by a space or the end: "from 0.1 to 1" keeps its 0.1
    let end = doc.match_indices([':', '.', ';']).find(|(i, _)| doc[i + 1..].chars().next().is_none_or(char::is_whitespace)).map_or(doc.len(), |(i, _)| i);
    let c = doc[..end].trim();
    (!c.is_empty()).then(|| c.to_string())
}

/// What a typed field's words keep: a number for a number's field (None: not one), the words else; empty takes the
/// setting off (back to its default).
pub fn typed_value(s: &Setting, text: &str) -> Option<Value> {
    let t = text.trim();
    if t.is_empty() {
        return Some(Value::Null);
    }
    match s.control {
        Control::Field { number: true } => t.parse::<f64>().ok().filter(|n| n.is_finite()).map(Value::from),
        _ => Some(Value::from(t)),
    }
}

/// The `k`th of a choice's words, as it's kept.
pub fn choice_value(s: &Setting, k: usize) -> Option<Value> {
    match &s.control {
        Control::Choice(options) => options.get(k).map(|(kept, _)| Value::from(kept.as_str())),
        _ => None,
    }
}

/// Each page's settings as a search finds them: titled as their rows, on their page, with their keys' words.
pub fn hits(data: &Data) -> Vec<Hit> {
    data.ext_pages
        .iter()
        .enumerate()
        .flat_map(|(i, p)| {
            settings(data, p).into_iter().map(move |s| Hit {
                id: s.id.clone(),
                title: s.title.clone(),
                page: Page::Extension(i as u8),
                page_title: p.title.clone(),
                words: format!("{} {} extension", s.key, p.ext),
            })
        })
        .collect()
}

/// A test's ambient extension, its own settings' schema one property of each kind, its page as `page` says.
#[cfg(test)]
pub(crate) fn ambient(page: Value) -> Extension {
    serde_json::from_value(serde_json::json!({
        "id": "ambient", "name": "Ambient", "version": "0.1.0", "kind": "KIND_EXTENSION", "runsIn": "RUNS_IN_NODE",
        "state": "STATE_READY",
        "settings": {"type": "object", "properties": {
            "movie": {"type": "string", "title": "Movie", "description": "The movie behind the window: a file on this Mac."},
            "scene": {"type": "string", "enum": ["rain", "sea", "city"], "default": "rain"},
            "look": {"type": "string", "default": "loft-window-wide.mp4", "oneOf": [
                {"const": "loft-window-wide.mp4", "title": "Loft window"}, {"const": "snow-castle.mp4", "title": "Snowy castle"}, {"const": "plain.mp4"}
            ]},
            "sound": {"type": "boolean", "default": false},
            "volume": {"type": "number", "minimum": 0, "maximum": 1, "default": 0.5},
            "fps": {"type": "integer", "minimum": 1, "maximum": 60}
        }},
        "settingsPage": page
    }))
    .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use next_board::pb;
    use serde_json::json;

    fn data(extensions: Vec<Extension>) -> Data {
        let ext_pages = pages(&extensions);
        Data { extensions, ext_pages, ..Data::default() }
    }

    fn github() -> Extension {
        serde_json::from_value(json!({"id": "github", "name": "GitHub", "state": "STATE_READY"})).unwrap()
    }

    #[test]
    fn a_page_is_listed_only_when_its_extension_declares_one() {
        let keys = json!({"keys": ["app.panes.blur", "movie"]});
        assert_eq!(pages(&[github()]), vec![], "no [settings_page], no page");
        assert_eq!(
            pages(&[github(), ambient(json!({"title": "Backdrop", "keys": ["app.panes.blur", "movie"]}))]),
            vec![ExtPage { ext: "ambient".into(), title: "Backdrop".into(), keys: vec!["app.panes.blur".into(), "movie".into()] }]
        );
        assert_eq!(pages(&[ambient(keys.clone())])[0].title, "Ambient", "no title: the extension's name");
        assert_eq!(pages(&[ambient(json!({"title": "Ambient", "keys": []}))]), vec![], "no keys, no page");
        let mut available = ambient(keys);
        available.state = pb::extension::State::STATE_AVAILABLE.into();
        assert_eq!(pages(&[available]), vec![], "not installed anywhere yet");
    }

    #[test]
    fn each_control_comes_from_its_keys_own_schema() {
        let keys = ["app.panes.opacity", "app.panes.blur", "app.panes.agents", "app.panes.bar", "app.panes.blocked", "movie", "scene", "sound", "volume", "fps", "nope", "app.nope"];
        let d = data(vec![ambient(json!({"keys": keys}))]);
        let got: Vec<(String, String, Control)> = settings(&d, &d.ext_pages[0]).into_iter().map(|s| (s.key, s.title, s.control)).collect();
        let w = |v: &[&str]| v.iter().map(|s| shown_as_words(s)).collect::<Vec<_>>();
        assert_eq!(got, vec![
            // app.toml: number 0.1–1, number 0–1, bool, enum, handles (no control yet)
            ("app.panes.opacity".into(), "Pane opacity".into(), Control::Slider { least: 0.1 }),
            ("app.panes.blur".into(), "Pane blur".into(), Control::Slider { least: 0. }),
            ("app.panes.agents".into(), "Agents".into(), Control::Toggle),
            ("app.panes.bar".into(), "Pane bar".into(), Control::Choice(w(&["always", "hover", "hidden"]))),
            ("app.panes.blocked".into(), "Blocked".into(), Control::Shown),
            // its own schema: string, enum, boolean, number 0–1, integer 1–60 (not a share: typed)
            ("app.ext.ambient.movie".into(), "Movie".into(), Control::Field { number: false }),
            ("app.ext.ambient.scene".into(), "Scene".into(), Control::Choice(w(&["rain", "sea", "city"]))),
            ("app.ext.ambient.sound".into(), "Sound".into(), Control::Toggle),
            ("app.ext.ambient.volume".into(), "Volume".into(), Control::Slider { least: 0. }),
            ("app.ext.ambient.fps".into(), "Fps".into(), Control::Field { number: true }),
        ], "a key neither has is left out");
    }

    #[test]
    fn rows_show_the_built_in_value_yours_or_the_default() {
        let mut d = data(vec![ambient(json!({"keys": ["app.panes.blur", "scene", "sound", "movie"]}))]);
        d.look_config.blur = 0.35;
        d.config.insert("app.ext.ambient.sound".into(), json!(true));
        let mut out = vec![];
        rows(&d, 0, &mut out);
        let ids: Vec<_> = out.iter().filter_map(|r| r.id.clone()).collect();
        assert_eq!(ids, ["ext.ambient.app.panes.blur", "ext.ambient.scene", "ext.ambient.sound", "ext.ambient.movie"]);
        assert!(matches!(&out[0].kind, Kind::Slider { value, least, .. } if *value == 0.35 && *least == 0.), "Appearance's Pane blur");
        assert!(matches!(&out[1].kind, Kind::Choice { options, current: 0, .. } if options == &["Rain", "Sea", "City"]), "its default");
        assert!(matches!(&out[2].kind, Kind::Toggle { on: true, .. }), "yours");
        assert!(matches!(&out[3].kind, Kind::Field { value, placeholder, .. } if value.is_empty() && placeholder == "The movie behind the window"));
        assert!(matches!(out.last().map(|r| &r.kind), Some(Kind::Note(n)) if n.starts_with("Ambient's settings")));
        assert_eq!(keys(&d.ext_pages), ["app.panes.blur", "app.ext.ambient.scene", "app.ext.ambient.sound", "app.ext.ambient.movie"]);
    }

    #[test]
    fn a_sliders_line_keeps_a_number_with_a_point() {
        let opacity = app_setting("x".into(), "app.panes.opacity").unwrap();
        assert_eq!(first_clause(&opacity.doc).as_deref(), Some("How solid every pane's background is, from 0.1 to 1"), "not cut at \"from 0\"");
        assert_eq!(first_clause("Ends here. Not this").as_deref(), Some("Ends here"));
    }

    #[test]
    fn what_a_row_writes_is_its_keys_kind() {
        let d = data(vec![ambient(json!({"keys": ["movie", "fps", "scene"]}))]);
        let s = |id: &str| setting(&d, id).unwrap();
        assert_eq!(typed_value(&s("ext.ambient.movie"), " /m/rain.mp4 "), Some(json!("/m/rain.mp4")));
        assert_eq!(typed_value(&s("ext.ambient.movie"), ""), Some(Value::Null), "empty: back to its default");
        assert_eq!(typed_value(&s("ext.ambient.fps"), "30"), Some(json!(30.0)));
        assert_eq!(typed_value(&s("ext.ambient.fps"), "fast"), None, "not a number");
        assert_eq!(choice_value(&s("ext.ambient.scene"), 1), Some(json!("sea")), "the word as it's kept, not as it's shown");
        assert_eq!(setting(&d, "appearance.pane-blur"), None, "a built-in row isn't one");
    }

    #[test]
    fn a_strings_one_of_is_a_choice_shown_by_its_titles() {
        let d = data(vec![ambient(json!({"keys": ["look", "scene"]}))]);
        let look = setting(&d, "ext.ambient.look").unwrap();
        let o = |k: &str, t: &str| (k.to_string(), t.to_string());
        assert_eq!(look.control, Control::Choice(vec![o("loft-window-wide.mp4", "Loft window"), o("snow-castle.mp4", "Snowy castle"), o("plain.mp4", "Plain.mp4")]), "no title: its word");
        let mut d = d;
        d.config.insert("app.ext.ambient.look".into(), json!("snow-castle.mp4"));
        let mut out = vec![];
        rows(&d, 0, &mut out);
        assert!(
            matches!(&out[0].kind, Kind::Choice { options, current: 1, .. } if options == &["Loft window", "Snowy castle", "Plain.mp4"]),
            "shown by its titles, yours picked: {:?}",
            out[0].kind
        );
        assert_eq!(choice_value(&look, 1), Some(json!("snow-castle.mp4")), "kept as its const, not its title");
        assert!(matches!(&out[1].kind, Kind::Choice { options, .. } if options == &["Rain", "Sea", "City"]), "an enum as before");
        let not_consts = json!({"type": "string", "oneOf": [{"title": "No const"}]});
        assert_eq!(one_of(&not_consts), None, "not all consts: a field, as a string is");
    }

    #[test]
    fn a_search_finds_an_extension_pages_settings_on_its_page() {
        let d = data(vec![ambient(json!({"keys": ["app.panes.blur", "movie"]}))]);
        let found = crate::pages::search_with("movie", &hits(&d));
        let movie = found.iter().find(|h| h.id == "ext.ambient.movie").expect("found by its title");
        assert_eq!((movie.page, movie.page_title.as_str()), (Page::Extension(0), "Ambient"));
        assert_eq!(found[0].id, "ext.ambient.movie", "its title says it: first");
        let blur: Vec<_> = crate::pages::search_with("app.panes.blur", &hits(&d)).into_iter().map(|h| h.id).collect();
        assert_eq!(blur, ["appearance.pane-blur", "ext.ambient.app.panes.blur"], "the built-in one first, then the extension's");
        assert!(crate::pages::search_with("ambient", &hits(&d)).iter().any(|h| h.page == Page::Extension(0)), "by its page's name");
    }
}
