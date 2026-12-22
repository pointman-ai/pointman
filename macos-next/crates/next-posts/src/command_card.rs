//! MB-1190: a command's card, where it was run, from Return on: one post, edited in place as core moves it. A form's verb
//! (`/gdrive add aurelio`) is titled by the extension and the label, "Google Drive · aurelio"; any other verb by its
//! extension. Under the title, who ran it and the command as typed ("You ran /gdrive add aurelio"); then one row, drawn
//! as the sign-in card draws its rows (sign_in_card.rs): In progress, Signed in or Added, Failed (the only red),
//! Cancelled or Expired (grey). Whoever ran it gets Cancel while it runs (X), when it has a job, a form or a sign-in to
//! stop, and, on a form's that failed or expired, Try again (A), which opens the same form for the same card. h/l ring
//! them too, and ↩ presses the ringed one.
//!
//! Core writes the words for agents and search in the post's text block too; a form's card says the same, so that
//! block isn't drawn (`hides_words`).

use std::rc::Rc;

use gpui::{AnyElement, FontWeight, IntoElement, SharedString, div, prelude::*};
use next_board::Post;
use next_board::pb::{self, __buffa::oneof::block::Family, extension_answer::State, sign_in_summary::State as SignIn};
use next_theme::Palette;
use next_theme::tokens::{Radius, Space, TypeStyle, Typed, pt};

use crate::ctx::{CommandAct, PostCtx, PostEvent};
use crate::ring::{Item, Kind};
use crate::sign_in_card::{RowButton, Tone, row};

pub const CANCEL: &str = "Cancel";
pub const TRY_AGAIN: &str = "Try again";
/// the keys that press them on the selected post (the app's `card_key`)
pub const CANCEL_KEY: &str = "x";
pub const TRY_AGAIN_KEY: &str = "a";
/// their ring ids (h/l)
pub const CANCEL_ID: &str = "button cancel";
pub const TRY_AGAIN_ID: &str = "button try-again";

/// A command's card as its row says it.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub post: String,
    /// "Google Drive · aurelio", or "Trace"
    pub title: String,
    /// "You ran /gdrive add aurelio", "@james-briggs ran /gdrive add aurelio"
    pub meta: String,
    /// the extension's name, for the row's chip
    pub name: String,
    /// "In progress", "Signed in", "Added", "Done", "Failed", "Cancelled", "Expired"
    pub status: &'static str,
    /// what's under it: "Waiting for james", "as aurelio on mac-m4", core's why
    pub under: String,
    pub tone: Tone,
    /// whoever ran it is reading
    pub mine: bool,
    /// a form's verb's card: what Try again opens
    pub form: Option<CommandAct>,
    /// it has something to stop: a job, a form or a sign-in (`/add`, `/remove` and `/upgrade` have none, and can't be)
    pub cancellable: bool,
}

/// The ExtensionAnswer in `post`, if it has one.
pub fn answer_of(post: &Post) -> Option<&pb::ExtensionAnswer> {
    post.blocks.iter().find_map(|b| match &b.family {
        Some(Family::ExtensionAnswer(a)) => Some(&**a),
        _ => None,
    })
}

/// Whether `post` is a form's verb's card, whose text block says what the card does (and so isn't drawn).
pub fn hides_words(post: &Post) -> bool {
    answer_of(post).is_some_and(|a| a.form.as_deref().is_some_and(|f| !f.is_empty()))
}

