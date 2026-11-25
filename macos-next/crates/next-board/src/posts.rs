//! Answering an ask, and your own posts' edit and delete (VEL-83), as the Swift app makes them:
//!   - a decision's option tapped: AnswerDecision {decision, choice} (BoardV1+Board.swift's `answer`): core posts your
//!     answer in the thread as your reply and answers with the decision now. The card shows it answered at once (by
//!     you, that option ticked, its buttons quiet), and core's decision in its place once it answers.
//!   - Edit…: UpdatePost {post, blocks} (`edit`): the post's first text block takes the new words (one put first when
//!     its first block isn't plain text: a heading, a chart), its other blocks kept as they are.
//!   - Delete: DeletePost {post} (`delete`), only once you've said yes to "Delete this post?".
//!
//! Edit… and Delete are on your own posts only (MessageViews.swift's PostMenu: `mine && open && !isDailies`). One core
//! turns down is put back, and its line waits in `take_refused`.

use serde_json::{Value, json};

use crate::{Post, pb};
use pb::__buffa::oneof::block::Family;

/// The starts of a turned-down write's line, as Swift's notices say them (ThreadView.swift's `save`, `remove`; the
/// DecisionCard's failure line). Not "Couldn't delete": that's a workflow's line (workflow_writes::DELETE_REFUSED).
pub const ANSWER_REFUSED: &str = "Couldn't answer";
/// MB-944: a tap that lost the race with the ask's close, as its card says it in place
pub const ANSWER_LATE: &str = "Your answer didn't go: it had closed";
pub const EDIT_REFUSED: &str = "Couldn't save the edit";
pub const REMOVE_REFUSED: &str = "Couldn't remove the post";

/// What Delete asks first (ThreadView.swift's alert), and its detail.
pub const DELETE_ASK: &str = "Delete this post?";
pub const DELETE_DETAIL: &str = "It can't be undone.";

/// Whether `post` is yours: its author is you, by id where the board knows yours, else by handle (the fixture's
/// posts name their authors by handle). A deleted post isn't in core's answers at all.
pub fn is_mine(post: &Post, me: &str, me_id: Option<&str>) -> bool {
    let Some(a) = post.author.as_option() else { return false };
    let by_id = me_id.is_some_and(|id| !id.is_empty() && a.id == id);
    let by_name = !me.is_empty() && a.name == me;
    by_id || by_name
}

/// The words Edit… starts from: the post's first text block, when it's plain text (Swift's EditPostSheet opens on
/// the post's body); "" when it starts with something else.
pub fn editable_text(post: &Post) -> String {
    match post.blocks.first().and_then(|b| b.family.as_ref()) {
        Some(Family::Text(t)) if t.heading.as_option().is_none() => t.markdown.clone(),
        _ => String::new(),
    }
}

/// The post with `text` as its words, as Swift's `edit` makes its blocks: the first block takes them when it's plain
/// text, else a text block goes first; every other block is kept.
pub fn edited(post: &Post, text: &str) -> Post {
    let mut p = post.clone();
    match p.blocks.first_mut().and_then(|b| b.family.as_mut()) {
        Some(Family::Text(t)) if t.heading.as_option().is_none() => t.markdown = text.to_string(),
        _ => p.blocks.insert(0, pb::Block { family: Some(Family::Text(Box::new(pb::Text { markdown: text.to_string(), ..Default::default() }))), ..Default::default() }),
    }
    p
}

/// UpdatePost's request: every block, as the post now has them.
pub fn edit_request(post: &Post) -> Value {
    let blocks = serde_json::to_value(&post.blocks).unwrap_or_else(|_| json!([]));
    json!({"post": {"id": post.id}, "blocks": blocks})
}

/// DeletePost's request.
pub fn delete_request(post: &str) -> Value {
    json!({"post": {"id": post}})
}

/// AnswerDecision's request: the option (from 1), or your own words.
pub fn answer_request(post: &str, choice: Option<i32>, text: Option<&str>) -> Value {
    let mut req = json!({"decision": {"id": post}});
    match (choice, text) {
        (Some(n), _) => req["choice"] = json!(n),
        (None, Some(t)) => req["text"] = json!(t),
        (None, None) => {}
    }
    req
}

/// The open decision a post asks, its block's index: an ask of options (`choice`) still open.
pub fn open_decision(post: &Post) -> Option<usize> {
    post.blocks.iter().position(|b| match &b.family {
        Some(Family::Ask(a)) => a.state == pb::ask::State::STATE_OPEN && matches!(a.kind, Some(pb::__buffa::oneof::ask::Kind::Choice(_))),
        _ => false,
    })
}

