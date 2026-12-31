//! Settings' pages and the settings on them, each with words to find it by: the names, order and words of the Mac
//! app's (ios/MessageBoard/Settings/SettingsPages.swift), less what Pointman Next doesn't have yet.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Page {
    Account,
    General,
    Appearance,
    Keys,
    Terminals,
    Agents,
    Machines,
    Security,
    Advanced,
    /// EXT-190: an installed extension's own page, after Advanced: the `n`th of `Data::ext_pages` (ext_pages.rs), its id,
    /// title and rows from there
    Extension(u8),
}

use Page::*;

impl Page {
    /// The sidebar's groups after the account card: what you change, what runs, the rest.
    pub const GROUPS: [&'static [Page]; 3] =
        [&[General, Appearance, Keys], &[Terminals, Agents, Machines, Security], &[Advanced]];

    /// Every page in the sidebar's order, the account's first.
    pub const ALL: [Page; 9] = [Account, General, Appearance, Keys, Terminals, Agents, Machines, Security, Advanced];

    /// its id in links and the a11y tree: `pointman://settings/<id>`
    pub fn id(self) -> &'static str {
        match self {
            Account => "account",
            General => "general",
            Appearance => "appearance",
            Keys => "keys",
            Terminals => "terminals",
            Agents => "agents",
            Machines => "machines",
            Security => "security",
            Advanced => "advanced",
            // its own is `ext.<extension>` (ExtPage::id)
            Extension(_) => "extension",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Account => "Account & devices",
            General => "General",
            Appearance => "Appearance",
            Keys => "Keys",
            Terminals => "Terminals",
            Agents => "Agents & Extensions",
            Machines => "Machines",
            Security => "Privacy & Security",
            Advanced => "Advanced",
            // its own is its page's (ExtPage::title)
            Extension(_) => "Extension",
        }
    }

    /// its SF Symbol in the sidebar and the search's results (SettingsPages.swift:31-43)
    pub fn symbol(self) -> &'static str {
        match self {
            Account => "person.crop.circle",
            General => "gearshape",
            Appearance => "circle.lefthalf.filled",
            Keys => "keyboard",
            Terminals => "apple.terminal",
            Agents => "puzzlepiece.extension",
            Machines => "desktopcomputer",
            Security => "lock",
            Advanced => "slider.horizontal.3",
            Extension(_) => "puzzlepiece",
        }
    }

    /// The page for a link's path (`…/settings/<page>`): its id, or a word the Mac's links use.
    pub fn from_path(path: &str) -> Option<Page> {
        let p = path.to_lowercase();
        if let Some(page) = Page::ALL.iter().find(|x| x.id() == p) {
            return Some(*page);
        }
        Some(match p.as_str() {
            "devices" | "profile" | "pair" => Account,
            "keep-awake" | "awake" | "nodes" => Machines,
            "privacy" | "vault" => Security,
            "extensions" => Agents,
            "notifications" | "zoom" | "vim" | "compose" => General,
            "themes" | "theme" => Appearance,
            _ => return None,
        })
    }

    /// The page `by` along in the sidebar, round at the ends (⌃Tab, ⌃⇧Tab).
    pub fn step(self, by: i32) -> Page {
        self.step_in(by, 0)
    }

    /// The same with `extensions` extensions' pages after the built-in ones (EXT-190).
    pub fn step_in(self, by: i32, extensions: usize) -> Page {
        let all = Page::with(extensions);
        let n = all.len() as i32;
        let i = all.iter().position(|p| *p == self).unwrap_or(0) as i32;
        all[(i + by).rem_euclid(n) as usize]
    }

    /// Every page in the sidebar's order with `extensions` extensions' pages after the built-in ones.
    pub fn with(extensions: usize) -> Vec<Page> {
        Page::ALL.iter().copied().chain((0..extensions.min(u8::MAX as usize)).map(|i| Extension(i as u8))).collect()
    }
}

/// One setting, or one list of them: its row's id on its page, and the words that find it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Item {
    /// `<page>.<name>`: the row a search lands on
    pub id: &'static str,
    pub title: &'static str,
    pub page: Page,
    /// more words: what it's also called, its key in a settings file
    pub words: &'static str,
}

const fn item(id: &'static str, title: &'static str, page: Page, words: &'static str) -> Item {
    Item { id, title, page, words }
}

