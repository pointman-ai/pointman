//! Edit Today's list (ios/MessageBoard/Today/TodayOrder.swift; docs/dev/today.md, "Your order"): the sections Today shows,
//! in your order, and the rest you could add. Your order is `app.today.sections`; a change to it elsewhere while the
//! editor's open (app.toml edited, another device) comes in through `follow`. Pure, so tests check it; the view draws it
//! as the Mac's sheet (EditToday.swift): ↑↓ pick, ⌥↑↓ move, Space or ⌫ hides or shows, Return saves, Esc cancels.

use std::collections::HashMap;

/// Today's own sections (TodayPage.coreSections): the default four, and Pinned.
pub const CORE: [&str; 5] = ["rings", "needs_you", "todos", "done", "pinned"];

/// One section as the editor lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub id: String,
    pub title: String,
    /// what it shows (core's) or where it's from (an extension's)
    pub detail: String,
}

/// A section's row before core says more (TodayOrder.row): core's own say what they show; an extension's
/// (`ext:github/reviews`) its name and where it's from.
pub fn section(id: &str) -> Section {
    let (title, detail) = match id {
        "rings" => ("Summary".to_string(), "Needs you, asked, agents, nodes".to_string()),
        "needs_you" => ("Waiting on you".into(), "Decisions, and runs that are stuck".into()),
        "todos" => ("Todos".into(), "Yours, ticked off through the day".into()),
        "done" => ("Done today".into(), "Results and tasks closed".into()),
        "pinned" => ("Pinned".into(), "Your pinned posts and side threads".into()),
        _ => {
            let (ext, name) = match id.strip_prefix("ext:").and_then(|r| r.split_once('/')) {
                Some((e, n)) => (Some(e), n),
                None => (None, id),
            };
            let words = name.replace(['_', '-'], " ");
            let mut c = words.chars();
            let title = c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect());
            (title, ext.map(|e| format!("From {e}")).unwrap_or_default())
        }
    };
    Section { id: id.to_string(), title, detail }
}

/// Each once, none empty, in the order given (TodayOrder.cleaned).
pub fn cleaned(order: &[String]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for id in order {
        if !id.is_empty() && !out.contains(id) {
            out.push(id.clone());
        }
    }
    out
}

/// The editor's list: what's shown, in order, and what's saved.
#[derive(Clone, Debug, PartialEq)]
pub struct TodayOrder {
    /// your order as saved: as the editor opened, or as it changed since
    saved: Vec<String>,
    /// the sections shown, in order: what Save sends
    ids: Vec<String>,
    /// every section known, in the order the hidden ones are listed: core's, then any others in your order
    known: Vec<Section>,
    /// where each one hidden here was, so showing it again puts it back
    places: HashMap<String, usize>,
    /// your order changed elsewhere after you'd changed it here: Save puts this one in its place
    overtaken: bool,
}

impl TodayOrder {
    pub fn new(order: &[String]) -> TodayOrder {
        let saved = cleaned(order);
        let mut known: Vec<Section> = vec![];
        for id in CORE.iter().map(|s| s.to_string()).chain(saved.iter().cloned()) {
            if !known.iter().any(|s| s.id == id) {
                known.push(section(&id));
            }
        }
        TodayOrder { ids: saved.clone(), saved, known, places: HashMap::new(), overtaken: false }
    }

    pub fn ids(&self) -> &[String] {
        &self.ids
    }

    pub fn changed(&self) -> bool {
        self.ids != self.saved
    }

    pub fn overtaken(&self) -> bool {
        self.overtaken
    }

    pub fn shown(&self) -> Vec<&Section> {
        self.ids.iter().filter_map(|id| self.known.iter().find(|s| &s.id == id)).collect()
    }

    pub fn hidden(&self) -> Vec<&Section> {
        self.known.iter().filter(|s| !self.ids.contains(&s.id)).collect()
    }

    /// shown, then hidden: the order ↑↓ go through
    pub fn rows(&self) -> Vec<&Section> {
        let mut all = self.shown();
        all.extend(self.hidden());
        all
    }

    pub fn is_shown(&self, id: &str) -> bool {
        self.ids.iter().any(|i| i == id)
    }