/// Why a post's ask can't be answered from here, in words for the status line: answered already, or a kind this
/// doesn't answer yet (a session's question goes signed through AnswerQuestion, a permission through Approve).
pub fn why_not(post: &Post) -> &'static str {
    use pb::__buffa::oneof::ask::Kind;
    match ask_of(post) {
        None => "That post asks nothing",
        Some(a) if a.state != pb::ask::State::STATE_OPEN => "That's been answered already",
        Some(a) => match a.kind {
            Some(Kind::Question(_)) => "That option isn't one of the question's",
            Some(Kind::Permission(_)) => "A permission is approved or declined, not answered",
            _ => "That can't be answered from here",
        },
    }
}

/// The post with its decision answered by `me` as it shows before core says so: answered, the option ticked (its
/// words as core keeps them: the option's label), how: a tap. None: it asks no open decision, or there's no such option.
pub fn answered(post: &Post, choice: Option<i32>, text: Option<&str>, me: &pb::MemberRef) -> Option<Post> {
    let ix = open_decision(post)?;
    let mut p = post.clone();
    let Some(Family::Ask(a)) = p.blocks[ix].family.as_mut() else { return None };
    let label = match (&a.kind, choice) {
        (Some(pb::__buffa::oneof::ask::Kind::Choice(c)), Some(n)) => Some(c.options.get(usize::try_from(n - 1).ok()?)?.clone()),
        _ => text.map(str::to_string),
    };
    a.state = pb::ask::State::STATE_ANSWERED.into();
    a.answer = pb::ask::Answer { by: me.clone().into(), choice, text: label, how: pb::ask::answer::How::HOW_ANSWER.into(), ..Default::default() }.into();
    Some(p)
}

/// The post with core's decision in place of its ask (AnswerDecision's `ask`): as core has it now.
pub fn with_ask(post: &Post, ask: pb::Ask) -> Post {
    let mut p = post.clone();
    if let Some(b) = p.blocks.iter_mut().find(|b| matches!(b.family, Some(Family::Ask(_)))) {
        b.family = Some(Family::Ask(Box::new(ask)));
    }
    p
}

/// The decision a post asks, as it is (its first ask block).
pub fn ask_of(post: &Post) -> Option<&pb::Ask> {
    post.blocks.iter().find_map(|b| match &b.family {
        Some(Family::Ask(a)) => Some(&**a),
        _ => None,
    })
}

/// The reply core posts for your answer, as it shows before core's own: your words, answering the decision's post
/// (DecisionCard's answer goes in the thread as your reply). The fixture keeps it; a live board takes core's.
pub fn answer_reply(post: &Post, id: &str, words: &str, me: &pb::MemberRef) -> Post {
    let mut p = Post {
        id: id.to_string(),
        channel: post.channel.clone(),
        in_thread: post.in_thread.clone(),
        author: me.clone().into(),
        reply_to: pb::PostRef { id: post.id.clone(), ..Default::default() }.into(),
        ..Default::default()
    };
    p.blocks.push(pb::Block { family: Some(Family::Text(Box::new(pb::Text { markdown: words.to_string(), ..Default::default() }))), ..Default::default() });
    p
}

// ---- a session's question, a permission (VEL-83): signed by this device, as Swift's QuestionCard and PermissionCard

/// The starts of their turned-down lines, as Swift's notices (PermissionCard.swift's `approve`, `decline`).
pub const APPROVE_REFUSED: &str = "Couldn't approve it";
pub const DECLINE_REFUSED: &str = "Couldn't decline it";
/// Approve with no key to sign with, as the card says it (PermissionCard.swift)
pub const NO_KEY: &str = "This Mac has no key to sign with yet: approve it from a paired iPhone, iPad or Mac";

/// A session question's option as it's answered: the question, the option's key and words, and where the session is
/// (its machine's name and pane), which a signed answer names.
#[derive(Clone, Debug, PartialEq)]
pub struct QuestionAnswer {
    pub question: String,
    pub key: String,
    pub label: String,
    pub machine: Option<String>,
    pub pane: Option<String>,
}

/// The open question a post asks, with option `option` (from 1); its machine named as `machine_name` finds it.
pub fn question_answer(post: &Post, option: i32, nodes: &[crate::Node]) -> Option<QuestionAnswer> {
    use pb::__buffa::oneof::ask::Kind;
    let a = ask_of(post).filter(|a| a.state == pb::ask::State::STATE_OPEN)?;
    let Some(Kind::Question(q)) = &a.kind else { return None };
    let o = q.options.get(usize::try_from(option - 1).ok()?)?;
    let machine = machine_name(q.machine.as_option(), nodes);
    Some(QuestionAnswer { question: q.id.clone(), key: o.key.clone(), label: o.label.clone(), machine, pane: q.pane.clone().filter(|p| !p.is_empty()) })
}

