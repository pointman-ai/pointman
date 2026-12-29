//! The app's own settings, a TOML file: `theme` (a theme's id, or "automatic"), `zoom` (a fraction, 0.5-2.0),
//! `notifications` (which banners: "all", "mentions", "decisions" or "off"; true is all, false off; all unless set), `compose.vim` (vim keys in the reply box;
//! off unless true). `[test_board] url` points the app at a test board in place of the real one, read once a launch
//! (VEL-44; next-live's test_board).
//! `[board] url` is the board Next opens as the app (James's own, VEL-44; next-live's board.rs), signed in by a pairing
//! link from the current app; `[board] writes` names the one thread Next may write in. Empty or missing: Next is
//! read-only, every write refused.
//! `[[workspaces]]` lists the boards you switch between, and `[board] first` the one whose files are the app's own
//! (MB-1226; next-live's workspaces.rs reads and writes both).
//! `[performance] warm_up` (off unless true): wakes the CPU for a moment before the first scroll, click or key after a
//! pause, for a quicker first frame, at a cost in battery (VEL-56 round 7); never in Low Power Mode.
//! `[window]` is the main window's frame as you last left it (VEL-78; `WindowFrame`): the app writes it once a move or
//! resize settles and opens there next launch. It isn't a setting the app takes while it runs.
//! The app looks at the file every couple of seconds and takes what changed.
//! Your keys aren't here: they're core's (`app.keys.<id>`, as the Swift app keeps them; the board's `your_keys`,
//! VEL-108). A `[keys]` table left in the file isn't read.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub theme: String,
    pub zoom: f32,
    /// `notifications`: next_board::notify::Level's word (MB-1122)
    pub notifications: String,
    /// `[compose] vim`: the reply box's vim keys (the Mac's `app.compose.vim`)
    pub vim: bool,
    /// `[performance] warm_up`: see warm.rs in the app
    pub warm_up: bool,
    /// `[terminal]`: the terminals' font (a family name; none: Ghostty's own, JetBrains Mono) and its size in points
    pub terminal_font: Option<String>,
    pub terminal_font_size: f32,
    /// `[terminal] option_as_meta`: which ⌥ sends Meta (Esc first: ⌥e is Esc e) rather than composing (⌥e e is é):
    /// "both" unless you say, as the SwiftUI app has it; "left" or "right" for one side, "none" to compose with both
    /// (Ghostty's macos-option-as-alt)
    pub terminal_option_as_meta: String,
    /// `[terminal] app`: where terminals opened from this Mac open, "pointman" (its own pane) unless you pick one in
    /// Settings › Terminals: "ghostty", "iterm2", "terminal", "wezterm", "kitty" (next_board::TerminalApp's words, the
    /// Mac app's `terminalApp`). Kept as written: one not installed (any more) opens in the pane.
    pub terminal_app: String,
    /// `[test_board] url`: the test board the app opens at launch in place of the real one ("https://…"); None: off,
    /// the app opens as it always has
    pub test_board: Option<String>,
    /// `[board] url`: the board Next opens as the app, signed in by pairing ("https://…"); None: as before
    pub board_url: Option<String>,
    /// `[board] writes`: "all" (every write), or the one thread (its id, "ch_…") Next may write in; None: read-only
    pub board_writes: Option<String>,
    /// `[workflows] make_shows`: the workflow editor's Make shows the graph ("graph", unless you say) or the step cards
    /// ("steps"), as the Mac app keeps it on each device (⌥⌘G)
    pub workflows_graph: bool,
}

/// the terminals' font size unless you set one: the SwiftUI app's
pub const TERMINAL_FONT_SIZE: f32 = 13.0;

/// ⌥ is Meta on both sides unless you say: the SwiftUI app's terminal
pub const TERMINAL_OPTION_AS_META: &str = "both";

