//! Agent profiles on the Rust node (AP1, MB-399; thread 7431, patchbay's interface [7674]): an extension
//! with an `[agent]` table, whose persona goes into every run of an agent spawned from it, as a
//! behaviour's guidance does (behaviors.rs).
//!
//! - **Core says which:** `agent.wake` carries `profile`, the agent's (or null), as does
//!   `GET …/agents/{handle}` for `pointman spawn`; a `spawn` job's params carry it with `profile_version`.
//! - **Installed here, or missing:** the newest `<extensions_dir>/<id>/<version>/`, not turned off
//!   (`pointman remove`), with an `[agent]` table; no allowlist names it (thread 649 [12181]). A profile
//!   isn't node-wide as a behaviour is: only agents spawned from it get it. Without it a wake goes ahead
//!   (node health says it's missing) and a spawn fails before making the folder (`profile_missing`).
//! - **Where it goes:** the persona (`agent.persona`, AGENT.md by default) without its frontmatter, after
//!   core's prompt and before the behaviours, as `"\n\n" + persona + "\n"`. Its skills folder
//!   (`agent.skills`, else the package's `skills/`) is readable with `--add-dir`, and one line in the
//!   prompt names it. Its `[permissions] rules` go into its agents' `--allowedTools`, each checked as a
//!   granted rule is (patchbay, [13068]); never into other agents' runs (behaviors.rs leaves profiles out).
//! - **Optional dependencies it lacks** (AP4, MB-402; [13370]): `agent.wake`'s `missing`, `[{id, why, how}]`, is
//!   one line after the persona and before the behaviours, naming each and how to ask (`how` is core's words).
//! - **The workspace's notes for it** (AP6, MB-404; [13456]): `agent.wake`'s `notes`, as `GET …/agents/{handle}` has
//!   them for `pointman spawn`, under one heading after the persona and before the `missing` line, at most
//!   [`NOTES_MAX`] characters. Owners set them in core; an agent with none gets nothing.

