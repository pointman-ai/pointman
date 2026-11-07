//! The workspace's MCP servers as writes (VEL-46): Settings › Extensions' Add MCP Server… and a server's form, as the
//! Swift app has them (ios/MessageBoard/Settings/McpServerDraft.swift, Networking/V1/BoardV1+McpServers.swift). A
//! server is an extension of kind `mcp`: a URL (or the command that starts it), signing in with headers whose values
//! are vault secrets by name, or OAuth; on every machine or some.
//!
//! `McpDraft` is Swift's McpServerDraft: what the form edits, what's wrong with it yet, and what goes to core (the
//! whole server, an Add's and an Edit's alike). Saving shows the server in `Board::extensions` at once and tells core
//! after (CreateMcpServer, or UpdateMcpServer with every field); removing takes it out at once (DeleteMcpServer). One
//! core turns down is put back as it was, unless it's been changed again since, and its line waits in
//! `take_refused`.
//!
//! Which agents get it (Swift's grant and revoke after a save) isn't in the draft's writes: the form shows them.

use serde_json::{Map, Value, json};

use crate::writes::Back;
use crate::{Extension, FixtureBoard, from, pb};

/// How it's reached: by a URL, or a command each machine's node starts (core's `transport`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Transport {
    #[default]
    Http,
    Stdio,
}

/// How an http server signs in: not at all, with headers from the vault, or OAuth (each person once).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Auth {
    #[default]
    None,
    Header,
    Oauth,
}

impl Transport {
    pub const ALL: [Transport; 2] = [Transport::Http, Transport::Stdio];
}

impl Auth {
    pub const ALL: [Auth; 3] = [Auth::None, Auth::Header, Auth::Oauth];
}

/// A header (`Authorization`) or variable (`LINEAR_API_KEY`) and the vault item its whole value comes from ("" until
/// one is picked). Never a value: the form names a secret, never types one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct McpSecret {
    pub key: String,
    pub secret: String,
}

/// A server as it's being added or changed (Swift's McpServerDraft).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpDraft {
    pub name: String,
    pub transport: Transport,
    pub url: String,
    pub command: String,
    /// the command's arguments as typed: spaces between, quotes around one with a space in it
    pub args: String,
    pub auth: Auth,
    /// an http server's headers (auth `Header`), or a stdio server's environment
    pub secrets: Vec<McpSecret>,
    /// the agents it's for, by handle (granted each on its own, not in the server's body)
    pub agents: Vec<String>,
    /// on every machine, ones that join later too
    pub all_nodes: bool,
    /// else these machines, by name (none: on no machine)
    pub nodes: Vec<String>,
}

impl Default for McpDraft {
    fn default() -> Self {
        McpDraft {
            name: String::new(),
            transport: Transport::Http,
            url: String::new(),
            command: String::new(),
            args: String::new(),
            auth: Auth::None,
            secrets: vec![],
            agents: vec![],
            all_nodes: true,
            nodes: vec![],
        }
    }
}

/// Whether an extension is an MCP server (kind `mcp`), so its row opens the server's form.
pub fn is_server(e: &Extension) -> bool {
    e.kind == pb::extension::Kind::KIND_MCP
}

/// A machine as a ref names it: its name, else its id.
fn machine(m: &pb::MachineRef) -> String {
    if m.name.is_empty() { m.id.clone() } else { m.name.clone() }
}

/// Where a scope says it is: None every node (core's `all`, or unset), else these machines.
fn machines(scope: &pb::extension::Scope) -> Option<Vec<String>> {
    (!scope.all).then(|| scope.machines.iter().map(machine).filter(|m| !m.is_empty()).collect())
}

