//! MB-1056: a post whose words name sign-ins (a go link, or a bare `sgn_N`) draws one card under them, the Checklist: a
//! headline ("2 sign-ins wait for you", "1 of 3 signed in", "PayPal is signed in"), a row each with its state, and a
//! fold, "For @cfo on mac-m4". The headline is in the text's own colour; only a row's state has one. Only the person a
//! sign-in is for gets its buttons: Sign in and Open the page again open its go link in your browser through OpenSignIn
//! (as the link in the words does, MB-1052); a failed or expired one's link can't be used again, so Ask for a new link
//! replies in the post's thread to the agent that asked. Anyone else sees the states, and whom they wait for. h/l ring the buttons and the fold.
//!
//! What it draws is core's `Linked.sign_ins` (`Board::sign_in_summary`), so it moves on as core reads the post again.

use std::rc::Rc;

use gpui::{AnyElement, FontWeight, IntoElement, MouseButton, SharedString, div, prelude::*};
use next_board::pb::{self, sign_in_summary::State};
use next_board::{Post, PostActivity};
use next_theme::tokens::{Radius, Space, TypeStyle, Typed, pt};
use next_theme::{Palette, icon};

use crate::ctx::{PostCtx, PostEvent};
use crate::ring::{self, Item, Kind};

/// One sign-in, as its row says it.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: String,
    pub name: String,
    pub state: State,
    pub expires: i64,
    pub done: Option<i64>,
    pub account: Option<String>,
    pub error: Option<String>,
    /// its go link's last part, when the words have the link: what OpenSignIn opens
    pub hash: Option<String>,
}

/// A post's sign-ins: whose they are (a handle), whether that's you, the agent that asked, and the machine.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub post: String,
    pub rows: Vec<Row>,
    pub person: String,
    pub mine: bool,
    pub agent: Option<String>,
    pub machine: String,
}

/// A go link's hash, on any board: `…/oauth/go/<64 hex>`.
pub fn go_hash(link: &str) -> Option<String> {
    let rest = link.trim().split_once("/oauth/go/")?.1;
    (rest.len() == 64 && rest.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))).then(|| rest.to_string())
}

/// The card `post` draws: None when its words name no sign-in core has summed up.
pub fn of(post: &Post, ctx: &PostCtx) -> Option<Card> {
    let activity = ctx.board.borrow().activity(&ctx.thread).into_iter().find(|a| a.post.as_option().is_some_and(|p| p.id == post.id));
    of_with(post, activity.as_ref(), ctx)
}

/// The same, from what's around the post already (its row's `activity`)
fn of_with(post: &Post, activity: Option<&PostActivity>, ctx: &PostCtx) -> Option<Card> {
    use pb::__buffa::oneof::object_ref::Kind as K;
    let mut rows: Vec<Row> = vec![];
    let mut first: Option<pb::SignInSummary> = None;
    for r in activity.iter().flat_map(|a| &a.refs) {
        let Some(K::SignIn(s)) = r.object.as_option().and_then(|o| o.kind.as_ref()) else { continue };
        let hash = go_hash(&r.written);
        if let Some(row) = rows.iter_mut().find(|x| x.id == s.id) {
            row.hash = row.hash.take().or(hash);
            continue;
        }
        let Some(sum) = ctx.board.borrow().sign_in_summary(&s.id) else { continue };
        rows.push(Row {
            id: sum.id.clone(),
            name: if sum.service_name.is_empty() { sum.service.id.clone() } else { sum.service_name.clone() },
            state: sum.state.as_known().unwrap_or(State::STATE_WAITING),
            expires: sum.expires_at.as_option().map_or(0, |t| t.seconds),
            done: sum.done_at.as_option().map(|t| t.seconds),
            account: sum.account.clone(),
            error: sum.error.clone(),
            hash,
        });
        first.get_or_insert(sum);
    }
    let sum = first?;
    let person = sum.person.as_option().map(|m| ctx.member_handle(&m.id, &m.name)).unwrap_or_default();
    Some(Card {
        post: post.id.clone(),
        rows,
        mine: !person.is_empty() && person == ctx.me,
        agent: sum.agent.as_option().map(|m| ctx.member_handle(&m.id, &m.name)).filter(|h| !h.is_empty()),
        machine: sum.machine.as_option().map(|m| if m.name.is_empty() { m.id.clone() } else { m.name.clone() }).unwrap_or_default(),
        person,
    })
}

