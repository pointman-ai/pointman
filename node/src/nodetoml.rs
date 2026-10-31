//! node.toml, this machine's own settings (`~/.config/pointman/node.toml`; `node.*` on the command line,
//! `pointman config set node.<key>`): `keep_awake` (awake.rs, MB-577) and the disk's two lines (health/disk.rs,
//! MB-746). It's read whole each time it's looked at, and written whole, each key with its notes, so setting one
//! keeps the others. A key it doesn't know is an error, so a typo isn't quietly a default.

use std::path::{Path, PathBuf};

use serde::Deserialize;

pub const FILE: &str = "node.toml";

/// `$XDG_CONFIG_HOME/pointman/node.toml`, else `~/.config/pointman/node.toml`.
pub fn path() -> PathBuf {
    crate::config::config_dir().join(FILE)
}

/// node.toml as the node reads it: None is a key left at its default.
#[derive(Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct NodeToml {
    #[serde(default)]
    pub keep_awake: Option<bool>,
    #[serde(default)]
    pub disk_warn_gb: Option<f64>,
    #[serde(default)]
    pub disk_fail_gb: Option<f64>,
}

/// One of its keys, as `pointman config` lists it and the file's notes say it.
pub struct Key {
    pub name: &'static str,
    /// `bool` or `number`.
    pub kind: &'static str,
    pub default: &'static str,
    pub takes: &'static str,
    /// The notes above its line in the file, each line of them.
    pub notes: &'static [&'static str],
}

pub const KEYS: [Key; 3] = [
    Key {
        name: "keep_awake",
        kind: "bool",
        default: "false",
        takes: "true or false",
        notes: &[
            "Keep this Mac from sleeping while it's idle, as `caffeinate -i` does, for as long as the node runs, so",
            "its jobs don't wait for it to wake. The display still sleeps; closing the lid still does. Only a Mac.",
        ],
    },
    Key {
        name: "disk_warn_gb",
        kind: "number",
        default: "50",
        takes: "GB, 0 or more",
        notes: &[
            "Under this much room left on home's disk, a Needs you card for this machine's person, which names",
            "the folders that grew most (node health's `disk`). It clears 2 GB over it.",
        ],
    },
    Key {
        name: "disk_fail_gb",
        kind: "number",
        default: "20",
        takes: "GB, 0 or more",
        notes: &["Under this much room left on home's disk, node health's `disk` part fails."],
    },
];

/// The key called `name`.
pub fn key(name: &str) -> Option<&'static Key> {
    KEYS.iter().find(|k| k.name == name)
}

/// A disk line a person may set: GB, from 0 up (a nan or a negative written by hand isn't one).
fn valid_gb(g: f64) -> bool {
    g.is_finite() && (0.0..=100_000.0).contains(&g)
}

/// What node.toml says: every key at its default with no file, why when it can't be read or a value is wrong.
pub fn read(file: &Path) -> Result<NodeToml, String> {
    let text = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(NodeToml::default()),
        Err(e) => return Err(format!("{}: {e}", tilde(file))),
    };
    let t = toml::from_str::<NodeToml>(&text).map_err(|e| format!("{}: {}", tilde(file), e.message()))?;
    for (name, v) in [("disk_warn_gb", t.disk_warn_gb), ("disk_fail_gb", t.disk_fail_gb)] {
        if let Some(v) = v.filter(|g| !valid_gb(*g)) {
            return Err(format!("{}: {name} = {v}: it takes GB, 0 or more", tilde(file)));
        }
    }
    Ok(t)
}

