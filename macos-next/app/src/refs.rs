//! Open a Reference… (⌥⌘L, keys.toml's `task.references`; the Mac app's RefSelection and KeyPicker): the references of
//! what has the keys, in a picker over the window. Type to find one, ↑↓ (⌃N ⌃P) and ↩, or a row's number with nothing
//! typed; Esc closes it and gives the keys back.
//!
//! What it lists, as the Mac app does: a thread-list row names its thread, then its channel; the open thread's header
//! (the posts with none selected, or the reply box) names its channel; a selected post names its author, its machine
//! and its tasks. A machine opens the Machines panel at it; a task its card, and a person or an agent their profile, in a
//! panel beside the thread. The sidebar's (you, from its foot) needs profiles: the status says so
//! and no picker opens.
//!
//! A child module of root.rs, so it reaches the window's own fields.

use gpui::{AnyElement, Context, Focusable, FontWeight, Rgba, Window, div, prelude::*, px};
use next_reply::looks;
use next_theme::tokens::{MONO, Radius, Space, TypeStyle, alpha, pt};
use next_theme::palette;
use next_ui::accesskit::{Action as A11yAction, Node, NodeId, Role};
use next_ui::track;

use super::{Area, Root};

/// the picker's node ids: 60_000 to 60_999
pub const A_REFS: u64 = 60_000;
pub const A_REFS_FIELD: u64 = 60_001;
/// its rows: A_REFS_ROW0 + the row's place (up to 30)
pub const A_REFS_ROW0: u64 = 60_010;

/// What a reference opens.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Thread(String),
    Channel(String),
    /// a machine, by its name: the Machines panel, at it
    Machine(String),
    /// a person or an agent, by their id: their profile, in a panel beside the thread
    Member(String),
    /// a task, by its key: its card, in a panel beside the thread
    Task(String),
    /// the extensions manager, at this one's page (its id) if it names one
    Extension(Option<String>),
}

/// The SF Symbol a reference's kind shows (RefTarget's symbols)
fn symbol_of(t: &Target) -> &'static str {
    match t {
        Target::Thread(_) => "text.bubble",
        Target::Channel(_) => crate::sidebar::CHANNEL_ICON,
        Target::Machine(_) => "desktopcomputer",
        Target::Member(_) => "person",
        Target::Task(_) => "checklist",
        Target::Extension(_) => "puzzlepiece.extension",
    }
}

/// One reference: its words, and what it opens.
#[derive(Clone, Debug, PartialEq)]
pub struct Ref {
    pub title: String,
    pub target: Target,
}

impl Ref {
    pub fn kind(&self) -> &'static str {
        match self.target {
            Target::Thread(_) => "Channel",
            Target::Channel(_) => "Channel",
            Target::Machine(_) => "Machine",
            Target::Member(_) => "Profile",
            Target::Task(_) => "Task",
            Target::Extension(_) => "Extension",
        }
    }

    /// Why Next can't open it yet, if it can't: its row says so, and picking it leaves the picker up.
    pub fn why_not(&self) -> Option<&'static str> {
        match self.target {
            _ => None,
        }
    }
}

/// Where the references come from (the Mac app's RefSelection levels).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Level {
    /// a thread-list row
    Row,
    /// the open thread's header
    Header,
    /// a selected post
    Post,
}

/// The picker while it's up: whose references, what's typed, the row it's on.
#[derive(Clone, Debug, PartialEq)]
pub struct Refs {
    pub title: String,
    pub level: Level,
    pub targets: Vec<Ref>,
    pub query: String,
    pub at: usize,
    /// the reply box had the keys: Esc gives them back to it
    pub typing: bool,
}

impl Refs {
    /// The rows for what's typed: (the row's number, the reference), its words matching each typed word.
    pub fn rows(&self) -> Vec<(usize, &Ref)> {
        let words: Vec<String> = self.query.split_whitespace().map(str::to_lowercase).collect();
        self.targets
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                let hay = format!("{} {}", r.title, r.kind()).to_lowercase();
                words.iter().all(|w| hay.contains(w.as_str()))
            })
            .map(|(i, r)| (i + 1, r))
            .collect()
    }
}

