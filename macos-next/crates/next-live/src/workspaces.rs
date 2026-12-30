//! The workspaces this Mac keeps (MB-1226), in the settings file: `[board] url` is the open one, as it always was, and
//! `[[workspaces]]` lists every one with its `url`, its `name` once its core has said it, whether it's on your Wi-Fi
//! (`local`) and its own `writes`. A file with only `[board] url` is one workspace, and isn't changed until another is
//! added.
//!
//! **Nothing mixes.** A workspace is its host: its token and pin are kept under it (sign_in.rs). What the app keeps in
//! files stays where it was for the workspace this Mac had first (`[board] first`, written once, with the list), and is
//! in a folder of its own for every other ([`Workspaces::folder`]; next-theme's `Yours::of_board`). The app opens one a
//! launch: the lock on writes, the folders and much else are the process's, so another opens by opening the app again.
//!
//! Here is only what the file says and how it changes: text in, text out.

use pointman_client::pair;
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, TableLike, value};

use crate::test_board::host;

/// The most the switcher lists: a row menu's items, less Add and Remove.
pub const MOST: usize = 7;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Workspace {
    pub url: String,
    /// its name, as its core last gave it
    pub name: Option<String>,
    /// on your Wi-Fi (or this Mac), not hosted
    pub local: bool,
    /// its `[board] writes` while it's the open one
    pub writes: Option<String>,
}

impl Workspace {
    fn at(url: &str, writes: Option<String>) -> Workspace {
        Workspace { url: url.trim().to_string(), name: None, local: pair::nearby(url), writes }
    }

    pub fn host(&self) -> String {
        host(&self.url).unwrap_or_else(|| self.url.clone())
    }

    /// Its name, else its host.
    pub fn title(&self) -> String {
        self.name.clone().unwrap_or_else(|| self.host())
    }
}

