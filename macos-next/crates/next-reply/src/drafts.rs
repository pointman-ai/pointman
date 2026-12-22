//! Part-written replies, kept wherever you type until they're sent (the Mac's Drafts.swift): one per place
//! ("thread-217", "thread-217-side-post_9"), on this device, so leaving the thread, switching windows or quitting
//! loses nothing. Sending empties the box, which clears its draft; drafts untouched for 30 days go.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::OnceLock;

pub const KEEP_FOR: i64 = 30 * 86_400;

/// The drafts file the app's launch names (main.rs). A box made with none named keeps its drafts in memory: a test, in
/// any crate, never reads or writes your drafts without having to ask for that (VEL-148: one test's typing came back
/// in the next run's box).
static FILE: OnceLock<PathBuf> = OnceLock::new();

/// Names the file every reply box keeps its drafts in from now on, once, at launch before the first window.
pub fn keep_in(path: PathBuf) {
    let _ = FILE.set(path);
}

/// where a reply box's draft is kept: its thread, and the side thread's root post when it's a side thread's box
pub fn place(thread: &str, side: Option<&str>) -> String {
    match side {
        Some(root) => format!("thread-{thread}-side-{root}"),
        None => format!("thread-{thread}"),
    }
}

/// `/secrets add NAME value`, pasted whole: the box seals it at once and never keeps it (the Mac's SecretCommand), in
/// any case and spacing, as `secret_add` reads it (sheepgpt [80867]: a case-sensitive guard let one into drafts.json)
pub fn holds_secret(text: &str) -> bool {
    secret_add(text).is_some_and(|(_, value)| value.is_some())
}

/// MB-1190: a core from before command cards turns a form's verb down as only the app's to open ("Open /gdrive add in
/// the app to fill in its Google account"): the form then opens without a card, as it did before.
pub fn older_core(why: &str) -> bool {
    why.contains("Open /") && why.contains(" in the app to fill in ")
}

/// `/secrets add NAME [value]` (VEL-205): its name, and the value when one follows it, for the store form. None for
/// anything else, and for the exact pointer a store posts (`/secrets add NAME pointman://secret/NAME`), which is core's.
pub fn secret_add(text: &str) -> Option<(String, Option<String>)> {
    // the first word of `s` and what's after it
    fn word(s: &str) -> Option<(&str, &str)> {
        let s = s.trim_start();
        let end = s.find(char::is_whitespace).unwrap_or(s.len());
        (end > 0).then(|| (&s[..end], &s[end..]))
    }
    let (cmd, rest) = word(text)?;
    let (verb, rest) = word(rest)?;
    if !cmd.eq_ignore_ascii_case("/secrets") || !verb.eq_ignore_ascii_case("add") {
        return None;
    }
    let (name, rest) = word(rest)?;
    let value = rest.trim();
    // only the exact pointer for this name is core's: anything more is a value (sheepgpt [80870])
    if value.strip_prefix("pointman://secret/") == Some(name) {
        return None;
    }
    Some((name.to_string(), (!value.is_empty()).then(|| value.to_string())))
}

#[derive(Default)]
pub struct Drafts {
    path: Option<PathBuf>,
    /// place → (text, when it was last kept, in epoch seconds)
    kept: BTreeMap<String, (String, i64)>,
}

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

impl Drafts {
    /// kept in memory only (tests, a demo that mustn't touch your drafts)
    pub fn in_memory() -> Drafts {
        Drafts::default()
    }

    /// kept in a file next to the settings: `drafts.json`
    pub fn default_path() -> PathBuf {
        next_theme::settings::path().with_file_name("drafts.json")
    }

    /// The file the launch named (`keep_in`), read; in memory only when it named none (tests).
    pub fn for_launch() -> Drafts {
        FILE.get().map(|p| Drafts::load(p.clone())).unwrap_or_default()
    }

