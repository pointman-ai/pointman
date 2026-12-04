//! VEL-231: who else may use a secret (the secret form's, and Settings' New Secret…): members picked from the reply
//! box's @ list (mention.rs: the board's members, agents first, those who'd answer now marked; robots left out), each a
//! chip, and only their member ids sent. A handle typed and not picked counts when it's someone's exactly; else it's
//! "No one here is @xyz" and nothing goes. The board's members not read (offline): "Couldn't check who's here." and a
//! Retry, which reads them again and adds once they're in (iOS's SecretSheet says the same).

use gpui::{App, ClickEvent, Div, FontWeight, Stateful, Window, div, prelude::*, px};
use next_board::Board;
use next_board::vault::handles;
use next_theme::Palette;
use next_theme::tokens::{Radius, Space, TypeStyle, alpha, pt};

use crate::mention::{Kind, Picker, Suggestion};

/// Said when the board's members couldn't be read: typed handles aren't judged, and nothing goes.
pub const UNCHECKED: &str = "Couldn't check who's here.";

/// A click's handler, for the view drawing the list or the chips.
pub type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Access {
    picker: Picker,
    /// the handle each candidate's id goes with, lowercase
    ids: Vec<(String, String)>,
    /// what the picker last heard was typed
    seen: String,
    /// picked, in order: (member id, handle)
    pub picks: Vec<(String, String)>,
    /// typed, not picked, and no one's: said under the field until the typing changes
    pub problem: Option<String>,
    /// the board had members to read (a live board reads them when first asked)
    read: bool,
    /// Retry with the members not in yet: add once they are
    pub retry: bool,
}

/// The field's words as the picker's `@` query: nothing typed, no list.
fn query(typed: &str) -> String {
    let t = typed.trim().trim_start_matches('@');
    if typed.trim().is_empty() { String::new() } else { format!("@{t}") }
}

impl Access {
    /// The board's members but you and the robots, as the @ list has them.
    pub fn load(&mut self, board: &dyn Board) {
        let me = board.me().to_lowercase();
        let members = board.members();
        self.read = !members.is_empty();
        let members: Vec<_> = members.into_iter().filter(|m| m.handle.to_lowercase() != me).collect();
        self.picker.candidates = members.iter().map(|m| Suggestion::from_member(m, false)).filter(|s| !s.is_robot()).collect();
        self.ids = members.iter().filter(|m| self.picker.candidates.iter().any(|c| c.insert == m.handle)).map(|m| (m.handle.to_lowercase(), m.id.clone())).collect();
    }

    /// The board moved: its members read if they weren't yet. True when a Retry waited for them: add now.
    pub fn board_moved(&mut self, board: &dyn Board) -> bool {
        if !self.read {
            self.load(board);
        }
        let go = self.retry && self.read;
        self.retry &= !go;
        go
    }

    /// "Couldn't check who's here." is said: Return, ⌘R or Retry read the members again.
    pub fn unchecked(&self) -> bool {
        self.problem.as_deref() == Some(UNCHECKED)
    }

    /// Retry: the members read again. True when they're in (add now); else the add waits for them (`board_moved`).
    pub fn again(&mut self, board: &dyn Board) -> bool {
        self.load(board);
        self.retry = !self.read;
        self.read
    }

    /// What's typed changed: the list starts over, and what was wrong with it goes.
    pub fn typed(&mut self, typed: &str) {
        let q = query(typed);
        if q != self.seen {
            self.picker.text_changed(&q);
            self.seen = q;
            self.problem = None;
            self.retry = false;
        }
    }

    /// The list for what's typed, those picked left out.
    pub fn shown(&self, typed: &str) -> Vec<Suggestion> {
        let q = query(typed);
        let list = if q.is_empty() { vec![] } else { self.picker.suggestions(&q) };
        list.into_iter().filter(|s| !self.picks.iter().any(|(_, h)| *h == s.insert)).collect()
    }

    pub fn index(&self, shown: &[Suggestion]) -> usize {
        self.picker.index().min(shown.len().saturating_sub(1))
    }

    /// ↑/↓: the next or previous one highlighted. False with no list.
    pub fn step(&mut self, by: i32, typed: &str) -> bool {
        self.typed(typed);
        let (shown, mut q) = (self.shown(typed), query(typed));
        self.picker.step(by, &mut q, &shown)
    }

    /// Tab or Return: the highlighted one picked (the field then empties). False with no list.
    pub fn accept(&mut self, typed: &str) -> bool {
        self.typed(typed);
        let shown = self.shown(typed);
        let Some(s) = self.picker.highlighted(&shown).cloned() else { return false };
        self.pick(&s);
        true
    }