/// terminals open in Pointman's own pane unless you pick an app: the SwiftUI app's
pub const TERMINAL_APP: &str = "pointman";

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: "automatic".into(),
            zoom: 1.0,
            notifications: "all".into(),
            vim: false,
            warm_up: false,
            terminal_font: None,
            terminal_font_size: TERMINAL_FONT_SIZE,
            terminal_option_as_meta: TERMINAL_OPTION_AS_META.into(),
            terminal_app: TERMINAL_APP.into(),
            test_board: None,
            board_url: None,
            board_writes: None,
            workflows_graph: true,
        }
    }
}

/// Your files' places on this Mac: the settings file, the app's folder (`~/Library/Application Support/Pointman Next`:
/// drafts, layouts, the offline copies, files kept by name, this Mac's device mark) and its caches
/// (`~/Library/Caches/Pointman Next`). Only the app's launch names them (`keep_in(yours())`, main.rs); with none named,
/// every place is a scratch folder in the temp folder, so a test, in any crate, never reads or writes a file of yours,
/// whatever `cfg(test)` says in the crate being built (VEL-150).
#[derive(Clone, Debug, PartialEq)]
pub struct Yours {
    pub settings: PathBuf,
    pub folder: PathBuf,
    pub caches: PathBuf,
    /// the workspace they're for, by its folder's name, when it isn't this Mac's first (MB-1226)
    pub board: Option<String>,
}

impl Yours {
    /// These places for a workspace: as they are for this Mac's first (None), else a folder of its own in each, under
    /// `boards`. The settings file is the app's, the same for all.
    pub fn of_board(self, board: Option<String>) -> Yours {
        let own = |p: PathBuf| match &board {
            Some(b) => p.join("boards").join(b),
            None => p,
        };
        Yours { folder: own(self.folder), caches: own(self.caches), settings: self.settings, board }
    }

    /// Where the workspace keeps `name` beside the settings file: its drafts, its layouts.
    pub fn kept(&self, name: &str) -> PathBuf {
        match &self.board {
            Some(b) => self.settings.with_file_name("boards").join(b).join(name),
            None => self.settings.with_file_name(name),
        }
    }
}

static NAMED: OnceLock<Yours> = OnceLock::new();

/// Your places as the app launches with them: the settings file is `POINTMAN_NEXT_SETTINGS` when it's set, else
/// `settings.toml` in the app's folder.
pub fn yours() -> Yours {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    let folder = home.join("Library/Application Support/Pointman Next");
    let settings = std::env::var("POINTMAN_NEXT_SETTINGS").map(PathBuf::from).unwrap_or_else(|_| folder.join("settings.toml"));
    Yours { settings, folder, caches: home.join("Library/Caches/Pointman Next"), board: None }
}

/// Names the places every reader and writer uses from now on, once, at launch before anything reads one.
pub fn keep_in(yours: Yours) {
    let _ = NAMED.set(yours);
}

/// With none named (a test): a scratch folder of this thread's, so one test's writes aren't another's.
fn scratch() -> PathBuf {
    let thread: String = format!("{:?}", std::thread::current().id()).chars().filter(char::is_ascii_digit).collect();
    std::env::temp_dir().join(format!("pointman-next-unlaunched-{}-{thread}", std::process::id()))
}

/// The settings file: the one the launch named; else a harness's own (`POINTMAN_NEXT_SETTINGS`); else the scratch one.
pub fn path() -> PathBuf {
    if let Some(y) = NAMED.get() {
        return y.settings.clone();
    }
    if let Ok(p) = std::env::var("POINTMAN_NEXT_SETTINGS") {
        return PathBuf::from(p);
    }
    scratch().join("settings.toml")
}

/// Where what the open workspace keeps beside the settings file is (its drafts, its layouts), by its name there.
pub fn kept(name: &str) -> PathBuf {
    NAMED.get().map(|y| y.kept(name)).unwrap_or_else(|| path().with_file_name(name))
}

/// The workspace the launch named the places for; None: this Mac's first, or none named.
pub fn board() -> Option<String> {
    NAMED.get().and_then(|y| y.board.clone())
}

/// The app's folder the launch named, else the scratch one.
pub fn folder() -> PathBuf {
    NAMED.get().map(|y| y.folder.clone()).unwrap_or_else(scratch)
}

