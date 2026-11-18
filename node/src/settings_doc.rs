//! node/settings.toml, embedded: every option the node and the CLI read (agent.toml, node-allow.toml,
//! wake.toml, node.toml, the environment and `pointman run`'s flags), each with its type, default and doc. The
//! Settings page is built from the file (docs/dev/config.md, "Settings docs come from the code"), and the
//! tests below fail when the code reads an option it doesn't list, or it lists one nothing reads.
// nothing shows it outside its tests yet
#![cfg_attr(not(test), allow(dead_code))]

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::Deserialize;

const TEXT: &str = include_str!("../settings.toml");

/// The groups' ids, in the file's order.
pub const GROUPS: [&str; 6] = ["agent-toml", "node-allow", "wake-toml", "node-toml", "node-env", "node-flags"];

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// Read by the code but not settings (PATH, HOME, …): each with what it is.
    pub unlisted: BTreeMap<String, String>,
    pub group: Vec<Group>,
}

/// A file, the environment or a command's flags.
#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub id: String,
    pub title: String,
    pub emoji: String,
    /// Where it is (markdown).
    pub path: String,
    /// Who writes it (markdown).
    pub how: String,
    pub notes: Option<String>,
    pub setting: Vec<Setting>,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Setting {
    /// A TOML key as written (`video.height`, `rules[].match`), an environment variable, or a flag.
    pub key: String,
    #[serde(rename = "type")]
    pub kind: Kind,
    /// A literal of its type; none when there's none, or it's computed (`default_doc` says what).
    pub default: Option<toml::Value>,
    pub default_doc: Option<String>,
    #[serde(default)]
    pub required: bool,
    /// An enum's values, or the items a list takes.
    pub values: Option<Vec<String>>,
    pub doc: String,
    /// Where it's read, from the repo's root.
    pub source: String,
    #[serde(default)]
    pub hidden: bool,
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    String,
    Bool,
    Int,
    Number,
    Path,
    Url,
    Enum,
    List,
    Table,
    Duration,
}

pub fn all() -> &'static Settings {
    static ALL: OnceLock<Settings> = OnceLock::new();
    ALL.get_or_init(|| toml::from_str(TEXT).expect("node/settings.toml is valid (its tests say why not)"))
}

