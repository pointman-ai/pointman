//! VEL-181 (MB-935's A): an agent's form in a panel beside its thread, never over the window (James, thread 649 [67183]:
//! "let's have it appear in a pane though - in general i don't want pop ups in that app"). Its card's Continue opens it
//! (next-posts' secret_ask.rs): Cancel and Done (its title is the panel's); a field per value, its label above it, the hidden ones drawn
//! as dots; When to use, which agents read; who sees the values. Tab and ⇧Tab move, Return goes on to the next, ⌘↩ is
//! Done, Esc is Cancel: the panels' status line says so, as a file panel's keys are there.
//!
//! Done seals the values on this Mac to each machine core names (the board's `store_secret`) and waits for core. A field
//! that needs a value says Needed beside its label and takes the keys. While it waits, Done can't be pressed again, and
//! it says Saving… once that takes a while; turned down or offline, it says why, keeps the values and offers Retry. Closed before
//! Done, however it closes, what was typed stays in memory until the app quits (`Root::forms`); it's never written to
//! disk, so the panel isn't kept for the next launch. It goes when its person signs out of this Mac or someone else signs
//! in (`sync_forms`), and stays through core refusing a token they sign in again for. There's one form panel: another
//! form asked for takes its place.
//!
//! A child module of task_panels.rs.

use std::time::Duration;

use gpui::{App, AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, IntoElement, Render, ScrollHandle, Window, div, prelude::*};
use next_board::vault::{SecretDraft, SecretStored, SecretVar};
use next_posts::secret_ask::FormAsk;
use next_reply::looks;
use next_theme::palette;
use next_theme::tokens::{Radius, Space, TypeStyle, Typed, alpha, pt};
use next_ui::a11y::{Fragment, Screen};
use next_ui::accesskit::{Action as A11yAction, ActionData, ActionRequest, Node, NodeId, Role};
use next_ui::text_input::TextInput;
use next_ui::{Rects, arect, forget, track};

use super::{Card, Panel, Root};

/// the form's nodes: 71_000 to 71_099 (its fields: A_FIELD0 + their place, 12 values at most and When to use)
pub const A_FORM: u64 = 71_000;
pub const A_CANCEL: u64 = 71_001;
pub const A_DONE: u64 = 71_002;
pub const A_PROBLEM: u64 = 71_003;
pub const A_PRIVACY: u64 = 71_004;
pub const A_FIELD0: u64 = 71_010;
const A_END: u64 = 71_100;

/// When to use's length, as core takes a note
pub const NOTE_MOST: usize = 300;
pub const NEEDED: &str = "Needed";
pub const NOTE_LABEL: &str = "When to use (optional)";
pub const NOTE_HINT: &str = "Agents read this, and it's posted in the thread. It isn't sealed.";
/// how long a store takes before the form says it's saving
const SLOW: Duration = Duration::from_millis(400);

/// What a form asks of the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormEvent {
    Cancel,
    Done,
}

/// Where a form's Done is.
#[derive(Clone, Debug, Default, PartialEq)]
enum Going {
    #[default]
    Not,
    /// waiting for core; `slow`: long enough to say so
    Saving { slow: bool },
    /// core's words, or why it wasn't sent: Retry
    Failed(String),
}

pub struct FormView {
    pub ask: FormAsk,
    thread: Option<String>,
    focus: FocusHandle,
    /// its values' fields, then When to use's
    fields: Vec<Entity<TextInput>>,
    /// the field with the keys, or that had them last
    at: usize,
    /// the field Done found empty
    needed: Option<usize>,
    going: Going,
    scroll: ScrollHandle,
    rects: Rects,
}

impl EventEmitter<FormEvent> for FormView {}

impl FormView {
    pub fn new(ask: FormAsk, thread: Option<String>, cx: &mut Context<Self>) -> FormView {
        let mut fields: Vec<_> = ask.fields.iter().map(|f| FormView::field(f.plain, cx)).collect();
        if fields.is_empty() {
            fields.push(FormView::field(false, cx));
        }
        fields.push(cx.new(|cx| TextInput::multiline(cx, "", 4).plain()));
        for f in &fields {
            cx.observe(f, |_, _, cx| cx.notify()).detach();
        }
        FormView { ask, thread, focus: cx.focus_handle(), fields, at: 0, needed: None, going: Going::Not, scroll: ScrollHandle::new(), rects: Rects::default() }
    }

    fn field(plain: bool, cx: &mut Context<Self>) -> Entity<TextInput> {
        cx.new(|cx| {
            let t = TextInput::new(cx, "").plain();
            if plain { t } else { t.masked() }
        })
    }

    /// The keys it adds to the panels' status line while it has them.
    pub fn hints(&self, window: &Window, cx: &App) -> Vec<(&'static str, &'static str)> {
        if self.focus.contains_focused(window, cx) { vec![("Tab", "next field"), ("\u{2318}\u{21a9}", "done"), ("Esc", "cancel")] } else { vec![] }
    }

    /// The field the panel's keys go to.
    pub fn field_focus(&self, cx: &App) -> FocusHandle {
        self.fields[self.at].focus_handle(cx)
    }

    fn saving(&self) -> bool {
        matches!(self.going, Going::Saving { .. })
    }

    fn note(&self) -> usize {
        self.fields.len() - 1
    }

    fn text(&self, i: usize, cx: &App) -> String {
        self.fields[i].read(cx).value().to_string()
    }

    /// Field `i`'s label, and whether it must be filled in.
    fn label(&self, i: usize) -> (String, bool) {
        match self.ask.fields.get(i) {
            _ if i == self.note() => (NOTE_LABEL.into(), false),
            Some(f) => (f.label.clone(), !f.optional),
            None => ("Value".into(), true),
        }
    }

