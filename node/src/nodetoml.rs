//! node.toml, this machine's own settings (`~/.config/pointman/node.toml`; `node.*` on the command line,
//! `pointman config set node.<key>`): `keep_awake` (awake.rs, MB-577) and the disk's two lines (health/disk.rs,
//! MB-746). Its keys are NodeSettings's (proto/pointman/v1/node_settings.proto, MB-780): each one's name, kind,
//! default, limits and notes come from that message's descriptor ([`keys`]), and [`NodeToml`] has a field for each,
//! which a test holds it to. It's read whole each time it's looked at, and written whole, each key with its notes,
//! so setting one keeps the others. A key it doesn't know is an error, so a typo isn't quietly a default.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use buffa::ExtensionSet;
use buffa_descriptor::generated::descriptor::field_descriptor_proto::Type;
use buffa_descriptor::{ReflectMessage, Value as Reflected};
use serde::{Deserialize, Serialize};

use crate::cli::doors;
use crate::types::pointman::v1::__buffa::ext;

pub const FILE: &str = "node.toml";

/// Where node.toml's keys are defined: NodeSettings, in this file of proto/.
const PROTO: &str = "pointman/v1/node_settings.proto";
const MESSAGE: &str = "NodeSettings";

/// `$XDG_CONFIG_HOME/pointman/node.toml`, else `~/.config/pointman/node.toml`.
pub fn path() -> PathBuf {
    crate::config::config_dir().join(FILE)
}

/// node.toml as the node reads it: None is a key left at its default. A field for each of NodeSettings's, by its
/// name and of its kind.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct NodeToml {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_awake: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_warn_gb: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_fail_gb: Option<f64>,
}

/// One of its keys, as `pointman config` lists it and the file's notes say it: a field of NodeSettings.
pub struct Key {
    pub name: String,
    /// `bool` or `number`.
    pub kind: &'static str,
    /// Its `(pointman.v1.setting).default`.
    pub default: String,
    /// What it takes, in words: `true or false`, `GB, 0 or more`.
    pub takes: String,
    /// The notes above its line in the file, each line of them: its field's comment.
    pub notes: Vec<String>,
    /// A number's least and greatest (buf.validate's `gte` and `lte`), and whether it must be finite.
    pub min: Option<f64>,
    pub max: Option<f64>,
    finite: bool,
    /// A number's unit, from its name: `…_gb` is in GB.
    unit: Option<&'static str>,
}

/// node.toml's keys: NodeSettings's fields in their order, read once from the descriptors built in (types.rs).
pub fn keys() -> &'static [Key] {
    static KEYS: OnceLock<Vec<Key>> = OnceLock::new();
    KEYS.get_or_init(|| {
        let pool = crate::types::pool();
        let file = pool.file_by_name(PROTO).unwrap_or_else(|| panic!("{PROTO} is built in"));
        let (at, msg) = file
            .message_type
            .iter()
            .enumerate()
            .find(|(_, m)| m.name.as_deref() == Some(MESSAGE))
            .unwrap_or_else(|| panic!("{PROTO} has {MESSAGE}"));
        let notes = |i: usize| -> Vec<String> {
            let path = [4, at as i32, 2, i as i32];
            let comment = file.source_code_info.location.iter().find(|l| l.path == path);
            comment
                .and_then(|l| l.leading_comments.as_deref())
                .map(|c| c.lines().map(|l| l.strip_prefix(' ').unwrap_or(l).trim_end().to_string()).collect())
                .unwrap_or_default()
        };
        msg.field
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let name = f.name.clone().unwrap_or_default();
                let options = f.options.as_option();
                let default = options.and_then(|o| o.extension(&ext::SETTING)).map(|s| s.default).unwrap_or_default();
                let (kind, unit) = match f.r#type {
                    Some(Type::TYPE_BOOL) => ("bool", None),
                    Some(Type::TYPE_DOUBLE) => ("number", name.ends_with("_gb").then_some("GB")),
                    _ => panic!("node.toml's {name}: a bool or a double, as the reader takes"),
                };
                let rules = options.and_then(|o| doors::option(pool, o, "buf.validate.field"));
                let (min, max, finite) = limits(&name, rules);
                let takes = takes(kind, unit, min, max);
                Key { notes: notes(i), name, kind, default, takes, min, max, finite, unit }
            })
            .collect()
    })
}