    pub fn load(path: PathBuf) -> Drafts {
        let mut d = Drafts { path: Some(path.clone()), kept: BTreeMap::new() };
        if let Ok(text) = std::fs::read_to_string(&path)
            && let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(&text)
        {
            for (k, v) in map {
                if let (Some(t), Some(at)) = (v.get("text").and_then(|t| t.as_str()), v.get("at").and_then(|a| a.as_i64())) {
                    d.kept.insert(k, (t.to_string(), at));
                }
            }
        }
        d.purge(now());
        d
    }

    /// drops what's been left for 30 days
    pub fn purge(&mut self, now: i64) {
        self.kept.retain(|_, (_, at)| *at > now - KEEP_FOR);
    }

    /// the draft kept for a place, or ""
    pub fn text(&self, place: &str) -> String {
        self.kept.get(place).map(|(t, _)| t.clone()).unwrap_or_default()
    }

    pub fn places(&self) -> Vec<&String> {
        self.kept.keys().collect()
    }

    /// Keeps what's typed for a place; empty forgets it, and so does a secret's value.
    pub fn save(&mut self, text: &str, place: &str, now: i64) {
        if text.trim().is_empty() || holds_secret(text) {
            if self.kept.remove(place).is_none() {
                return;
            }
        } else {
            self.kept.insert(place.to_string(), (text.to_string(), now));
        }
        self.write();
    }

    fn write(&self) {
        let Some(path) = &self.path else { return };
        let map: serde_json::Map<String, serde_json::Value> =
            self.kept.iter().map(|(k, (t, at))| (k.clone(), serde_json::json!({"text": t, "at": at}))).collect();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, serde_json::Value::Object(map).to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_draft_is_kept_per_place_and_empty_forgets_it() {
        let mut d = Drafts::in_memory();
        d.save("half a thought", &place("217", None), 1000);
        d.save("an aside", &place("217", Some("post_9")), 1000);
        assert_eq!(d.text("thread-217"), "half a thought");
        assert_eq!(d.text("thread-217-side-post_9"), "an aside");
        assert_eq!(d.text("thread-218"), "");
        d.save("  \n", "thread-217", 1001);
        assert_eq!(d.text("thread-217"), "");
        assert_eq!(d.places().len(), 1);
    }

    #[test]
    fn old_drafts_go_after_thirty_days() {
        let mut d = Drafts::in_memory();
        d.save("old", "a", 0);
        d.save("new", "b", 29 * 86_400);
        d.purge(31 * 86_400);
        assert_eq!((d.text("a"), d.text("b")), ("".into(), "new".into()));
    }

    #[test]
    fn a_secrets_value_is_never_kept() {
        let mut d = Drafts::in_memory();
        d.save("/secrets add TOKEN abc123", "a", 5);
        assert_eq!(d.text("a"), "");
        // any case and spacing: never kept (sheepgpt [80867])
        d.save("/Secrets  ADD TOKEN abc123", "a", 5);
        assert_eq!(d.text("a"), "", "a value typed in any case is never kept");
        d.save("/secrets add TOKEN", "a", 5);
        assert_eq!(d.text("a"), "/secrets add TOKEN", "the command without its value is only text");
    }

    /// No launch here: a box's drafts have no file, so nothing typed in a test reaches yours.
    #[test]
    fn with_no_launch_drafts_have_no_file() {
        assert!(FILE.get().is_none(), "no test names a drafts file");
        let mut d = Drafts::for_launch();
        assert_eq!(d.path, None);
        d.save("typed in a test", "thread-1", now());
        assert_eq!(d.text("thread-1"), "typed in a test", "kept, in memory");
    }

    #[test]
    fn drafts_survive_a_restart() {
        let dir = std::env::temp_dir().join(format!("next-reply-drafts-{}", std::process::id()));
        let path = dir.join("drafts.json");
        let _ = std::fs::remove_dir_all(&dir);
        let mut d = Drafts::load(path.clone());
        d.save("still here", "thread-1", now());
        let again = Drafts::load(path);
        assert_eq!(again.text("thread-1"), "still here");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