    /// What's wrong with field `i`, said beside its label.
    fn wrong(&self, i: usize, cx: &App) -> Option<String> {
        let text = self.text(i, cx);
        if i == self.note() {
            let n = text.chars().count();
            return (n > NOTE_MOST).then(|| format!("{n} of {NOTE_MOST} characters"));
        }
        (self.needed == Some(i) && text.trim().is_empty()).then(|| NEEDED.to_string())
    }

    /// The keys to field `i`, scrolled into view.
    fn go(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.at = i;
        self.scroll.scroll_to_item(i);
        window.focus(&self.fields[i].focus_handle(cx));
        cx.notify();
    }

    /// Tab (1) and ⇧Tab (-1), round; Return goes on, and stops at the last.
    fn step(&mut self, by: i32, round: bool, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.fields.len() as i32;
        let to = self.at as i32 + by;
        self.go(if round { to.rem_euclid(n) } else { to.clamp(0, n - 1) } as usize, window, cx);
    }

    /// What Done stores. None: a field needs something, and has the keys.
    fn draft(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<SecretDraft> {
        let (note, last) = (self.text(self.note(), cx), self.note());
        let empty = |v: &FormView, i: usize, cx: &App| v.text(i, cx).trim().is_empty();
        self.needed = (0..last).find(|i| self.label(*i).1 && empty(self, *i, cx));
        // every value may be left empty, and is: there'd be nothing to store
        if self.needed.is_none() && (0..last).all(|i| empty(self, i, cx)) {
            self.needed = Some(0);
        }
        let stop = self.needed.or_else(|| (note.chars().count() > NOTE_MOST).then_some(last));
        if let Some(i) = stop {
            self.go(i, window, cx);
            return None;
        }
        let vars = self.ask.fields.iter().enumerate().map(|(i, f)| SecretVar { name: f.name.clone(), value: self.text(i, cx), plain: f.plain });
        let vars: Vec<SecretVar> = vars.filter(|v| !v.value.trim().is_empty()).collect();
        Some(SecretDraft {
            name: self.ask.name.clone(),
            value: if self.ask.fields.is_empty() { self.text(0, cx) } else { String::new() },
            vars,
            note: Some(note.trim().to_string()).filter(|n| !n.is_empty()),
            request: (!self.ask.change).then(|| self.ask.post.clone()),
            thread: self.thread.clone(),
            ..Default::default()
        })
    }

    /// Sent: Done waits, and says so once it's slow.
    fn sent(&mut self, cx: &mut Context<Self>) {
        self.going = Going::Saving { slow: false };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SLOW).await;
            let _ = this.update(cx, |v, cx| {
                if v.saving() {
                    v.going = Going::Saving { slow: true };
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn failed(&mut self, why: String, cx: &mut Context<Self>) {
        self.going = Going::Failed(why);
        cx.notify();
    }

    /// The values go with it once they're in.
    fn clear(&mut self, cx: &mut Context<Self>) {
        for f in &self.fields {
            f.update(cx, |f, cx| f.set_text("", cx));
        }
    }

    fn done_label(&self) -> &'static str {
        match self.going {
            Going::Saving { slow: true } => "Saving\u{2026}",
            Going::Failed(_) => "Retry",
            _ => "Done",
        }
    }
}

impl Focusable for FormView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for FormView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx).clone();
        forget(&self.rects, A_FORM..A_END);
        next_ui::a11y::request(window, cx);
        // a field clicked into has the keys
        if let Some(i) = self.fields.iter().position(|f| f.focus_handle(cx).is_focused(window)) {
            self.at = i;
        }
        let saving = self.saving();
        let quiet = |words: String| div().typed(TypeStyle::Caption, &p).text_color(p.dim).child(words);
        let button = |id: &'static str, node: u64, words: &'static str, primary: bool| {
            div()
                .id(id)
                .relative()
                .flex_none()
                .px(pt(Space::M))
                .py(pt(Space::XS))
                .rounded(pt(Radius::CONTROL))
                .typed(TypeStyle::Callout, &p)
                .when(primary, |d| d.font_weight(FontWeight::SEMIBOLD))
                .when(primary && !saving, |d| d.bg(p.highlight).text_color(p.top))
                .when(primary && saving, |d| d.bg(looks::control_fill(&p)).text_color(p.dim))
                .when(!primary, |d| d.bg(looks::control_fill(&p)).text_color(p.text))
                .when(!(primary && saving), |d| d.cursor_pointer())
                .child(track(&self.rects, node))
                .child(words)
        };
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(pt(Space::S))
            .px(pt(Space::L))
            .py(pt(Space::S))
            .border_b_1()
            .border_color(p.edge)
            .child(button("form-cancel", A_CANCEL, "Cancel", false).on_click(cx.listener(|_, _, _, cx| cx.emit(FormEvent::Cancel))))
            .child(div().flex_1())
            .child(button("form-done", A_DONE, self.done_label(), true).on_click(cx.listener(|_, _, _, cx| cx.emit(FormEvent::Done))));
        let mut body = div()
            .id("form")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(pt(Space::L))
            .p(pt(Space::L))
            .overflow_y_scroll()
            .track_scroll(&self.scroll);
        for (i, f) in self.fields.iter().enumerate() {
            let (label, required) = self.label(i);
            let wrong = self.wrong(i, cx);
            let here = f.focus_handle(cx).is_focused(window);
            let edge = if wrong.is_some() { p.alert } else if here && window.is_window_active() { p.accent } else { p.edge };
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap(pt(Space::XS))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_x(pt(Space::S))
                            .typed(TypeStyle::Callout, &p)
                            .child(div().text_color(p.dim).child(if required { format!("{label} *") } else { label }))
                            .children(wrong.map(|w| div().font_weight(FontWeight::MEDIUM).text_color(p.alert).child(w))),
                    )
                    .child(
                        div()
                            .relative()
                            .px(pt(Space::M))
                            .py(pt(10.))
                            .rounded(pt(Radius::CONTROL))
                            .bg(alpha(p.text, 0.05))
                            .border_1()
                            .border_color(edge)
                            .typed(TypeStyle::Body, &p)
                            .child(track(&self.rects, A_FIELD0 + i as u64))
                            .child(f.clone()),
                    )
                    .when(i == self.note(), |d| d.child(quiet(NOTE_HINT.into()))),
            );
        }
        if let Going::Failed(why) = &self.going {
            body = body.child(
                div()
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(pt(6.))
                    .typed(TypeStyle::Callout, &p)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.alert)
                    .child(track(&self.rects, A_PROBLEM))
                    .child(next_reply::icons::symbol("exclamationmark.triangle.fill", TypeStyle::Callout.size(), p.alert))
                    .child(div().flex_1().min_w_0().child(why.clone())),
            );
        }
        body = body.child(div().relative().flex_none().child(track(&self.rects, A_PRIVACY)).child(quiet(self.ask.privacy())));
        div().relative().size_full().flex().flex_col().track_focus(&self.focus).child(track(&self.rects, A_FORM)).child(bar).child(body)
    }
}