impl McpDraft {
    /// The form for a server that's there (Swift's `McpServerDraft(McpServer(e))`): its secrets sorted by name, its
    /// arguments as they'd be typed. None: not an MCP server.
    pub fn of(e: &Extension) -> Option<McpDraft> {
        if !is_server(e) {
            return None;
        }
        let none = pb::McpServer::default();
        let s = e.mcp_server.as_option().unwrap_or(&none);
        let stdio = s.transport.as_known() == Some(pb::mcp_server::Transport::TRANSPORT_STDIO)
            || (s.transport.as_known() != Some(pb::mcp_server::Transport::TRANSPORT_HTTP) && s.command.is_some());
        let refs = if stdio { &s.env } else { &s.headers };
        let mut secrets: Vec<McpSecret> = refs.iter().map(|(k, v)| McpSecret { key: k.clone(), secret: secret_name(v).to_string() }).collect();
        secrets.sort_by(|a, b| a.key.cmp(&b.key));
        let auth = if s.oauth {
            Auth::Oauth
        } else if s.headers.is_empty() {
            Auth::None
        } else {
            Auth::Header
        };
        // the extension's scope first, then the server's, as Swift's Extension reads it; unset: every node
        let scope = e.scope.as_option().or(s.scope.as_option()).and_then(machines);
        let agents = if e.agents.is_empty() { &s.agents } else { &e.agents };
        Some(McpDraft {
            name: e.id.clone(),
            transport: if stdio { Transport::Stdio } else { Transport::Http },
            url: s.url.clone().unwrap_or_default(),
            command: s.command.clone().unwrap_or_default(),
            args: joined(&s.args),
            auth,
            secrets,
            agents: agents.iter().map(|a| a.name.clone()).filter(|h| !h.is_empty()).collect(),
            all_nodes: scope.is_none(),
            nodes: scope.unwrap_or_default(),
        })
    }

    /// A new header, as most servers want it.
    pub fn header() -> McpSecret {
        McpSecret { key: "Authorization".into(), secret: String::new() }
    }

    /// Whether the secrets go in headers (an http server signed in with one) or the environment (stdio).
    pub fn uses_secrets(&self) -> bool {
        self.transport == Transport::Stdio || self.auth == Auth::Header
    }

    // ---- what's wrong (Swift's words)