/// A number as the file has it: `30`, `7.5`.
fn number(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

impl NodeToml {
    /// A key's value as the file would have it, or None at its default.
    pub fn get(&self, name: &str) -> Option<String> {
        match name {
            "keep_awake" => self.keep_awake.map(|v| v.to_string()),
            "disk_warn_gb" => self.disk_warn_gb.map(number),
            "disk_fail_gb" => self.disk_fail_gb.map(number),
            _ => None,
        }
    }

    /// Sets a key from what was typed, checked; None puts it back at its default.
    pub fn set(&mut self, name: &str, value: Option<&str>) -> Result<(), String> {
        let gb = |v: &str| -> Result<f64, String> {
            v.trim()
                .parse::<f64>()
                .ok()
                .filter(|g| valid_gb(*g))
                .ok_or_else(|| format!("node.{name} takes GB, a number from 0 up, not {v:?}"))
        };
        match name {
            "keep_awake" => {
                self.keep_awake = match value.map(|v| v.trim().to_ascii_lowercase()) {
                    None => None,
                    Some(v) => Some(match v.as_str() {
                        "true" | "on" | "yes" | "1" => true,
                        "false" | "off" | "no" | "0" => false,
                        _ => return Err(format!("node.{name} takes true or false, not {v:?}")),
                    }),
                }
            }
            "disk_warn_gb" => self.disk_warn_gb = value.map(gb).transpose()?,
            "disk_fail_gb" => self.disk_fail_gb = value.map(gb).transpose()?,
            _ => return Err(format!("node.{name} isn't one of this machine's settings")),
        }
        Ok(())
    }
}

/// Writes node.toml whole: each key with its notes, those at their default commented out, as app.toml is.
pub fn write(file: &Path, t: &NodeToml) -> Result<(), String> {
    let mut text = String::from(
        "# This machine's node settings: `pointman config set node.<key>` changes one, `unset` puts it back. The\n\
         # node looks at this file every 2 s, and the disk's lines at each reading of it (every minute).\n",
    );
    for k in &KEYS {
        text.push('\n');
        for n in k.notes {
            text += &format!("# {n}\n");
        }
        text += &format!("#   takes:   {}\n#   default: {}\n", k.takes, k.default);
        text += &match t.get(k.name) {
            Some(v) => format!("{} = {v}\n", k.name),
            None => format!("# {} = {}\n", k.name, k.default),
        };
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", tilde(dir)))?;
    }
    std::fs::write(file, text).map_err(|e| format!("{}: {e}", tilde(file)))
}

/// Sets (or with None, unsets) one key, keeping the rest of the file's. A file that can't be read is written
/// again from its defaults, as the node reads it as if it were.
pub fn put(file: &Path, name: &str, value: Option<&str>) -> Result<NodeToml, String> {
    let mut t = read(file).unwrap_or_default();
    t.set(name, value)?;
    write(file, &t)?;
    Ok(t)
}

fn tilde(p: &Path) -> String {
    crate::health::common::tilde(p, &crate::config::home())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pm-nodetoml-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.join(FILE)
    }

    #[test]
    fn each_key_is_set_and_unset_without_losing_the_others() {
        let f = scratch("keys");
        assert_eq!(read(&f), Ok(NodeToml::default()), "no file: every default");
        put(&f, "disk_warn_gb", Some("30")).unwrap();
        put(&f, "keep_awake", Some("on")).unwrap();
        let t = put(&f, "disk_fail_gb", Some(" 7.5 ")).unwrap();
        assert_eq!(t, NodeToml { keep_awake: Some(true), disk_warn_gb: Some(30.0), disk_fail_gb: Some(7.5) });
        assert_eq!(read(&f), Ok(t));
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(text.contains("#   default: false\nkeep_awake = true\n"), "{text}");
        assert!(text.contains("#   takes:   GB, 0 or more\n#   default: 50\ndisk_warn_gb = 30\n"), "{text}");
        assert!(text.contains("\ndisk_fail_gb = 7.5\n"), "{text}");
        let t = put(&f, "disk_warn_gb", None).unwrap();
        assert_eq!(t, NodeToml { keep_awake: Some(true), disk_warn_gb: None, disk_fail_gb: Some(7.5) });
        assert!(std::fs::read_to_string(&f).unwrap().contains("\n# disk_warn_gb = 50\n"));
        // a whole number by hand is a number too
        std::fs::write(&f, "disk_fail_gb = 12\n").unwrap();
        assert_eq!(read(&f).unwrap().disk_fail_gb, Some(12.0));
    }

    #[test]
    fn what_isn_t_a_setting_or_its_kind_is_refused() {
        let f = scratch("wrong");
        assert_eq!(
            put(&f, "disk_warn_gb", Some("lots")),
            Err("node.disk_warn_gb takes GB, a number from 0 up, not \"lots\"".into())
        );
        assert!(put(&f, "disk_fail_gb", Some("-1")).is_err());
        assert!(put(&f, "keep_awake", Some("maybe")).unwrap_err().contains("true or false"));
        assert!(put(&f, "disk", Some("1")).unwrap_err().contains("isn't one of this machine's settings"));
        assert!(!f.exists(), "nothing written for a refusal");
        std::fs::write(&f, "disk_warn = 30\n").unwrap();
        assert!(read(&f).unwrap_err().contains("unknown field `disk_warn`"));
        std::fs::write(&f, "disk_warn_gb = \"30\"\n").unwrap();
        assert!(read(&f).unwrap_err().contains("node.toml"));
        // checked when read, as when set
        std::fs::write(&f, "disk_warn_gb = nan\n").unwrap();
        assert!(read(&f).unwrap_err().ends_with("disk_warn_gb = NaN: it takes GB, 0 or more"));
        std::fs::write(&f, "disk_fail_gb = -5\n").unwrap();
        assert!(read(&f).unwrap_err().ends_with("disk_fail_gb = -5: it takes GB, 0 or more"));
    }
}