impl Screen for FormView {
    fn rects(&self) -> Rects {
        self.rects.clone()
    }

    fn focus(&self, window: &Window, cx: &App) -> Option<NodeId> {
        let field = self.fields.iter().position(|f| f.focus_handle(cx).is_focused(window));
        field.map(|i| NodeId(A_FIELD0 + i as u64)).or_else(|| self.focus.is_focused(window).then_some(NodeId(A_FORM)))
    }

    fn focus_handles(&self, cx: &App) -> Vec<(NodeId, FocusHandle)> {
        self.fields.iter().enumerate().map(|(i, f)| (NodeId(A_FIELD0 + i as u64), f.focus_handle(cx))).collect()
    }

    fn fragment(&self, cx: &App) -> Fragment {
        let rects = self.rects.borrow();
        let mut nodes: Vec<(NodeId, Node)> = vec![];
        let mut kids = vec![];
        let mut put = |id: u64, mut n: Node| {
            let Some(b) = rects.get(&id) else { return };
            n.set_bounds(arect(*b));
            nodes.push((NodeId(id), n));
            kids.push(NodeId(id));
        };
        let button = |words: &str| {
            let mut n = Node::new(Role::Button);
            n.set_label(words);
            n.add_action(A11yAction::Click);
            n
        };
        put(A_CANCEL, button("Cancel"));
        let mut done = button(self.done_label());
        if self.saving() {
            done.set_disabled();
        }
        put(A_DONE, done);
        for (i, f) in self.fields.iter().enumerate() {
            let f = f.read(cx);
            let mut n = Node::new(match i {
                _ if f.is_masked() => Role::PasswordInput,
                _ if i == self.note() => Role::MultilineTextInput,
                _ => Role::TextInput,
            });
            let (label, required) = self.label(i);
            n.set_label(label);
            // a hidden one's dots, never its words
            n.set_value(f.shown().to_string());
            if required {
                n.set_required();
            }
            let hint = (i == self.note()).then(|| NOTE_HINT.to_string());
            if let Some(words) = self.wrong(i, cx).or(hint) {
                n.set_description(words);
            }
            n.add_action(A11yAction::SetValue);
            n.add_action(A11yAction::Focus);
            put(A_FIELD0 + i as u64, n);
        }
        if let Going::Failed(why) = &self.going {
            let mut n = Node::new(Role::Alert);
            n.set_label(why.clone());
            put(A_PROBLEM, n);
        }
        let mut n = Node::new(Role::Label);
        n.set_label(self.ask.privacy());
        put(A_PRIVACY, n);
        let mut root = Node::new(Role::Form);
        root.set_label(self.ask.title.clone());
        root.set_children(kids);
        if let Some(b) = rects.get(&A_FORM) {
            root.set_bounds(arect(*b));
        }
        nodes.push((NodeId(A_FORM), root));
        Fragment { root: NodeId(A_FORM), nodes, focus: None }
    }

    fn act(&mut self, req: &ActionRequest, cx: &mut Context<Self>) -> bool {
        let id = req.target_node.0;
        match (req.action, id) {
            (A11yAction::Click, A_CANCEL) => cx.emit(FormEvent::Cancel),
            (A11yAction::Click, A_DONE) => cx.emit(FormEvent::Done),
            (A11yAction::SetValue, _) => {
                let Some(f) = id.checked_sub(A_FIELD0).and_then(|i| self.fields.get(i as usize)).cloned() else { return false };
                let Some(ActionData::Value(v)) = &req.data else { return false };
                let (len, v) = (f.read(cx).value().len(), v.to_string());
                f.update(cx, |t, cx| t.replace_range(0..len, &v, cx));
            }
            // `focus_handles` has given the field the keys
            (A11yAction::Focus, _) if (A_FIELD0..A_FIELD0 + self.fields.len() as u64).contains(&id) => {}
            _ => return false,
        }
        true
    }
}

impl Root {
    /// A form's card's Continue or Change (`PostEvent::Form`): the form opens in the next frame, which has the window.
    pub(crate) fn want_form(&mut self, ask: FormAsk, thread: Option<String>, cx: &mut Context<Self>) {
        self.form_wanted = Some((ask, thread.or_else(|| self.current_thread())));
        cx.notify();
    }

