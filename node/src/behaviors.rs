//! Behaviours on the Rust node (MB-93; thread 2484, patchbay's [2555]): text-only extensions, a
//! `[behavior]` table and no process, whose `SKILL.md` is added to the prompt of an `agent.wake`, as
//! `agent/behaviors.py` did for the Python node's woken runs. And what any extension installed here lets
//! every run do without asking: its `[permissions] rules`.
//!
//! - **A node's extensions are every agent's** (James, thread 6914 [9835]): each one installed and
//!   allowed here goes into every run, whatever the agent's own settings. Installed:
//!   `<extensions_dir>/<id>/extension.toml`, or the newest `<extensions_dir>/<id>/<version>/`; allowed:
//!   named in `node-allow.toml`'s `extensions`. By id, each once.
//! - **Exactly what the bench tested:** each body (the skill file without its frontmatter, trimmed)
//!   goes after the prompt as `"\n\n" + body + "\n"`. One written for other harnesses is left out.
//! - **Files** (`files = ["references"]`): the body starts with where they are, and the session gets
//!   the folder with `--add-dir`.
//! - **Rules** (`[permissions] rules = ["Bash(spacesheep:*)"]`): into every run's `--allowedTools`, each
//!   checked as a granted rule is ([`crate::wakes::granted_rule_ok`]); one refused is logged and left out.

use std::path::{Path, PathBuf};

use serde::Deserialize;

/// `~/.local/share/message-board/extensions`, as the Python node's `extensions_dir`.
pub fn default_dir() -> PathBuf {
    crate::config::home().join(".local/share/message-board/extensions")
}

/// An extension's id: what names its folder, so never a path (manifest.py's ID).
pub fn valid_id(s: &str) -> bool {
    let mut c = s.chars();
    (2..=32).contains(&s.len())
        && c.next().is_some_and(|f| f.is_ascii_lowercase())
        && c.all(|x| x.is_ascii_lowercase() || x.is_ascii_digit() || x == '_')
}

fn valid_skill(s: &str) -> bool {
    s.ends_with(".md")
        && s.chars().next().is_some_and(|f| f.is_ascii_alphanumeric() || f == '_')
        && s.chars().all(|x| x.is_ascii_alphanumeric() || matches!(x, '_' | '.' | '-'))
}

#[derive(Deserialize)]
struct Manifest {
    extension: Ext,
    behavior: Option<Behavior>,
    #[serde(default)]
    permissions: Permissions,
    /// An agent profile (profiles.rs): one agent's, never the node's
    #[serde(default)]
    agent: Option<toml::Value>,
}

#[derive(Deserialize)]
struct Ext {
    id: String,
}

#[derive(Deserialize, Default)]
struct Permissions {
    /// Claude Code permission rules every run here gets: `Bash(spacesheep:*)`
    #[serde(default)]
    rules: Vec<String>,
}

#[derive(Deserialize)]
struct Behavior {
    #[serde(default = "default_skill")]
    skill: String,
    #[serde(default = "all_harnesses")]
    harnesses: Vec<String>,
    #[serde(default)]
    files: Vec<String>,
}

fn default_skill() -> String {
    "SKILL.md".into()
}

fn all_harnesses() -> Vec<String> {
    crate::harnesses::all().map(|c| c.name.to_string()).collect()
}

/// The installed extension's folder: `<dir>/<id>` holding extension.toml, or the newest
/// `<dir>/<id>/<version>` (host.py's `find`).
pub fn find(dir: &Path, id: &str) -> Option<PathBuf> {
    let base = dir.join(id);
    if base.join("extension.toml").is_file() {
        return Some(base);
    }
    let key = |p: &PathBuf| -> Vec<u64> {
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        name.split('.').map(|x| x.parse().unwrap_or(0)).collect()
    };
    let mut versions: Vec<PathBuf> = std::fs::read_dir(&base)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.join("extension.toml").is_file())
        .collect();
    versions.sort_by_key(key);
    versions.pop()
}

/// A SKILL.md without its frontmatter, trimmed.
pub fn body(text: &str) -> String {
    let text = if text.starts_with("---") {
        let parts: Vec<&str> = text.splitn(3, "---").collect();
        if parts.len() == 3 {
            parts[2]
        } else {
            ""
        }
    } else {
        text
    };
    text.trim().to_string()
}

/// An extension installed here and not turned off: its folder, and what it gives every run.
pub struct Installed {
    id: String,
    root: PathBuf,
    behavior: Option<Behavior>,
    rules: Vec<String>,
}