/// A card's machine by the name a signature names it by (the node checks its own name; DeviceKey.swift's
/// SignedPayload.make signs `MachineNames.name`): the ref's name, or for a ref core sent by id alone, the name of the
/// workspace node's machine with that id. None: neither, and what it would sign goes unsigned.
pub fn machine_name(m: Option<&pb::MachineRef>, nodes: &[crate::Node]) -> Option<String> {
    let m = m?;
    if !m.name.is_empty() {
        return Some(m.name.clone());
    }
    nodes.iter().filter_map(|n| n.machine.as_option()).find(|r| !m.id.is_empty() && r.id == m.id && !r.name.is_empty()).map(|r| r.name.clone())
}

/// An open question's card while its answer can't be signed: no machine named (core joins in its name, so a session
/// on a machine core doesn't know has none) or no pane. Swift answers those unsigned without a word.
pub const UNSIGNED: &str = "Your answer goes unsigned: the question doesn't name its machine and pane";

/// Whether an answer to `q` is signed, given a key to sign with: its machine named (`machine_name`) and its pane.
pub fn signs_answer(q: &pb::ask::Question, nodes: &[crate::Node]) -> bool {
    machine_name(q.machine.as_option(), nodes).is_some() && q.pane.as_deref().is_some_and(|p| !p.is_empty())
}

/// MB-944: the one line of an ask that's no longer open, and when (core's answer time, in seconds, where it gives one):
/// "Answered by @x" or "Declined by @x" for an answer, else "Closed: <why>" ("Closed: asked again below"). The card adds
/// the time. `who` names a member as the card does. None: still open.
pub fn closed_why(a: &pb::Ask, who: impl Fn(&pb::MemberRef) -> String) -> Option<(String, Option<i64>)> {
    use pb::__buffa::oneof::ask::Kind;
    use pb::ask::State;
    use pb::ask::answer::How;
    let ans = a.answer.as_option();
    let at = |ans: Option<&pb::ask::Answer>| ans.and_then(|x| x.at.as_option()).map(|t| t.seconds).filter(|s| *s > 0);
    let by = ans.and_then(|x| x.by.as_option()).map(&who).filter(|h| !h.is_empty());
    let named = |what: &str| match &by {
        Some(b) => format!("{what} by @{b}"),
        None => what.to_string(),
    };
    // an answer isn't a close: it says who answered (loupe [70397]); the rest closed with no answer, and say why
    let why = match a.state.as_known() {
        None | Some(State::STATE_OPEN | State::STATE_UNSPECIFIED) => return None,
        Some(State::STATE_ANSWERED) => return Some((named("Answered"), at(ans))),
        Some(State::STATE_DECLINED) => return Some((named("Declined"), at(ans))),
        Some(State::STATE_SETTLED) => match ans.and_then(|x| x.how.as_known()) {
            Some(How::HOW_ASKED_AGAIN) => "asked again below".into(),
            Some(How::HOW_ASKER) => named("settled"),
            Some(How::HOW_REPLY) => match &by {
                Some(b) => format!("decided by a reply from @{b}"),
                None => "decided by a reply".into(),
            },
            Some(How::HOW_MARKED) => named("marked decided"),
            _ => named("decided in the channel"),
        },
        Some(State::STATE_GONE) => match a.kind {
            Some(Kind::Question(_) | Kind::Permission(_)) => "the request ended before an answer".into(),
            _ => "no longer needed".into(),
        },
    };
    Some((format!("Closed: {why}"), at(ans)))
}

/// The option an answered question's answer chose, from 1: core's choice (it sends the option's place and label), or
/// the option with the words Next shows at once (`decided`). None: open, or an answer that's none of its options.
pub fn question_chosen(a: &pb::Ask) -> Option<i32> {
    use pb::__buffa::oneof::ask::Kind;
    let Some(Kind::Question(q)) = &a.kind else { return None };
    let ans = a.answer.as_option()?;
    ans.choice.or_else(|| ans.text.as_deref().and_then(|t| q.options.iter().position(|o| o.label == t)).map(|i| i as i32 + 1))
}

/// What a session's answer signs (TerminalSigning.answerPayload): `next_device::payload` adds ws, machine, ts, nonce.
pub fn answer_fields(q: &QuestionAnswer) -> Vec<(&'static str, Value)> {
    vec![("op", json!("session.answer")), ("question", json!(q.question)), ("pane", json!(q.pane)), ("key", json!(q.key))]
}

/// AnswerQuestion's request, with the signature when there is one (Swift answers unsigned without a pane or a key).
pub fn question_request(q: &QuestionAnswer, signed: Option<Value>) -> Value {
    let mut req = json!({"question": {"id": q.question}, "key": q.key});
    if let Some(s) = signed {
        req["signed"] = s;
    }
    req
}

/// The open permission a post asks.
pub fn open_permission(post: &Post) -> Option<pb::ask::Permission> {
    use pb::__buffa::oneof::ask::Kind;
    let a = ask_of(post).filter(|a| a.state == pb::ask::State::STATE_OPEN)?;
    match &a.kind {
        Some(Kind::Permission(p)) => Some((**p).clone()),
        _ => None,
    }
}

