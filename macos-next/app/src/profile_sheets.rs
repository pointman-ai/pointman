//! VEL-105 step 6: the words a profile keeps, each in a sheet over the window (sheets.rs's `Kind::Words`), as Swift's
//! ProfileView editor: your Description, its count under it ("… 12/600", in the alert colour once it's too long), Cancel
//! and Save (⌘↩). Save waits for nothing on screen: the board sends it and reads your profile again, and a refusal
//! comes as the window's line, as Rename's does. Esc or Cancel keeps nothing.
//!
//! VEL-105 step 6b: an agent's Notes from your workspace the same way, as Swift's AgentNotesEditor ("Notes for
//! @velocity", "… 120/4000", Save off while they're unchanged or too long; trimmed, empty clears them).
//!
//! VEL-105 step 6b: and an agent's Edit how it runs (sheets.rs's `Kind::Agent`), as Swift's AgentSettingsEditor: Machine,
//! Folder, Harness, Model, Tools, Keep its session open and three limits. Machine, Harness, Tools and the switch are choices that
//! ←→ or Space (or a click) turn; the rest are typed. Save sends only what changed, and stays off until something has.
//!
//! A profile panel asks for it (`ProfileEvent::Describe`, `ProfileEvent::Notes`, `ProfileEvent::EditAgent`); the sheet
//! opens in the next frame (`follow_words`, each frame from asset_links.rs), as a secret's form does.
//!
//! A child module of root.rs, so it reaches the window's own fields.

use gpui::{Context, Focusable, Window};
use next_board::agent_profiles::AgentRead;
use next_board::agent_profiles as ap;
use next_board::profiles as pr;

use super::Root;
use super::sheets::Kind;

/// What a words sheet changes.
#[derive(Clone, Debug, PartialEq)]
pub enum Words {
    /// your profile's About (UpdateMe's `description`)
    Description,
    /// VEL-105 step 6b: an agent's notes from the workspace (UpdateAgent's `notes`), by its handle
    Notes(String),
    /// VEL-105 step 6b: an agent's Edit how it runs, by its handle (a `Kind::Agent` sheet, not a words one)
    HowItRuns(String),
}

/// VEL-105 step 6b: Edit how it runs' sheet: whose, its settings as they were, and its choices.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentSheet {
    pub handle: String,
    pub agent: next_board::pb::Agent,
    pub machines: Vec<String>,
    /// (id, name)
    pub harnesses: Vec<(String, String)>,
}

/// A words sheet asked for, with what's there now.
#[derive(Clone, Debug, PartialEq)]
pub struct Wanted {
    pub words: Words,
    pub original: String,
}

impl Root {
    /// A profile's Add a description / Edit description: the sheet opens in the next frame, holding `original`.
    pub(crate) fn want_words(&mut self, words: Words, original: String, cx: &mut Context<Self>) {
        self.words_wanted = Some(Wanted { words, original });
        cx.notify();
    }

    /// Each frame (asset_links.rs): the sheet a profile asked for.
    pub(crate) fn follow_words(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = self.words_wanted.take() else { return };
        let agent = match &w.words {
            Words::HowItRuns(h) => Some(h.clone()),
            _ => None,
        };
        match agent {
            Some(handle) => self.open_agent_form(handle, window, cx),
            None => self.open_words(w, window, cx),
        }
    }

    /// VEL-105: the profile launch values (lib.rs): the Inbox's first thread, and beside it `who`'s profile (yours when
    /// None), with Edit how it runs over it when `edit` (it opens as the next frame draws).
    pub(crate) fn profile_at_launch(&mut self, who: Option<&str>, edit: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        for step in ["go.inbox", "list.first"] {
            self.run(step, window, cx);
        }
        let who = who.map(str::to_string).unwrap_or_else(|| self.board.borrow().me());
        let opened = self.open_profile_panel(&who, window, cx).is_some();
        if edit {
            self.want_words(Words::HowItRuns(who), String::new(), cx);
        }
        cx.notify();
        opened
    }

    // ---- Edit how it runs

    /// The sheet over the window, filled as the agent is (Swift's `fill`), the keys in Folder. Nothing opens until its
    /// settings are here.
    pub(crate) fn open_agent_form(&mut self, handle: String, window: &mut Window, cx: &mut Context<Self>) {
        let (agent, machines, catalogue) = {
            let b = self.board.borrow();
            let Some(AgentRead::Loaded(a)) = b.agent_settings(&handle) else { return };
            let machines: Vec<String> =
                b.nodes().iter().filter_map(|n| n.machine.as_option().map(|m| m.name.clone()).filter(|m| !m.is_empty())).collect();
            (a, machines, b.extensions())
        };
        let machines = ap::machine_choices(&agent, &machines);
        let harnesses = ap::harness_choices(&agent, &catalogue);
        let form = ap::form_of(&agent, &machines, &catalogue);
        if !self.open_sheet(Kind::Agent, window, cx) {
            return;
        }
        let Some(s) = self.sheet.as_mut() else { return };
        let fields = s.fields.clone();
        s.agent_form = Some(AgentSheet { handle, agent, machines, harnesses });
        s.at = 1;
        for (f, text) in fields.iter().zip(form.iter()) {
            f.update(cx, |f, cx| f.set_text(text, cx));
        }
        if let Some(folder) = fields.get(1) {
            window.focus(&folder.focus_handle(cx));
        }
        cx.notify();
    }