/// Where `block`'s words name a sign-in the card draws (core has it summed up), so they're left out of what's shown.
pub(crate) fn drawn(ctx: &PostCtx, post: &str, block: &str, words: &str) -> Vec<crate::md::Ref> {
    use pb::__buffa::oneof::object_ref::Kind as K;
    if !words.contains("/oauth/go/") && !words.contains("sgn_") {
        return vec![];
    }
    let board = ctx.board.borrow();
    let Some(a) = board.activity(&ctx.thread).into_iter().find(|a| a.post.as_option().is_some_and(|p| p.id == post)) else { return vec![] };
    a.refs
        .iter()
        .filter(|r| r.block.as_option().is_some_and(|b| b.id == block))
        .filter_map(|r| match r.object.as_option()?.kind.as_ref()? {
            K::SignIn(s) if board.sign_in_summary(&s.id).is_some() => Some(crate::md::Ref {
                start: r.start.max(0) as usize,
                end: r.end.max(0) as usize,
                written: r.written.clone(),
                target: format!("sign_in:{}", s.id),
            }),
            _ => None,
        })
        .collect()
}

/// "in 15 min", "in 1 h 5 min"; nothing once it's past
fn left(until: i64, now: i64) -> String {
    let m = (until - now + 59) / 60;
    match m {
        ..=0 => String::new(),
        1..=59 => format!(", in {m} min"),
        _ if m % 60 == 0 => format!(", in {} h", m / 60),
        _ => format!(", in {} h {} min", m / 60, m % 60),
    }
}

impl Card {
    /// "you", or "@james"
    fn whom(&self) -> String {
        if self.mine { "you".into() } else { format!("@{}", self.person) }
    }

    /// "For @cfo on mac-m4": the fold's words, a form's "On mac-m4"
    pub fn for_line(&self) -> String {
        match &self.agent {
            Some(a) => format!("For @{a} on {}", self.machine),
            None => format!("On {}", self.machine),
        }
    }

    /// Who uses it, once done: "cfo can use it on mac-m4", a form's "Agents can use it on mac-m4"
    fn users(&self, them: &str) -> String {
        match &self.agent {
            Some(a) => format!("{a} can use {them} on {}", self.machine),
            None => format!("Agents can use {them} on {}", self.machine),
        }
    }

    fn count(&self, s: State) -> usize {
        self.rows.iter().filter(|r| r.state == s).count()
    }

    /// Its headline and the line under it.
    pub fn headline(&self, now: i64) -> (String, String) {
        let n = self.rows.len();
        let soonest = self.rows.iter().map(|r| r.expires).filter(|e| *e > 0).min().unwrap_or(0);
        let ran_out = |them: &str| {
            let l = self.for_line();
            format!("{them} ran out at {} \u{b7} {}{}", crate::fmt::clock(soonest), l[..1].to_lowercase(), &l[1..])
        };
        if n == 1 {
            let r = &self.rows[0];
            return match r.state {
                State::STATE_DONE => (format!("{} is signed in", r.name), self.users("it")),
                State::STATE_EXPIRED => (format!("{}'s link expired", r.name), ran_out("It")),
                State::STATE_FAILED => (format!("{} didn't sign in", r.name), self.for_line()),
                State::STATE_FINISHING => (format!("{} is finishing", r.name), self.for_line()),
                _ => (format!("{} waits for {}", r.name, self.whom()), format!("Its link expires {}{}", crate::fmt::clock(soonest), left(soonest, now))),
            };
        }
        let done = self.count(State::STATE_DONE);
        if self.count(State::STATE_WAITING) == n {
            return (format!("{n} sign-ins wait for {}", self.whom()), format!("Links expire {}{}", crate::fmt::clock(soonest), left(soonest, now)));
        }
        if done == n {
            return (format!("All {n} signed in"), self.users("them"));
        }
        if self.count(State::STATE_EXPIRED) == n {
            return (format!("{n} links expired"), ran_out("They"));
        }
        let rest: Vec<String> = self
            .rows
            .iter()
            .filter_map(|r| match r.state {
                State::STATE_FAILED => Some(format!("{} failed", r.name)),
                State::STATE_FINISHING => Some(format!("{} is finishing", r.name)),
                State::STATE_EXPIRED => Some(format!("{}'s link expired", r.name)),
                State::STATE_WAITING => Some(format!("{} waits", r.name)),
                _ => None,
            })
            .collect();
        (format!("{done} of {n} signed in"), rest.join(" \u{b7} "))
    }