/// What Approve signs (PermissionSigning.addPayload): the card's request, rule, list and file.
pub fn approve_fields(p: &pb::ask::Permission) -> Vec<(&'static str, Value)> {
    vec![("op", json!("permission.add")), ("request", json!(p.id)), ("rule", json!(p.rule)), ("list", json!(p.list)), ("file", json!(p.file))]
}

/// ApprovePermission's request (signed) or DeclinePermission's (`signed` None).
pub fn permission_request(p: &pb::ask::Permission, signed: Option<Value>) -> Value {
    let mut req = json!({"permission": {"id": p.id}});
    if let Some(s) = signed {
        req["signed"] = s;
    }
    req
}

/// The post with its ask decided by `me` as it shows before core says so: a question answered with that option's
/// words, a permission approved (answered) or declined.
pub fn decided(post: &Post, approve: bool, words: Option<&str>, me: &pb::MemberRef) -> Option<Post> {
    let mut p = post.clone();
    let b = p.blocks.iter_mut().find(|b| matches!(&b.family, Some(Family::Ask(a)) if a.state == pb::ask::State::STATE_OPEN))?;
    let Some(Family::Ask(a)) = b.family.as_mut() else { return None };
    a.state = if approve { pb::ask::State::STATE_ANSWERED.into() } else { pb::ask::State::STATE_DECLINED.into() };
    a.answer = pb::ask::Answer { by: me.clone().into(), text: words.map(str::to_string), how: pb::ask::answer::How::HOW_ANSWER.into(), ..Default::default() }.into();
    Some(p)
}

// ---- the fixture's own: core's answers, kept in its threads and side threads

impl crate::FixtureBoard {
    /// you, as the fixture's posts name you
    fn you(&self) -> pb::MemberRef {
        use crate::Board;
        pb::MemberRef { id: "mem_2".into(), name: self.me(), ..Default::default() }
    }

    /// a post wherever the fixture has it: a thread's main stream, a side thread
    pub(crate) fn post_anywhere(&self, post: &str) -> Option<Post> {
        self.posts.iter().flat_map(|(_, l)| l.iter()).chain(self.sides.iter().flat_map(|(_, _, l)| l.iter())).find(|p| p.id == post).cloned()
    }

    /// Each post the fixture has, wherever it is (a thread's main stream, a side thread), to change in place.
    pub(crate) fn each_post(&mut self, mut f: impl FnMut(&mut Vec<Post>)) {
        for (_, list) in self.posts.iter_mut() {
            f(std::sync::Arc::make_mut(list));
        }
        for (_, _, list) in self.sides.iter_mut() {
            f(list);
        }
    }

    /// MB-944: a test's: `post`'s ask closes (STATE_GONE) just before your answer reaches core, as a permission prompt
    /// whose session moved on does; the answer is turned down and said on the card
    pub fn closes_before_answer(&mut self, post: &str) {
        self.closing.push(post.to_string());
    }

    /// MB-944: a test's: core settles `post`'s ask as asked again at `at` (a newer Ask from its asker replaced it), as
    /// its stream would bring it
    pub fn asked_again(&mut self, post: &str, at: &str) {
        let Some(mut p) = self.post_anywhere(post) else { return };
        for b in p.blocks.iter_mut() {
            if let Some(Family::Ask(a)) = b.family.as_mut() {
                a.state = pb::ask::State::STATE_SETTLED.into();
                let mut ans: pb::ask::Answer = crate::from(json!({"at": at, "how": "HOW_ASKED_AGAIN"}));
                ans.by = a.asker.clone();
                a.answer = ans.into();
            }
        }
        self.each_post(|l| {
            if let Some(slot) = l.iter_mut().find(|x| x.id == post) {
                *slot = p.clone();
            }
        });
        self.changes += 1;
    }

    /// The first open decision in the fixture's threads: (its thread, its post), for tests and scenarios.
    pub fn first_open_decision(&self) -> Option<(String, String)> {
        self.posts.iter().find_map(|(t, l)| l.iter().find(|p| open_decision(p).is_some()).map(|p| (t.clone(), p.id.clone())))
    }

