//! Today (docs/dev/today.md): core's page as sections of blocks, in your order, and your todos with their history.
//! What you do on a section goes to core as a block input (`InputTodaySection`: the section, the block's name and a
//! `TodayInput`), one at a time, as the Swift app's TodayStore sends it; core answers with the section as it is now,
//! or why it said no. The view shows each input at once and puts it back when core says no (`applying` is what it
//! shows meanwhile: Swift's `PaneBlock.Checklist.applying`).
//!
//! The fixture's Today is built here in core's own shapes (tests/test_typed_today.py): four rings, Waiting on you's
//! cards, your todos as a checklist and Done today's lines; it takes the todos' inputs as core does.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::pb::{self, __buffa::oneof::today_input::Kind as In, input::checklist::Item};
use crate::{Thread, from};

pub use pb::{ListTodosResponse, Today, TodayInput, TodaySection, Todo, TodoDay};

/// What came of a Today input (`Board::today_answer`).
#[derive(Clone, Debug, PartialEq)]
pub enum TodayAnswer {
    /// core hasn't answered yet
    Waiting,
    /// core took it: its section as it is now, which takes the input's place
    Taken(TodaySection),
    /// core said no, and why: the page is as it was before the input
    Refused(String),
}

/// `YYYY-MM-DD`, as days are named in links, history and the fixture.
pub fn ymd(year: i32, month: i32, day: i32) -> String {
    format!("{year:04}-{month:02}-{day:02}")
}

/// Today's day, `YYYY-MM-DD` ("" when core gave none).
pub fn page_day(t: &Today) -> String {
    t.day.as_option().map(|d| ymd(d.year, d.month, d.day)).unwrap_or_default()
}

/// A history day's name, `YYYY-MM-DD`.
pub fn todo_day(t: &TodoDay) -> String {
    t.day.as_option().map(|d| ymd(d.year, d.month, d.day)).unwrap_or_default()
}

fn row(item: &str) -> pb::today_input::Row {
    pb::today_input::Row { item: item.into(), ..Default::default() }
}

fn input(kind: In) -> TodayInput {
    TodayInput { kind: Some(kind), ..Default::default() }
}

/// Tick a row (true) or untick it.
pub fn check(item: &str, done: bool) -> TodayInput {
    input(if done { In::Check(Box::new(row(item))) } else { In::Uncheck(Box::new(row(item))) })
}

/// A new row, at the end of the open ones or after `after`.
pub fn add(text: &str, after: Option<&str>) -> TodayInput {
    input(In::Add(Box::new(pb::today_input::Add { text: text.into(), after: after.map(Into::into), ..Default::default() })))
}

pub fn edit(item: &str, text: &str) -> TodayInput {
    input(In::Edit(Box::new(pb::today_input::Edit { item: item.into(), text: text.into(), ..Default::default() })))
}

/// Just before `other` (`before`), or just after it.
pub fn reorder(item: &str, other: &str, before: bool) -> TodayInput {
    let (b, a) = if before { (Some(other.into()), None) } else { (None, Some(other.into())) };
    input(In::Move(Box::new(pb::today_input::Move { item: item.into(), before: b, after: a, ..Default::default() })))
}

pub fn delete(item: &str) -> TodayInput {
    input(In::Delete(Box::new(row(item))))
}

/// A row's swipe (or the same item of its menu): Waiting on you's Done, a pin's Unpin.
pub fn swipe(item: &str, action: &str) -> TodayInput {
    input(In::Swipe(Box::new(pb::today_input::Swipe { item: item.into(), action: action.into(), ..Default::default() })))
}

/// The id a row added here has until core names it (Swift's `new:<text>`).
pub fn new_id(text: &str) -> String {
    format!("new:{text}")
}

