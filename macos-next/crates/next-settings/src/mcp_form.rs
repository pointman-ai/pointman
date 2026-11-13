//! Settings › Extensions' MCP servers and GitHub by keys, as the Mac app's (ios/MessageBoard/Settings/McpServerForm.swift,
//! Support/Extensions.swift, Support/GitHub.swift): the GitHub row's Return opens its sheet, and the sheet's Return (or
//! Esc) closes it; ↓ goes through the servers to Add MCP Server…, whose Return opens the form in place of the list, on
//! its Name. Every field of the form is a stop: Return on a text field types in it, and there Return and ↓ go on to the
//! next row, ↑ back to the one before, Esc back to its own row; ←→ change a choice (Connects by: URL, Command), Return
//! or Space flip a switch. Esc cancels the form back to where it came from (Add, or the server's row), ⌘Return saves.
//! Return on a server opens its form on Connects by; ⌫ on a server, or the form's Remove Server…, asks first.
//!
//! Saving and removing go to the board (`Board::save_mcp_server`, `remove_mcp_server`): shown at once, core told after;
//! one core turns down comes back with its line under the page. Signing in (Sign In, a new vault secret) and the
//! GitHub App's install stay lines that say they aren't in Pointman Next yet: no browser, no OAuth. Which agents get a
//! server is shown, not changed (Swift grants and revokes each after a save).

use gpui::{AnyElement, App, Context, Entity, Focusable, FontWeight, IntoElement, Subscription, Window, div, prelude::*, rems};
use next_actions::Stroke;
use next_board::mcp_writes::{self, Auth, McpDraft, McpSecret, Transport, is_server};
use next_board::{Extension, pb};
use next_theme::Palette;
use next_theme::tokens::{Radius, Space, TypeStyle, Typed, pt};
use next_ui::accesskit::{Action as A11yAction, Node, NodeId, Role};
use next_ui::text_input::{Changed, MenuKey};
use next_ui::{TextInput, track};

use crate::rows::{ButtonRole, Data, Kind, Row, Tone};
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

pub const REMOVE_WHY: &str =
    "It goes from every machine, and the agents it's for lose its tools, each once it's next idle. Its secrets stay in the vault.";