    /// Whether it has the fold: several sign-ins whose line doesn't say whose they are already.
    pub fn folds(&self) -> bool {
        let n = self.rows.len();
        n > 1 && self.count(State::STATE_DONE) < n && self.count(State::STATE_EXPIRED) < n
    }

    /// What a row's state says, and its tone.
    pub fn status(&self, r: &Row) -> (String, Tone) {
        match r.state {
            State::STATE_DONE => {
                let at = r.done.map(|t| format!(" \u{b7} {}", crate::fmt::clock(t))).unwrap_or_default();
                let who = r.account.as_ref().map_or_else(|| "Signed in".to_string(), |a| format!("as {a}"));
                (format!("\u{2713} {who}{at}"), Tone::Done)
            }
            State::STATE_FAILED => {
                let why = r.error.clone().filter(|e| !e.trim().is_empty()).unwrap_or_else(|| "It didn't sign in.".into());
                let why = why.trim_end_matches('.').to_string();
                // core says it to its person: "You cancelled…", which reads "@james cancelled…" to anyone else
                let why = match why.strip_prefix("You ") {
                    Some(rest) if !self.mine => format!("@{} {rest}", self.person),
                    _ => why,
                };
                (why, Tone::Failed)
            }
            State::STATE_EXPIRED => ("Expired".into(), Tone::Expired),
            State::STATE_FINISHING if self.mine => ("Finishing in your browser\u{2026}".into(), Tone::Finishing),
            State::STATE_FINISHING => ("Finishing\u{2026}".into(), Tone::Finishing),
            _ => ("Not signed in".into(), Tone::Waiting),
        }
    }

    /// A row's button: its words, and what it asks. Only its person's, and only where there's something to do.
    pub fn button(&self, r: &Row, board: &str) -> Option<(&'static str, PostEvent)> {
        if !self.mine {
            return None;
        }
        let open = |words| r.hash.as_ref().map(|h| (words, PostEvent::Open(format!("{}/oauth/go/{h}", board.trim_end_matches('/')))));
        match r.state {
            State::STATE_WAITING => open(SIGN_IN),
            State::STATE_FINISHING => open(OPEN_AGAIN),
            State::STATE_FAILED | State::STATE_EXPIRED => {
                let agent = self.agent.as_ref()?;
                let what = if r.state == State::STATE_FAILED { "didn't finish" } else { "expired" };
                let text = format!("@{agent} {}'s sign-in {what}. Could you post a new link?", r.name);
                Some((ASK_AGAIN, PostEvent::AskNewLink { post: self.post.clone(), text }))
            }
            _ => None,
        }
    }

    /// The fold's key among the posts' open ones (`UiState.expanded`)
    pub fn fold_key(&self) -> String {
        format!("{} sign-ins", self.post)
    }
}

pub const SIGN_IN: &str = "Sign in";
pub const OPEN_AGAIN: &str = "Open the page again";
pub const ASK_AGAIN: &str = "Ask for a new link";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Waiting,
    Finishing,
    Done,
    Failed,
    Expired,
    /// MB-1190: a command given up by whoever ran it, or one nobody finished in time: grey, as nothing went wrong
    Cancelled,
    Lapsed,
}

