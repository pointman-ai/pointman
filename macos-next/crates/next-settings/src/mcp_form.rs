//! Settings › Extensions' MCP servers and GitHub by keys, as the Mac app's (ios/MessageBoard/Settings/McpServerForm.swift,
//! Support/Extensions.swift, Support/GitHub.swift): the GitHub row's Return opens its sheet, and the sheet's Return (or
//! Esc) closes it; ↓ goes through the servers to Add MCP Server…, whose Return opens the form in place of the list, on
//! its Name. Every field of the form is a stop: Return on a text field types in it, and there Return and ↓ go on to the
//! next row, ↑ back to the one before, Esc back to its own row; ←→ change a choice (Connects by: URL, Command), Return
//! or Space flip a switch. Esc cancels the form back to where it came from (Add, or the server's row), ⌘Return saves.
//! Return on a server opens its form on Connects by; ⌫ on a server, or the form's Remove Server…, asks first, and so does
//! ⌫ on a header's or variable's rows (SettingStop's "a remove that asks first"). Out of the last field before a Cancel
//! (New Secret's Handles), Return and ↓ go to the form's main button, never Cancel; while that's off the field keeps the
//! keys, so one ↓ can at most reach "save what I typed".
//!
//! Saving and removing go to the board (`Board::save_mcp_server`, `remove_mcp_server`): shown at once, core told after;
//! one core turns down comes back with its line under the page. The GitHub App's install stays a line that says it
//! isn't in Pointman Next yet. Which agents get a server is shown, not changed (Swift grants and revokes each after a
//! save).
//!
//! VEL-105 step 4: a header's or variable's secret has New Secret… last among its choices (Swift's picker), and Return
//! on it opens the same: Swift's secret form in place under the row (SecretSheet's `secretFields`), its Name made for the
//! server and the header (`suggestedSecret`), the value in a field that draws dots, who else may use it, then Cancel
//! and Store. Store seals it on this Mac (the board's `store_secret`) and waits for core; once it's in, the form goes
//! and the row's secret is the new one. The value is only ever in its masked field, never in the form's state.

use gpui::{AnyElement, App, Context, Entity, Focusable, FontWeight, IntoElement, Subscription, Window, div, prelude::*, rems};
use next_actions::Stroke;
use next_board::mcp_writes::{self, Auth, McpDraft, McpSecret, Transport, is_server};
use next_board::vault::SecretDraft;
use next_board::{Extension, pb};
use next_theme::Palette;
use next_theme::tokens::{Radius, Space, TypeStyle, Typed, pt};
use next_ui::accesskit::{Action as A11yAction, Node, NodeId, Role};
use next_ui::text_input::{Changed, MenuKey};
use next_ui::{TextInput, track};

use crate::rows::{ButtonRole, Data, Kind, Row, RowButton, Tone};
use crate::{Side, SettingsView, bounds, tint};

/// Add MCP Server…'s stop (Swift's `SettingsItem.addMcpServer`)
pub const ADD: &str = "agents.mcp-add";
/// the first extension's stop (Swift's `SettingsItem.extensions`)
pub const FIRST: &str = "agents.extensions";
/// the form's first stop: Name when adding, Connects by for a server that's there (Swift's `firstStop(adding:)`)
pub fn first_stop(adding: bool) -> &'static str {
    if adding { "mcp.edit.name" } else { "mcp.edit.transport" }
}

/// GitHub's sheet, and its Done
pub const A_SHEET: u64 = 150_060;
pub const A_SHEET_DONE: u64 = 150_061;
/// Remove …?'s question, its Cancel and its Remove
pub const A_REMOVE: u64 = 150_062;
pub const A_REMOVE_CANCEL: u64 = 150_063;
pub const A_REMOVE_YES: u64 = 150_064;
/// + the sheet's line
const A_SHEET_LINE0: u64 = 150_070;

/// VEL-105 step 4: New Secret…'s choice, its form's stops, and its words (Swift's SecretSheet)
pub const NEW_OPTION: &str = "New Secret\u{2026}";
pub const NEW_NAME: &str = "mcp.edit.new.name";
pub const NEW_VALUE: &str = "mcp.edit.new.value";
pub const NEW_ACCESS: &str = "mcp.edit.new.access";
pub const NEW_CANCEL: &str = "mcp.edit.new.cancel";
pub const NEW_STORE: &str = "mcp.edit.new.store";
/// VEL-231: who's here couldn't be read: read them again, and Store once they're in
pub const NEW_RETRY: &str = "mcp.edit.new.retry";
pub const NEW_SEALED: &str = "Sealed on this device for the machines that may open it. It's never posted, and nobody gets the value back, you included.";
pub const NEW_BY_NAME: &str = "Agents use it by name: save_secret or use_secret.";

pub const REMOVE_SECRET_WHY: &str = "It comes off this server's form, and nothing changes until you save. Its secret stays in the vault.";
pub const REMOVE_WHY: &str =
    "It goes from every machine, and the agents it's for lose its tools, each once it's next idle. Its secrets stay in the vault.";

/// What's open over the Extensions page: the form, GitHub's sheet, a removal's question; and the one text field the
/// form types in.
pub struct Mcp {
    pub(crate) form: Option<McpForm>,
    pub(crate) github: bool,
    pub(crate) removing: Option<Removing>,
    pub(crate) field: Entity<TextInput>,
    /// the next render gives the field the keys
    pub(crate) focus_field: bool,
    /// VEL-105 step 4: New Secret…'s value, a dot a character; its words are only ever here
    pub(crate) value: Entity<TextInput>,
    /// the secret New Secret… stored, by name, until core answers (the form may have gone by then)
    pub(crate) storing: Option<String>,
}

impl Mcp {
    /// Its field, with the field's keys coming to the view as the form's (TextInput's list keys: ↩ ↓ ↑ Esc).
    pub(crate) fn new(cx: &mut Context<SettingsView>) -> (Mcp, Vec<Subscription>) {
        let field = cx.new(|cx| TextInput::new(cx, "").plain());
        let subs = vec![
            cx.subscribe(&field, |v: &mut SettingsView, _, k: &MenuKey, cx| {
                let by = match k {
                    MenuKey::Accept | MenuKey::Down => 1,
                    MenuKey::Up => -1,
                    MenuKey::Cancel => 0,
                };
                // VEL-231: who else's @ list has ↑↓ Tab Return and Esc first
                if v.typing_in() == Some(NEW_ACCESS) && v.access_key(*k, cx) {
                    return;
                }
                // Esc in New Secret…'s Name or its who else: its form goes, as SecretSheet's `onExitCommand`
                if by == 0 && v.typing_in().is_some_and(|id| id.starts_with("mcp.edit.new.")) {
                    v.cancel_new_secret(cx);
                    return;
                }
                v.leave_field(by, cx);
            }),
            cx.subscribe(&field, |v: &mut SettingsView, _, _: &Changed, cx| v.field_changed(cx)),
        ];
        // VEL-105 step 4: New Secret…'s value: Return stores it (SecretSheet's `onSubmit`), Esc cancels the secret's form
        let value = cx.new(|cx| TextInput::new(cx, "Value").plain().masked());
        let mut subs = subs;
        subs.push(cx.subscribe(&value, |v: &mut SettingsView, _, k: &MenuKey, cx| match k {
            MenuKey::Accept => v.value_return(cx),
            MenuKey::Down => v.leave_field(1, cx),
            MenuKey::Up => v.leave_field(-1, cx),
            MenuKey::Cancel => v.cancel_new_secret(cx),
        }));
        subs.push(cx.subscribe(&value, |v: &mut SettingsView, _, _: &Changed, cx| v.value_changed(cx)));
        (Mcp { form: None, github: false, removing: None, field, focus_field: false, value, storing: None }, subs)
    }
}

/// What the question asks to remove: a server (Remove Server…, ⌫ on its row), or one of the form's headers or
/// variables (⌫ on its rows), by its place in the draft.
#[derive(Clone, Debug, PartialEq)]
pub enum Removing {
    Server(String),
    Secret(usize),
}

/// The form: a server being added (`original` None) or changed.
#[derive(Clone, Debug, PartialEq)]
pub struct McpForm {
    pub original: Option<McpDraft>,
    pub draft: McpDraft,
    /// the text field being typed in, by its stop's id
    pub typing: Option<String>,
    /// what the board said about the last Save (Swift's `problem`), until the draft changes
    pub problem: Option<String>,
    /// VEL-105 step 4: New Secret…'s form, under its row, while it's open
    pub new_secret: Option<NewSecret>,
}

/// New Secret…'s form (Swift's SecretDraft and SecretSheet's state): the row it's for, the item's name, who else may use
/// it as typed, how many characters the value has (it's drawn as dots; its words stay in the masked field), whether
/// it's waiting for core, and core's words when it turned it down.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NewSecret {
    pub row: usize,
    pub name: String,
    pub access: String,
    /// VEL-231: who else, picked from the @ list
    pub who: next_reply::access::Access,
    pub typed: usize,
    pub busy: bool,
    pub problem: Option<String>,
}

impl NewSecret {
    /// A value, and a name the vault takes (SecretSheet's `canStore`), not already on its way.
    pub fn can_store(&self) -> bool {
        !self.busy && self.typed > 0 && valid_secret_name(&self.name)
    }
}