/// The extensions installed in `dir` and not turned off in `state` (the extensions' state folder:
/// [`crate::extensions::turned_on`]), by id: what every run on this node gets (James, thread 6914 [9835]; thread
/// 649 [12181]: no allowlist). One whose folder holds another id is left out, and so is an agent profile: its
/// persona and rules are only its own agents' (patchbay, thread 7431 [13068]). One whose folder doesn't answer
/// (macOS asking about ~/Documents, MB-612) is left out of this run rather than holding it up (guarded.rs).
pub fn installed(dir: &Path, state: &Path) -> Vec<Installed> {
    crate::extensions::turned_on(dir, state, &[])
        .into_iter()
        .filter_map(|id| {
            let read = |dir: &Path, id: &str| {
                let root = find(dir, id)?;
                Some((std::fs::read_to_string(root.join("extension.toml")).ok()?, root))
            };
            let (text, root) = crate::guarded::extension(dir, &id, read).flatten()?;
            let m: Manifest = crate::extensions::manifest::parse_checked(&text)
                .map_err(|e| tracing::warn!("extension {id}: {} isn't a manifest: {e:#}", root.display()))
                .ok()?;
            (m.extension.id == id && m.agent.is_none()).then_some(())?;
            Some(Installed { id, root, behavior: m.behavior, rules: m.permissions.rules })
        })
        .collect()
}

/// The `[permissions] rules` of the extensions installed here, each once, for every run's `--allowedTools`.
/// Each is checked as a rule a person granted is; one this node wouldn't pass on is logged and left out.
pub fn rules(exts: &[Installed]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for e in exts {
        for r in &e.rules {
            if !crate::wakes::granted_rule_ok(r) {
                tracing::warn!("extension {}: its rule {r:?} is one this node doesn't pass on: left out", e.id);
            } else if !out.contains(r) {
                out.push(r.clone());
            }
        }
    }
    out
}

/// What `add` did: the prompt with the behaviours after it, and the folders of those with files.
#[derive(Debug, Default, PartialEq)]
pub struct Added {
    pub prompt: String,
    pub folders: Vec<PathBuf>,
}