/// A row's button: its words, the key that presses it on the selected post (MB-1190's X and A), whether h/l ring it,
/// and what it asks.
pub struct RowButton {
    pub words: &'static str,
    pub key: Option<&'static str>,
    pub ringed: bool,
    pub event: PostEvent,
}

/// One row, as a sign-in's and a command's card draw it (MB-1190 shares it): the initial of `initial_of` in its chip,
/// `name` beside it, then its state's mark and words in the tone's colour, then its button. Only a failure is red.
#[allow(clippy::too_many_arguments)]
pub(crate) fn row(ctx: &Rc<PostCtx>, p: &Palette, id: SharedString, initial_of: &str, name: &str, words: String, tone: Tone, button: Option<RowButton>) -> gpui::Div {
    let colour = match tone {
        Tone::Done => p.done,
        Tone::Failed => p.alert,
        Tone::Expired => p.warm,
        Tone::Finishing => p.text,
        Tone::Waiting | Tone::Cancelled | Tone::Lapsed => p.dim,
    };
    let mark = match tone {
        Tone::Failed => Some(("xmark", p.alert)),
        Tone::Expired => Some(("clock", p.warm)),
        Tone::Lapsed => Some(("clock", p.dim)),
        Tone::Cancelled => Some(("minus.circle", p.dim)),
        Tone::Finishing => Some(("arrow.triangle.2.circlepath", p.accent)),
        _ => None,
    };
    let initial = initial_of.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
    // too narrow for its words beside its name (a large zoom, a narrow column), they go on the next line, never squeezed
    let mut row = div()
        .border_t_1()
        .border_color(p.edge)
        .flex()
        .flex_wrap()
        .items_center()
        .gap(pt(Space::S))
        .px(pt(Space::M))
        .py(pt(Space::S))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(pt(22.))
                .rounded(pt(Radius::CHIP))
                .border_1()
                .border_color(p.edge)
                .bg(p.top)
                .typed(TypeStyle::Caption, p)
                .font_weight(FontWeight::BOLD)
                .child(initial),
        )
        .child(div().flex_none().w(pt(110.)).truncate().typed(TypeStyle::Callout, p).font_weight(FontWeight::SEMIBOLD).child(name.to_string()))
        .child(
            div()
                .flex()
                .flex_1()
                .min_w(pt(100.))
                .items_center()
                .gap(pt(Space::XS))
                .typed(TypeStyle::Footnote, p)
                .text_color(colour)
                .when_some(mark, |d, (m, c)| d.child(icon(m).size(TypeStyle::Caption.size()).color(c)))
                .child(div().flex_1().min_w_0().child(words)),
        );
    if let Some(RowButton { words: w, key, ringed, event: e }) = button {
        let c2 = ctx.clone();
        let b = div()
            .id(id)
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(pt(Space::XS))
            .cursor_pointer()
            .typed(TypeStyle::Footnote, p)
            .font_weight(FontWeight::SEMIBOLD)
            .when(ringed, |d| d.child(ring::mark(ctx, p, false, 0.)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                c2.emit(e.clone(), cx);
            })
            .child(w)
            // its key, as the sign-in pane's bar shows Save's and Cancel's
            .when_some(key, |d, k| d.child(div().font_weight(FontWeight::NORMAL).text_color(p.dim).child(k)));
        // Sign in is the card's one blue; Open the page again a link; the rest plain buttons
        row = row.child(match w {
            SIGN_IN => b.px(pt(Space::M)).py(pt(5.)).rounded(pt(Radius::CONTROL)).bg(p.accent).text_color(p.ink),
            OPEN_AGAIN => b.font_weight(FontWeight::NORMAL).text_color(p.dim).underline(),
            _ => b.px(pt(Space::M)).py(pt(5.)).rounded(pt(Radius::CONTROL)).bg(p.top).border_1().border_color(p.edge),
        });
    }
    row
}

/// A row's button's item id, for h/l
fn item_id(row: &str) -> String {
    format!("button {row}")
}