impl Root {
    /// The references of what has the keys now. Err: why there are none Next can open.
    pub fn references(&self, window: &Window, cx: &gpui::App) -> Result<Refs, String> {
        let typing = self.reply.focus_handle(cx).is_focused(window);
        let none = || "Nothing with the keys names a channel".to_string();
        if self.shows_view() {
            return Err(none());
        }
        match self.area {
            Area::Sidebar => Err("The sidebar's references (you, from its foot) need profiles, which Next doesn't have yet".into()),
            Area::List => {
                let thread = self.current_thread().ok_or_else(none)?;
                let title = self.thread_title(&thread).unwrap_or_else(|| thread.clone());
                let mut targets = vec![Ref { title: title.clone(), target: Target::Thread(thread.clone()) }];
                targets.extend(self.channel_ref(&thread));
                Ok(Refs { title, level: Level::Row, targets, query: String::new(), at: 0, typing })
            }
            Area::Thread => {
                if self.panels.picking() || self.panels.focused_view(cx).is_some() {
                    return Err(none());
                }
                let thread = self.current_thread().ok_or_else(none)?;
                if let Some(ix) = self.post_ix.filter(|_| !typing) {
                    return self.post_references(&thread, ix).ok_or_else(none).map(|(title, targets)| Refs {
                        title,
                        level: Level::Post,
                        targets,
                        query: String::new(),
                        at: 0,
                        typing,
                    });
                }
                let title = self.thread_title(&thread).unwrap_or_else(|| thread.clone());
                let targets: Vec<Ref> = self.channel_ref(&thread).into_iter().collect();
                if targets.is_empty() {
                    return Err(none());
                }
                Ok(Refs { title, level: Level::Header, targets, query: String::new(), at: 0, typing })
            }
        }
    }

    /// A post's references (RefTargets.post): who wrote it, the machine it came from, its tasks. Its title: "Loupe's
    /// post".
    fn post_references(&self, thread: &str, ix: usize) -> Option<(String, Vec<Ref>)> {
        let b = self.board.borrow();
        let post = b.posts(thread).get(ix)?.clone();
        drop(b);
        let mut targets = vec![];
        let author = post.author.as_option();
        let name = author.map(|a| a.name.clone()).unwrap_or_default();
        if let Some(a) = author.filter(|a| !a.id.is_empty()) {
            targets.push(Ref { title: name.clone(), target: Target::Member(a.id.clone()) });
        }
        if let Some(m) = post.machine.as_option().map(|m| m.name.clone()).filter(|m| !m.is_empty()) {
            targets.push(Ref { title: m.clone(), target: Target::Machine(m) });
        }
        for t in &post.tasks {
            targets.push(Ref { title: t.name.clone(), target: Target::Task(t.name.clone()) });
        }
        let mut seen = std::collections::HashSet::new();
        targets.retain(|r| seen.insert(format!("{:?}", r.target)));
        let title = if name.is_empty() { "A post".to_string() } else { format!("{name}'s post") };
        (!targets.is_empty()).then_some((title, targets))
    }

    /// The channel open here (Next's `thread`: VEL-186), as a reference: its name, or a DM's people.
    fn channel_ref(&self, thread: &str) -> Option<Ref> {
        let c = self.board.borrow().channel(thread)?;
        Some(Ref { title: next_board::title(&c), target: Target::Channel(c.id.clone()) })
    }

    /// ⌥⌘L: the picker for what has the keys, its field with them; else the status says why not.
    pub(super) fn open_references(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // the Workflows editor's Filter, in a panel or the window's place: the menu of the field its cursor's on, over the
        // editor (each says no unless its Filter has the keys)
        let panel = match self.panels.focused_panel() {
            Some(super::panels::Panel::Workflows(v)) => Some(v.clone()),
            _ => None,
        };
        for v in panel.into_iter().chain(self.workflows.clone()) {
            if v.update(cx, |v, cx| v.open_references(window, cx)) {
                self.status.clear();
                return true;
            }
        }
        match self.references(window, cx) {
            Ok(refs) => {
                self.refs = Some(refs);
                window.focus(&self.focus);
                self.status.clear();
                true
            }
            Err(why) => {
                self.status = why;
                false
            }
        }
    }