/// A checklist as it is once `input` is done to it, as its owner will do it (today.md's table): ticked or not where it
/// is (core's answer puts it among the done ones), added (`new_id`, after the open ones or after `after`), edited,
/// moved, deleted. Anything else, or a row that isn't there, changes nothing.
pub fn applying(c: &pb::input::Checklist, i: &TodayInput) -> pb::input::Checklist {
    let mut out = c.clone();
    let items = &mut out.items;
    let at = |items: &[Item], id: &str| items.iter().position(|x| x.id == id);
    match &i.kind {
        Some(In::Check(r)) | Some(In::Uncheck(r)) => {
            if let Some(ix) = at(items, &r.item) {
                items[ix].done = matches!(i.kind, Some(In::Check(_)));
            }
        }
        Some(In::Add(a)) => {
            let new = Item { id: new_id(&a.text), text: a.text.clone(), ..Default::default() };
            let ix = match a.after.as_deref().and_then(|x| at(items, x)) {
                Some(ix) => ix + 1,
                None => items.iter().rposition(|x| !x.done).map(|ix| ix + 1).unwrap_or(0),
            };
            items.insert(ix, new);
        }
        Some(In::Edit(e)) => {
            if let Some(ix) = at(items, &e.item) {
                items[ix].text = e.text.clone();
            }
        }
        Some(In::Move(m)) => {
            if let Some(ix) = at(items, &m.item) {
                let moving = items.remove(ix);
                let to = match (m.before.as_deref().and_then(|b| at(items, b)), m.after.as_deref().and_then(|a| at(items, a))) {
                    (Some(j), _) => j,
                    (None, Some(j)) => j + 1,
                    _ => ix,
                };
                items.insert(to.min(items.len()), moving);
            }
        }
        Some(In::Delete(r)) => items.retain(|x| x.id != r.item),
        _ => {}
    }
    out
}

/// A section's checklist block, by its name (todos), if it has one.
pub fn checklist<'a>(s: &'a TodaySection, block: &str) -> Option<&'a pb::input::Checklist> {
    use pb::__buffa::oneof::{block::Family, input::Kind};
    s.blocks.iter().find(|b| b.name.as_deref() == Some(block)).and_then(|b| match &b.family {
        Some(Family::Input(i)) => match &i.kind {
            Some(Kind::Checklist(c)) => Some(&**c),
            _ => None,
        },
        _ => None,
    })
}

/// `s` with its checklist block `block` as `c`.
pub fn with_checklist(s: &TodaySection, block: &str, c: pb::input::Checklist) -> TodaySection {
    use pb::__buffa::oneof::{block::Family, input::Kind};
    let mut out = s.clone();
    for b in out.blocks.iter_mut().filter(|b| b.name.as_deref() == Some(block)) {
        if let Some(Family::Input(i)) = &mut b.family {
            i.kind = Some(Kind::Checklist(Box::new(c.clone())));
        }
    }
    out
}

/// The page with one section put in, where it was (an answer's section takes its place).
pub fn with_section(page: &Today, s: TodaySection) -> Today {
    let mut out = page.clone();
    match out.sections.iter_mut().find(|x| x.id == s.id) {
        Some(x) => *x = s,
        None => out.sections.push(s),
    }
    out
}

/// What an input says in words, for a check that reads what went to core: `add milk`, `check todo_1`.
pub fn words(i: &TodayInput) -> String {
    match &i.kind {
        Some(In::Check(r)) => format!("check {}", r.item),
        Some(In::Uncheck(r)) => format!("uncheck {}", r.item),
        Some(In::Add(a)) => format!("add {}{}", a.text, a.after.as_deref().map(|x| format!(" after {x}")).unwrap_or_default()),
        Some(In::Edit(e)) => format!("edit {} {}", e.item, e.text),
        Some(In::Move(m)) => match (&m.before, &m.after) {
            (Some(b), _) => format!("move {} before {b}", m.item),
            (None, Some(a)) => format!("move {} after {a}", m.item),
            _ => format!("move {}", m.item),
        },
        Some(In::Delete(r)) => format!("delete {}", r.item),
        Some(In::Swipe(s)) => format!("swipe {} {}", s.item, s.action),
        None => "nothing".into(),
    }
}

// ---- the fixture's Today

/// The fixture's day: its Today is this day's, and history counts back from it.
pub const FIXTURE_DAY: (i32, i32, i32) = (2026, 11, 7);

/// A thread's newest post as Today's card says it, as core's needs_you item does: its id, its author's handle, its
/// first line, where it is (#its-channel, or DM) and when it was posted (RFC 3339; the card's "12 min. ago").
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CardPost {
    pub id: String,
    pub author: String,
    pub text: String,
    pub context: String,
    pub at: Option<String>,
}