pub fn group(id: &str) -> Option<&'static Group> {
    all().group.iter().find(|g| g.id == id)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};

    use clap::CommandFactory;
    use regex::Regex;

    use super::*;

    fn repo() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("node/ is in the repo").to_path_buf()
    }

    fn keys(id: &str) -> BTreeSet<String> {
        group(id).unwrap_or_else(|| panic!("no group {id}")).setting.iter().map(|s| s.key.clone()).collect()
    }

    /// What's in one set and not the other, as a failure says it.
    fn same(what: &str, read: &BTreeSet<String>, listed: &BTreeSet<String>) {
        let unlisted: Vec<&String> = read.difference(listed).collect();
        let unread: Vec<&String> = listed.difference(read).collect();
        assert!(
            unlisted.is_empty() && unread.is_empty(),
            "{what}: read but not in node/settings.toml {unlisted:?}; in node/settings.toml but read nowhere {unread:?}"
        );
    }

    // ------------------------------------------------------------ the file itself

    #[test]
    fn the_file_is_well_formed() {
        let s: Settings = toml::from_str(TEXT).unwrap_or_else(|e| panic!("node/settings.toml: {e}"));
        let ids: Vec<&str> = s.group.iter().map(|g| g.id.as_str()).collect();
        assert_eq!(ids, GROUPS);
        let kebab = Regex::new(r"^[a-z0-9]+(-[a-z0-9]+)*$").unwrap();
        let env_name = Regex::new(r"^[A-Z][A-Z0-9_]*$").unwrap();
        let flag = Regex::new(r"^--[a-z0-9]+(-[a-z0-9]+)*$").unwrap();
        let toml_key = Regex::new(r"^[a-z_]+(\[\])?(\.([a-z_]+|<[a-z]+>)(\[\])?)*$").unwrap();
        let line_number = Regex::new(r":\d").unwrap();
        for name in s.unlisted.keys() {
            assert!(env_name.is_match(name), "[unlisted] {name}: not an environment variable");
        }
        for g in &s.group {
            assert!(kebab.is_match(&g.id), "{}: ids are kebab-case", g.id);
            for (what, v) in [("title", &g.title), ("emoji", &g.emoji), ("path", &g.path), ("how", &g.how)] {
                assert!(!v.trim().is_empty(), "{}: no {what}", g.id);
            }
            assert!(g.notes.as_deref().is_none_or(|n| !n.trim().is_empty()), "{}: empty notes", g.id);
            let mut seen = BTreeSet::new();
            for x in &g.setting {
                let at = format!("{} {}", g.id, x.key);
                assert!(seen.insert(&x.key), "{at}: listed twice");
                let shape = match g.id.as_str() {
                    "node-env" => &env_name,
                    "node-flags" => &flag,
                    _ => &toml_key,
                };
                assert!(shape.is_match(&x.key), "{at}: not a key of its group's kind");
                if g.id == "node-env" {
                    assert!(!s.unlisted.contains_key(&x.key), "{at}: in [unlisted] too");
                }
                assert!(!x.hidden || g.id == "node-flags", "{at}: only flags are hidden");
                assert!(!x.doc.trim().is_empty(), "{at}: no doc");
                assert!(x.default.is_none() || x.default_doc.is_none(), "{at}: default or default_doc, not both");
                assert!(
                    !x.required || (x.default.is_none() && x.default_doc.is_none()),
                    "{at}: required, with a default"
                );
                assert!(repo().join(&x.source).is_file(), "{at}: no file {}", x.source);
                assert!(!line_number.is_match(&x.source), "{at}: a source without line numbers");
                if let Some(d) = &x.default {
                    let fits = match x.kind {
                        Kind::String | Kind::Path | Kind::Url | Kind::Enum => d.is_str(),
                        Kind::Bool => d.is_bool(),
                        Kind::Int | Kind::Duration => d.is_integer(),
                        Kind::Number => d.is_float() || d.is_integer(),
                        Kind::List => d.is_array(),
                        Kind::Table => d.is_table(),
                    };
                    assert!(fits, "{at}: its default {d} isn't a {:?}", x.kind);
                }
                match (&x.values, x.kind) {
                    (None, Kind::Enum) => panic!("{at}: an enum without its values"),
                    (Some(values), Kind::Enum) => {
                        let d = x.default.as_ref().and_then(|d| d.as_str());
                        assert!(d.is_none_or(|d| values.iter().any(|v| v == d)), "{at}: its default isn't a value");
                    }
                    (Some(values), Kind::List) => {
                        let items = x.default.as_ref().and_then(|d| d.as_array()).cloned().unwrap_or_default();
                        assert!(
                            items.iter().all(|i| i.as_str().is_some_and(|i| values.iter().any(|v| v == i))),
                            "{at}: its default has an item that isn't a value"
                        );
                    }
                    (Some(_), _) => panic!("{at}: values for a {:?}", x.kind),
                    (None, _) => {}
                }
            }
        }
    }

    // ------------------------------------------------------------ the code, as text

    /// Every .rs file the node is built from (its own and the crates'), without comments and test code.
    fn sources() -> &'static [(String, String)] {
        static ALL: OnceLock<Vec<(String, String)>> = OnceLock::new();
        ALL.get_or_init(read_sources)
    }

    fn read_sources() -> Vec<(String, String)> {
        let mut dirs = vec![repo().join("node/src")];
        for e in std::fs::read_dir(repo().join("crates")).unwrap().flatten() {
            dirs.extend(Some(e.path().join("src")).filter(|d| d.is_dir()));
        }
        let mut out = vec![];
        while let Some(dir) = dirs.pop() {
            for e in std::fs::read_dir(&dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    dirs.push(p);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    let rel = p.strip_prefix(repo()).unwrap().to_string_lossy().into_owned();
                    out.push((rel, without_tests(&std::fs::read_to_string(&p).unwrap())));
                }
            }
        }
        out.sort();
        out
    }

    fn source(rel: &str) -> &'static str {
        let (_, text) = sources().iter().find(|(p, _)| p == rel).unwrap_or_else(|| panic!("no {rel}"));
        text
    }

    /// Where the string, char or comment starting at `i` ends (or `i` when nothing starts there).
    fn skip(c: &[char], i: usize) -> usize {
        let at = |k: usize| c.get(k).copied();
        match c[i] {
            '/' if at(i + 1) == Some('/') => (i..c.len()).find(|&k| c[k] == '\n').unwrap_or(c.len()),
            '"' => {
                let mut k = i + 1;
                while k < c.len() && c[k] != '"' {
                    k += if c[k] == '\\' { 2 } else { 1 };
                }
                k + 1
            }
            'r' if (at(i + 1) == Some('"') || at(i + 1) == Some('#')) && (i == 0 || !c[i - 1].is_alphanumeric()) => {
                let hashes = (i + 1..c.len()).take_while(|&k| c[k] == '#').count();
                if at(i + 1 + hashes) != Some('"') {
                    return i;
                }
                let end: String = std::iter::once('"').chain(std::iter::repeat_n('#', hashes)).collect();
                let rest: String = c[i + 2 + hashes..].iter().collect();
                rest.find(&end).map(|n| i + 2 + hashes + rest[..n].chars().count() + end.len()).unwrap_or(c.len())
            }
            '\'' if at(i + 1) == Some('\\') => (i + 2..c.len()).find(|&k| c[k] == '\'').map_or(c.len(), |k| k + 1),
            '\'' if at(i + 2) == Some('\'') => i + 3,
            _ => i,
        }
    }

    /// From `{` at `open` to just past its `}`.
    fn block_end(c: &[char], open: usize) -> usize {
        let (mut depth, mut i) = (0, open);
        while i < c.len() {
            let next = skip(c, i);
            if next != i {
                i = next;
                continue;
            }
            match c[i] {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return i + 1;
                    }
                }
                _ => {}
            }
            i += 1;
        }
        c.len()
    }

    /// The text without its comments and its `#[cfg(test)]` items.
    fn without_tests(text: &str) -> String {
        let c: Vec<char> = text.chars().collect();
        let mut out = String::new();
        let mut i = 0;
        while i < c.len() {
            if c[i..].starts_with(&['#', '[', 'c', 'f', 'g', '(', 't', 'e', 's', 't', ')', ']']) {
                // the item: to the end of its block, or its `;`
                let mut k = i;
                while k < c.len() && c[k] != '{' && c[k] != ';' {
                    k = skip(&c, k).max(k + 1);
                }
                i = if c.get(k) == Some(&'{') { block_end(&c, k) } else { k + 1 };
                continue;
            }
            let next = skip(&c, i);
            if next != i {
                if c[i] != '/' {
                    out.extend(&c[i..next]);
                }
                i = next;
                continue;
            }
            out.push(c[i]);
            i += 1;
        }
        out
    }

    /// The body of `fn name` in `text` (there must be just one).
    fn fn_body(text: &str, name: &str) -> String {
        let at: Vec<usize> =
            Regex::new(&format!(r"\bfn {name}\b")).unwrap().find_iter(text).map(|m| m.start()).collect();
        assert_eq!(at.len(), 1, "fn {name}: {} of them", at.len());
        let c: Vec<char> = text[at[0]..].chars().collect();
        let open = c.iter().position(|&x| x == '{').unwrap();
        c[open..block_end(&c, open)].iter().collect()
    }

    /// The keys a serde struct reads: its fields, renamed, less the skipped.
    fn struct_keys(text: &str, name: &str) -> Vec<String> {
        let at: Vec<usize> =
            Regex::new(&format!(r"\bstruct {name}\s*\{{")).unwrap().find_iter(text).map(|m| m.end() - 1).collect();
        assert_eq!(at.len(), 1, "struct {name}: {} of them", at.len());
        let c: Vec<char> = text[at[0]..].chars().collect();
        let body: String = c[1..block_end(&c, 0) - 1].iter().collect();
        let field = Regex::new(r"^\s*(?:pub(?:\([a-z]+\))?\s+)?([a-z_][a-z0-9_]*)\s*:").unwrap();
        let rename = Regex::new(r#"rename\s*=\s*"([^"]+)""#).unwrap();
        let skipped = Regex::new(r"\bskip(_deserializing)?\b[^_]").unwrap();
        let (mut out, mut attrs) = (vec![], String::new());
        for line in body.lines() {
            let t = line.trim();
            if t.starts_with("#[") {
                attrs += t;
                continue;
            }
            if let Some(f) = field.captures(line) {
                let serde = attrs.contains("serde(");
                if !(serde && skipped.is_match(&attrs)) {
                    let renamed = serde.then(|| rename.captures(&attrs)).flatten();
                    out.push(renamed.map_or(f[1].to_string(), |r| r[1].to_string()));
                }
                attrs.clear();
            }
        }
        out
    }

    // ------------------------------------------------------------ the environment

    /// Every environment variable the code reads: `config::env("X")` (and the helpers over it) as
    /// POINTMAN_X, `var("X")`/`var_os("X")` and the like as X, and the names of lists read through them.
    fn env_reads() -> BTreeSet<String> {
        let call = Regex::new(
            r#"(?:\b|::)(config::env|env|from_env|real_env|var|var_os|env_nonempty)\("([A-Z][A-Z0-9_]*)"\)"#,
        )
        .unwrap();
        let list =
            Regex::new(r#"(?s)\[\s*((?:"[A-Z][A-Z0-9_]*"\s*,?\s*)+)\]\s*\.iter\(\)[^;]*?\bvar(?:_os)?\("#).unwrap();
        let named = Regex::new(r#"(?s)const ([A-Z][A-Z0-9_]*): &\[&str\] = &\[([^\]]*)\];"#).unwrap();
        let name = Regex::new(r#""([A-Z][A-Z0-9_]*)""#).unwrap();
        let mut out = BTreeSet::new();
        let names = |s: &str, out: &mut BTreeSet<String>| {
            out.extend(name.captures_iter(s).map(|n| n[1].to_string()).filter(|n| !n.ends_with('_')));
        };
        for (_, text) in sources() {
            for c in call.captures_iter(text) {
                let prefixed = matches!(&c[1], "config::env" | "env" | "from_env" | "real_env");
                out.insert(if prefixed { format!("POINTMAN_{}", &c[2]) } else { c[2].to_string() });
            }
            for c in list.captures_iter(text) {
                names(&c[1], &mut out);
            }
            for c in named.captures_iter(text) {
                let used = Regex::new(&format!(r"(?s)\b{}\b[^;]*?\bvar(?:_os)?\(", &c[1])).unwrap();
                if used.is_match(text) {
                    names(&c[2], &mut out);
                }
            }
        }
        out
    }

    #[test]
    fn the_environment_it_reads_is_listed() {
        let read = env_reads();
        // the scan finds what it should
        for n in ["POINTMAN_AGENT_CONFIG", "MB_NODE_LOG", "VISUAL", "MB_BOARD_TOKEN", "LC_ALL"] {
            assert!(read.contains(n), "the scan missed {n}");
        }
        let mut listed = keys("node-env");
        listed.extend(all().unlisted.keys().cloned());
        same("environment", &read, &listed);
    }

    // ------------------------------------------------------------ the files

    enum What {
        /// A serde struct's fields.
        Struct(&'static str),
        /// What a pattern's first group finds, in one fn's body (or the whole file).
        Gets(Option<&'static str>, &'static str),
    }

    /// Where each file's keys are read, and what's put before them (`rules[].`, `video.`).
    const READERS: &[(&str, &str, What, &str)] = &[
        ("agent-toml", "node/src/config.rs", What::Struct("File"), ""),
        ("agent-toml", "node/src/config.rs", What::Struct("Dir"), ""),
        ("agent-toml", "node/src/config.rs", What::Struct("Top"), ""),
        ("agent-toml", "node/src/config.rs", What::Struct("Terminals"), "terminals."),
        ("agent-toml", "node/src/config.rs", What::Struct("LocalTop"), ""),
        ("agent-toml", "node/src/config.rs", What::Struct("Local"), "local."),
        ("agent-toml", "node/src/config.rs", What::Struct("DeliveriesTop"), ""),
        ("agent-toml", "node/src/config.rs", What::Struct("DeliveriesTable"), "deliveries."),
        ("agent-toml", "node/src/cli/mod.rs", What::Struct("File"), ""),
        ("agent-toml", "node/src/cli/board.rs", What::Struct("AgentToml"), ""),
        ("agent-toml", "node/src/cli/board.rs", What::Struct("RuleToml"), "rules[]."),
        ("agent-toml", "node/src/cli/board.rs", What::Gets(Some("profile"), r#"\bt\.get\("(\w+)"\)"#), "video."),
        ("agent-toml", "node/src/cli/setup.rs", What::Struct("AgentToml"), ""),
        ("agent-toml", "node/src/cli/extensions.rs", What::Gets(Some("load"), r#"\btable\.get\("(\w+)"\)"#), ""),
        ("agent-toml", "node/src/extensions/mod.rs", What::Gets(None, r#"agent_toml\(\)\s*\.get\("(\w+)"\)"#), ""),
        // read only to move it to its extension's config.toml, then to refuse it (MB-383)
        ("agent-toml", "node/src/extensions/settings.rs", What::Gets(None, r#"\bagent_toml\.get\("(\w+)"\)"#), ""),
        ("node-allow", "node/src/wakes.rs", What::Struct("Allow"), ""),
        ("node-toml", "node/src/nodetoml.rs", What::Struct("NodeToml"), ""),
        ("node-toml", "node/src/nodetoml.rs", What::Struct("KeepAwakeToml"), "keep_awake."),
        ("node-toml", "node/src/nodetoml.rs", What::Struct("WindowToml"), "keep_awake.windows[]."),
        ("node-toml", "node/src/nodetoml.rs", What::Struct("SessionToml"), "keep_awake.session."),
        ("wake-toml", "node/src/cli/setup.rs", What::Gets(Some("parse"), r#"\b(?:set|d\.get)\("(\w+)"\)"#), ""),
        (
            "wake-toml",
            "node/src/cli/setup.rs",
            What::Gets(Some("parse"), r#"\b(?:field|a\.get)\("(\w+)"\)"#),
            "agents[].",
        ),
    ];

    fn file_reads(id: &str) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        for (_, file, what, prefix) in READERS.iter().filter(|r| r.0 == id) {
            let text = source(file);
            let found: Vec<String> = match what {
                What::Struct(name) => struct_keys(text, name),
                What::Gets(within, pattern) => {
                    let body = within.map_or(text.to_string(), |f| fn_body(text, f));
                    Regex::new(pattern).unwrap().captures_iter(&body).map(|c| c[1].to_string()).collect()
                }
            };
            assert!(!found.is_empty(), "{file}: no keys found where {id}'s are read");
            out.extend(found.into_iter().map(|k| format!("{prefix}{k}")));
        }
        out
    }

    /// The code reads `video` and `rules` whole and their keys one by one: a table counts as listed when
    /// its keys are, and `extension_settings.<id>` as read when `extension_settings` is.
    fn files_match(id: &str) {
        let read = file_reads(id);
        let listed = keys(id);
        let parent = |k: &str| -> bool {
            listed.iter().any(|l| l.starts_with(&format!("{k}.")) || l.starts_with(&format!("{k}[].")))
        };
        let read_whole = |l: &str| l.split_once(".<").is_some_and(|(p, _)| read.contains(p));
        let read: BTreeSet<String> = read.iter().filter(|k| !parent(k)).cloned().collect();
        let listed: BTreeSet<String> = listed.iter().filter(|l| !read_whole(l)).cloned().collect();
        same(id, &read, &listed);
    }

    #[test]
    fn agent_toml_keys_are_listed() {
        files_match("agent-toml");
    }

    #[test]
    fn node_allow_keys_are_listed() {
        files_match("node-allow");
    }

    #[test]
    fn wake_toml_keys_are_listed() {
        files_match("wake-toml");
    }

    #[test]
    fn node_toml_keys_are_listed() {
        files_match("node-toml");
    }

    /// node.toml's group is NodeSettings's (MB-780, MB-781; proto/pointman/v1/node_settings.proto): its keys in their
    /// order (a list of tables by its items' fields, `keep_awake.windows[].days`), each one's type, default and values
    /// as the descriptor has them.
    #[test]
    fn node_toml_is_node_settings() {
        type Row = (String, Kind, Option<toml::Value>, Option<Vec<String>>);
        let listed: Vec<Row> = group("node-toml")
            .unwrap()
            .setting
            .iter()
            .map(|s| (s.key.clone(), s.kind, s.default.clone(), s.values.clone()))
            .collect();
        let proto: Vec<Row> = crate::nodetoml::keys()
            .iter()
            .filter(|k| k.kind != "list")
            .map(|k| {
                let kind = match k.kind {
                    "bool" => Kind::Bool,
                    "number" => Kind::Number,
                    "integer" => Kind::Int,
                    "enum" => Kind::Enum,
                    "enums" => Kind::List,
                    // a time as written (`10m`), not this file's seconds
                    _ => Kind::String,
                };
                let values = (!k.values.is_empty()).then(|| k.values.clone());
                // as the file writes a default: a number or a bool as it is, a word quoted
                let default = toml::from_str::<toml::Table>(&format!("v = {}", k.default))
                    .ok()
                    .and_then(|mut t| t.remove("v"))
                    .or_else(|| k.default_value());
                (k.name.clone(), kind, default, values)
            })
            .collect();
        assert_eq!(
            listed, proto,
            "node/settings.toml's node.toml group: as NodeSettings has it (key, type, default, values)"
        );
    }

    // ------------------------------------------------------------ pointman run

    #[test]
    fn run_flags_are_listed() {
        let cli = crate::Cli::command();
        let run = cli.find_subcommand("run").expect("pointman run");
        let mut read = BTreeSet::new();
        for arg in run.get_arguments().filter(|a| !matches!(a.get_id().as_str(), "help" | "version")) {
            let key = format!("--{}", arg.get_long().expect("run's options are long flags"));
            let listed = group("node-flags").unwrap().setting.iter().find(|s| s.key == key);
            if let Some(s) = listed {
                assert_eq!(s.hidden, arg.is_hide_set(), "{key}: hidden in the code, not in the file, or the other way");
                let flag = matches!(arg.get_action(), clap::ArgAction::SetTrue);
                assert_eq!(s.kind == Kind::Bool, flag, "{key}: a bool is a flag on its own");
                let code: Vec<String> =
                    arg.get_default_values().iter().map(|v| v.to_string_lossy().into_owned()).collect();
                if !code.is_empty() {
                    let file = match &s.default {
                        Some(toml::Value::String(v)) => v.clone(),
                        Some(toml::Value::Array(a)) => a
                            .iter()
                            .map(|v| v.as_str().map_or(v.to_string(), str::to_string))
                            .collect::<Vec<_>>()
                            .join(","),
                        Some(v) => v.to_string(),
                        None => panic!("{key}: the code's default {code:?} isn't in the file"),
                    };
                    assert_eq!(file, code.join(","), "{key}: the file's default isn't the code's");
                }
            }
            read.insert(key);
        }
        same("pointman run", &read, &keys("node-flags"));
    }
}
