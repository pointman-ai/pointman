//! VEL-105 step 4: Settings › Agents' writes and words, as the Swift app's Agents & Extensions page has them
//! (Support/Extensions.swift's ExtensionRow and ExtensionList; Panes/PaneSettings.swift's AgentPanesSection;
//! Settings/McpServerForm.swift's Sign In):
//!
//! - **An extension on your machines:** Add on Every Machine, Add Only on M (each online machine it isn't on), Remove
//!   from Every Machine, Remove Only from M (each machine it's on, when it's on more than one), as the row's menu; Remove
//!   asks first. InstallExtension and UninstallExtension, for the workspace's owners and admins; one that runs in core
//!   has neither.
//! - **Holding back one agent:** `app.panes.blocked`, a list of handles, beside `app.panes.agents` (config_writes.rs).
//! - **Signing in** to an extension or an MCP server: CreateSignIn, whose link opens in the browser; a machine that
//!   hasn't made one yet, or failed to, says so in Swift's words.

use crate::extensions::Changing;
use crate::{Extension, pb};

/// What a choice of the row's menu does: to every machine (None), or only these. Update: these machines' nodes to the
/// newest, whatever version they kept to before (VEL-189, the extensions manager's).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Add(Option<Vec<String>>),
    Remove(Option<Vec<String>>),
    Update(Vec<String>),
}

/// One choice of an extension's menu: its words and what it does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub words: String,
    pub change: Change,
}

/// It runs in core: no machine to add it to or take it from.
pub fn runs_in_core(e: &Extension) -> bool {
    e.runs_in == pb::extension::RunsIn::RUNS_IN_CORE
}

/// The machines it's on, once each (a machine can have two nodes) (ExtensionList.installedOn).
pub fn installed_on(e: &Extension) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for n in &e.nodes {
        let m = n.machine.as_option().map(|m| if m.name.is_empty() { m.id.clone() } else { m.name.clone() });
        let m = m.filter(|m| !m.is_empty()).unwrap_or_else(|| n.node.as_option().map(|x| x.id.clone()).unwrap_or_default());
        if !m.is_empty() && !out.contains(&m) {
            out.push(m);
        }
    }
    out
}

/// Online machines it could be added to: not there yet; none for one in core (ExtensionList.addable).
pub fn addable(e: &Extension, machines: &[String]) -> Vec<String> {
    if runs_in_core(e) {
        return vec![];
    }
    let on = installed_on(e);
    machines.iter().filter(|m| !on.contains(m)).cloned().collect()
}

/// The row's menu, as ExtensionRow's contextMenu: Add on Every Machine and Add Only on each machine it isn't on, while
/// there's one; Remove from Every Machine, and Remove Only from each when it's on more than one. Only for the
/// workspace's owners and admins (`edits`); none for one in core.
pub fn menu(e: &Extension, machines: &[String], edits: bool) -> Vec<Choice> {
    if !edits || runs_in_core(e) {
        return vec![];
    }
    let mut out = vec![];
    let add = addable(e, machines);
    if !add.is_empty() {
        out.push(Choice { words: "Add on Every Machine".into(), change: Change::Add(None) });
        out.extend(add.iter().map(|m| Choice { words: format!("Add Only on {m}"), change: Change::Add(Some(vec![m.clone()])) }));
    }
    let on = installed_on(e);
    if !on.is_empty() {
        out.push(Choice { words: "Remove from Every Machine".into(), change: Change::Remove(None) });
        if on.len() > 1 {
            out.extend(on.iter().map(|m| Choice { words: format!("Remove Only from {m}"), change: Change::Remove(Some(vec![m.clone()])) }));
        }
    }
    out
}

/// "every machine", "mac-m4" (ExtensionRow.machines).
pub fn machines_words(to: &Option<Vec<String>>) -> String {
    match to {
        None => "every machine".into(),
        Some(list) => list.join(", "),
    }
}

/// Remove's question and what it says (ExtensionRow's confirmationDialog).
pub fn remove_ask(name: &str, from: &Option<Vec<String>>) -> String {
    format!("Remove {name} from {}?", machines_words(from))
}
pub const REMOVE_WHY: &str = "Each node stops it and turns it off there. Agents on those machines lose what it adds; it can be added again.";
pub const REMOVE_YES: &str = "Remove";
/// The start of the line when core turns an add or a remove down.
pub const ADD_REFUSED: &str = "Couldn't add it";
pub const REMOVE_REFUSED: &str = "Couldn't remove it";
pub const UPDATE_REFUSED: &str = "Couldn't update it";