#[derive(Clone, Debug)]
struct FixTodo {
    id: String,
    text: String,
    link: Option<String>,
    done: bool,
}

/// Today as the fixture keeps it: your todos, the cards you've said Done to, and the inputs sent.
pub struct TodayFixture {
    todos: Vec<FixTodo>,
    next: u64,
    /// Waiting on you's cards Done was said to (their post ids)
    dismissed: Vec<String>,
    /// what's been done on Today, in order: (the section, the block, the input), as the live board would send them
    pub inputs: Vec<(String, String, TodayInput)>,
    /// how long core takes to answer an input
    pub delay: Duration,
    /// set: core refuses every input sent from now on, saying this
    pub refuse: Option<String>,
    /// each input's ticket is its place here + 1: when it went, and what it'll get
    sent: Vec<(Instant, TodayAnswer)>,
    /// Done today has its results (agents' ✅ posts, closed tasks) as well as the todos done
    results: bool,
}

impl Default for TodayFixture {
    fn default() -> Self {
        let t = |id: &str, text: &str, link: Option<&str>, done: bool| FixTodo { id: id.into(), text: text.into(), link: link.map(Into::into), done };
        TodayFixture {
            todos: vec![
                t("todo_1", "Review VEL-48's list", Some("messageboard://item/VEL-48"), false),
                t("todo_2", "Try Pointman Next's Today on the Air", None, false),
                t("todo_3", "Answer the Planning thread", Some("messageboard://thread/28818"), false),
                t("todo_4", "Merge round 12", None, true),
            ],
            next: 5,
            dismissed: vec![],
            inputs: vec![],
            delay: Duration::ZERO,
            refuse: None,
            sent: vec![],
            results: true,
        }
    }
}

fn date(d: (i32, i32, i32)) -> Value {
    json!({"year": d.0, "month": d.1, "day": d.2})
}

/// a ring's chart, as core makes it: the number and its line in `data`, filled by `fill` or against `max`
fn ring(name: &str, title: &str, value: u32, detail: &str, tone: &str, link: &str, fill: Option<f64>, of: Option<u32>) -> Value {
    let mut options = json!({"ring": true});
    if let Some(f) = fill {
        options["fill"] = json!(f);
    }
    if let Some(of) = of {
        options["max"] = json!(of);
    }
    json!({"name": name, "chart": {"type": "TYPE_STAT", "title": title,
        "data": {"columns": ["value", "detail"], "rows": [[value, detail]]},
        "encoding": {"y": {"field": "value", "type": "FIELD_TYPE_QUANTITATIVE"}, "label": {"field": "detail", "type": "FIELD_TYPE_NOMINAL"}},
        "options": options, "tone": tone, "link": link}})
}

impl TodayFixture {
    /// Nothing on Today (`FixtureMode::Empty`): no todos, no results done today, no cards Done was said to.
    pub fn clear(&mut self) {
        self.todos.clear();
        self.dismissed.clear();
        self.results = false;
    }

    fn items(&self) -> Vec<Value> {
        let open = self.todos.iter().filter(|t| !t.done);
        let done = self.todos.iter().filter(|t| t.done);
        open.chain(done)
            .map(|t| {
                let mut v = json!({"id": t.id, "text": t.text});
                if t.done {
                    v["done"] = json!(true);
                }
                if let Some(l) = &t.link {
                    v["link"] = json!(l);
                }
                v
            })
            .collect()
    }