/// `[A-Za-z_][A-Za-z0-9_.\-]*`, as SecretSheet's `canStore` has it.
pub fn valid_secret_name(name: &str) -> bool {
    let mut cs = name.chars();
    cs.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && cs.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

/// A new secret's name for a row (Swift's `McpServerDraft.suggestedSecret`): a variable's own (`LINEAR_API_KEY`), else
/// the server's and the header's, `LINEAR_TOKEN` for an Authorization header, `LINEAR_X_API_KEY` for X-API-Key.
pub fn suggested_secret(server: &str, key: &str, stdio: bool) -> String {
    let upper = |s: &str| s.to_uppercase().chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect::<String>();
    if stdio && !key.is_empty() {
        return upper(key);
    }
    let base = if server.is_empty() { "MCP".to_string() } else { upper(server) };
    if key.is_empty() || key.eq_ignore_ascii_case("authorization") { format!("{base}_TOKEN") } else { format!("{base}_{}", upper(key)) }
}

/// `mcp.edit.secret.2.value` → 2: a header's or variable's secret, whose Return is New Secret….
pub fn secret_value_ix(id: &str) -> Option<usize> {
    id.ends_with(".value").then(|| secret_ix(id)).flatten()
}

impl McpForm {
    pub fn adding(&self) -> bool {
        self.original.is_none()
    }

    /// Something to save, and nothing wrong with it (Swift's `canSave`).
    pub fn can_save(&self) -> bool {
        self.draft.problem().is_none() && self.original.as_ref().is_none_or(|o| self.draft.differs(o))
    }

    /// A text field's words, by its stop's id.
    pub fn value(&self, id: &str) -> Option<String> {
        let d = &self.draft;
        Some(match id {
            "mcp.edit.name" => d.name.clone(),
            "mcp.edit.url" => d.url.clone(),
            "mcp.edit.command" => d.command.clone(),
            "mcp.edit.args" => d.args.clone(),
            NEW_NAME => self.new_secret.as_ref()?.name.clone(),
            NEW_ACCESS => self.new_secret.as_ref()?.access.clone(),
            _ => d.secrets.get(secret_ix(id)?)?.key.clone(),
        })
    }

    /// Sets a text field's words: a name in lowercase, as Swift's field makes it.
    pub fn set(&mut self, id: &str, text: &str) {
        let text = text.replace('\n', " ");
        if let Some(n) = self.new_secret.as_mut().filter(|_| matches!(id, NEW_NAME | NEW_ACCESS)) {
            if id == NEW_NAME { n.name = text } else { n.access = text }
            n.problem = None;
            return;
        }
        let d = &mut self.draft;
        match id {
            "mcp.edit.name" => d.name = text.to_lowercase(),
            "mcp.edit.url" => d.url = text,
            "mcp.edit.command" => d.command = text,
            "mcp.edit.args" => d.args = text,
            _ => {
                if let Some(s) = secret_ix(id).and_then(|i| d.secrets.get_mut(i)) {
                    s.key = text;
                }
            }
        }
    }
}

/// `mcp.edit.secret.2.key` → 2
fn secret_ix(id: &str) -> Option<usize> {
    id.strip_prefix("mcp.edit.secret.")?.split('.').next()?.parse().ok()
}

fn list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// The workspace's machines, by name: where a server on every node is.
pub fn machines(data: &Data) -> Vec<String> {
    let mut out: Vec<String> = data
        .nodes
        .iter()
        .map(|n| n.machine.as_option().map(|m| m.name.clone()).filter(|m| !m.is_empty()).unwrap_or_else(|| n.name.clone()))
        .filter(|m| !m.is_empty())
        .collect();
    out.sort();
    out.dedup();
    out
}

// ---- a server in words (Swift's McpText)

/// Where it points: the URL without its scheme, or the command and its arguments.
pub fn target(e: &Extension) -> String {
    let Some(d) = McpDraft::of(e) else { return String::new() };
    match d.transport {
        Transport::Http => d.url.trim_start_matches("https://").trim_start_matches("http://").to_string(),
        Transport::Stdio => std::iter::once(d.command.clone()).chain(mcp_writes::split(&d.args)).collect::<Vec<_>>().join(" "),
    }
}

/// How it signs in: "No sign-in", "Authorization from LINEAR_KEY", "Needs you to sign in", "Signed in on mac-m4".
pub fn auth_words(e: &Extension, machines: &[String]) -> String {
    let Some(d) = McpDraft::of(e) else { return String::new() };
    let from = |d: &McpDraft| list(&d.secrets.iter().map(|s| format!("{} from {}", s.key, s.secret)).collect::<Vec<_>>());
    match d.auth {
        Auth::None if d.secrets.is_empty() => "No sign-in".into(),
        Auth::None | Auth::Header => from(&d),
        Auth::Oauth => {
            let mut on: Vec<String> = e.mcp_server.as_option().map(|s| s.signed_in.iter().map(|m| if m.name.is_empty() { m.id.clone() } else { m.name.clone() }).collect()).unwrap_or_default();
            on.sort();
            if on.is_empty() {
                return "Needs you to sign in".into();
            }
            let meant = if d.all_nodes { machines.to_vec() } else { d.nodes.clone() };
            let mut off: Vec<String> = meant.into_iter().filter(|m| !on.iter().any(|o| o.eq_ignore_ascii_case(m))).collect();
            off.sort();
            if off.is_empty() { format!("Signed in on {}", list(&on)) } else { format!("Signed in on {}, not {}", list(&on), list(&off)) }
        }
    }
}

/// "@loupe and @cairn · mac-m4 and nixos", "No agents yet · Every machine".
pub fn who_words(d: &McpDraft) -> String {
    let mut agents: Vec<String> = d.agents.iter().map(|a| format!("@{a}")).collect();
    agents.sort();
    let agents = if agents.is_empty() { "No agents yet".to_string() } else { list(&agents) };
    let nodes = if d.all_nodes {
        "Every machine".to_string()
    } else if d.nodes.is_empty() {
        "No machine yet".to_string()
    } else {
        list(&d.nodes)
    };
    format!("{agents} · {nodes}")
}

/// A server among the extensions (Swift's McpServerRow): its name, where it points, how it signs in, who and where
/// gets it; red when it needs you.
pub fn server_row(e: &Extension, id: Option<String>, data: &Data) -> Row {
    let d = McpDraft::of(e).unwrap_or_default();
    // a server with no URL or command yet is "MCP server" alone, not with a dot after it
    let to = target(e);
    let head = if to.trim().is_empty() { "MCP server".to_string() } else { format!("MCP server · {to}") };
    let lines = vec![head, auth_words(e, &machines(data)), who_words(&d)];
    let badge = next_board::extensions::problem(e).map(|p| (p, Tone::Alert));
    Row { id: id.or_else(|| Some(format!("agents.extension.{}", e.id))), kind: Kind::Info { title: e.name.clone(), lines, badge, mono: false } }
}

fn field(id: &str, title: &str, value: &str, placeholder: &str, mono: bool) -> Row {
    Row { id: Some(id.into()), kind: Kind::Field { title: title.into(), value: value.into(), placeholder: placeholder.into(), mono } }
}

fn button(id: &str, title: &str, role: ButtonRole, enabled: bool) -> Row {
    Row { id: Some(id.into()), kind: Kind::Button { title: title.into(), role, enabled } }
}

fn note(t: &str) -> Row {
    Row { id: None, kind: Kind::Note(t.into()) }
}

fn section(t: &str) -> Row {
    Row { id: None, kind: Kind::Section(t.into()) }
}

/// The form's rows, in Swift's order: the server, how it signs in (or its environment), its agents, its machines, then
/// Remove Server…, Cancel and Add (or Save).
pub fn form_rows(form: &McpForm, data: &Data) -> Vec<Row> {
    let d = &form.draft;
    let http = d.transport == Transport::Http;
    let mut out = vec![section(&if form.adding() { "Add an MCP server".to_string() } else { format!("Edit {}", d.name) })];
    if form.adding() {
        out.push(field("mcp.edit.name", "Name", &d.name, "like linear", false));
    } else {
        out.push(Row { id: None, kind: Kind::Info { title: "Name".into(), lines: vec![d.name.clone()], badge: None, mono: false } });
    }
    out.push(Row {
        id: Some("mcp.edit.transport".into()),
        kind: Kind::Choice { title: "Connects by".into(), options: vec!["URL".into(), "Command".into()], current: if http { 0 } else { 1 } },
    });
    if http {
        out.push(field("mcp.edit.url", "URL", &d.url, "https://…/mcp", false));
    } else {
        out.push(field("mcp.edit.command", "Command", &d.command, "npx", true));
        out.push(field("mcp.edit.args", "Arguments", &d.args, "-y @scope/server", true));
    }
    if let Some(p) = d.name_problem().or(d.url_problem()) {
        out.push(note(p));
    } else if !http {
        out.push(note("Each machine's node starts it for the agents there. Quote an argument with spaces in it."));
    } else if form.adding() {
        out.push(note("Agents see its tools under this name."));
    }
    let vault: Vec<String> = {
        let mut v: Vec<String> = data.secrets.iter().map(|s| s.name.clone()).collect();
        v.sort();
        v
    };
    let secrets = |out: &mut Vec<Row>, add: &str| {
        for (i, s) in d.secrets.iter().enumerate() {
            let (title, ph) = if http { ("Header", "Authorization") } else { ("Variable", "API_KEY") };
            out.push(field(&format!("mcp.edit.secret.{i}.key"), title, &s.key, ph, true));
            let mut options = vec!["Pick a secret".to_string()];
            if !s.secret.is_empty() && !vault.contains(&s.secret) {
                options.push(s.secret.clone());
            }
            options.extend(vault.iter().cloned());
            // VEL-105 step 4: last, after the vault's (Swift's picker: a divider, then New Secret…)
            options.push(NEW_OPTION.to_string());
            let current = options.iter().position(|o| *o == s.secret).unwrap_or(0);
            let from = if s.key.is_empty() { "From".to_string() } else { format!("{} from", s.key) };
            out.push(Row { id: Some(format!("mcp.edit.secret.{i}.value")), kind: Kind::Choice { title: from, options, current } });
            if let Some(n) = form.new_secret.as_ref().filter(|n| n.row == i) {
                new_secret_rows(out, n);
            }
            if let Some(p) = d.key_problem(s) {
                out.push(note(p));
            }
        }
        out.push(button("mcp.edit.secret.add", add, ButtonRole::Plain, true));
    };
    if http {
        out.push(section("Sign-in"));
        let current = Auth::ALL.iter().position(|a| *a == d.auth).unwrap_or(0);
        out.push(Row {
            id: Some("mcp.edit.auth".into()),
            kind: Kind::Choice { title: "Signs in with".into(), options: vec!["Nothing".into(), "A header".into(), "OAuth".into()], current },
        });
        if d.auth == Auth::Header {
            secrets(&mut out, "Add Header");
        }
        let was_oauth = form.original.as_ref().is_some_and(|o| o.auth == Auth::Oauth);
        if d.auth == Auth::Oauth && was_oauth {
            let now = data.extensions.iter().find(|e| e.id == d.name);
            let words = now.map(|e| auth_words(e, &machines(data))).unwrap_or_else(|| "Needs you to sign in".into());
            let needs = words.starts_with("Needs") || words.contains(", not ");
            out.push(Row {
                id: Some("mcp.edit.sign-in".into()),
                kind: Kind::Info {
                    title: words,
                    // VEL-105 step 4: Return signs in (agents.rs); a sign-in that's waiting or failed says so
                    lines: vec![data.agents.line.clone().unwrap_or_else(|| crate::agents::MCP_SIGN_IN_LINE.into())],
                    badge: Some(if needs { ("Sign In".into(), Tone::Alert) } else { ("Signed in".into(), Tone::Good) }),
                    mono: false,
                },
            });
        }
        out.push(note(match d.auth {
            Auth::None => "For a server that needs no account.",
            Auth::Header => "Each header's whole value comes from its secret, \"Bearer …\" included. Core seals it to the machines that run the server, whose nodes read it; agents never see it.",
            Auth::Oauth if was_oauth => "You sign in once: core seals your token to every machine it's on, and your agents there use it.",
            Auth::Oauth => "Save it, then Sign In from the list, once: the server's page opens, and your agents use your sign-in on every machine it's on.",
        }));
    } else {
        out.push(section("Environment"));
        secrets(&mut out, "Add Variable");
        out.push(note("Variables the command starts with, each from a vault secret. The machine's node reads it; agents never see it."));
    }
    out.push(section("Agents"));
    let mut agents: Vec<String> = d.agents.iter().map(|a| format!("@{a}")).collect();
    agents.sort();
    out.push(Row {
        id: None,
        kind: Kind::Info { title: if agents.is_empty() { "No agents yet".into() } else { list(&agents) }, lines: vec![], badge: None, mono: false },
    });
    out.push(note("The agents it's for, each also on its own page. Each restarts to pick up a change once it's idle. Picking them here: not in Pointman Next yet."));
    out.push(section("Machines"));
    out.push(Row { id: Some("mcp.edit.nodes.all".into()), kind: Kind::Toggle { title: "Every machine".into(), on: d.all_nodes } });
    if !d.all_nodes {
        let mut choices = machines(data);
        choices.extend(d.nodes.iter().cloned());
        choices.sort();
        choices.dedup();
        for m in &choices {
            out.push(Row { id: Some(format!("mcp.edit.node.{m}")), kind: Kind::Toggle { title: m.clone(), on: d.nodes.contains(m) } });
        }
        if choices.is_empty() {
            out.push(Row { id: None, kind: Kind::Info { title: "No machines have a node yet.".into(), lines: vec![], badge: None, mono: false } });
        }
    }
    out.push(note(if d.all_nodes {
        "Every machine's node gives it to its agents, a machine that joins later included."
    } else {
        "Its agents get it from these machines' nodes."
    }));
    out.push(section(""));
    if !form.adding() {
        out.push(button("mcp.edit.remove", "Remove Server…", ButtonRole::Destructive, true));
    }
    out.push(button("mcp.edit.cancel", "Cancel", ButtonRole::Plain, true));
    out.push(button("mcp.edit.save", if form.adding() { "Add" } else { "Save" }, ButtonRole::Default, form.can_save()));
    if let Some(p) = form.problem.clone().or_else(|| (!d.name.is_empty()).then(|| d.problem()).flatten()) {
        out.push(note(&p));
    }
    out
}

/// VEL-105 step 4: New Secret…'s form in place under its row (Swift's SecretSheet on the Mac): its title, Name and the
/// value (as dots) with their footnote, who else may use it, then Cancel and Store, and core's words if it said no.
fn new_secret_rows(out: &mut Vec<Row>, n: &NewSecret) {
    out.push(section("Add a secret"));
    out.push(field(NEW_NAME, "Name", &n.name, "LINEAR_TOKEN", true));
    out.push(field(NEW_VALUE, "Value", &"\u{2022}".repeat(n.typed), "Value", false));
    out.push(note(NEW_SEALED));
    out.push(section("Who else may use it"));
    out.push(field(NEW_ACCESS, "Handles", &n.access, "@handles, e.g. @boardsmith", false));
    if let Some(p) = &n.who.problem {
        out.push(note(p));
    }
    if n.who.unchecked() {
        out.push(button(NEW_RETRY, "Retry", ButtonRole::Plain, true));
    }
    out.push(note(NEW_BY_NAME));
    out.push(section(""));
    out.push(button(NEW_CANCEL, "Cancel", ButtonRole::Plain, true));
    out.push(button(NEW_STORE, if n.busy { "Storing\u{2026}" } else { "Store" }, ButtonRole::Default, n.can_store()));
    if let Some(p) = &n.problem {
        out.push(note(p));
    }
    out.push(section(""));
}

/// GitHub's sheet, as lines (Swift's GitHubSettingsView, read-only): its accounts, then the repos channels follow.
pub fn github_lines(data: &Data) -> Vec<(String, String)> {
    let gh = data.extensions.iter().find(|e| e.id == "github").and_then(|e| e.github.as_option().cloned()).unwrap_or_default();
    let mut out = vec![("Accounts".to_string(), String::new())];
    for i in &gh.installations {
        let covers = if i.suspended {
            "Suspended on GitHub: nothing posts"
        } else if i.repos == pb::github_installation::Repos::REPOS_ALL {
            "All repos"
        } else {
            "Repos picked on GitHub"
        };
        out.push((i.account.clone(), covers.into()));
    }
    if gh.installations.is_empty() {
        out.push(("No accounts connected yet".into(), String::new()));
    }
    out.push(("Connecting an account (the GitHub App's install, on GitHub): not in Pointman Next yet.".into(), String::new()));
    if !gh.follows.is_empty() {
        out.push(("Repos".into(), String::new()));
        let mut repos: Vec<String> = gh.follows.iter().map(|f| f.repo.clone()).collect();
        repos.sort_by_key(|r| r.to_lowercase());
        repos.dedup();
        for r in repos {
            let n = gh.follows.iter().filter(|f| f.repo == r).count();
            out.push((r, format!("Followed in {n} channel{}", if n == 1 { "" } else { "s" })));
        }
    }
    out
}

impl SettingsView {
    // ---- what's open (for tests and the a11y tree)

    /// the form, while it's open
    pub fn mcp_form(&self) -> Option<&McpForm> {
        self.mcp.form.as_ref()
    }

    /// the form's text field the keys are typing in, by its stop's id
    pub fn typing_in(&self) -> Option<&str> {
        self.mcp.form.as_ref()?.typing.as_deref()
    }

    pub fn github_open(&self) -> bool {
        self.mcp.github
    }

    /// the server whose removal's question is up
    pub fn removing(&self) -> Option<&str> {
        match &self.mcp.removing {
            Some(Removing::Server(name)) => Some(name),
            _ => None,
        }
    }

    /// the header or variable (its place in the draft) whose removal's question is up
    pub fn removing_secret(&self) -> Option<usize> {
        match self.mcp.removing {
            Some(Removing::Secret(i)) => Some(i),
            _ => None,
        }
    }

    /// The question's title and its line under it.
    fn removing_words(&self) -> Option<(String, &'static str)> {
        match self.mcp.removing.as_ref()? {
            Removing::Server(name) => Some((format!("Remove {name}?"), REMOVE_WHY)),
            Removing::Secret(i) => {
                let d = &self.mcp.form.as_ref()?.draft;
                let what = if d.transport == Transport::Http { "header" } else { "variable" };
                let key = d.secrets.get(*i).map(|s| s.key.trim()).unwrap_or_default();
                let title = if key.is_empty() { format!("Remove this {what}?") } else { format!("Remove the {what} {key}?") };
                Some((title, REMOVE_SECRET_WHY))
            }
        }
    }

    /// The form's rows in place of the Extensions page's, while it's open.
    pub(crate) fn mcp_rows(&self) -> Option<Vec<Row>> {
        let form = self.mcp.form.as_ref().filter(|_| self.page == crate::pages::Page::Agents)?;
        Some(form_rows(form, &self.data))
    }

    /// The extension a row of the Extensions page is (the first's stop is `agents.extensions`).
    fn row_extension(&self, id: &str) -> Option<Extension> {
        if id == FIRST {
            let rest: Vec<Extension> = self.data.extensions.iter().filter(|e| e.kind != pb::extension::Kind::KIND_PROFILE).cloned().collect();
            return next_board::extensions::ordered(&rest).into_iter().next();
        }
        let ext = id.strip_prefix("agents.extension.")?;
        self.data.extensions.iter().find(|e| e.id == ext).cloned()
    }

    /// A server's row on the list, by its name.
    fn server_stop(&self, name: &str) -> String {
        let first = self.row_extension(FIRST).map(|e| e.id);
        if first.as_deref() == Some(name) { FIRST.to_string() } else { format!("agents.extension.{name}") }
    }

    fn land(&mut self, id: &str, cx: &mut Context<Self>) {
        match self.rows.iter().position(|r| r.id.as_deref() == Some(id)) {
            Some(ix) => self.select(ix, cx),
            None => self.enter_page(cx),
        }
    }

    /// Return on a row of the Extensions page: GitHub's sheet, or a server's form (yours to change).
    pub(crate) fn open_row(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        if self.page != crate::pages::Page::Agents || self.mcp.form.is_some() {
            return false;
        }
        let Some(e) = self.row_extension(id) else { return false };
        if e.id == "github" {
            self.mcp.github = true;
            cx.notify();
            return true;
        }
        if is_server(&e) && self.data.owns_workspace {
            let d = McpDraft::of(&e).unwrap_or_default();
            self.open_form(Some(d), cx);
            return true;
        }
        false
    }

    pub fn close_github(&mut self, cx: &mut Context<Self>) {
        self.mcp.github = false;
        cx.notify();
    }

    /// Add MCP Server… (None) or a server's form, in place of the list, the keys on its first stop.
    pub fn open_form(&mut self, original: Option<McpDraft>, cx: &mut Context<Self>) {
        let adding = original.is_none();
        let draft = original.clone().unwrap_or_default();
        self.status = None;
        self.mcp.form = Some(McpForm { original, draft, typing: None, problem: None, new_secret: None });
        self.rebuild(true);
        self.land(first_stop(adding), cx);
    }

    /// The form's done: back to the list, on the server it was about (`to`), or Add.
    fn close_form(&mut self, to: Option<String>, cx: &mut Context<Self>) {
        if self.mcp.form.take().is_some_and(|f| f.typing.is_some()) {
            self.mcp.field.update(cx, |f, cx| {
                f.set_menu_open(false);
                f.set_text("", cx);
            });
            self.focus_pages = true;
        }
        self.clear_value(cx);
        self.read_board();
        self.rebuild(true);
        let id = to.map(|n| self.server_stop(&n)).filter(|id| self.rows.iter().any(|r| r.id.as_deref() == Some(id))).unwrap_or_else(|| ADD.into());
        self.land(&id, cx);
    }

    /// Esc or Cancel: nothing saved.
    pub fn cancel_form(&mut self, cx: &mut Context<Self>) {
        let was = self.mcp.form.as_ref().and_then(|f| f.original.as_ref().map(|o| o.name.clone()));
        self.close_form(was, cx);
    }

    /// ⌘Return or Add (Save): to the board, shown at once; what's wrong stays under the form.
    pub fn save_form(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.mcp.form.as_ref() else { return };
        if !form.can_save() {
            return;
        }
        let (draft, adding) = (form.draft.clone(), form.adding());
        let r = self.board.borrow_mut().save_mcp_server(draft.clone(), adding);
        match r {
            Ok(()) => self.close_form(Some(draft.name), cx),
            Err(e) => {
                if let Some(f) = self.mcp.form.as_mut() {
                    f.problem = Some(e);
                }
                self.rebuild(false);
                cx.notify();
            }
        }
    }

    /// Remove Server… or ⌫ on a server: its question first.
    pub fn ask_remove(&mut self, name: &str, cx: &mut Context<Self>) {
        self.mcp.removing = Some(Removing::Server(name.to_string()));
        cx.notify();
    }

    /// VEL-154: the launch's header question (`Then::McpHeaderAsk`), for its still: Add MCP Server's form for a server
    /// signing in with an Authorization header, the keys on the header's from row, and ⌫'s question up.
    pub(crate) fn mcp_header_ask_at_launch(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.data.owns_workspace || self.page != crate::pages::Page::Agents {
            return false;
        }
        self.open_form(None, cx);
        let Some(form) = self.mcp.form.as_mut() else { return false };
        let d = &mut form.draft;
        d.name = "sentry".into();
        d.url = "https://mcp.sentry.dev/mcp".into();
        d.auth = Auth::Header;
        d.secrets = vec![McpSecret { key: "Authorization".into(), secret: String::new() }];
        self.rebuild(false);
        self.land("mcp.edit.secret.0.value", cx);
        self.ask_remove_secret(0, cx);
        true
    }

    /// ⌫ on a header's or variable's rows: its question first, as a server's.
    pub fn ask_remove_secret(&mut self, i: usize, cx: &mut Context<Self>) {
        if self.mcp.form.as_ref().is_some_and(|f| i < f.draft.secrets.len()) {
            self.mcp.removing = Some(Removing::Secret(i));
            cx.notify();
        }
    }

    pub fn cancel_remove(&mut self, cx: &mut Context<Self>) {
        self.mcp.removing = None;
        cx.notify();
    }

    /// The question's Remove: a server gone from the list at once, the keys on Add MCP Server…; a header off the form.
    pub fn confirm_remove(&mut self, cx: &mut Context<Self>) {
        let name = match self.mcp.removing.take() {
            Some(Removing::Server(name)) => name,
            Some(Removing::Secret(i)) => return self.remove_secret(i, cx),
            None => return,
        };
        let r = self.board.borrow_mut().remove_mcp_server(&name);
        match r {
            Ok(()) => {
                self.status = None;
                self.mcp.form = None;
                self.read_board();
                self.rebuild(true);
                self.land(ADD, cx);
            }
            Err(e) => {
                self.status = Some(format!("Couldn't remove it: {e}"));
                cx.notify();
            }
        }
    }

    // ---- the form's rows

    /// Return on a text field: the keys type in it.
    pub fn start_typing(&mut self, id: &str, cx: &mut Context<Self>) {
        // EXT-190: an extension page's field is its own
        if id.starts_with(crate::ext_pages::PREFIX) {
            self.ext_start_typing(id, cx);
            return;
        }
        let Some(form) = self.mcp.form.as_mut() else { return };
        // VEL-105 step 4: New Secret…'s value types in its masked field, what's typed there kept
        if id == NEW_VALUE {
            if form.new_secret.is_none() {
                return;
            }
            form.typing = Some(id.to_string());
            self.mcp.value.update(cx, |f, _| f.set_menu_open(true));
            self.mcp.focus_field = true;
            cx.notify();
            return;
        }
        let Some(value) = form.value(id) else { return };
        form.typing = Some(id.to_string());
        let placeholder = match self.rows.iter().find(|r| r.id.as_deref() == Some(id)).map(|r| &r.kind) {
            Some(Kind::Field { placeholder, .. }) => placeholder.clone(),
            _ => String::new(),
        };
        self.mcp.field.update(cx, |f, cx| {
            f.set_text(&value, cx);
            f.set_placeholder(&placeholder, cx);
            f.set_menu_open(true);
        });
        self.mcp.focus_field = true;
        cx.notify();
    }

    /// The field's words into the draft, as they're typed (a change means core's last word is moot).
    fn field_changed(&mut self, cx: &mut Context<Self>) {
        let text = self.mcp.field.read(cx).value().to_string();
        let Some(form) = self.mcp.form.as_mut() else { return };
        let Some(id) = form.typing.clone() else { return };
        // VEL-231: who else's typing narrows its list; ⌫ in it empty (it says it changed, still empty) takes a chip off
        if let Some(n) = form.new_secret.as_mut().filter(|_| id == NEW_ACCESS) {
            if text.is_empty() && n.access.is_empty() {
                n.who.pop();
            }
            n.who.typed(&text);
        }
        form.set(&id, &text);
        form.problem = None;
        self.rebuild(false);
        cx.notify();
    }

    /// Out of the field: Return and ↓ on to the next row (1), ↑ to the one before (-1), Esc back to its own (0); the
    /// page has the keys again.
    pub fn leave_field(&mut self, by: i32, cx: &mut Context<Self>) {
        let text = self.mcp.field.read(cx).value().to_string();
        // VEL-154: out of the last field before a Cancel, the form's main button; while it's off, the field keeps the keys
        let main = if by == 1 { self.main_after() } else { None };
        if let Some(main) = main
            && !self.mcp.form.as_ref().is_some_and(|f| {
                let mut f = f.clone();
                if let Some(id) = f.typing.clone().filter(|id| id != NEW_VALUE) {
                    f.set(&id, &text);
                }
                if main == NEW_STORE { f.new_secret.as_ref().is_some_and(NewSecret::can_store) } else { f.can_save() }
            })
        {
            return;
        }
        let Some(form) = self.mcp.form.as_mut() else { return };
        let Some(id) = form.typing.take() else { return };
        if id == NEW_VALUE {
            // New Secret…'s value stays in its field, for Store
            self.mcp.value.update(cx, |f, _| f.set_menu_open(false));
        } else {
            form.set(&id, &text);
            self.mcp.field.update(cx, |f, cx| {
                f.set_menu_open(false);
                f.set_text("", cx);
            });
        }
        self.focus_pages = true;
        self.rebuild(false);
        match main {
            Some(main) => self.land(main, cx),
            None if by != 0 => self.move_stop(by, cx),
            None => {}
        }
        cx.notify();
    }

    /// VEL-154: the form's main button when the row after the one typed in is a Cancel (Add or Save; New Secret's
    /// Store), so ↓ out of the last field never lands on Cancel.
    fn main_after(&self) -> Option<&'static str> {
        let stops = self.stops();
        let at = stops.iter().position(|s| Some(*s) == self.stop)?;
        match self.rows.get(*stops.get(at + 1)?)?.id.as_deref()? {
            "mcp.edit.cancel" => Some("mcp.edit.save"),
            NEW_CANCEL => Some(NEW_STORE),
            _ => None,
        }
    }

    /// ←→ on one of the form's choices: Connects by, Signs in with, a secret.
    pub(crate) fn mcp_choose(&mut self, id: &str, k: usize, cx: &mut Context<Self>) {
        let options = match self.rows.iter().find(|r| r.id.as_deref() == Some(id)).map(|r| &r.kind) {
            Some(Kind::Choice { options, .. }) => options.clone(),
            _ => return,
        };
        let Some(form) = self.mcp.form.as_mut() else { return };
        let d = &mut form.draft;
        match id {
            "mcp.edit.transport" => d.transport = Transport::ALL[k.min(1)],
            "mcp.edit.auth" => {
                d.auth = Auth::ALL[k.min(2)];
                if d.auth == Auth::Header && d.secrets.is_empty() {
                    d.secrets.push(McpDraft::header());
                }
            }
            _ => {
                let Some(i) = secret_ix(id) else { return };
                // VEL-105 step 4: New Secret… opens its form, the secret as it was (Swift's `pick`)
                if options.get(k).map(String::as_str) == Some(NEW_OPTION) {
                    self.new_secret(i, cx);
                    return;
                }
                let Some(s) = d.secrets.get_mut(i) else { return };
                s.secret = if k == 0 { String::new() } else { options.get(k).cloned().unwrap_or_default() };
            }
        }
        form.problem = None;
        self.rebuild(false);
        cx.notify();
    }

    /// A switch of the form's: Every machine, or one machine. False: not the form's.
    pub(crate) fn mcp_toggle(&mut self, id: &str, on: bool, cx: &mut Context<Self>) -> bool {
        let Some(form) = self.mcp.form.as_mut() else { return false };
        let d = &mut form.draft;
        if id == "mcp.edit.nodes.all" {
            d.all_nodes = on;
        } else if let Some(m) = id.strip_prefix("mcp.edit.node.") {
            d.nodes.retain(|n| n != m);
            if on {
                d.nodes.push(m.to_string());
            }
        } else {
            return false;
        }
        form.problem = None;
        self.rebuild(false);
        cx.notify();
        true
    }

    /// Return on a button row.
    pub(crate) fn press_button(&mut self, id: &str, cx: &mut Context<Self>) {
        // VEL-105: a click (or VoiceOver's press) on Account's or Security's buttons does what Return does there
        if self.account_activate(id, cx) || self.security_activate(id, cx) || self.agents_activate(id, cx) {
            return;
        }
        // VEL-105 step 5a: "Add a time…" and the time's editor's buttons on Machines (awake.rs)
        if self.page == crate::pages::Page::Machines && self.awake_activate(id, cx) {
            return;
        }
        match id {
            ADD if self.data.owns_workspace => self.open_form(None, cx),
            "mcp.edit.save" => self.save_form(cx),
            "mcp.edit.cancel" => self.cancel_form(cx),
            "mcp.edit.remove" => {
                if let Some(name) = self.mcp.form.as_ref().and_then(|f| f.original.as_ref()).map(|o| o.name.clone()) {
                    self.ask_remove(&name, cx);
                }
            }
            "mcp.edit.secret.add" => self.add_secret(cx),
            NEW_CANCEL => self.cancel_new_secret(cx),
            NEW_STORE => self.store_new_secret(cx),
            NEW_RETRY => self.retry_new_secret(cx),
            // VEL-105 step 5: Settings › Advanced › Storage (lib.rs)
            crate::rows::CLEAR_IMAGES => self.clear_media(false, cx),
            crate::rows::CLEAR_ALL => self.clear_media(true, cx),
            crate::rows::MAC_NOTIFY => cx.open_url(next_board::notify::MAC_SETTINGS),
            _ => {}
        }
    }

    // ---- VEL-105 step 4: New Secret…

    /// the masked field let go of, its words gone (the form went, or the secret's in)
    fn clear_value(&mut self, cx: &mut Context<Self>) {
        self.mcp.value.update(cx, |f, cx| {
            f.set_menu_open(false);
            f.set_text("", cx);
        });
    }

    /// New Secret… for the `i`th header's or variable's row (Return on its secret, or the choice): its form under the
    /// row, named for the server and the header, the keys typing its value (Swift's `newSecret(for:)`).
    pub fn new_secret(&mut self, i: usize, cx: &mut Context<Self>) {
        if self.typing_in().is_some() {
            self.leave_field(0, cx);
        }
        let Some(form) = self.mcp.form.as_mut() else { return };
        let Some(s) = form.draft.secrets.get(i) else { return };
        if form.new_secret.as_ref().is_some_and(|n| n.busy) {
            return;
        }
        let name = suggested_secret(&form.draft.name, &s.key, form.draft.transport == Transport::Stdio);
        let mut n = NewSecret { row: i, name, ..Default::default() };
        n.who.load(&*self.board.borrow());
        form.new_secret = Some(n);
        self.clear_value(cx);
        self.rebuild(false);
        self.land(NEW_VALUE, cx);
        self.start_typing(NEW_VALUE, cx);
    }

    /// VEL-231: a key in who else while its list shows: ↑↓ highlight, Tab or Return picks (the field empties), Esc
    /// closes the list. False: the form's as ever.
    fn access_key(&mut self, k: MenuKey, cx: &mut Context<Self>) -> bool {
        let text = self.mcp.field.read(cx).value().to_string();
        let Some(n) = self.mcp.form.as_mut().and_then(|f| f.new_secret.as_mut()) else { return false };
        let done = match k {
            MenuKey::Up => n.who.step(-1, &text),
            MenuKey::Down => n.who.step(1, &text),
            MenuKey::Accept => n.who.accept(&text),
            MenuKey::Cancel => n.who.cancel(&text),
        };
        if done && k == MenuKey::Accept {
            n.access.clear();
            self.mcp.field.update(cx, |f, cx| f.set_text("", cx));
        }
        if done {
            self.rebuild(false);
            cx.notify();
        }
        done
    }

    /// VEL-231: a click on the list's row `ix` (picked, the field emptied), or a chip's × (`ix` off).
    fn access_click(&mut self, ix: usize, pick: bool, cx: &mut Context<Self>) {
        let text = self.mcp.field.read(cx).value().to_string();
        let Some(n) = self.mcp.form.as_mut().and_then(|f| f.new_secret.as_mut()) else { return };
        match n.who.shown(&text).get(ix).cloned() {
            Some(s) if pick => {
                n.who.pick(&s);
                n.access.clear();
                self.mcp.field.update(cx, |f, cx| f.set_text("", cx));
            }
            _ if !pick && ix < n.who.picks.len() => _ = n.who.picks.remove(ix),
            _ => return,
        }
        self.rebuild(false);
        cx.notify();
    }

    /// Cancel, or Esc in its form: it goes, the value with it, the keys back on its row's secret.
    pub fn cancel_new_secret(&mut self, cx: &mut Context<Self>) {
        if self.typing_in().is_some() {
            self.leave_field(0, cx);
        }
        let Some(n) = self.mcp.form.as_mut().and_then(|f| f.new_secret.take()) else { return };
        self.clear_value(cx);
        self.focus_pages = true;
        self.rebuild(false);
        self.land(&format!("mcp.edit.secret.{}.value", n.row), cx);
    }

    /// The value as it's typed: only how long it is reaches the form (its dots).
    fn value_changed(&mut self, cx: &mut Context<Self>) {
        let typed = self.mcp.value.read(cx).value().chars().count();
        let Some(n) = self.mcp.form.as_mut().and_then(|f| f.new_secret.as_mut()) else { return };
        n.typed = typed;
        n.problem = None;
        self.rebuild(false);
        cx.notify();
    }

    /// VoiceOver's value for the field (SetValue): into the masked field, never the form.
    pub(crate) fn set_new_value(&mut self, value: &str, cx: &mut Context<Self>) {
        self.mcp.value.update(cx, |f, cx| f.set_text(value, cx));
        self.value_changed(cx);
    }

    /// Return in the value: Store, once it would be taken; else on to the next row.
    fn value_return(&mut self, cx: &mut Context<Self>) {
        if self.mcp.form.as_ref().and_then(|f| f.new_secret.as_ref()).is_some_and(NewSecret::can_store) {
            self.leave_field(0, cx);
            self.store_new_secret(cx);
        } else {
            self.leave_field(1, cx);
        }
    }

    /// Store: sealed on this Mac and sent (the board's `store_secret`), the form waiting for core (`follow_new_secret`);
    /// one that can't start says why under it.
    pub fn store_new_secret(&mut self, cx: &mut Context<Self>) {
        let Some(n) = self.mcp.form.as_ref().and_then(|f| f.new_secret.clone()) else { return };
        if !n.can_store() {
            return;
        }
        if self.typing_in().is_some() {
            self.leave_field(0, cx);
        }
        // VEL-231: member ids only; a handle typed that's no one's is said under the field, and nothing goes
        let Some(Ok(access)) = self.mcp.form.as_mut().and_then(|f| f.new_secret.as_mut()).map(|n| n.who.ids(&n.access)) else {
            self.rebuild(false);
            if self.new_secret_unchecked() {
                self.land(NEW_RETRY, cx);
            }
            return cx.notify();
        };
        let value = self.mcp.value.read(cx).value().to_string();
        let draft = SecretDraft { name: n.name.clone(), value, access, ..Default::default() };
        let r = self.board.borrow_mut().store_secret(draft);
        if r.is_ok() {
            self.mcp.storing = Some(n.name.clone());
        }
        if let Some(n) = self.mcp.form.as_mut().and_then(|f| f.new_secret.as_mut()) {
            match r {
                Ok(()) => {
                    n.busy = true;
                    n.problem = None;
                }
                Err(why) => n.problem = Some(why),
            }
        }
        self.rebuild(false);
        cx.notify();
    }

    /// VEL-231: New Secret… says "Couldn't check who's here." (Retry and ⌘R read them again).
    pub(crate) fn new_secret_unchecked(&self) -> bool {
        self.mcp.form.as_ref().and_then(|f| f.new_secret.as_ref()).is_some_and(|n| n.who.unchecked())
    }

    /// VEL-231: Retry (or ⌘R): who's here read again, and Store at once when they're in, else once they come (`follow`).
    pub(crate) fn retry_new_secret(&mut self, cx: &mut Context<Self>) {
        let board = self.board.clone();
        let Some(n) = self.mcp.form.as_mut().and_then(|f| f.new_secret.as_mut()) else { return };
        if n.who.again(&*board.borrow()) {
            self.store_new_secret(cx);
        }
    }

    /// Each half second (`follow`): what New Secret…'s store came to. In: the form goes, the value with it, and its row's
    /// secret is the new one, the keys back on it (Swift's `stored(for:)`), the line under the page saying so. Turned
    /// down: the form stays with core's words. The form gone by then: only the line.
    pub(crate) fn follow_new_secret(&mut self, cx: &mut Context<Self>) {
        // VEL-231: who's here, once the board has them; a Retry that waited for them stores now
        let board = self.board.clone();
        if self.mcp.form.as_mut().and_then(|f| f.new_secret.as_mut()).is_some_and(|n| n.who.board_moved(&*board.borrow())) {
            self.store_new_secret(cx);
        }
        let Some(name) = self.mcp.storing.clone() else { return };
        let Some(done) = self.board.borrow_mut().take_secret_stored_named(&name) else { return };
        self.mcp.storing = None;
        let open = self.mcp.form.as_ref().and_then(|f| f.new_secret.as_ref()).filter(|n| n.busy && n.name == name).map(|n| n.row);
        match (done.result, open) {
            (Ok(made), Some(row)) => {
                self.clear_value(cx);
                if let Some(form) = self.mcp.form.as_mut() {
                    form.new_secret = None;
                    form.problem = None;
                    if let Some(s) = form.draft.secrets.get_mut(row) {
                        s.secret = made.item.clone();
                    }
                }
                self.status = Some(made.said());
                self.read_board();
                self.rebuild(false);
                self.land(&format!("mcp.edit.secret.{row}.value"), cx);
            }
            (Ok(made), None) => self.status = Some(made.said()),
            (Err(why), Some(_)) => {
                if let Some(n) = self.mcp.form.as_mut().and_then(|f| f.new_secret.as_mut()) {
                    n.busy = false;
                    n.problem = Some(why);
                }
                self.rebuild(false);
            }
            (Err(why), None) => self.status = Some(format!("Couldn't store {name}: {why}")),
        }
        cx.notify();
    }

    /// Add Header (Add Variable): a row, its name typed in at once (a first header is already Authorization).
    fn add_secret(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.mcp.form.as_mut() else { return };
        let http = form.draft.transport == Transport::Http;
        form.draft.secrets.push(if http { McpDraft::header() } else { McpSecret::default() });
        let n = form.draft.secrets.len();
        self.rebuild(false);
        let id = format!("mcp.edit.secret.{}.key", n - 1);
        self.land(&id, cx);
        if !http || n > 1 {
            self.start_typing(&id, cx);
        }
    }

    /// The question's Remove on a header or variable: it goes; an http server with no header left signs in with nothing.
    fn remove_secret(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(form) = self.mcp.form.as_mut() else { return };
        if i >= form.draft.secrets.len() {
            return;
        }
        form.draft.secrets.remove(i);
        let d = &mut form.draft;
        if d.transport == Transport::Http && d.auth == Auth::Header && d.secrets.is_empty() {
            d.auth = Auth::None;
        }
        self.rebuild(false);
        self.land("mcp.edit.secret.add", cx);
    }

    // ---- keys

    /// A press while the sheet, the question or the form is up. Some(true): handled; Some(false): the field's (typing);
    /// None: the page's as ever.
    pub(crate) fn mcp_key(&mut self, s: &Stroke, window: &mut Window, cx: &mut Context<Self>) -> Option<bool> {
        let plain = s.mods == 0;
        if self.mcp.github {
            // the sheet is modal: its Done is the default (↩), Esc closes it too
            if plain && matches!(s.key.as_str(), "enter" | "escape" | "space") {
                self.close_github(cx);
            }
            return Some(true);
        }
        if self.mcp.removing.is_some() {
            match s.key.as_str() {
                "enter" if plain => self.confirm_remove(cx),
                "escape" if plain => self.cancel_remove(cx),
                _ => {}
            }
            return Some(true);
        }
        if self.side != Side::Page || self.page != crate::pages::Page::Agents {
            return None;
        }
        let at = self.stop_id().map(str::to_string);
        let Some(form) = self.mcp.form.as_ref() else {
            // the list: ⌫ on a server asks to remove it
            if plain
                && s.key == "delete"
                && self.data.owns_workspace
                && let Some(e) = at.as_deref().and_then(|id| self.row_extension(id)).filter(is_server)
            {
                self.ask_remove(&e.id, cx);
                return Some(true);
            }
            return None;
        };
        if form.typing.is_some() {
            let field = if form.typing.as_deref() == Some(NEW_VALUE) { &self.mcp.value } else { &self.mcp.field };
            if field.focus_handle(cx).is_focused(window) {
                if s.key == "enter" && s.mods == next_actions::CMD {
                    self.leave_field(0, cx);
                    self.save_form(cx);
                    return Some(true);
                }
                return Some(false);
            }
            // the field let go of the keys some other way (a click): its words stay
            self.leave_field(0, cx);
        }
        let new_open = self.mcp.form.as_ref().is_some_and(|f| f.new_secret.is_some());
        match s.key.as_str() {
            // VEL-105 step 4: New Secret…'s form is in the way first
            "escape" if plain && new_open => self.cancel_new_secret(cx),
            "escape" if plain => self.cancel_form(cx),
            "enter" if s.mods == next_actions::CMD => self.save_form(cx),
            "delete" if plain => {
                let i = at.as_deref().and_then(secret_ix)?;
                self.ask_remove_secret(i, cx);
            }
            _ => return None,
        }
        Some(true)
    }

    pub(crate) fn mcp_hints(&self) -> Option<Vec<(&'static str, &'static str)>> {
        if self.mcp.github {
            return Some(vec![("Return", "done"), ("Esc", "close")]);
        }
        if self.mcp.removing.is_some() {
            return Some(vec![("Return", "remove"), ("Esc", "cancel")]);
        }
        let form = self.mcp.form.as_ref().filter(|_| self.side == Side::Page)?;
        match form.typing.as_deref() {
            Some(NEW_VALUE) => return Some(vec![("Return", "store"), ("↑↓", "rows"), ("Esc", "cancel")]),
            Some(id) if id.starts_with("mcp.edit.new.") => return Some(vec![("Return", "next"), ("↑↓", "rows"), ("Esc", "cancel")]),
            Some(_) => return Some(vec![("Return", "next"), ("↑↓", "rows"), ("Esc", "done typing"), ("⌘Return", "save")]),
            None => {}
        }
        let new_secret = self.stop_id().and_then(secret_value_ix).is_some();
        let here = self.stop.and_then(|i| self.rows.get(i)).map(|r| &r.kind);
        let mut h = match here {
            Some(Kind::Field { .. }) => vec![("↑↓", "rows"), ("Return", "type")],
            Some(Kind::Choice { .. }) if new_secret => vec![("↑↓", "rows"), ("←→", "change"), ("Return", "new secret")],
            Some(Kind::Choice { .. }) => vec![("↑↓", "rows"), ("←→", "change")],
            Some(Kind::Toggle { .. }) => vec![("↑↓", "rows"), ("Return", "turn on or off")],
            Some(Kind::Button { .. }) => vec![("↑↓", "rows"), ("Return", "press")],
            _ => vec![("↑↓", "rows")],
        };
        h.extend([("⌘Return", if form.adding() { "add" } else { "save" }), ("Esc", "cancel")]);
        Some(h)
    }

    // ---- drawing

    /// A text field's row: its name, then its words (or the field itself while typing).
    pub(crate) fn field_el(&self, ix: usize, field: Kind, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let Kind::Field { title, value, placeholder, mono } = field else { return div().into_any_element() };
        let id = self.rows.get(ix).and_then(|r| r.id.clone()).unwrap_or_default();
        let ext = self.ext_typing() == Some(id.as_str());
        let typing = ext || self.typing_in() == Some(id.as_str());
        let words: AnyElement = if ext {
            div().flex_1().min_w_0().child(self.ext_field.clone()).into_any_element()
        } else if typing {
            div().flex_1().min_w_0().child(if id == NEW_VALUE { self.mcp.value.clone() } else { self.mcp.field.clone() }).into_any_element()
        } else if value.is_empty() {
            div().flex_1().min_w_0().truncate().text_color(p.faint).child(placeholder).into_any_element()
        } else {
            div().flex_1().min_w_0().truncate().when(mono, |d| d.mono(TypeStyle::Body).font_weight(FontWeight::NORMAL)).child(value).into_any_element()
        };
        // VEL-231: who else's picks as chips before its words, and its @ list under the row while it's typed in
        let who = self.mcp.form.as_ref().and_then(|f| f.new_secret.as_ref()).filter(|_| id == NEW_ACCESS).map(|n| n.who.clone());
        let chips = who.as_ref().filter(|w| !w.picks.is_empty()).map(|w| {
            next_reply::access::chips(&w.picks, p, |k| Box::new(cx.listener(move |v, _, _, cx| v.access_click(k, false, cx))))
        });
        let typed = self.mcp.field.read(cx).value().to_string();
        let shown = who.as_ref().filter(|_| typing).map(|w| (w.shown(&typed), w)).filter(|(s, _)| !s.is_empty());
        let list = shown.map(|(s, w)| {
            next_reply::access::list(&*self.board.borrow(), &s, w.index(&s), p, |k| Box::new(cx.listener(move |v, _, _, cx| v.access_click(k, true, cx))))
        });
        // a TextField in a grouped Form (McpServerForm.swift): its name on the left, a rounded field on the right
        let row = self.card(ix, p)
            .items_center()
            .gap(pt(Space::M))
            .child(div().flex_none().w(rems(7.)).child(title))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .px(pt(6.))
                    .py(pt(2.))
                    .rounded(pt(Radius::CHIP))
                    .bg(p.top)
                    .border_1()
                    .border_color(if typing { p.accent } else { p.edge })
                    .items_center()
                    .gap(pt(4.))
                    .children(chips)
                    .child(words),
            )
            .on_click(cx.listener(move |v, _, _, cx| {
                v.select(ix, cx);
                v.start_typing(&id, cx);
            }));
        match list {
            Some(list) => div().flex().flex_col().gap(pt(4.)).child(row).child(div().pl(rems(7.)).child(list)).into_any_element(),
            None => row.into_any_element(),
        }
    }

    /// A button's row: Add MCP Server…, Add Header, Remove Server…, Cancel, Add (Save).
    pub(crate) fn button_el(&self, ix: usize, title: String, role: ButtonRole, enabled: bool, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let id = self.rows.get(ix).and_then(|r| r.id.clone()).unwrap_or_default();
        let (bg, fg) = button_colours(role, enabled, p);
        self.card(ix, p)
            .items_center()
            .cursor_pointer()
            .child(
                div()
                    .px(pt(Space::M - 2.))
                    .py(pt(3.))
                    .rounded(pt(Radius::CHIP))
                    .bg(bg)
                    .text_color(fg)
                    .typed(TypeStyle::Callout, p)
                    .when(matches!(role, ButtonRole::Default | ButtonRole::Primary), |d| d.font_weight(FontWeight::SEMIBOLD))
                    .child(title),
            )
            .on_click(cx.listener(move |v, _, _, cx| {
                v.select(ix, cx);
                v.press_button(&id, cx);
            }))
            .into_any_element()
    }

    /// VEL-105: a row of buttons (a keep-awake time's Cancel and Save, Delete Time at its far end; loupe), each drawn
    /// as `button_el` draws one. While the row has the keys, a ring a little outside the picked one: Return presses it.
    pub(crate) fn buttons_el(&self, ix: usize, buttons: Vec<RowButton>, picked: usize, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let keyed = self.stop == Some(ix) && self.side == Side::Page;
        let base = self.button_base(ix);
        let mut row = self.card(ix, p).items_center().gap(pt(Space::S - 2.));
        let mut far = false;
        for (j, b) in buttons.into_iter().enumerate() {
            // the far end's buttons after a space that takes the rest of the row
            if b.end && !far {
                far = true;
                row = row.child(div().flex_1());
            }
            let (bg, fg) = button_colours(b.role, b.enabled, p);
            let ring: gpui::Rgba = if keyed && j == picked { p.accent } else { gpui::transparent_black().into() };
            let id = b.id.clone();
            let face = div()
                .px(pt(Space::M - 2.))
                .py(pt(3.))
                .rounded(pt(Radius::CHIP))
                .bg(bg)
                .text_color(fg)
                .typed(TypeStyle::Callout, p)
                .when(matches!(b.role, ButtonRole::Default | ButtonRole::Primary), |d| d.font_weight(FontWeight::SEMIBOLD))
                .child(b.title);
            row = row.child(
                div()
                    .id(("settings-row-button", base as usize + j))
                    .relative()
                    .p(pt(2.))
                    .rounded(pt(Radius::CHIP + 2.))
                    .border_2()
                    .border_color(ring)
                    .child(track(&self.rects, base + j as u64))
                    .child(face)
                    .when(b.enabled, |d| {
                        d.cursor_pointer().on_click(cx.listener(move |v, _, _, cx| {
                            v.select(ix, cx);
                            v.press_button(&id, cx);
                        }))
                    }),
            );
        }
        row.into_any_element()
    }

    /// GitHub's sheet or a removal's question over the page, modal as the Mac's.
    pub(crate) fn mcp_overlay(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pill = |id: &'static str, a: u64, words: String, default: bool, alert: bool| {
            div()
                .id(id)
                .relative()
                .px_3()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .typed(TypeStyle::Subheadline, p)
                .font_weight(if default { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                .bg(if default && alert { p.alert } else if default { p.accent } else { p.edge })
                .text_color(if default && alert { p.alert_ink } else if default { p.ink } else { p.text })
                .child(track(&self.rects, a))
                .child(words)
        };
        let card = |a: u64| {
            div().relative().w(rems(26.)).p_4().flex().flex_col().gap_2().rounded_lg().border_1().border_color(p.edge).bg(p.top).shadow_lg().child(track(&self.rects, a))
        };
        let inner = if self.mcp.github {
            let mut c = card(A_SHEET).child(div().typed(TypeStyle::Title3, p).font_weight(FontWeight::BOLD).child("GitHub"));
            for (k, (title, sub)) in github_lines(&self.data).into_iter().enumerate() {
                let heading = sub.is_empty() && matches!(title.as_str(), "Accounts" | "Repos");
                let line = div().relative().flex().flex_col().child(track(&self.rects, A_SHEET_LINE0 + k as u64));
                c = c.child(if heading {
                    line.pt_2().typed(TypeStyle::Caption, p).font_weight(FontWeight::SEMIBOLD).text_color(p.dim).child(title.to_uppercase())
                } else if sub.is_empty() {
                    line.typed(TypeStyle::Subheadline, p).text_color(p.dim).child(title)
                } else {
                    line.child(div().child(title)).child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child(sub))
                });
            }
            c.child(
                div()
                    .flex()
                    .justify_end()
                    .pt_2()
                    .child(pill("github-done", A_SHEET_DONE, "Done".into(), true, false).on_click(cx.listener(|v, _, _, cx| v.close_github(cx)))),
            )
        } else {
            let (title, why) = self.removing_words()?;
            card(A_REMOVE)
                .child(div().font_weight(FontWeight::BOLD).child(title))
                .child(div().typed(TypeStyle::Subheadline, p).text_color(p.dim).child(why))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .pt_2()
                        .child(pill("mcp-remove-cancel", A_REMOVE_CANCEL, "Cancel".into(), false, true).on_click(cx.listener(|v, _, _, cx| v.cancel_remove(cx))))
                        .child(pill("mcp-remove-yes", A_REMOVE_YES, "Remove".into(), true, true).on_click(cx.listener(|v, _, _, cx| v.confirm_remove(cx)))),
                )
        };
        Some(
            div()
                .id("mcp-overlay")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .bg(tint(p.bottom, 0.5))
                .child(inner)
                .into_any_element(),
        )
    }

    /// The sheet's and the question's nodes, over the page's; the default button has the focus, as an alert's.
    pub(crate) fn mcp_fragment(
        &self,
        nodes: &mut Vec<(NodeId, Node)>,
        kids: &mut Vec<NodeId>,
        focus: &mut Option<NodeId>,
        rects: &std::collections::HashMap<u64, gpui::Bounds<gpui::Pixels>>,
    ) {
        let mut push = |id: u64, mut n: Node| {
            bounds(&mut n, rects, id);
            nodes.push((NodeId(id), n));
        };
        if self.mcp.github {
            let mut ids = vec![];
            for (k, (title, sub)) in github_lines(&self.data).into_iter().enumerate() {
                let mut n = Node::new(if sub.is_empty() && matches!(title.as_str(), "Accounts" | "Repos") { Role::Heading } else { Role::Label });
                n.set_label(if sub.is_empty() { title } else { format!("{title}, {sub}") });
                push(A_SHEET_LINE0 + k as u64, n);
                ids.push(NodeId(A_SHEET_LINE0 + k as u64));
            }
            let mut done = Node::new(Role::Button);
            done.set_label("Done");
            done.add_action(A11yAction::Click);
            push(A_SHEET_DONE, done);
            ids.push(NodeId(A_SHEET_DONE));
            let mut sheet = Node::new(Role::Dialog);
            sheet.set_label("GitHub");
            sheet.set_children(ids);
            push(A_SHEET, sheet);
            kids.push(NodeId(A_SHEET));
            *focus = Some(NodeId(A_SHEET_DONE));
        } else if let Some((title, why)) = self.removing_words() {
            let mut ids = vec![];
            for (id, words) in [(A_REMOVE_CANCEL, "Cancel"), (A_REMOVE_YES, "Remove")] {
                let mut b = Node::new(Role::Button);
                b.set_label(words);
                b.add_action(A11yAction::Click);
                push(id, b);
                ids.push(NodeId(id));
            }
            let mut ask = Node::new(Role::Dialog);
            ask.set_label(title);
            ask.set_description(why);
            ask.set_children(ids);
            push(A_REMOVE, ask);
            kids.push(NodeId(A_REMOVE));
            *focus = Some(NodeId(A_REMOVE_YES));
        }
    }

    /// A click from the a11y tree while the sheet or the question is up: Some(true) one of theirs, Some(false) one
    /// under them (modal: nothing there acts); None: neither is up.
    pub(crate) fn mcp_act(&mut self, id: u64, action: A11yAction, cx: &mut Context<Self>) -> Option<bool> {
        if !self.mcp.github && self.mcp.removing.is_none() {
            return None;
        }
        match (id, action) {
            (A_SHEET_DONE, A11yAction::Click) => self.close_github(cx),
            (A_REMOVE_CANCEL, A11yAction::Click) => self.cancel_remove(cx),
            (A_REMOVE_YES, A11yAction::Click) => self.confirm_remove(cx),
            _ => return Some(false),
        }
        Some(true)
    }

    /// Leaving the page: the form, the sheet and the question go, nothing saved.
    pub(crate) fn drop_mcp(&mut self, cx: &mut Context<Self>) {
        if self.mcp.form.take().is_some_and(|f| f.typing.is_some()) {
            self.mcp.field.update(cx, |f, cx| {
                f.set_menu_open(false);
                f.set_text("", cx);
            });
            self.focus_pages = true;
        }
        self.clear_value(cx);
        self.mcp.github = false;
        self.mcp.removing = None;
    }

    /// The field takes the keys once it's drawn (`start_typing`).
    pub(crate) fn mcp_focus(&mut self, window: &mut Window, cx: &mut App) {
        if self.mcp.focus_field {
            self.mcp.focus_field = false;
            let field = if self.typing_in() == Some(NEW_VALUE) { &self.mcp.value } else { &self.mcp.field };
            window.focus(&field.focus_handle(cx));
        }
    }
}

