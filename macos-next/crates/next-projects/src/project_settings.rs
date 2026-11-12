//! A project's settings (VEL-104; ⌘I, its board's gear), as the Swift app's ProjectSettingsView has them: "<name>
//! Settings", then Auto mode, core's `auto` (MB-526), its switch in the accent with what it does under it; Space flips
//! it wherever the keys are, Return (Done) and Esc put it away. A flip shows at once; core's refusal says so under it.

use gpui::{AnyElement, Context, KeyDownEvent, div, prelude::*};
use next_board::project_writes as pw;
use next_reply::looks;
use next_theme::Palette;
use next_theme::tokens::{self, Radius, Space, TypeStyle, Typed, pt};
use next_ui::accesskit::Role;

use crate::{ProjectsView, title_of};

/// its node ids: its heading, the switch, Done
pub(crate) const A_PSET: u64 = 128_200;
pub(crate) const A_PSET_AUTO: u64 = 128_201;
pub(crate) const A_PSET_DONE: u64 = 128_202;

/// Whether a click from the tree is on its switch or Done.
pub(crate) fn clicks(id: u64) -> bool {
    id == A_PSET_AUTO || id == A_PSET_DONE
}

impl ProjectsView {
    /// ⌘I: the open board's settings over it; with no board open, the notice says so.
    pub fn open_settings(&mut self, cx: &mut Context<Self>) -> bool {
        if self.in_list() || self.key.is_empty() {
            self.notice = Some("Open a project's board first".into());
            cx.notify();
            return false;
        }
        self.card_menu = None;
        self.settings_failed = None;
        self.settings_open = true;
        cx.notify();
        true
    }

    /// Its project's Auto mode, as the board has it now.
    pub fn auto_mode(&self) -> bool {
        self.board.borrow().projects().iter().find(|p| p.key == self.key).is_some_and(|p| p.auto)
    }

    /// Space, or a click on the switch: Auto mode the other way, at once; why not under it.
    pub fn flip_auto(&mut self, cx: &mut Context<Self>) {
        let on = !self.auto_mode();
        let done = self.board.borrow_mut().set_project_auto(&self.key, on);
        self.settings_failed = done.err();
        self.projects = self.board.borrow().projects();
        cx.notify();
    }