/// The prompt with the guidance of each behaviour installed here ([`installed`]) after it, by id.
pub fn add(prompt: &str, harness: &str, exts: &[Installed]) -> Added {
    let mut out = Added { prompt: prompt.to_string(), ..Default::default() };
    for e in exts {
        let Some(b) = &e.behavior else { continue };
        if !b.harnesses.iter().any(|c| c == harness) {
            continue;
        }
        let read = valid_skill(&b.skill).then(|| std::fs::read_to_string(e.root.join(&b.skill)).ok()).flatten();
        let Some(text) = read else {
            tracing::warn!("behaviour {}: can't read {}", e.id, b.skill);
            continue;
        };
        let mut text = body(&text);
        if !b.files.is_empty() {
            // where its relative paths start, as skills say their base directory
            text = format!(
                "(This behaviour's files are in {}; paths in it are relative to that folder.)\n\n{text}",
                e.root.display()
            );
            out.folders.push(e.root.clone());
        }
        if !text.is_empty() {
            out.prompt.push_str("\n\n");
            out.prompt.push_str(&text);
            out.prompt.push('\n');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mb-behaviors-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn package(root: &Path, id: &str, tables: &str, skill: &str) {
        std::fs::create_dir_all(root).unwrap();
        std::fs::write(
            root.join("extension.toml"),
            format!(
                "[extension]\nid = \"{id}\"\nname = \"{id}\"\nversion = \"0.1.0\"\npublisher = \"aurelio\"\n\
                 summary = \"x\"\nnode = \">=0.1,<1\"\nplatforms = [\"macos-arm64\"]\n\n{tables}"
            ),
        )
        .unwrap();
        std::fs::write(root.join("SKILL.md"), skill).unwrap();
    }

    const SKILL: &str = "---\nname: karpathy\ndescription: Rules.\n---\n\n# Rules\n\nThink first.\n";

    /// James, thread 6914 [9835]: every behaviour installed here goes into every run, by id, each once; no
    /// agent asks for it, and no allowlist names it (thread 649 [12181]).
    #[test]
    fn every_behaviour_installed_here_goes_after_the_prompt_as_the_bench_tested() {
        let (dir, state) = (scratch("add"), scratch("add-state"));
        package(&dir.join("karpathy/0.1.0"), "karpathy", "[behavior]\n", SKILL);
        package(&dir.join("karpathy/0.2.0"), "karpathy", "[behavior]\n", "---\nname: k\n---\nNewest.");
        package(&dir.join("youtube"), "youtube", "[behavior]\nfiles = [\"references\"]\n", "Titles.");
        package(&dir.join("codexonly"), "codexonly", "[behavior]\nharnesses = [\"codex\"]\n", "Codex only.");
        package(&dir.join("other"), "different", "[behavior]\n", "Its id isn't its folder's.");
        package(&dir.join("removed"), "removed", "[behavior]\n", "Turned off by pointman remove.");
        package(&dir.join("sheep"), "sheep", "[permissions]\nsecrets = [\"sheep.*\"]\n", "Not a behaviour.");
        std::fs::create_dir_all(dir.join("Not-an-id")).unwrap();
        std::fs::write(state.join("enabled.json"), r#"{"on": ["youtube"], "off": ["removed"]}"#).unwrap();
        let exts = installed(&dir, &state);
        assert_eq!(
            exts.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
            ["codexonly", "karpathy", "sheep", "youtube"]
        );
        let got = add("Hello.", "claude", &exts);
        assert_eq!(
            got.prompt,
            format!(
                "Hello.\n\nNewest.\n\n\n(This behaviour's files are in {}; paths in it are relative to that folder.)\n\n\
                 Titles.\n",
                dir.join("youtube").display()
            )
        );
        assert_eq!(got.folders, vec![dir.join("youtube")]);
        // written for codex only: in codex's runs, not claude's
        assert!(add("Hi.", "codex", &exts).prompt.starts_with("Hi.\n\nCodex only.\n\n\nNewest.\n"));

        // nothing installed: nothing added
        assert!(installed(&dir.join("none"), &state).is_empty());
        assert_eq!(add("Hello.", "claude", &installed(&dir.join("none"), &state)).prompt, "Hello.");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&state);
    }

    /// An installed extension's `[permissions] rules` reach every run, each checked as a granted rule is.
    #[test]
    fn installed_extensions_rules_each_once_and_checked() {
        let (dir, state) = (scratch("rules"), scratch("rules-state"));
        let sheep = "[permissions]\nsecrets = [\"spacesheep.*\"]\n\
                     rules = [\"Bash(spacesheep:*)\", \"Bash(*)\", \"mcp__spacesheep__read_doc\"]\n";
        package(&dir.join("spacesheep/0.3.0"), "spacesheep", sheep, "");
        let skill_rules = "[behavior]\n\n[permissions]\nrules = [\"Bash(spacesheep:*)\", \"Bash(pointman post:*)\"]\n";
        package(&dir.join("karpathy"), "karpathy", skill_rules, SKILL);
        package(&dir.join("removed"), "removed", "[permissions]\nrules = [\"Bash(rg:*)\"]\n", "");
        package(&dir.join("plain"), "plain", "[behavior]\n", SKILL);
        let profile = "[agent]\npersona = \"SKILL.md\"\n\n[permissions]\nrules = [\"Bash(xcodebuild:*)\"]\n";
        package(&dir.join("loupe"), "loupe", profile, "You design.");
        std::fs::write(state.join("enabled.json"), r#"{"off": ["removed"]}"#).unwrap();
        let exts = installed(&dir, &state);
        // by id: karpathy's first; Pointman's own and every command refused; nothing twice; none turned off; a
        // profile's rules and persona are only its own agents'
        assert_eq!(rules(&exts), ["Bash(spacesheep:*)", "mcp__spacesheep__read_doc"]);
        assert!(!exts.iter().any(|e| e.id == "loupe") && !add("", "claude", &exts).prompt.contains("You design."));
        assert!(add("", "claude", &exts).prompt.contains("Think first."), "a behaviour with rules is a behaviour");
        std::fs::write(state.join("enabled.json"), r#"{"off": ["spacesheep", "karpathy", "removed"]}"#).unwrap();
        assert!(rules(&installed(&dir, &state)).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&state);
    }

    /// A process may carry a `[behavior]` (pointman-resolve's editing rules, thread 10399 [14550]): its skill goes into
    /// every wake here as a behaviour's does, its files' folder too, whatever the skill file is called.
    #[test]
    fn a_process_extensions_behaviour_goes_into_every_wake() {
        let (dir, state) = (scratch("process"), scratch("process-state"));
        let root = dir.join("resolve/0.5.0");
        let tables = "[run]\ncommand = [\"python\", \"-m\", \"pointman_resolve\"]\nruntime = \"python3.12\"\n\n\
                      [behavior]\nskill = \"SKILLS.md\"\nfiles = [\"skills\"]\n\n\
                      [[commands]]\nkind = \"resolve.render\"\ntitle = \"Render\"\nparams = {type = \"object\"}\n";
        package(&root, "resolve", tables, "Not this one.");
        std::fs::write(root.join("SKILLS.md"), "---\nname: resolve\n---\nKeep the timeline clean.\n").unwrap();
        std::fs::create_dir_all(root.join("skills")).unwrap();
        std::fs::write(root.join("skills/markers.md"), "Markers post themselves.").unwrap();
        let exts = installed(&dir, &state);
        assert_eq!(exts.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["resolve"]);
        let got = add("Hello.", "claude", &exts);
        assert_eq!(
            got.prompt,
            format!(
                "Hello.\n\n(This behaviour's files are in {}; paths in it are relative to that folder.)\n\n\
                 Keep the timeline clean.\n",
                root.display()
            )
        );
        assert_eq!(got.folders, vec![root]);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn frontmatter_and_ids() {
        assert_eq!(body(SKILL), "# Rules\n\nThink first.");
        assert_eq!(body("No frontmatter.\n"), "No frontmatter.");
        assert_eq!(body("---\nunclosed"), "");
        assert!(valid_id("karpathy") && valid_id("mcp_linear") && !valid_id("mb-karpathy") && !valid_id("k"));
        assert!(!valid_id("../x") && !valid_id("Karpathy"));
        assert!(valid_skill("SKILL.md") && !valid_skill("../SKILL.md") && !valid_skill("x.txt"));
    }
}