/// A button's fill and words' colour. McpServerForm.swift:571-596: Add/Save is the ink button (Tokens.swift InkButton:
/// the highlight, the sky's colour on it), Remove Server… the destructive one, the rest the system's bordered buttons.
fn button_colours(role: ButtonRole, enabled: bool, p: &Palette) -> (gpui::Rgba, gpui::Rgba) {
    match role {
        ButtonRole::Default if enabled => (p.highlight, p.top),
        // a card's answer in Needs you (approval_cards.rs's Look::Ink): the accent, the ink on it
        ButtonRole::Primary if enabled => (p.accent, p.ink),
        ButtonRole::Destructive => (p.quaternary, p.alert),
        _ => (p.quaternary, if enabled { p.text } else { p.dim }),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{Render, TestAppContext, VisualTestContext};
    use next_board::{Board, FixtureBoard, SharedBoard};
    use next_ui::a11y::Screen;
    use serde_json::json;

    use super::*;
    use crate::pages::Page;
    use crate::{scratch_file, ensure, view_with};

    /// The view as a test window's root, with the keys the app binds.
    struct Host(Entity<SettingsView>);
    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.0.clone())
        }
    }

    /// Swift's keys-smoke stub (SettingsKeys.swift's 12b): GitHub and two servers, as ListExtensions answers them.
    fn swift_list() -> Vec<Extension> {
        [
            json!({"id": "github", "name": "GitHub", "version": "1", "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_CORE", "state": "STATE_AVAILABLE",
                   "github": {"connected": true, "installations": [{"id": "ghi_1", "account": "pointman-ai", "repos": "REPOS_ALL"}],
                              "follows": [{"id": "ghf_1", "repo": "pointman-ai/pointman", "channel": {"id": "ch_1"}}]}}),
            json!({"id": "linear", "name": "linear", "version": "1", "kind": "KIND_MCP", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_AVAILABLE",
                   "mcpServer": {"name": {"id": "linear"}, "transport": "TRANSPORT_HTTP", "url": "https://mcp.linear.app/mcp"}}),
            json!({"id": "notion", "name": "notion", "version": "1", "kind": "KIND_MCP", "scope": {"machines": [{"name": "mac-m4"}]}, "runsIn": "RUNS_IN_NODE",
                   "state": "STATE_AVAILABLE", "mcpServer": {"name": {"id": "notion"}, "transport": "TRANSPORT_HTTP", "url": "https://mcp.notion.com/mcp",
                   "oauth": true, "scope": {"machines": [{"name": "mac-m4"}]}, "signedIn": [{"name": "mac-m4"}]}}),
        ]
        .into_iter()
        .map(|v| serde_json::from_value(v).unwrap())
        .collect()
    }

    /// Settings in a window on the fixture with Swift's list, you its `role`; on Extensions, the keys in the page.
    /// The fixture as itself (what's asked of its core), the view, and its window.
    type Opened<'a> = (Rc<RefCell<FixtureBoard>>, Entity<SettingsView>, &'a mut VisualTestContext);

    fn open<'a>(cx: &'a mut TestAppContext, name: &str, role: pb::member::Role) -> Opened<'a> {
        let file = scratch_file(name);
        ensure(&file);
        std::fs::write(&file, "").unwrap();
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let mut f = FixtureBoard::new();
        f.extensions = swift_list();
        f.workspace.role = role;
        let f = Rc::new(RefCell::new(f));
        let shared: SharedBoard = f.clone();
        let (host, cx) = cx.add_window_view(|_, cx| Host(view_with(shared, file.clone(), cx)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        v.update(cx, |v, cx| v.show(Page::Agents, cx));
        press(cx, "right");
        (f, v, cx)
    }

    fn press(cx: &mut VisualTestContext, keys: &str) {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear());
    }

    fn at(v: &Entity<SettingsView>, cx: &mut VisualTestContext) -> Option<String> {
        v.read_with(cx, |v, _| v.stop_id().map(str::to_string))
    }

    fn draft(v: &Entity<SettingsView>, cx: &mut VisualTestContext) -> McpDraft {
        v.read_with(cx, |v, _| v.mcp_form().expect("the form is open").draft.clone())
    }

    fn acts(f: &Rc<RefCell<FixtureBoard>>) -> Vec<String> {
        f.borrow().acts().to_vec()
    }

    #[gpui::test]
    fn the_github_rows_return_opens_its_sheet_and_the_sheets_return_closes_it(cx: &mut TestAppContext) {
        let (_, v, cx) = open(cx, "mcp-github", pb::member::Role::ROLE_OWNER);
        assert_eq!(at(&v, cx).as_deref(), Some(FIRST), "→ into Extensions is GitHub, first by name");
        press(cx, "enter");
        assert!(v.read_with(cx, |v, _| v.github_open()), "Return opens its sheet");
        let f = cx.update(|_, cx| v.read(cx).fragment(cx));
        let sheet = f.nodes.iter().find(|(id, _)| id.0 == A_SHEET).map(|(_, n)| n.label().unwrap_or_default().to_string());
        assert_eq!(sheet.as_deref(), Some("GitHub"));
        let lines: Vec<String> = f.nodes.iter().filter(|(id, _)| (A_SHEET_LINE0..A_SHEET_LINE0 + 30).contains(&id.0)).map(|(_, n)| n.label().unwrap_or_default().to_string()).collect();
        assert!(lines.contains(&"pointman-ai, All repos".to_string()) && lines.contains(&"pointman-ai/pointman, Followed in 1 channel".to_string()), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("not in Pointman Next yet")), "the App's install says so: {lines:?}");
        assert_eq!(f.focus, Some(NodeId(A_SHEET_DONE)), "Done is the default");
        press(cx, "down");
        assert_eq!(at(&v, cx).as_deref(), Some(FIRST), "the sheet is modal: ↓ moves nothing under it");
        press(cx, "enter");
        assert!(!v.read_with(cx, |v, _| v.github_open()), "the sheet's Return closes it");
        assert_eq!(at(&v, cx).as_deref(), Some(FIRST), "the keys back on GitHub");
        press(cx, "enter");
        press(cx, "escape");
        assert!(!v.read_with(cx, |v, _| v.github_open()), "Esc closes it too");
    }

    #[gpui::test]
    fn the_forms_keys_are_swifts_name_types_connects_by_changes_esc_cancels(cx: &mut TestAppContext) {
        let (f, v, cx) = open(cx, "mcp-keys", pb::member::Role::ROLE_OWNER);
        let mut seen = vec![];
        for _ in 0..3 {
            press(cx, "down");
            seen.push(at(&v, cx).unwrap_or_default());
        }
        assert_eq!(seen, ["agents.extension.linear", "agents.extension.notion", ADD], "↓ ↓ ↓ through the servers to Add MCP Server…");
        press(cx, "enter");
        assert_eq!(at(&v, cx).as_deref(), Some("mcp.edit.name"), "Return opens the form on its Name");
        assert_eq!(v.read_with(cx, |v, _| v.typing_in().map(str::to_string)), None, "on the row, not typing yet");
        press(cx, "enter");
        assert_eq!(v.read_with(cx, |v, _| v.typing_in().map(str::to_string)).as_deref(), Some("mcp.edit.name"), "Return types in it");
        press(cx, "g i t");
        assert_eq!(draft(&v, cx).name, "git", "typed there, none of them a key of the page's");
        assert_eq!(at(&v, cx).as_deref(), Some("mcp.edit.name"));
        press(cx, "enter");
        assert_eq!((at(&v, cx).as_deref(), v.read_with(cx, |v, _| v.typing_in().is_some())), (Some("mcp.edit.transport"), false), "Return again goes on to Connects by");
        cx.update(|window, cx| assert!(v.read(cx).focus.is_focused(window), "the page has the keys again"));
        press(cx, "right");
        assert_eq!(draft(&v, cx).transport, Transport::Stdio, "→ makes it a command");
        press(cx, "down");
        assert_eq!(at(&v, cx).as_deref(), Some("mcp.edit.command"), "↓ is then the Command");
        press(cx, "escape");
        assert_eq!((at(&v, cx).as_deref(), v.read_with(cx, |v, _| v.mcp_form().is_some())), (Some(ADD), false), "Esc cancels back to Add");
        press(cx, "up");
        press(cx, "enter");
        assert_eq!(at(&v, cx).as_deref(), Some("mcp.edit.transport"), "Return on a server opens its form on Connects by");
        assert_eq!(draft(&v, cx).name, "notion");
        press(cx, "escape");
        assert_eq!(at(&v, cx).as_deref(), Some("agents.extension.notion"), "Esc back to it");
        assert!(acts(&f).is_empty(), "nothing saved");
    }

    #[gpui::test]
    fn in_a_field_up_goes_back_and_esc_stays_on_its_row(cx: &mut TestAppContext) {
        let (_, v, cx) = open(cx, "mcp-field", pb::member::Role::ROLE_OWNER);
        v.update(cx, |v, cx| v.open_form(None, cx));
        press(cx, "down down");
        assert_eq!(at(&v, cx).as_deref(), Some("mcp.edit.url"));
        press(cx, "enter");
        press(cx, "h t t p s");
        press(cx, "up");
        assert_eq!((at(&v, cx).as_deref(), draft(&v, cx).url.as_str()), (Some("mcp.edit.transport"), "https"), "↑ to the row before, the words kept");
        press(cx, "down enter escape");
        assert_eq!((at(&v, cx).as_deref(), v.read_with(cx, |v, _| v.typing_in().is_some())), (Some("mcp.edit.url"), false), "Esc in it: back to its row");
        assert!(v.read_with(cx, |v, _| v.mcp_form().is_some()), "and the form stays");
    }

    #[gpui::test]
    fn adding_by_keys_saves_to_the_board_and_lands_on_the_new_server(cx: &mut TestAppContext) {
        let (f, v, cx) = open(cx, "mcp-add", pb::member::Role::ROLE_OWNER);
        press(cx, "down down down enter enter");
        press(cx, "g i t");
        press(cx, "enter down enter");
        cx.simulate_input("https://api.githubcopilot.com/mcp/");
        press(cx, "enter");
        assert_eq!(draft(&v, cx).url, "https://api.githubcopilot.com/mcp/");
        assert_eq!(at(&v, cx).as_deref(), Some("mcp.edit.auth"), "Return goes on to Signs in with");
        let save = |v: &Entity<SettingsView>, cx: &mut VisualTestContext| v.read_with(cx, |v, _| v.mcp_form().map(McpForm::can_save));
        assert_eq!(save(&v, cx), Some(true));
        press(cx, "cmd-enter");
        assert_eq!(acts(&f), ["CreateMcpServer git"], "⌘Return saved it to the board");
        assert!(v.read_with(cx, |v, _| v.mcp_form().is_none()), "the form closed");
        // git comes before GitHub by name, so its row is the first's stop now, as Swift's list has it
        assert_eq!(at(&v, cx).as_deref(), Some(FIRST), "the keys on the new server's row");
        let row = v.read_with(cx, |v, _| v.rows().iter().find(|r| r.id.as_deref() == Some(FIRST)).cloned()).unwrap();
        let Kind::Info { title, lines, .. } = row.kind else { panic!("{row:?}") };
        assert_eq!(title, "git");
        assert_eq!(lines, ["MCP server · api.githubcopilot.com/mcp/", "No sign-in", "No agents yet · Every machine"], "Swift's McpServerRow words");
    }

    #[gpui::test]
    fn a_change_needs_something_changed_and_saves_every_field(cx: &mut TestAppContext) {
        let (f, v, cx) = open(cx, "mcp-edit", pb::member::Role::ROLE_OWNER);
        press(cx, "down enter");
        assert_eq!(draft(&v, cx).name, "linear");
        press(cx, "cmd-enter");
        assert!(acts(&f).is_empty() && v.read_with(cx, |v, _| v.mcp_form().is_some()), "nothing changed: Save does nothing");
        // Signs in with: A header, its first header Authorization, its secret from the vault
        press(cx, "down down right");
        assert_eq!(draft(&v, cx).auth, Auth::Header);
        assert_eq!(draft(&v, cx).secrets, [McpDraft::header()], "a header's row, as most servers want it");
        assert!(!v.read_with(cx, |v, _| v.mcp_form().unwrap().can_save()), "its secret isn't picked yet");
        press(cx, "down down right");
        assert_eq!(at(&v, cx).as_deref(), Some("mcp.edit.secret.0.value"));
        assert_eq!(draft(&v, cx).secrets[0].secret, "GRAFANA_API_KEY", "the vault's first, by name");
        press(cx, "cmd-enter");
        assert_eq!(acts(&f), ["UpdateMcpServer linear"]);
        let linear = f.borrow().extensions().into_iter().find(|e| e.id == "linear").unwrap();
        assert_eq!(linear.mcp_server.as_option().unwrap().headers.get("Authorization").map(String::as_str), Some("secret:GRAFANA_API_KEY"));
        assert_eq!(at(&v, cx).as_deref(), Some("agents.extension.linear"));
    }

    #[gpui::test]
    fn removing_asks_first_esc_keeps_it_return_removes_it(cx: &mut TestAppContext) {
        let (f, v, cx) = open(cx, "mcp-remove", pb::member::Role::ROLE_OWNER);
        press(cx, "down down");
        press(cx, "backspace");
        assert_eq!(v.read_with(cx, |v, _| v.removing().map(str::to_string)).as_deref(), Some("notion"), "⌫ on a server asks first");
        let f1 = cx.update(|_, cx| v.read(cx).fragment(cx));
        assert_eq!(f1.focus, Some(NodeId(A_REMOVE_YES)));
        press(cx, "escape");
        assert!(v.read_with(cx, |v, _| v.removing().is_none()) && acts(&f).is_empty(), "Esc: kept");
        // from its form: Remove Server…, then Return
        press(cx, "enter");
        v.update(cx, |v, cx| v.land("mcp.edit.remove", cx));
        press(cx, "enter");
        assert_eq!(v.read_with(cx, |v, _| v.removing().map(str::to_string)).as_deref(), Some("notion"));
        press(cx, "enter");
        assert_eq!(acts(&f), ["DeleteMcpServer notion"]);
        assert!(v.read_with(cx, |v, _| v.mcp_form().is_none() && !v.rows().iter().any(|r| r.id.as_deref() == Some("agents.extension.notion"))), "gone at once");
        assert_eq!(at(&v, cx).as_deref(), Some(ADD));
    }

    #[gpui::test]
    fn one_core_turns_down_comes_back_saying_why(cx: &mut TestAppContext) {
        let (f, v, cx) = open(cx, "mcp-refused", pb::member::Role::ROLE_OWNER);
        f.borrow_mut().refuse_writes(Some("that name is taken"));
        v.update(cx, |v, cx| {
            v.open_form(None, cx);
            if let Some(form) = v.mcp.form.as_mut() {
                form.draft = McpDraft { name: "git".into(), url: "https://x.example/mcp".into(), ..Default::default() };
            }
            v.save_form(cx);
        });
        assert!(f.borrow().extensions().iter().any(|e| e.id == "git"), "shown at once");
        let lines = f.borrow_mut().take_refused();
        assert_eq!(lines, ["Couldn't add git: that name is taken"]);
        v.update(cx, |v, cx| v.refused(lines[0].clone(), cx));
        assert_eq!(v.read_with(cx, |v, _| v.status().map(str::to_string)).as_deref(), Some("Couldn't add git: that name is taken"));
        assert!(!v.read_with(cx, |v, _| v.rows().iter().any(|r| r.id.as_deref() == Some("agents.extension.git"))), "put back: gone");
    }

    #[gpui::test]
    fn a_member_has_no_add_and_a_servers_return_opens_nothing(cx: &mut TestAppContext) {
        let (f, v, cx) = open(cx, "mcp-member", pb::member::Role::ROLE_MEMBER);
        assert!(!v.read_with(cx, |v, _| v.rows().iter().any(|r| r.id.as_deref() == Some(ADD))));
        press(cx, "down enter backspace");
        assert_eq!(at(&v, cx).as_deref(), Some("agents.extension.linear"));
        assert!(v.read_with(cx, |v, _| v.mcp_form().is_none() && v.removing().is_none()), "neither the form nor removing");
        assert!(acts(&f).is_empty());
    }

    /// VEL-105 step 4: Swift's `suggestedSecret` and SecretSheet's name rule.
    #[test]
    fn a_new_secrets_name_is_swifts_and_the_vault_takes_it() {
        assert_eq!(suggested_secret("linear", "Authorization", false), "LINEAR_TOKEN");
        assert_eq!(suggested_secret("linear", "X-API-Key", false), "LINEAR_X_API_KEY");
        assert_eq!(suggested_secret("", "", false), "MCP_TOKEN");
        assert_eq!(suggested_secret("my-server", "", false), "MY_SERVER_TOKEN");
        assert_eq!(suggested_secret("linear", "linear_api_key", true), "LINEAR_API_KEY", "a variable's own");
        assert_eq!(suggested_secret("git", "", true), "GIT_TOKEN");
        for ok in ["LINEAR_TOKEN", "_x", "linear.work", "a-b"] {
            assert!(valid_secret_name(ok), "{ok}");
        }
        for no in ["", "1ABC", "A B", "-x", "A/B"] {
            assert!(!valid_secret_name(no), "{no}");
        }
    }

    /// linear's form, signed in with a header, the keys on its secret.
    fn on_a_headers_secret<'a>(cx: &'a mut TestAppContext, name: &str) -> Opened<'a> {
        let (f, v, cx) = open(cx, name, pb::member::Role::ROLE_OWNER);
        press(cx, "down enter");
        press(cx, "down down right");
        press(cx, "down down");
        assert_eq!(at(&v, cx).as_deref(), Some("mcp.edit.secret.0.value"));
        (f, v, cx)
    }

    fn new_secret(v: &Entity<SettingsView>, cx: &mut VisualTestContext) -> Option<NewSecret> {
        v.read_with(cx, |v, _| v.mcp_form().and_then(|f| f.new_secret.clone()))
    }

    /// Return on a header's secret opens New Secret… under it, named for the server, the keys in its value; Return there
    /// stores it (core never hears the value), and once core has it the row's secret is the new one.
    #[gpui::test]
    fn new_secret_stores_into_the_vault_and_picks_it_for_its_row(cx: &mut TestAppContext) {
        let (f, v, cx) = on_a_headers_secret(cx, "mcp-new-secret");
        let value = v.read_with(cx, |v, _| v.rows().iter().find(|r| r.id.as_deref() == Some("mcp.edit.secret.0.value")).cloned()).unwrap();
        let Kind::Choice { options, .. } = &value.kind else { panic!("{value:?}") };
        assert_eq!(options.last().map(String::as_str), Some(NEW_OPTION), "last among its choices, as Swift's picker");
        press(cx, "enter");
        assert_eq!(new_secret(&v, cx).map(|n| (n.row, n.name)), Some((0, "LINEAR_TOKEN".into())), "named for the server and its header");
        assert_eq!(v.read_with(cx, |v, _| v.typing_in().map(str::to_string)).as_deref(), Some(NEW_VALUE), "the keys in its value");
        let ids: Vec<String> = v.read_with(cx, |v, _| v.rows().iter().filter_map(|r| r.id.clone()).collect());
        let at0 = ids.iter().position(|i| i == "mcp.edit.secret.0.value").unwrap();
        assert_eq!(&ids[at0 + 1..at0 + 6], [NEW_NAME, NEW_VALUE, NEW_ACCESS, NEW_CANCEL, NEW_STORE], "in place, under its row");
        cx.simulate_input("lin_123");
        cx.run_until_parked();
        assert_eq!(new_secret(&v, cx).map(|n| n.typed), Some(7));
        let shown = v.read_with(cx, |v, _| v.rows().iter().find(|r| r.id.as_deref() == Some(NEW_VALUE)).cloned()).unwrap();
        assert!(matches!(&shown.kind, Kind::Field { value, .. } if value == "\u{2022}".repeat(7).as_str()), "dots, never its words: {shown:?}");
        let tree = cx.update(|_, cx| v.read(cx).fragment(cx));
        let said: Vec<String> = tree.nodes.iter().filter(|(_, n)| n.role() == Role::PasswordInput).map(|(_, n)| n.value().unwrap_or_default().to_string()).collect();
        assert_eq!(said, ["\u{2022}".repeat(7)], "a password field, said as dots");
        assert!(!format!("{:?}", v.read_with(cx, |v, _| v.mcp_form().cloned())).contains("lin_123"), "the value isn't in the form");
        press(cx, "enter");
        let all = acts(&f);
        assert_eq!(all.last().map(String::as_str), Some("StoreSecret LINEAR_TOKEN"));
        assert!(!all.iter().any(|a| a.contains("lin_123")), "core never hears the value");
        assert_eq!(new_secret(&v, cx).map(|n| n.busy), Some(true), "waiting for core");
        v.update(cx, |v, cx| v.follow_new_secret(cx));
        assert_eq!(new_secret(&v, cx), None, "in: the form goes");
        assert_eq!(draft(&v, cx).secrets[0].secret, "LINEAR_TOKEN", "the row's secret is the new one");
        assert_eq!(at(&v, cx).as_deref(), Some("mcp.edit.secret.0.value"), "the keys back on it");
        assert_eq!(v.read_with(cx, |v, _| v.status().map(str::to_string)).as_deref(), Some("Stored LINEAR_TOKEN v1 in the vault"));
        assert_eq!(v.read_with(cx, |v, cx| v.mcp.value.read(cx).value().to_string()), "", "the value went with it");
        assert!(f.borrow_mut().take_secret_stored().is_none(), "its answer taken, once");
    }

    /// ←→ go round the vault's secrets, never onto New Secret…; Esc in its value closes it, the server's form stays.
    #[gpui::test]
    fn arrows_skip_new_secret_and_esc_cancels_it(cx: &mut TestAppContext) {
        let (f, v, cx) = on_a_headers_secret(cx, "mcp-new-secret-keys");
        for _ in 0..12 {
            press(cx, "right");
        }
        assert!(new_secret(&v, cx).is_none(), "→ never opens it");
        assert_ne!(draft(&v, cx).secrets[0].secret, NEW_OPTION);
        assert!(!draft(&v, cx).secrets[0].secret.is_empty(), "on the last of the vault's");
        press(cx, "enter");
        cx.simulate_input("abc");
        press(cx, "escape");
        assert_eq!(new_secret(&v, cx), None, "Esc in the value: its form goes");
        assert_eq!((at(&v, cx).as_deref(), v.read_with(cx, |v, _| v.mcp_form().is_some())), (Some("mcp.edit.secret.0.value"), true), "on its row, the server's form still open");
        assert_eq!(v.read_with(cx, |v, cx| v.mcp.value.read(cx).value().to_string()), "", "what was typed is gone");
        // the menu's New Secret… opens it too
        let k = v.read_with(cx, |v, _| match &v.rows().iter().find(|r| r.id.as_deref() == Some("mcp.edit.secret.0.value")).unwrap().kind {
            Kind::Choice { options, .. } => options.len() - 1,
            _ => unreachable!(),
        });
        v.update(cx, |v, cx| v.mcp_choose("mcp.edit.secret.0.value", k, cx));
        assert!(new_secret(&v, cx).is_some(), "picked from the menu: open");
        press(cx, "escape");
        press(cx, "escape");
        assert!(v.read_with(cx, |v, _| v.mcp_form().is_none()), "Esc again cancels the server's form");
        assert!(!acts(&f).iter().any(|a| a.starts_with("StoreSecret")), "nothing stored");
    }

    /// VEL-154: typing a header's name, ↓ lands on its "from" row; ⌫ there asks first, as Remove Server… does (Esc keeps
    /// it, Return takes it off the form, nothing saved).
    #[gpui::test]
    fn backspace_on_a_header_asks_first_esc_keeps_it_return_takes_it_off(cx: &mut TestAppContext) {
        let (f, v, cx) = on_a_headers_secret(cx, "mcp-header-asks");
        press(cx, "up");
        assert_eq!(at(&v, cx).as_deref(), Some("mcp.edit.secret.0.key"));
        press(cx, "enter");
        cx.simulate_input("X");
        press(cx, "down");
        assert_eq!(at(&v, cx).as_deref(), Some("mcp.edit.secret.0.value"), "↓ out of its name: its from row");
        press(cx, "backspace");
        assert_eq!(draft(&v, cx).secrets.len(), 1, "⌫ asks first: the header's still there");
        let tree = cx.update(|_, cx| v.read(cx).fragment(cx));
        assert_eq!(tree.focus, Some(NodeId(A_REMOVE_YES)), "the question has the keys");
        let asked: Vec<String> = tree.nodes.iter().filter(|(_, n)| n.role() == Role::Dialog).filter_map(|(_, n)| n.label().map(str::to_string)).collect();
        let key = draft(&v, cx).secrets[0].key.clone();
        assert!(key.ends_with('X'), "what was typed is in its name: {key:?}");
        assert_eq!(asked, [format!("Remove the header {key}?")]);
        press(cx, "escape");
        assert_eq!(draft(&v, cx).secrets.len(), 1, "Esc: kept");
        assert_eq!(at(&v, cx).as_deref(), Some("mcp.edit.secret.0.value"));
        press(cx, "backspace");
        press(cx, "enter");
        assert!(draft(&v, cx).secrets.is_empty(), "Return: off the form");
        assert!(v.read_with(cx, |v, _| v.mcp_form().is_some()) && acts(&f).is_empty(), "the form stays, nothing saved");
    }

    /// VEL-154: out of New Secret's last field (Handles), ↓ and Return go to Store, never Cancel under it; while Store is
    /// off (no value yet) the field keeps the keys. Cancel is the arrow up from Store.
    #[gpui::test]
    fn out_of_new_secrets_handles_down_goes_to_store_never_cancel(cx: &mut TestAppContext) {
        let (f, v, cx) = on_a_headers_secret(cx, "mcp-new-secret-down");
        press(cx, "enter");
        assert_eq!(v.read_with(cx, |v, _| v.typing_in().map(str::to_string)).as_deref(), Some(NEW_VALUE));
        press(cx, "down enter");
        assert_eq!(v.read_with(cx, |v, _| v.typing_in().map(str::to_string)).as_deref(), Some(NEW_ACCESS), "typing in Handles");
        cx.simulate_input("@boardsmith");
        press(cx, "down");
        assert_eq!(v.read_with(cx, |v, _| v.typing_in().map(str::to_string)).as_deref(), Some(NEW_ACCESS), "no value: Store's off, the field keeps the keys");
        cx.simulate_input(" x");
        assert_eq!(v.read_with(cx, |v, _| v.typing_in().map(str::to_string)).as_deref(), Some(NEW_ACCESS), "still typing in it");
        press(cx, "up");
        assert_eq!(at(&v, cx).as_deref(), Some(NEW_VALUE));
        assert_eq!(new_secret(&v, cx).map(|n| n.access).as_deref(), Some("@boardsmith x"), "what was typed is kept");
        press(cx, "enter");
        cx.simulate_input("lin_123");
        press(cx, "down enter");
        press(cx, "down");
        assert_eq!(at(&v, cx).as_deref(), Some(NEW_STORE), "↓ out of Handles: Store");
        assert!(new_secret(&v, cx).is_some() && !acts(&f).iter().any(|a| a.starts_with("StoreSecret")), "nothing stored by the ↓");
        press(cx, "up");
        assert_eq!(at(&v, cx).as_deref(), Some(NEW_CANCEL), "Cancel: the arrow up from Store");
        press(cx, "up enter");
        press(cx, "enter");
        assert_eq!(at(&v, cx).as_deref(), Some(NEW_STORE), "Return out of Handles: Store too");
        assert!(new_secret(&v, cx).is_some(), "still open");
    }

    /// VEL-231: who else is the @ list's members: typing narrows it, Return or Tab picks one as a chip (the field
    /// empties), ⌫ in the empty field takes it off; Store sends member ids only, a handle typed in full counting, and one
    /// that's no one's stops it, said under the field.
    #[gpui::test]
    fn who_else_picks_members_and_stores_their_ids(cx: &mut TestAppContext) {
        let (f, v, cx) = on_a_headers_secret(cx, "mcp-new-secret-who");
        press(cx, "enter");
        cx.simulate_input("lin_123");
        press(cx, "down enter");
        let who = |v: &Entity<SettingsView>, cx: &mut VisualTestContext| new_secret(v, cx).map(|n| n.who.picks.iter().map(|(id, h)| format!("{h}={id}")).collect::<Vec<_>>()).unwrap_or_default();
        cx.simulate_input("vel29-r");
        let shown = new_secret(&v, cx).map(|n| n.who.shown("vel29-r").into_iter().map(|s| s.insert).collect::<Vec<_>>());
        assert_eq!(shown, Some(vec!["vel29-reply".to_string()]));
        press(cx, "enter");
        assert_eq!(who(&v, cx), ["vel29-reply=mem_21026"]);
        assert_eq!(v.read_with(cx, |v, cx| v.mcp.field.read(cx).value().to_string()), "", "the field empties");
        press(cx, "backspace");
        assert!(who(&v, cx).is_empty(), "⌫ in the empty field: the chip comes off");
        cx.simulate_input("vel29-r");
        press(cx, "tab");
        assert_eq!(who(&v, cx), ["vel29-reply=mem_21026"], "Tab picks too");
        cx.simulate_input("zzz");
        press(cx, "down");
        assert_eq!(at(&v, cx).as_deref(), Some(NEW_STORE), "no list: ↓ goes on to Store");
        press(cx, "enter");
        assert!(!acts(&f).iter().any(|a| a.starts_with("StoreSecret")), "nothing sent");
        let said = |v: &Entity<SettingsView>, cx: &mut VisualTestContext, t: &str| v.read_with(cx, |v, _| v.rows().iter().any(|r| matches!(&r.kind, Kind::Note(n) if n == t)));
        assert!(said(&v, cx, "No one here is @zzz"));
        press(cx, "up up enter");
        assert_eq!(v.read_with(cx, |v, _| v.typing_in().map(str::to_string)).as_deref(), Some(NEW_ACCESS));
        press(cx, "backspace backspace backspace");
        assert!(!said(&v, cx, "No one here is @zzz"), "typing again clears it");
        cx.simulate_input("Velocity");
        press(cx, "escape");
        assert!(new_secret(&v, cx).is_some(), "Esc closed the list, not the form");
        press(cx, "down enter");
        assert_eq!(acts(&f).last().map(String::as_str), Some("StoreSecret LINEAR_TOKEN access mem_21026,mem_20805"), "ids only, the typed handle's too");
    }

    /// VEL-231: who's here not read (core out of reach): Store says "Couldn't check who's here." with Retry on the keys,
    /// never "No one here", and sends nothing; Retry with them still out waits; ⌘R with them in stores, once.
    #[gpui::test]
    fn who_else_unchecked_waits_for_members_then_stores(cx: &mut TestAppContext) {
        let (f, v, cx) = on_a_headers_secret(cx, "mcp-new-secret-unchecked");
        let kept = f.borrow_mut().swap_members(vec![]);
        press(cx, "enter");
        cx.simulate_input("lin_123");
        press(cx, "down enter");
        cx.simulate_input("velocity");
        press(cx, "down enter");
        let said = |v: &Entity<SettingsView>, cx: &mut VisualTestContext, t: &str| v.read_with(cx, |v, _| v.rows().iter().any(|r| matches!(&r.kind, Kind::Note(n) if n == t)));
        assert!(said(&v, cx, next_reply::access::UNCHECKED) && !said(&v, cx, "No one here is @velocity"));
        assert_eq!(at(&v, cx).as_deref(), Some(NEW_RETRY), "the keys on Retry");
        press(cx, "enter");
        assert!(!acts(&f).iter().any(|a| a.starts_with("StoreSecret")), "still out: nothing sent");
        f.borrow_mut().swap_members(kept);
        press(cx, "cmd-r");
        assert!(acts(&f).iter().any(|a| a.starts_with("StoreSecret")), "⌘R: stored at once");
        v.update(cx, |v, cx| v.follow_new_secret(cx));
        let stores: Vec<_> = acts(&f).into_iter().filter(|a| a.starts_with("StoreSecret")).collect();
        assert_eq!(stores, ["StoreSecret LINEAR_TOKEN access mem_20805"], "not again when the wait ends");
    }

    /// Core turning it down: the form stays with core's words, and Store can go again.
    #[gpui::test]
    fn a_refused_new_secret_stays_with_cores_words(cx: &mut TestAppContext) {
        let (f, v, cx) = on_a_headers_secret(cx, "mcp-new-secret-refused");
        f.borrow_mut().refuse_writes(Some("No machine may open it"));
        press(cx, "enter");
        cx.simulate_input("lin_123");
        press(cx, "enter");
        v.update(cx, |v, cx| v.follow_new_secret(cx));
        let n = new_secret(&v, cx).expect("the form stays");
        assert_eq!((n.busy, n.problem.as_deref()), (false, Some("No machine may open it")));
        assert!(n.can_store(), "Store can go again, the value still typed");
        assert!(v.read_with(cx, |v, _| v.rows().iter().any(|r| matches!(&r.kind, Kind::Note(t) if t == "No machine may open it"))), "said under it");
        assert_eq!(draft(&v, cx).secrets[0].secret, "", "the row's secret as it was");
    }

    #[test]
    fn the_forms_rows_are_swifts_stops_in_order() {
        let data = Data { secrets: next_board::fixture().borrow().secrets(), ..Default::default() };
        let form = McpForm { original: None, draft: McpDraft::default(), typing: None, problem: None, new_secret: None };
        let ids: Vec<String> = form_rows(&form, &data).into_iter().filter_map(|r| r.id).collect();
        assert_eq!(ids, ["mcp.edit.name", "mcp.edit.transport", "mcp.edit.url", "mcp.edit.auth", "mcp.edit.nodes.all", "mcp.edit.cancel", "mcp.edit.save"]);
        let mut edit = form.clone();
        edit.draft = McpDraft { name: "git".into(), transport: Transport::Stdio, command: "npx".into(), all_nodes: false, ..Default::default() };
        edit.draft.secrets.push(McpSecret { key: "TOKEN".into(), secret: "GONE".into() });
        edit.original = Some(edit.draft.clone());
        let rows = form_rows(&edit, &data);
        let ids: Vec<String> = rows.iter().filter_map(|r| r.id.clone()).collect();
        assert_eq!(ids, ["mcp.edit.transport", "mcp.edit.command", "mcp.edit.args", "mcp.edit.secret.0.key", "mcp.edit.secret.0.value", "mcp.edit.secret.add",
                         "mcp.edit.nodes.all", "mcp.edit.remove", "mcp.edit.cancel", "mcp.edit.save"], "no machines with nodes: none to pick");
        let value = rows.iter().find(|r| r.id.as_deref() == Some("mcp.edit.secret.0.value")).unwrap();
        let Kind::Choice { options, current, .. } = &value.kind else { panic!() };
        assert_eq!((options[current.to_owned()].as_str(), options[0].as_str()), ("GONE", "Pick a secret"), "one gone from the vault is still a choice");
        assert!(rows.iter().any(|r| matches!(&r.kind, Kind::Button { title, enabled: false, .. } if title == "Save")), "nothing changed: Save is off");
    }
}