    /// The form in its panel beside the thread, the keys in the field they were in: as it was left if it was closed
    /// before Done.
    fn open_form(&mut self, ask: FormAsk, thread: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let id = (ask.post.clone(), ask.change);
        let v = match self.forms.get(&id) {
            Some(v) => v.clone(),
            None => {
                let v = cx.new(|cx| FormView::new(ask, thread, cx));
                next_ui::a11y::add_screen_for(cx, self.window_id, &v);
                cx.subscribe_in(&v, window, |r: &mut Root, v, e: &FormEvent, window, cx| match e {
                    FormEvent::Cancel => r.close_form(v, window, cx),
                    FormEvent::Done => r.form_done(v, window, cx),
                })
                .detach();
                self.forms.insert(id, v.clone());
                v
            }
        };
        self.back_to_panels();
        let tile = self.card_tile(|c| matches!(c, Card::Form(_)));
        match tile.and_then(|t| self.panels.key_of(t)).and_then(|k| self.panels.held.get_mut(&k)) {
            Some(Panel::Card(Card::Form(shown))) => {
                *shown = v;
                let tile = self.bring(tile.unwrap_or_default(), window, cx);
                self.give_form_room(tile, window);
            }
            _ => {
                // in a panel closed before: Reopen doesn't show it twice
                self.forget_form(&v);
                let tile = self.open_beside(Panel::Card(Card::Form(v)), window, cx);
                self.give_form_room(tile, window);
            }
        }
    }

    /// With no room for it beside the thread at its least width (a narrow window, or large text) the form takes the
    /// panels' whole place, as Zoom does: closing it gives the thread its place back.
    fn give_form_room(&mut self, tile: next_panes::tiles::TileId, window: &Window) {
        let whole = self.rects.borrow().get(&super::super::A_PANELS).map(|b| f32::from(b.size.width));
        let share = self.panels.tiles.rects().into_iter().find(|(id, _)| *id == tile).map(|(_, r)| r.w);
        let least = f32::from(window.rem_size()) * crate::layout::MIN_REMS;
        if let (Some(whole), Some(share)) = (whole, share)
            && share < 1.
            && whole * share < least
        {
            self.panels.tiles.zoomed = Some(tile);
        }
    }

