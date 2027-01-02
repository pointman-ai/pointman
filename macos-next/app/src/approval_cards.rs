//! Needs you's approvals and waiting devices (VEL-105 step 1), as the Mac app's NeedsYouListView has them
//! (ThreadListView.swift:977: DeviceWaitingCards, then an ApprovalCard per approval, each a row of the list), the card
//! drawn as Approvals.swift's ApprovalCard and TrustedDevices.swift's DeviceWaitingCard draw theirs:
//!
//! - **An approval:** which machine asks and what for ("mac-m4 asks to act as you"; a read card's "asks to read as you"),
//!   the time left ("9:41 left", red under a minute), what it does, the command as typed in mono, a read card's asker and
//!   "Read-only, for 12 h once approved", what it may call ("May call 1 route, up to 3 calls", each route listed while
//!   the card is picked), then Approve and Deny, and "Return approves, ⌫ denies" while it's picked. A card that can't be
//!   approved says why (a setup or upgrade card, a hash that isn't its own) and keeps Deny. Decided, how it went
//!   ("Approved: running as you until 20:40 · 1 call ran"), the calls it made, and Dismiss.
//! - **A waiting device:** "James's iPad wants in", what letting it in does, Let in and Not mine… (asked first, as Swift's
//!   confirmation, then the owner's check).
//!
//! The waiting devices' cards sit at the top of the list, not rows of it (Swift's `selectionDisabled`): their buttons do
//! it. The Inbox's For you has the approvals' cards at its top the same way (ThreadListView.swift:514). The approvals are rows before Needs you's own, so J/K, the picked row, ↩ (Approve), ⌫ (Deny) and E (Dismiss a
//! decided card) work on them as on any row (thread_writes.rs). The badge counts the open approvals, as Swift's
//! countNeedsYou.
//!
//! A child module of root.rs, so it reaches the window's own fields.

use gpui::{AnyElement, Context, FontWeight, PromptLevel, Rgba, SharedString, Window, div, prelude::*, px};
use next_board::approvals::{self as rules, Approval, Kind, State};
use next_board::notify::{Open, Tone};
use next_board::{Board, pb};
use next_theme::tokens::{Radius, Space, TypeStyle, Typed, alpha, pt};
use next_theme::{Palette, icon};
use next_ui::accesskit::{Action as A11yAction, Node, NodeId, Role};
use next_ui::{Rects, track};

use super::Root;
use super::list_panels::PanelRow;
use super::notify::RowItem;

/// VoiceOver's nodes for the cards: A_CARD0 + a card's slot × 10 + its part (the card, its first button, its second,
/// Dismiss). A slot is a card in a panel, kept for the session (at most `SLOTS`), so a press finds it again.
pub const A_CARD0: u64 = 760_000;
pub const A_CARD_END: u64 = A_CARD0 + SLOTS as u64 * 10;
const SLOTS: usize = 500;
const P_CARD: u64 = 0;
const P_FIRST: u64 = 1;
const P_SECOND: u64 = 2;
const P_DISMISS: u64 = 3;

/// A card's inset at the list's sides: the rows' (list_panels.rs's INSET less their own padding).
const INSET_CARD: f32 = 20. - Space::S;

/// A waiting device's row key: `device:dev_13` (an approval's is its id, `apr_12`).
pub const DEVICE: &str = "device:";

/// Now, unix seconds with its fraction.
pub(super) fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.)
}

impl PanelRow {
    /// The approval this row is, if it's one.
    pub fn approval_id(&self) -> Option<&str> {
        let k = self.key();
        (self.item.is_some() && k.starts_with("apr_")).then_some(k)
    }

    /// The waiting device this row is, if it's one.
    pub fn device_id(&self) -> Option<&str> {
        self.item.as_ref().and_then(|_| self.key().strip_prefix(DEVICE))
    }
}

/// A card's row: no thread, one line of its own for VoiceOver; what a click does is the card's buttons.
fn row(id: String, title: String, symbol: &'static str) -> PanelRow {
    PanelRow {
        thread: String::new(),
        title: title.clone(),
        why: "needs",
        place: String::new(),
        at: 0,
        unread: false,
        handle: String::new(),
        name: String::new(),
        agent: false,
        words: String::new(),
        item: Some(RowItem { id, open: Open::NeedsYou, label: title, symbol, tone: Tone::NeedsYou, record: None }),
    }
}

/// Your devices this Mac can let in (DeviceNetwork.waitingForMe): waiting, not this one, while this one is in.
pub fn waiting_for_me(devices: &[pb::Device]) -> Vec<pb::Device> {
    let this_is_in = devices.iter().any(|d| d.current && rules::is_in(d));
    if !this_is_in {
        return vec![];
    }
    devices.iter().filter(|d| rules::is_waiting(d) && !d.current).cloned().collect()
}