/// What h/l ring on the card: its buttons, then its fold.
pub fn items(post: &Post, ctx: &PostCtx) -> Vec<Item> {
    let Some(card) = of(post, ctx) else { return vec![] };
    let board = ctx.board.borrow().connection().board;
    let mut out: Vec<Item> = card
        .rows
        .iter()
        .filter_map(|r| card.button(r, &board).map(|(w, e)| Item { id: item_id(&r.id), kind: Kind::Button, opens: e, label: format!("{w}: {}", r.name) }))
        .collect();
    if card.folds() {
        out.push(Item { id: "sign-ins fold".into(), kind: Kind::More(card.fold_key()), opens: PostEvent::Pressed, label: card.for_line() });
    }
    out
}

/// The card, under the post's words.
pub fn card(post: &Post, activity: Option<&PostActivity>, ctx: &Rc<PostCtx>, p: &Palette, index: usize, now: i64) -> Option<AnyElement> {
    let card = of_with(post, activity, ctx)?;
    let (title, under) = card.headline(now);
    let board = ctx.board.borrow().connection().board;
    let rule = |d: gpui::Div| d.border_t_1().border_color(p.edge);
    let mut col = div()
        .id(SharedString::from(format!("{}-sign-ins", post.id)))
        .flex()
        .flex_col()
        .w_full()
        .max_w(pt(520.))
        .rounded(pt(Radius::CARD))
        .bg(p.surface)
        .border_1()
        .border_color(p.edge)
        .overflow_hidden()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(pt(Space::XXS))
                .px(pt(Space::M))
                .py(pt(Space::S + 2.))
                .child(div().typed(TypeStyle::Title3, p).font_weight(FontWeight::SEMIBOLD).child(title))
                .when(!under.is_empty(), |d| d.child(div().typed(TypeStyle::Footnote, p).text_color(p.dim).child(under))),
        );
    for r in &card.rows {
        let (words, tone) = card.status(r);
        let button = card.button(r, &board).map(|(w, e)| RowButton { words: w, key: None, ringed: ring::is_ringed(ctx, &post.id, &item_id(&r.id)), event: e });
        let id = SharedString::from(format!("{}-{}", post.id, r.id));
        col = col.child(row(ctx, p, id, &r.name, &r.name, words, tone, button));
    }
    if card.folds() {
        let key = card.fold_key();
        let open = ctx.state.borrow().expanded.contains(&key);
        let (c2, k2) = (ctx.clone(), key.clone());
        let whose = match (&card.agent, card.mine) {
            (Some(a), true) => format!("@{a} asked for them. Each opens in your browser and ends on \u{201c}Pointman is signed in\u{201d}."),
            (Some(a), false) => format!("@{a} asked @{} for them.", card.person),
            (None, _) => format!("Started by @{}.", card.person),
        };
        col = col.child(
            rule(div())
                .id(SharedString::from(format!("{}-sign-ins-fold", post.id)))
                .relative()
                .flex()
                .flex_col()
                .gap(pt(Space::XS))
                .px(pt(Space::M))
                .py(pt(Space::S))
                .typed(TypeStyle::Footnote, p)
                .text_color(p.dim)
                .cursor_pointer()
                .when(ring::is_ringed(ctx, &post.id, "sign-ins fold"), |d| d.child(ring::mark(ctx, p, false, 0.)))
                .on_click(move |_, _, cx| {
                    let mut st = c2.state.borrow_mut();
                    if !st.expanded.remove(&k2) {
                        st.expanded.insert(k2.clone());
                    }
                    drop(st);
                    (c2.refresh)(index, cx);
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(pt(Space::XS))
                        .child(icon(if open { "chevron.down" } else { "chevron.right" }).size(TypeStyle::Caption2.size()).color(p.dim))
                        .child(card.for_line()),
                )
                .when(open, |d| d.child(whose)),
        );
    }
    Some(col.into_any_element())
}

#[cfg(test)]
mod tests {
    use super::*;
    use next_board::pb::__buffa::oneof::block::Family;
    use next_board::{FixtureBoard, SharedBoard};

