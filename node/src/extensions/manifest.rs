//! An extension's `extension.toml`, as much of it as the node uses (docs/dev/extensions.md). Core's
//! catalogue checks every manifest strictly (manifest.py) before a node ever sees it, so here
//! unknown fields are let through: a newer manifest still runs on an older node.

use std::path::Path;

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize, Debug, Clone)]
pub struct Manifest {
    pub extension: Ext,
    #[serde(default)]
    pub run: Option<Run>,
    #[serde(default)]
    pub permissions: Permissions,
    #[serde(default)]
    pub commands: Vec<Command>,
    #[serde(default)]
    pub sessions: Option<Sessions>,
    #[serde(default)]
    pub credentials: Vec<Credential>,
    #[serde(default)]
    pub panes: Vec<PaneDecl>,
    #[serde(default)]
    pub mcp: Option<toml::Value>,
    #[serde(default)]
    pub behavior: Option<toml::Value>,
    /// A JSON Schema object: its properties are the keys of `<config>/extensions/<id>/config.toml`
    /// (settings.rs, MB-383)
    #[serde(default)]
    pub settings: Option<toml::Value>,
}

#[derive(Deserialize, Debug, Clone)]
pub struct Ext {
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub version: String,
}

#[derive(Deserialize, Debug, Clone)]
pub struct Run {
    pub command: Vec<String>,
    pub runtime: String,
}

#[derive(Deserialize, Debug, Clone, Default)]
pub struct Permissions {
    #[serde(default)]
    pub secrets: Vec<String>,
    #[serde(default)]
    pub folders: Vec<String>,
}

#[derive(Deserialize, Debug, Clone)]
pub struct Command {
    pub kind: String,
    /// A field of its status (`<id>.status`) that must be true for the node to take it: Resolve's
    /// `connected`.
    #[serde(default)]
    pub ready_when: Option<String>,
    /// It saves checkpoints and carries on after a restart: a job it stopped mid-way goes back in the
    /// queue rather than failing (MB-356).
    #[serde(default)]
    pub resumable: bool,
}

#[derive(Deserialize, Debug, Clone)]
pub struct Sessions {
    #[serde(default = "claude_only")]
    pub clients: Vec<String>,
    #[serde(default)]
    pub env: Vec<String>,
}

/// One of the panes it opens (docs/dev/panes.md, "On the node: the extension's side").
#[derive(Deserialize, Debug, Clone)]
pub struct PaneDecl {
    pub id: String,
    #[serde(default)]
    pub title: String,
    /// `blocks`, `board` or `page` (what can open it, `opens`, is core's to check)
    pub format: String,
}

fn claude_only() -> Vec<String> {
    vec!["claude".into()]
}

/// A credential its health asks for until there are `needed` (MB-154), as manifest.py's Credential.
#[derive(Deserialize, Debug, Clone)]
pub struct Credential {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub help: String,
    pub item: String,
    #[serde(default = "any_value")]
    pub value: String,
    #[serde(default)]
    pub placeholder: String,
    #[serde(default = "one")]
    pub needed: u32,
    #[serde(default)]
    pub sign_in: bool,
}

fn any_value() -> String {
    ".+".into()
}

fn one() -> u32 {
    1
}

impl Manifest {
    /// `<root>/extension.toml`.
    pub fn load(root: &Path) -> Result<Manifest> {
        let path = root.join("extension.toml");
        let text = std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
        let m: Manifest = toml::from_str(&text).with_context(|| format!("{} isn't a manifest", path.display()))?;
        if !crate::behaviors::valid_id(&m.extension.id) {
            bail!("{:?} isn't an extension id", m.extension.id);
        }
        if !super::version::valid(&m.extension.version) {
            bail!("{:?} isn't a version", m.extension.version);
        }
        Ok(m)
    }

    pub fn id(&self) -> &str {
        &self.extension.id
    }

    pub fn version(&self) -> &str {
        &self.extension.version
    }

    /// A compiled extension: `bin/<id>`, run from its package (binpack, 5cce285).
    pub fn binary(&self) -> bool {
        self.run.as_ref().is_some_and(|r| r.runtime == "binary")
    }