    /// One of core's sections, as it is now; None for an id core hasn't.
    pub fn section(&self, id: &str, needs_you: &[Thread], last_post: &dyn Fn(&str) -> Option<CardPost>) -> Option<TodaySection> {
        let cards: Vec<&Thread> = needs_you.iter().filter(|t| !self.dismissed.iter().any(|d| last_post(&t.id).is_some_and(|p| &p.id == d))).collect();
        let v = match id {
            "rings" => {
                let n = cards.len() as u32;
                let words = if n == 0 { "nothing".to_string() } else if n == 1 { "1 decision".into() } else { format!("{n} decisions") };
                json!({"id": "rings", "blocks": [{"name": "rings", "layout": {"stack": {"horizontal": true, "children": [
                    ring("ring.needs_you", "Needs you", n, &words, "TONE_BAD", "messageboard://inbox", Some((n as f64 / 3.0).min(1.0)), None),
                    ring("ring.asked", "Asked", 1, "1 question", "TONE_WARN", "messageboard://asked", Some(1.0 / 3.0), None),
                    ring("ring.working", "Agents", 2, "2 busy", "TONE_INFO", "messageboard://working", None, Some(3)),
                    ring("ring.nodes", "Nodes", 2, "2 of 3 online", "TONE_GOOD", "messageboard://machines", None, Some(3)),
                ]}}}]})
            }
            "needs_you" => {
                let items: Vec<Value> = cards
                    .iter()
                    .take(3)
                    .filter_map(|t| {
                        let CardPost { id: post, author, text, context, at } = last_post(&t.id)?;
                        let num = |s: &str| s.rsplit('_').next().unwrap_or(s).to_string();
                        let mut item = json!({"id": post, "title": crate::title(t), "subtitle": text, "who": {"name": author},
                            "icon": "hand.point.up.left.fill", "tone": "TONE_BAD", "badge": "Decision", "context": context,
                            "link": format!("pointman://channel/{}?post={}", num(&t.id), num(&post)),
                            "swipe": [{"id": "done", "title": "Done", "tone": "TONE_GOOD"}]});
                        if let Some(at) = at {
                            item["at"] = json!(at);
                        }
                        Some(item)
                    })
                    .collect();
                if items.is_empty() {
                    json!({"id": "needs_you", "title": "Waiting on you", "blocks": [{"name": "needs_you", "empty": {"title": "Nothing's waiting on you."}}]})
                } else {
                    json!({"id": "needs_you", "title": "Waiting on you", "blocks": [{"name": "needs_you", "list": {"style": "STYLE_CARDS", "items": items}}]})
                }
            }
            "todos" => json!({"id": "todos", "title": "Todos", "blocks": [{"name": "todos", "input": {"checklist": {
                "items": self.items(), "add": true, "reorder": true, "placeholder": "Add a todo"}}}]}),
            "done" => {
                let mut items = if !self.results { vec![] } else { vec![
                    json!({"id": "post_42392", "title": "✅ Terminal settings rows and Ghostty's look", "who": {"name": "vel29-term2-look"},
                        "at": "2026-11-07T16:05:00Z", "link": "messageboard://thread/28818?post=42392"}),
                    json!({"id": "task_1898", "title": "VEL-38 · Terminal: libghostty's view hosted in GPUI", "icon": "checkmark.circle.fill",
                        "tone": "TONE_GOOD", "who": {"name": "velocity"}, "at": "2026-11-07T10:00:50Z", "link": "messageboard://item/VEL-38"}),
                ] };
                for t in self.todos.iter().filter(|t| t.done) {
                    items.insert(0, json!({"id": t.id, "title": t.text, "icon": "checkmark.circle.fill", "tone": "TONE_GOOD", "who": {"name": "james"}}));
                }
                json!({"id": "done", "title": "Done today", "blocks": [{"name": "done", "list": {"style": "STYLE_LINES", "limit": 5, "items": items}}]})
            }
            "pinned" => json!({"id": "pinned", "title": "Pinned", "blocks": [{"name": "pinned", "empty": {"title": "Nothing pinned yet.",
                "note": "Pin a post from its menu to keep it here."}}]}),
            _ => return None,
        };
        Some(from(v))
    }

    /// Today in `order` (your app.today.sections), core's sections only.
    pub fn page(&self, order: &[String], needs_you: &[Thread], last_post: &dyn Fn(&str) -> Option<CardPost>) -> Today {
        let sections: Vec<TodaySection> = order.iter().filter_map(|id| self.section(id, needs_you, last_post)).collect();
        let mut page: Today = from(json!({"day": date(FIXTURE_DAY)}));
        page.sections = sections;
        page
    }