/// InstallExtension's and UninstallExtension's request: the extension, and its machines unless it's every one.
pub fn change_request(id: &str, machines: &Option<Vec<String>>) -> serde_json::Value {
    let mut req = serde_json::json!({"extension": {"id": id}});
    if let Some(list) = machines {
        req["nodes"] = serde_json::Value::Array(list.iter().map(|m| serde_json::json!({"name": m})).collect());
    }
    req
}

/// A change's call: its method, its request, and how its refusal's line starts. Update is InstallExtension with `want`
/// empty, the newest (Swift's MarketplaceStore.update).
pub fn change_call(id: &str, change: &Change) -> (&'static str, serde_json::Value, &'static str) {
    match change {
        Change::Add(m) => ("InstallExtension", change_request(id, m), ADD_REFUSED),
        Change::Remove(m) => ("UninstallExtension", change_request(id, m), REMOVE_REFUSED),
        Change::Update(m) => {
            let mut req = change_request(id, &Some(m.clone()));
            req["want"] = serde_json::Value::from("");
            ("InstallExtension", req, UPDATE_REFUSED)
        }
    }
}

// ---------------------------------------------------------------- signing in

/// Where a sign-in got to (CreateSignIn's answer): its link to open, still waiting for the machine's, or failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignIn {
    Link(String),
    Waiting,
    Failed(String),
}

impl SignIn {
    /// From CreateSignIn's `sign_in` (`url`, `state`, `error`).
    pub fn of(v: &serde_json::Value) -> SignIn {
        if let Some(url) = v["url"].as_str().filter(|u| !u.is_empty()) {
            return SignIn::Link(url.to_string());
        }
        let state = v["state"].as_str().unwrap_or_default().to_lowercase();
        if state.contains("failed") {
            return SignIn::Failed(v["error"].as_str().filter(|e| !e.is_empty()).unwrap_or(NO_LINK).to_string());
        }
        SignIn::Waiting
    }

    /// What the row says about it (ExtensionRow.signIn's problems); None once its link has opened.
    pub fn words(&self) -> Option<String> {
        match self {
            SignIn::Link(_) => None,
            SignIn::Waiting => Some(WAITING.into()),
            SignIn::Failed(why) => Some(why.clone()),
        }
    }
}

/// EXT-197: a sign-in to one of an extension's forms (MB-216; Sign in yourself, EXT-156), as core's SignIn has it and
/// Swift's `ExtensionSignIn.State` reads it: its state (`code`, `waiting`, `done`…), the page or the extension's pane to
/// sign in at, and what was stored.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FormSignIn {
    pub id: String,
    /// starting, code, waiting, open, storing, done or failed
    pub state: String,
    pub url: Option<String>,
    pub prompt: Option<String>,
    pub code: Option<String>,
    pub error: Option<String>,
    /// the extension's words on a done one (only the site's cookies were kept, say)
    pub note: Option<String>,
    pub item: Option<String>,
    pub version: Option<i64>,
    /// Sign in yourself: which of the extension's panes to open, and on what, in place of `url`
    pub pane: Option<(String, serde_json::Value)>,
    /// core turned down the last thing sent (Save), in its words; the sign-in goes on
    pub problem: Option<String>,
}

impl FormSignIn {
    /// From core's `signIn`.
    pub fn of(v: &serde_json::Value) -> FormSignIn {
        let text = |k: &str| v[k].as_str().filter(|s| !s.is_empty()).map(String::from);
        let state = v["state"].as_str().unwrap_or_default().trim_start_matches("STATE_").to_lowercase();
        let pane = v["pane"]["open"].as_str().map(|o| (o.to_string(), v["pane"]["target"].clone()));
        FormSignIn {
            id: text("id").unwrap_or_default(),
            state,
            url: text("url"),
            prompt: text("prompt"),
            code: text("code"),
            error: text("error"),
            note: text("note"),
            item: v["secret"]["name"].as_str().map(String::from),
            version: v["version"].as_i64(),
            pane,
            problem: None,
        }
    }