    /// A key while it's up: Space flips, Return and Esc put it away; every other key is held there.
    pub(crate) fn settings_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let k = &e.keystroke;
        if k.modifiers.platform {
            return false;
        }
        match k.key.as_str() {
            "space" => self.flip_auto(cx),
            "enter" | "escape" => {
                self.settings_open = false;
                cx.notify();
            }
            _ => {}
        }
        true
    }

    /// A click from the tree on its switch or Done.
    pub(crate) fn settings_click(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        if !self.settings_open {
            return false;
        }
        if id == A_PSET_AUTO {
            self.flip_auto(cx);
        } else {
            self.settings_open = false;
            cx.notify();
        }
        true
    }

    /// The settings over the board while they're up: the title, Auto mode's switch and words, core's refusal, Done.
    pub(crate) fn settings_el(&mut self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.settings_open {
            return None;
        }
        let name = self.projects.iter().find(|x| x.key == self.key).map(title_of).filter(|t| !t.is_empty()).unwrap_or_else(|| self.key.clone());
        let title = pw::settings_title(&name);
        let on = self.auto_mode();
        let heading = self.node(A_PSET, Role::Heading, title.clone(), false, false);
        let switch_node = self.node(A_PSET_AUTO, Role::Switch, "Auto mode".into(), on, true);
        let done_node = self.node(A_PSET_DONE, Role::Button, "Done".into(), false, true);
        // a switch as macOS draws one: a capsule in the accent while on, its knob at that end, white in both themes
        // (the track and knob as Settings' and Workflows' switches draw theirs)
        let switch = div()
            .id("project-auto")
            .relative()
            .flex_none()
            .w(pt(38.))
            .h(pt(22.))
            .p(pt(2.))
            .rounded_full()
            .cursor_pointer()
            .bg(if on { p.accent } else { tokens::alpha(p.quaternary, 2.) })
            .flex()
            .when(on, |d| d.justify_end())
            .child(switch_node)
            .child(div().size(pt(18.)).rounded_full().bg(gpui::white()).shadow_sm())
            .on_click(cx.listener(|v, _, _, cx| v.flip_auto(cx)));
        let failed = self.settings_failed.clone();
        Some(
            // a `.sheet` (ProjectBoard.swift:177), as the other sheets draw one: the board dimmed, the sheet in its
            // middle as tall as its rows, 440 wide (Projects.swift:791)
            div()
                .id("project-settings")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .justify_center()
                .items_center()
                .bg(looks::sheet_scrim(p))
                .occlude()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(pt(Space::L))
                        .w(pt(440.))
                        .p(pt(Space::XL))
                        .rounded(pt(looks::SHEET_RADIUS))
                        .bg(looks::sheet_fill(p))
                        .shadow_lg()
                        .text_color(p.text)
                        .child(div().relative().typed(TypeStyle::Title3, p).font_weight(gpui::FontWeight::SEMIBOLD).child(heading).child(title))
                        .child(
                            div()
                                .flex()
                                .items_start()
                                .gap(pt(Space::M))
                                // min_w_0: its words wrap in the sheet, the switch beside them, rather than both past its edge
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap(pt(3.))
                                        .child(div().typed(TypeStyle::Body, p).child("Auto mode"))
                                        .child(div().typed(TypeStyle::Footnote, p).text_color(p.dim).child(pw::AUTO_LINE)),
                                )
                                .child(switch),
                        )
                        .children(failed.map(|why| div().typed(TypeStyle::Footnote, p).text_color(p.alert).child(why)))
                        .child(
                            div().flex().justify_end().child(
                                div()
                                    .id("project-settings-done")
                                    .relative()
                                    .px(pt(10.))
                                    .py(pt(3.))
                                    .rounded(pt(Radius::CHIP))
                                    .cursor_pointer()
                                    .bg(p.highlight)
                                    .text_color(p.top)
                                    .child(done_node)
                                    .child("Done")
                                    .on_click(cx.listener(|v, _, _, cx| {
                                        v.settings_open = false;
                                        cx.notify();
                                    })),
                            ),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{Context, Entity, IntoElement, Render, TestAppContext, VisualTestContext, Window, div};
    use next_board::{Board, FixtureBoard, SharedBoard};

    use super::*;

    struct Host(Entity<ProjectsView>);
    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.0.clone())
        }
    }

    /// ⌘I's settings on VEL's board: its title, Space flips Auto mode on the board, Return puts it away.
    #[gpui::test]
    fn settings_flip_auto_mode_and_return_puts_them_away(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let fixture = Rc::new(RefCell::new(FixtureBoard::new()));
        let shared: SharedBoard = fixture.clone();
        let (host, cx): (_, &mut VisualTestContext) = cx.add_window_view(|_, cx| Host(crate::view(shared, cx)));
        cx.simulate_resize(gpui::size(gpui::px(1000.), gpui::px(900.)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        v.update(cx, |v, cx| v.open_project("VEL", cx));
        cx.update(|window, cx| {
            let f = v.read(cx).focus.clone();
            window.focus(&f);
        });
        assert!(v.update(cx, |v, cx| v.open_settings(cx)));
        cx.update(|window, cx| window.draw(cx).clear());
        let was = v.read_with(cx, |v, _| v.auto_mode());
        cx.simulate_keystrokes("space");
        assert_eq!(fixture.borrow().projects().iter().find(|p| p.key == "VEL").map(|p| p.auto), Some(!was), "flipped on the board");
        assert!(v.read_with(cx, |v, _| v.settings_open), "still up");
        cx.simulate_keystrokes("enter");
        assert!(!v.read_with(cx, |v, _| v.settings_open), "put away");
    }

    /// The settings sheet in the board's middle, as tall as its rows, its switch beside Auto mode's words inside it, not
    /// past its edge (the words don't wrap without min_w_0, and push the switch out), Done under them at its right.
    #[gpui::test]
    fn the_settings_sheet_holds_its_switch_and_words(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let shared: SharedBoard = Rc::new(RefCell::new(FixtureBoard::new()));
        let (host, cx): (_, &mut VisualTestContext) = cx.add_window_view(|_, cx| Host(crate::view(shared, cx)));
        cx.simulate_resize(gpui::size(gpui::px(1000.), gpui::px(900.)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        v.update(cx, |v, cx| v.open_project("VEL", cx));
        assert!(v.update(cx, |v, cx| v.open_settings(cx)));
        cx.update(|window, cx| window.draw(cx).clear());
        cx.run_until_parked();
        let at = |id: u64| v.read_with(cx, |v, _| v.rects.borrow().get(&id).copied()).expect("its box");
        let (heading, switch, done) = (at(A_PSET), at(A_PSET_AUTO), at(A_PSET_DONE));
        let right = |b: gpui::Bounds<gpui::Pixels>| b.origin.x + b.size.width;
        assert!(right(switch) <= right(done) + gpui::px(1.), "the switch inside the sheet, over Done: {switch:?} {done:?}");
        assert!(right(done) - heading.origin.x <= gpui::px(440.), "one sheet's width: {heading:?} {done:?}");
        assert!(done.origin.y > switch.origin.y + switch.size.height, "Done under the switch");
        let tall = done.origin.y + done.size.height - heading.origin.y;
        assert!(tall < gpui::px(250.), "as tall as its rows: {tall:?}");
        assert!(heading.origin.y > gpui::px(250.), "in the middle of the 900 pt board: {heading:?}");
    }
}