/// Every item, page by page, in the order its page shows them.
pub const ITEMS: &[Item] = &[
    item("account.profile", "Profile", Account, "photo avatar picture name handle role"),
    item("account.board", "Board", Account, "server address url signed in live polling"),
    item("account.this-device", "This device", Account, "fingerprint key secure enclave"),
    item("account.devices", "Devices", Account, "let in remove trust iphone ipad mac waiting"),
    item("account.sign-ins", "Apps signed in as you", Account, "sign-ins tokens cli pointman sign out lost phone"),
    item("general.links", "Open web links in", General, "browser pane safari app.links.open"),
    item("general.today", "Today's sections", General, "today rings needs you todos done order edit app.today.sections"),
    item("general.notifications", "Notifications", General, "banners alerts mentions dms decisions level badge notify"),
    item("general.share-panes", "Share panes with my other devices", General, "panes same sync devices layout"),
    item("general.zoom", "Zoom", General, "size bigger smaller actual size text scale"),
    item("appearance.theme", "Theme", Appearance, "look automatic dark light colours colors night day dusk aurora"),
    // the Mac's Scene and Panes (SettingsPages.swift): Background and Motion wait for Next to draw scenes
    item("appearance.vignette", "Vignette", Appearance, "edges dark glasses vr ar app.vignette"),
    item("appearance.pane-bar", "Pane bar", Appearance, "panes title buttons hover hidden app.panes.bar"),
    item("appearance.pane-opacity", "Pane opacity", Appearance, "transparent see-through glass app.panes.opacity"),
    item("appearance.pane-blur", "Pane blur", Appearance, "blur frosted movie ambient backdrop app.panes.blur"),
    // the Mac's Keys › Reply box (SettingsPages.swift `vim`)
    item("keys.vim", "Vim keys in the reply box", Keys, "vim reply box compose normal insert visual mode modal editing compose.vim"),
    item("keys.hints", "Keyboard hints", Keys, "bar bottom shortcuts keys help app.keyboard_hints"),
    item("keys.actions", "Keyboard shortcuts", Keys, "keys bindings shortcuts rebind hotkeys record app.keys"),
    item("terminals.list", "Your terminals", Terminals, "terminals open shells sessions machines devices away approve here"),
    // the Mac's four (SettingsPages.swift), with its titles and words
    item("terminals.app", "Open terminals in", Terminals, "ghostty iterm wezterm kitty terminal app attach"),
    item("terminals.on-exit", "When a terminal ends", Terminals, "exit close retry app.panes.terminal.on_exit"),
    item("terminals.theme", "Terminal theme", Terminals, "colours colors terminal app.panes.terminal.theme"),
    item("terminals.opacity", "Terminal opacity", Terminals, "transparent see-through app.panes.terminal.opacity"),
    item("agents.extensions", "Extensions", Agents, "integrations plugins mcp servers tools connectors github linear harnesses sign in nodes"),
    item("agents.mcp-add", "Add MCP Server", Agents, "mcp server new url command stdio http connect"),
    item("agents.profiles", "Agent profiles", Agents, "profile spawn agents packaged marketplace"),
    item("machines.list", "Keep awake", Machines, "machines nodes awake sleep online version disk sessions node.toml caffeinate"),
    item("security.machines", "Machine keys", Security, "machines approve fingerprint nodes keys secrets"),
    item("security.vault", "Vault", Security, "secrets passwords tokens api keys revoke"),
    item("security.traces", "Traces kept for", Security, "workspace agents runs records words logs retention delete days year forever privacy trace_days"),
    item("advanced.connection", "Connection", Advanced, "server version live updates polling core"),
    item("advanced.test-board", "Test board", Advanced, "test board staging token keychain test_board url"),
    item("advanced.storage", "Storage", Advanced, "cache clear images offline downloaded space disk size folder"),
    item("advanced.files", "Settings file", Advanced, "settings.toml config file path keys theme zoom"),
    item("advanced.about", "About Pointman", Advanced, "version build gpui"),
];

/// A search's find: a built-in item, or a setting on an extension's page (EXT-190), with its page's title.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub id: String,
    pub title: String,
    pub page: Page,
    pub page_title: String,
    pub words: String,
}