    pub(crate) fn fixture_answer(&mut self, post: &str, choice: Option<i32>, text: Option<&str>) -> Result<(), String> {
        let me = self.you();
        let p = self.post_anywhere(post).ok_or("That post isn't here")?;
        // MB-944: a new answer clears what the last one was told (shipwright [70394]); a refusal says it again below
        self.answers_refused.remove(post);
        // MB-944: closed as the answer went: core turns it down (the live board's answer comes back refused) and the
        // card shows the ask as core has it now, saying so
        if let Some(i) = self.closing.iter().position(|x| x == post) {
            self.closing.remove(i);
            let mut gone = p.clone();
            for b in gone.blocks.iter_mut() {
                if let Some(Family::Ask(a)) = b.family.as_mut()
                    && a.state == pb::ask::State::STATE_OPEN
                {
                    a.state = pb::ask::State::STATE_GONE.into();
                }
            }
            self.each_post(|l| {
                if let Some(slot) = l.iter_mut().find(|x| x.id == post) {
                    *slot = gone.clone();
                }
            });
            self.answers_refused.insert(post.to_string(), ANSWER_LATE.to_string());
            self.changes += 1;
            return Ok(());
        }
        // a session's question: answered with the option's words, typed into its pane (nothing posted)
        if let Some(q) = choice.and_then(|n| question_answer(&p, n, &[])) {
            let now = decided(&p, true, Some(&q.label), &me).ok_or_else(|| why_not(&p))?;
            self.each_post(|l| {
                if let Some(slot) = l.iter_mut().find(|x| x.id == post) {
                    *slot = now.clone();
                }
            });
            self.changes += 1;
            return Ok(());
        }
        let now = answered(&p, choice, text, &me).ok_or_else(|| why_not(&p))?;
        // VEL-160: answered, it's no longer waiting on you (core's Needs you holds open decisions only)
        if let Some(thread) = p.channel.as_option().map(|t| t.id.clone()) {
            self.needs_kept().retain(|t| *t != thread);
        }
        let words = ask_of(&now).and_then(|a| a.answer.as_option()).and_then(|a| a.text.clone()).unwrap_or_default();
        self.each_post(|l| {
            if let Some(slot) = l.iter_mut().find(|x| x.id == post) {
                *slot = now.clone();
            }
        });
        // your answer, posted as your reply to it (core's AnswerDecision posts it)
        self.next_post += 1;
        let reply = answer_reply(&p, &format!("post_{}", self.next_post), &words, &me);
        self.arrive(reply);
        self.changes += 1;
        Ok(())
    }

    pub(crate) fn fixture_decide(&mut self, post: &str, approve: bool) -> Result<(), String> {
        let me = self.you();
        let p = self.post_anywhere(post).ok_or("That post isn't here")?;
        self.answers_refused.remove(post);
        open_permission(&p).ok_or_else(|| why_not(&p))?;
        let now = decided(&p, approve, None, &me).ok_or_else(|| why_not(&p))?;
        self.each_post(|l| {
            if let Some(slot) = l.iter_mut().find(|x| x.id == post) {
                *slot = now.clone();
            }
        });
        self.changes += 1;
        Ok(())
    }

    pub(crate) fn fixture_edit(&mut self, post: &str, text: &str) -> Result<(), String> {
        use crate::Board;
        let p = self.post_anywhere(post).ok_or("That post isn't here")?;
        if !self.is_mine(&p) {
            return Err("You can only edit your own posts".into());
        }
        let now = edited(&p, text);
        self.each_post(|l| {
            if let Some(slot) = l.iter_mut().find(|x| x.id == post) {
                *slot = now.clone();
            }
        });
        self.changes += 1;
        Ok(())
    }

    pub(crate) fn fixture_delete(&mut self, post: &str) -> Result<(), String> {
        use crate::Board;
        let p = self.post_anywhere(post).ok_or("That post isn't here")?;
        if !self.is_mine(&p) {
            return Err("You can only delete your own posts".into());
        }
        self.each_post(|l| l.retain(|x| x.id != post));
        self.changes += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Board, FixtureBoard, from};

    /// MB-944: an ask in `state`, decided `how` by loupe at 05:01:32 UTC, of `kind` (choice, question or permission)
    fn closed(state: &str, how: Option<&str>, kind: &str) -> pb::Ask {
        let mut v = json!({"state": state, "asker": {"id": "mem_290", "name": "loupe"}});
        v[kind] = match kind {
            "choice" => json!({"options": ["Yes", "No"]}),
            "question" => json!({"text": "Do you want to proceed?", "options": [{"key": "1", "label": "Yes"}], "kind": "KIND_PERMISSION"}),
            _ => json!({"rule": "Bash(rm:*)", "list": "allow"}),
        };
        if let Some(h) = how {
            v["answer"] = json!({"by": {"id": "mem_290", "name": "loupe"}, "at": "2026-11-18T05:01:32Z", "how": h});
        }
        from(v)
    }