    pub fn finished(&self) -> bool {
        self.state == "done" || self.state == "failed"
    }

    /// waiting for Save in the pane: the code "save" finishes it
    pub fn in_pane(&self) -> bool {
        self.pane.is_some() && self.state == "code"
    }

    /// The pane to open, as a layout's spec: the form's extension, on the form's machine. `here`: that machine is this
    /// Mac, so the extension may open a visible window on it instead of video (EXT-219: `window` in its target).
    pub fn pane_spec(&self, ext: &str, machine: &str, here: bool) -> Option<serde_json::Map<String, serde_json::Value>> {
        let (open, target) = self.pane.clone()?;
        let mut target = if target.is_object() { target } else { serde_json::json!({}) };
        if here {
            target["window"] = serde_json::json!(true);
        }
        let spec = serde_json::json!({"extension": ext, "open": open, "target": target, "machine": machine});
        spec.as_object().cloned()
    }
}

/// What Save sends as a sign-in's code (EXT-156 §3): the extension keeps its session as the value.
pub const SAVE: &str = "save";

/// EXT-219: a browser sign-in pane whose `opened` came without `control` is in a visible Chrome window on its machine:
/// the pane says so, in place of video and Control. An extension from before still says `control`, and stays video.
pub fn in_window(machine: &str, here: bool) -> String {
    if here { "Sign in in the Chrome window on this Mac".into() } else { format!("Sign in in the Chrome window on {machine}") }
}

/// Whether a pane is the browser extension's sign-in (`/browser add` › Sign in yourself).
pub fn browser_sign_in(ext: &str, open: &str) -> bool {
    ext == "browser" && open == "signin"
}

/// The Sign-in page as Sign in yourself takes it (Swift's `ExtensionSignIn.start`): an https link with a host, without
/// the whitespace around it.
pub fn start_page(typed: &str) -> Option<String> {
    let t = typed.trim();
    let host = t.get(..8).filter(|p| p.eq_ignore_ascii_case("https://")).map(|_| &t[8..])?;
    let host = host.split(['/', '?', '#']).next().unwrap_or_default();
    (t.len() <= 2048 && !host.is_empty() && !t.contains(char::is_whitespace)).then(|| t.to_string())
}

/// MB-1052: a sign-in's go link on this board (`<board>/oauth/go/<64 hex>`, nothing after it), as Swift's
/// `SignInWindow.isSignIn`: its hash, which OpenSignIn turns into a link with a one-time key for your browser. Another
/// board's, or one with a query or a fragment, is none.
pub fn go_hash(link: &str, board: &str) -> Option<String> {
    let head = format!("{}/oauth/go/", board.trim().trim_end_matches('/'));
    let link = link.trim();
    let rest = link.get(..head.len()).filter(|h| head.len() > 11 && h.eq_ignore_ascii_case(&head)).map(|_| &link[head.len()..])?;
    (rest.len() == 64 && rest.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))).then(|| rest.to_string())
}

/// MB-1052: where opening a sign-in in your browser got to (OpenSignIn): asking core, its link to open, or why not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Opening {
    Asking,
    Open(String),
    /// core's 404: not your own waiting sign-in (unknown, ended, or someone else's, which it never names)
    NotYours,
    Failed(String),
}

impl Opening {
    /// What to say when it didn't open.
    pub fn refused(&self) -> Option<String> {
        match self {
            Opening::NotYours => Some(NOT_YOURS.into()),
            Opening::Failed(why) => Some(format!("{OPEN_REFUSED}: {why}")),
            _ => None,
        }
    }
}

/// The fixture's go link's hash.
pub const FIXTURE_HASH: &str = "253b1730802f809c8d93cd9477b0625a22ffbe393496e00b5cae62a2429a4776";

pub const NOT_YOURS: &str = "This sign-in has ended or isn't yours. Ask for a new link.";
pub const OPEN_REFUSED: &str = "Couldn't open the sign-in";
pub const IN_BROWSER: &str = "Finish in your browser\u{2026}";
/// MB-820: a `pointman://finish-sign-in` link from outside is never followed
pub const START_HERE: &str = "Start sign-ins from Pointman";