    /// Does an input as core would (today.md's table), or says why not.
    fn take(&mut self, section: &str, block: &str, i: &TodayInput) -> Result<(), String> {
        let gone = || "That todo isn't there any more.".to_string();
        let line = |text: &str| -> Result<String, String> {
            let t = text.trim();
            if t.is_empty() || t.chars().count() > 500 || t.contains(['\n', '\r']) {
                Err("A todo is 1 to 500 characters, on one line.".into())
            } else {
                Ok(t.to_string())
            }
        };
        match (section, block) {
            ("todos", "todos") => {}
            ("needs_you", "needs_you") => {
                return match &i.kind {
                    Some(In::Swipe(s)) if s.action == "done" => {
                        self.dismissed.push(s.item.clone());
                        Ok(())
                    }
                    _ => Err("Waiting on you's cards take Done only.".into()),
                };
            }
            _ => return Err(format!("{section} has no {block} to change.")),
        }
        let at = |todos: &[FixTodo], id: &str| todos.iter().position(|t| t.id == id);
        match &i.kind {
            Some(In::Check(r)) | Some(In::Uncheck(r)) => {
                let ix = at(&self.todos, &r.item).ok_or_else(gone)?;
                let mut t = self.todos.remove(ix);
                t.done = matches!(i.kind, Some(In::Check(_)));
                self.todos.insert(ix, t);
            }
            Some(In::Add(a)) => {
                let text = line(&a.text)?;
                let new = FixTodo { id: format!("todo_{}", self.next), text, link: None, done: false };
                self.next += 1;
                let ix = match a.after.as_deref() {
                    Some(x) => at(&self.todos, x).ok_or_else(gone)? + 1,
                    None => self.todos.iter().rposition(|t| !t.done).map(|ix| ix + 1).unwrap_or(0),
                };
                self.todos.insert(ix, new);
            }
            Some(In::Edit(e)) => {
                let text = line(&e.text)?;
                let ix = at(&self.todos, &e.item).ok_or_else(gone)?;
                self.todos[ix].text = text;
            }
            Some(In::Move(m)) => {
                let ix = at(&self.todos, &m.item).ok_or_else(gone)?;
                let moving = self.todos.remove(ix);
                let to = match (&m.before, &m.after) {
                    (Some(b), _) => at(&self.todos, b),
                    (None, Some(a)) => at(&self.todos, a).map(|j| j + 1),
                    _ => Some(ix),
                };
                match to {
                    Some(to) => self.todos.insert(to, moving),
                    None => {
                        self.todos.insert(ix, moving);
                        return Err(gone());
                    }
                }
            }
            Some(In::Delete(r)) => {
                let ix = at(&self.todos, &r.item).ok_or_else(gone)?;
                self.todos.remove(ix);
            }
            _ => return Err("Your todos don't take that.".into()),
        }
        Ok(())
    }

    /// Sends an input: done now (or refused), answered once `delay` has passed. Its ticket.
    pub fn send(&mut self, section: &str, block: &str, i: TodayInput, now_section: impl Fn(&TodayFixture) -> Option<TodaySection>) -> u64 {
        self.inputs.push((section.into(), block.into(), i.clone()));
        let answer = match self.refuse.clone() {
            Some(why) => TodayAnswer::Refused(why),
            None => match self.take(section, block, &i) {
                Ok(()) => now_section(self).map(TodayAnswer::Taken).unwrap_or(TodayAnswer::Refused(format!("{section} isn't on your Today."))),
                Err(why) => TodayAnswer::Refused(why),
            },
        };
        self.sent.push((Instant::now(), answer));
        self.sent.len() as u64
    }

    pub fn answer(&self, ticket: u64) -> Option<TodayAnswer> {
        let (at, answer) = self.sent.get((ticket as usize).checked_sub(1)?)?;
        Some(if at.elapsed() < self.delay { TodayAnswer::Waiting } else { answer.clone() })
    }

    /// Your todos' days, newest first: today's (as they are now), then three before it.
    pub fn days(&self) -> Vec<TodoDay> {
        let (done, open) = (self.todos.iter().filter(|t| t.done).count(), self.todos.iter().filter(|t| !t.done).count());
        let mut days = vec![];
        if done + open > 0 {
            days.push(json!({"day": date(FIXTURE_DAY), "done": done, "open": open}));
        }
        for (d, (done, open)) in PAST.iter().map(|(d, todos)| (d, (todos.iter().filter(|t| t.1).count(), todos.iter().filter(|t| !t.1).count()))) {
            days.push(json!({"day": date(*d), "done": done, "open": open}));
        }
        days.into_iter().map(from).collect()
    }