    /// MB-944: each way an ask closes says why, and when core gives the time; an answered or declined one says who (it
    /// wasn't closed); an open one says nothing
    #[test]
    fn a_closed_ask_says_why_and_when() {
        let who = |m: &pb::MemberRef| m.name.clone();
        let at = Some(1_794_978_092); // 2026-11-18T05:01:32Z
        let cases = [
            ("STATE_OPEN", None, "choice", None),
            ("STATE_SETTLED", Some("HOW_ASKED_AGAIN"), "choice", Some(("Closed: asked again below", at))),
            ("STATE_SETTLED", Some("HOW_ASKER"), "choice", Some(("Closed: settled by @loupe", at))),
            ("STATE_SETTLED", Some("HOW_REPLY"), "choice", Some(("Closed: decided by a reply from @loupe", at))),
            ("STATE_SETTLED", Some("HOW_MARKED"), "choice", Some(("Closed: marked decided by @loupe", at))),
            ("STATE_SETTLED", None, "choice", Some(("Closed: decided in the channel", None))),
            ("STATE_ANSWERED", Some("HOW_ANSWER"), "choice", Some(("Answered by @loupe", at))),
            ("STATE_DECLINED", Some("HOW_ANSWER"), "permission", Some(("Declined by @loupe", at))),
            ("STATE_GONE", None, "question", Some(("Closed: the request ended before an answer", None))),
            ("STATE_GONE", None, "permission", Some(("Closed: the request ended before an answer", None))),
            ("STATE_GONE", None, "choice", Some(("Closed: no longer needed", None))),
        ];
        for (state, how, kind, want) in cases {
            let got = closed_why(&closed(state, how, kind), who);
            assert_eq!(got, want.map(|(w, t)| (w.to_string(), t)), "{state} {how:?} {kind}");
        }
    }

    fn me() -> pb::MemberRef {
        pb::MemberRef { id: "mem_2".into(), name: "james".into(), ..Default::default() }
    }

    fn post(v: Value) -> Post {
        from(v)
    }

    fn decision() -> Post {
        post(json!({"id": "post_7", "channel": {"id": "ch_9"}, "author": {"id": "mem_5", "name": "velocity"}, "blocks": [
            {"text": {"markdown": "Which?"}},
            {"ask": {"state": "STATE_OPEN", "asker": {"id": "mem_5", "name": "velocity"}, "decides": [{"id": "mem_2", "name": "james"}],
                     "choice": {"options": ["Now", "Later"], "pick": 1}}}]}))
    }

    /// Yours by id when the board knows it, else by handle; someone else's, or one with no author, isn't.
    #[test]
    fn a_post_is_yours_by_your_id_or_your_handle() {
        let mine = post(json!({"id": "post_1", "author": {"id": "mem_2", "name": "james"}}));
        assert!(is_mine(&mine, "james", Some("mem_2")));
        assert!(is_mine(&mine, "james", None), "the fixture's: by handle");
        assert!(is_mine(&mine, "", Some("mem_2")), "by id alone");
        assert!(!is_mine(&mine, "velocity", Some("mem_5")));
        assert!(!is_mine(&decision(), "james", Some("mem_2")), "velocity's");
        assert!(!is_mine(&post(json!({"id": "post_1"})), "james", Some("mem_2")), "no author");
        assert!(!is_mine(&mine, "", Some("")), "nobody known");
    }

    /// Swift's `edit`: the first block's words replaced when it's plain text, its other blocks kept; a heading or
    /// another kind first gets a text block before it.
    #[test]
    fn an_edit_replaces_the_first_plain_text_block_and_keeps_the_rest_as_swifts() {
        let p = decision();
        assert_eq!(editable_text(&p), "Which?");
        let e = edited(&p, "Which one?");
        assert_eq!(e.blocks.len(), 2);
        assert_eq!(editable_text(&e), "Which one?");
        assert!(ask_of(&e).is_some(), "the ask kept");
        let req = edit_request(&e);
        assert_eq!(req["post"]["id"], json!("post_7"));
        assert_eq!(req["blocks"][0]["text"]["markdown"], json!("Which one?"));
        assert!(req["blocks"][1]["ask"].is_object(), "every block goes back: {req}");
        // a heading first: a text block goes before it
        let h = post(json!({"id": "post_8", "blocks": [{"text": {"markdown": "Release", "heading": {"level": 2}}}]}));
        assert_eq!(editable_text(&h), "");
        let e = edited(&h, "Notes");
        assert_eq!(e.blocks.len(), 2);
        assert_eq!(editable_text(&e), "Notes");
        let Some(Family::Text(t)) = &e.blocks[1].family else { panic!("the heading kept") };
        assert_eq!(t.markdown, "Release");
        // no blocks at all: one
        assert_eq!(edited(&post(json!({"id": "post_9"})), "hi").blocks.len(), 1);
    }

    /// AnswerDecision as Swift sends it: the decision's post, and the option from 1 or your own words.
    #[test]
    fn the_answers_request_names_the_decision_and_the_option_or_your_words() {
        assert_eq!(answer_request("post_7", Some(2), None), json!({"decision": {"id": "post_7"}, "choice": 2}));
        assert_eq!(answer_request("post_7", None, Some("neither")), json!({"decision": {"id": "post_7"}, "text": "neither"}));
        assert_eq!(delete_request("post_7"), json!({"post": {"id": "post_7"}}));
    }