use std::path::{Component, Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;

use crate::behaviors::{body, find, valid_id};
use crate::types::pointman::v1::MissingDependency;

/// The kind a node lists when it runs profiles: core spawns from one only on such a node.
pub const KIND: &str = "agent.profile";

#[derive(Deserialize)]
struct Manifest {
    extension: Ext,
    agent: Option<Agent>,
    #[serde(default)]
    permissions: Permissions,
}

#[derive(Deserialize, Default)]
struct Permissions {
    #[serde(default)]
    rules: Vec<String>,
}

#[derive(Deserialize)]
struct Ext {
    id: String,
    #[serde(default)]
    version: String,
}

#[derive(Deserialize)]
struct Agent {
    #[serde(default = "default_persona")]
    persona: String,
    #[serde(default)]
    skills: Option<String>,
}

fn default_persona() -> String {
    "AGENT.md".into()
}

/// A profile as installed here.
#[derive(Debug, PartialEq)]
pub struct Profile {
    pub version: String,
    /// Its persona without the frontmatter, trimmed.
    pub persona: String,
    /// Its skills folder, when it has one.
    pub skills: Option<PathBuf>,
    /// Claude Code permission rules its agents' runs get, as its manifest has them.
    pub rules: Vec<String>,
}

/// `rel` inside the package: a relative path that never climbs out of it, by name or through a link.
fn inside(root: &Path, rel: &str) -> Option<PathBuf> {
    let plain = !rel.is_empty()
        && Path::new(rel)
            .components()
            .all(|c| matches!(c, Component::Normal(n) if !n.to_string_lossy().starts_with('.')));
    if !plain {
        return None;
    }
    let path = root.join(rel);
    let real = path.canonicalize().ok()?;
    real.starts_with(root.canonicalize().ok()?).then_some(path)
}

/// The profile `id` as this node runs it, from the extensions in `dir` (`state`: the extensions' state
/// folder, whose `enabled.json` says which are turned off), or why not (one line).
pub fn load(dir: &Path, state: &Path, id: &str) -> Result<Profile, String> {
    if !valid_id(id) {
        return Err(format!("{id:?} isn't an extension id"));
    }
    let root = find(dir, id).ok_or_else(|| format!("{id} isn't installed"))?;
    if !crate::extensions::turned_on(dir, state, &[]).iter().any(|on| on == id) {
        return Err(format!("{id} is turned off here (`pointman add {id}` turns it on)"));
    }
    let text = std::fs::read_to_string(root.join("extension.toml")).map_err(|e| format!("{id}: {e}"))?;
    let m: Manifest = crate::extensions::manifest::parse_checked(&text)
        .map_err(|e| format!("{id}'s extension.toml isn't a manifest: {e:#}"))?;
    if m.extension.id != id {
        return Err(format!("{}'s extension.toml is for {:?}", root.display(), m.extension.id));
    }
    let a = m.agent.ok_or_else(|| format!("{id} isn't an agent profile: it has no [agent] table"))?;
    let persona = inside(&root, &a.persona)
        .filter(|_| a.persona.ends_with(".md"))
        .and_then(|p| std::fs::read_to_string(p).ok())
        .ok_or_else(|| format!("{id}: can't read its persona {}", a.persona))?;
    let skills = inside(&root, a.skills.as_deref().unwrap_or("skills")).filter(|p| p.is_dir());
    if let (None, Some(s)) = (&skills, &a.skills) {
        tracing::warn!("profile {id}: its skills folder {s} isn't in the package, so it's left out");
    }
    Ok(Profile { version: m.extension.version, persona: body(&persona), skills, rules: m.permissions.rules })
}

/// What `add` did: the prompt with the persona after it, the skills folder, the rules for `--allowedTools`
/// (each one this node passes on), and the profile asked for if this node lacks it (with why).
#[derive(Debug, Default, PartialEq)]
pub struct Added {
    pub prompt: String,
    pub folders: Vec<PathBuf>,
    pub rules: Vec<String>,
    pub missing: Option<(String, String)>,
}

/// The prompt with the profile's persona after it (core's prompt first, the behaviours after it).
pub fn add(prompt: &str, id: Option<&str>, dir: &Path, state: &Path) -> Added {
    let mut out = Added { prompt: prompt.to_string(), ..Default::default() };
    let Some(id) = id else { return out };
    let p = match load(dir, state, id) {
        Ok(p) => p,
        Err(why) => {
            out.missing = Some((id.to_string(), why));
            return out;
        }
    };
    for r in p.rules {
        if !crate::wakes::granted_rule_ok(&r) {
            tracing::warn!("profile {id}: its rule {r:?} is one this node doesn't pass on: left out");
        } else if !out.rules.contains(&r) {
            out.rules.push(r);
        }
    }
    let mut text = p.persona;
    if let Some(skills) = p.skills {
        let line = format!("(Your skills are in {}: read one when a task needs it.)", skills.display());
        text = if text.is_empty() { line } else { format!("{text}\n\n{line}") };
        out.folders.push(skills);
    }
    if !text.is_empty() {
        out.prompt.push_str("\n\n");
        out.prompt.push_str(&text);
        out.prompt.push('\n');
    }
    out
}

/// An optional dependency the agent's profile has that isn't set up for it (`agent.wake`'s `missing`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Missing {
    pub id: String,
    /// Its `why`, or "" when it has none (core sends null then: a dependency's `why` is optional).
    #[serde(default, deserialize_with = "text")]
    pub why: String,
    /// How to ask for it, in core's words.
    #[serde(default, deserialize_with = "text")]
    pub how: String,
}

/// A string, null as "".
fn text<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(d)?.unwrap_or_default())
}

/// Each one that's an extension's id, once, and why each other one was left out.
fn checked(items: impl IntoIterator<Item = Result<Missing, String>>) -> (Vec<Missing>, Vec<String>) {
    let (mut ok, mut problems) = (Vec::<Missing>::new(), vec![]);
    for item in items {
        match item {
            Ok(m) if !valid_id(&m.id) => problems.push(format!("missing {:?}: not an extension id", m.id)),
            Ok(m) if ok.iter().any(|o| o.id == m.id) => {}
            Ok(m) => ok.push(m),
            Err(e) => problems.push(e),
        }
    }
    (ok, problems)
}

fn missing(m: &MissingDependency) -> Missing {
    Missing { id: m.id.clone(), why: m.why.clone().unwrap_or_default(), how: m.how.clone().unwrap_or_default() }
}

/// `missing` as a wake has it (jobs.proto's MissingDependency): each one that reads (an extension's id), and why
/// each other one was left out.
pub fn missing_of(items: &[MissingDependency]) -> (Vec<Missing>, Vec<String>) {
    checked(items.iter().map(|m| Ok(missing(m))))
}