    /// Cancel, or stored: its panel goes; what was typed stays in `forms` until it's stored.
    fn close_form(&mut self, v: &Entity<FormView>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tile) = self.card_tile(|c| matches!(c, Card::Form(f) if f == v)) {
            // the only panel left (its thread's was closed): it's empty again, and asks what goes in it
            if !self.close_panel(Some(tile), window, cx) {
                self.panels.tiles.set_content(tile, next_panes::tiles::Content::Empty);
                self.enter_panel(false, window, cx);
            }
        }
        cx.notify();
    }

    /// No panel shows it now, and Reopen won't bring it back: what's typed in it would be kept by nothing.
    fn forget_form(&mut self, v: &Entity<FormView>) {
        let its = |p: &Panel| matches!(p, Panel::Card(Card::Form(f)) if f == v);
        let keys: Vec<String> = self.panels.held.iter().filter(|(_, p)| its(p)).map(|(k, _)| k.clone()).collect();
        for k in keys {
            self.panels.tiles.forget_closed(&k);
            self.panels.held.remove(&k);
        }
    }

    /// Each look at the board (`sync_board`): signed out of this Mac, or someone else signed in, and every form's values
    /// go at once; their panels in the next frame. Core not having said who it is yet is no change, nor is it refusing a
    /// token: the same person signs in again and goes on.
    pub(crate) fn sync_forms(&mut self, cx: &mut Context<Self>) {
        let (outs, me) = (self.board.borrow().sign_outs(), self.board.borrow().me_id());
        let (had_outs, had) = &self.forms_of;
        let gone = outs != *had_outs || (!me.is_empty() && !had.is_empty() && me != *had);
        self.forms_of.0 = outs;
        if !me.is_empty() {
            self.forms_of.1 = me;
        }
        if !gone {
            return;
        }
        self.form_wanted = None;
        for (_, v) in std::mem::take(&mut self.forms) {
            v.update(cx, |v, cx| v.clear(cx));
            self.forms_gone.push(v);
        }
        cx.notify();
    }

    /// The panels of forms whose person has gone close; the keys stay where they are unless it had them (the sign-in
    /// sheet's).
    fn close_gone_forms(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for v in std::mem::take(&mut self.forms_gone) {
            let keys = (!v.read(cx).focus.contains_focused(window, cx)).then(|| (window.focused(cx), self.area));
            self.close_form(&v, window, cx);
            self.forget_form(&v);
            if let Some((focus, area)) = keys {
                if let Some(f) = focus {
                    window.focus(&f);
                }
                self.area = area;
            }
        }
    }

    /// Done: sealed here and sent; the form waits for core's answer (`follow_forms`).
    fn form_done(&mut self, v: &Entity<FormView>, window: &mut Window, cx: &mut Context<Self>) {
        if v.read(cx).saving() {
            return;
        }
        let Some(mut draft) = v.update(cx, |v, cx| v.draft(window, cx)) else { return };
        draft.person = self.forms_of.1.clone();
        let name = draft.name.clone();
        let started = self.board.borrow_mut().store_secret(draft);
        match started {
            Ok(()) => {
                v.update(cx, |v, cx| v.sent(cx));
                self.status = format!("Storing {name} in the vault…");
                self.secrets_storing.push(name);
            }
            Err(why) => v.update(cx, |v, cx| v.failed(why, cx)),
        }
        cx.notify();
    }

    /// Each frame (`follow_secrets`): the forms whose person has gone, and the form a Continue asked for.
    pub(crate) fn follow_forms(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_gone_forms(window, cx);
        if let Some((ask, thread)) = self.form_wanted.take() {
            self.open_form(ask, thread, window, cx);
        }
    }

    /// A store's answer that's a form's: stored, its values and its panel go; turned down, it stays with core's words.
    /// False: no form waits for it.
    pub(crate) fn form_stored(&mut self, done: &SecretStored, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((id, v)) = self.forms.iter().find(|(_, v)| v.read(cx).saving() && v.read(cx).ask.name == done.name).map(|(id, v)| (id.clone(), v.clone())) else {
            return false;
        };
        match &done.result {
            Ok(made) => {
                self.forms.remove(&id);
                v.update(cx, |v, cx| v.clear(cx));
                self.close_form(&v, window, cx);
                self.forget_form(&v);
                self.status = made.said();
            }
            Err(why) => {
                v.update(cx, |v, cx| v.failed(why.clone(), cx));
                // closed while it was sent: said where you are
                let shown = self.card_tile(|c| matches!(c, Card::Form(f) if *f == v)).is_some();
                self.status = if shown { String::new() } else { format!("Couldn't store {}: {why}", done.name) };
            }
        }
        true
    }

    /// A key while the form's panel has them: Tab and ⇧Tab, Return on to the next field (the last keeps it), ⌘↩ Done, Esc
    /// Cancel. Some(false): it goes on to the field (the input method is composing). None: not the form's.
    pub(crate) fn form_key(&mut self, ks: &gpui::Keystroke, window: &mut Window, cx: &mut Context<Self>) -> Option<bool> {
        let Some(Panel::Card(Card::Form(v))) = self.panels.focused_panel() else { return None };
        let v = v.clone();
        if !v.read(cx).focus.contains_focused(window, cx) {
            return None;
        }
        if v.read(cx).fields.iter().any(|f| f.read(cx).is_composing()) {
            return Some(false);
        }
        let m = &ks.modifiers;
        let plain = m.number_of_modifiers() == 0;
        let only = |on: bool| on && m.number_of_modifiers() == 1;
        match ks.key.as_str() {
            "escape" if plain => self.close_form(&v, window, cx),
            "tab" if plain => v.update(cx, |v, cx| v.step(1, true, window, cx)),
            "tab" if only(m.shift) => v.update(cx, |v, cx| v.step(-1, true, window, cx)),
            "enter" if only(m.platform) => self.form_done(&v, window, cx),
            "enter" if plain => v.update(cx, |v, cx| v.step(1, false, window, cx)),
            _ => return None,
        }
        Some(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, VisualTestContext};
    use next_board::Board as _;
    use next_posts::secret_ask::FormField;
    use next_theme::settings::Settings;

    type Fixture = std::rc::Rc<std::cell::RefCell<next_board::FixtureBoard>>;

    fn window(cx: &mut TestAppContext) -> (Entity<Root>, &mut VisualTestContext, Fixture) {
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let fixture: Fixture = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        let board: next_board::SharedBoard = fixture.clone();
        let (root, cx) = cx.add_window_view(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, "Pointman Next");
            Root::new(board, Settings::default(), window, cx)
        });
        cx.update(|window, cx| {
            next_ui::a11y::add_screen(cx, &root);
            window.focus(&root.read(cx).focus);
            crate::monitor_keys(root.clone(), window.window_handle().window_id(), cx).detach();
        });
        cx.simulate_resize(gpui::size(gpui::px(1600.), gpui::px(1000.)));
        root.update(cx, |r, _| r.open_thread_by_id("ch_30003"));
        draw(cx);
        (root, cx, fixture)
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear());
        cx.run_until_parked();
    }

    fn node(cx: &mut VisualTestContext, id: u64) -> Option<Node> {
        cx.update(|window, cx| next_ui::a11y::nodes(cx, window.window_handle().window_id()).into_iter().find(|(n, _)| n.0 == id).map(|(_, n)| n))
    }

    /// The form panel's view, while one's open.
    fn form(root: &Entity<Root>, cx: &mut VisualTestContext) -> Option<Entity<FormView>> {
        root.read_with(cx, |r, _| {
            r.panels.tiles.leaves().iter().find_map(|t| match t.content.key().and_then(|k| r.panels.held.get(&k)) {
                Some(Panel::Card(Card::Form(v))) => Some(v.clone()),
                _ => None,
            })
        })
    }

    fn values(root: &Entity<Root>, cx: &mut VisualTestContext) -> Vec<String> {
        let v = form(root, cx).expect("the form's panel");
        v.read_with(cx, |v, cx| (0..v.fields.len()).map(|i| v.text(i, cx)).collect())
    }

    fn going(root: &Entity<Root>, cx: &mut VisualTestContext) -> Going {
        form(root, cx).expect("the form's panel").read_with(cx, |v, _| v.going.clone())
    }

    fn at(root: &Entity<Root>, cx: &mut VisualTestContext) -> usize {
        let v = form(root, cx).expect("the form's panel");
        cx.update(|window, cx| {
            let v = v.read(cx);
            v.fields.iter().position(|f| f.focus_handle(cx).is_focused(window)).expect("a field has the keys")
        })
    }

    fn one() -> FormAsk {
        FormAsk { post: "post_70007".into(), name: "linear.work".into(), title: "linear.work".into(), by: "patchbay".into(), ..Default::default() }
    }

    fn login() -> FormAsk {
        let f = |name: &str, label: &str, plain, optional| FormField { name: name.into(), label: label.into(), plain, optional };
        FormAsk {
            post: "post_9".into(),
            name: "browser.zoom".into(),
            title: "Zoom login".into(),
            by: "patchbay".into(),
            fields: vec![f("EMAIL", "Email", true, false), f("PASSWORD", "Password", false, false), f("CODE", "Backup code", false, true)],
            ..Default::default()
        }
    }

    fn ask(root: &Entity<Root>, form: FormAsk, cx: &mut VisualTestContext) {
        root.update(cx, |r, cx| r.want_form(form, Some("ch_30003".into()), cx));
        draw(cx);
        draw(cx);
    }

    fn acts(fixture: &Fixture) -> Vec<String> {
        fixture.borrow().acts().iter().filter(|a| a.starts_with("StoreSecret")).cloned().collect()
    }

    /// Continue opens the form in a panel beside the thread, never over the window, the keys in its first field; a
    /// hidden value is drawn and said as dots; Return goes on to When to use; ⌘↩ stores it for its ask with the note,
    /// core never hearing the value; the panel goes, and the status says it's in.
    #[gpui::test]
    fn a_form_opens_beside_its_thread_and_command_return_stores_it(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        let before = root.read_with(cx, |r, _| r.panels.count());
        ask(&root, one(), cx);
        root.read_with(cx, |r, _| {
            assert!(r.sheet.is_none(), "no pop-up");
            assert_eq!(r.panels.count(), before + 1, "beside the thread");
        });
        assert_eq!(at(&root, cx), 0, "ready to type");
        cx.simulate_input("lin_123");
        draw(cx);
        let n = node(cx, A_FIELD0).expect("the value's field");
        assert_eq!((n.role(), n.label(), n.value()), (Role::PasswordInput, Some("Value"), Some("•••••••")), "said as dots, never its words");
        cx.simulate_keystrokes("enter");
        draw(cx);
        assert_eq!(at(&root, cx), 1, "Return: on to When to use");
        assert_eq!(node(cx, A_FIELD0 + 1).and_then(|n| n.label().map(str::to_string)).as_deref(), Some(NOTE_LABEL));
        cx.simulate_input("Filing issues only");
        cx.simulate_keystrokes("cmd-enter");
        draw(cx);
        draw(cx);
        assert_eq!(acts(&fixture), ["StoreSecret linear.work for post_70007 note Filing issues only"]);
        assert!(!fixture.borrow().acts().iter().any(|a| a.contains("lin_123")), "core never hears the value");
        assert!(form(&root, cx).is_none(), "the panel goes");
        root.read_with(cx, |r, _| {
            assert_eq!(r.panels.count(), before);
            assert_eq!(r.status, "Stored linear.work v1 in the vault");
            assert!(r.forms.is_empty(), "nothing kept");
        });
    }

    /// A form with several values: a field each in the order asked, a shown one's words said, a hidden one's dots; Tab and ⇧Tab go round.
    /// Done with a required one empty says Needed beside it and gives it the keys; an optional one may stay empty.
    #[gpui::test]
    fn done_says_which_field_is_needed_and_goes_there(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        ask(&root, login(), cx);
        cx.simulate_input("a@b.c");
        draw(cx);
        assert_eq!(node(cx, A_FIELD0).and_then(|n| n.value().map(str::to_string)).as_deref(), Some("a@b.c"), "a shown one's words");
        cx.simulate_keystrokes("shift-tab");
        assert_eq!(at(&root, cx), 3, "⇧Tab from the first: round to the last");
        cx.simulate_keystrokes("tab");
        assert_eq!(at(&root, cx), 0);
        cx.simulate_keystrokes("cmd-enter");
        draw(cx);
        assert!(acts(&fixture).is_empty(), "nothing sent");
        assert_eq!(at(&root, cx), 1, "the first one that's needed");
        assert_eq!(node(cx, A_FIELD0 + 1).and_then(|n| n.description().map(str::to_string)).as_deref(), Some(NEEDED));
        cx.simulate_input("pw");
        draw(cx);
        assert_eq!(node(cx, A_FIELD0 + 1).and_then(|n| n.description().map(str::to_string)), None, "filled in: said no more");
        cx.simulate_keystrokes("cmd-enter");
        draw(cx);
        draw(cx);
        assert_eq!(acts(&fixture), ["StoreSecret browser.zoom for post_9 vars EMAIL,PASSWORD"], "the empty optional one left out");
    }

    /// A note longer than core takes says so beside it, and Done goes there.
    #[gpui::test]
    fn a_note_thats_too_long_says_so(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        ask(&root, one(), cx);
        cx.simulate_input("x");
        cx.simulate_keystrokes("enter");
        cx.simulate_input(&"n".repeat(NOTE_MOST + 1));
        cx.simulate_keystrokes("shift-tab cmd-enter");
        draw(cx);
        assert_eq!((at(&root, cx), acts(&fixture).len()), (1, 0));
        assert_eq!(node(cx, A_FIELD0 + 1).and_then(|n| n.description().map(str::to_string)).as_deref(), Some("301 of 300 characters"));
    }

    /// Esc (and the panel's close) puts the form away with what was typed kept in memory: Continue again has it there,
    /// in one form panel; nothing of it is in what the window keeps for the next launch.
    #[gpui::test]
    fn a_form_closed_before_done_keeps_what_was_typed(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        ask(&root, one(), cx);
        cx.simulate_input("lin_123");
        let kept = root.update(cx, |r, cx| String::from_utf8_lossy(&r.saved_panels(cx).bytes()).to_string());
        assert!(!kept.contains("lin_123") && !kept.contains("linear.work"), "never written: {kept}");
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert!(form(&root, cx).is_none() && acts(&fixture).is_empty(), "away, nothing sent");
        ask(&root, one(), cx);
        assert_eq!(values(&root, cx), ["lin_123", ""]);
        root.update_in(cx, |r, window, cx| r.close_panel(None, window, cx));
        draw(cx);
        assert!(form(&root, cx).is_none(), "⌘W's close");
        ask(&root, login(), cx);
        assert_eq!(values(&root, cx), ["", "", "", ""], "another form's own");
        let count = root.read_with(cx, |r, _| r.panels.count());
        ask(&root, one(), cx);
        assert_eq!(values(&root, cx), ["lin_123", ""]);
        assert_eq!(root.read_with(cx, |r, _| r.panels.count()), count, "in the same panel");
    }

    /// No room for two panels at their least width (a narrow window; the same at large text): the form takes the thread's
    /// place, and Esc gives it back. With room it's beside the thread.
    #[gpui::test]
    fn with_no_room_beside_the_thread_the_form_takes_its_place(cx: &mut TestAppContext) {
        let (root, cx, _) = window(cx);
        ask(&root, one(), cx);
        assert_eq!(root.read_with(cx, |r, _| r.panels.tiles.zoomed), None, "room for both");
        cx.simulate_keystrokes("escape");
        draw(cx);
        // text so large that half the panels isn't the least a panel takes
        let before = root.read_with(cx, |r, _| r.panels.count());
        cx.simulate_resize(gpui::size(gpui::px(1600.), gpui::px(420.)));
        root.update_in(cx, |r, window, cx| {
            r.set_zoom(2.0, window, false);
            cx.notify();
        });
        draw(cx);
        assert!(root.read_with(cx, |r, _| matches!(r.room_for_new(), next_panes::tiles::Axis::H)), "its room is to the right");
        ask(&root, one(), cx);
        let v = form(&root, cx).expect("the form's panel");
        root.read_with(cx, |r, _| {
            let tile = r.card_tile(|c| matches!(c, Card::Form(f) if *f == v));
            assert!(tile.is_some() && r.panels.tiles.zoomed == tile, "in the thread's place");
        });
        assert_eq!(at(&root, cx), 0, "ready to type");
        cx.simulate_keystrokes("escape");
        draw(cx);
        root.read_with(cx, |r, _| assert_eq!((r.panels.tiles.zoomed, r.panels.count()), (None, before), "the thread has its place back"));
    }

    /// While core has it Done can't send it twice, and says Saving… once it's slow. Turned down: core's words in the
    /// form, the values kept, Retry, which sends it again.
    #[gpui::test]
    fn a_form_is_sent_once_and_a_refusal_keeps_it(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        ask(&root, one(), cx);
        cx.simulate_input("lin_123");
        fixture.borrow_mut().refuse_writes(Some("No machine may open it"));
        let v = form(&root, cx).unwrap();
        // pressed twice before core's answer is taken (each frame)
        root.update_in(cx, |r, window, cx| {
            r.form_done(&v, window, cx);
            r.form_done(&v, window, cx);
            assert_eq!(v.read(cx).going, Going::Saving { slow: false });
        });
        assert_eq!(acts(&fixture).len(), 1, "sent once");
        draw(cx);
        draw(cx);
        assert_eq!(going(&root, cx), Going::Failed("No machine may open it".into()));
        assert_eq!(values(&root, cx)[0], "lin_123", "kept");
        assert_eq!(node(cx, A_PROBLEM).and_then(|n| n.label().map(str::to_string)).as_deref(), Some("No machine may open it"), "said in the tree");
        assert_eq!(node(cx, A_DONE).and_then(|n| n.label().map(str::to_string)).as_deref(), Some("Retry"));
        // slow: said, once 400 ms have gone by
        v.update(cx, |v, cx| v.sent(cx));
        cx.executor().advance_clock(SLOW);
        draw(cx);
        assert_eq!(v.read_with(cx, |v, _| v.done_label()), "Saving\u{2026}");
        v.update(cx, |v, cx| v.failed("offline".into(), cx));
        fixture.borrow_mut().refuse_writes(None);
        cx.simulate_keystrokes("cmd-enter");
        draw(cx);
        draw(cx);
        assert_eq!(acts(&fixture).len(), 2, "Retry");
        assert!(form(&root, cx).is_none(), "stored");
    }

    /// Change: the same form, empty, stored as a new version that answers no ask.
    #[gpui::test]
    fn change_stores_a_new_version_for_no_ask(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        ask(&root, FormAsk { change: true, ..one() }, cx);
        assert_eq!(values(&root, cx), ["", ""], "never read back");
        cx.simulate_input("lin_456");
        cx.simulate_keystrokes("cmd-enter");
        draw(cx);
        assert_eq!(acts(&fixture), ["StoreSecret linear.work"]);
    }

    /// ↩ on the selected post is its card's Continue, in the thread.
    #[gpui::test]
    fn return_on_its_post_opens_the_form(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        let post = fixture.borrow_mut().add_form("ch_30003", "patchbay", "browser.zoom", "Zoom login", "To book the meetup.", serde_json::json!([{"name": "EMAIL", "title": "Email", "plain": true}]));
        root.update(cx, |r, cx| r.sync_board(cx));
        draw(cx);
        let ix = fixture.borrow().posts("ch_30003").iter().position(|p| p.id == post).unwrap();
        root.update_in(cx, |r, window, cx| {
            window.focus(&r.focus);
            r.area = crate::root::Area::Thread;
            r.post_ix = Some(ix);
            r.select_in_view(ix, cx);
        });
        draw(cx);
        cx.simulate_keystrokes("enter");
        draw(cx);
        draw(cx);
        let v = form(&root, cx).expect("\u{21a9}: its form");
        v.read_with(cx, |v, _| {
            assert_eq!((v.ask.title.as_str(), v.ask.why.as_str(), v.ask.fields[0].label.as_str()), ("Zoom login", "To book the meetup.", "Email"));
            assert_eq!(v.thread.as_deref(), Some("ch_30003"));
        });
    }

    fn sync(root: &Entity<Root>, cx: &mut VisualTestContext) {
        root.update(cx, |r, cx| r.sync_board(cx));
        draw(cx);
        draw(cx);
    }

    /// Two forms with something typed, one closed and one open; their views.
    fn two_typed(root: &Entity<Root>, cx: &mut VisualTestContext) -> Vec<Entity<FormView>> {
        ask(root, one(), cx);
        cx.simulate_input("lin_123");
        let a = form(root, cx).unwrap();
        cx.simulate_keystrokes("escape");
        draw(cx);
        ask(root, login(), cx);
        cx.simulate_input("a@b.c");
        draw(cx);
        vec![a, form(root, cx).unwrap()]
    }

    fn all_empty(forms: &[Entity<FormView>], cx: &mut VisualTestContext) -> bool {
        forms.iter().all(|v| v.read_with(cx, |v, cx| (0..v.fields.len()).all(|i| v.text(i, cx).is_empty())))
    }

    /// Gone: the values wiped, the panel closed, nothing of them behind Continue or Reopen.
    fn assert_gone(root: &Entity<Root>, forms: &[Entity<FormView>], cx: &mut VisualTestContext) {
        assert!(all_empty(forms, cx), "wiped, not only let go");
        assert!(form(root, cx).is_none(), "its panel goes");
        root.update(cx, |r, _| {
            assert!(r.forms.is_empty());
            while r.panels.tiles.reopen().is_some() {}
        });
        draw(cx);
        assert!(form(root, cx).is_none(), "Reopen has none");
        ask(root, one(), cx);
        assert_eq!(values(root, cx), ["", ""], "Continue: a new one");
        ask(root, login(), cx);
        assert_eq!(values(root, cx), ["", "", "", ""]);
    }

    /// Signed out of this Mac: what was typed goes at once, before anyone signs in, in a form that's open or closed.
    #[gpui::test]
    fn signing_out_takes_what_was_typed(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        sync(&root, cx);
        let forms = two_typed(&root, cx);
        fixture.borrow_mut().sign_out_here().unwrap();
        sync(&root, cx);
        assert_gone(&root, &forms, cx);
        assert!(acts(&fixture).is_empty());
    }

    /// Someone else signs in, as after core refused the token: the last person's values go, whoever is signed in says so
    /// first; the keys stay in the sheet that's up.
    #[gpui::test]
    fn someone_else_signing_in_takes_what_was_typed(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        sync(&root, cx);
        let forms = two_typed(&root, cx);
        root.update_in(cx, |r, window, cx| r.open_sign_in("https://pointman.ai".into(), std::sync::Arc::new(next_live::sign_in::ThisMac), window, cx));
        draw(cx);
        let focus = cx.update(|window, cx| window.focused(cx));
        fixture.borrow_mut().sign_in_as("mem_7");
        sync(&root, cx);
        assert!(root.read_with(cx, |r, _| r.sheet.is_some()), "the sheet stays");
        assert_eq!(cx.update(|window, cx| window.focused(cx)), focus, "and has the keys");
        root.update_in(cx, |r, window, cx| r.close_sheet(window, cx));
        assert_gone(&root, &forms, cx);
    }

    /// Core refuses the token and the same person signs in again: what was typed is there, and it's stored as theirs.
    #[gpui::test]
    fn the_same_person_signing_in_again_keeps_what_was_typed(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        sync(&root, cx);
        two_typed(&root, cx);
        // refused: signed out, with no sign-out of this Mac counted
        fixture.borrow_mut().account.signed_out_here = true;
        sync(&root, cx);
        assert!(fixture.borrow().signed_out());
        assert_eq!(values(&root, cx)[0], "a@b.c", "kept while it's out");
        // and while core hasn't said who it is yet
        fixture.borrow_mut().me_unknown = true;
        fixture.borrow_mut().account.signed_out_here = false;
        sync(&root, cx);
        fixture.borrow_mut().sign_in_as("mem_2");
        sync(&root, cx);
        assert_eq!(values(&root, cx)[0], "a@b.c", "kept");
        ask(&root, one(), cx);
        assert_eq!(values(&root, cx), ["lin_123", ""], "the closed one's too");
        root.read_with(cx, |r, _| assert_eq!(r.forms_of.1, "mem_2"));
        cx.simulate_keystrokes("cmd-enter");
        draw(cx);
        assert_eq!(acts(&fixture), ["StoreSecret linear.work for post_70007"]);
    }

    /// A stored form's panel isn't one Reopen brings back: nothing would keep or store what's typed in it.
    #[gpui::test]
    fn reopen_has_no_stored_form(cx: &mut TestAppContext) {
        let (root, cx, _) = window(cx);
        ask(&root, one(), cx);
        cx.simulate_input("lin_123");
        cx.simulate_keystrokes("cmd-enter");
        draw(cx);
        draw(cx);
        assert!(form(&root, cx).is_none(), "stored");
        root.update(cx, |r, _| while r.panels.tiles.reopen().is_some() {});
        draw(cx);
        assert!(form(&root, cx).is_none());
    }
}