    /// Your order as it's saved now, changed elsewhere: shown as it is when nothing's been changed here; when something
    /// has, what's here stays and `overtaken` says so (TodayOrder.follow).
    pub fn follow(&mut self, order: &[String]) {
        let now = cleaned(order);
        if now == self.saved {
            return;
        }
        if now == self.ids {
            self.overtaken = false;
        } else if !self.changed() {
            self.ids = now.clone();
            self.places.clear();
        } else {
            self.overtaken = true;
        }
        for id in &now {
            if !self.known.iter().any(|s| &s.id == id) {
                self.known.push(section(id));
            }
        }
        self.saved = now;
    }

    /// One shown section up (-1) or down (+1); false at either end, or if it isn't shown.
    pub fn move_by(&mut self, id: &str, by: i32) -> bool {
        let Some(i) = self.ids.iter().position(|x| x == id) else { return false };
        let j = i as i32 + by;
        if j < 0 || j as usize >= self.ids.len() {
            return false;
        }
        self.ids.swap(i, j as usize);
        true
    }

    pub fn hide(&mut self, id: &str) {
        if let Some(i) = self.ids.iter().position(|x| x == id) {
            self.places.insert(id.to_string(), i);
            self.ids.remove(i);
        }
    }

    /// Shown again: where it was if it was hidden here, else last.
    pub fn show(&mut self, id: &str) {
        if self.is_shown(id) || !self.known.iter().any(|s| s.id == id) {
            return;
        }
        let at = self.places.remove(id).unwrap_or(self.ids.len()).min(self.ids.len());
        self.ids.insert(at, id.to_string());
    }

    pub fn toggle(&mut self, id: &str) {
        if self.is_shown(id) { self.hide(id) } else { self.show(id) }
    }
}

/// The note under the list when your order changed elsewhere meanwhile (EditToday.swift's).
pub const OVERTAKEN: &str =
    "Your order changed in app.toml or on another device while you were here: Save puts this one in its place, Cancel keeps that.";

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn shown_first_in_order_then_the_rest_and_each_moves_hides_and_comes_back_where_it_was() {
        let mut o = TodayOrder::new(&ids(&["todos", "", "todos", "ext:github/review_requests", "rings"]));
        assert_eq!(o.ids(), ids(&["todos", "ext:github/review_requests", "rings"]), "once each, none blank");
        assert_eq!(o.hidden().iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["needs_you", "done", "pinned"]);
        let ext = &o.shown()[1];
        assert_eq!((ext.title.as_str(), ext.detail.as_str()), ("Review requests", "From github"));
        assert!(!o.changed());
        assert!(o.move_by("rings", -1));
        assert!(!o.move_by("todos", -1), "the top stays");
        assert!(!o.move_by("done", 1), "a hidden one doesn't move");
        assert_eq!(o.ids(), ids(&["todos", "rings", "ext:github/review_requests"]));
        o.hide("rings");
        o.show("done");
        o.show("rings");
        assert_eq!(o.ids(), ids(&["todos", "rings", "ext:github/review_requests", "done"]), "back where it was; a new one last");
        assert!(o.changed());
        o.toggle("todos");
        assert_eq!(o.rows()[0].id, "rings");
        assert_eq!(o.hidden().iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["needs_you", "todos", "pinned"], "hidden ones after, in core's order");
    }

    #[test]
    fn a_change_elsewhere_is_followed_unless_changed_here() {
        let mut o = TodayOrder::new(&ids(&["rings", "done"]));
        o.follow(&ids(&["done", "ext:linear/my-issues"]));
        assert_eq!(o.ids(), ids(&["done", "ext:linear/my-issues"]), "nothing changed here: followed");
        assert!(!o.overtaken());
        o.hide("done");
        o.follow(&ids(&["todos"]));
        assert_eq!(o.ids(), ids(&["ext:linear/my-issues"]), "changed here: kept");
        assert!(o.overtaken());
        // what's here, saved elsewhere too
        o.follow(&ids(&["ext:linear/my-issues"]));
        assert!(!o.overtaken() && !o.changed());
    }
}