/// The card `a` (in `post`) draws, as `ctx`'s reader sees it.
pub fn of(post: &str, a: &pb::ExtensionAnswer, ctx: &PostCtx) -> Card {
    let who = a.asked_by.as_option().map(|m| ctx.member_handle(&m.id, &m.name)).unwrap_or_default();
    let mine = !who.is_empty() && who == ctx.me;
    let machine = a.machine.as_option().map(|m| if m.name.is_empty() { m.id.clone() } else { m.name.clone() }).unwrap_or_default();
    let name = if a.name.is_empty() { a.extension.as_option().map(|e| e.id.clone()).unwrap_or_default() } else { a.name.clone() };
    let form = a.form.clone().filter(|f| !f.is_empty());
    let label = a.label.clone().filter(|l| !l.is_empty());
    let title = match (&form, &label) {
        (Some(_), Some(l)) => format!("{name} \u{b7} {l}"),
        _ => name.clone(),
    };
    let typed = a.text.clone().filter(|t| !t.trim().is_empty()).unwrap_or_else(|| a.command.clone());
    // "You ran /gdrive add aurelio", "@james-briggs ran …", as the iPhone's card says it
    let meta = match (mine, who.is_empty()) {
        (true, _) => format!("You ran {typed}"),
        (false, false) => format!("@{who} ran {typed}"),
        (false, true) => typed,
    };
    // its sign-in as core sums it up: whether it waits or is finishing, and the account it signed in as
    let sign_in = a.sign_in.as_option().and_then(|s| ctx.board.borrow().sign_in_summary(&s.id));
    let on = |what: Option<String>| match what {
        Some(w) if !machine.is_empty() => format!("as {w} on {machine}"),
        Some(w) => format!("as {w}"),
        None if !machine.is_empty() => format!("On {machine}"),
        None => String::new(),
    };
    let why = a.error.clone().filter(|e| !e.trim().is_empty());
    let (status, under, tone) = match a.state.as_known().unwrap_or(State::STATE_RUNNING) {
        State::STATE_FAILED if a.cancelled == Some(true) => ("Cancelled", if mine { "By you".into() } else { format!("By {who}") }, Tone::Cancelled),
        State::STATE_FAILED if a.expired == Some(true) => ("Expired", "Nobody finished it in time".into(), Tone::Lapsed),
        State::STATE_FAILED => ("Failed", why.unwrap_or_else(|| "It didn't finish.".into()), Tone::Failed),
        State::STATE_DONE if form.is_some() => {
            let account = sign_in.as_ref().and_then(|s| s.account.clone()).filter(|a| !a.is_empty()).or(label.clone());
            (if a.sign_in.is_set() { "Signed in" } else { "Added" }, format!("\u{2713} {}", on(account)), Tone::Done)
        }
        State::STATE_DONE => ("Done", format!("\u{2713} {}", on(None)), Tone::Done),
        _ if sign_in.as_ref().is_some_and(|s| s.state.as_known() == Some(SignIn::STATE_FINISHING)) => ("In progress", "Finishing".into(), Tone::Finishing),
        _ if form.is_some() => ("In progress", if mine { "Waiting for you".into() } else { format!("Waiting for {who}") }, Tone::Finishing),
        _ => ("In progress", if machine.is_empty() { "Running".into() } else { format!("Running on {machine}") }, Tone::Finishing),
    };
    let cancellable = a.job.is_set() || form.is_some() || a.sign_in.is_set();
    let form = form.map(|form| CommandAct::TryAgain {
        ext: a.extension.as_option().map(|e| e.id.clone()).unwrap_or_default(),
        form,
        label: label.clone(),
        machine: machine.clone(),
    });
    Card { post: post.to_string(), title, meta, name, status, under: under.trim().to_string(), tone, mine, form, cancellable }
}

impl Card {
    /// Its button, only for whoever ran it: Cancel while it runs and has something to stop (a job, a form or a sign-in),
    /// Try again on a form's that failed or expired.
    pub fn button(&self) -> Option<(&'static str, &'static str, &'static str, PostEvent)> {
        if !self.mine {
            return None;
        }
        let post = self.post.clone();
        match self.tone {
            Tone::Finishing | Tone::Waiting if self.cancellable => Some((CANCEL, CANCEL_KEY, CANCEL_ID, PostEvent::Command { post, act: CommandAct::Cancel })),
            Tone::Failed | Tone::Lapsed => {
                let act = self.form.clone()?;
                Some((TRY_AGAIN, TRY_AGAIN_KEY, TRY_AGAIN_ID, PostEvent::Command { post, act }))
            }
            _ => None,
        }
    }
}

/// `post`'s card, if it has one, as `ctx`'s reader sees it.
pub fn of_post(post: &Post, ctx: &PostCtx) -> Option<Card> {
    answer_of(post).map(|a| of(&post.id, a, ctx))
}

/// What h/l ring on the card: its button.
pub fn items(post: &Post, ctx: &PostCtx) -> Vec<Item> {
    let Some(card) = of_post(post, ctx) else { return vec![] };
    card.button().map(|(w, _, id, e)| Item { id: id.into(), kind: Kind::Button, opens: e, label: format!("{w}: {}", card.title) }).into_iter().collect()
}

/// The key `key` on the selected post: its card's button's event, when that's its key.
pub fn key_event(post: &Post, ctx: &PostCtx, key: &str) -> Option<PostEvent> {
    let (_, k, _, e) = of_post(post, ctx)?.button()?;
    (k == key).then_some(e)
}

impl crate::ThreadView {
    /// A key on the selected post (no modifiers): its command card's X or A, as the button would press it.
    pub fn command_key(&self, key: &str) -> Option<PostEvent> {
        let post = self.selected.and_then(|i| self.posts.get(i))?;
        key_event(post, &self.ctx, key)
    }
}

/// The card, in the post's blocks.
pub fn view(post: &str, a: &pb::ExtensionAnswer, ctx: &Rc<PostCtx>, p: &Palette) -> AnyElement {
    let card = of(post, a, ctx);
    let button = card.button().map(|(w, k, id, e)| RowButton { words: w, key: Some(k_label(k)), ringed: crate::ring::is_ringed(ctx, post, id), event: e });
    div()
        .id(SharedString::from(format!("{post}-command")))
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
                .child(div().typed(TypeStyle::Title3, p).font_weight(FontWeight::SEMIBOLD).child(card.title.clone()))
                .when(!card.meta.is_empty(), |d| d.child(div().typed(TypeStyle::Footnote, p).text_color(p.dim).child(card.meta.clone()))),
        )
        .child(row(ctx, p, SharedString::from(format!("{post}-command-button")), &card.name, card.status, card.under.clone(), card.tone, button))
        .into_any_element()
}

