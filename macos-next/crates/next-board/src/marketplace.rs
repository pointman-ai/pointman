//! The extensions marketplace's index (VEL-189; docs/dev/marketplace.md): its cards, an extension's page, and their
//! words, as iOS says them (ios/MessageBoard/Marketplace). Public, no sign-in: next-live asks api.pointman.ai, never
//! with core's token. Installing goes through the workspace's own calls.

use std::collections::HashMap;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::extensions::{HARNESS, list};
use crate::{Extension, ListLoad, pb};

/// Where the index is.
pub const BASE: &str = "https://api.pointman.ai";

/// One extension in a list.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Card {
    /// unique across the index
    pub id: String,
    /// the GitHub account
    pub publisher: String,
    pub name: String,
    /// owner/repo on GitHub
    pub repo: String,
    pub summary: String,
    /// its newest release's
    pub version: String,
    /// official, verified or community
    pub tier: String,
    /// process, behavior, mcp, harness, core or profile
    pub kind: String,
    /// and what it offers
    pub kinds: Vec<String>,
    pub publisher_name: String,
    pub platforms: Vec<String>,
    pub icon: String,
}

impl Card {
    /// "pointman-ai/cam": its page's address. The workspace's own ids have no slash.
    pub fn path(&self) -> String {
        format!("{}/{}", self.publisher, self.id)
    }

    /// Who publishes it: its name, else the account.
    pub fn by(&self) -> &str {
        if self.publisher_name.is_empty() { &self.publisher } else { &self.publisher_name }
    }

    /// Install asks first: nobody vouches for its publisher, or a tier this app doesn't know.
    pub fn unverified(&self) -> bool {
        !matches!(self.tier.as_str(), "official" | "verified")
    }

    pub fn tier_words(&self) -> Option<&'static str> {
        match self.tier.as_str() {
            "official" => Some("Official"),
            "verified" => Some("\u{2713} Verified"),
            _ => None,
        }
    }

    pub fn kind_word(&self) -> &'static str {
        match self.kind.as_str() {
            "mcp" => "MCP server",
            "harness" => HARNESS.0,
            "behavior" | "behaviour" => "Behaviour",
            "profile" => "Agent profile",
            "configuration" => "Configuration",
            _ => "Extension",
        }
    }

    /// Whether it's one of kind `kind` (`extensions::KINDS`), by what it is or what it offers.
    pub fn is_kind(&self, kind: &str) -> bool {
        self.kind == kind || self.kinds.iter().any(|k| k == kind)
    }

    /// "Extension · 0.3.0 · Official · Pointman"
    pub fn under_name(&self) -> String {
        let words = [Some(self.kind_word()), Some(self.version.as_str()), self.tier_words(), Some(self.by())];
        words.into_iter().flatten().filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" \u{b7} ")
    }

    /// The card as the manager's grid and pages take one: an extension the workspace hasn't got, its id its path.
    pub fn extension(&self) -> Extension {
        let kind = match self.kind.as_str() {
            "harness" => "KIND_HARNESS",
            "behavior" | "behaviour" => "KIND_BEHAVIOUR",
            "profile" => "KIND_PROFILE",
            "configuration" => "KIND_CONFIGURATION",
            // an MCP server here is one made in this workspace (mcp_writes::is_server)
            _ => "KIND_EXTENSION",
        };
        serde_json::from_value(json!({"id": self.path(), "name": self.name, "version": self.version, "summary": self.summary, "kind": kind,
            "source": {"repo": self.repo}}))
        .unwrap_or_default()
    }

    /// Filled in where the index left something out; None for one that couldn't be an address.
    fn checked(mut self) -> Option<Card> {
        if !plain(&self.id) || !plain(&self.publisher) {
            return None;
        }
        if self.name.is_empty() {
            self.name = self.id.clone();
        }
        if self.repo.is_empty() {
            self.repo = format!("{}/pointman-{}", self.publisher, self.id);
        }
        Some(self)
    }
}