    /// Closes the picker; the keys go back where they were (the reply box, if it had them).
    pub fn close_references(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(r) = self.refs.take()
            && r.typing
        {
            self.reply.update(cx, |b, cx| b.focus(cx));
            return;
        }
        window.focus(&self.focus);
    }

    /// Opens a reference: a thread where it is, with the keys in its posts; a channel with no thread open, the keys in
    /// its list.
    pub fn open_reference(&mut self, r: &Ref, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(why) = r.why_not() {
            self.status = format!("{}: {why}", r.title);
            cx.notify();
            return;
        }
        self.refs = None;
        match &r.target {
            // dd-tasks: their profile in a panel beside the thread (task_panels.rs)
            Target::Member(who) => {
                self.open_profile_panel(who, window, cx);
                return;
            }
            // dd-tasks: its card in a panel beside the thread (task_panels.rs), with the keys
            Target::Task(task) => {
                self.open_item_panel(task, window, cx);
                return;
            }
            Target::Machine(name) => {
                self.open_side_panel(super::sidebar::SidePanel::Machines, window, cx);
                if let Some(super::panels::Panel::Machines(v)) = self.panels.focused_panel() {
                    let v = v.clone();
                    v.update(cx, |v, cx| v.point_at(name, cx));
                }
                cx.notify();
                return;
            }
            Target::Extension(id) => {
                self.open_side_panel(super::sidebar::SidePanel::Extensions, window, cx);
                if let (Some(super::panels::Panel::Extensions(v)), Some(id)) = (self.panels.focused_panel(), id) {
                    let v = v.clone();
                    if !v.update(cx, |v, cx| v.point_at(id, cx)) {
                        self.status = format!("{id} isn't in this workspace");
                    }
                }
                cx.notify();
                return;
            }
            Target::Thread(id) => {
                match self.items.iter().position(|i| i.thread.as_deref() == Some(id.as_str())) {
                    Some(ix) => self.open_item(ix),
                    None => self.open_thread_by_id(id),
                }
                self.area = Area::Thread;
            }
            Target::Channel(id) => {
                self.open_channel_by_id(id);
                self.area = Area::Thread;
            }
        }
        window.focus(&self.focus);
        cx.notify();
    }

    /// A key while the picker is up: all of them are its (it's over the window), but ⌘ keys go on to the window.
    pub(super) fn references_key(&mut self, ks: &gpui::Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(mut refs) = self.refs.clone() else { return false };
        let plain = ks.modifiers.number_of_modifiers() == 0 || (ks.modifiers.shift && ks.modifiers.number_of_modifiers() == 1);
        let ctrl_only = ks.modifiers.control && ks.modifiers.number_of_modifiers() == 1;
        let rows: Vec<(usize, Ref)> = refs.rows().into_iter().map(|(n, r)| (n, r.clone())).collect();
        let n = rows.len().max(1);
        match ks.key.as_str() {
            "down" if plain => refs.at = (refs.at + 1) % n,
            "n" if ctrl_only => refs.at = (refs.at + 1) % n,
            "up" if plain => refs.at = (refs.at + n - 1) % n,
            "p" if ctrl_only => refs.at = (refs.at + n - 1) % n,
            "enter" if plain => {
                if let Some((_, r)) = rows.get(refs.at) {
                    self.open_reference(r, window, cx);
                }
                return true;
            }
            "escape" if plain => {
                self.close_references(window, cx);
                cx.notify();
                return true;
            }
            "backspace" if plain => {
                refs.query.pop();
                refs.at = 0;
            }
            _ if plain => {
                let typed = ks.key_char.clone().unwrap_or_else(|| match ks.key.chars().count() {
                    1 if ks.modifiers.shift => ks.key.to_uppercase(),
                    1 => ks.key.clone(),
                    _ => String::new(),
                });
                // a digit with nothing typed picks that row
                if refs.query.is_empty()
                    && let Some(d) = typed.parse::<usize>().ok().filter(|d| (1..=9).contains(d))
                {
                    if let Some((_, r)) = rows.iter().find(|(num, _)| *num == d) {
                        self.open_reference(&r.clone(), window, cx);
                    }
                    return true;
                }
                if typed.is_empty() || typed.chars().any(char::is_control) {
                    return true;
                }
                refs.query.push_str(&typed);
                refs.at = 0;
            }
            // ⌘ keys are the window's
            _ if ks.modifiers.platform => return false,
            _ => return true,
        }
        self.refs = Some(refs);
        cx.notify();
        true
    }