    /// A day's todos: those done that day, and those left open at its end.
    pub fn todos(&self, day: &str) -> Option<ListTodosResponse> {
        let todo = |id: &str, text: &str, done_at: Option<&str>| {
            let mut v = json!({"id": id, "text": text, "createdAt": "2026-11-01T09:00:00Z"});
            if let Some(at) = done_at {
                v["doneAt"] = json!(at);
            }
            v
        };
        let (d, open, done): ((i32, i32, i32), Vec<Value>, Vec<Value>) = if day == ymd(FIXTURE_DAY.0, FIXTURE_DAY.1, FIXTURE_DAY.2) {
            let open = self.todos.iter().filter(|t| !t.done).map(|t| todo(&t.id, &t.text, None)).collect();
            let done = self.todos.iter().filter(|t| t.done).map(|t| todo(&t.id, &t.text, Some("2026-11-07T15:30:00Z"))).collect();
            (FIXTURE_DAY, open, done)
        } else {
            let (d, todos) = PAST.iter().find(|(d, _)| ymd(d.0, d.1, d.2) == day)?;
            let at = format!("{:04}-{:02}-{:02}T17:00:00Z", d.0, d.1, d.2);
            let open = todos.iter().enumerate().filter(|(_, t)| !t.1).map(|(n, t)| todo(&format!("todo_9{n}"), t.0, None)).collect();
            let done = todos.iter().enumerate().filter(|(_, t)| t.1).map(|(n, t)| todo(&format!("todo_9{n}"), t.0, Some(&at))).collect();
            (*d, open, done)
        };
        Some(from(json!({"day": date(d), "open": open, "done": done})))
    }
}