    fn board() -> SharedBoard {
        Rc::new(std::cell::RefCell::new(FixtureBoard::new().with_sign_ins()))
    }

    fn cards(thread: &str) -> Vec<Card> {
        let b = board();
        let ctx = PostCtx::new(b.clone(), thread);
        b.borrow().posts(thread).iter().filter_map(|p| of(p, &ctx)).collect()
    }

    /// Each of the fixture's posts draws its card: the headline and its line as the design has them, yours.
    #[test]
    fn every_state_has_its_headline() {
        let c = cards("ch_30005");
        // after the fixture is made: its links expire 15 minutes from then
        let now = next_board::unix_now();
        let said: Vec<String> = c.iter().map(|c| c.headline(now).0).collect();
        assert_eq!(said, ["2 sign-ins wait for you", "1 of 3 signed in", "PayPal is signed in", "Mercury's link expired", "Google Drive is signed in"]);
        assert!(c[0].headline(now).1.starts_with("Links expire ") && c[0].headline(now).1.ends_with(", in 15 min"), "{:?}", c[0].headline(now));
        assert_eq!(c[1].headline(now).1, "Mercury failed \u{b7} Google Drive is finishing");
        assert_eq!(c[2].headline(now).1, "cfo can use it on mac-m4");
        assert!(c[3].headline(now).1.ends_with(" \u{b7} for @cfo on mac-m4"), "{:?}", c[3].headline(now));
        assert_eq!(c[4].headline(now).1, "Agents can use it on mac-m4");
        assert_eq!(c.iter().map(Card::folds).collect::<Vec<_>>(), [true, true, false, false, false]);
        assert_eq!(c[0].for_line(), "For @cfo on mac-m4");
    }

    /// A row's state in words: done with its account or not, failed in core's words, expired.
    #[test]
    fn rows_say_their_state() {
        let c = cards("ch_30005");
        let s = |card: &Card, i: usize| card.status(&card.rows[i]).0;
        assert_eq!(s(&c[0], 0), "Not signed in");
        assert_eq!(s(&c[1], 0), "You cancelled on Mercury's page");
        assert_eq!(s(&c[1], 1), "Finishing in your browser\u{2026}");
        assert!(s(&c[1], 2).starts_with("\u{2713} Signed in \u{b7} "));
        assert!(s(&c[4], 0).starts_with("\u{2713} as example \u{b7} "));
        assert_eq!(s(&c[3], 0), "Expired");
    }

    /// Only its person gets buttons: Sign in opens the go link (on this board, for OpenSignIn), Ask for a new link
    /// @mentions the agent; anyone else sees whom they wait for, and "@james cancelled…".
    #[test]
    fn only_its_person_gets_the_buttons() {
        let c = cards("ch_30005");
        let b = |card: &Card, i: usize| card.button(&card.rows[i], "https://pointman.ai/").map(|(w, _)| w);
        assert_eq!([b(&c[0], 0), b(&c[1], 0), b(&c[1], 1), b(&c[1], 2), b(&c[3], 0), b(&c[4], 0)],
                   [Some(SIGN_IN), Some(ASK_AGAIN), Some(OPEN_AGAIN), None, Some(ASK_AGAIN), None]);
        let Some((_, PostEvent::Open(link))) = c[0].button(&c[0].rows[0], "https://pointman.ai/") else { panic!() };
        assert_eq!(go_hash(&link), c[0].rows[0].hash);
        assert!(link.starts_with("https://pointman.ai/oauth/go/"));
        let Some((_, PostEvent::AskNewLink { post, text })) = c[3].button(&c[3].rows[0], "") else { panic!() };
        assert_eq!((post.as_str(), text.as_str()), ("post_71004", "@cfo Mercury's sign-in expired. Could you post a new link?"));
        let Some((_, PostEvent::AskNewLink { text, .. })) = c[1].button(&c[1].rows[0], "") else { panic!() };
        assert_eq!(text, "@cfo Mercury's sign-in didn't finish. Could you post a new link?");

        let other = cards("ch_30006");
        let now = next_board::unix_now();
        assert_eq!(other[0].headline(now).0, "2 sign-ins wait for @james-briggs");
        assert!(other.iter().all(|c| c.rows.iter().all(|r| c.button(r, "https://pointman.ai").is_none())));
        assert_eq!(other[1].status(&other[1].rows[0]).0, "@james-briggs cancelled on Mercury's page");
        assert_eq!(other[1].status(&other[1].rows[1]).0, "Finishing\u{2026}");
    }