    /// Esc: the list closes, until the typing changes. False with no list (Esc then cancels the form).
    pub fn cancel(&mut self, typed: &str) -> bool {
        self.typed(typed);
        let (shown, mut q) = (self.shown(typed), query(typed));
        self.picker.cancel(&mut q, &shown)
    }

    /// One picked, from the list (a key or a click).
    pub fn pick(&mut self, s: &Suggestion) {
        let Some((_, id)) = self.ids.iter().find(|(h, _)| *h == s.insert.to_lowercase()) else { return };
        if !self.picks.iter().any(|(i, _)| i == id) {
            self.picks.push((id.clone(), s.insert.clone()));
        }
        self.picker.pick_one(s, &mut String::new());
        self.seen.clear();
    }

    /// ⌫ in an empty field: the last chip goes. False with none.
    pub fn pop(&mut self) -> bool {
        self.picks.pop().is_some()
    }

    /// Add: the ids picked, and those of handles typed in full. A handle that's no one's: why, and nothing to send.
    pub fn ids(&mut self, typed: &str) -> Result<Vec<String>, String> {
        let mut out: Vec<String> = self.picks.iter().map(|(id, _)| id.clone()).collect();
        let typed = handles(typed);
        if !typed.is_empty() && !self.read {
            self.problem = Some(UNCHECKED.into());
            return Err(UNCHECKED.into());
        }
        for h in typed {
            let Some((_, id)) = self.ids.iter().find(|(m, _)| *m == h) else {
                let why = format!("No one here is @{h}");
                self.problem = Some(why.clone());
                return Err(why);
            };
            if !out.contains(id) {
                out.push(id.clone());
            }
        }
        Ok(out)
    }
}

/// One of the @ list's people or agents: a face, @handle, whether it'd answer now, who it is (MessageViews.swift:1719).
pub fn member_row(row: Stateful<Div>, s: &Suggestion, hi: bool, picture: Option<std::path::PathBuf>, p: &Palette) -> Stateful<Div> {
    row.gap(pt(Space::S))
        .px(pt(Space::S))
        .py(pt(Space::XS))
        .min_h(pt(32.))
        .rounded(pt(Radius::CHIP))
        .when(!s.active && s.kind != Kind::Person && !hi, |d| d.opacity(0.55))
        .child(next_posts::post::face_with(&s.insert, &s.name, s.kind == Kind::Agent, picture, 22., p))
        .child(div().flex_none().text_size(TypeStyle::Callout.rems()).font_weight(FontWeight::SEMIBOLD).child(s.label()))
        .when(s.active, |d| {
            d.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(pt(3.))
                    .child(div().size(pt(6.)).rounded_full().bg(p.done))
                    .child(div().text_size(TypeStyle::Caption2.rems()).font_weight(FontWeight::SEMIBOLD).text_color(p.dim).child("online")),
            )
        })
        .child(div().text_size(TypeStyle::Caption.rems()).font_weight(FontWeight::MEDIUM).text_color(p.dim).min_w_0().truncate().child(s.name.clone()))
}

/// The list under the field, as the reply box's @ list: `pick(ix)` for a click on a row.
pub fn list(board: &dyn Board, shown: &[Suggestion], hi: usize, p: &Palette, pick: impl Fn(usize) -> OnClick) -> Div {
    let members = board.members();
    let picture = |h: &str| members.iter().find(|m| m.handle == h).and_then(|m| next_board::files::member_picture(board, m.avatar_url.as_deref()));
    let mut rows = div().flex().flex_col().p(pt(4.)).rounded(pt(10.)).border_1().border_color(crate::looks::quaternary(p)).bg(p.top);
    for (ix, s) in shown.iter().enumerate() {
        let row = div().id(("access-suggestion", ix)).flex().flex_none().items_center().cursor_pointer().when(ix == hi, |d| d.bg(alpha(p.highlight, 0.18)));
        rows = rows.child(member_row(row, s, ix == hi, picture(&s.insert), p).on_click(pick(ix)));
    }
    rows
}