    fn agent_now(&self) -> Option<&AgentSheet> {
        self.sheet.as_ref().filter(|s| s.kind == Kind::Agent).and_then(|s| s.agent_form.as_ref())
    }

    /// Its title: "How @velocity runs".
    pub(crate) fn agent_title(&self) -> String {
        self.agent_now().map(|a| ap::edit_title(&a.handle)).unwrap_or_else(|| Kind::Agent.title().to_string())
    }

    /// A choice row turned: ← (-1), → or Space or a click (1), going round.
    pub(crate) fn agent_cycle(&mut self, row: usize, by: i32, cx: &mut Context<Self>) {
        let Some(a) = self.agent_now().cloned() else { return };
        let Some(field) = self.sheet.as_ref().and_then(|s| s.fields.get(row).cloned()) else { return };
        let now = field.read(cx).value().to_string();
        let next = ap::cycled(row, &now, by, &a.machines, &a.harnesses);
        field.update(cx, |f, cx| f.set_text(&next, cx));
        cx.notify();
    }

    /// What's wrong with the form, said under it: a word where a number goes.
    pub(crate) fn agent_wrong(&self, cx: &gpui::App) -> Option<String> {
        let a = self.agent_now()?;
        ap::changes_of(&a.agent, &self.sheet_values(cx), &a.harnesses).err()
    }

    /// Save will do: something changed, and every number is one.
    pub(crate) fn agent_ready(&self, v: &[String]) -> bool {
        self.agent_now().is_some_and(|a| matches!(ap::changes_of(&a.agent, v, &a.harnesses), Ok(Some(_))))
    }