    /// h/l ring the buttons, then the fold; the go links the card draws aren't in the words, so they aren't ringed.
    #[test]
    fn keys_ring_the_buttons_and_the_fold() {
        let b = board();
        let ctx = PostCtx::new(b.clone(), "ch_30005");
        let posts = b.borrow().posts("ch_30005");
        let ids: Vec<String> = items(&posts[1], &ctx).into_iter().map(|i| i.id).collect();
        assert_eq!(ids, ["button sgn_9103", "button sgn_9104", "sign-ins fold"]);
        let block = posts[1].blocks[0].id.clone();
        assert!(crate::blocks::block_refs(&ctx, &posts[1].id, &block).is_empty());
        let ring: Vec<String> = ring::items(&posts[1], false, &ctx).into_iter().map(|i| i.id).collect();
        assert!(!ring.iter().any(|i| i.contains("/oauth/go/")), "{ring:?}");
        assert!(ring.ends_with(&ids), "{ring:?}");
    }

    /// The words show without the go links and `sgn_N` the card draws (iOS's), and an edit starts from the stored words,
    /// so saving it keeps the sign-in in the post.
    #[test]
    fn the_words_go_without_what_the_card_draws_and_an_edit_keeps_it() {
        let b = board();
        let ctx = PostCtx::new(b.clone(), "ch_30005");
        let posts = b.borrow().posts("ch_30005");
        let shown: Vec<String> = posts
            .iter()
            .map(|p| {
                let Some(Family::Text(t)) = &p.blocks[0].family else { unreachable!() };
                crate::blocks::shown_words(&ctx, &p.id, &p.blocks[0].id, &t.markdown).0
            })
            .collect();
        assert_eq!(shown[0], "Two sign-ins for the finance review, read only.");
        assert_eq!(shown[1], "Three sign-ins for the finance review, read only.");
        assert_eq!(shown[2], "Sign in to PayPal so I can read balances for the finance review:");
        assert_eq!(shown[4], "Signed in to Google Drive as example on mac-m4.");
        // the edit's words are the post's own
        let edit = next_board::posts::editable_text(&posts[4]);
        assert_eq!(edit, "Signed in to Google Drive as example on mac-m4. sgn_9108");
        let link = next_board::posts::editable_text(&posts[2]);
        assert!(link.ends_with(": https://pointman.ai/oauth/go/e76e1b9074c1a918f74cc3686e7f5009aa07ad7f44ed61db4def91f1e22c8b9b"), "{link}");
        // a board that hasn't summed the sign-in up draws no card, so its link stays
        let bare = PostCtx::new(Rc::new(std::cell::RefCell::new(FixtureBoard::new())), "ch_30005");
        assert!(drawn(&bare, &posts[2].id, &posts[2].blocks[0].id, &link).is_empty());
    }

    #[test]
    fn a_go_link_is_its_hash_on_any_board() {
        let h = "a".repeat(64);
        assert_eq!(go_hash(&format!("https://x.example/oauth/go/{h}")), Some(h.clone()));
        assert_eq!(go_hash(&format!("https://x.example/oauth/go/{h}?k=1")), None);
        assert_eq!(go_hash("sgn_12"), None);
    }

    #[test]
    fn time_left_reads_short() {
        assert_eq!((left(900, 0), left(3600, 0), left(3900, 0), left(0, 10)), (", in 15 min".into(), ", in 1 h".into(), ", in 1 h 5 min".into(), String::new()));
    }
}