    /// The picker over the window, while it's up: SelectionRefPicker's KeyPicker (RefSelection.swift:130,
    /// KeyPicker.swift:147): "X refers to…", the field with its magnifier, then a row each, numbered while nothing's typed.
    pub(super) fn references_element(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let refs = self.refs.as_ref()?;
        let p = palette(cx).clone();
        let rows = refs.rows();
        let faint = Rgba { a: 0.05, ..p.text };
        let list = rows.iter().enumerate().map(|(pos, (num, r))| {
            let on = pos == refs.at;
            let why = r.why_not();
            let r = (*r).clone();
            div()
                .id(("ref-row", pos))
                .relative()
                .flex()
                .items_center()
                .gap(pt(Space::S))
                .px(pt(Space::S))
                .min_h(pt(30.))
                .rounded(pt(Radius::CHIP))
                .cursor_pointer()
                .border_1()
                .when(on, |d| d.bg(alpha(p.accent, 0.22)).border_color(alpha(p.accent, 0.6)))
                .when(!on, |d| d.bg(faint).border_color(gpui::transparent_black()))
                .when(why.is_some(), |d| d.opacity(0.5))
                .child(track(&self.rects, A_REFS_ROW0 + pos as u64))
                // its number while nothing's typed (1 to 9), on a faint badge
                .when(refs.query.is_empty() && *num <= 9, |d| {
                    d.child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(pt(18.))
                            .rounded(pt(4.))
                            .bg(Rgba { a: 0.08, ..p.text })
                            .font_family(MONO)
                            .text_size(TypeStyle::Caption.rems())
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.dim)
                            .child(num.to_string()),
                    )
                })
                .child(div().w(pt(18.)).flex().flex_none().justify_center().child(next_reply::icons::symbol(symbol_of(&r.target), TypeStyle::Body.size(), p.text)))
                .child(div().flex_1().min_w_0().truncate().child(r.title.clone()))
                .when_some(why, |d, why| {
                    d.child(div().flex_none().text_size(TypeStyle::Caption.rems()).font_weight(FontWeight::MEDIUM).text_color(looks::tertiary(&p)).child(why))
                })
                .on_click(cx.listener(move |root, _, window, cx| root.open_reference(&r, window, cx)))
        });
        let field = div()
            .relative()
            .flex()
            .items_center()
            .gap(pt(Space::S))
            .px(pt(Space::S))
            .h(pt(30.))
            .rounded(pt(Radius::CHIP))
            .bg(faint)
            .child(track(&self.rects, A_REFS_FIELD))
            .child(next_reply::icons::symbol("magnifyingglass", TypeStyle::Body.size(), looks::tertiary(&p)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .when(!refs.query.is_empty(), |d| d.child(div().min_w_0().truncate().child(refs.query.clone())))
                    // the caret where the words end, as a field with the keys shows it
                    .child(div().flex_none().w(px(2.)).h(pt(TypeStyle::Body.size() + 2.)).bg(p.highlight))
                    .when(refs.query.is_empty(), |d| d.child(div().text_color(looks::prompt(&p)).child("Find a reference"))),
            );
        let sheet = super::sheets::sheet_card(&p)
            .w(pt(460.))
            .p(pt(Space::XL))
            .items_center()
            .gap(pt(Space::M))
            .child(track(&self.rects, A_REFS))
            .child(div().text_size(TypeStyle::Headline.rems()).font_weight(FontWeight::SEMIBOLD).child(format!("{} refers to\u{2026}", refs.title)))
            .child(
                div()
                    .w_full()
                    .max_w(pt(320.))
                    .flex()
                    .flex_col()
                    .gap(pt(Space::XS))
                    .child(field)
                    .children(list)
                    .when(rows.is_empty(), |d| d.child(div().px(pt(Space::S)).text_color(p.dim).child("No reference has those words"))),
            );
        Some(super::sheets::over_window(&p, sheet).into_any_element())
    }

    /// The picker's nodes, while it's up: a dialog named for whose references they are, its field (with the focus) and
    /// its rows.
    pub(super) fn references_nodes(&self, nodes: &mut Vec<(NodeId, Node)>) -> Option<(NodeId, NodeId)> {
        let refs = self.refs.as_ref()?;
        let rects = self.rects.borrow();
        let mut kids = vec![];
        let mut field = Node::new(Role::SearchInput);
        field.set_label("Find a reference");
        field.set_value(refs.query.clone());
        if let Some(b) = rects.get(&A_REFS_FIELD) {
            field.set_bounds(next_ui::arect(*b));
        }
        nodes.push((NodeId(A_REFS_FIELD), field));
        kids.push(NodeId(A_REFS_FIELD));
        for (pos, (num, r)) in refs.rows().into_iter().enumerate().take(30) {
            let id = A_REFS_ROW0 + pos as u64;
            let mut row = Node::new(Role::ListItem);
            row.set_label(match r.why_not() {
                Some(why) => format!("{num} {}, {}: {why}", r.title, r.kind()),
                None => format!("{num} {}, {}", r.title, r.kind()),
            });
            row.set_selected(pos == refs.at);
            row.add_action(A11yAction::Click);
            if let Some(b) = rects.get(&id) {
                row.set_bounds(next_ui::arect(*b));
            }
            nodes.push((NodeId(id), row));
            kids.push(NodeId(id));
        }
        let mut dialog = Node::new(Role::Dialog);
        dialog.set_label(format!("Open a Reference: {}", refs.title));
        if let Some(b) = rects.get(&A_REFS) {
            dialog.set_bounds(next_ui::arect(*b));
        }
        dialog.set_children(kids);
        nodes.push((NodeId(A_REFS), dialog));
        Some((NodeId(A_REFS), NodeId(A_REFS_FIELD)))
    }

    /// A click from the tree on one of the picker's rows: true if it was one.
    pub(super) fn references_click(&mut self, node: u64) -> bool {
        let Some(refs) = self.refs.as_ref() else { return false };
        if !(A_REFS_ROW0..A_REFS_ROW0 + 30).contains(&node) {
            return false;
        }
        let Some(r) = refs.rows().get((node - A_REFS_ROW0) as usize).map(|(_, r)| (*r).clone()) else { return false };
        // opening moves the keys: it waits for the window (the next frame), as a panel's act does
        self.refs_deferred = Some(r);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refs(query: &str) -> Refs {
        Refs {
            title: "Relay".into(),
            level: Level::Row,
            targets: vec![
                Ref { title: "Relay".into(), target: Target::Thread("ch_160".into()) },
                Ref { title: "planning".into(), target: Target::Channel("ch_31002".into()) },
            ],
            query: query.into(),
            at: 0,
            typing: false,
        }
    }

    #[test]
    fn the_rows_find_by_what_is_typed_and_keep_their_numbers() {
        let titles = |q: &str| refs(q).rows().into_iter().map(|(n, r)| (n, r.title.clone())).collect::<Vec<_>>();
        assert_eq!(titles(""), [(1, "Relay".to_string()), (2, "#planning".to_string())]);
        assert_eq!(titles("plan"), [(2, "#planning".to_string())], "its number stays 2");
        assert_eq!(titles("channel"), [(2, "#planning".to_string())], "its kind is found too");
        assert!(titles("nothing").is_empty());
    }
}