    pub fn name_problem(&self) -> Option<&'static str> {
        if self.name.is_empty() {
            return None;
        }
        if !valid_name(&self.name) {
            return Some("A name is up to 32 lowercase letters, digits, - and _, starting with a letter or digit.");
        }
        if reserved(&self.name) {
            return Some("That name is the board's own.");
        }
        None
    }

    pub fn url_problem(&self) -> Option<&'static str> {
        if self.transport != Transport::Http || self.url.is_empty() {
            return None;
        }
        (!url_ok(self.url.trim())).then_some("A URL starts with https:// (or http://).")
    }

    pub fn key_problem(&self, s: &McpSecret) -> Option<&'static str> {
        if s.key.is_empty() {
            return None;
        }
        if self.transport == Transport::Stdio {
            let ok = s.key.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && s.key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            return (!ok).then_some("A variable's name is letters, digits and _.");
        }
        let ok = s.key.chars().all(|c| c.is_ascii_alphanumeric() || "!#$%&'*+.^_`|~-".contains(c));
        (!ok).then_some("A header's name has no spaces or colons.")
    }

    /// The first thing that stops it being saved, in words, or None when it can be.
    pub fn problem(&self) -> Option<String> {
        if self.name.is_empty() {
            return Some("Give it a name.".into());
        }
        if let Some(p) = self.name_problem() {
            return Some(p.into());
        }
        match self.transport {
            Transport::Http => {
                if self.url.trim().is_empty() {
                    return Some("Give it the server's URL.".into());
                }
                if let Some(p) = self.url_problem() {
                    return Some(p.into());
                }
            }
            Transport::Stdio => {
                if self.command.trim().is_empty() {
                    return Some("Give it the command that starts it.".into());
                }
            }
        }
        if !self.uses_secrets() {
            return None;
        }
        let http = self.transport == Transport::Http;
        if http && self.secrets.is_empty() {
            return Some("Add the header it signs in with.".into());
        }
        for s in &self.secrets {
            if s.key.is_empty() {
                return Some(if http { "Name each header." } else { "Name each variable." }.into());
            }
            if let Some(p) = self.key_problem(s) {
                return Some(p.into());
            }
            if s.secret.is_empty() {
                return Some(format!("Pick the secret for {}.", s.key));
            }
        }
        let mut keys: Vec<String> = self.secrets.iter().map(|s| s.key.to_lowercase()).collect();
        keys.sort();
        keys.dedup();
        if keys.len() != self.secrets.len() {
            return Some(if http { "A header is there twice." } else { "A variable is there twice." }.into());
        }
        None
    }

    // ---- what goes to core

    /// The headers' or variables' references, `secret:NAME` each (the first of a name twice).
    fn refs(&self) -> Map<String, Value> {
        let mut out = Map::new();
        if self.uses_secrets() {
            for s in &self.secrets {
                out.entry(s.key.trim().to_string()).or_insert_with(|| json!(format!("secret:{}", s.secret)));
            }
        }
        out
    }

    /// Where it is, as core's Extension.Scope: every node, or its machines by name (none of them: `{}`, on no machine).
    pub fn scope_json(&self) -> Value {
        if self.all_nodes {
            json!({"all": true})
        } else if self.nodes.is_empty() {
            json!({})
        } else {
            json!({"machines": self.nodes.iter().map(|n| json!({"name": n})).collect::<Vec<_>>()})
        }
    }

    /// The server as core takes it (CreateMcpServer's `mcpServer`, UpdateMcpServer's `changes`), in protobuf's JSON as
    /// Swift's `McpServerDraft.server` sends it: a URL, OAuth and its headers; or a command, its arguments and its
    /// environment; and where it is. Never its agents, nor its name (the request has that).
    pub fn server_json(&self) -> Value {
        let mut s = json!({"scope": self.scope_json()});
        match self.transport {
            Transport::Http => {
                s["transport"] = json!("TRANSPORT_HTTP");
                s["url"] = json!(self.url.trim());
                s["oauth"] = json!(self.auth == Auth::Oauth);
                s["headers"] = Value::Object(self.refs());
            }
            Transport::Stdio => {
                s["transport"] = json!("TRANSPORT_STDIO");
                s["command"] = json!(self.command.trim());
                s["args"] = json!(split(&self.args));
                s["env"] = Value::Object(self.refs());
            }
        }
        s
    }

    /// The server as core keeps it, named.
    pub fn server(&self) -> pb::McpServer {
        let mut v = self.server_json();
        v["name"] = json!({"id": self.name});
        from(v)
    }

    /// The server's row as it shows at once, before core's answer: `was` (an edit's) with this server and scope, or a
    /// new one, on no node yet (an OAuth one waiting for you to sign in).
    pub fn extension(&self, was: Option<&Extension>) -> Extension {
        let mut e: Extension = match was {
            Some(e) => e.clone(),
            None => from(json!({"id": self.name, "name": self.name, "version": "", "kind": "KIND_MCP", "runsIn": "RUNS_IN_NODE",
                                "state": "STATE_AVAILABLE", "adds": ["ADDS_MCP"]})),
        };
        let mut server = self.server();
        if let Some(old) = was.and_then(|w| w.mcp_server.as_option()) {
            server.agents = old.agents.clone();
            server.signed_in = old.signed_in.clone();
        }
        e.mcp_server = server.into();
        e.scope = from::<pb::extension::Scope>(self.scope_json()).into();
        let oauth_before = was.and_then(|w| w.mcp_server.as_option()).is_some_and(|s| s.oauth);
        if self.auth == Auth::Oauth && self.transport == Transport::Http && !oauth_before {
            e.state = pb::extension::State::STATE_NEEDS_SIGN_IN.into();
            e.sign_in = from::<pb::extension::SignInState>(json!({"per": "PER_PERSON", "signedIn": false})).into();
        }
        e
    }

    /// Whether there's anything to save over `old`: the server, or who it's for.
    pub fn differs(&self, old: &McpDraft) -> bool {
        self.server_json() != old.server_json() || {
            let (mut a, mut b) = (self.agents.clone(), old.agents.clone());
            a.sort();
            b.sort();
            a != b
        }
    }
}