    /// Answered as it shows at once: by you, that option and its words, how: a tap; a decision answered already, an
    /// option past the last, or a post with no decision isn't.
    #[test]
    fn a_decision_shows_answered_by_you_with_the_option_you_picked() {
        let p = answered(&decision(), Some(2), None, &me()).expect("open");
        let a = ask_of(&p).unwrap();
        assert_eq!(a.state, pb::ask::State::STATE_ANSWERED);
        let ans = a.answer.as_option().unwrap();
        assert_eq!((ans.choice, ans.text.as_deref(), ans.by.as_option().map(|m| m.id.as_str())), (Some(2), Some("Later"), Some("mem_2")));
        assert_eq!(ans.how, pb::ask::answer::How::HOW_ANSWER);
        assert!(answered(&p, Some(1), None, &me()).is_none(), "answered already");
        assert!(answered(&decision(), Some(3), None, &me()).is_none(), "no third option");
        assert!(answered(&decision(), Some(0), None, &me()).is_none(), "options are from 1");
        assert!(answered(&post(json!({"id": "post_1", "blocks": [{"text": {"markdown": "hi"}}]})), Some(1), None, &me()).is_none());
        let words = answered(&decision(), None, Some("Neither"), &me()).unwrap();
        assert_eq!(ask_of(&words).unwrap().answer.as_option().unwrap().text.as_deref(), Some("Neither"));
        // core's decision in its place
        let core: pb::Ask = from(json!({"state": "STATE_SETTLED", "choice": {"options": ["Now", "Later"]}}));
        assert_eq!(ask_of(&with_ask(&p, core)).unwrap().state, pb::ask::State::STATE_SETTLED);
    }

    fn question() -> Post {
        post(json!({"id": "post_8", "channel": {"id": "ch_9"}, "author": {"id": "mem_5", "name": "velocity"}, "blocks": [
            {"ask": {"state": "STATE_OPEN", "question": {"id": "q_4", "text": "Run it?", "options": [{"key": "1", "label": "Yes"}, {"key": "esc", "label": "No"}],
                     "machine": {"id": "machine_1", "name": "mac-m4"}, "pane": "w1:p2"}}}]}))
    }

    fn permission() -> Post {
        post(json!({"id": "post_9", "channel": {"id": "ch_9"}, "author": {"id": "mem_370", "name": "patchbay"}, "blocks": [
            {"ask": {"state": "STATE_OPEN", "permission": {"id": "perm_3", "rule": "Bash(cargo build:*)", "list": "permissions.allow",
                     "machine": {"id": "machine_1", "name": "mac-m4"}, "file": "~/.claude/settings.json", "why": "builds"}}}]}))
    }

    /// A session's question as Swift answers it: the option's key, the pane and machine its signature names, the
    /// fields TerminalSigning.answerPayload signs; a permission's Approve signs PermissionSigning.addPayload's.
    #[test]
    fn a_question_and_a_permission_carry_what_swift_signs() {
        let q = question_answer(&question(), 2, &[]).expect("open, a second option");
        assert_eq!(q, QuestionAnswer { question: "q_4".into(), key: "esc".into(), label: "No".into(), machine: Some("mac-m4".into()), pane: Some("w1:p2".into()) });
        assert!(question_answer(&question(), 3, &[]).is_none() && question_answer(&question(), 0, &[]).is_none() && question_answer(&decision(), 1, &[]).is_none());
        let fields: serde_json::Map<String, Value> = answer_fields(&q).into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        assert_eq!(Value::Object(fields), json!({"op": "session.answer", "question": "q_4", "pane": "w1:p2", "key": "esc"}));
        assert_eq!(question_request(&q, None), json!({"question": {"id": "q_4"}, "key": "esc"}));
        assert_eq!(question_request(&q, Some(json!({"device": "D"})))["signed"]["device"], json!("D"));
        let p = open_permission(&permission()).expect("open");
        let fields: serde_json::Map<String, Value> = approve_fields(&p).into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        assert_eq!(Value::Object(fields), json!({"op": "permission.add", "request": "perm_3", "rule": "Bash(cargo build:*)", "list": "permissions.allow", "file": "~/.claude/settings.json"}));
        assert_eq!(permission_request(&p, None), json!({"permission": {"id": "perm_3"}}), "Not now: unsigned");
        assert!(open_permission(&decision()).is_none());
        // decided as it shows at once: approved is answered, Not now declined, by you
        let ok = decided(&permission(), true, None, &me()).unwrap();
        assert_eq!(ask_of(&ok).unwrap().state, pb::ask::State::STATE_ANSWERED);
        let no = decided(&permission(), false, None, &me()).unwrap();
        assert_eq!(ask_of(&no).unwrap().state, pb::ask::State::STATE_DECLINED);
        assert!(open_permission(&no).is_none(), "decided: not open");
        assert_eq!(ask_of(&no).unwrap().answer.as_option().unwrap().by.as_option().unwrap().id, "mem_2");
    }