/// [`missing_of`] for `missing` in today's JSON, each one read through its message.
#[cfg(test)]
pub fn parse_missing(v: Option<&Value>) -> Result<(Vec<Missing>, Vec<String>), String> {
    let items = match v {
        None | Some(Value::Null) => return Ok((vec![], vec![])),
        Some(Value::Array(a)) => a,
        Some(_) => return Err("missing: a list of {id, why, how}".into()),
    };
    Ok(checked(
        items.iter().map(|item| {
            crate::jobparams::v1(item).map(|m| missing(&m)).map_err(|e| format!("missing {item}: {e}"))
        }),
    ))
}

/// The prompt's line for what's missing, or None when nothing is: one line, each dependency with its why and how.
pub fn missing_line(missing: &[Missing]) -> Option<String> {
    let flat = |s: &str, n: usize| -> String {
        let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
        one.chars().take(n).collect::<String>().trim_end_matches(['.', ';', ' ']).to_string()
    };
    let each: Vec<String> = missing
        .iter()
        .map(|m| {
            let (why, how) = (flat(&m.why, 200), flat(&m.how, 300));
            let mut said = m.id.clone();
            if !why.is_empty() {
                said = format!("{said} ({why})");
            }
            if !how.is_empty() {
                said = format!("{said}: {how}");
            }
            said
        })
        .collect();
    (!each.is_empty())
        .then(|| format!("(Optional extensions your profile has that aren't set up for you: {}.)", each.join("; ")))
}

/// The most of an agent's notes a prompt gets, in characters, as core keeps them (`agent_settings.notes`).
pub const NOTES_MAX: usize = 4000;

/// An agent's notes as a wake or core's agent has them: text, or null or "" for none.
pub fn parse_notes(v: Option<&Value>) -> Result<String, String> {
    match v {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(t)) => Ok(t.clone()),
        Some(_) => Err("notes: text, or null".into()),
    }
}

/// The prompt's part for the workspace's notes (core's prompt and the persona before it, the `missing` line after),
/// or None when there are none: one heading, then the notes as written, cut at [`NOTES_MAX`] characters.
pub fn notes_part(notes: &str) -> Option<String> {
    let cut: String = notes.trim().chars().take(NOTES_MAX).collect();
    let cut = cut.trim_end();
    (!cut.is_empty()).then(|| format!("# Notes from your workspace\n\n{cut}"))
}

/// `prompt` with the persona `add` put in it, then the notes and the `missing` line, each after a blank line.
pub fn with_notes_and_missing(prompt: &mut String, notes: &str, missing: &[Missing]) {
    for part in [notes_part(notes), missing_line(missing)].into_iter().flatten() {
        prompt.push_str(&format!("\n\n{part}\n"));
    }
}

