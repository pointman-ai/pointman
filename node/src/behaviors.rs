//! Behaviours on the Rust node (MB-93; thread 2484, patchbay's [2555]): text-only extensions, a
//! `[behavior]` table and no process, whose `SKILL.md` is added to the prompt of an `agent.wake`, as
//! `agent/behaviors.py` does for the Python node's woken runs.
//!
//! - **Core says which:** `agent.wake` carries `behaviors: ["karpathy"]`, the agent's list.
//! - **The node has the last word:** an id is added only if `node-allow.toml`'s `extensions` names it
//!   and it's installed here: `<extensions_dir>/<id>/extension.toml`, or the newest
//!   `<extensions_dir>/<id>/<version>/`, with a `[behavior]` table.
//! - **Exactly what the bench tested:** each body (the skill file without its frontmatter, trimmed)
//!   goes after the prompt as `"\n\n" + body + "\n"`, in the order given. One written for other
//!   clients is left out and isn't missing; one this node lacks is missing (node health says so).
//! - **Files** (`files = ["references"]`): the body starts with where they are, and the session gets
//!   the folder with `--add-dir`.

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
}

#[derive(Deserialize)]
struct Ext {
    id: String,
}

#[derive(Deserialize)]
struct Behavior {
    #[serde(default = "default_skill")]
    skill: String,
    #[serde(default = "all_clients")]
    clients: Vec<String>,
    #[serde(default)]
    files: Vec<String>,
}

fn default_skill() -> String {
    "SKILL.md".into()
}

fn all_clients() -> Vec<String> {
    ["claude", "codex", "gemini"].map(String::from).to_vec()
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

/// What `add` did: the prompt with the behaviours after it, the ids this node was asked for but
/// lacks (not installed, or not allowed), and the folders of those with files.
#[derive(Debug, Default, PartialEq)]
pub struct Added {
    pub prompt: String,
    pub missing: Vec<String>,
    pub folders: Vec<PathBuf>,
}

/// The prompt with each behaviour's guidance after it, in the order given (each id once).
pub fn add(prompt: &str, ids: &[String], client: &str, dir: &Path, allowed: &[String]) -> Added {
    let mut out = Added { prompt: prompt.to_string(), ..Default::default() };
    let mut seen: Vec<&str> = Vec::new();
    for id in ids {
        if seen.contains(&id.as_str()) {
            continue;
        }
        seen.push(id);
        let got = (valid_id(id) && allowed.iter().any(|a| a == id)).then(|| find(dir, id)).flatten().and_then(|root| {
            let text = std::fs::read_to_string(root.join("extension.toml")).ok()?;
            let m: Manifest = toml::from_str(&text).ok()?;
            (m.extension.id == *id).then_some(())?;
            Some((root, m.behavior?))
        });
        let Some((root, b)) = got else {
            out.missing.push(id.clone());
            continue;
        };
        if !b.clients.iter().any(|c| c == client) {
            continue;
        }
        let read = valid_skill(&b.skill).then(|| std::fs::read_to_string(root.join(&b.skill)).ok()).flatten();
        let Some(text) = read else {
            tracing::warn!("behaviour {id}: can't read {}", b.skill);
            out.missing.push(id.clone());
            continue;
        };
        let mut text = body(&text);
        if !b.files.is_empty() {
            // where its relative paths start, as skills say their base directory
            text = format!(
                "(This behaviour's files are in {}; paths in it are relative to that folder.)\n\n{text}",
                root.display()
            );
            out.folders.push(root);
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

    fn package(root: &Path, id: &str, extra: &str, skill: &str) {
        std::fs::create_dir_all(root).unwrap();
        std::fs::write(
            root.join("extension.toml"),
            format!(
                "[extension]\nid = \"{id}\"\nname = \"{id}\"\nversion = \"0.1.0\"\npublisher = \"aurelio\"\n\
                 summary = \"x\"\nnode = \">=0.1,<1\"\nplatforms = [\"macos-arm64\"]\n\n[behavior]\n{extra}"
            ),
        )
        .unwrap();
        std::fs::write(root.join("SKILL.md"), skill).unwrap();
    }

    const SKILL: &str = "---\nname: karpathy\ndescription: Rules.\n---\n\n# Rules\n\nThink first.\n";

    #[test]
    fn behaviours_go_after_the_prompt_as_the_bench_tested() {
        let dir = scratch("add");
        package(&dir.join("karpathy/0.1.0"), "karpathy", "", SKILL);
        package(&dir.join("karpathy/0.2.0"), "karpathy", "", "---\nname: k\n---\nNewest.");
        package(&dir.join("youtube"), "youtube", "files = [\"references\"]\n", "Titles.");
        package(&dir.join("codexonly"), "codexonly", "clients = [\"codex\"]\n", "Codex only.");
        package(&dir.join("other"), "different", "", "Its id isn't its folder's.");
        let allowed: Vec<String> = ["karpathy", "youtube", "codexonly", "other"].map(String::from).to_vec();
        let ids: Vec<String> =
            ["youtube", "karpathy", "karpathy", "codexonly", "careful", "other", "../x"].map(String::from).to_vec();
        let got = add("Hello.", &ids, "claude", &dir, &allowed);
        assert_eq!(
            got.prompt,
            format!(
                "Hello.\n\n(This behaviour's files are in {}; paths in it are relative to that folder.)\n\nTitles.\n\n\n\
                 Newest.\n",
                dir.join("youtube").display()
            )
        );
        // not installed, its folder holding another id, and not an id at all; not codex's
        assert_eq!(got.missing, vec!["careful", "other", "../x"]);
        assert_eq!(got.folders, vec![dir.join("youtube")]);

        // the node's allowlist has the last word
        let got = add("Hello.", &["karpathy".to_string()], "claude", &dir, &[]);
        assert_eq!((got.prompt.as_str(), got.missing), ("Hello.", vec!["karpathy".to_string()]));
        // written for codex only: left out for claude, and not missing
        let got = add("Hi.", &["codexonly".to_string()], "codex", &dir, &allowed);
        assert_eq!(got.prompt, "Hi.\n\nCodex only.\n");
        let _ = std::fs::remove_dir_all(&dir);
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