/// The vault item a reference names: `secret:LINEAR_KEY` → `LINEAR_KEY`.
pub fn secret_name(value: &str) -> &str {
    value.strip_prefix("secret:").unwrap_or(value)
}

/// The board's own servers' names (core refuses them, 409), as `pointman import-mcp` skips them.
pub fn reserved(name: &str) -> bool {
    name == "pointman" || name == "message-board" || name.starts_with("pointman-")
}

/// Core's pattern for a name: `^[a-z0-9][a-z0-9_-]{0,31}$`.
pub fn valid_name(name: &str) -> bool {
    let mut cs = name.chars();
    cs.next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name.len() <= 32
        && cs.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

/// An http(s) URL with a host (Swift's `URL(string:)` with a scheme and a host).
fn url_ok(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    matches!(scheme.to_lowercase().as_str(), "http" | "https") && !host.is_empty() && !url.chars().any(char::is_whitespace)
}

/// Typed arguments, split as a shell would: spaces between them, quotes ('…' or "…") around one with spaces.
pub fn split(text: &str) -> Vec<String> {
    let (mut out, mut word, mut quote, mut in_word) = (vec![], String::new(), None::<char>, false);
    for ch in text.chars() {
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            } else {
                word.push(ch);
            }
        } else if ch == '"' || ch == '\'' {
            quote = Some(ch);
            in_word = true;
        } else if ch.is_whitespace() {
            if in_word {
                out.push(std::mem::take(&mut word));
                in_word = false;
            }
        } else {
            word.push(ch);
            in_word = true;
        }
    }
    if in_word {
        out.push(word);
    }
    out
}