    /// Save: only what changed, sent; the sheet put away. One the board won't send keeps it up with why.
    pub(crate) fn agent_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let v = self.sheet_values(cx);
        let Some(a) = self.agent_now().cloned() else { return };
        let done = match ap::changes_of(&a.agent, &v, &a.harnesses) {
            Ok(Some(c)) => self.board.borrow_mut().update_agent(&a.handle, &c),
            Ok(None) => return,
            Err(why) => Err(why),
        };
        match done {
            Ok(()) => self.close_sheet(window, cx),
            Err(why) => {
                if let Some(s) = self.sheet.as_mut() {
                    s.error = Some(why);
                }
            }
        }
        cx.notify();
    }

    /// The sheet over the window, what's there now in its text and the keys at its end.
    pub(crate) fn open_words(&mut self, w: Wanted, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open_sheet(Kind::Words, window, cx) {
            return;
        }
        if let Some(s) = self.sheet.as_mut() {
            let field = s.fields[0].clone();
            field.update(cx, |f, cx| f.set_text(&w.original, cx));
            s.words = Some(w);
        }
        cx.notify();
    }

    fn words_now(&self) -> Option<&Wanted> {
        self.sheet.as_ref().filter(|s| s.kind == Kind::Words).and_then(|s| s.words.as_ref())
    }

    /// Its title: "Description", "Notes for @velocity".
    pub(crate) fn words_title(&self) -> String {
        match self.words_now().map(|w| &w.words) {
            Some(Words::Notes(h)) => ap::notes_title(h),
            Some(Words::HowItRuns(h)) => ap::edit_title(h),
            Some(Words::Description) | None => pr::DESCRIPTION_TITLE.to_string(),
        }
    }

    /// Its text's name for VoiceOver.
    pub(crate) fn words_field(&self) -> &'static str {
        match self.words_now().map(|w| &w.words) {
            Some(Words::Notes(_)) => "Notes",
            _ => "Description",
        }
    }

    /// The line under its text, with the count, and whether what's typed fits.
    pub(crate) fn words_footer(&self, cx: &gpui::App) -> (String, bool) {
        let typed = self.sheet_values(cx).into_iter().next().unwrap_or_default();
        match self.words_now().map(|w| &w.words) {
            Some(Words::Notes(h)) => (ap::notes_footer(h, &typed), ap::notes_fit(&typed)),
            Some(Words::Description) | Some(Words::HowItRuns(_)) | None => (pr::description_footer(&typed), pr::description_fits(&typed)),
        }
    }

    /// Save will do: what's typed fits (Swift's `draft.count > 600` turns it off); notes also have to have changed.
    pub(crate) fn words_ready(&self, v: &[String]) -> bool {
        let typed = v.first().map(String::as_str).unwrap_or_default();
        match self.words_now() {
            Some(Wanted { words: Words::Description, .. }) => pr::description_fits(typed),
            Some(Wanted { words: Words::Notes(_), original }) => ap::notes_fit(typed) && typed != original.as_str(),
            Some(Wanted { words: Words::HowItRuns(_), .. }) | None => false,
        }
    }

    /// Save: sent, and the sheet put away; one the board won't send keeps it up with why.
    pub(crate) fn words_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.sheet_values(cx).into_iter().next().unwrap_or_default();
        let Some(w) = self.words_now().cloned() else { return };
        let done = match &w.words {
            Words::Description => self.board.borrow_mut().set_description(&typed),
            Words::Notes(h) => self.board.borrow_mut().set_agent_notes(h, &typed),
            Words::HowItRuns(_) => return,
        };
        match done {
            Ok(()) => self.close_sheet(window, cx),
            Err(why) => {
                if let Some(s) = self.sheet.as_mut() {
                    s.error = Some(why);
                }
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Entity, TestAppContext, VisualTestContext};

    use super::*;
    use next_theme::settings::Settings;

    fn window(cx: &mut TestAppContext) -> (Entity<Root>, &mut VisualTestContext) {
        cx.update(|cx| {
            next_theme::install(cx, "day");
            next_ui::text_input::bind_keys(cx);
        });
        let board: next_board::SharedBoard = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        let (root, cx) = cx.add_window_view(|window, cx| Root::new(board, Settings::default(), window, cx));
        cx.run_until_parked();
        (root, cx)
    }

    /// Edit description, as ProfileView's editor: the sheet opens holding what's there, its footer counts, 601
    /// characters turn Save off and say so in the alert colour, and Save sends it to the board and puts the sheet away.
    #[gpui::test]
    fn the_description_sheet_holds_what_is_there_counts_and_saves(cx: &mut TestAppContext) {
        let (root, cx) = window(cx);
        root.update(cx, |r, cx| r.want_words(Words::Description, "Reviews looks.".into(), cx));
        cx.update(|window, cx| window.draw(cx).clear());
        root.update_in(cx, |r, window, cx| r.follow_words(window, cx));
        root.read_with(cx, |r, cx| {
            assert_eq!(r.sheet.as_ref().map(|s| s.kind), Some(Kind::Words));
            assert_eq!(r.sheet_title(), "Description");
            assert_eq!(r.sheet_values(cx), vec!["Reviews looks.".to_string()]);
            assert_eq!(r.words_footer(cx), ("What you focus on, what you can do and what you're working on. 14/600".to_string(), true));
            assert!(r.sheet_can_go(cx));
        });
        root.update(cx, |r, cx| {
            let f = r.sheet.as_ref().unwrap().fields[0].clone();
            f.update(cx, |f, cx| f.set_text(&"x".repeat(601), cx));
        });
        root.read_with(cx, |r, cx| {
            assert!(!r.sheet_can_go(cx), "601 characters: Save off");
            assert!(!r.words_footer(cx).1);
        });
        root.update(cx, |r, cx| {
            let f = r.sheet.as_ref().unwrap().fields[0].clone();
            f.update(cx, |f, cx| f.set_text("Leads the Next work.", cx));
        });
        root.update_in(cx, |r, window, cx| r.sheet_go(window, cx));
        root.read_with(cx, |r, _| {
            assert!(r.sheet.is_none(), "saved: put away");
            let me = r.board.borrow().me();
            let p = r.board.borrow().member_profile(&me).unwrap();
            assert_eq!(p.member.as_option().unwrap().description.as_deref(), Some("Leads the Next work."));
        });
    }

    /// VEL-105 step 6b: Edit how it runs, as AgentSettingsEditor: "How @velocity runs" filled as it is, the keys in
    /// Folder, Save off until something changes; → on Tools turns it, a word in a limit says so and keeps Save off,
    /// and Save sends only what changed to the board.
    #[gpui::test]
    fn edit_how_it_runs_turns_choices_and_saves_only_changes(cx: &mut TestAppContext) {
        use next_board::agent_profiles as ap;
        let (root, cx) = window(cx);
        root.update(cx, |r, cx| r.want_words(Words::HowItRuns("velocity".into()), String::new(), cx));
        cx.update(|window, cx| window.draw(cx).clear());
        root.update_in(cx, |r, window, cx| r.follow_words(window, cx));
        root.read_with(cx, |r, cx| {
            assert_eq!(r.sheet.as_ref().map(|s| s.kind), Some(Kind::Agent));
            assert_eq!(r.sheet_title(), "How @velocity runs");
            let v = r.sheet_values(cx);
            assert_eq!((v[0].as_str(), v[1].as_str(), v[4].as_str(), v[5].as_str()), ("mac-m4", "~/vel29", ap::BOARD_TOOLS, ap::ON));
            assert_eq!(r.sheet.as_ref().map(|s| s.at), Some(1), "the keys in Folder");
            assert!(!r.sheet_can_go(cx), "nothing changed: Save off");
        });
        // its nine fields, Cancel and Save each a node of its own in the tree (velocity, 59489)
        cx.update(|window, cx| window.draw(cx).clear());
        root.read_with(cx, |r, cx| {
            use super::super::sheets::{A_SHEET_CANCEL, A_SHEET_GO, field_node};
            let mut nodes = vec![];
            r.sheet_nodes(&mut nodes, cx);
            let ids: Vec<u64> = nodes.iter().map(|(n, _)| n.0).collect();
            let mut once = ids.clone();
            once.sort();
            once.dedup();
            assert_eq!(once.len(), ids.len(), "no node twice: {ids:?}");
            assert!((0..9).all(|i| ids.contains(&field_node(i))) && ids.contains(&A_SHEET_CANCEL) && ids.contains(&A_SHEET_GO), "{ids:?}");
            let tools = nodes.iter().find(|(n, _)| n.0 == field_node(4)).map(|(_, n)| (n.role(), n.label().unwrap_or_default().to_string()));
            assert_eq!(tools, Some((next_ui::accesskit::Role::ComboBox, "Tools".to_string())));
        });
        root.update(cx, |r, cx| r.agent_cycle(4, 1, cx));
        root.update(cx, |r, cx| {
            let f = r.sheet.as_ref().unwrap().fields[7].clone();
            f.update(cx, |f, cx| f.set_text("many", cx));
        });
        root.read_with(cx, |r, cx| {
            assert_eq!(r.sheet_values(cx)[4], ap::ALL_TOOLS);
            assert_eq!(r.agent_wrong(cx).as_deref(), Some("Runs an hour isn't a number"));
            assert!(!r.sheet_can_go(cx));
        });
        root.update(cx, |r, cx| {
            let f = r.sheet.as_ref().unwrap().fields[7].clone();
            f.update(cx, |f, cx| f.set_text("12", cx));
        });
        root.update_in(cx, |r, window, cx| r.sheet_go(window, cx));
        root.read_with(cx, |r, _| {
            assert!(r.sheet.is_none(), "saved: put away");
            match r.board.borrow().agent_settings("velocity") {
                Some(AgentRead::Loaded(a)) => {
                    assert_eq!(ap::tools(&a), ap::ALL_TOOLS);
                    assert_eq!(ap::limits(a.limits.as_option()), "Stops after 90 min · 12 runs an hour");
                    assert_eq!(a.folder.as_deref(), Some("~/vel29"), "unchanged");
                }
                other => panic!("{other:?}"),
            }
        });
    }

    /// VEL-105 step 6b: an agent's notes, as AgentNotesEditor: "Notes for @velocity" holding what they say, Save off
    /// until they change, and Save sends them, trimmed, to the board.
    #[gpui::test]
    fn the_notes_sheet_saves_an_agents_notes_once_changed(cx: &mut TestAppContext) {
        let (root, cx) = window(cx);
        root.update(cx, |r, cx| r.want_words(Words::Notes("velocity".into()), "Leads the Next work.".into(), cx));
        cx.update(|window, cx| window.draw(cx).clear());
        root.update_in(cx, |r, window, cx| r.follow_words(window, cx));
        root.read_with(cx, |r, cx| {
            assert_eq!(r.sheet_title(), "Notes for @velocity");
            assert_eq!(r.words_field(), "Notes");
            assert!(r.words_footer(cx).0.ends_with(" 20/4000"), "{}", r.words_footer(cx).0);
            assert!(!r.sheet_can_go(cx), "unchanged: Save off");
        });
        root.update(cx, |r, cx| {
            let f = r.sheet.as_ref().unwrap().fields[0].clone();
            f.update(cx, |f, cx| f.set_text(" Reviews looks. ", cx));
        });
        root.update_in(cx, |r, window, cx| r.sheet_go(window, cx));
        root.read_with(cx, |r, _| {
            assert!(r.sheet.is_none(), "saved: put away");
            match r.board.borrow().agent_settings("velocity") {
                Some(next_board::agent_profiles::AgentRead::Loaded(a)) => assert_eq!(a.notes.as_deref(), Some("Reviews looks.")),
                other => panic!("{other:?}"),
            }
        });
    }
}