/// The app's caches folder the launch named, else the scratch one's `Caches`.
pub fn caches() -> PathBuf {
    NAMED.get().map(|y| y.caches.clone()).unwrap_or_else(|| scratch().join("Caches"))
}

impl Settings {
    pub fn parse(text: &str) -> Settings {
        let mut s = Settings::default();
        let Ok(v) = toml::from_str::<toml::Value>(text) else { return s };
        if let Some(t) = v.get("theme").and_then(|t| t.as_str()) {
            s.theme = t.to_string();
        }
        if let Some(z) = v.get("zoom").and_then(|z| z.as_float().or_else(|| z.as_integer().map(|i| i as f64))) {
            s.zoom = crate::zoom::snap(z as f32);
        }
        match v.get("notifications") {
            Some(toml::Value::Boolean(on)) => s.notifications = if *on { "all" } else { "off" }.into(),
            Some(toml::Value::String(w)) => s.notifications = w.clone(),
            _ => {}
        }
        s.vim = v.get("compose").and_then(|c| c.get("vim")).and_then(|b| b.as_bool()).unwrap_or(false);
        s.warm_up = v.get("performance").and_then(|c| c.get("warm_up")).and_then(|b| b.as_bool()).unwrap_or(false);
        if let Some(t) = v.get("terminal") {
            s.terminal_font = t.get("font").and_then(|f| f.as_str()).map(str::trim).filter(|f| !f.is_empty()).map(str::to_string);
            if let Some(z) = t.get("font_size").and_then(|z| z.as_float().or_else(|| z.as_integer().map(|i| i as f64))) {
                s.terminal_font_size = (z as f32).clamp(6.0, 48.0);
            }
            match t.get("option_as_meta") {
                Some(toml::Value::Boolean(b)) => s.terminal_option_as_meta = if *b { "both" } else { "none" }.into(),
                Some(toml::Value::String(m)) if ["none", "left", "right", "both"].contains(&m.as_str()) => s.terminal_option_as_meta = m.clone(),
                _ => {}
            }
            if let Some(a) = t.get("app").and_then(|a| a.as_str()).map(str::trim).filter(|a| !a.is_empty()) {
                s.terminal_app = a.to_string();
            }
        }
        s.workflows_graph = v.get("workflows").and_then(|w| w.get("make_shows")).and_then(|m| m.as_str()) != Some("steps");
        s.test_board = v
            .get("test_board")
            .and_then(|t| t.get("url"))
            .and_then(|u| u.as_str())
            .map(str::trim)
            .filter(|u| !u.is_empty())
            .map(str::to_string);
        let board = |k: &str| {
            v.get("board").and_then(|b| b.get(k)).and_then(|u| u.as_str()).map(str::trim).filter(|u| !u.is_empty()).map(str::to_string)
        };
        s.board_url = board("url");
        s.board_writes = board("writes");
        s
    }

    pub fn load() -> Settings {
        Settings::load_from(&path())
    }

    pub fn load_from(p: &Path) -> Settings {
        std::fs::read_to_string(p).map(|t| Settings::parse(&t)).unwrap_or_default()
    }

    /// Writes `theme`, `zoom` or `notifications` into the file, keeping everything else in it (your
    /// comments). `value` is TOML: `"day"`, `1.25`, `false`.
    pub fn save_field(key: &str, value: &str) {
        let _ = edit(&path(), |text| Ok(with_field(text, key, value)));
    }

    pub fn mtime() -> Option<std::time::SystemTime> {
        std::fs::metadata(path()).and_then(|m| m.modified()).ok()
    }
}

/// `[window]`: the main window's frame (VEL-78), in points from the top left of its screen, as the window was last
/// left. `screen` is that screen's display UUID, and with `full_screen` the frame is the one full screen goes back to.
/// `x`/`y` and `screen` may be left out: a scratch file with only `width` and `height` opens the window at that size,
/// centred on the main screen (a still at a chosen size, without a resize).
#[derive(Clone, Debug, PartialEq)]
pub struct WindowFrame {
    pub x: Option<f32>,
    pub y: Option<f32>,
    pub width: f32,
    pub height: f32,
    pub screen: Option<String>,
    pub full_screen: bool,
}