/// A publisher's or an extension's id: what can stand in an address as it is.
fn plain(s: &str) -> bool {
    !s.is_empty() && s.len() <= 100 && !s.starts_with('.') && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// Whether `path` is a page's address, `publisher/id`.
pub fn is_path(path: &str) -> bool {
    path.split_once('/').is_some_and(|(p, id)| plain(p) && plain(id))
}

/// What the index sent, its nulls as if they weren't there.
fn read<T: DeserializeOwned + Default>(v: &Value) -> T {
    fn bare(v: &Value) -> Value {
        match v {
            Value::Object(m) => Value::Object(m.iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k.clone(), bare(v))).collect()),
            Value::Array(a) => Value::Array(a.iter().map(bare).collect()),
            v => v.clone(),
        }
    }
    serde_json::from_value(bare(v)).unwrap_or_default()
}

/// The cards in a list of them; one that can't be read is left out.
pub fn cards(v: &Value) -> Vec<Card> {
    v.as_array().into_iter().flatten().filter_map(|c| read::<Card>(c).checked()).collect()
}

/// What the list is asked for: words, and a kind (`extensions::KINDS`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Query {
    pub words: String,
    pub kind: Option<&'static str>,
}

/// The list as far as it's come.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    pub cards: Vec<Card>,
    /// there's another page
    pub more: bool,
    pub load: ListLoad,
}

impl Default for Answer {
    fn default() -> Answer {
        Answer { cards: vec![], more: false, load: ListLoad::Loaded }
    }
}

fn encoded(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

/// A page of the list.
pub fn list_url(base: &str, q: &Query, cursor: Option<&str>) -> String {
    let items = [("q", Some(q.words.trim())), ("kind", q.kind), ("cursor", cursor)];
    let items: Vec<String> = items.iter().filter_map(|(k, v)| v.filter(|v| !v.is_empty()).map(|v| format!("{k}={}", encoded(v)))).collect();
    let query = if items.is_empty() { String::new() } else { format!("?{}", items.join("&")) };
    format!("{base}/v1/marketplace/extensions{query}")
}

/// An extension's page.
pub fn page_url(base: &str, path: &str) -> String {
    format!("{base}/v1/marketplace/extensions/{path}")
}

/// A publisher's cards.
pub fn publisher_url(base: &str, publisher: &str) -> String {
    format!("{base}/v1/marketplace/publishers/{}", encoded(publisher))
}

/// An icon the index serves; any other address isn't asked.
pub fn is_icon(base: &str, url: &str) -> bool {
    url.strip_prefix(base).is_some_and(|p| p.starts_with("/v1/marketplace/icons/"))
}

/// Why the index couldn't give it, in its words when it sent some.
pub fn refusal(status: u16, body: &Value) -> String {
    let said = body.pointer("/error/message").or(body.get("message")).or(body.get("detail")).and_then(Value::as_str);
    match said {
        Some(w) if !w.trim().is_empty() => w.trim().to_string(),
        _ if status == 404 => "Not in the marketplace.".into(),
        _ => format!("The marketplace answered {status}."),
    }
}

pub const UNREACHABLE: &str = "The marketplace isn't reachable.";
pub const SLOW: &str = "The marketplace took too long to answer.";
pub const UNREADABLE: &str = "The marketplace sent something this app can't read.";

// ---------------------------------------------------------------- an extension's page

/// The parts of its manifest people choose by.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Manifest {
    pub commands: Vec<Named>,
    pub panes: Vec<Named>,
    /// a JSON Schema
    pub settings: Value,
    pub credentials: Vec<Named>,
    pub permissions: Permissions,
    pub harnesses: Vec<String>,
    pub links: Vec<Named>,
}

/// A command, a pane, an account or a link pill, as far as its line says it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Named {
    pub kind: String,
    pub title: String,
    pub format: String,
    #[serde(rename = "match")]
    pub matches: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Permissions {
    pub network: bool,
    pub secrets: Vec<String>,
    pub rules: Vec<String>,
    pub folders: Vec<String>,
    pub drives_apps: Vec<String>,
    pub gpu: bool,
    pub agents: bool,
    pub post: bool,
    pub read: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Detail {
    pub card: Card,
    pub manifest: Manifest,
}

impl Detail {
    /// None: not an extension's page.
    pub fn of(v: &Value) -> Option<Detail> {
        Some(Detail { card: read::<Card>(v).checked()?, manifest: read(v.get("manifest")?) })
    }
}

/// A line of what it can do; `strong`: one to look at twice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Can {
    pub title: String,
    pub detail: String,
    pub strong: bool,
}

