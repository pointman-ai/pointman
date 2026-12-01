//! EXT-197: the picker for an extension's command (next-board's machine_pick.rs), as the iPhone's MachinePickSheet in
//! macOS's sheet: its title (`/browser test`), a field for each value it can't run without (labelled in words, the typed
//! ones filled in, several lines where it takes them), the other words typed when there are some, the machines when one
//! needs choosing (online first, the others greyed with
//! why; ↑↓ pick), then Cancel (Esc) and Run (↩, or ⌘↩ in a field of several lines) at the bottom right. Run sends the
//! whole line from the reply box it was typed in and keeps the machine for that verb on this Mac.
//!
//! A child module of root.rs, so it reaches the window's own fields.

use gpui::{AppContext, Context, Focusable, WeakEntity, Window};
use next_board::machine_pick::MachinePick;
use next_reply::ReplyBox;
use next_ui::text_input::TextInput;

use super::Root;
use super::sheets::Kind;

/// The picker while it's up: what it asks, and the reply box its line goes out from.
pub struct Picking {
    pub pick: MachinePick,
    pub reply: WeakEntity<ReplyBox>,
}

impl Root {
    /// Each frame: a reply box's command that needs asking about opens the picker.
    pub(crate) fn follow_picks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let boxes: Vec<_> = std::iter::once(self.reply.clone())
            .chain(self.panels.inside.values().map(|s| s.reply.clone()))
            .chain(self.panels.held.values().filter_map(|p| match p {
                super::panels::Panel::Side(s) => Some(s.reply.clone()),
                super::panels::Panel::Thread(Some(slot)) => Some(slot.reply.clone()),
                _ => None,
            }))
            .collect();
        let Some((pick, reply)) = boxes.iter().find_map(|b| b.update(cx, |r, _| r.take_pick_wanted()).map(|p| (p, b.downgrade()))) else { return };
        if !self.open_sheet(Kind::Machine, window, cx) {
            return;
        }
        let one = |cx: &mut Context<Self>, hint: &str, lines: bool, value: &str| {
            let t = cx.new(|cx| if lines { TextInput::multiline(cx, hint, 6).plain() } else { TextInput::new(cx, hint).plain().prompt(next_reply::looks::prompt) });
            t.update(cx, |t, cx| t.set_text(value, cx));
            t
        };
        let mut fields: Vec<_> = pick.fields.iter().map(|f| one(cx, f.hint.as_deref().unwrap_or(&f.label), f.lines, &f.value)).collect();
        if !pick.words.is_empty() {
            fields.push(one(cx, "Other words", false, &pick.words));
        }
        if fields.is_empty() {
            return;
        }
        // the keys in the first value still empty
        let at = pick.fields.iter().position(|f| f.value.is_empty()).unwrap_or_default();
        window.focus(&fields[at].focus_handle(cx));
        if let Some(s) = self.sheet.as_mut() {
            (s.fields, s.at) = (fields, at);
            s.pick = Some(Picking { pick, reply });
        }
        cx.notify();
    }

    /// Run will go: a machine that can run it (when there's one to choose), every value it needs filled in.
    pub(crate) fn pick_ready(&self, v: &[String]) -> bool {
        self.sheet.as_ref().and_then(|s| s.pick.as_ref()).is_some_and(|p| p.pick.ready(v))
    }

    /// Whether field `at` takes several lines: Return breaks the line there, and ⌘↩ runs.
    pub(crate) fn pick_lines(&self, at: usize) -> bool {
        let pick = self.sheet.as_ref().and_then(|s| s.pick.as_ref());
        pick.and_then(|p| p.pick.fields.get(at)).is_some_and(|f| f.lines)
    }

    /// ↑ (-1) and ↓ (1): the next machine that can run it.
    pub(crate) fn pick_step(&mut self, by: i32, cx: &mut Context<Self>) {
        if let Some(p) = self.sheet.as_mut().and_then(|s| s.pick.as_mut()) {
            p.pick.step(by);
            cx.notify();
        }
    }

    /// A machine's row clicked.
    pub(crate) fn pick_machine(&mut self, name: &str, cx: &mut Context<Self>) {
        if let Some(p) = self.sheet.as_mut().and_then(|s| s.pick.as_mut()).filter(|p| p.pick.machines.iter().any(|m| m.name == name && m.why.is_none())) {
            p.pick.machine = Some(name.to_string());
            cx.notify();
        }
    }

    /// Run: the sheet goes and its line is sent from the reply box it came from.
    pub(crate) fn pick_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let v = self.sheet_values(cx);
        let Some(p) = self.sheet.as_ref().and_then(|s| s.pick.as_ref()) else { return };
        let (pick, reply) = (p.pick.clone(), p.reply.clone());
        let n = pick.fields.len();
        let line = pick.line(&v[..n.min(v.len())], v.get(n).map(String::as_str).unwrap_or_default());
        self.close_sheet(window, cx);
        let _ = reply.update(cx, |b, cx| b.send_line(&pick, &line, cx));
    }
}