    /// One the node runs as a process: not a behaviour or a service (no `[run]`). An MCP server for
    /// sessions (`[mcp]`, Spacesheep) runs too, and sessions reach it through the node (mcp.rs).
    pub fn runs_here(&self) -> bool {
        self.run.is_some() && self.behavior.is_none()
    }

    /// `[settings]` as JSON Schema; none is an object with no properties.
    pub fn settings_schema(&self) -> Value {
        self.settings
            .as_ref()
            .and_then(|s| serde_json::to_value(s).ok())
            .filter(Value::is_object)
            .unwrap_or_else(|| serde_json::json!({"type": "object", "properties": {}}))
    }

    pub fn command(&self, kind: &str) -> Option<&Command> {
        self.commands.iter().find(|c| c.kind == kind)
    }

    pub fn pane(&self, id: &str) -> Option<&PaneDecl> {
        self.panes.iter().find(|p| p.id == id)
    }

    /// Whether it may open the vault item `name`: listed, or under a listed `prefix.*` (manifest.py's
    /// Permissions.allows_secret).
    pub fn allows_secret(&self, name: &str) -> bool {
        self.permissions.secrets.iter().any(|s| match s.strip_suffix('*') {
            Some(prefix) => prefix.ends_with('.') && name.starts_with(prefix) && name.len() > prefix.len(),
            None => s == name,
        })
    }

    /// The credentials forms, as the heartbeat's `credentials` before counts are added.
    pub fn credential_forms(&self) -> Vec<Value> {
        self.credentials
            .iter()
            .map(|c| {
                serde_json::json!({"id": c.id, "title": c.title, "help": c.help, "item": c.item, "value": c.value,
                                   "placeholder": c.placeholder, "needed": c.needed, "sign_in": c.sign_in})
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(extra: &str) -> Manifest {
        toml::from_str(&format!(
            "[extension]\nid = \"rota\"\nname = \"Rota\"\nversion = \"0.9.1\"\nsomething_new = 1\n{extra}"
        ))
        .unwrap()
    }

    #[test]
    fn unknown_fields_are_let_through_and_kinds_found() {
        let m = manifest(
            "[run]\ncommand = [\"bin/rota\", \"serve\"]\nruntime = \"binary\"\n\
             [[commands]]\nkind = \"rota.status\"\ntitle = \"x\"\nparams = {type = \"object\"}\n\
             [sessions]\nenv = [\"CLAUDE_CODE_OAUTH_TOKEN\"]\n",
        );
        assert!(m.binary() && m.runs_here());
        assert!(m.command("rota.status").is_some() && m.command("rota.swap").is_none());
        assert_eq!(m.sessions.unwrap().clients, ["claude"]);
    }

    #[test]
    fn panes_are_read() {
        let m = manifest(
            "[[panes]]\nid = \"view\"\ntitle = \"GitHub\"\nformat = \"blocks\"\nopens = [\"link\", \"item\"]\n\
             [[panes]]\nid = \"board\"\nformat = \"board\"\n",
        );
        let view = m.pane("view").unwrap();
        assert_eq!((view.title.as_str(), view.format.as_str()), ("GitHub", "blocks"));
        assert_eq!(m.pane("board").unwrap().format, "board");
        assert!(m.pane("page").is_none() && manifest("").panes.is_empty());
    }

    #[test]
    fn secrets_by_name_or_prefix() {
        let m = manifest("[permissions]\nsecrets = [\"rota.*\", \"other_token\"]\n");
        assert!(m.allows_secret("rota.work") && m.allows_secret("other_token"));
        assert!(!m.allows_secret("rota.") && !m.allows_secret("rotation.x") && !m.allows_secret("github_token"));
    }

    #[test]
    fn behaviours_dont_run_here_and_mcp_servers_do() {
        assert!(!manifest("[behavior]\nskill = \"SKILL.md\"\n").runs_here());
        let m = manifest(
            "[run]\ncommand = [\"python\", \"-m\", \"x\"]\nruntime = \"python3.12\"\n[mcp]\nurl = \"https://x\"\n",
        );
        assert!(m.runs_here() && !m.binary() && m.mcp.is_some());
    }
}
