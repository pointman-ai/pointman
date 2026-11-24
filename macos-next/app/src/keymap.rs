//! Keyboard Shortcuts (⌘/, and ? in the thread list or on a post; the Mac app's KeyMapSheet): every key and what it
//! does, by group in keys.toml's order, yours where you've changed them, with Writing after the posts' keys. A sheet over
//! the window in columns; Esc (or Done) closes it, ↩ (Change Keys…) opens Settings.
//!
//! A child module of root.rs, so it reaches the window's own fields.

use gpui::{AnyElement, Context, FontWeight, Window, div, prelude::*, px, rems};
use next_actions::Keys;
use next_reply::looks;
use next_theme::tokens::{MONO, Radius, TypeStyle, pt};
use next_theme::palette;
use next_ui::accesskit::{Action as A11yAction, Node, NodeId, Role};
use next_ui::track;

use super::Root;

/// the sheet's node ids: 62_000 to 62_999
pub const A_KEYMAP: u64 = 62_000;
pub const A_KEYMAP_DONE: u64 = 62_001;
pub const A_KEYMAP_CHANGE: u64 = 62_002;
/// a group: A_KEYMAP_GROUP0 + its place (up to 60)
pub const A_KEYMAP_GROUP0: u64 = 62_010;

/// One line: the ways to press it, and what it does.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub id: String,
    pub keys: Vec<String>,
    pub what: String,
}

fn line(id: &str, keys: &[&str], what: &str) -> Line {
    Line { id: id.into(), keys: keys.iter().map(|k| k.to_string()).collect(), what: what.into() }
}

/// The keys that aren't keys.toml's actions, by the group they go with (KeyMapSheet.fixed).
fn fixed(group: &str) -> Vec<Line> {
    match group {
        "sidebar" => vec![line("sidebar.arrows", &["↑↓"], "Move through it")],
        "list" => vec![line("list.arrows", &["↑↓"], "Move through the threads")],
        "post" => vec![
            line("post.tab", &["⇧⇥"], "From the reply box: select the newest post"),
            // VEL-177: a side thread's posts take the thread's keys, but Esc, one level up (loupe, thread 1018 [75361])
            line("post.side_escape", &["⎋"], "In a side thread: back to its post (i types)"),
            // VEL-158: a decision's keys, the card's own (decide_keys.rs), as A and N are a permission card's
            line("post.decision_pick", &["1–9"], "On a decision: pick that option"),
            line("post.decision_send", &["↩"], "On a decision: send the option picked"),
            line("post.decision_let_go", &["⎋"], "On a decision: let go of the option picked"),
            line("post.permission", &["A", "N"], "On a permission: Approve, Not now"),
        ],
        _ => vec![],
    }
}

/// The reply box's own keys (KeyMapSheet.writing).
fn writing() -> Vec<Line> {
    vec![
        line("send", &["↩"], "Send"),
        line("newline", &["⌥↩", "⇧↩"], "New line"),
        line("mention", &["@"], "Mention someone: ↑↓ to pick, ⇥ or ↩ to take"),
        line("edit", &["↑"], "In an empty box: edit your last post"),
        line("back", &["⎋"], "To the posts, none picked yet (k or ↑: the newest); the draft stays"),
    ]
}

/// Each group's lines, in keys.toml's order (its first action's place), with Writing after the posts' keys. An action
/// with no key isn't listed.
pub fn groups(keys: &Keys) -> Vec<(String, Vec<Line>)> {
    let mut order: Vec<String> = vec![];
    for a in keys.actions_here() {
        if !order.iter().any(|g| g == a.group()) {
            order.push(a.group().to_string());
        }
    }
    let mut out = vec![];
    for g in order {
        let mut lines = fixed(&g);
        for a in keys.actions_here().filter(|a| a.group() == g) {
            let k: Vec<String> = keys.keys(&a.id).iter().map(|t| t.symbol()).collect();
            if k.is_empty() {
                continue;
            }
            let what = if a.id == "post.react" { format!("{}, then 1–6", a.name) } else { a.name.clone() };
            lines.push(Line { id: a.id.clone(), keys: k, what });
        }
        if !lines.is_empty() {
            out.push((next_settings::rows::group_name(&g), lines));
        }
        if g == "post" {
            out.push(("Writing".into(), writing()));
        }
    }
    out
}

/// The groups in `count` columns of about the same length, in order (KeyMapSheet.columns).
pub fn columns(groups: &[(String, Vec<Line>)], count: usize) -> Vec<Vec<usize>> {
    let total: usize = groups.iter().map(|g| g.1.len() + 2).sum();
    let per = total.div_ceil(count.max(1));
    let mut out: Vec<Vec<usize>> = vec![vec![]];
    let mut rows = 0;
    for (i, g) in groups.iter().enumerate() {
        if rows >= per * out.len() && out.len() < count {
            out.push(vec![]);
        }
        out.last_mut().unwrap().push(i);
        rows += g.1.len() + 2;
    }
    out
}

