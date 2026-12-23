//! An extension's `extension.toml`, as much of it as the node uses (docs/dev/extensions.md). Core's
//! catalogue checks every manifest strictly (manifest.py) before a node ever sees it, so here
//! validate the root keys and the tables that decide how agents run.
//! A manifest that adds a top-level table must set `node = ">=<version>"` in `[extension]`,
//! using the first node version that understands the table.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::proto::TodaySection;

/// An unknown key in a table that changes what an agent runs with.
#[derive(Debug)]
pub(crate) struct UnknownManifestKey {
    pub name: String,
    table: &'static str,
    key: String,
}

impl std::fmt::Display for UnknownManifestKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: unknown manifest key ", self.name)?;
        if !self.table.is_empty() {
            write!(f, "{}.", self.table)?;
        }
        f.write_str(&self.key)
    }
}

impl std::error::Error for UnknownManifestKey {}

impl UnknownManifestKey {
    pub(crate) fn legacy_harness(&self) -> bool {
        self.table.is_empty() && self.key == "client"
    }
}

/// Check manifest keys even for readers that need only one part of the manifest.
pub(crate) fn parse_checked<T: serde::de::DeserializeOwned>(text: &str) -> Result<T> {
    let manifest: toml::Table = toml::from_str(text)?;
    const TABLES: &[(&str, &[&str])] = &[
        (
            "",
            &["extension", "run", "detect", "permissions", "settings", "commands", "tools", "events", "files", "mcp",
              "links", "behavior", "harness", "agent", "dependencies", "sessions", "credentials", "panels", "panes", "today",
              "settings_page"],
        ),
        ("behavior", &["skill", "harnesses", "files"]),
        ("sessions", &["harnesses", "env", "path"]),
        (
            "agent",
            &["persona", "harnesses", "harness", "model", "description", "avatar", "skills", "memory", "folder", "resident", "wakes"],
        ),
    ];
    for &(table, keys) in TABLES {
        let fields = if table.is_empty() { Some(&manifest) } else { manifest.get(table).and_then(toml::Value::as_table) };
        let Some(key) = fields.and_then(|fields| fields.keys().find(|k| !keys.contains(&k.as_str()))) else { continue };
        let extension = manifest.get("extension");
        let name = ["name", "id"]
            .iter()
            .find_map(|key| extension?.get(*key)?.as_str().filter(|s| !s.is_empty()))
            .unwrap_or("extension");
        return Err(UnknownManifestKey { name: name.into(), table, key: key.clone() }.into());
    }
    Ok(toml::Value::Table(manifest).try_into()?)
}

#[derive(Deserialize, Debug, Clone)]
pub struct Manifest {
    /// Set only by the node when creating a host from its installed version folder.
    /// An extension's TOML cannot claim release provenance.
    #[serde(skip)]
    pub(super) installed_release: bool,
    pub extension: Ext,
    #[serde(default)]
    pub run: Option<Run>,
    #[serde(default)]
    pub permissions: Permissions,
    #[serde(default)]
    pub commands: Vec<Command>,
    /// Its agent tools (`[[tools]]`), as written: [`Manifest::agent_tools`] checks them, so one that doesn't check is
    /// left out and never keeps the extension from running.
    #[serde(default)]
    pub tools: Vec<ToolDecl>,
    /// The events it sends (`[[events]]`): what `ext.wait` on the node's socket waits on (docs/dev/review.md, EXT-23).
    #[serde(default)]
    pub events: Vec<EventDecl>,
    #[serde(default)]
    pub sessions: Option<Sessions>,
    #[serde(default)]
    pub credentials: Vec<Credential>,
    #[serde(default)]
    pub panes: Vec<PaneDecl>,
    /// Its sections for Today (`[[today]]`), as written: [`Manifest::today`] checks them, so one that
    /// doesn't check is left out and never keeps the extension from running.
    #[serde(default)]
    pub today: Option<toml::Value>,
    #[serde(default)]
    pub mcp: Option<toml::Value>,
    #[serde(default)]
    pub behavior: Option<toml::Value>,
    #[serde(default)]
    harness: Option<toml::Value>,
    /// An agent profile's (AP1, MB-399): its persona and defaults for agents spawned from it (profiles.rs).
    #[serde(default)]
    pub agent: Option<toml::Value>,
    /// A JSON Schema object: its properties are the keys of `<config>/extensions/<id>/config.toml`
    /// (settings.rs, MB-383)
    #[serde(default)]
    pub settings: Option<toml::Value>,
    /// Its page in Settings (EXT-190): with no program beside it, a `configuration` (EXT-211).
    #[serde(default)]
    settings_page: Option<toml::Value>,
    /// Other extensions it needs, by id (AP4, MB-402): core checks them at spawn and at `pointman add`
    /// (dependencies.py); the node only reads them. One it can't read is left out, as an unknown field is.
    #[serde(default, deserialize_with = "dependencies")]
    pub dependencies: BTreeMap<String, Dependency>,
}