/// What it can do, before it's installed (iOS's TrustCard).
pub fn can(d: &Detail) -> Vec<Can> {
    let (c, m, p) = (&d.card, &d.manifest, &d.manifest.permissions);
    let mut out: Vec<Can> = vec![];
    let mut say = |title: String, detail: String, strong: bool| out.push(Can { title, detail, strong });
    match c.tier.as_str() {
        "official" => say("Made by Pointman".into(), String::new(), false),
        "verified" => say(format!("Verified publisher: we've checked who {} is and reviewed their extensions", c.by()), String::new(), false),
        _ => say("Unverified publisher: nobody has checked who publishes this".into(), String::new(), true),
    }
    let runs = match c.kind.as_str() {
        "process" => "Runs on your machines' nodes".to_string(),
        "behavior" | "behaviour" => "Guidance for agents: no program runs".into(),
        "configuration" => "Settings for your apps: no program runs".into(),
        "mcp" => "An MCP server for agents".into(),
        "harness" => format!("A {} agents run on", HARNESS.0.to_lowercase()),
        "core" => "Runs in core, so it works with every machine off".into(),
        "profile" => "An agent profile".into(),
        _ => "An extension".into(),
    };
    say(runs, platforms(&c.platforms), false);
    if *p == Permissions::default() {
        say("Asks for nothing past its own folder".into(), String::new(), false);
    }
    let flags = [
        (p.agents, "Reads this machine's agents and their sessions"),
        (p.post, "Posts in channels as this machine"),
        (p.read, "Reads the board's posts, as its own account sees them"),
        (p.network, "Uses the network"),
        (p.gpu, "Uses the GPU"),
    ];
    for (_, words) in flags.iter().filter(|(on, _)| *on) {
        say(words.to_string(), String::new(), false);
    }
    for s in &p.secrets {
        say(if s.ends_with(".*") { format!("Every vault secret whose name starts {}", &s[..s.len() - 1]) } else { format!("The vault secret {s}") }, String::new(), false);
    }
    if !p.rules.is_empty() {
        say("Every run on its machine may".into(), p.rules.join(", "), true);
    }
    if !p.folders.is_empty() {
        say(format!("Reads and writes {}", list(&p.folders)), String::new(), false);
    }
    if !p.drives_apps.is_empty() {
        say(format!("Controls {}", list(&p.drives_apps)), String::new(), false);
    }
    let titles = |l: &[Named]| l.iter().map(|x| x.title.clone()).filter(|t| !t.is_empty()).collect::<Vec<_>>();
    let panes = m.panes.iter().map(|x| if x.format.is_empty() { x.title.clone() } else { format!("{} ({})", x.title, format_word(&x.format)) }).collect();
    let pills = m.links.iter().map(|l| format!("{}: {}", l.kind, l.matches.replace("https://", ""))).collect();
    let harnesses = m.harnesses.iter().map(|c| harness_name(c).to_string()).collect();
    let rest: [(&str, Vec<String>); 6] = [
        ("Commands", titles(&m.commands)),
        ("Panes", panes),
        ("Settings, per machine", setting_titles(&m.settings)),
        ("Accounts it asks for", titles(&m.credentials)),
        ("For", harnesses),
        ("Link pills", pills),
    ];
    for (title, what) in rest.into_iter().filter(|(_, w)| !w.is_empty()) {
        say(title.into(), what.join(" \u{b7} "), false);
    }
    out
}

/// "macOS (Apple silicon, Intel) · Linux (x86-64)"
fn platforms(of: &[String]) -> String {
    if of.is_empty() {
        return "Any machine".into();
    }
    let mut out = vec![];
    for (os, name) in [("macos-", "macOS"), ("linux-", "Linux"), ("windows-", "Windows")] {
        let chips: Vec<&str> = of
            .iter()
            .filter_map(|p| p.strip_prefix(os))
            .map(|a| match a {
                "arm64" if os == "macos-" => "Apple silicon",
                "arm64" => "Arm",
                "x86_64" if os == "macos-" => "Intel",
                "x86_64" => "x86-64",
                a => a,
            })
            .collect();
        if !chips.is_empty() {
            out.push(format!("{name} ({})", chips.join(", ")));
        }
    }
    if out.is_empty() { of.join(", ") } else { out.join(" \u{b7} ") }
}