/// Needs you's rows before its own: each approval, newest first (shownApprovals).
pub fn rows(b: &dyn Board) -> Vec<PanelRow> {
    b.approvals().iter().map(|a| row(a.id.clone(), headline(a), symbol(a))).collect()
}

/// The banners' words for what waits on you now (Notified::asks): an open approval's headline and what it does; a
/// waiting device's "Let James's iPad in?", as core's push says it.
pub fn banners(b: &dyn Board) -> Vec<(String, String, String)> {
    let t = now();
    let mut out: Vec<(String, String, String)> = waiting_for_me(&b.devices())
        .iter()
        .map(|d| (format!("device-{}", d.id), format!("Let {} in?", rules::device_name(d)), "One of your devices is waiting to be let in.".to_string()))
        .collect();
    out.extend(b.approvals().iter().filter(|a| a.is_open(t)).map(|a| {
        let body = if a.summary.is_empty() { a.command.clone() } else { a.summary.clone() };
        (format!("approval-{}", a.id), headline(a), body)
    }));
    out
}

/// The card's first line: "mac-m4 asks to act as you", "Upgrade scene 1.2.0 → 1.3.0".
pub fn headline(a: &Approval) -> String {
    match (&a.setup, &a.upgrade, &a.kind) {
        (Some(s), _, _) => format!("Set up @{} from {} {} on {}", s.agent, s.profile, s.version, s.machine),
        (None, Some(u), _) => format!("Upgrade {} {} → {}", u.profile, u.from, u.to),
        (None, None, Kind::Read) => format!("{} asks to read as you", a.machine),
        _ => format!("{} asks to act as you", a.machine),
    }
}

/// Its kind's mark (ApprovalCard's header icon).
fn symbol(a: &Approval) -> &'static str {
    match a.kind {
        Kind::Setup => "person.crop.circle.badge.plus",
        Kind::Upgrade => "arrow.up.circle.fill",
        Kind::Read => "eye.fill",
        _ => "person.badge.key.fill",
    }
}

/// A decided card's mark (ApprovalCard.symbol).
fn outcome_symbol(a: &Approval) -> &'static str {
    match a.state {
        State::Approved => "play.circle.fill",
        State::Done => "checkmark.circle.fill",
        State::Denied => "xmark.circle",
        _ => "clock.badge.xmark",
    }
}

/// "Return approves, ⌫ denies": the keys' line beside a picked card's buttons.
pub const KEYS_LINE: &str = "Return approves, ⌫ denies";

/// A button as the cards have them: Approve and Let in in the ink, Deny and Not mine… bordered in red, Dismiss plain.
#[derive(Clone, Copy, PartialEq)]
enum Look {
    Ink,
    Destructive,
    Plain,
}

#[allow(clippy::too_many_arguments)]
fn button(id: String, words: &'static str, look: Look, node: Option<(Rects, u64)>, p: &Palette, cx: &mut Context<Root>, press: impl Fn(&mut Root, &mut Window, &mut Context<Root>) + 'static) -> AnyElement {
    let (fg, bg, edge): (Rgba, Option<Rgba>, Option<Rgba>) = match look {
        Look::Ink => (p.ink, Some(p.accent), Some(p.accent)),
        Look::Destructive => (p.alert, Some(p.surface), Some(p.edge)),
        Look::Plain => (p.accent, None, None),
    };
    div()
        .id(SharedString::from(id))
        .flex_none()
        .px(pt(if look == Look::Plain { 0. } else { Space::M }))
        .py(pt(4.))
        .rounded(pt(Radius::CONTROL))
        .when_some(bg, |d, bg| d.bg(bg))
        .when_some(edge, |d, e| d.border_1().border_color(e))
        .text_color(fg)
        .typed(if look == Look::Plain { TypeStyle::Caption } else { TypeStyle::Callout }, p)
        .whitespace_nowrap()
        .cursor_pointer()
        .relative()
        .child(words)
        .when_some(node, |d, (rects, id)| d.child(track(&rects, id)))
        .on_click(cx.listener(move |r, _, window, cx| {
            press(r, window, cx);
            cx.notify();
        }))
        .into_any_element()
}

impl Root {
    /// An approval's card in Needs you, if `row` is one; None: a row of its own kind.
    pub(super) fn needs_card(&mut self, key: &str, row: &PanelRow, on: bool, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = row.approval_id()?;
        let a = self.board.borrow().approval(id)?;
        self.tick_cards(cx);
        Some(self.approval_card(key, &a, on, p, cx))
    }