impl Root {
    /// ⌘/ (or ?): the sheet over the window.
    pub(super) fn open_keymap(&mut self, window: &mut Window) -> bool {
        self.keymap = true;
        self.refs = None;
        window.focus(&self.focus);
        true
    }

    /// A key while the sheet is up: Esc closes it, ↩ opens Settings; ⌘ keys go on to the window, the rest stop here.
    pub(super) fn keymap_key(&mut self, ks: &gpui::Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let plain = ks.modifiers.number_of_modifiers() == 0;
        match ks.key.as_str() {
            "escape" if plain => self.keymap = false,
            "enter" if plain => {
                self.keymap = false;
                self.run("settings.open", window, cx);
            }
            _ if ks.modifiers.platform => return false,
            _ => return true,
        }
        cx.notify();
        true
    }

    /// The sheet over the window, while it's up: in 4, 3 or 2 columns as the window allows.
    pub(super) fn keymap_element(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.keymap {
            return None;
        }
        let p = palette(cx).clone();
        let groups = groups(&self.keys);
        let width = f32::from(window.viewport_size().width) / f32::from(window.rem_size());
        let count = if width >= 74. { 4 } else if width >= 56. { 3 } else { 2 };
        // a cap each way of pressing it: mono callout, semibold, on 14% grey at r5 (JumpSheet.swift:466)
        let cap = |k: &str| {
            div()
                .px(pt(6.))
                .py(pt(2.))
                .rounded(pt(5.))
                .bg(looks::secondary(&p, 0.14))
                .font_family(MONO)
                .text_size(TypeStyle::Callout.rems())
                .font_weight(FontWeight::SEMIBOLD)
                .child(k.to_string())
        };
        let mut cols = div().flex().gap(pt(28.)).items_start();
        for col in columns(&groups, count) {
            let mut c = div().flex_1().min_w_0().flex().flex_col().gap(pt(16.));
            for i in col {
                let (title, lines) = &groups[i];
                let mut g = div().relative().flex().flex_col().gap(pt(6.)).child(track(&self.rects, A_KEYMAP_GROUP0 + i as u64));
                g = g.child(div().text_size(TypeStyle::Headline.rems()).font_weight(FontWeight::SEMIBOLD).child(title.clone()));
                // the words wrap inside their column, as KeyMapSheet's .fixedSize(horizontal: false, vertical: true):
                // min_w_0, or a flex item is never narrower than its words on one line and runs into the next column.
                // The keys sit on the words' first line (HStack(alignment: .firstTextBaseline)): GPUI's items_baseline has
                // no text baselines and lines up bottoms, so the words start as low as a cap's text, 2 pt below its top
                for l in lines {
                    g = g.child(
                        div()
                            .debug_selector(|| format!("keymap-line-{}", l.id))
                            .min_w_0()
                            .flex()
                            .items_start()
                            .gap(pt(10.))
                            .child(div().w(pt(118.)).flex_none().flex().flex_wrap().gap(pt(4.)).children(l.keys.iter().map(|k| cap(k))))
                            .child(
                                div()
                                    .debug_selector(|| format!("keymap-what-{}", l.id))
                                    .flex_1()
                                    .min_w_0()
                                    .pt(pt(2.))
                                    .text_size(TypeStyle::Callout.rems())
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.dim)
                                    .child(l.what.clone()),
                            ),
                    );
                }
                c = c.child(g);
            }
            cols = cols.child(c);
        }
        // Done: a plain push button; Change Keys…: the default one, filled as Tokens.swift's inkButton
        let button = |id: &'static str, node: u64, label: &'static str, primary: bool| {
            div()
                .id(id)
                .relative()
                .px(pt(10.))
                .py(pt(3.))
                .rounded(pt(Radius::CHIP))
                .text_size(TypeStyle::Body.rems())
                .cursor_pointer()
                .bg(if primary { p.highlight } else { looks::control_fill(&p) })
                .text_color(if primary { p.top } else { p.text })
                .child(track(&self.rects, node))
                .child(label)
        };
        // as tall as its keys, up to 860 pt and the window less 60 (KeyMapSheet's maxHeight, from MainWindow's room)
        let tallest = (f32::from(window.viewport_size().height) - 60.).clamp(360., 860.);
        let sheet = super::sheets::sheet_card(&p)
            .id("keymap")
            .w(rems((width - 3.).clamp(36., 77.)))
            .max_h(px(tallest))
            .p(pt(22.))
            .gap(pt(14.))
            .child(track(&self.rects, A_KEYMAP))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(div().flex_1().text_size(TypeStyle::Title2.rems()).font_weight(FontWeight::BOLD).child("Keyboard shortcuts"))
                    .child(button("keymap-done", A_KEYMAP_DONE, "Done", false).on_click(cx.listener(|r, _, _, cx| {
                        r.keymap = false;
                        cx.notify();
                    }))),
            )
            .child(div().id("keymap-cols").flex_1().min_h_0().overflow_y_scroll().child(cols))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(div().flex_1().text_size(TypeStyle::Callout.rems()).font_weight(FontWeight::MEDIUM).text_color(p.dim).child("Every one of these is yours to change, in Settings › Keys."))
                    .child(button("keymap-change", A_KEYMAP_CHANGE, "Change Keys…", true).on_click(cx.listener(|r, _, window, cx| {
                        r.keymap = false;
                        r.run("settings.open", window, cx);
                        cx.notify();
                    }))),
            );
        Some(super::sheets::over_window(&p, sheet).into_any_element())
    }

    /// The sheet's nodes, while it's up: a dialog, a group each (its keys and words as its description), its buttons.
    pub(super) fn keymap_nodes(&self, nodes: &mut Vec<(NodeId, Node)>) -> Option<NodeId> {
        if !self.keymap {
            return None;
        }
        let rects = self.rects.borrow();
        let mut kids = vec![];
        for (i, (title, lines)) in groups(&self.keys).into_iter().enumerate().take(60) {
            let id = A_KEYMAP_GROUP0 + i as u64;
            let Some(b) = rects.get(&id) else { continue };
            let mut g = Node::new(Role::Group);
            g.set_label(title);
            g.set_description(lines.iter().map(|l| format!("{} {}", l.keys.join(" or "), l.what)).collect::<Vec<_>>().join("; "));
            g.set_bounds(next_ui::arect(*b));
            nodes.push((NodeId(id), g));
            kids.push(NodeId(id));
        }
        for (id, label) in [(A_KEYMAP_DONE, "Done"), (A_KEYMAP_CHANGE, "Change Keys…")] {
            let Some(b) = rects.get(&id) else { continue };
            let mut n = Node::new(Role::Button);
            n.set_label(label);
            n.add_action(A11yAction::Click);
            n.set_bounds(next_ui::arect(*b));
            nodes.push((NodeId(id), n));
            kids.push(NodeId(id));
        }
        let mut dialog = Node::new(Role::Dialog);
        dialog.set_label("Keyboard shortcuts");
        dialog.set_author_id("keymap-sheet");
        if let Some(b) = rects.get(&A_KEYMAP) {
            dialog.set_bounds(next_ui::arect(*b));
        }
        dialog.set_children(kids);
        nodes.push((NodeId(A_KEYMAP), dialog));
        Some(NodeId(A_KEYMAP))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_by_group_with_writing_after_the_posts() {
        let keys = Keys::builtin();
        let g = groups(&keys);
        let names: Vec<&str> = g.iter().map(|(n, _)| n.as_str()).collect();
        let post = names.iter().position(|n| *n == "On a Selected Post").expect("the posts' keys");
        assert_eq!(names[post + 1], "Writing");
        let list = g.iter().find(|(n, _)| n == "In the Thread List").unwrap();
        assert_eq!(list.1[0], line("list.arrows", &["↑↓"], "Move through the threads"), "the fixed keys first");
        let go = g.iter().find(|(n, _)| n == "Go").unwrap();
        let jump = go.1.iter().find(|l| l.id == "go.jump").unwrap();
        assert_eq!((jump.keys.clone(), jump.what.as_str()), (vec!["⌘K".to_string(), "⌘P".to_string()], "Jump To"));
        assert!(g.iter().all(|(_, lines)| lines.iter().all(|l| !l.keys.is_empty())), "no line without a key");
    }

    #[test]
    fn yours_where_you_changed_them() {
        let mut keys = Keys::builtin();
        let mine: std::collections::HashMap<String, Vec<String>> = [("go.jump".to_string(), vec!["ctrl+cmd+j".to_string()])].into();
        keys.adopt(&mine);
        let g = groups(&keys);
        let jump = g.iter().flat_map(|(_, l)| l.iter()).find(|l| l.id == "go.jump").unwrap();
        assert_eq!(jump.keys, ["⌃⌘J"]);
    }

    #[test]
    fn columns_of_about_the_same_length_in_order() {
        let g: Vec<(String, Vec<Line>)> = (0..6).map(|i| (format!("g{i}"), vec![line("x", &["x"], "x"); 4])).collect();
        assert_eq!(columns(&g, 3), [vec![0, 1], vec![2, 3], vec![4, 5]]);
        assert_eq!(columns(&g, 2), [vec![0, 1, 2], vec![3, 4, 5]]);
        assert_eq!(columns(&g[..1], 4), [vec![0]], "never an empty column");
    }
}