#[derive(Deserialize, Debug, Clone)]
pub struct Ext {
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub version: String,
    pub node: Option<String>,
}

/// One of its `[dependencies]`, as manifest.py's Dependency: a uv-style `version` range, `optional` (else a
/// spawn waits until it's in place) and `why` (on the setup card). A behaviour is node-wide (MB-427), so
/// there's no `on`.
#[derive(Deserialize, Debug, Clone, Default, PartialEq)]
pub struct Dependency {
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub optional: bool,
    #[serde(default)]
    pub why: Option<String>,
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
    /// It may ask for the agents this node runs and their sessions (`agents.sessions`; thread 6914).
    #[serde(default)]
    pub agents: bool,
    /// It may post text in a thread as this machine (`board.post`).
    #[serde(default)]
    pub post: bool,
    /// It reads the board's posts, as its robot member sees them (`core.call` GET `/v1/node/ext/…`; EXT-151).
    #[serde(default)]
    pub read: bool,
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
    /// Its params, as JSON Schema (a TOML table): `ext.call` checks them before the extension sees them (schema.rs).
    #[serde(default)]
    pub params: Option<toml::Value>,
}

impl Command {
    /// [`Command::params`] as JSON, when it's a table.
    pub fn params_schema(&self) -> Option<Value> {
        self.params.as_ref().and_then(|p| serde_json::to_value(p).ok()).filter(Value::is_object)
    }

    /// Whether its params have a `machine` of their own, which a `machine = true` tool can't call.
    fn takes_machine(&self) -> bool {
        self.params_schema().is_some_and(|p| !p["properties"]["machine"].is_null())
    }
}

/// One of its `[[tools]]` (manifest.py's Tool): a command agents call as an MCP tool of their own, served by the node
/// the extension runs on (docs/dev/extensions.md).
#[derive(Deserialize, Debug, Clone, PartialEq)]
pub struct ToolDecl {
    #[serde(default)]
    pub name: String,
    /// One of its own `[[commands]]`' kinds: the job a call makes.
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub description: String,
    /// `accepted` (the job's id at once, the default) or `result` (wait for the job and give what it gave back).
    #[serde(default = "accepted")]
    pub returns: String,
    /// The tool takes a `machine`, added by the node: where the job runs, this machine when it's left out (EXT-238).
    #[serde(default)]
    pub machine: bool,
}

fn accepted() -> String {
    "accepted".into()
}

/// One of its `[[events]]`. With a `key`, a field of the event's data, the node keeps its latest per name and that
/// field's value, so two reviews' `review.changed` never overwrite each other; such events are the node's alone and
/// never go to core (docs/dev/review.md, "The node's socket").
#[derive(Deserialize, Debug, Clone)]
pub struct EventDecl {
    pub name: String,
    #[serde(default)]
    pub key: Option<String>,
}

#[derive(Deserialize, Debug, Clone)]
pub struct Sessions {
    #[serde(default = "claude_only")]
    pub harnesses: Vec<String>,
    #[serde(default)]
    pub env: Vec<String>,
    /// folders of its own state folder that go first on a run's PATH (`app/bin`, MB-708): PATH itself is never an
    /// extension's to set, so two can't silently replace each other's
    #[serde(default)]
    pub path: Vec<String>,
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

/// At most this many Today sections per extension; core keeps no more either.
pub const MAX_TODAY: usize = 8;
/// A section's `target` as JSON, at most: what core's `POST …/panes` takes.
const MAX_TARGET: usize = 4096;

/// `[dependencies]`, each one that reads as a [`Dependency`]: a newer manifest's other shapes don't keep it from
/// loading here.
fn dependencies<'de, D: serde::Deserializer<'de>>(d: D) -> Result<BTreeMap<String, Dependency>, D::Error> {
    let raw = BTreeMap::<String, toml::Value>::deserialize(d)?;
    Ok(raw.into_iter().filter_map(|(id, v)| Some((id, v.try_into().ok()?))).collect())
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
    /// A sign-in form's provider whose shared OAuth client core may have (`google`, MB-841): the extension may ask
    /// for it (`oauth.shared_client`) and exchange and refresh through core (`oauth.token`), and its sign-in comes
    /// back to the shared client's redirect_uri when core has one.
    #[serde(default)]
    pub shared_client: Option<String>,
    /// The values it asks for one by one, in place of one `value` (MB-912): the apps seal them together as the item's
    /// record, `{"kind":"env","vars":{name: value}}`.
    #[serde(default)]
    pub fields: Vec<CredentialField>,
    /// An open form (MB-926): the person names each value, shown or hidden; `fields` are only the rows it starts with.
    /// The apps seal `{"kind":"env","vars":{name: value},"plain":[shown names]}`.
    #[serde(default)]
    pub open: bool,
}

/// One value of a form that asks for several (MB-912), as manifest.py's CredentialField.
#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct CredentialField {
    pub name: String,
    #[serde(default)]
    pub title: String,
    #[serde(default = "any_value")]
    pub value: String,
    #[serde(default)]
    pub placeholder: String,
    /// shown as it's typed (a URL, an email); hidden otherwise
    #[serde(default)]
    pub plain: bool,
    /// may be left empty, and an empty one isn't stored
    #[serde(default)]
    pub optional: bool,
}