impl WindowFrame {
    /// The file's `[window]`, or None: no table, or no positive `width` and `height` in it.
    pub fn parse(text: &str) -> Option<WindowFrame> {
        let v = toml::from_str::<toml::Value>(text).ok()?;
        let w = v.get("window")?;
        let num = |k: &str| w.get(k).and_then(|n| n.as_float().or_else(|| n.as_integer().map(|i| i as f64))).map(|n| n as f32).filter(|n| n.is_finite());
        let (width, height) = (num("width").filter(|n| *n > 0.)?, num("height").filter(|n| *n > 0.)?);
        // a place is both or neither
        let (x, y) = num("x").zip(num("y")).unzip();
        Some(WindowFrame {
            x,
            y,
            width,
            height,
            screen: w.get("screen").and_then(|s| s.as_str()).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string),
            full_screen: w.get("full_screen").and_then(|b| b.as_bool()).unwrap_or(false),
        })
    }

    pub fn load_from(p: &Path) -> Option<WindowFrame> {
        std::fs::read_to_string(p).ok().and_then(|t| WindowFrame::parse(&t))
    }

    /// `text` with its `[window]` table this frame (whole points), everything else as it was. A file that isn't TOML
    /// is left alone: the error says so.
    pub fn written(&self, text: &str) -> Result<String, String> {
        let mut doc: toml_edit::DocumentMut =
            text.parse().map_err(|e: toml_edit::TomlError| format!("the settings file isn't TOML: {}", e.message()))?;
        // the table where it is, with your comment over it (and dotted if you wrote it so); its keys are this frame's
        if !doc.get("window").is_some_and(|w| w.is_table()) {
            doc.insert("window", toml_edit::table());
        }
        let t = doc["window"].as_table_mut().ok_or("window in the settings file isn't a table")?;
        t.clear();
        let pt = |n: f32| toml_edit::value(n.round() as i64);
        if let (Some(x), Some(y)) = (self.x, self.y) {
            t.insert("x", pt(x));
            t.insert("y", pt(y));
        }
        t.insert("width", pt(self.width));
        t.insert("height", pt(self.height));
        if let Some(s) = &self.screen {
            t.insert("screen", toml_edit::value(s.as_str()));
        }
        t.insert("full_screen", toml_edit::value(self.full_screen));
        Ok(doc.to_string())
    }

    /// Writes this frame into the settings file at `p`, only when it isn't what the file has already (whole points),
    /// so a window that didn't move doesn't touch it.
    pub fn save_to(&self, p: &Path) -> Result<(), String> {
        if WindowFrame::load_from(p).as_ref() == Some(&self.whole()) {
            return Ok(());
        }
        edit(p, |text| self.written(text))
    }

    /// As it's written: whole points.
    pub fn whole(&self) -> WindowFrame {
        let (x, y) = self.x.zip(self.y).map(|(x, y)| (x.round(), y.round())).unzip();
        WindowFrame {
            x,
            y,
            width: self.width.round(),
            height: self.height.round(),
            ..self.clone()
        }
    }
}

/// Changes the settings file at `p` (made if missing) with `change`, which gets its text and gives the new text or
/// why not. Nothing is written when it says why not.
pub fn edit(p: &Path, change: impl FnOnce(&str) -> Result<String, String>) -> Result<(), String> {
    let text = std::fs::read_to_string(p).unwrap_or_default();
    let new = change(&text)?;
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    std::fs::write(p, new).map_err(|e| format!("{}: {e}", p.display()))
}

/// [`edit`], when there's something to change: None writes nothing.
pub fn edit_if(p: &Path, change: impl FnOnce(&str) -> Option<String>) -> Result<(), String> {
    match change(&std::fs::read_to_string(p).unwrap_or_default()) {
        Some(new) => edit(p, |_| Ok(new)),
        None => Ok(()),
    }
}