/// A number's buf.validate rules (`double`: `gte`, `lte`, `finite`); another is refused here, so it's read first.
fn limits(name: &str, rules: Option<Reflected>) -> (Option<f64>, Option<f64>, bool) {
    let Some(Reflected::Message(rules)) = rules else { return (None, None, false) };
    let Some(Reflected::Message(double)) = doors::get(&rules, "double") else {
        panic!("node.toml's {name}: its rules are a double's, as the reader takes")
    };
    let (mut min, mut max, mut finite) = (None, None, false);
    for f in double.message_descriptor().fields() {
        match (f.name(), double.field_by_number(f.number())) {
            (_, None) => {}
            ("gte", Some(Reflected::F64(v))) => min = Some(*v),
            ("lte", Some(Reflected::F64(v))) => max = Some(*v),
            ("finite", Some(Reflected::Bool(v))) => finite = *v,
            (other, Some(_)) => panic!("node.toml's {name}: the double rule {other} isn't read here"),
        }
    }
    (min, max, finite)
}

/// What a key takes, in words, as the file's notes say it.
fn takes(kind: &str, unit: Option<&str>, min: Option<f64>, max: Option<f64>) -> String {
    if kind == "bool" {
        return "true or false".into();
    }
    let range = match (min, max) {
        (Some(lo), Some(hi)) => Some(format!("from {} to {}", number(lo), number(hi))),
        (Some(lo), None) => Some(format!("{} or more", number(lo))),
        (None, Some(hi)) => Some(format!("{} or less", number(hi))),
        (None, None) => None,
    };
    let words: Vec<String> = [unit.map(str::to_string), range].into_iter().flatten().collect();
    if words.is_empty() {
        "a number".into()
    } else {
        words.join(", ")
    }
}

impl Key {
    /// A number it allows: within its limits (a nan is within none).
    fn allows(&self, v: f64) -> bool {
        !v.is_nan()
            && (!self.finite || v.is_finite())
            && self.min.is_none_or(|lo| v >= lo)
            && self.max.is_none_or(|hi| v <= hi)
    }

    /// What was typed, checked, as the file holds it.
    fn parse(&self, value: &str) -> Result<toml::Value, String> {
        let name = &self.name;
        if self.kind == "bool" {
            let v = value.trim().to_ascii_lowercase();
            return match v.as_str() {
                "true" | "on" | "yes" | "1" => Ok(toml::Value::Boolean(true)),
                "false" | "off" | "no" | "0" => Ok(toml::Value::Boolean(false)),
                _ => Err(format!("node.{name} takes {}, not {v:?}", self.takes)),
            };
        }
        let unit = self.unit.map(|u| format!("{u}, ")).unwrap_or_default();
        let range = match (self.min, self.max) {
            (Some(lo), Some(hi)) => format!(" from {} to {}", number(lo), number(hi)),
            (Some(lo), None) => format!(" from {} up", number(lo)),
            (None, Some(hi)) => format!(" up to {}", number(hi)),
            (None, None) => String::new(),
        };
        value
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|g| self.allows(*g))
            .map(toml::Value::Float)
            .ok_or_else(|| format!("node.{name} takes {unit}a number{range}, not {value:?}"))
    }
}

/// The key called `name`.
pub fn key(name: &str) -> Option<&'static Key> {
    keys().iter().find(|k| k.name == name)
}