impl Credential {
    /// The vault item for a label, as the apps name it: `rota.{label}` needs one; a fixed item takes one for another
    /// beside it, `grok.key` + work = `grok.key.work`, the item `/secrets add grok.key.work` makes (EXT-115). A fixed
    /// item's label is one a session hook can name (`valid_key_label`), so no key is sealed that a run can't use.
    pub fn name(&self, label: &str) -> Result<String, String> {
        let label = label.trim().to_lowercase();
        let ok = (1..=32).contains(&label.len())
            && label.chars().next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            && label.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "._-".contains(c));
        match self.item.strip_suffix("{label}") {
            Some(prefix) if ok => Ok(format!("{prefix}{label}")),
            Some(_) => Err("a label: lowercase letters, digits, . _ -".into()),
            None if label.is_empty() => Ok(self.item.clone()),
            None if super::valid_key_label(&label) => Ok(format!("{}.{label}", self.item)),
            None => Err("a label here: lowercase letters, digits and -".into()),
        }
    }

    /// Whether a vault item is one of these: a fixed item's labelled ones count toward it, as `key_labels` lists them.
    pub fn counts(&self, name: &str) -> bool {
        match self.item.strip_suffix("{label}") {
            Some(prefix) => name.starts_with(prefix) && name.len() > prefix.len(),
            None => name
                .strip_prefix(self.item.as_str())
                .is_some_and(|r| r.is_empty() || r.strip_prefix('.').is_some_and(super::valid_key_label)),
        }
    }
}