/// the fixture's past days: (the day, its todos as (text, done that day))
const PAST: [((i32, i32, i32), &[(&str, bool)]); 3] = [
    ((2026, 11, 6), &[("Plan VEL-29's waves", true), ("Spawn the screen helpers", true), ("Read the GPUI spike page", true), ("Write the terminal doc", false), ("Ask about the test board", false)]),
    ((2026, 11, 5), &[("Bench the thread view", true)]),
    ((2026, 11, 3), &[("Try Zed's terminal", false)]),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn none(_: &str) -> Option<CardPost> {
        None
    }

    fn todos(f: &TodayFixture) -> Vec<(String, bool)> {
        let s = f.section("todos", &[], &none).unwrap();
        checklist(&s, "todos").unwrap().items.iter().map(|i| (i.text.clone(), i.done)).collect()
    }

    #[test]
    fn the_page_is_cores_shapes_in_your_order() {
        let f = TodayFixture::default();
        let order: Vec<String> = ["todos", "rings", "weather", "done"].iter().map(|s| s.to_string()).collect();
        let page = f.page(&order, &[], &none);
        assert_eq!(page.sections.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["todos", "rings", "done"]);
        assert_eq!(page_day(&page), "2026-11-07");
        let v = serde_json::to_value(&page.sections[1]).unwrap();
        let need = &v["blocks"][0]["layout"]["stack"]["children"][0];
        assert_eq!(need["name"], "ring.needs_you");
        assert_eq!(need["chart"]["options"], json!({"ring": true, "fill": 0.0}));
        assert_eq!(need["chart"]["data"]["rows"], json!([[0.0, "nothing"]]), "values in a ListValue are numbers");
        let c = checklist(&page.sections[0], "todos").unwrap();
        assert!(c.add && c.reorder && c.placeholder.as_deref() == Some("Add a todo"));
        // the open ones first, the done after
        assert_eq!(c.items.iter().map(|i| i.done).collect::<Vec<_>>(), [false, false, false, true]);
    }

    #[test]
    fn inputs_are_done_as_core_does_them_and_answered() {
        let mut f = TodayFixture::default();
        let now = |f: &TodayFixture| f.section("todos", &[], &none);
        let t = f.send("todos", "todos", add("  milk ", None), now);
        let Some(TodayAnswer::Taken(s)) = f.answer(t) else { panic!("{:?}", f.answer(t)) };
        let c = checklist(&s, "todos").unwrap();
        assert_eq!(c.items[3].text, "milk", "after the open ones, trimmed");
        assert_eq!(c.items[3].id, "todo_5");
        f.send("todos", "todos", check("todo_1", true), now);
        f.send("todos", "todos", reorder("todo_3", "todo_2", true), now);
        f.send("todos", "todos", edit("todo_2", "Try Today on the Air"), now);
        f.send("todos", "todos", delete("todo_4"), now);
        assert_eq!(todos(&f), [("Answer the Planning thread".into(), false), ("Try Today on the Air".into(), false), ("milk".into(), false), ("Review VEL-48's list".into(), true)]);
        assert_eq!(f.inputs.iter().map(|(_, _, i)| words(i)).collect::<Vec<_>>(),
            ["add   milk ", "check todo_1", "move todo_3 before todo_2", "edit todo_2 Try Today on the Air", "delete todo_4"]);
        // core's no: nothing changes, and why
        let t = f.send("todos", "todos", add("   ", None), now);
        assert_eq!(f.answer(t), Some(TodayAnswer::Refused("A todo is 1 to 500 characters, on one line.".into())));
        let t = f.send("todos", "todos", delete("todo_77"), now);
        assert_eq!(f.answer(t), Some(TodayAnswer::Refused("That todo isn't there any more.".into())));
        f.refuse = Some("core is down".into());
        let t = f.send("todos", "todos", add("bread", None), now);
        assert_eq!(f.answer(t), Some(TodayAnswer::Refused("core is down".into())));
        assert_eq!(todos(&f).len(), 4);
        // an answer waits for core
        f.refuse = None;
        f.delay = Duration::from_secs(60);
        let t = f.send("todos", "todos", add("eggs", None), now);
        assert_eq!(f.answer(t), Some(TodayAnswer::Waiting));
        assert_eq!(f.answer(99), None);
    }

    #[test]
    fn applying_shows_an_input_as_its_owner_will_do_it() {
        let f = TodayFixture::default();
        let s = f.section("todos", &[], &none).unwrap();
        let c = checklist(&s, "todos").unwrap();
        let ids = |c: &pb::input::Checklist| c.items.iter().map(|i| i.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&applying(c, &add("milk", None))), ["todo_1", "todo_2", "todo_3", "new:milk", "todo_4"]);
        assert_eq!(ids(&applying(c, &add("milk", Some("todo_1")))), ["todo_1", "new:milk", "todo_2", "todo_3", "todo_4"]);
        assert_eq!(ids(&applying(c, &reorder("todo_3", "todo_1", true))), ["todo_3", "todo_1", "todo_2", "todo_4"]);
        assert_eq!(ids(&applying(c, &reorder("todo_1", "todo_3", false))), ["todo_2", "todo_3", "todo_1", "todo_4"]);
        assert_eq!(ids(&applying(c, &delete("todo_2"))), ["todo_1", "todo_3", "todo_4"]);
        assert!(applying(c, &check("todo_2", true)).items[1].done, "ticked where it is");
        assert_eq!(applying(c, &edit("todo_1", "x")).items[0].text, "x");
        assert_eq!(applying(c, &delete("todo_99")), *c, "a row that isn't there: nothing");
        let s2 = with_checklist(&s, "todos", applying(c, &delete("todo_1")));
        assert_eq!(checklist(&s2, "todos").unwrap().items.len(), 3);
    }

    #[test]
    fn history_counts_back_from_today() {
        let f = TodayFixture::default();
        let days = f.days();
        assert_eq!(days.iter().map(|d| (todo_day(d), d.done, d.open)).collect::<Vec<_>>(),
            [("2026-11-07".to_string(), 1, 3), ("2026-11-06".into(), 3, 2), ("2026-11-05".into(), 1, 0), ("2026-11-03".into(), 0, 1)]);
        let y = f.todos("2026-11-06").unwrap();
        assert_eq!((y.done.len(), y.open.len()), (3, 2));
        assert!(y.done[0].done_at.is_set() && !y.open[0].done_at.is_set());
        assert_eq!(f.todos("2026-11-07").unwrap().open.len(), 3);
        assert!(f.todos("2026-10-01").is_none());
    }
}