pub const WAITING: &str = "Still waiting for the machine's sign-in link: try again in a moment.";
pub const NO_LINK: &str = "The machine didn't make a sign-in link. Is its node running?";
pub const SIGN_IN_REFUSED: &str = "Couldn't start signing in";

// ---------------------------------------------------------------- holding back an agent

/// The handles held back, as `app.panes.blocked` has them: trimmed, without "@", lowercased, once each, as core reads
/// them (pane_agents.allowed).
pub fn blocked_of(v: Option<&serde_json::Value>) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for h in v.and_then(serde_json::Value::as_array).into_iter().flatten().filter_map(serde_json::Value::as_str) {
        let h = h.trim().trim_start_matches('@').to_lowercase();
        if !h.is_empty() && !out.contains(&h) {
            out.push(h);
        }
    }
    out
}

/// The section's footer (AgentPanesSection).
pub const PANES_FOOTER: &str = "Agents you work with open, move and close panes beside their work, on the device they name, each change with Undo. They never see what's in a pane, and a shell still needs this device to sign.";

// ---------------------------------------------------------------- the fixture's

/// The fixture board's adds, removes and sign-ins, as core's answers would have them, kept for tests; `refuse`: core's
/// words for the next one, which then changes nothing; `sign_in_as`: what the next CreateSignIn answers.
#[derive(Clone, Debug, Default)]
pub struct FixtureAgents {
    pub changes: Vec<(String, Change)>,
    /// each extension's last change and where it's got to (`Board::extension_change`)
    pub changing: std::collections::HashMap<String, Changing>,
    pub sign_ins: Vec<String>,
    pub sign_in: Option<(String, Result<SignIn, String>)>,
    pub sign_in_as: Option<SignIn>,
    pub refuse: Option<String>,
    /// EXT-197: a form's sign-ins and their Saves, as acts, and where the last got to
    pub form_acts: Vec<String>,
    pub form_sign_in: Option<Result<FormSignIn, String>>,
    /// MB-1052: the last sign-in opened in your browser, by its hash; `open_as`: what the next OpenSignIn answers
    pub opening: Option<(String, Opening)>,
    pub open_as: Option<Opening>,
}

impl FixtureAgents {
    pub fn change(&mut self, id: &str, change: Change) -> Result<(), String> {
        if let Some(why) = self.refuse.take() {
            return Err(format!("{}: {why}", change_call(id, &change).2));
        }
        self.changing.insert(id.to_string(), Changing { change: change.clone(), since: crate::unix_now(), taken: true, refused: None });
        self.changes.push((id.to_string(), change));
        Ok(())
    }

    pub fn start_sign_in(&mut self, id: &str) -> Result<(), String> {
        if let Some(why) = self.refuse.take() {
            self.sign_in = Some((id.to_string(), Err(why.clone())));
            return Err(format!("{SIGN_IN_REFUSED}: {why}"));
        }
        self.sign_ins.push(id.to_string());
        let got = self.sign_in_as.clone().unwrap_or_else(|| SignIn::Link(format!("https://pointman.ai/oauth/start?extension={id}")));
        self.sign_in = Some((id.to_string(), Ok(got)));
        Ok(())
    }

    /// A form's Sign in yourself: browser's `signin` pane at once, waiting for Save; a form without `start` (gdrive's),
    /// the go link to open in your browser.
    pub fn start_form_sign_in(&mut self, ext: &str, machine: &str, form: &str, label: &str, start: Option<&str>, post: Option<&str>) -> Result<(), String> {
        if let Some(why) = self.refuse.take() {
            return Err(format!("{SIGN_IN_REFUSED}: {why}"));
        }
        self.form_acts.push(format!(
            "CreateSignIn {ext}/{form} {label} on {machine}{}{}",
            start.map(|s| format!(" at {s}")).unwrap_or_default(),
            post.map(|p| format!(" for {p}")).unwrap_or_default()
        ));
        let item = format!("{ext}.{label}");
        let made = match start {
            Some(_) => serde_json::json!({"id": "sgn_1", "state": "STATE_CODE", "secret": {"name": item}, "pane": {"open": "signin", "target": {"session": "sgn_1"}}}),
            // MB-1052: a form that signs in by itself (gdrive's): core's go link to open
            None => serde_json::json!({"id": "sgn_1", "state": "STATE_CODE", "secret": {"name": item}, "url": format!("https://pointman.ai/oauth/go/{}", FIXTURE_HASH)}),
        };
        self.form_sign_in = Some(Ok(FormSignIn::of(&made)));
        Ok(())
    }