/// A pane's id, as manifest.py's: `^[a-z0-9][a-z0-9_-]{0,63}$`.
fn pane_id(id: &str) -> bool {
    let mut chars = id.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && id.len() <= 64
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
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
        let m: Manifest = parse_checked(&text).with_context(|| format!("{} isn't a manifest", path.display()))?;
        if !crate::behaviors::valid_id(&m.extension.id) {
            bail!("{:?} isn't an extension id", m.extension.id);
        }
        if !super::version::valid(&m.extension.version) {
            bail!("{:?} isn't a version", m.extension.version);
        }
        if let Some(range) = &m.extension.node {
            let node = crate::proto::VERSION;
            if super::version::in_range(node, range) != Some(true) {
                bail!("{} {} needs node {range}; this is {node}", m.id(), m.version());
            }
        }
        if m.harness.is_some() {
            crate::harnessmanifest::Manifest::parse(&text).map_err(anyhow::Error::msg)?;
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

    /// One the node runs as a process: not a behaviour, a profile or a service (no `[run]`). An MCP server
    /// for sessions (`[mcp]`, Spacesheep) runs too, and sessions reach it through the node (mcp.rs). So does one
    /// with `[run]` and a `[behavior]` (pointman-resolve's editing rules, thread 10399 [14550]): a process, whose
    /// guidance goes into every wake here as a behaviour's does (behaviors.rs).
    pub fn runs_here(&self) -> bool {
        self.run.is_some() && self.agent.is_none()
    }

    /// A behaviour: a `[behavior]` and no process.
    pub fn guidance_only(&self) -> bool {
        self.behavior.is_some() && self.run.is_none()
    }

    /// A configuration (EXT-211): only settings and a Settings page, no program; installed as a behaviour is, and a
    /// `[behavior]` beside it still adds its guidance.
    pub fn configuration(&self) -> bool {
        self.settings_page.is_some()
            && self.run.is_none()
            && self.harness.is_none()
            && self.agent.is_none()
            && self.mcp.is_none()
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

    pub fn event(&self, name: &str) -> Option<&EventDecl> {
        self.events.iter().find(|e| e.name == name)
    }

    pub fn pane(&self, id: &str) -> Option<&PaneDecl> {
        self.panes.iter().find(|p| p.id == id)
    }

    /// Its `[[tools]]` that check, and why each other one was left out. manifest.py's rules: a `name` of
    /// `^[a-z][a-z0-9_]{1,63}$` that starts with `<extension id>_`, once each; a `command` that is one of its own commands' kinds; a `description` of 1–1000
    /// characters; `returns` either `accepted` or `result`; with `machine`, a command with no `machine` param of its own.
    pub fn agent_tools(&self) -> (Vec<ToolDecl>, Vec<String>) {
        let (mut ok, mut problems): (Vec<ToolDecl>, Vec<String>) = (vec![], vec![]);
        for t in &self.tools {
            let mut chars = t.name.chars();
            let named = chars.next().is_some_and(|c| c.is_ascii_lowercase())
                && (2..=64).contains(&t.name.len())
                && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
            let why = if !named {
                Some("name: lowercase letters, digits and _, starting with a letter, 2 to 64 long".to_string())
            } else if !t.name.starts_with(&format!("{}_", self.extension.id)) {
                Some(format!("name: starts with {}_", self.extension.id))
            } else if ok.iter().any(|o| o.name == t.name) {
                Some("there's one already".to_string())
            } else if self.command(&t.command).is_none() {
                Some(format!("command {:?} isn't one of its commands", t.command))
            } else if !(1..=1000).contains(&t.description.chars().count()) {
                Some("description: 1–1000 characters".to_string())
            } else if !matches!(t.returns.as_str(), "accepted" | "result") {
                Some(format!("returns {:?}: accepted or result", t.returns))
            } else if t.machine && self.command(&t.command).is_some_and(Command::takes_machine) {
                Some(format!("machine: command {:?} has a machine param of its own", t.command))
            } else {
                None
            };
            match why {
                None => ok.push(t.clone()),
                Some(why) => problems.push(format!("tool {}: {why}", t.name)),
            }
        }
        (ok, problems)
    }

    /// Its `[[today]]` sections that check (docs/dev/today.md, "Extensions' sections"), as the node reports
    /// them to core, and why each other one was left out. Core's manifest.py has the same rules: an `id`
    /// as a pane's, once each; a `title` of 1–60 characters; `pane` one of its own `[[panes]]`, of format
    /// `blocks` (Today opens it as a blocks pane); `target` a table (`{}` when left out) of at most 4096
    /// bytes as JSON; at most [`MAX_TODAY`].
    pub fn today(&self) -> (Vec<TodaySection>, Vec<String>) {
        let (mut ok, mut problems): (Vec<TodaySection>, Vec<String>) = (vec![], vec![]);
        let entries = match &self.today {
            None => return (ok, problems),
            Some(toml::Value::Array(a)) => a.as_slice(),
            Some(_) => return (ok, vec!["today: a list of tables, as [[today]]".into()]),
        };
        for (n, entry) in entries.iter().enumerate() {
            match self.today_section(entry) {
                Ok(s) if ok.iter().any(|o| o.id == s.id) => {
                    problems.push(format!("today {}: there's one already", s.id))
                }
                Ok(s) if ok.len() == MAX_TODAY => problems.push(format!("today {}: at most {MAX_TODAY}", s.id)),
                Ok(s) => ok.push(s),
                Err(why) => problems.push(format!("today #{}: {why}", n + 1)),
            }
        }
        (ok, problems)
    }

    fn today_section(&self, entry: &toml::Value) -> Result<TodaySection, String> {
        let t = entry.as_table().ok_or("a table")?;
        let text = |key: &str| t.get(key).and_then(toml::Value::as_str).ok_or(format!("{key}: a string"));
        let id = text("id")?;
        if !pane_id(id) {
            return Err(format!("id {id:?}: as a pane's, lowercase letters, digits, _ and -"));
        }
        let title = text("title")?;
        if !(1..=60).contains(&title.chars().count()) {
            return Err(format!("{id}: title: 1–60 characters"));
        }
        let pane = text("pane")?;
        match self.pane(pane) {
            None => return Err(format!("{id}: pane {pane:?} isn't one of its [[panes]]")),
            Some(p) if p.format != "blocks" => {
                return Err(format!("{id}: pane {pane:?} is a {} pane; Today opens blocks panes", p.format))
            }
            Some(_) => {}
        }
        let target = match t.get("target") {
            None => Value::Object(Default::default()),
            Some(v @ toml::Value::Table(_)) => serde_json::to_value(v).map_err(|e| format!("{id}: target: {e}"))?,
            Some(_) => return Err(format!("{id}: target: a table, as {{}} or {{url = \"…\"}}")),
        };
        if target.to_string().len() > MAX_TARGET {
            return Err(format!("{id}: target: at most {MAX_TARGET} bytes as JSON"));
        }
        Ok(TodaySection { id: id.into(), title: title.into(), pane: pane.into(), target })
    }

    /// Whether it may open the vault item `name`: listed, or under a listed `prefix.*` (manifest.py's
    /// Permissions.allows_secret).
    pub fn allows_secret(&self, name: &str) -> bool {
        self.permissions.secrets.iter().any(|s| match s.strip_suffix('*') {
            Some(prefix) => prefix.ends_with('.') && name.starts_with(prefix) && name.len() > prefix.len(),
            None => s == name,
        })
    }

    /// The prefixes it may list the vault's names under (`secret.list`): its own (`<id>.`), and each `<ext>.*` of its
    /// permissions (`github.` for `github.*`, as tuis reads the github extension's accounts, EXT-36). Only whole
    /// `<ext>.` prefixes, as core's `/v1/node/vault` takes: a `github.work.*` gives none.
    pub fn secret_prefixes(&self) -> Vec<String> {
        let mut out = vec![format!("{}.", self.id())];
        for s in &self.permissions.secrets {
            if let Some(prefix) = s.strip_suffix('*').filter(|p| p.ends_with('.') && p.matches('.').count() == 1) {
                if !out.iter().any(|o| o == prefix) {
                    out.push(prefix.to_string());
                }
            }
        }
        out
    }

    /// Whether it may list the names under `prefix`: one of its [`secret_prefixes`](Self::secret_prefixes), each an
    /// extension's id and a dot, as core lists them. What's listed is still only what it may open.
    pub fn lists_secrets(&self, prefix: &str) -> bool {
        self.secret_prefixes().iter().any(|p| p == prefix)
    }

    /// Whether one of its sign-in forms names `provider` as its `shared_client` (MB-841): only then may it ask the node
    /// for that provider's shared client, or exchange and refresh through it.
    pub fn shares_client(&self, provider: &str) -> bool {
        let named = |c: &Credential| c.sign_in && c.shared_client.as_deref() == Some(provider);
        !provider.is_empty() && self.credentials.iter().any(named)
    }

    /// The credentials forms, as the heartbeat's `credentials` before counts are added.
    pub fn credential_forms(&self) -> Vec<Value> {
        self.credentials
            .iter()
            .map(|c| {
                serde_json::json!({"id": c.id, "title": c.title, "help": c.help, "item": c.item, "value": c.value,
                                   "placeholder": c.placeholder, "needed": c.needed, "sign_in": c.sign_in,
                                   "fields": c.fields, "open": c.open})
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
        assert_eq!(m.command("rota.status").unwrap().params_schema(), Some(serde_json::json!({"type": "object"})));
        assert_eq!(m.sessions.unwrap().harnesses, ["claude"]);
    }

    #[test]
    fn a_settings_page_is_a_known_table() {
        let text = "[extension]\nid = \"ambient\"\nversion = \"0.1.0\"\n\
                    [settings_page]\nkeys = [\"app.panes.opacity\"]\n";
        assert!(parse_checked::<Manifest>(text).is_ok());
    }

    #[test]
    fn only_a_sign_in_form_that_names_a_provider_shares_its_client() {
        let form = "[[credentials]]\nid = \"account\"\ntitle = \"x\"\nitem = \"rota.{label}\"\n";
        let m = manifest(&format!("{form}sign_in = true\nshared_client = \"google\"\n"));
        assert!(m.shares_client("google"));
        assert!(!m.shares_client("github") && !m.shares_client(""));
        // a form that doesn't sign in shares nothing (MB-841)
        assert!(!manifest(&format!("{form}shared_client = \"google\"\n")).shares_client("google"));
        assert!(!manifest(&format!("{form}sign_in = true\n")).shares_client("google"));
    }

    #[test]
    fn a_forms_fields_go_to_the_heartbeat_with_every_key() {
        let m = manifest(
            "[[credentials]]\nid = \"login\"\ntitle = \"Test login\"\nitem = \"browser.{label}\"\nneeded = 0\n\
             [[credentials.fields]]\nname = \"URL\"\ntitle = \"Sign-in page\"\nvalue = \"https://\\\\S+\"\nplain = true\n\
             [[credentials.fields]]\nname = \"PASSWORD\"\ntitle = \"Password\"\n\
             [[credentials.fields]]\nname = \"ACCESS_CLIENT_ID\"\ntitle = \"Access client ID\"\nplain = true\n\
             optional = true\n",
        );
        let forms = m.credential_forms();
        // MB-912: each field with all its keys, so a missing `plain` is never read as shown
        assert_eq!(
            forms[0]["fields"],
            serde_json::json!([
                {"name": "URL", "title": "Sign-in page", "value": "https://\\S+", "placeholder": "", "plain": true,
                 "optional": false},
                {"name": "PASSWORD", "title": "Password", "value": ".+", "placeholder": "", "plain": false,
                 "optional": false},
                {"name": "ACCESS_CLIENT_ID", "title": "Access client ID", "value": ".+", "placeholder": "",
                 "plain": true, "optional": true},
            ])
        );
        // a form without fields sends an empty list, as before otherwise
        let plain = manifest("[[credentials]]\nid = \"account\"\ntitle = \"x\"\nitem = \"rota.{label}\"\n");
        assert_eq!(plain.credential_forms()[0]["fields"], serde_json::json!([]));
        assert_eq!(plain.credential_forms()[0]["value"], ".+");
        // MB-926: the heartbeat always says whether a form is open, false unless the manifest says so
        assert_eq!(plain.credential_forms()[0]["open"], false);
        assert_eq!(forms[0]["open"], false);
    }

    #[test]
    fn an_open_form_says_so_in_the_heartbeat_with_its_first_rows() {
        let m = manifest(
            "[[credentials]]\nid = \"login\"\ntitle = \"Test login\"\nitem = \"browser.{label}\"\nneeded = 0\n\
             open = true\nsign_in = true\n",
        );
        let form = &m.credential_forms()[0];
        assert_eq!(
            (&form["open"], &form["sign_in"], &form["fields"]),
            (&serde_json::json!(true), &serde_json::json!(true), &serde_json::json!([]))
        );
        let rows = manifest(
            "[[credentials]]\nid = \"login\"\ntitle = \"Login\"\nitem = \"browser.{label}\"\nopen = true\n\
             [[credentials.fields]]\nname = \"URL\"\ntitle = \"Sign-in page\"\nplain = true\n",
        );
        let form = &rows.credential_forms()[0];
        assert_eq!(form["open"], true);
        assert_eq!(form["fields"][0]["name"], "URL");
    }

    #[test]
    fn a_fixed_item_takes_a_label_for_another_one() {
        let form = |item: &str| Credential {
            id: "key".into(),
            title: String::new(),
            help: String::new(),
            item: item.into(),
            value: any_value(),
            placeholder: String::new(),
            needed: 1,
            sign_in: false,
            shared_client: None,
            fields: vec![],
            open: false,
        };
        let (grok, rota) = (form("grok.key"), form("rota.{label}"));
        assert_eq!(grok.name(""), Ok("grok.key".into()));
        assert_eq!(grok.name(" Work "), Ok("grok.key.work".into()));
        assert_eq!(rota.name("work"), Ok("rota.work".into()));
        assert!(rota.name("").is_err() && grok.name("../x").is_err() && grok.name(&"a".repeat(33)).is_err());
        // a fixed item's label is one a session hook can name: no _ or . (rota's keep theirs)
        assert!(grok.name("my_key").is_err() && grok.name("a.b").is_err());
        assert_eq!(rota.name("my_key"), Ok("rota.my_key".into()));
        let names =
            ["grok.key", "grok.key.work", "grok.key.", "grok.keys", "grok.key.my_key", "grok.key.a.b", "rota.work"];
        assert_eq!(names.map(|n| grok.counts(n)), [true, true, false, false, false, false, false]);
        assert!(rota.counts("rota.work") && !rota.counts("rota."));
    }

    #[test]
    fn events_are_read_with_their_key() {
        let m = manifest(
            "[[events]]\nname = \"rota.status\"\ndescription = \"x\"\n\
             [[events]]\nname = \"rota.changed\"\nkey = \"account\"\ndescription = \"y\"\n",
        );
        assert_eq!(m.event("rota.status").map(|e| e.key.clone()), Some(None));
        assert_eq!(m.event("rota.changed").and_then(|e| e.key.as_deref()), Some("account"));
        assert!(m.event("rota.nope").is_none());
        assert!(manifest("").events.is_empty());
    }

    #[test]
    fn tools_that_check_are_kept_and_the_rest_left_out() {
        let m = manifest(
            "[[commands]]\nkind = \"resolve.plan\"\n[[commands]]\nkind = \"resolve.apply\"\n\
             [[tools]]\nname = \"rota_plan\"\ncommand = \"resolve.plan\"\ndescription = \"Plan an edit\"\n\
             returns = \"result\"\n\
             [[tools]]\nname = \"rota_apply\"\ncommand = \"resolve.apply\"\ndescription = \"Apply it\"\n\
             something_new = true\n\
             [[tools]]\nname = \"rota_plan\"\ncommand = \"resolve.plan\"\ndescription = \"Twice\"\n\
             [[tools]]\nname = \"Resolve\"\ncommand = \"resolve.plan\"\ndescription = \"Caps\"\n\
             [[tools]]\nname = \"rota_gone\"\ncommand = \"resolve.nope\"\ndescription = \"x\"\n\
             [[tools]]\nname = \"rota_silent\"\ncommand = \"resolve.plan\"\ndescription = \"\"\n\
             [[tools]]\nname = \"other_plan\"\ncommand = \"resolve.plan\"\ndescription = \"x\"\n\
             [[tools]]\nname = \"rota_odd\"\ncommand = \"resolve.plan\"\ndescription = \"x\"\nreturns = \"later\"\n",
        );
        let (ok, problems) = m.agent_tools();
        let got: Vec<(&str, &str)> = ok.iter().map(|t| (t.name.as_str(), t.returns.as_str())).collect();
        assert_eq!(got, [("rota_plan", "result"), ("rota_apply", "accepted")]);
        let says = |bit: &str| problems.iter().any(|p| p.contains(bit));
        assert!(says("tool rota_plan: there's one already"), "{problems:?}");
        assert!(says("tool Resolve: name:"), "{problems:?}");
        assert!(says("tool rota_gone: command \"resolve.nope\" isn't one of its commands"), "{problems:?}");
        assert!(says("tool rota_silent: description"), "{problems:?}");
        assert!(says("tool rota_odd: returns"), "{problems:?}");
        assert!(says("tool other_plan: name: starts with rota_"), "{problems:?}");
        assert_eq!(problems.len(), 6, "{problems:?}");
        assert!(manifest("").agent_tools() == (vec![], vec![]));
        // `machine = true` (EXT-238): kept, unless its command has a `machine` param of its own
        let m = manifest(
            "[[commands]]\nkind = \"resolve.plan\"\n\
             [[commands]]\nkind = \"resolve.on\"\nparams = { type = \"object\", properties = { machine = {} } }\n\
             [[tools]]\nname = \"rota_plan\"\ncommand = \"resolve.plan\"\ndescription = \"x\"\nmachine = true\n\
             [[tools]]\nname = \"rota_on\"\ncommand = \"resolve.on\"\ndescription = \"x\"\nmachine = true\n\
             [[tools]]\nname = \"rota_here\"\ncommand = \"resolve.on\"\ndescription = \"x\"\n",
        );
        let (ok, problems) = m.agent_tools();
        let got: Vec<(&str, bool)> = ok.iter().map(|t| (t.name.as_str(), t.machine)).collect();
        assert_eq!(got, [("rota_plan", true), ("rota_here", false)]);
        assert_eq!(problems, ["tool rota_on: machine: command \"resolve.on\" has a machine param of its own"]);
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
    fn todays_sections_that_check_are_kept_and_the_rest_left_out() {
        let panes = "[[panes]]\nid = \"accounts\"\ntitle = \"Accounts\"\nformat = \"blocks\"\n\
                     [[panes]]\nid = \"board\"\ntitle = \"Board\"\nformat = \"board\"\n";
        let m = manifest(&format!(
            "{panes}[[today]]\nid = \"accounts\"\ntitle = \"Accounts\"\npane = \"accounts\"\n\
             [[today]]\nid = \"one-repo\"\ntitle = \"Reviews\"\npane = \"accounts\"\ntarget = {{repo = \"a/b\", n = 2}}\n\
             something_new = true\n\
             [[today]]\nid = \"accounts\"\ntitle = \"Again\"\npane = \"accounts\"\n\
             [[today]]\nid = \"board\"\ntitle = \"Board\"\npane = \"board\"\n\
             [[today]]\nid = \"gone\"\ntitle = \"Gone\"\npane = \"nope\"\n\
             [[today]]\nid = \"Caps\"\ntitle = \"Caps\"\npane = \"accounts\"\n\
             [[today]]\nid = \"untitled\"\ntitle = \"\"\npane = \"accounts\"\n\
             [[today]]\nid = \"aimed\"\ntitle = \"Aimed\"\npane = \"accounts\"\ntarget = \"x\"\n\
             [[today]]\ntitle = \"No id\"\npane = \"accounts\"\n"
        ));
        let (ok, problems) = m.today();
        let got: Vec<Value> = ok.iter().map(|s| serde_json::to_value(s).unwrap()).collect();
        assert_eq!(
            got,
            [
                serde_json::json!({"id": "accounts", "title": "Accounts", "pane": "accounts", "target": {}}),
                serde_json::json!({"id": "one-repo", "title": "Reviews", "pane": "accounts", "target": {"repo": "a/b", "n": 2}}),
            ]
        );
        let says = |bit: &str| problems.iter().any(|p| p.contains(bit));
        assert!(says("today accounts: there's one already"), "{problems:?}");
        assert!(says("board: pane \"board\" is a board pane; Today opens blocks panes"), "{problems:?}");
        assert!(says("gone: pane \"nope\" isn't one of its [[panes]]"), "{problems:?}");
        assert!(says("id \"Caps\""), "{problems:?}");
        assert!(says("untitled: title: 1–60 characters"), "{problems:?}");
        assert!(says("aimed: target: a table"), "{problems:?}");
        assert!(says("today #9: id: a string"), "{problems:?}");
        assert_eq!(problems.len(), 7, "{problems:?}");
        assert_eq!(manifest(panes).today(), (vec![], vec![]));
        // not a list of tables: none kept, and the extension still loads
        let m: Manifest = toml::from_str("today = 3\n[extension]\nid = \"rota\"\nversion = \"0.9.1\"\n").unwrap();
        let (ok, problems) = m.today();
        assert!(ok.is_empty() && problems == ["today: a list of tables, as [[today]]"]);
    }

    #[test]
    fn at_most_eight_sections_and_a_small_target() {
        let mut text = "[[panes]]\nid = \"p\"\ntitle = \"P\"\nformat = \"blocks\"\n".to_string();
        for n in 0..9 {
            text.push_str(&format!("[[today]]\nid = \"s{n}\"\ntitle = \"S\"\npane = \"p\"\n"));
        }
        text.push_str(&format!(
            "[[today]]\nid = \"big\"\ntitle = \"B\"\npane = \"p\"\ntarget = {{x = \"{}\"}}\n",
            "a".repeat(5000)
        ));
        let (ok, problems) = manifest(&text).today();
        assert_eq!(ok.len(), MAX_TODAY);
        assert_eq!(problems, ["today s8: at most 8", "today #10: big: target: at most 4096 bytes as JSON"]);
    }

    #[test]
    fn secrets_by_name_or_prefix() {
        let m = manifest("[permissions]\nsecrets = [\"rota.*\", \"other_token\"]\n");
        assert!(m.allows_secret("rota.work") && m.allows_secret("other_token"));
        assert!(!m.allows_secret("rota.") && !m.allows_secret("rotation.x") && !m.allows_secret("github_token"));
    }

    #[test]
    fn secrets_are_listed_under_its_own_prefix_or_one_its_permissions_cover() {
        let m = manifest("[permissions]\nsecrets = [\"github.*\", \"other_token\", \"github.*\", \"github.work.*\"]\n");
        assert_eq!(m.secret_prefixes(), [format!("{}.", m.id()), "github.".to_string()]);
        let own = format!("{}.", m.id());
        for (prefix, may) in [
            (own.as_str(), true),
            ("github.", true),
            ("github.work", false),
            ("git", false),
            ("githubx.", false),
            ("other_token", false),
            ("linear.", false),
            ("github.work.", false),
            ("", false),
        ] {
            assert_eq!(m.lists_secrets(prefix), may, "{prefix:?}");
        }
    }

    #[test]
    fn dependencies_are_read_without_on() {
        let m = manifest(
            "[dependencies]\nopendesign = { version = \">=0.1,<1\", why = \"makes the designs\" }\n\
             figma = { optional = true, why = \"reads your files\", on = true }\n\
             github = {}\nshorthand = \">=1\"\n",
        );
        let got: Vec<(&str, &Dependency)> = m.dependencies.iter().map(|(id, d)| (id.as_str(), d)).collect();
        let dep = |version: Option<&str>, optional, why: Option<&str>| Dependency {
            version: version.map(str::to_string),
            optional,
            why: why.map(str::to_string),
        };
        assert_eq!(
            got,
            [
                ("figma", &dep(None, true, Some("reads your files"))),
                ("github", &dep(None, false, None)),
                ("opendesign", &dep(Some(">=0.1,<1"), false, Some("makes the designs"))),
            ],
            "`on` is let through, and one it can't read left out"
        );
        assert!(manifest("").dependencies.is_empty());
    }

    #[test]
    fn behaviours_and_profiles_dont_run_here_and_mcp_servers_do() {
        assert!(!manifest("[behavior]\nskill = \"SKILL.md\"\n").runs_here());
        assert!(manifest("[behavior]\nskill = \"SKILL.md\"\n").guidance_only());
        // only settings and their page (EXT-211), its guidance beside them or not
        let page = "[settings_page]\nkeys = [\"app.panes.opacity\"]\n";
        assert!(manifest(page).configuration() && !manifest(page).runs_here());
        assert!(manifest(&format!("[behavior]\nskill = \"SKILL.md\"\n{page}")).configuration());
        assert!(!manifest("[behavior]\nskill = \"SKILL.md\"\n").configuration());
        // a process that carries guidance is a process (pointman-resolve's editing rules, thread 10399 [14550])
        let m = manifest(
            "[run]\ncommand = [\"python\", \"-m\", \"x\"]\nruntime = \"python3.12\"\n\
             [behavior]\nskill = \"SKILLS.md\"\nfiles = [\"skills\"]\n",
        );
        assert!(m.runs_here() && !m.guidance_only() && m.behavior.is_some());
        // a profile's tables are let through, the ones only core reads yet too
        let m = manifest(
            "[agent]\npersona = \"AGENT.md\"\nharnesses = [\"claude\"]\nskills = \"skills\"\n\
             [agent.wakes]\nchannels = [\"design\"]\n\
             [dependencies]\nopendesign = { version = \">=0.1,<1\", why = \"makes the designs\" }\n\
             [permissions]\nrules = [\"Bash(npm run build:*)\"]\ncapabilities = [\"projects\"]\n",
        );
        assert!(m.agent.is_some() && !m.runs_here() && m.permissions.secrets.is_empty());
        let m = manifest(
            "[run]\ncommand = [\"python\", \"-m\", \"x\"]\nruntime = \"python3.12\"\n[mcp]\nurl = \"https://x\"\n",
        );
        assert!(m.runs_here() && !m.binary() && m.mcp.is_some());
    }
}