fn format_word(f: &str) -> &str {
    match f {
        "board" => "a board",
        "page" => "a page",
        f => f,
    }
}

fn harness_name(id: &str) -> &str {
    match id {
        "claude" => "Claude Code",
        "codex" => "Codex CLI",
        "gemini" => "Gemini CLI",
        id => id,
    }
}

/// Its settings' names, by key: each one's title, else its key as words.
fn setting_titles(schema: &Value) -> Vec<String> {
    let mut of: Vec<(&String, &Value)> = schema.get("properties").and_then(Value::as_object).into_iter().flatten().collect();
    of.sort_by_key(|(k, _)| k.as_str());
    of.into_iter()
        .map(|(key, v)| match v.get("title").and_then(Value::as_str) {
            Some(t) => t.to_string(),
            None => {
                let words = key.replace(['_', '-'], " ");
                let mut c = words.chars();
                c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
            }
        })
        .collect()
}

// ---------------------------------------------------------------- in this workspace

/// The workspace's own record of a card's extension, if it has one: never an MCP server made here that shares its id.
pub fn record<'a>(card: &Card, all: &'a [Extension]) -> Option<&'a Extension> {
    use pb::extension::Kind::*;
    all.iter().find(|e| {
        e.id == card.id
            && match e.kind.as_known() {
                Some(KIND_MCP) => false,
                Some(KIND_HARNESS) => card.kind == "harness",
                _ => true,
            }
    })
}

/// On an unverified one's page, under Install.
pub const UNVERIFIED_NOTE: &str = "Unverified publisher: Pointman hasn't checked it";
/// What Install's line says when core wants the warning confirmed and the index didn't (its tier changed since).
pub const UNVERIFIED: &str = "Pointman hasn't verified its publisher. Install again to read the warning.";
pub const INSTALL_YES: &str = "Install Anyway";
pub const INSTALL_REFUSED: &str = "Couldn't install it";

/// The warning confirmed before it installs. It names the GitHub account, never the name its publisher gave themselves.
pub fn warning(c: &Card) -> String {
    format!(
        "{0} on GitHub isn't a publisher Pointman has verified, and nobody here has checked {1}. Installed, it runs on the machines you picked with what its page lists. Install it only if you trust {0}.",
        c.publisher, c.name
    )
}

/// CreateExtension's request: the repo into the workspace's catalogue.
pub fn add_request(c: &Card, allow_unverified: bool) -> Value {
    json!({"repo": c.repo, "allowUnverified": allow_unverified})
}

/// The fixture's marketplace: its cards (in the words' and the kind's order), pages, and what was installed from it.
#[derive(Clone, Debug, Default)]
pub struct FixtureMarket {
    pub cards: Vec<Card>,
    pub details: HashMap<String, Detail>,
    /// None: loaded
    pub load: Option<ListLoad>,
    pub more: bool,
    /// the pages asked for past the first, and the Retries
    pub asked_more: usize,
    pub retried: usize,
    /// by path: the machines, and whether the warning was confirmed
    pub added: Vec<(String, Option<Vec<String>>, bool)>,
}