    /// OpenSignIn: its link with a one-time key, unless `open_as` says otherwise.
    pub fn open_sign_in(&mut self, hash: &str) {
        self.form_acts.push(format!("OpenSignIn {hash}"));
        let got = self.open_as.take().unwrap_or_else(|| Opening::Open(format!("https://pointman.ai/oauth/go/{hash}?k=key1")));
        self.opening = Some((hash.to_string(), got));
    }

    /// Save: it's stored, v1.
    pub fn answer_form_sign_in(&mut self, id: &str, code: &str) -> Result<(), String> {
        self.form_acts.push(format!("AnswerSignIn {id} {code}"));
        if let Some(Ok(s)) = self.form_sign_in.as_mut() {
            s.state = "done".into();
            s.version = Some(1);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ext(v: serde_json::Value) -> Extension {
        crate::from(v)
    }

    /// The menu is Swift's: Add on every machine and on each it isn't on; Remove from every machine, and from each when
    /// it's on more than one; nothing for one in core, nor for someone who can't change the workspace's.
    /// EXT-197: core's sign-in as Swift reads it; its pane as a layout's spec on the form's machine; the Sign-in page.
    #[test]
    fn a_forms_sign_in_reads_its_state_and_pane() {
        let s = FormSignIn::of(&json!({"id": "sgn_4", "state": "STATE_CODE", "pane": {"open": "signin", "target": {"session": "s"}}}));
        assert_eq!((s.id.as_str(), s.state.as_str(), s.in_pane(), s.finished()), ("sgn_4", "code", true, false));
        assert_eq!(
            s.pane_spec("browser", "mac-m4", false).map(serde_json::Value::Object),
            Some(json!({"extension": "browser", "open": "signin", "target": {"session": "s"}, "machine": "mac-m4"}))
        );
        // EXT-219: on this Mac, the extension may open a visible window in place of video
        assert_eq!(
            s.pane_spec("browser", "mac-m4", true).map(serde_json::Value::Object),
            Some(json!({"extension": "browser", "open": "signin", "target": {"session": "s", "window": true}, "machine": "mac-m4"}))
        );
        assert_eq!(in_window("mac-m4", true), "Sign in in the Chrome window on this Mac");
        assert_eq!(in_window("studio", false), "Sign in in the Chrome window on studio");
        assert!(browser_sign_in("browser", "signin") && !browser_sign_in("screen", "signin") && !browser_sign_in("browser", "other"));
        let done = FormSignIn::of(&json!({"id": "sgn_4", "state": "STATE_DONE", "secret": {"name": "browser.x"}, "version": 2, "note": "Kept cookies only"}));
        assert_eq!((done.finished(), done.item.as_deref(), done.version, done.note.as_deref()), (true, Some("browser.x"), Some(2), Some("Kept cookies only")));
        assert_eq!(start_page(" https://spacesheep.dev/login \n").as_deref(), Some("https://spacesheep.dev/login"));
        assert_eq!(start_page("http://spacesheep.dev"), None, "https only");
        assert_eq!(start_page("https://"), None, "a host");
        assert_eq!(start_page("spacesheep.dev"), None);
    }

    #[test]
    fn an_extensions_menu_adds_where_it_isnt_and_removes_where_it_is() {
        let e = ext(json!({"id": "linear", "name": "Linear", "runsIn": "RUNS_IN_NODE",
            "nodes": [{"node": {"id": "node_3"}, "machine": {"name": "mac-m4"}}, {"node": {"id": "node_9"}, "machine": {"name": "nixos"}}]}));
        let machines = vec!["mac-m4".to_string(), "nixos".to_string(), "studio".to_string()];
        let words: Vec<String> = menu(&e, &machines, true).into_iter().map(|c| c.words).collect();
        assert_eq!(words, ["Add on Every Machine", "Add Only on studio", "Remove from Every Machine", "Remove Only from mac-m4", "Remove Only from nixos"]);
        assert!(menu(&e, &machines, false).is_empty(), "not an owner or admin");
        let core = ext(json!({"id": "github", "name": "GitHub", "runsIn": "RUNS_IN_CORE"}));
        assert!(menu(&core, &machines, true).is_empty(), "it runs in core");
        let one = ext(json!({"id": "grok", "name": "Grok", "runsIn": "RUNS_IN_NODE", "nodes": [{"node": {"id": "node_3"}, "machine": {"name": "mac-m4"}}]}));
        let words: Vec<String> = menu(&one, &machines[..1], true).into_iter().map(|c| c.words).collect();
        assert_eq!(words, ["Remove from Every Machine"], "on one, and nowhere else to add it");
        assert_eq!(remove_ask("Linear", &Some(vec!["nixos".into()])), "Remove Linear from nixos?");
        assert_eq!(remove_ask("Linear", &None), "Remove Linear from every machine?");
        assert_eq!(change_request("linear", &Some(vec!["nixos".into()])), json!({"extension": {"id": "linear"}, "nodes": [{"name": "nixos"}]}));
        assert_eq!(change_request("linear", &None), json!({"extension": {"id": "linear"}}), "unset: every node");
    }

    /// A sign-in's answer: its link, else still waiting, else the machine's failure in its words (or Swift's).
    #[test]
    fn a_sign_in_opens_its_link_or_says_why_not() {
        assert_eq!(SignIn::of(&json!({"url": "https://x/oauth"})), SignIn::Link("https://x/oauth".into()));
        assert_eq!(SignIn::of(&json!({"state": "STATE_PENDING"})).words().as_deref(), Some(WAITING));
        assert_eq!(SignIn::of(&json!({"state": "STATE_FAILED"})).words().as_deref(), Some(NO_LINK));
        assert_eq!(SignIn::of(&json!({"state": "STATE_FAILED", "error": "no browser"})).words().as_deref(), Some("no browser"));
    }

    /// MB-1052: only this board's go link, its 64 hex and nothing after, is a sign-in to open with OpenSignIn.
    #[test]
    fn a_go_link_is_this_boards_with_its_hash_alone() {
        let h = "253b1730802f809c8d93cd9477b0625a22ffbe393496e00b5cae62a2429a4776";
        let board = "https://pointman.ai/";
        assert_eq!(go_hash(&format!("https://pointman.ai/oauth/go/{h}"), board).as_deref(), Some(h));
        assert_eq!(go_hash(&format!(" HTTPS://Pointman.ai/oauth/go/{h} "), board).as_deref(), Some(h), "scheme and host in any case");
        assert_eq!(go_hash(&format!("https://other.ai/oauth/go/{h}"), board), None, "another board's");
        assert_eq!(go_hash(&format!("https://pointman.ai:8443/oauth/go/{h}"), board), None, "another port");
        assert_eq!(go_hash(&format!("https://pointman.ai/oauth/go/{h}?k=x"), board), None, "a key already");
        assert_eq!(go_hash(&format!("https://pointman.ai/oauth/go/{h}#x"), board), None);
        assert_eq!(go_hash(&format!("https://pointman.ai/oauth/go/{}", h.to_uppercase()), board), None, "lowercase hex");
        assert_eq!(go_hash(&format!("https://pointman.ai/oauth/go/{}", &h[1..]), board), None);
        assert_eq!(go_hash(&format!("/oauth/go/{h}"), ""), None, "no board, nothing");
        assert_eq!(Opening::NotYours.refused().as_deref(), Some(NOT_YOURS));
        assert_eq!(Opening::Failed("offline".into()).refused().as_deref(), Some("Couldn't open the sign-in: offline"));
        assert_eq!(Opening::Open("u".into()).refused(), None);
    }

    /// The held-back handles as core reads them: trimmed, no "@", once each.
    #[test]
    fn held_back_handles_read_as_core_reads_them() {
        assert_eq!(blocked_of(Some(&json!(["@Cairn", " scene ", "cairn"]))), ["cairn", "scene"]);
        assert!(blocked_of(Some(&json!("cairn"))).is_empty(), "a list only");
        assert!(blocked_of(None).is_empty());
    }
}