    /// The approvals' cards at the top of the Inbox's For you (ThreadListView.swift:514): not rows of it, their keys
    /// Needs you's, so none is picked here.
    pub(super) fn inbox_cards(&mut self, key: &str, p: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let shown = self.board.borrow().approvals();
        if !shown.is_empty() {
            self.tick_cards(cx);
        }
        shown.iter().map(|a| self.approval_card(key, a, false, p, cx)).collect()
    }

    /// The cards of the devices waiting to be let in, at the top of Needs you (DeviceWaitingCards): not rows of it.
    pub(super) fn device_cards(&mut self, key: &str, p: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let waiting = waiting_for_me(&self.board.borrow().devices());
        waiting.iter().map(|d| self.device_card(key, d, p, cx)).collect()
    }

    /// VEL-105: `POINTMAN_NEXT_OPEN=needs-you-card`, for a still: Needs you open (not brought forward), its first
    /// approval's card picked, as a banner's click picks it. False: no approval to pick.
    pub(crate) fn pick_first_card(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.open_side_panel(crate::sidebar::SidePanel::NeedsYou, window, cx);
        let first = self.board.borrow().approvals().first().map(|a| a.id.clone());
        let (Some(k), Some(row)) = (self.panels.focused_key(), first) else { return false };
        self.list_panels.entry(k).or_default().picked = Some(row);
        cx.notify();
        true
    }