impl FixtureMarket {
    pub fn answer(&self, q: &Query) -> Answer {
        let words = q.words.trim().to_lowercase();
        let takes = |c: &&Card| q.kind.is_none_or(|k| c.is_kind(k)) && format!("{} {}", c.name, c.summary).to_lowercase().contains(&words);
        Answer { cards: self.cards.iter().filter(takes).cloned().collect(), more: self.more, load: self.load.clone().unwrap_or(ListLoad::Loaded) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(v: Value) -> Card {
        cards(&json!([v])).remove(0)
    }

    #[test]
    fn a_card_is_read_with_what_the_index_left_out() {
        let c = card(json!({"id": "deck", "publisher": "acme", "icon": null, "publisher_name": null, "stars": 3, "kinds": ["pane"]}));
        assert_eq!((c.name.as_str(), c.repo.as_str(), c.by(), c.path().as_str()), ("deck", "acme/pointman-deck", "acme", "acme/deck"));
        assert!(c.unverified() && c.is_kind("pane") && c.icon.is_empty());
        assert!(cards(&json!([{"id": "../x", "publisher": "acme"}, {"publisher": "acme"}, 3])).is_empty(), "nothing that isn't an address");
        assert!(is_path("acme/deck") && !is_path("deck") && !is_path("acme/../x") && !is_path("/deck"));
        let e = c.extension();
        assert_eq!((e.id.as_str(), crate::extensions::installed(&e)), ("acme/deck", false));
    }

    #[test]
    fn the_addresses_asked() {
        let q = Query { words: " a+b c ".into(), kind: Some("pane") };
        assert_eq!(list_url("https://x", &q, Some("n=1")), "https://x/v1/marketplace/extensions?q=a%2Bb%20c&kind=pane&cursor=n%3D1");
        assert_eq!(list_url("https://x", &Query::default(), None), "https://x/v1/marketplace/extensions");
        assert_eq!(page_url("https://x", "acme/deck"), "https://x/v1/marketplace/extensions/acme/deck");
        assert!(is_icon("https://x", "https://x/v1/marketplace/icons/acme/deck.png"));
        assert!(!is_icon("https://x", "https://y/v1/marketplace/icons/a.png") && !is_icon("https://x", "https://x.evil/v1/marketplace/icons/a.png"));
        assert_eq!(refusal(404, &json!({"error": {"message": "no such thing"}})), "no such thing");
        assert_eq!(refusal(503, &Value::Null), "The marketplace answered 503.");
    }

    #[test]
    fn what_it_can_do_is_said_before_its_installed() {
        let d = Detail::of(&json!({"id": "deck", "publisher": "acme", "kind": "process", "tier": "community", "platforms": ["macos-arm64", "linux-x86_64"],
            "manifest": {"commands": [{"kind": "deck.show", "title": "Show it"}], "panes": [{"id": "d", "title": "Deck", "format": "board"}],
                "settings": {"properties": {"check_minutes": {}, "audio": {"title": "Sound"}}}, "harnesses": ["claude"],
                "permissions": {"network": true, "secrets": ["deck.*", "deck.key"], "rules": ["Bash(ls:*)"], "folders": ["~/a", "~/b"]}}}))
        .unwrap();
        let said: Vec<String> = can(&d).into_iter().map(|c| format!("{}{}|{}", if c.strong { "!" } else { "" }, c.title, c.detail)).collect();
        assert_eq!(
            said,
            [
                "!Unverified publisher: nobody has checked who publishes this|",
                "Runs on your machines' nodes|macOS (Apple silicon) · Linux (x86-64)",
                "Uses the network|",
                "Every vault secret whose name starts deck.|",
                "The vault secret deck.key|",
                "!Every run on its machine may|Bash(ls:*)",
                "Reads and writes ~/a and ~/b|",
                "Commands|Show it",
                "Panes|Deck (a board)",
                "Settings, per machine|Sound · Check minutes",
                "For|Claude Code",
            ]
        );
        assert!(can(&Detail::default()).iter().any(|c| c.title == "Asks for nothing past its own folder"));
    }

    #[test]
    fn a_server_made_here_isnt_a_cards() {
        let c = card(json!({"id": "deck", "publisher": "acme"}));
        let e = |kind: &str| -> Vec<Extension> { vec![serde_json::from_value(json!({"id": "deck", "kind": kind})).unwrap()] };
        assert!(record(&c, &e("KIND_MCP")).is_none() && record(&c, &e("KIND_HARNESS")).is_none());
        assert!(record(&c, &e("KIND_EXTENSION")).is_some() && record(&c, &e("KIND_PROFILE")).is_some());
        assert!(record(&c, &e("KIND_CONFIGURATION")).is_some());
    }

    #[test]
    fn a_configuration_card_says_no_program_runs() {
        let c = card(json!({"id": "ambient", "publisher": "pointman-ai", "kind": "configuration", "tier": "official"}));
        assert_eq!(c.kind_word(), "Configuration");
        assert_eq!(c.extension().kind.as_known(), Some(pb::extension::Kind::KIND_CONFIGURATION));
        let d = Detail { card: c, ..Default::default() };
        assert_eq!(can(&d)[1].title, "Settings for your apps: no program runs");
    }
}