    /// A question core sent with its machine's id alone is signed for that machine by its name, as Swift's
    /// MachineNames gives it: the workspace's node on that machine names it. Neither: no machine, so it goes unsigned.
    #[test]
    fn a_machine_sent_by_id_alone_is_named_by_its_node() {
        let nodes: Vec<crate::Node> = vec![
            from(json!({"id": "node_7", "name": "air", "machine": {"id": "machine_16530", "name": "jamess-macbook-air"}})),
            from(json!({"id": "node_3", "name": "m4", "machine": {"id": "machine_1", "name": "mac-m4"}})),
        ];
        let by_id = |m: Value| question_answer(&post(json!({"id": "post_8", "channel": {"id": "ch_9"}, "blocks": [
            {"ask": {"state": "STATE_OPEN", "question": {"id": "q_4", "text": "Run it?", "options": [{"key": "1", "label": "Yes"}], "machine": m, "pane": "w1:p2"}}}]})), 1, &nodes)
            .unwrap()
            .machine;
        assert_eq!(by_id(json!({"id": "machine_1"})).as_deref(), Some("mac-m4"), "named by its node");
        assert_eq!(by_id(json!({"id": "machine_1", "name": "studio"})).as_deref(), Some("studio"), "its own name first");
        assert_eq!(by_id(json!({"id": "machine_9"})), None, "no node on it");
        assert_eq!(machine_name(None, &nodes), None);
        let q = |m: Value, pane: Value| -> pb::ask::Question { from(json!({"id": "q_4", "text": "Run it?", "machine": m, "pane": pane})) };
        assert!(signs_answer(&q(json!({"name": "mac-m4"}), json!("w1:p2")), &[]), "named, in a pane");
        assert!(signs_answer(&q(json!({"id": "machine_1"}), json!("w1:p2")), &nodes), "named by its node");
        assert!(!signs_answer(&q(json!({"id": "machine_9"}), json!("w1:p2")), &nodes), "no name");
        assert!(!signs_answer(&q(json!({"name": "mac-m4"}), json!("")), &nodes), "no pane");
        assert!(!signs_answer(&from(json!({"id": "q_4", "text": "Run it?", "pane": "w1:p2"})), &nodes), "no machine");
        // the option chosen: as Next shows it at once (its words), as core sends it (its place), none while open
        let shown = decided(&question(), true, Some("No"), &me()).unwrap();
        assert_eq!(question_chosen(ask_of(&shown).unwrap()), Some(2));
        let core: pb::Ask = from(json!({"state": "STATE_ANSWERED", "answer": {"by": {"id": "mem_2", "name": "james"}, "choice": 1, "text": "Yes"},
            "question": {"id": "q_4", "text": "Run it?", "options": [{"key": "1", "label": "Yes"}, {"key": "esc", "label": "No"}]}}));
        assert_eq!(question_chosen(&core), Some(1));
        assert_eq!(question_chosen(ask_of(&question()).unwrap()), None, "open");
        let typed = decided(&question(), true, Some("something else"), &me()).unwrap();
        assert_eq!(question_chosen(ask_of(&typed).unwrap()), None, "none of its options");
        assert_eq!(question_chosen(ask_of(&decision()).unwrap()), None, "a decision isn't a question");
        let unnamed: pb::MachineRef = from(json!({"name": ""}));
        assert_eq!(machine_name(Some(&unnamed), &nodes), None, "no id, no name: not the first node's");
    }

    /// The fixture: an answer marks its decision answered and posts your words as a reply to it; an edit and a
    /// delete change only your own posts.
    #[test]
    fn the_fixture_answers_edits_and_deletes_as_core_would() {
        let mut b = FixtureBoard::new();
        let (thread, post) = b.first_open_decision().expect("the fixture has an open decision");
        let before = b.posts(&thread).len();
        b.answer_ask(&post, Some(1), None).unwrap();
        let after = b.posts(&thread);
        let p = after.iter().find(|p| p.id == post).unwrap();
        assert_eq!(ask_of(p).unwrap().state, pb::ask::State::STATE_ANSWERED);
        assert_eq!(after.len(), before + 1, "your answer, posted");
        let reply = after.last().unwrap();
        assert_eq!(reply.reply_to.as_option().map(|r| r.id.as_str()), Some(post.as_str()));
        assert!(b.is_mine(reply));
        assert_eq!(b.answer_ask(&post, Some(1), None), Err("That's been answered already".into()));
        // your reply edited, then deleted; someone else's post refused
        let id = reply.id.clone();
        b.edit_post(&id, "Now, please").unwrap();
        assert_eq!(editable_text(b.posts(&thread).iter().find(|p| p.id == id).unwrap()), "Now, please");
        assert!(b.edit_post(&post, "mine now").is_err(), "velocity's post");
        assert!(b.delete_post(&post).is_err(), "velocity's post");
        b.delete_post(&id).unwrap();
        assert!(b.posts(&thread).iter().all(|p| p.id != id));
        assert!(b.delete_post(&id).is_err(), "gone");
    }
}