    /// The cards' clocks once a second while any is shown.
    fn tick_cards(&mut self, cx: &mut Context<Self>) {
        if self.cards_tick.is_some() {
            return;
        }
        self.cards_tick = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
            let _ = this.update(cx, |r, cx| {
                r.cards_tick = None;
                cx.notify();
            });
        }));
    }

    /// One approval's card (ApprovalCard).
    fn approval_card(&mut self, key: &str, a: &Approval, on: bool, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let t = now();
        let open = a.is_open(t);
        let left = a.seconds_left(t);
        let id = a.id.clone();
        let slot = self.card_slot(key, &id);
        let rects = self.rects.clone();
        let node = move |part: u64| slot.map(|s| (rects.clone(), s + part));
        let header = div()
            .flex()
            .items_start()
            .gap(pt(Space::S))
            .child(icon(symbol(a)).size(TypeStyle::Headline.size()).color(p.alert))
            .child(div().flex_1().min_w_0().typed(TypeStyle::Headline, p).text_color(p.text).font_weight(FontWeight::SEMIBOLD).child(headline(a)))
            .when(open, |d| {
                d.child(div().flex_none().mono(TypeStyle::Caption).whitespace_nowrap().text_color(if left < 60 { p.alert } else { p.dim }).child(format!("{} left", rules::clock(left))))
            });
        let command = div()
            .id(SharedString::from(format!("approval-command-{id}")))
            .px(pt(Space::M))
            .py(pt(Space::S))
            .rounded(pt(Radius::CONTROL))
            .bg(alpha(p.text, 0.06))
            .mono(TypeStyle::Callout)
            .text_color(p.text)
            .child(a.command.clone());
        let mut body = div().flex().flex_col().gap(pt(Space::S)).child(header);
        if a.setup.is_none() && a.upgrade.is_none() && !a.summary.is_empty() {
            body = body.child(div().typed(TypeStyle::Callout, p).text_color(p.text).child(a.summary.clone()));
        }
        if let (true, Some(asker)) = (a.is_read(), &a.asker) {
            body = body.child(div().typed(TypeStyle::Callout, p).text_color(p.dim).child(rules::asker_line(asker)));
        }
        body = body.child(command);
        if let (true, true, Some(lasts)) = (a.is_read(), a.is_pending(), a.lasts) {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(pt(Space::XS))
                    .typed(TypeStyle::Subheadline, p)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text)
                    .child(icon("lock.fill").size(TypeStyle::Subheadline.size()).color(p.text))
                    .child(rules::read_only(lasts)),
            );
        }
        // what it may call: a line, each route listed while the card's picked (its DisclosureGroup, opened)
        let may = if a.plan > 0 {
            format!("Approve runs {} call{}", a.plan, if a.plan == 1 { "" } else { "s" })
        } else {
            format!("{}{}", if a.is_read() { "May read " } else { "May call " }, a.routes_line())
        };
        body = body.child(div().typed(TypeStyle::Subheadline, p).text_color(p.dim).child(may));
        if on {
            for (m, path) in &a.routes {
                body = body.child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(pt(Space::S))
                        .child(div().flex_none().min_w(pt(48.)).mono(TypeStyle::Caption).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(m.to_uppercase()))
                        .child(div().min_w_0().mono(TypeStyle::Caption).text_color(p.text).child(path.clone())),
                );
            }
            if a.asked_by != a.machine && !a.asked_by.is_empty() {
                body = body.child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child(format!("Asked by {}", a.asked_by)));
            }
        }
        if open {
            let why_not = a.refusal(t);
            // at the largest text the keys' line goes under the buttons rather than past the card's edge (loupe)
            let mut buttons = div().flex().flex_wrap().items_center().gap(pt(Space::S));
            if why_not.is_none() {
                let i = id.clone();
                buttons = buttons.child(button(format!("approval-approve-{id}"), "Approve", Look::Ink, node(P_FIRST), p, cx, move |r, _, _| r.approve_card(&i)));
            }
            let i = id.clone();
            buttons = buttons.child(button(format!("approval-deny-{id}"), "Deny", Look::Destructive, node(P_SECOND), p, cx, move |r, _, _| r.deny_card(&i)));
            if on && why_not.is_none() {
                buttons = buttons.child(div().typed(TypeStyle::Caption, p).text_color(p.dim).whitespace_nowrap().child(KEYS_LINE));
            }
            if let Some(why) = why_not {
                // only a card that isn't core's is a problem (red, its triangle); "approve it in the Pointman app" and
                // "update the app" are notes, secondary grey (loupe, VEL-105)
                let alarm = why == rules::NOT_THIS_CARD;
                body = body.child(
                    div()
                        .flex()
                        .items_start()
                        .gap(pt(Space::XS))
                        .typed(TypeStyle::Caption, p)
                        .text_color(if alarm { p.alert } else { p.dim })
                        .when(alarm, |d| d.child(icon("exclamationmark.triangle.fill").size(TypeStyle::Caption.size()).color(p.alert)))
                        .child(div().min_w_0().child(why)),
                );
            }
            body = body.child(buttons);
        } else {
            let working = a.state == State::Approved || a.state == State::Done;
            let i = id.clone();
            let n = t as i64;
            let time = move |e: f64| until(e as i64, n);
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(pt(Space::S))
                    .child(icon(outcome_symbol(a)).size(TypeStyle::Subheadline.size()).color(if working { p.done } else { p.dim }))
                    .child(div().flex_1().min_w_0().typed(TypeStyle::Subheadline, p).font_weight(FontWeight::MEDIUM).text_color(if working { p.done } else { p.dim }).child(a.outcome(&time)))
                    .child(button(format!("approval-dismiss-{id}"), "Dismiss", Look::Plain, node(P_DISMISS), p, cx, move |r, _, _| r.dismiss_card(&i))),
            );
            for c in &a.calls {
                let ok = c.status.is_none_or(|s| (200..300).contains(&s));
                body = body.child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(pt(Space::S))
                        .child(div().flex_none().min_w(pt(28.)).mono(TypeStyle::Caption).font_weight(FontWeight::SEMIBOLD).text_color(if ok { p.dim } else { p.alert }).child(c.status.map_or("…".to_string(), |s| s.to_string())))
                        .child(div().min_w_0().mono(TypeStyle::Caption).text_color(p.text).child(format!("{} {}", c.method.to_uppercase(), c.path))),
                );
            }
        }
        self.card_frame(key, &format!("approval-{id}"), &id, on, node(P_CARD), body.into_any_element(), p, cx)
    }

    /// A device waiting to be let in (DeviceWaitingCard).
    fn device_card(&mut self, key: &str, d: &pb::Device, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let name = rules::device_name(d);
        let id = d.id.clone();
        let machine = d.kind == pb::device::Kind::KIND_MACHINE;
        let (i1, i2) = (id.clone(), id.clone());
        let key_id = format!("{DEVICE}{id}");
        let slot = self.card_slot(key, &key_id);
        let rects = self.rects.clone();
        let node = move |part: u64| slot.map(|s| (rects.clone(), s + part));
        let body = div()
            .flex()
            .flex_col()
            .gap(pt(Space::S))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(pt(Space::S))
                    .child(icon(if machine { "desktopcomputer" } else { "lock.shield" }).size(TypeStyle::Headline.size()).color(p.alert))
                    .child(div().min_w_0().typed(TypeStyle::Headline, p).text_color(p.text).font_weight(FontWeight::SEMIBOLD).child(format!("{name} wants in"))),
            )
            .child(div().typed(TypeStyle::Callout, p).text_color(p.dim).child(device_words(d)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(pt(Space::S))
                    .child(button(format!("device-card-let-in-{id}"), "Let in", Look::Ink, node(P_FIRST), p, cx, move |r, _, _| r.let_in_card(&i1)))
                    .child(button(format!("device-card-not-mine-{id}"), "Not mine…", Look::Destructive, node(P_SECOND), p, cx, move |r, window, cx| r.not_mine_card(&i2, window, cx))),
            );
        self.card_frame(key, &format!("device-waiting-{id}"), &key_id, false, node(P_CARD), body.into_any_element(), p, cx)
    }

    /// A card's frame: the card's surface, the picked one's red edge (where Return and ⌫ go), a click picks it.
    #[allow(clippy::too_many_arguments)]
    fn card_frame(&mut self, key: &str, el: &str, row_key: &str, on: bool, node: Option<(Rects, u64)>, body: AnyElement, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let (panel, picks) = (key.to_string(), row_key.to_string());
        div()
            .id(SharedString::from(format!("{key}-{el}")))
            .relative()
            .when_some(node, |d, (rects, id)| d.child(track(&rects, id)))
            .mx(pt(INSET_CARD))
            .my(px(3.))
            .p(pt(Space::M))
            .rounded(pt(Radius::CARD))
            .bg(p.surface)
            .border_1()
            .border_color(if on { alpha(p.alert, 0.7) } else { alpha(p.text, 0.08) })
            .when(on, |d| d.border_2())
            .child(body)
            .on_click(cx.listener(move |r, _, _, cx| {
                if let Some(s) = r.list_panels.get_mut(&panel) {
                    s.picked = Some(picks.clone());
                }
                cx.notify();
            }))
            .into_any_element()
    }

    /// The card's slot for VoiceOver's nodes (its base id), kept for the session; None past `SLOTS` (no nodes then).
    fn card_slot(&mut self, panel: &str, row: &str) -> Option<u64> {
        let at = match self.card_slots.iter().position(|(p, r)| p == panel && r == row) {
            Some(i) => i,
            None if self.card_slots.len() < SLOTS => {
                self.card_slots.push((panel.to_string(), row.to_string()));
                self.card_slots.len() - 1
            }
            None => return None,
        };
        Some(A_CARD0 + at as u64 * 10)
    }

    /// VoiceOver's cards: each one drawn this frame a group named for it (who asks, the time left, the command; or how
    /// it went), its buttons inside it, each pressed as its click.
    pub(super) fn card_nodes(&self, nodes: &mut Vec<(NodeId, Node)>, kids: &mut Vec<NodeId>) {
        let rects = self.rects.borrow();
        let b = self.board.borrow();
        let (approvals, devices) = (b.approvals(), b.devices());
        let t = now();
        for (slot, (_, row)) in self.card_slots.iter().enumerate() {
            let base = A_CARD0 + slot as u64 * 10;
            let Some(card) = rects.get(&(base + P_CARD)) else { continue };
            let (label, buttons): (String, Vec<(u64, &str, String)>) = if let Some(a) = approvals.iter().find(|a| &a.id == row) {
                if a.is_open(t) {
                    let mut bs = vec![];
                    if a.refusal(t).is_none() {
                        bs.push((P_FIRST, "Approve", format!("approval-approve-{row}")));
                    }
                    bs.push((P_SECOND, "Deny", format!("approval-deny-{row}")));
                    (format!("{}, {} left: {}", headline(a), rules::clock(a.seconds_left(t)), a.command), bs)
                } else {
                    let n = t as i64;
                    (format!("{}: {}", headline(a), a.outcome(&move |e: f64| until(e as i64, n))), vec![(P_DISMISS, "Dismiss", format!("approval-dismiss-{row}"))])
                }
            } else if let Some(d) = row.strip_prefix(DEVICE).and_then(|id| devices.iter().find(|d| d.id == id)) {
                let buttons = vec![(P_FIRST, "Let in", format!("device-card-let-in-{}", d.id)), (P_SECOND, "Not mine…", format!("device-card-not-mine-{}", d.id))];
                (format!("{} wants in", rules::device_name(d)), buttons)
            } else {
                continue;
            };
            let mut inner = vec![];
            for (part, words, ident) in buttons {
                let Some(r) = rects.get(&(base + part)) else { continue };
                let mut n = Node::new(Role::Button);
                n.set_label(words);
                n.set_author_id(ident);
                n.add_action(A11yAction::Click);
                n.set_bounds(next_ui::arect(*r));
                nodes.push((NodeId(base + part), n));
                inner.push(NodeId(base + part));
            }
            let mut g = Node::new(Role::Group);
            g.set_label(label);
            g.set_author_id(format!("approval-card-{row}"));
            g.set_bounds(next_ui::arect(*card));
            g.set_children(inner);
            nodes.push((NodeId(base + P_CARD), g));
            kids.push(NodeId(base + P_CARD));
        }
    }

    /// One of the cards' nodes.
    pub(super) fn is_card_node(&self, i: u64) -> bool {
        (A_CARD0..A_CARD_END).contains(&i)
    }

    /// VoiceOver's press on a card's button: as its click. Not mine…'s confirmation needs the window, so it asks on the
    /// next frame (`card_frame_deferred`).
    pub(super) fn card_node_press(&mut self, i: u64) -> bool {
        let (slot, part) = (((i - A_CARD0) / 10) as usize, (i - A_CARD0) % 10);
        let Some((_, row)) = self.card_slots.get(slot).cloned() else { return false };
        if let Some(id) = row.strip_prefix(DEVICE) {
            match part {
                P_FIRST => self.let_in_card(id),
                P_SECOND => self.card_deferred = Some(id.to_string()),
                _ => return false,
            }
            return true;
        }
        match part {
            P_FIRST => self.approve_card(&row),
            P_SECOND => self.deny_card(&row),
            P_DISMISS => self.dismiss_card(&row),
            _ => return false,
        }
        true
    }

    /// Not mine… pressed by VoiceOver on the frame before: its confirmation, with the window.
    pub(super) fn card_frame_deferred(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = self.card_deferred.take() {
            self.not_mine_card(&d, window, cx);
        }
    }

    // ---- what the cards' buttons and keys do: the board's, each line it gives back on the status line

    pub(super) fn approve_card(&mut self, id: &str) {
        let done = self.board.borrow_mut().approve_approval(id);
        if let Err(why) = done {
            self.status = why;
        }
    }

    pub(super) fn deny_card(&mut self, id: &str) {
        let done = self.board.borrow_mut().deny_approval(id);
        if let Err(why) = done {
            self.status = why;
        }
    }

    pub(super) fn dismiss_card(&mut self, id: &str) {
        self.board.borrow_mut().dismiss_approval(id);
    }

    pub(super) fn let_in_card(&mut self, id: &str) {
        let done = self.board.borrow_mut().let_in_device(id);
        if let Err(why) = done {
            self.status = why;
        }
    }

    /// Not mine…: asked first ("Remove James's iPad?"), as Swift's confirmation; then the board's own check.
    pub(super) fn not_mine_card(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let devices = self.board.borrow().devices();
        let Some(d) = devices.iter().find(|d| d.id == id) else { return };
        // Settings › Account's Remove words (next-board's account.rs), as Swift's confirmation shares them
        let title = next_board::account::remove_title(d, &devices);
        let words = next_board::account::removing(d, &devices);
        let answer = window.prompt(PromptLevel::Warning, &next_board::account::remove_ask(d), Some(&words), &[title, "Cancel"], cx);
        let id = id.to_string();
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |r, cx| {
                    let done = r.board.borrow_mut().not_my_device(&id);
                    if let Err(why) = done {
                        r.status = why;
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// ↩, ⌫ or E on Needs you's picked approval: Approve, Deny, Dismiss a decided one. None: the picked row isn't one,
    /// so the key is the row's own.
    pub(super) fn approval_card_key(&mut self, row: &PanelRow, id: &str) -> Option<bool> {
        let a = row.approval_id()?;
        let card = self.board.borrow().approval(a)?;
        let open = card.is_open(now());
        match id {
            "list.reply" if open => self.approve_card(a),
            "list.deny" if open => self.deny_card(a),
            "list.done" if !open => self.dismiss_card(a),
            _ => return Some(false),
        }
        Some(true)
    }
}

/// What letting a waiting device in does (DeviceWaitingCard.words): it can open terminals and act on your machines.
fn device_words(d: &pb::Device) -> String {
    if d.kind == pb::device::Kind::KIND_MACHINE {
        return format!("{}'s own key: let it in only if its fingerprint, {}, is what the machine shows.", rules::device_name(d), d.fingerprint);
    }
    format!(
        "Its key is {}. Let it in only if that's what it shows: it can then open terminals and act on your machines.",
        d.fingerprint
    )
}

/// This Mac's offset from UTC at `t`, in seconds east (next-trace's tz_offset).
fn tz_offset(t: i64) -> i64 {
    // SAFETY: localtime_r writes only into the `tm` it's given
    unsafe {
        let secs = t as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&secs, &mut tm).is_null() {
            return 0;
        }
        tm.tm_gmtoff as i64
    }
}

/// When an approval ends, in this Mac's time zone (ApprovalCard.until): "20:40"; on the next day "tomorrow 04:40",
/// else "14 Nov 20:40".
pub fn until(t: i64, now: i64) -> String {
    let (lt, ln) = (t + tz_offset(t), now + tz_offset(now));
    let s = lt.rem_euclid(86_400);
    let hm = format!("{:02}:{:02}", s / 3600, s % 3600 / 60);
    let (day, today) = (lt.div_euclid(86_400), ln.div_euclid(86_400));
    if day == today {
        return hm;
    }
    if day == today + 1 {
        return format!("tomorrow {hm}");
    }
    // the date as next-board's iso writes it, "2026-11-14T…": its day and month
    let iso = next_board::iso(lt);
    let month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]
        .get(iso.get(5..7).and_then(|m| m.parse::<usize>().ok()).unwrap_or(1).saturating_sub(1))
        .copied()
        .unwrap_or("");
    format!("{} {month} {hm}", iso.get(8..10).unwrap_or("").trim_start_matches('0'))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs you's approvals come first, newest first; the iPad waiting is a card above them, not a row (this Mac is
    /// in), and none when this Mac isn't in itself.
    #[test]
    fn needs_you_lists_the_approvals_and_the_waiting_device_above_them() {
        let board = next_board::FixtureBoard::new().with_approvals();
        let rows = rows(&board);
        let keys: Vec<&str> = rows.iter().map(|r| r.key()).collect();
        assert_eq!(keys, vec![rules::FIXTURE_COMMAND, rules::FIXTURE_READ, rules::FIXTURE_UPGRADE]);
        assert_eq!(rows[0].approval_id(), Some(rules::FIXTURE_COMMAND));
        assert_eq!(rows[0].title, "mac-m4 asks to act as you");
        assert_eq!(rows[1].title, "jamess-macbook-air asks to read as you");
        assert_eq!(rows[2].title, "Upgrade scene 1.2.0 → 1.3.0");
        assert!(super::rows(&next_board::FixtureBoard::new()).is_empty(), "no approvals: no rows");
        assert_eq!(waiting_for_me(&board.devices()).iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), vec!["dev_13"]);
        let mut devices = next_board::FixtureBoard::new().devices();
        for d in devices.iter_mut().filter(|d| d.current) {
            d.state = pb::device::State::STATE_WAITING.into();
        }
        assert!(waiting_for_me(&devices).is_empty(), "this Mac isn't in: it can't let anyone in");
    }

    /// In Needs you: a banner's click picks its card; ↩ approves the picked approval (the owner's check asked first),
    /// E dismisses it once decided, ⌫ denies the read card (nothing asked); the iPad's Let in asks first; the badge
    /// counts the open approvals.
    #[gpui::test]
    fn needs_yous_cards_take_return_delete_and_e(cx: &mut gpui::TestAppContext) {
        use super::super::notify::{Clicked, needs_badge};
        use crate::root::post_writes::tests::{draw, window};
        let (root, cx, fixture, _, _) = window(cx);
        let before = needs_badge(&*fixture.borrow());
        fixture.borrow_mut().approvals = rules::FixtureApprovals::new(next_board::unix_now());
        assert_eq!(needs_badge(&*fixture.borrow()), before + 3, "three open approvals");
        let pick = |row: &str, cx: &mut gpui::VisualTestContext| {
            let row = row.to_string();
            cx.update(|window, cx| root.update(cx, |r, cx| r.banner_clicked(Clicked::Pick(row), window, cx)));
            draw(cx);
        };
        let key = |k: &str, cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| root.update(cx, |r, cx| r.on_key(&gpui::Keystroke::parse(k).unwrap(), window, cx)));
            draw(cx);
        };
        pick(rules::FIXTURE_COMMAND, cx);
        key("enter", cx);
        assert_eq!(fixture.borrow().approvals.decided, vec![(rules::FIXTURE_COMMAND.to_string(), true)]);
        assert_eq!(fixture.borrow().approvals.checks.len(), 1, "the owner's check, first");
        assert_eq!(needs_badge(&*fixture.borrow()), before + 2);
        key("e", cx);
        assert!(fixture.borrow().approvals.kept.get(rules::FIXTURE_COMMAND).is_none(), "dismissed once decided");
        pick(rules::FIXTURE_READ, cx);
        key("backspace", cx);
        assert_eq!(fixture.borrow().approvals.decided.last(), Some(&(rules::FIXTURE_READ.to_string(), false)));
        assert_eq!(fixture.borrow().approvals.checks.len(), 1, "Deny asked nothing");
        // the waiting iPad's card isn't a row: its Let in button does it
        root.update(cx, |r, _| r.let_in_card("dev_13"));
        assert_eq!(fixture.borrow().approvals.devices_done, vec![("dev_13".to_string(), true)]);
        assert_eq!(fixture.borrow().approvals.checks.last().map(String::as_str), Some("let James's iPad in"));
        // the upgrade card can't be approved here: ↩ says why on the status line and nothing's decided
        pick(rules::FIXTURE_UPGRADE, cx);
        key("enter", cx);
        assert_eq!(root.read_with(cx, |r, _| r.status.clone()), rules::IN_THE_APP);
        assert_eq!(fixture.borrow().approvals.decided.len(), 2);
    }

    /// An approval's end in this Mac's time zone: its time the same day, "tomorrow" the next, else its day and month.
    #[test]
    fn until_is_in_this_macs_time_zone() {
        let now = 1_763_060_000; // 2025-11-13 18:53:20 UTC
        let local = |t: i64| t + tz_offset(t);
        let hm = |t: i64| {
            let s = local(t).rem_euclid(86_400);
            format!("{:02}:{:02}", s / 3600, s % 3600 / 60)
        };
        let start_of_day = now - local(now).rem_euclid(86_400);
        assert_eq!(until(start_of_day + 3600, now), hm(start_of_day + 3600), "the same day: its time");
        assert_eq!(until(start_of_day + 86_400 + 60, now), format!("tomorrow {}", hm(start_of_day + 86_400 + 60)));
        assert!(until(start_of_day + 3 * 86_400, now).ends_with(&hm(start_of_day + 3 * 86_400)));
        assert!(until(start_of_day + 3 * 86_400, now).contains(" Nov "), "its day and month");
    }

    /// VoiceOver reaches each card and its buttons (loupe: "VoiceOver reaching Approve and Deny"), and a press on one is
    /// its click.
    #[gpui::test]
    fn voiceover_reaches_the_cards_and_presses_their_buttons(cx: &mut gpui::TestAppContext) {
        use crate::root::post_writes::tests::{draw, window};
        use next_ui::a11y::Screen as _;
        let (root, cx, fixture, _, _) = window(cx);
        // the window's tree has Root's nodes once Root is one of its screens, as the app adds it (main.rs)
        cx.update(|_, cx| next_ui::a11y::add_screen(cx, &root));
        fixture.borrow_mut().approvals = rules::FixtureApprovals::new(next_board::unix_now());
        cx.update(|window, cx| root.update(cx, |r, cx| r.open_banner(Open::NeedsYou, window, cx)));
        draw(cx);
        let window_id = root.read_with(cx, |r, _| r.window_id);
        let nodes = cx.update(|_, cx| next_ui::a11y::nodes(cx, window_id));
        let has = |ident: &str| nodes.iter().any(|(_, n)| n.author_id() == Some(ident));
        assert!(has("approval-approve-apr_12") && has("approval-deny-apr_12"), "Approve and Deny, for VoiceOver");
        assert!(has("device-card-let-in-dev_13") && has("device-card-not-mine-dev_13"), "the iPad's Let in and Not mine…");
        assert!(!has("approval-approve-apr_14"), "the upgrade card has no Approve here");
        let card = nodes.iter().find(|(_, n)| n.author_id() == Some("approval-card-apr_12")).map(|(_, n)| n.clone()).expect("the card");
        assert_eq!(card.role(), Role::Group);
        assert!(card.label().is_some_and(|l| l.starts_with("mac-m4 asks to act as you, ") && l.contains("left: pm post")), "{:?}", card.label());
        // a press on Approve: as its click
        let slot = root.read_with(cx, |r, _| r.card_slots.iter().position(|(_, k)| k == rules::FIXTURE_COMMAND)).expect("its slot");
        let req = next_ui::accesskit::ActionRequest {
            action: A11yAction::Click,
            target_tree: next_ui::accesskit::TreeId::ROOT,
            target_node: NodeId(A_CARD0 + slot as u64 * 10 + P_FIRST),
            data: None,
        };
        assert!(root.update(cx, |r, cx| r.act(&req, cx)));
        assert_eq!(fixture.borrow().approvals.decided, vec![(rules::FIXTURE_COMMAND.to_string(), true)]);
    }

    /// Not mine's words are Swift's: the iPad has its own sign-in, so it's Remove and Sign Out.
    #[test]
    fn not_mines_confirmation_says_what_it_does() {
        let mut devices = next_board::FixtureBoard::new().devices();
        let ipad = devices.iter().find(|d| d.id == "dev_13").unwrap().clone();
        assert_eq!(next_board::account::remove_title(&ipad, &devices), "Remove");
        assert_eq!(next_board::account::removing(&ipad, &devices), "James's iPad comes off your list. If it's yours, it shows again when its app next starts.");
        let mut with_app = serde_json::to_value(&ipad).unwrap();
        with_app["app"] = serde_json::json!({"id": "app_7"});
        let ipad: pb::Device = serde_json::from_value(with_app).unwrap();
        devices.retain(|d| d.id != "dev_13");
        devices.push(ipad.clone());
        assert_eq!(next_board::account::remove_title(&ipad, &devices), "Remove and Sign Out");
    }
}
