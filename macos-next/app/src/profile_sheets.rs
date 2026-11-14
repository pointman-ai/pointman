//! VEL-105 step 6: the words a profile keeps, each in a sheet over the window (sheets.rs's `Kind::Words`), as Swift's
//! ProfileView editor: your Description, its count under it ("… 12/600", in the alert colour once it's too long), Cancel
//! and Save (⌘↩). Save waits for nothing on screen: the board sends it and reads your profile again, and a refusal
//! comes as the window's line, as Rename's does. Esc or Cancel keeps nothing.
//!
//! VEL-105 step 6b: an agent's Notes from your workspace the same way, as Swift's AgentNotesEditor ("Notes for
//! @velocity", "… 120/4000", Save off while they're unchanged or too long; trimmed, empty clears them).
//!
//! A profile panel asks for it (`ProfileEvent::Describe`, `ProfileEvent::Notes`); the sheet opens in the next frame
//! (`follow_words`, each frame from asset_links.rs), as a secret's form does.
//!
//! A child module of root.rs, so it reaches the window's own fields.

use gpui::{Context, Window};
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
        if let Some(w) = self.words_wanted.take() {
            self.open_words(w, window, cx);
        }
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
            Some(Words::Description) | None => (pr::description_footer(&typed), pr::description_fits(&typed)),
        }
    }

    /// Save will do: what's typed fits (Swift's `draft.count > 600` turns it off); notes also have to have changed.
    pub(crate) fn words_ready(&self, v: &[String]) -> bool {
        let typed = v.first().map(String::as_str).unwrap_or_default();
        match self.words_now() {
            Some(Wanted { words: Words::Description, .. }) => pr::description_fits(typed),
            Some(Wanted { words: Words::Notes(_), original }) => ap::notes_fit(typed) && typed != original.as_str(),
            None => false,
        }
    }

    /// Save: sent, and the sheet put away; one the board won't send keeps it up with why.
    pub(crate) fn words_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.sheet_values(cx).into_iter().next().unwrap_or_default();
        let Some(w) = self.words_now().cloned() else { return };
        let done = match &w.words {
            Words::Description => self.board.borrow_mut().set_description(&typed),
            Words::Notes(h) => self.board.borrow_mut().set_agent_notes(h, &typed),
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