/// `text` with `key = value` among its top lines, everything else as it was.
pub fn with_field(text: &str, key: &str, value: &str) -> String {
    let line = format!("{key} = {value}");
    let mut done = false;
    let mut out: Vec<String> = vec![];
    let mut in_table = false;
    for l in text.lines() {
        if l.trim_start().starts_with('[') {
            in_table = true;
        }
        let t = l.trim_start();
        if !in_table && !done && (t.starts_with(&format!("{key} ")) || t.starts_with(&format!("{key}="))) {
            out.push(line.clone());
            done = true;
        } else {
            out.push(l.to_string());
        }
    }
    if !done {
        out.insert(0, line);
    }
    out.join("\n") + "\n"
}

/// `text` with `key = value` in its `[table]` (made if missing; `table.key = …` on a top line counts too), everything
/// else as it was: `[compose] vim = true`. `value` is TOML. A file that isn't TOML is left alone: the error says so.
pub fn with_table_field(text: &str, table: &str, key: &str, value: &str) -> Result<String, String> {
    let mut doc: toml_edit::DocumentMut =
        text.parse().map_err(|e: toml_edit::TomlError| format!("the settings file isn't TOML: {}", e.message()))?;
    let value: toml_edit::Value = value.parse().map_err(|_| format!("{value} isn't a TOML value"))?;
    if !doc.contains_key(table) {
        doc.insert(table, toml_edit::table());
    }
    let t = doc[table].as_table_like_mut().ok_or(format!("{table} in the settings file isn't a table"))?;
    t.insert(key, toml_edit::Item::Value(value));
    Ok(doc.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_theme_and_zoom_and_an_old_keys_table_changes_nothing() {
        let s = Settings::parse("theme = \"day\"\nzoom = 1.5\n[keys]\ngo.inbox = [\"opt+cmd+9\"]\n");
        assert_eq!(s.theme, "day");
        assert_eq!(s.zoom, 1.5);
        assert_eq!(s, Settings::parse("theme = \"day\"\nzoom = 1.5\n"), "your keys are core's (VEL-108)");
    }

    #[test]
    fn the_terminals_font_and_option_key() {
        let d = Settings::parse("");
        assert_eq!((d.terminal_font.as_deref(), d.terminal_font_size, d.terminal_option_as_meta.as_str()), (None, 13.0, "both"), "⌥ is Meta unless you say, as in the SwiftUI app");
        let s = Settings::parse("theme = \"day\"\n[terminal]\nfont = \"SF Mono\"\nfont_size = 15\noption_as_meta = \"left\"\n");
        assert_eq!((s.terminal_font.as_deref(), s.terminal_font_size, s.terminal_option_as_meta.as_str()), (Some("SF Mono"), 15.0, "left"));
        assert_eq!(Settings::parse("[terminal]\nfont_size = 400\noption_as_meta = true").terminal_font_size, 48.0);
        assert_eq!(Settings::parse("[terminal]\noption_as_meta = true").terminal_option_as_meta, "both");
        assert_eq!(Settings::parse("[terminal]\noption_as_meta = \"none\"").terminal_option_as_meta, "none", "composing is yours to ask for");
        assert_eq!(Settings::parse("[terminal]\noption_as_meta = false").terminal_option_as_meta, "none");
        assert_eq!(Settings::parse("[terminal]\noption_as_meta = \"sideways\"").terminal_option_as_meta, "both", "a value it doesn't know: the default");
    }

    #[test]
    fn terminals_open_in_pointmans_own_pane_unless_you_pick_an_app() {
        assert_eq!(Settings::parse("").terminal_app, "pointman");
        assert_eq!(Settings::parse("[terminal]\napp = \"ghostty\"\n").terminal_app, "ghostty");
        assert_eq!(Settings::parse("[terminal]\napp = \"  \"\n").terminal_app, "pointman", "blank: the pane");
        assert_eq!(Settings::parse("[terminal]\napp = 3\n").terminal_app, "pointman", "not a word: the pane");
        // set as Settings sets it, the rest of the file kept
        let text = with_table_field("# yours\n[terminal]\nfont_size = 15\n", "terminal", "app", "\"kitty\"").unwrap();
        let s = Settings::parse(&text);
        assert_eq!((s.terminal_app.as_str(), s.terminal_font_size), ("kitty", 15.0));
        assert!(text.starts_with("# yours"));
    }

    #[test]
    fn with_no_launch_the_settings_are_a_scratch_file_of_the_tests_own() {
        // no test here names a file (keep_in) or sets POINTMAN_NEXT_SETTINGS: as in any crate's tests
        let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
        let p = path();
        for place in [&p, &folder(), &caches()] {
            assert!(!place.starts_with(home.join("Library")) && place.starts_with(std::env::temp_dir()), "{place:?}");
        }
        assert_eq!(p.parent(), Some(folder().as_path()), "drafts and layouts beside the settings, in the folder");
        assert_ne!(std::thread::spawn(path).join().unwrap(), p, "another test's thread, another file");
        Settings::save_field("zoom", "1.5");
        assert_eq!(Settings::load().zoom, 1.5, "a test still reads what it wrote");
        let _ = std::fs::remove_dir_all(p.parent().unwrap());
    }

    #[test]
    fn notifications_are_all_unless_set_and_a_switch_still_reads() {
        assert_eq!(Settings::parse("").notifications, "all");
        assert_eq!(Settings::parse("notifications = false").notifications, "off");
        assert_eq!(Settings::parse("notifications = true").notifications, "all");
        let t = with_field("theme = \"day\"\n", "notifications", "\"decisions\"");
        assert_eq!(Settings::parse(&t).notifications, "decisions");
        assert_eq!(Settings::parse(&t).theme, "day");
    }

    #[test]
    fn edit_writes_only_what_it_may() {
        let dir = std::env::temp_dir().join(format!("next-theme-edit-{}", std::process::id()));
        let p = dir.join("settings.toml");
        edit(&p, |t| Ok(with_field(t, "theme", "\"dusk\""))).unwrap();
        assert_eq!(Settings::load_from(&p).theme, "dusk");
        assert!(edit(&p, |_| Err("no".into())).is_err());
        assert_eq!(Settings::load_from(&p).theme, "dusk");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_warm_up_is_off_unless_true() {
        assert!(!Settings::parse("").warm_up);
        assert!(!Settings::parse("[performance]\nwarm_up = false").warm_up);
        assert!(Settings::parse("[performance]\nwarm_up = true").warm_up);
    }

    #[test]
    fn vim_keys_are_off_unless_true_and_written_in_their_table() {
        assert!(!Settings::parse("").vim);
        assert!(Settings::parse("[compose]\nvim = true").vim);
        assert!(Settings::parse("compose.vim = true\nzoom = 1.25").vim);
        assert!(!Settings::parse("[compose]\nvim = \"yes\"").vim);
        let t = with_table_field("# mine\nzoom = 1.5\n[keys]\ngo.inbox = [\"opt+cmd+9\"]\n", "compose", "vim", "true").unwrap();
        let s = Settings::parse(&t);
        assert!(s.vim, "{t}");
        assert_eq!(s.zoom, 1.5);
        assert!(t.contains("# mine") && t.contains("go.inbox"), "the rest kept as written: {t}");
        let t = with_table_field(&t, "compose", "vim", "false").unwrap();
        assert!(!Settings::parse(&t).vim);
        assert_eq!(t.matches("vim").count(), 1, "said once: {t}");
        let t = with_table_field("compose.vim = true\n", "compose", "vim", "false").unwrap();
        assert!(!Settings::parse(&t).vim, "a dotted key is the same setting: {t}");
        assert!(with_table_field("not toml [", "compose", "vim", "true").is_err());
    }

    #[test]
    fn the_workflow_editor_shows_the_graph_unless_steps_is_kept() {
        assert!(Settings::parse("").workflows_graph, "the graph, as the Mac app's default");
        assert!(!Settings::parse("[workflows]\nmake_shows = \"steps\"").workflows_graph);
        assert!(Settings::parse("[workflows]\nmake_shows = \"graph\"").workflows_graph);
        let kept = with_table_field("theme = \"day\"\n", "workflows", "make_shows", "\"steps\"").unwrap();
        assert!(!Settings::parse(&kept).workflows_graph && Settings::parse(&kept).theme == "day", "written, the rest kept: {kept}");
    }

    #[test]
    fn a_test_board_is_off_unless_its_url_is_set() {
        assert_eq!(Settings::parse("").test_board, None);
        assert_eq!(Settings::default().test_board, None);
        let s = Settings::parse("theme = \"day\"\n[test_board]\nurl = \" https://test.pointman.network \"\n");
        assert_eq!(s.test_board.as_deref(), Some("https://test.pointman.network"));
        assert_eq!(s.theme, "day");
        assert_eq!(Settings::parse("test_board.url = \"http://127.0.0.1:7777\"").test_board.as_deref(), Some("http://127.0.0.1:7777"), "a dotted key too");
        assert_eq!(Settings::parse("[test_board]\nurl = \"\"").test_board, None, "empty is off");
        assert_eq!(Settings::parse("[test_board]\nurl = 1").test_board, None, "not words: off");
        assert_eq!(Settings::parse("test_board = \"https://test.pointman.network\"").test_board, None, "only its table's url");
        // whatever it names is next-live's to allow or refuse: read as written here
        assert_eq!(Settings::parse("[test_board]\nurl = \"https://delta.pointman.network\"").test_board.as_deref(), Some("https://delta.pointman.network"));
    }

    /// MB-1226: this Mac's first workspace keeps its files where they were; another has a folder of its own in each place
    #[test]
    fn a_workspaces_files_are_its_own_and_the_firsts_stay_where_they_were() {
        let yours = Yours { settings: "/n/settings.toml".into(), folder: "/n".into(), caches: "/c".into(), board: None };
        assert_eq!(yours.clone().of_board(None), yours);
        assert_eq!(yours.kept("drafts.json"), Path::new("/n/drafts.json"));
        let lan = yours.clone().of_board(Some("192.168.1.20".into()));
        assert_eq!(lan.settings, yours.settings, "one settings file for all");
        assert_eq!(lan.kept("drafts.json"), Path::new("/n/boards/192.168.1.20/drafts.json"));
        assert_eq!((lan.folder.as_path(), lan.caches.as_path()), (Path::new("/n/boards/192.168.1.20"), Path::new("/c/boards/192.168.1.20")));
    }

    /// VEL-44: `[board]` names the board Next opens and the one thread it may write in; no writes thread: read-only.
    #[test]
    fn the_board_and_its_writes_thread_are_read_as_written_and_writes_are_off_unless_named() {
        let d = Settings::default();
        assert_eq!((d.board_url, d.board_writes), (None, None));
        let s = Settings::parse("[board]\nurl = \" https://delta.pointman.network \"\n");
        assert_eq!(s.board_url.as_deref(), Some("https://delta.pointman.network"));
        assert_eq!(s.board_writes, None, "no writes thread: read-only");
        let s = Settings::parse("[board]\nurl = \"https://delta.pointman.network\"\nwrites = \"ch_42\"\n");
        assert_eq!(s.board_writes.as_deref(), Some("ch_42"));
        assert_eq!(Settings::parse("[board]\nwrites = \"  \"").board_writes, None, "empty: read-only");
        assert_eq!(Settings::parse("[board]\nwrites = 1").board_writes, None, "not words: read-only");
    }

    /// VEL-78: the main window's frame is its own table, written whole, the rest of the file kept; it's not a setting
    /// the app takes while it runs, so writing it changes nothing in `Settings`.
    #[test]
    fn the_window_frame_is_kept_in_its_table_and_the_rest_of_the_file_stays() {
        assert_eq!(WindowFrame::parse(""), None, "first launch: none");
        let f = WindowFrame { x: Some(120.4), y: Some(64.), width: 1100.6, height: 760., screen: Some("37D8832A-2D66-02CA-B9F7-8F30A301B230".into()), full_screen: false };
        let before = "# mine\ntheme = \"day\"\n[keys]\ngo.inbox = [\"opt+cmd+9\"]\n";
        let t = f.written(before).unwrap();
        assert_eq!(WindowFrame::parse(&t), Some(f.whole()), "{t}");
        assert_eq!(f.whole().x, Some(120.), "whole points: {t}");
        assert_eq!(Settings::parse(&t), Settings::parse(before), "nothing else changed: {t}");
        assert!(t.contains("# mine"), "{t}");
        // full screen, written over the old frame: said once
        let full = WindowFrame { full_screen: true, width: 900., ..f.clone() };
        let t = full.written(&t).unwrap();
        assert_eq!(WindowFrame::parse(&t), Some(full.whole()));
        assert_eq!(t.matches("[window]").count(), 1, "{t}");
        // your comment over the table stays, and a dotted table stays dotted
        let t = f.written("theme = \"night\"\n# mine\n[window]\nwidth = 820\nheight = 600\n").unwrap();
        assert!(t.contains("# mine\n[window]"), "{t}");
        let t = f.written("window.width = 820\nwindow.height = 600\nzoom = 1.5\n").unwrap();
        assert_eq!((WindowFrame::parse(&t), Settings::parse(&t).zoom), (Some(f.whole()), 1.5), "{t}");
        let t = f.written("window = { width = 820, height = 600 }\n").unwrap();
        assert_eq!(WindowFrame::parse(&t), Some(f.whole()), "an inline table is written as a table: {t}");
        // a scratch file's size alone: no place, no screen
        let only = WindowFrame::parse("[window]\nwidth = 820\nheight = 600\n").unwrap();
        assert_eq!((only.x, only.y, only.width, only.height, only.screen, only.full_screen), (None, None, 820., 600., None, false));
        assert_eq!(WindowFrame::parse("window.width = 820\nwindow.height = 600.5").map(|f| f.height), Some(600.5), "a dotted key too");
        assert_eq!(WindowFrame::parse("[window]\nx = 10\nwidth = 820\nheight = 600").map(|f| f.x), Some(None), "a place is both or neither");
        for bad in ["[window]\nwidth = 820", "[window]\nwidth = 0\nheight = 600", "[window]\nwidth = \"wide\"\nheight = 600", "window = 3", "not toml ["] {
            assert_eq!(WindowFrame::parse(bad), None, "{bad:?}");
        }
        assert!(f.written("not toml [").is_err(), "a file that isn't TOML is left alone");
    }

    #[test]
    fn a_frame_that_didnt_change_doesnt_touch_the_file() {
        let dir = std::env::temp_dir().join(format!("next-theme-frame-{}", std::process::id()));
        let p = dir.join("settings.toml");
        let f = WindowFrame { x: Some(40.), y: Some(50.), width: 1280., height: 800., screen: None, full_screen: false };
        f.save_to(&p).unwrap();
        assert_eq!(WindowFrame::load_from(&p), Some(f.clone()), "made with the file");
        let mtime = || std::fs::metadata(&p).and_then(|m| m.modified()).unwrap();
        let first = mtime();
        std::thread::sleep(std::time::Duration::from_millis(20));
        WindowFrame { x: Some(40.2), ..f.clone() }.save_to(&p).unwrap();
        assert_eq!(mtime(), first, "the same in whole points: not written");
        WindowFrame { width: 1300., ..f.clone() }.save_to(&p).unwrap();
        assert_eq!(WindowFrame::load_from(&p).map(|f| f.width), Some(1300.));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn bad_files_are_the_defaults() {
        assert_eq!(Settings::parse("not toml ["), Settings::default());
        assert_eq!(Settings::parse("zoom = 9").zoom, 2.0);
    }
}