/// Whether two addresses are one workspace's: the same host, as its token is kept.
pub fn same(a: &str, b: &str) -> bool {
    host(a).is_some_and(|h| host(b) == Some(h))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Workspaces {
    pub list: Vec<Workspace>,
    /// the open one, in `list`; None: no `[board] url`
    pub current: Option<usize>,
    /// the host whose files are in the app's own folder; None: only one was ever kept, and they're its
    first: Option<String>,
}

impl Workspaces {
    /// What the settings file's `text` says; nothing when it isn't TOML.
    pub fn read(text: &str) -> Workspaces {
        text.parse().map(|doc| Workspaces::of(&doc)).unwrap_or_default()
    }

    fn of(doc: &DocumentMut) -> Workspaces {
        let words = |t: &dyn TableLike, k: &str| t.get(k).and_then(Item::as_str).map(str::trim).filter(|s| !s.is_empty()).map(String::from);
        let board = |k: &str| doc.get("board").and_then(Item::as_table_like).and_then(|b| words(b, k));
        let mut w = Workspaces { first: board("first"), ..Default::default() };
        for t in doc.get("workspaces").and_then(Item::as_array_of_tables).into_iter().flatten() {
            let Some(url) = words(t, "url").filter(|u| host(u).is_some()) else { continue };
            if w.find(&url).is_none() {
                let mut one = Workspace::at(&url, words(t, "writes"));
                one.name = words(t, "name");
                one.local = t.get("local").and_then(Item::as_bool).unwrap_or(one.local);
                w.list.push(one);
            }
        }
        if let Some(url) = board("url").filter(|u| host(u).is_some()) {
            let at = w.find(&url).unwrap_or_else(|| {
                w.list.insert(0, Workspace::at(&url, None));
                0
            });
            // `[board]` has the open one's address and writes, whatever its entry says
            (w.list[at].url, w.list[at].writes, w.current) = (url, board("writes"), Some(at));
        }
        w
    }

    pub fn find(&self, url: &str) -> Option<usize> {
        self.list.iter().position(|w| same(&w.url, url))
    }

    pub fn current(&self) -> Option<&Workspace> {
        self.list.get(self.current?)
    }

    /// The open one's folder's name, under `boards`; None: its files are in the app's own places.
    pub fn folder(&self) -> Option<String> {
        let h = self.current()?.host();
        (self.first.as_ref()? != &h).then(|| h.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' }).collect())
    }

    /// Each one's words in the switcher, in the list's order: its title, with its host when another has the same.
    pub fn titles(&self) -> Vec<String> {
        let titles: Vec<String> = self.list.iter().map(Workspace::title).collect();
        let twice = |t: &String| titles.iter().filter(|o| *o == t).count() > 1;
        self.list.iter().zip(&titles).map(|(w, t)| if twice(t) && w.name.is_some() { format!("{t} ({})", w.host()) } else { t.clone() }).collect()
    }

    /// `doc` with this list, and its open one in `[board]`.
    fn write(&mut self, doc: &mut DocumentMut) -> Result<(), String> {
        let current = self.current().cloned();
        if let Some(c) = current {
            let b = doc.entry("board").or_insert_with(toml_edit::table).as_table_like_mut().ok_or("board in the settings file isn't a table")?;
            b.insert("url", value(&c.url));
            match &c.writes {
                Some(w) => _ = b.insert("writes", value(w)),
                None => _ = b.remove("writes"),
            }
            if let Some(f) = &self.first {
                b.insert("first", value(f));
            }
        }
        let mut list = ArrayOfTables::new();
        for w in &self.list {
            let mut t = Table::new();
            t.insert("url", value(&w.url));
            if let Some(n) = &w.name {
                t.insert("name", value(n));
            }
            t.insert("local", value(w.local));
            if let Some(w) = &w.writes {
                t.insert("writes", value(w));
            }
            list.push(t);
        }
        doc.insert("workspaces", Item::ArrayOfTables(list));
        Ok(())
    }
}

/// `text` with its workspaces changed by `change`, everything else as it was. A file that isn't TOML is left alone: the
/// error says so.
fn edit(text: &str, change: impl FnOnce(&mut Workspaces) -> Result<(), String>) -> Result<String, String> {
    let mut doc: DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| format!("the settings file isn't TOML: {}", e.message()))?;
    let mut w = Workspaces::of(&doc);
    // the one there is before any other is added: its files are in the app's own places from now on
    if w.first.is_none() {
        w.first = w.current().map(Workspace::host);
    }
    change(&mut w)?;
    w.write(&mut doc)?;
    Ok(doc.to_string())
}

/// `text` with the workspace at `url` in its list, not opened (unless none is). One it has already keeps its place, its
/// name and its writes, at this address from now on. A new one may write everything only where the open one may: a
/// thread's id is that board's alone. The first (MB-1230) may write everything, unless `[board] writes` says less.
pub fn added(text: &str, url: &str) -> Result<String, String> {
    let h = crate::sign_in::address(url)?;
    let said = text.parse::<DocumentMut>().ok().and_then(|d| Some(d.get("board")?.as_table_like()?.get("writes")?.as_str()?.to_string()));
    edit(text, |w| {
        let at = match w.find(url) {
            Some(at) => {
                w.list[at].url = url.trim().to_string();
                at
            }
            None => {
                let writes = match w.current() {
                    Some(c) => c.writes.clone().filter(|w| w == "all"),
                    None => said.or(Some("all".into())),
                };
                w.list.push(Workspace::at(url, writes));
                w.list.len() - 1
            }
        };
        w.current.get_or_insert(at);
        w.first.get_or_insert(h);
        Ok(())
    })
}

/// `text` with the workspace at `url`, one of its list, the open one.
pub fn opened(text: &str, url: &str) -> Result<String, String> {
    edit(text, |w| {
        w.current = Some(w.find(url).ok_or("That workspace isn't in the list any more")?);
        Ok(())
    })
}

/// `text` without the workspace at `url`; the open one removed, the first of the others is open. The only one stays.
pub fn removed(text: &str, url: &str) -> Result<String, String> {
    edit(text, |w| {
        let at = w.find(url).ok_or("That workspace isn't in the list any more")?;
        if w.list.len() == 1 {
            return Err("That's the only workspace".into());
        }
        w.list.remove(at);
        w.current = w.current.map(|c| if c == at { 0 } else { c - usize::from(c > at) });
        Ok(())
    })
}

/// `text` with the name of the workspace at `url` as its core has it. None: nothing to write (no list yet, or it has it).
pub fn named(text: &str, url: &str, name: &str) -> Option<String> {
    let w = Workspaces::read(text);
    let listed = text.parse::<DocumentMut>().ok()?.contains_key("workspaces");
    if !listed || w.list.get(w.find(url)?)?.name.as_deref() == Some(name) {
        return None;
    }
    edit(text, |w| {
        if let Some(at) = w.find(url) {
            w.list[at].name = Some(name.to_string());
        }
        Ok(())
    })
    .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: &str = "# mine\ntheme = \"day\"\n\n[board]\nurl = \"https://delta.pointman.network\"\nwrites = \"ch_42\"\n\n[window]\nwidth = 900\nheight = 700\n";
    const DELTA: &str = "https://delta.pointman.network";
    const LAN: &str = "https://192.168.1.20:8443";

    /// Added, then opened, as the app does.
    fn both(text: &str, url: &str) -> String {
        opened(&added(text, url).unwrap(), url).unwrap()
    }

    fn urls(w: &Workspaces) -> Vec<&str> {
        w.list.iter().map(|w| w.url.as_str()).collect()
    }

    #[test]
    fn a_file_with_one_board_is_one_workspace_with_its_files_where_they_were() {
        let w = Workspaces::read(ONE);
        assert_eq!((urls(&w), w.current, w.folder()), (vec![DELTA], Some(0), None));
        assert_eq!((w.titles(), w.list[0].local), (vec!["delta.pointman.network".to_string()], false));
        assert_eq!(named(ONE, DELTA, "Delta"), None, "not written to until another is added");
        for none in ["", "theme = \"day\"", "[board]\nwrites = \"all\"", "not toml ["] {
            assert_eq!(Workspaces::read(none), Workspaces::default(), "{none}");
        }
    }

    #[test]
    fn a_second_is_kept_and_listed_and_each_opens_with_its_own_folder_and_writes() {
        let two = both(ONE, LAN);
        assert!(two.starts_with("# mine\ntheme = \"day\"\n") && two.contains("[window]\nwidth = 900"), "{two}");
        let w = Workspaces::read(&two);
        assert_eq!((urls(&w), w.current), (vec![DELTA, LAN], Some(1)));
        assert_eq!(w.list.iter().map(|w| w.local).collect::<Vec<_>>(), [false, true]);
        assert_eq!(w.folder().as_deref(), Some("192.168.1.20"));
        assert_eq!(w.current().unwrap().writes, None, "a thread's id is the other board's");

        let back = opened(&two, DELTA).unwrap();
        let w = Workspaces::read(&back);
        assert_eq!((w.current, w.folder()), (Some(0), None), "the first's files stay where they were");
        assert_eq!(w.current().unwrap().writes.as_deref(), Some("ch_42"), "its own writes again");
        assert!(opened(&back, "https://other.test").is_err());
    }

    #[test]
    fn one_added_writes_everything_only_where_the_open_one_does() {
        let all = ONE.replace("ch_42", "all");
        assert_eq!(Workspaces::read(&both(&all, LAN)).current().unwrap().writes.as_deref(), Some("all"));
        let read_only = ONE.replace("writes = \"ch_42\"\n", "");
        assert_eq!(Workspaces::read(&both(&read_only, LAN)).current().unwrap().writes, None);
    }

    #[test]
    fn the_first_one_added_opens_and_writes_everything_unless_the_file_says_less() {
        let w = Workspaces::read(&added("theme = \"day\"\n", LAN).unwrap());
        assert_eq!((urls(&w), w.current, w.folder()), (vec![LAN], Some(0), None));
        assert_eq!(w.current().unwrap().writes.as_deref(), Some("all"));
        let w = Workspaces::read(&added("[board]\nwrites = \"ch_42\"\n", LAN).unwrap());
        assert_eq!(w.current().unwrap().writes.as_deref(), Some("ch_42"));
    }

    #[test]
    fn one_in_the_list_already_isnt_added_twice() {
        let two = named(&added(ONE, LAN).unwrap(), LAN, "Studio").unwrap();
        assert_eq!(Workspaces::read(&two).current, Some(0), "added, not opened");
        let again = Workspaces::read(&both(&two, "https://192.168.1.20:9000"));
        assert_eq!((urls(&again), again.current), (vec![DELTA, "https://192.168.1.20:9000"], Some(1)), "at the link's address");
        assert_eq!(again.list[1].name.as_deref(), Some("Studio"));
        assert!(added(ONE, "http://board.test").is_err(), "http is for this Mac alone");
        assert!(added("not toml [", LAN).unwrap_err().contains("isn't TOML"));
    }

    #[test]
    fn one_removed_leaves_the_others_and_the_first_ones_folder() {
        let two = both(ONE, LAN);
        // the open one: the other opens
        let w = Workspaces::read(&removed(&two, LAN).unwrap());
        assert_eq!((urls(&w), w.current, w.folder()), (vec![DELTA], Some(0), None));
        assert!(removed(ONE, DELTA).is_err(), "the only one stays");
        // the first removed: the other's files don't move into its place, nor when it's added again
        let left = removed(&two, DELTA).unwrap();
        let w = Workspaces::read(&left);
        assert_eq!((urls(&w), w.current, w.folder().as_deref()), (vec![LAN], Some(0), Some("192.168.1.20")));
        assert_eq!(Workspaces::read(&both(&left, DELTA)).folder(), None);
    }

    #[test]
    fn a_name_is_kept_and_two_alike_say_their_hosts() {
        let two = named(&added(ONE, LAN).unwrap(), DELTA, "Pointman").unwrap();
        assert_eq!(Workspaces::read(&two).titles(), ["Pointman", "192.168.1.20"]);
        assert_eq!(named(&two, DELTA, "Pointman"), None, "has it already");
        let alike = named(&two, LAN, "Pointman").unwrap();
        assert_eq!(Workspaces::read(&alike).titles(), ["Pointman (delta.pointman.network)", "Pointman (192.168.1.20)"]);
    }
}