impl From<&Item> for Hit {
    fn from(i: &Item) -> Hit {
        Hit { id: i.id.into(), title: i.title.into(), page: i.page, page_title: i.page.title().into(), words: i.words.into() }
    }
}

fn words(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && c != '.' && c != '_')
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// The items that match `query`: each of its words starts a word of the item's title, its page's or its words (or
/// sits inside a dotted one, as `keys` in `app.keys`). Those whose title matches come first.
pub fn search(query: &str) -> Vec<&'static Item> {
    let found = search_with(query, &[]);
    found.iter().filter_map(|h| ITEMS.iter().find(|i| i.id == h.id)).collect()
}

/// The same among the built-in items and `more` (the extensions' pages' settings, after them).
pub fn search_with(query: &str, more: &[Hit]) -> Vec<Hit> {
    let asked = words(query);
    if asked.is_empty() {
        return vec![];
    }
    let matches = |have: &[String]| asked.iter().all(|a| have.iter().any(|h| h.starts_with(a) || (h.contains('.') && h.contains(a))));
    let all: Vec<Hit> = ITEMS.iter().map(Hit::from).chain(more.iter().cloned()).collect();
    let (by_title, rest): (Vec<Hit>, Vec<Hit>) = all
        .into_iter()
        .filter(|i| matches(&words(&format!("{} {} {}", i.title, i.page_title, i.words))))
        .partition(|i| matches(&words(&i.title)));
    by_title.into_iter().chain(rest).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_is_in_one_group_and_in_order() {
        let grouped: Vec<Page> = Page::GROUPS.iter().flat_map(|g| g.iter().copied()).collect();
        assert_eq!([&[Account][..], &grouped].concat(), Page::ALL.to_vec());
        for p in Page::ALL {
            assert_eq!(Page::from_path(p.id()), Some(p));
        }
        assert_eq!(Page::from_path("devices"), Some(Account));
        assert_eq!(Page::from_path("nope"), None);
    }

    #[test]
    fn pages_step_round() {
        assert_eq!(Account.step(1), General);
        assert_eq!(Account.step(-1), Advanced);
        assert_eq!(Advanced.step(1), Account);
    }

    #[test]
    fn every_item_is_on_its_page() {
        for i in ITEMS {
            assert!(i.id.starts_with(&format!("{}.", i.page.id())), "{}", i.id);
        }
    }

    #[test]
    fn search_finds_by_title_first_then_words() {
        let ids = |q: &str| search(q).iter().map(|i| i.id).collect::<Vec<_>>();
        assert_eq!(ids("theme")[0], "appearance.theme");
        assert_eq!(ids("zoo"), vec!["general.zoom", "advanced.files"], "the file's words say zoom");
        assert!(ids("dark").contains(&"appearance.theme"));
        assert!(ids("keys").contains(&"keys.actions"), "a dotted word: app.keys");
        assert!(ids("awake").contains(&"machines.list"));
        assert_eq!(ids("machine keys")[0], "security.machines");
        assert_eq!(ids("vault"), vec!["security.vault"]);
        assert!(ids("secrets").contains(&"security.vault"));
        assert_eq!(ids("retention"), vec!["security.traces"]);
        assert_eq!(ids("trace_days"), vec!["security.traces"]);
        assert_eq!(ids("cache"), vec!["advanced.storage"]);
        assert_eq!(ids("test board"), vec!["advanced.test-board"]);
        assert_eq!(ids("test_board"), vec!["advanced.test-board"], "its table in the settings file");
        assert_eq!(ids("browser"), vec!["general.links"]);
        assert_eq!(ids("your terminals")[0], "terminals.list");
        // the terminal settings, as the Mac's search finds them
        assert_eq!(ids("iterm"), vec!["terminals.app"]);
        assert_eq!(ids("retry"), vec!["terminals.on-exit"]);
        assert_eq!(ids("terminal theme")[0], "terminals.theme");
        assert_eq!(ids("app.panes.terminal.theme"), vec!["terminals.theme"]);
        // the panes' opacity and the terminals', the Mac's order (neither title has the words)
        assert_eq!(ids("see-through"), vec!["appearance.pane-opacity", "terminals.opacity"]);
        assert_eq!(ids("terminal opacity")[0], "terminals.opacity");
        assert!(ids("").is_empty());
        assert!(ids("zzzz").is_empty());
    }
}
