//! Part-written replies, kept wherever you type until they're sent (the Mac's Drafts.swift): one per place
//! ("thread-217", "thread-217-side-post_9"), on this device, so leaving the thread, switching windows or quitting
//! loses nothing. Sending empties the box, which clears its draft; drafts untouched for 30 days go.

use std::collections::BTreeMap;
use std::path::PathBuf;

pub const KEEP_FOR: i64 = 30 * 86_400;

/// where a reply box's draft is kept: its thread, and the side thread's root post when it's a side thread's box
pub fn place(thread: &str, side: Option<&str>) -> String {
    match side {
        Some(root) => format!("thread-{thread}-side-{root}"),
        None => format!("thread-{thread}"),
    }
}

/// `/secrets add NAME value`, pasted whole: the box seals it at once and never keeps it (the Mac's SecretCommand)
pub fn holds_secret(text: &str) -> bool {
    let mut w = text.trim_start().split_whitespace();
    w.next() == Some("/secrets") && w.next() == Some("add") && w.next().is_some() && w.next().is_some()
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
        d.save("/secrets add TOKEN", "a", 5);
        assert_eq!(d.text("a"), "/secrets add TOKEN", "the command without its value is only text");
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