/// Arguments back as they'd be typed: one with a space or a quote in it, quoted.
pub fn joined(args: &[String]) -> String {
    args.iter()
        .map(|a| {
            if !a.is_empty() && !a.chars().any(|c| c.is_whitespace() || c == '"' || c == '\'') {
                a.clone()
            } else if a.contains('"') {
                format!("'{a}'")
            } else {
                format!("\"{a}\"")
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Why one who isn't the workspace's owner or an admin can't (Swift shows them no Add, and no form).
pub const MCP_NOT_YOURS: &str = "The workspace's owners and admins add and change MCP servers";

impl FixtureBoard {
    fn extension_at(&self, name: &str) -> Option<usize> {
        self.extensions.iter().position(|e| e.id == name)
    }

    /// Saved (`Board::save_mcp_server`): in the list at once, then core (`acts`); one core turns down goes back at the
    /// app's next look, unless it's been changed since.
    pub(crate) fn write_mcp_server(&mut self, draft: McpDraft, adding: bool) -> Result<(), String> {
        if !self.workspace.owns() {
            return Err(MCP_NOT_YOURS.into());
        }
        if let Some(p) = draft.problem() {
            return Err(p);
        }
        let at = self.extension_at(&draft.name);
        let was = at.map(|i| self.extensions[i].clone());
        match (adding, &was) {
            (true, Some(_)) => return Err(format!("There's one called {} already", draft.name)),
            (false, None) => return Err(format!("There's no {} to change", draft.name)),
            (false, Some(e)) if !is_server(e) => return Err(format!("{} isn't an MCP server", draft.name)),
            _ => {}
        }
        let made = draft.extension(was.as_ref());
        match at {
            Some(i) => self.extensions[i] = made.clone(),
            None => self.extensions.push(made.clone()),
        }
        self.changes += 1;
        let (act, line) = if adding { ("CreateMcpServer", "Couldn't add") } else { ("UpdateMcpServer", "Couldn't save") };
        let back = Back::Extension { name: draft.name.clone(), was: was.map(Box::new), made: Some(Box::new(made)) };
        self.answer(format!("{act} {}", draft.name), Some(back), &format!("{line} {}", draft.name));
        Ok(())
    }

    /// Removed (`Board::remove_mcp_server`): gone from the list at once, then core.
    pub(crate) fn write_remove_mcp_server(&mut self, name: &str) -> Result<(), String> {
        if !self.workspace.owns() {
            return Err(MCP_NOT_YOURS.into());
        }
        let Some(i) = self.extension_at(name).filter(|i| is_server(&self.extensions[*i])) else {
            return Err(format!("There's no MCP server called {name}"));
        };
        let was = self.extensions.remove(i);
        self.changes += 1;
        let back = Back::Extension { name: name.into(), was: Some(Box::new(was)), made: None };
        self.answer(format!("DeleteMcpServer {name}"), Some(back), "Couldn't remove it");
        Ok(())
    }

    /// A turned-down save or removal put back: the server as it was (None: not there), unless it's been changed since
    /// (`made`: as the write left it). True: put back.
    pub(crate) fn put_back_extension(&mut self, name: &str, was: Option<Extension>, made: Option<Extension>) -> bool {
        let at = self.extension_at(name);
        if at.map(|i| &self.extensions[i]) != made.as_ref() {
            return false;
        }
        match (at, was) {
            (Some(i), Some(e)) => self.extensions[i] = e,
            (Some(i), None) => {
                self.extensions.remove(i);
            }
            (None, Some(e)) => self.extensions.push(e),
            (None, None) => return false,
        }
        self.changes += 1;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Board;

    fn draft(name: &str, url: &str) -> McpDraft {
        McpDraft { name: name.into(), url: url.into(), ..Default::default() }
    }

    fn servers(b: &FixtureBoard) -> Vec<String> {
        b.extensions().into_iter().filter(is_server).map(|e| e.id).collect()
    }

    #[test]
    fn whats_wrong_is_said_in_swifts_words_first_thing_first() {
        let mut d = McpDraft::default();
        assert_eq!(d.problem().as_deref(), Some("Give it a name."));
        d.name = "Linear".into();
        assert_eq!(d.name_problem(), Some("A name is up to 32 lowercase letters, digits, - and _, starting with a letter or digit."));
        d.name = "pointman-x".into();
        assert_eq!(d.problem().as_deref(), Some("That name is the board's own."));
        d.name = "linear".into();
        assert_eq!(d.problem().as_deref(), Some("Give it the server's URL."));
        d.url = "mcp.linear.app".into();
        assert_eq!(d.problem().as_deref(), Some("A URL starts with https:// (or http://)."));
        d.url = " https://mcp.linear.app/mcp ".into();
        assert_eq!(d.problem(), None, "spaces round it are trimmed");
        d.auth = Auth::Header;
        assert_eq!(d.problem().as_deref(), Some("Add the header it signs in with."));
        d.secrets = vec![McpDraft::header()];
        assert_eq!(d.problem().as_deref(), Some("Pick the secret for Authorization."));
        d.secrets[0].secret = "LINEAR_TOKEN".into();
        d.secrets.push(McpSecret { key: "authorization".into(), secret: "X".into() });
        assert_eq!(d.problem().as_deref(), Some("A header is there twice."));
        d.secrets[1].key = "X Key".into();
        assert_eq!(d.problem().as_deref(), Some("A header's name has no spaces or colons."));
        d.transport = Transport::Stdio;
        assert_eq!(d.problem().as_deref(), Some("Give it the command that starts it."));
        d.command = "npx".into();
        assert_eq!(d.problem().as_deref(), Some("A variable's name is letters, digits and _."));
        d.secrets.pop();
        assert_eq!(d.problem(), None, "a variable may be called Authorization");
    }

    #[test]
    fn arguments_split_as_a_shell_would_and_join_back() {
        assert_eq!(split(r#"-y @scope/server "two words" 'say "hi"'"#), ["-y", "@scope/server", "two words", r#"say "hi""#]);
        assert_eq!(split("  "), Vec::<String>::new());
        assert_eq!(split(r#""""#), [""], "an empty quoted one is one");
        let args: Vec<String> = ["-y", "two words", r#"say "hi""#, ""].map(String::from).to_vec();
        assert_eq!(joined(&args), r#"-y "two words" 'say "hi"' """#);
        assert_eq!(split(&joined(&args)), args);
    }

    #[test]
    fn the_body_is_swifts_every_field_of_the_transport_and_where_it_is() {
        let mut d = draft("linear", " https://mcp.linear.app/mcp");
        d.auth = Auth::Header;
        d.secrets = vec![McpSecret { key: "Authorization ".into(), secret: "LINEAR_TOKEN".into() }];
        assert_eq!(
            d.server_json(),
            json!({"scope": {"all": true}, "transport": "TRANSPORT_HTTP", "url": "https://mcp.linear.app/mcp", "oauth": false,
                   "headers": {"Authorization": "secret:LINEAR_TOKEN"}})
        );
        d.auth = Auth::Oauth;
        d.all_nodes = false;
        assert_eq!(d.server_json()["headers"], json!({}), "OAuth: no headers");
        assert_eq!(d.server_json()["scope"], json!({}), "no machine picked: on none");
        d.nodes = vec!["mac-m4".into()];
        assert_eq!(d.server_json()["scope"], json!({"machines": [{"name": "mac-m4"}]}));
        let mut s = draft("git", "");
        s.transport = Transport::Stdio;
        s.command = "npx ".into();
        s.args = "-y @modelcontextprotocol/server-github".into();
        s.secrets = vec![McpSecret { key: "GITHUB_TOKEN".into(), secret: "GH".into() }];
        assert_eq!(
            s.server_json(),
            json!({"scope": {"all": true}, "transport": "TRANSPORT_STDIO", "command": "npx",
                   "args": ["-y", "@modelcontextprotocol/server-github"], "env": {"GITHUB_TOKEN": "secret:GH"}})
        );
        assert_eq!(s.server().name.as_option().map(|n| n.id.as_str()), Some("git"), "core's, named");
    }

    #[test]
    fn a_server_reads_back_as_its_form() {
        let e: Extension = from(json!({"id": "notion", "name": "notion", "version": "1", "kind": "KIND_MCP",
            "scope": {"machines": [{"name": "mac-m4"}]}, "agents": [{"id": "mem_5", "name": "velocity"}],
            "mcpServer": {"name": {"id": "notion"}, "transport": "TRANSPORT_HTTP", "url": "https://mcp.notion.com/mcp", "oauth": true}}));
        let d = McpDraft::of(&e).unwrap();
        assert_eq!((d.name.as_str(), d.transport, d.url.as_str(), d.auth), ("notion", Transport::Http, "https://mcp.notion.com/mcp", Auth::Oauth));
        assert_eq!((d.all_nodes, d.nodes.clone(), d.agents.clone()), (false, vec!["mac-m4".to_string()], vec!["velocity".to_string()]));
        let e: Extension = from(json!({"id": "gh", "kind": "KIND_MCP", "mcpServer": {"command": "npx", "args": ["-y", "two words"],
            "env": {"B": "secret:BB", "A": "secret:AA"}}}));
        let d = McpDraft::of(&e).unwrap();
        assert_eq!((d.transport, d.command.as_str(), d.args.as_str()), (Transport::Stdio, "npx", "-y \"two words\""));
        assert_eq!(d.secrets.iter().map(|s| (s.key.as_str(), s.secret.as_str())).collect::<Vec<_>>(), [("A", "AA"), ("B", "BB")], "by name");
        assert!(d.all_nodes, "no scope: every node");
        assert!(!d.differs(&d.clone()));
        let mut changed = d.clone();
        changed.agents.push("velocity".into());
        assert!(changed.differs(&d), "who it's for is a change too");
        let github = FixtureBoard::new().extensions().into_iter().find(|e| e.id == "github").unwrap();
        assert!(McpDraft::of(&github).is_none(), "GitHub isn't a server");
    }

    #[test]
    fn adding_shows_at_once_and_core_hears_it() {
        let mut b = FixtureBoard::new();
        let before = b.version();
        b.save_mcp_server(draft("git", "https://api.githubcopilot.com/mcp/"), true).unwrap();
        assert!(b.version() > before, "the screens draw it again");
        let git = b.extensions().into_iter().find(|e| e.id == "git").expect("in the list at once");
        assert!(is_server(&git));
        assert_eq!(git.mcp_server.as_option().and_then(|s| s.url.clone()).as_deref(), Some("https://api.githubcopilot.com/mcp/"));
        assert_eq!(McpDraft::of(&git).unwrap(), draft("git", "https://api.githubcopilot.com/mcp/"), "it reads back as saved");
        assert_eq!(b.acts(), ["CreateMcpServer git"]);
        assert!(b.take_refused().is_empty(), "core took it");
        // again by the same name: refused at once, nothing asked
        assert_eq!(b.save_mcp_server(draft("git", "https://x.example/mcp"), true), Err("There's one called git already".into()));
        // one with something wrong, or not yours: refused, nothing changed
        assert_eq!(b.save_mcp_server(draft("Bad Name", "https://x.example"), true).unwrap_err(), draft("Bad Name", "").name_problem().unwrap());
        b.workspace.role = pb::member::Role::ROLE_MEMBER;
        assert_eq!(b.save_mcp_server(draft("other", "https://x.example/mcp"), true), Err(MCP_NOT_YOURS.into()));
        assert_eq!(b.acts().len(), 1);
    }

    #[test]
    fn a_change_and_a_removal_show_at_once_and_a_refusal_puts_each_back() {
        let mut b = FixtureBoard::new();
        b.save_mcp_server(draft("git", "https://a.example/mcp"), true).unwrap();
        let saved = b.extensions().into_iter().find(|e| e.id == "git").unwrap();
        b.refuse_writes(Some("not yours to change"));
        let mut d = McpDraft::of(&saved).unwrap();
        d.transport = Transport::Stdio;
        d.command = "npx".into();
        b.save_mcp_server(d, false).unwrap();
        assert_eq!(McpDraft::of(b.extensions().iter().find(|e| e.id == "git").unwrap()).unwrap().command, "npx", "at once");
        assert_eq!(b.take_refused(), ["Couldn't save git: not yours to change"]);
        assert_eq!(b.extensions().into_iter().find(|e| e.id == "git").unwrap(), saved, "put back as it was");
        b.remove_mcp_server("git").unwrap();
        assert!(!servers(&b).contains(&"git".to_string()), "gone at once");
        assert_eq!(b.take_refused(), ["Couldn't remove it: not yours to change"]);
        assert!(servers(&b).contains(&"git".to_string()), "back");
        // an add turned down: gone again
        b.save_mcp_server(draft("new", "https://n.example/mcp"), true).unwrap();
        assert_eq!(b.take_refused(), ["Couldn't add new: not yours to change"]);
        assert!(!servers(&b).contains(&"new".to_string()));
        assert_eq!(b.acts(), ["CreateMcpServer git", "UpdateMcpServer git", "DeleteMcpServer git", "CreateMcpServer new"]);
        // GitHub isn't one to remove
        assert!(b.remove_mcp_server("github").is_err());
    }

    #[test]
    fn a_turned_down_save_changed_again_since_is_left_as_it_is_now() {
        let mut b = FixtureBoard::new();
        b.refuse_writes(Some("offline"));
        b.save_mcp_server(draft("git", "https://a.example/mcp"), true).unwrap();
        b.refuse_writes(None);
        let mut d = draft("git", "https://b.example/mcp");
        d.all_nodes = false;
        b.save_mcp_server(d, false).unwrap();
        assert!(b.take_refused().is_empty(), "nothing put back, so nothing said");
        let git = b.extensions().into_iter().find(|e| e.id == "git").unwrap();
        assert_eq!(McpDraft::of(&git).unwrap().url, "https://b.example/mcp", "the later change stands");
    }

    #[test]
    fn an_oauth_server_added_waits_for_you_to_sign_in() {
        let mut b = FixtureBoard::new();
        let mut d = draft("notion", "https://mcp.notion.com/mcp");
        d.auth = Auth::Oauth;
        b.save_mcp_server(d, true).unwrap();
        let n = b.extensions().into_iter().find(|e| e.id == "notion").unwrap();
        assert_eq!(n.state, pb::extension::State::STATE_NEEDS_SIGN_IN);
        assert_eq!(n.sign_in.as_option().map(|s| s.signed_in), Some(false));
    }
}