/// What node.toml says: every key at its default with no file, why when it can't be read or a value is wrong.
pub fn read(file: &Path) -> Result<NodeToml, String> {
    let text = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(NodeToml::default()),
        Err(e) => return Err(format!("{}: {e}", tilde(file))),
    };
    let t = toml::from_str::<NodeToml>(&text).map_err(|e| format!("{}: {}", tilde(file), e.message()))?;
    let set = t.table();
    for k in keys().iter().filter(|k| k.kind == "number") {
        if let Some(v) = set.get(&k.name).and_then(toml::Value::as_float).filter(|g| !k.allows(*g)) {
            return Err(format!("{}: {} = {v}: it takes {}", tilde(file), k.name, k.takes));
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
    /// The keys set, as the file holds them.
    fn table(&self) -> toml::Table {
        toml::Table::try_from(self).expect("node.toml's values are TOML")
    }

    /// A key's value as the file would have it, or None at its default.
    pub fn get(&self, name: &str) -> Option<String> {
        Some(match self.table().remove(name)? {
            toml::Value::Float(v) => number(v),
            v => v.to_string(),
        })
    }

    /// Sets a key from what was typed, checked; None puts it back at its default.
    pub fn set(&mut self, name: &str, value: Option<&str>) -> Result<(), String> {
        let k = key(name).ok_or_else(|| format!("node.{name} isn't one of this machine's settings"))?;
        let mut set = self.table();
        match value.map(|v| k.parse(v)).transpose()? {
            Some(v) => set.insert(name.into(), v),
            None => set.remove(name),
        };
        *self = set.try_into().map_err(|e: toml::de::Error| format!("node.{name}: {}", e.message()))?;
        Ok(())
    }
}

/// Writes node.toml whole: each key with its notes, those at their default commented out, as app.toml is.
pub fn write(file: &Path, t: &NodeToml) -> Result<(), String> {
    let mut text = String::from(
        "# This machine's node settings: `pointman config set node.<key>` changes one, `unset` puts it back. The\n\
         # node looks at this file every 2 s, and the disk's lines at each reading of it (every minute).\n",
    );
    for k in keys() {
        text.push('\n');
        for n in &k.notes {
            text += &format!("# {n}\n");
        }
        text += &format!("#   takes:   {}\n#   default: {}\n", k.takes, k.default);
        text += &match t.get(&k.name) {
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

    /// node.toml's keys are NodeSettings's (MB-780): the reader takes each of its fields, by its name and kind, and
    /// refuses any other key, naming exactly NodeSettings's.
    #[test]
    fn the_reader_and_node_settings_agree() {
        let names: Vec<&str> = keys().iter().map(|k| k.name.as_str()).collect();
        let refused = toml::from_str::<NodeToml>("not_a_key = 1\n").unwrap_err();
        let named: Vec<&str> =
            refused.message().split("expected").nth(1).unwrap_or("").split('`').skip(1).step_by(2).collect();
        assert_eq!(named, names, "NodeToml's fields are NodeSettings's: {}", refused.message());
        for k in keys() {
            assert!(
                !k.notes.is_empty() && !k.default.is_empty(),
                "{}: its comment and (pointman.v1.setting).default",
                k.name
            );
            let mut t = NodeToml::default();
            t.set(&k.name, Some(&k.default)).unwrap_or_else(|e| panic!("{}: its default is refused: {e}", k.name));
            assert_eq!(t.get(&k.name).as_deref(), Some(k.default.as_str()), "{}: NodeToml holds it", k.name);
            let file: NodeToml = toml::from_str(&format!("{} = {}\n", k.name, k.default)).unwrap();
            assert_eq!(file, t, "{}: read from the file as set", k.name);
        }
    }

    /// node.toml as the node wrote it before its keys were NodeSettings's (origin/main's hand-written KEYS, MB-780).
    const BEFORE: &str = r#"# This machine's node settings: `pointman config set node.<key>` changes one, `unset` puts it back. The
# node looks at this file every 2 s, and the disk's lines at each reading of it (every minute).

# Keep this Mac from sleeping while it's idle, as `caffeinate -i` does, for as long as the node runs, so
# its jobs don't wait for it to wake. The display still sleeps; closing the lid still does. Only a Mac.
#   takes:   true or false
#   default: false
keep_awake = true

# Under this much room left on home's disk, a Needs you card for this machine's person, which names
# the folders that grew most (node health's `disk`). It clears 2 GB over it.
#   takes:   GB, 0 or more
#   default: 50
# disk_warn_gb = 50

# Under this much room left on home's disk, node health's `disk` part fails.
#   takes:   GB, 0 or more
#   default: 20
disk_fail_gb = 7.5
"#;

    #[test]
    fn a_node_toml_written_before_reads_and_writes_the_same() {
        let f = scratch("before");
        std::fs::write(&f, BEFORE).unwrap();
        let t = read(&f).unwrap();
        assert_eq!(t, NodeToml { keep_awake: Some(true), disk_warn_gb: None, disk_fail_gb: Some(7.5) });
        write(&f, &t).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), BEFORE, "written as before, byte for byte");
        let takes: Vec<&str> = keys().iter().map(|k| k.takes.as_str()).collect();
        assert_eq!(takes, ["true or false", "GB, 0 or more", "GB, 0 or more"]);
    }
}