/// A profile package for tests: AGENT.md with frontmatter, and `skills/` when asked.
#[cfg(test)]
pub fn fixture(root: &Path, id: &str, extra: &str, skills: bool) {
    std::fs::create_dir_all(root).unwrap();
    std::fs::write(
        root.join("extension.toml"),
        format!(
            "[extension]\nid = \"{id}\"\nname = \"{id}\"\nversion = \"0.3.0\"\npublisher = \"pointman-ai\"\n\
             summary = \"x\"\n\n[agent]\nharnesses = [\"claude\"]\ndescription = \"Designs things.\"\n{extra}\n\
             [dependencies]\nopendesign = {{ version = \">=0.1,<1\", why = \"makes the designs\" }}\n\
             [permissions]\nrules = [\"Bash(npm run build:*)\", \"Bash(*)\"]\n"
        ),
    )
    .unwrap();
    std::fs::write(root.join("AGENT.md"), "---\nname: loupe\n---\n\n# Loupe\n\nYou design.\n").unwrap();
    if skills {
        std::fs::create_dir_all(root.join("skills")).unwrap();
        std::fs::write(root.join("skills/review.md"), "Review a design.").unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mb-profiles-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_persona_goes_after_the_prompt_with_its_skills_named() {
        let (dir, state) = (scratch("add"), scratch("add-state"));
        fixture(&dir.join("loupe/0.2.0"), "loupe", "", false);
        fixture(&dir.join("loupe/0.3.0"), "loupe", "", true);
        let got = add("You are @ux2.", Some("loupe"), &dir, &state);
        let skills = dir.join("loupe/0.3.0/skills");
        assert_eq!(
            got.prompt,
            format!(
                "You are @ux2.\n\n# Loupe\n\nYou design.\n\n(Your skills are in {}: read one when a task needs it.)\n",
                skills.display()
            )
        );
        assert_eq!((got.folders, got.missing), (vec![skills], None));
        // its rules, for its own runs: every command refused, as a granted rule would be
        assert_eq!(got.rules, ["Bash(npm run build:*)"]);
        // no profile: the prompt as it was
        assert_eq!(add("Hi.", None, &dir, &state), Added { prompt: "Hi.".into(), ..Default::default() });
        // the newest version, without skills/: no line, no folder
        fixture(&dir.join("loupe/0.10.0"), "loupe", "persona = \"docs/WHO.md\"", false);
        std::fs::create_dir_all(dir.join("loupe/0.10.0/docs")).unwrap();
        std::fs::write(dir.join("loupe/0.10.0/docs/WHO.md"), "Newest.").unwrap();
        let got = add("Hi.", Some("loupe"), &dir, &state);
        assert_eq!((got.prompt.as_str(), got.folders.len()), ("Hi.\n\nNewest.\n", 0));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn a_profile_this_node_lacks_is_missing_and_says_why() {
        let (dir, state) = (scratch("missing"), scratch("missing-state"));
        fixture(&dir.join("loupe"), "loupe", "", true);
        fixture(&dir.join("cairn"), "cairn", "", false);
        fixture(&dir.join("other"), "different", "", false);
        fixture(&dir.join("climbs"), "climbs", "persona = \"../loupe/AGENT.md\"\nskills = \"../loupe/skills\"", false);
        std::fs::create_dir_all(dir.join("karpathy")).unwrap();
        std::fs::write(
            dir.join("karpathy/extension.toml"),
            "[extension]\nid = \"karpathy\"\nversion = \"0.1.0\"\n\n[behavior]\n",
        )
        .unwrap();
        // `pointman remove cairn`: its files stay, turned off
        std::fs::write(state.join("enabled.json"), r#"{"off": ["cairn"]}"#).unwrap();
        let why = |id: &str| load(&dir, &state, id).unwrap_err();
        assert!(load(&dir, &state, "loupe").is_ok(), "no allowlist names it");
        assert_eq!(why("cairn"), "cairn is turned off here (`pointman add cairn` turns it on)");
        assert_eq!(why("gone"), "gone isn't installed");
        assert!(why("other").contains("is for \"different\""));
        assert_eq!(why("karpathy"), "karpathy isn't an agent profile: it has no [agent] table");
        assert_eq!(why("climbs"), "climbs: can't read its persona ../loupe/AGENT.md");
        assert_eq!(why("../x"), "\"../x\" isn't an extension id");
        let got = add("Hi.", Some("gone"), &dir, &state);
        assert_eq!((got.prompt.as_str(), got.missing), ("Hi.", Some(("gone".into(), "gone isn't installed".into()))));
        // a skills folder outside the package is left out, the persona kept
        std::fs::write(
            dir.join("climbs/extension.toml"),
            std::fs::read_to_string(dir.join("loupe/extension.toml"))
                .unwrap()
                .replace("\"loupe\"", "\"climbs\"")
                .replace("[agent]\n", "[agent]\nskills = \"../loupe/skills\"\n"),
        )
        .unwrap();
        let p = load(&dir, &state, "climbs").unwrap();
        assert_eq!((p.persona.as_str(), p.skills, p.version.as_str()), ("# Loupe\n\nYou design.", None, "0.3.0"));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn a_line_names_each_missing_dependency_and_how_to_ask() {
        let wake = serde_json::json!([
            {"id": "opendesign", "why": "makes the designs", "how": "ask an owner to run `pointman add opendesign`."},
            {"id": "figma", "why": null, "how": "ask in your thread"},
            {"id": "figma", "why": "again"},
            {"id": "plain"},
            {"id": "../x", "why": "x"},
            {"why": "no id"},
        ]);
        let (got, left_out) = parse_missing(Some(&wake)).unwrap();
        assert_eq!(got.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["opendesign", "figma", "plain"]);
        assert_eq!(left_out.len(), 2, "{left_out:?}");
        assert_eq!(
            missing_line(&got).unwrap(),
            "(Optional extensions your profile has that aren't set up for you: opendesign (makes the designs): ask \
             an owner to run `pointman add opendesign`; figma: ask in your thread; plain.)"
        );
        // one line, whatever core's words have in them
        let m = Missing { id: "x".into(), why: "two\nlines".into(), how: "a\n\nb.".into() };
        assert_eq!(
            missing_line(&[m]).unwrap(),
            "(Optional extensions your profile has that aren't set up for you: x (two lines): a b.)"
        );
        // none: nothing
        assert_eq!(missing_line(&[]), None);
        assert_eq!(parse_missing(None).unwrap(), (vec![], vec![]));
        assert_eq!(parse_missing(Some(&Value::Null)).unwrap(), (vec![], vec![]));
        assert!(parse_missing(Some(&serde_json::json!("figma"))).unwrap_err().contains("missing"));
    }

    /// The workspace's notes for an agent (AP6, MB-404): after the persona and before the `missing` line, under one
    /// heading, at most NOTES_MAX characters; none, nothing.
    #[test]
    fn notes_go_after_the_persona_and_before_the_missing_line() {
        let (dir, state) = (scratch("notes"), scratch("notes-state"));
        fixture(&dir.join("loupe/0.3.0"), "loupe", "", false);
        let missing = [Missing { id: "opendesign".into(), why: "".into(), how: "ask in your thread".into() }];
        let mut got = add("You are @ux2.", Some("loupe"), &dir, &state);
        with_notes_and_missing(&mut got.prompt, "\n  Ship on Fridays.\n\nAsk @james first.  \n", &missing);
        assert_eq!(
            got.prompt,
            "You are @ux2.\n\n# Loupe\n\nYou design.\n\n\n# Notes from your workspace\n\nShip on Fridays.\n\nAsk @james \
             first.\n\n\n(Optional extensions your profile has that aren't set up for you: opendesign: ask in your \
             thread.)\n"
        );
        // no profile: after core's prompt, still before the line
        let mut plain = "Hi.".to_string();
        with_notes_and_missing(&mut plain, "Be brief.", &missing);
        assert!(plain.starts_with("Hi.\n\n# Notes from your workspace\n\nBe brief.\n\n\n(Optional"), "{plain}");
        // none, or only space: nothing added, the line as before
        for none in ["", " \n\t "] {
            let mut p = "Hi.".to_string();
            with_notes_and_missing(&mut p, none, &[]);
            assert_eq!(p, "Hi.");
            assert_eq!(notes_part(none), None);
        }
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn notes_are_cut_at_4000_characters() {
        let heading = "# Notes from your workspace\n\n";
        let kept = |notes: &str| notes_part(notes).unwrap().strip_prefix(heading).unwrap().to_string();
        // characters, not bytes: a 2-byte é counts once
        let long = format!("{}{}", "é".repeat(NOTES_MAX - 1), "xyz");
        assert_eq!(kept(&long), format!("{}x", "é".repeat(NOTES_MAX - 1)));
        assert_eq!(kept(&"a".repeat(NOTES_MAX)).len(), NOTES_MAX, "exactly at the cap: whole");
        // leading space doesn't use up the cap
        assert_eq!(kept(&format!("\n\n{}", "a".repeat(NOTES_MAX))).len(), NOTES_MAX);
    }

    #[test]
    fn notes_are_text_or_none() {
        assert_eq!(parse_notes(None).unwrap(), "");
        assert_eq!(parse_notes(Some(&Value::Null)).unwrap(), "");
        assert_eq!(parse_notes(Some(&serde_json::json!("Be brief."))).unwrap(), "Be brief.");
        assert!(parse_notes(Some(&serde_json::json!(["x"]))).unwrap_err().contains("notes"));
    }

    #[cfg(unix)]
    #[test]
    fn paths_stay_inside_the_package() {
        let dir = scratch("inside");
        std::fs::create_dir_all(dir.join("pkg/skills")).unwrap();
        std::fs::create_dir_all(dir.join("outside")).unwrap();
        std::os::unix::fs::symlink(dir.join("outside"), dir.join("pkg/link")).unwrap();
        let pkg = dir.join("pkg");
        assert_eq!(inside(&pkg, "skills"), Some(pkg.join("skills")));
        for bad in ["", "../outside", "/etc", "link", ".hidden", "skills/../../outside"] {
            assert_eq!(inside(&pkg, bad), None, "{bad}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