/// What's open over the Extensions page: the form, GitHub's sheet, a removal's question; and the one text field the
/// form types in.
pub struct Mcp {
    pub(crate) form: Option<McpForm>,
    pub(crate) github: bool,
    pub(crate) removing: Option<String>,
    pub(crate) field: Entity<TextInput>,
    /// the next render gives the field the keys
    pub(crate) focus_field: bool,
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
                v.leave_field(by, cx);
            }),
            cx.subscribe(&field, |v: &mut SettingsView, _, _: &Changed, cx| v.field_changed(cx)),
        ];
        (Mcp { form: None, github: false, removing: None, field, focus_field: false }, subs)
    }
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
            _ => d.secrets.get(secret_ix(id)?)?.key.clone(),
        })
    }

    /// Sets a text field's words: a name in lowercase, as Swift's field makes it.
    pub fn set(&mut self, id: &str, text: &str) {
        let text = text.replace('\n', " ");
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
    let lines = vec![format!("MCP server · {}", target(e)), auth_words(e, &machines(data)), who_words(&d)];
    let badge = crate::rows::problem(e).map(|p| (p, Tone::Alert));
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
            let current = options.iter().position(|o| *o == s.secret).unwrap_or(0);
            let from = if s.key.is_empty() { "From".to_string() } else { format!("{} from", s.key) };
            out.push(Row { id: Some(format!("mcp.edit.secret.{i}.value")), kind: Kind::Choice { title: from, options, current } });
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
            Auth::Header => "Each header's whole value comes from its secret, \"Bearer …\" included. Core seals it to the machines that run the server, whose nodes read it; agents never see it. A new secret: not in Pointman Next yet.",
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
        self.mcp.removing.as_deref()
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
            return crate::rows::ordered(&rest).into_iter().next();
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
        self.mcp.form = Some(McpForm { original, draft, typing: None, problem: None });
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
        self.mcp.removing = Some(name.to_string());
        cx.notify();
    }

    pub fn cancel_remove(&mut self, cx: &mut Context<Self>) {
        self.mcp.removing = None;
        cx.notify();
    }

    /// The question's Remove: gone from the list at once, the keys on Add MCP Server….
    pub fn confirm_remove(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.mcp.removing.take() else { return };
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
        let Some(form) = self.mcp.form.as_mut() else { return };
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
        form.set(&id, &text);
        form.problem = None;
        self.rebuild(false);
        cx.notify();
    }

    /// Out of the field: Return and ↓ on to the next row (1), ↑ to the one before (-1), Esc back to its own (0); the
    /// page has the keys again.
    pub fn leave_field(&mut self, by: i32, cx: &mut Context<Self>) {
        let text = self.mcp.field.read(cx).value().to_string();
        let Some(form) = self.mcp.form.as_mut() else { return };
        let Some(id) = form.typing.take() else { return };
        form.set(&id, &text);
        self.mcp.field.update(cx, |f, cx| {
            f.set_menu_open(false);
            f.set_text("", cx);
        });
        self.focus_pages = true;
        self.rebuild(false);
        if by != 0 {
            self.move_stop(by, cx);
        }
        cx.notify();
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
                let Some(s) = secret_ix(id).and_then(|i| d.secrets.get_mut(i)) else { return };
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
            _ => {}
        }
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

    /// ⌫ on a header's or variable's row: it goes; an http server with no header left signs in with nothing.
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
            if self.mcp.field.focus_handle(cx).is_focused(window) {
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
        match s.key.as_str() {
            "escape" if plain => self.cancel_form(cx),
            "enter" if s.mods == next_actions::CMD => self.save_form(cx),
            "delete" if plain => {
                let i = at.as_deref().and_then(secret_ix)?;
                self.remove_secret(i, cx);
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
        if form.typing.is_some() {
            return Some(vec![("Return", "next"), ("↑↓", "rows"), ("Esc", "done typing"), ("⌘Return", "save")]);
        }
        let here = self.stop.and_then(|i| self.rows.get(i)).map(|r| &r.kind);
        let mut h = match here {
            Some(Kind::Field { .. }) => vec![("↑↓", "rows"), ("Return", "type")],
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
        let typing = self.typing_in() == Some(id.as_str());
        let words: AnyElement = if typing {
            div().flex_1().min_w_0().child(self.mcp.field.clone()).into_any_element()
        } else if value.is_empty() {
            div().flex_1().min_w_0().truncate().text_color(p.faint).child(placeholder).into_any_element()
        } else {
            div().flex_1().min_w_0().truncate().when(mono, |d| d.mono(TypeStyle::Body).font_weight(FontWeight::NORMAL)).child(value).into_any_element()
        };
        // a TextField in a grouped Form (McpServerForm.swift): its name on the left, a rounded field on the right
        self.card(ix, p)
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
                    .child(words),
            )
            .on_click(cx.listener(move |v, _, _, cx| {
                v.select(ix, cx);
                v.start_typing(&id, cx);
            }))
            .into_any_element()
    }

    /// A button's row: Add MCP Server…, Add Header, Remove Server…, Cancel, Add (Save).
    pub(crate) fn button_el(&self, ix: usize, title: String, role: ButtonRole, enabled: bool, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let id = self.rows.get(ix).and_then(|r| r.id.clone()).unwrap_or_default();
        // McpServerForm.swift:571-596: Add/Save is the ink button (Tokens.swift InkButton: the highlight, the sky's colour
        // on it), Remove Server… the destructive one, the rest the system's bordered buttons
        let (bg, fg) = match role {
            ButtonRole::Default if enabled => (p.highlight, p.top),
            ButtonRole::Destructive => (p.quaternary, p.alert),
            _ => (p.quaternary, if enabled { p.text } else { p.dim }),
        };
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
                    .when(role == ButtonRole::Default, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .child(title),
            )
            .on_click(cx.listener(move |v, _, _, cx| {
                v.select(ix, cx);
                v.press_button(&id, cx);
            }))
            .into_any_element()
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
            let name = self.mcp.removing.clone()?;
            card(A_REMOVE)
                .child(div().font_weight(FontWeight::BOLD).child(format!("Remove {name}?")))
                .child(div().typed(TypeStyle::Subheadline, p).text_color(p.dim).child(REMOVE_WHY))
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
        } else if let Some(name) = &self.mcp.removing {
            let mut ids = vec![];
            for (id, words) in [(A_REMOVE_CANCEL, "Cancel"), (A_REMOVE_YES, "Remove")] {
                let mut b = Node::new(Role::Button);
                b.set_label(words);
                b.add_action(A11yAction::Click);
                push(id, b);
                ids.push(NodeId(id));
            }
            let mut ask = Node::new(Role::Dialog);
            ask.set_label(format!("Remove {name}?"));
            ask.set_description(REMOVE_WHY);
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
        self.mcp.github = false;
        self.mcp.removing = None;
    }

    /// The field takes the keys once it's drawn (`start_typing`).
    pub(crate) fn mcp_focus(&mut self, window: &mut Window, cx: &mut App) {
        if self.mcp.focus_field {
            self.mcp.focus_field = false;
            window.focus(&self.mcp.field.focus_handle(cx));
        }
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

    #[test]
    fn the_forms_rows_are_swifts_stops_in_order() {
        let data = Data { secrets: next_board::fixture().borrow().secrets(), ..Default::default() };
        let form = McpForm { original: None, draft: McpDraft::default(), typing: None, problem: None };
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
