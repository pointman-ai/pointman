//! The app's own settings, a TOML file: `theme` (a theme's id, or "automatic"), `zoom` (a fraction, 0.5-2.0) and
//! `[keys]`, where an action's id is a list of keys: `go.inbox = ["opt+cmd+9"]` or `"go.inbox" = [...]`.
//! The app looks at the file every couple of seconds and takes what changed, so a remap needs no restart.
//! Later this is core's `app.toml` through the client; the shape (`app.keys.<id>`) is the same.

use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub theme: String,
    pub zoom: f32,
    pub keys: HashMap<String, Vec<String>>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { theme: "automatic".into(), zoom: 1.0, keys: HashMap::new() }
    }
}

pub fn path() -> PathBuf {
    if let Ok(p) = std::env::var("POINTMAN_NEXT_SETTINGS") {
        return PathBuf::from(p);
    }
    let home = std::env::var("HOME").unwrap_or_default();
    PathBuf::from(home).join("Library/Application Support/Pointman Next/settings.toml")
}

fn flatten(prefix: &str, v: &toml::Value, out: &mut HashMap<String, Vec<String>>) {
    match v {
        toml::Value::Table(t) => {
            for (k, v) in t {
                let name = if prefix.is_empty() { k.clone() } else { format!("{prefix}.{k}") };
                flatten(&name, v, out);
            }
        }
        toml::Value::Array(a) => {
            out.insert(prefix.to_string(), a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect());
        }
        toml::Value::String(s) => {
            out.insert(prefix.to_string(), vec![s.clone()]);
        }
        _ => {}
    }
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
        if let Some(k) = v.get("keys") {
            flatten("", k, &mut s.keys);
        }
        s
    }

    pub fn load() -> Settings {
        std::fs::read_to_string(path()).map(|t| Settings::parse(&t)).unwrap_or_default()
    }

    /// Writes `theme` and `zoom` into the file, keeping everything else in it (your keys, your comments).
    pub fn save_field(key: &str, value: &str) {
        let p = path();
        let text = std::fs::read_to_string(&p).unwrap_or_default();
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
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(&p, out.join("\n") + "\n");
    }

    pub fn mtime() -> Option<std::time::SystemTime> {
        std::fs::metadata(path()).and_then(|m| m.modified()).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_theme_zoom_and_keys_either_way() {
        let s = Settings::parse(
            "theme = \"day\"\nzoom = 1.5\n[keys]\ngo.inbox = [\"opt+cmd+9\"]\n\"go.search\" = [\"cmd+f\"]\n[keys.thread]\nreply = [\"cmd+r\"]\n",
        );
        assert_eq!(s.theme, "day");
        assert_eq!(s.zoom, 1.5);
        assert_eq!(s.keys["go.inbox"], vec!["opt+cmd+9"]);
        assert_eq!(s.keys["go.search"], vec!["cmd+f"]);
        assert_eq!(s.keys["thread.reply"], vec!["cmd+r"]);
    }

    #[test]
    fn bad_files_are_the_defaults() {
        assert_eq!(Settings::parse("not toml ["), Settings::default());
        assert_eq!(Settings::parse("zoom = 9").zoom, 2.0);
    }
}