/// A key as its button shows it: X, A
fn k_label(k: &str) -> &'static str {
    match k {
        CANCEL_KEY => "X",
        TRY_AGAIN_KEY => "A",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use next_board::{FixtureBoard, SharedBoard};

    fn board() -> SharedBoard {
        Rc::new(std::cell::RefCell::new(FixtureBoard::new().with_command_cards()))
    }

    fn cards(thread: &str) -> Vec<Card> {
        let b = board();
        let ctx = PostCtx::new(b.clone(), thread);
        b.borrow().posts(thread).iter().filter_map(|p| of_post(p, &ctx)).collect()
    }

    /// Each state says its word, what's under it and its tone, as the spec's table has them.
    #[test]
    fn every_state_says_its_word() {
        let c = cards("ch_30008");
        let said: Vec<(&str, &str, Tone)> = c.iter().map(|c| (c.status, c.under.as_str(), c.tone)).collect();
        assert_eq!(said, [
            ("In progress", "Waiting for you", Tone::Finishing),
            ("In progress", "Finishing", Tone::Finishing),
            ("Signed in", "\u{2713} as aurelio on mac-m4", Tone::Done),
            ("Added", "\u{2713} as work on mac-m4", Tone::Done),
            ("Failed", "Google said the sign-in was turned down.", Tone::Failed),
            ("Cancelled", "By you", Tone::Cancelled),
            ("Expired", "Nobody finished it in time", Tone::Lapsed),
            ("In progress", "Running on mac-m4", Tone::Finishing),
            ("Done", "\u{2713} On mac-m4", Tone::Done),
            ("Failed", "No machine running Trace answered.", Tone::Failed),
        ]);
        assert_eq!((c[0].title.as_str(), c[0].meta.as_str()), ("Google Drive \u{b7} aurelio", "You ran /gdrive add aurelio"));
        assert_eq!((c[7].title.as_str(), c[7].meta.as_str()), ("Trace", "You ran /trace channel"));
    }

    /// Only whoever ran it gets Cancel (while it runs) and Try again (a form's, failed or expired), each with its key.
    #[test]
    fn only_whoever_ran_it_gets_the_buttons() {
        let c = cards("ch_30008");
        let words: Vec<Option<&str>> = c.iter().map(|c| c.button().map(|b| b.0)).collect();
        assert_eq!(words, [Some(CANCEL), Some(CANCEL), None, None, Some(TRY_AGAIN), None, Some(TRY_AGAIN), Some(CANCEL), None, None]);
        let Some((_, key, _, PostEvent::Command { post, act: CommandAct::TryAgain { ext, form, label, machine } })) = c[4].button() else { panic!() };
        assert_eq!((key, post.as_str(), ext.as_str(), form.as_str(), label.as_deref(), machine.as_str()), ("a", "post_73005", "gdrive", "account", Some("aurelio"), "mac-m4"));
        let Some((_, "x", _, PostEvent::Command { act: CommandAct::Cancel, .. })) = c[0].button() else { panic!() };

        // `/add` running has no job, form or sign-in of its own: nothing to cancel
        let b = board();
        let ctx = PostCtx::new(b.clone(), "ch_30008");
        let mut a = answer_of(&b.borrow().posts("ch_30008")[7]).unwrap().clone();
        a.job = Default::default();
        assert!(of("post_73008", &a, &ctx).button().is_none());

        let other = cards("ch_30009");
        assert!(other.iter().all(|c| c.button().is_none()));
        assert_eq!(other[0].under, "Waiting for james-briggs");
        assert_eq!(other[0].meta, "@james-briggs ran /gdrive add aurelio");
        assert_eq!(other[5].under, "By james-briggs");
    }

    /// A form's card draws without its text block; an ordinary verb's answer keeps its words.
    #[test]
    fn a_forms_card_hides_its_words() {
        let b = board();
        let posts = b.borrow().posts("ch_30008");
        assert_eq!(posts.iter().map(hides_words).collect::<Vec<_>>(), [true, true, true, true, true, true, true, false, false, false]);
    }

    /// h/l ring the button; X and A press it on the selected post.
    #[test]
    fn keys_press_the_button() {
        let b = board();
        let ctx = PostCtx::new(b.clone(), "ch_30008");
        let posts = b.borrow().posts("ch_30008");
        assert_eq!(items(&posts[0], &ctx).into_iter().map(|i| i.id).collect::<Vec<_>>(), [CANCEL_ID]);
        assert_eq!(items(&posts[4], &ctx).into_iter().map(|i| i.id).collect::<Vec<_>>(), [TRY_AGAIN_ID]);
        assert!(items(&posts[2], &ctx).is_empty());
        assert!(matches!(key_event(&posts[0], &ctx, "x"), Some(PostEvent::Command { act: CommandAct::Cancel, .. })));
        assert!(key_event(&posts[0], &ctx, "a").is_none());
        assert!(matches!(key_event(&posts[6], &ctx, "a"), Some(PostEvent::Command { act: CommandAct::TryAgain { .. }, .. })));
    }
}