/// The picks as chips, `@handle ×`, the × a 24 pt target: `remove(ix)` for a click on it.
pub fn chips(picks: &[(String, String)], p: &Palette, remove: impl Fn(usize) -> OnClick) -> Div {
    let mut out = div().flex().flex_wrap().items_center().gap(pt(4.));
    for (ix, (_, handle)) in picks.iter().enumerate() {
        out = out.child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .pl(pt(6.))
                .rounded(pt(Radius::CHIP))
                .bg(crate::looks::control_fill(p))
                .text_size(TypeStyle::Callout.rems())
                .child(format!("@{handle}"))
                .child(
                    div()
                        .id(("access-chip-remove", ix))
                        .size(pt(24.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .text_color(p.dim)
                        .child("\u{2715}")
                        .on_click(remove(ix)),
                ),
        );
    }
    out.when(picks.is_empty(), |d| d.h(px(0.)))
}

/// "Couldn't check who's here." in the form's error colour, Retry beside it (a click; Return and ⌘R are the form's).
pub fn unchecked_line(p: &Palette, retry: OnClick) -> Div {
    let words = div().text_size(TypeStyle::Caption.rems()).font_weight(FontWeight::MEDIUM).text_color(p.alert).child(UNCHECKED);
    let button = div().id("access-retry").flex().flex_none().items_center().min_h(pt(24.)).px(pt(Space::S)).rounded(pt(Radius::CHIP));
    let button = button.bg(crate::looks::control_fill(p)).cursor_pointer().text_size(TypeStyle::Caption.rems()).font_weight(FontWeight::SEMIBOLD);
    div().flex().items_center().gap(pt(Space::S)).child(words).child(button.child("Retry").on_click(retry))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loaded() -> Access {
        let board = next_board::FixtureBoard::new();
        let mut a = Access::default();
        a.load(&board);
        a
    }

    /// The @ list's members for what's typed, no robots, no you; ↓ and Return pick one as a chip, sent by its id.
    #[test]
    fn typing_lists_members_and_a_pick_is_sent_by_id() {
        let mut a = loaded();
        assert!(a.shown("").is_empty(), "nothing typed: no list, Return is Add");
        assert!(a.shown("spa").iter().all(|s| !s.is_robot()), "robots left out");
        assert!(a.shown("jam").iter().all(|s| s.insert != "james"), "not you");
        let shown = a.shown("@vel29");
        assert!(shown.len() >= 2, "{shown:?}");
        assert!(a.step(1, "@vel29"));
        assert!(a.accept("@vel29"));
        assert_eq!(a.picks.iter().map(|(_, h)| h.as_str()).collect::<Vec<_>>(), [shown[1].insert.as_str()]);
        assert!(a.picks[0].0.starts_with("mem_"), "{:?}", a.picks);
        assert!(!a.shown("vel29").iter().any(|s| s.insert == shown[1].insert), "a pick leaves the list");
        assert_eq!(a.ids(""), Ok(vec![a.picks[0].0.clone()]));
        assert!(a.pop() && a.picks.is_empty() && !a.pop());
    }

    /// Esc closes the list until the typing changes; a second Esc has nothing to close.
    #[test]
    fn esc_closes_the_list_then_says_it_had_none() {
        let mut a = loaded();
        assert!(!a.shown("vel").is_empty());
        assert!(a.cancel("vel"));
        assert!(a.shown("vel").is_empty());
        assert!(!a.cancel("vel"), "the form's Esc then");
        a.typed("velo");
        assert!(!a.shown("velo").is_empty());
    }

    /// A handle typed in full (any case, an @ or not) is that member's id; one that's no one's sends nothing.
    #[test]
    fn a_typed_handle_counts_only_when_its_someones() {
        let mut a = loaded();
        let ids = a.ids("@Velocity").unwrap();
        assert_eq!(ids.len(), 1);
        assert!(ids[0].starts_with("mem_"), "{ids:?}");
        assert_eq!(a.ids("velocity xyz"), Err("No one here is @xyz".to_string()));
        assert_eq!(a.problem.as_deref(), Some("No one here is @xyz"));
        a.typed("velocity");
        assert_eq!(a.problem, None, "typing again clears it");
    }

    /// Members not read (offline): typed handles aren't judged as no one's, nothing goes; Retry adds once they're in.
    #[test]
    fn members_not_read_is_couldnt_check_and_retry_waits_for_them() {
        let (mut a, mut empty, board) = (Access::default(), next_board::FixtureBoard::new(), next_board::FixtureBoard::new());
        assert_eq!(a.ids(""), Ok(vec![]), "nothing typed: nothing to check");
        assert_eq!(a.ids("@patchbay"), Err(UNCHECKED.to_string()), "never \"No one here\" on a guess");
        assert!(a.unchecked());
        let kept = empty.swap_members(vec![]);
        assert!(!a.again(&empty) && a.retry, "still not in: the add waits");
        assert!(!a.board_moved(&empty), "still waiting");
        empty.swap_members(kept);
        assert!(a.board_moved(&empty) && !a.retry, "they came: add now, once");
        assert!(a.ids("@velocity").is_ok_and(|ids| ids.len() == 1 && ids[0].starts_with("mem_")));
        let mut b = Access::default();
        assert!(b.again(&board), "in at once: add now");
    }
}
