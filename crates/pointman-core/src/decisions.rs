//! DecisionService's AnswerDecision and SettleDecision (typed/conversations.py over v1/conversations.py and
//! decisions.py `answer` and `settle`) for a plain decision: read and changed under Python's writer lock, the answer
//! posted as its reply (post_create.rs `write`, as board.post), with its audit row. A decision for one thing (a
//! secret, an MCP server, a permission, a workflow) or one a workflow run waits on settles through Python's
//! `on_decided`, so it's Python's; so is a node's call and every refusal (Python says it in its words), handed over
//! from under the lock.

use serde_json::{json, Value};

use pointman_types::pb::answer_decision_request::Answer;
use pointman_types::pb::settle_decision_request::Outcome;

use crate::error::ApiError;
use crate::linked::linked;
use crate::today::py_space;
use crate::workspace::{invalid, rules, Workspace};
use crate::{now, py, Call, Tx};

/// decisions.MAX_TEXT: an answer's own words, at most.
const MAX_TEXT: usize = 2000;

/// decisions.words: each line's spaces closed up, runs of blank lines down to one, none at either end. None for words
/// with line breaks only Python's `splitlines` reads.
fn words(text: &str) -> Option<String> {
    if text.contains(['\r', '\x0b', '\x0c', '\x1c', '\x1d', '\x1e', '\u{85}', '\u{2028}', '\u{2029}']) {
        return None;
    }
    let mut out = text
        .split('\n')
        .map(|l| l.split(py_space).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join("\n");
    while out.contains("\n\n\n") {
        out = out.replace("\n\n\n", "\n\n");
    }
    Some(out.trim_matches('\n').to_string())
}

/// A request protovalidate takes (a decision named as a post, a choice from 1 to 4 or words up to 2000), else Python's
/// 422; and a person's or an agent's call, not a node's.
fn checked(
    call: &Call,
    w: &pointman_types::pb::WorkspaceRef,
    decision: Option<&pointman_types::pb::PostRef>,
    choice: Option<i32>,
    text: Option<&str>,
) -> Result<String, ApiError> {
    let mut found = vec![];
    rules(&mut found, "workspace", w);
    invalid(found)?;
    let id = decision.map(|d| d.id.clone()).unwrap_or_default();
    let shaped = id.strip_prefix("post_").is_some_and(|n| !n.starts_with('0') && n.parse::<i64>().is_ok());
    let fits = match (choice, text) {
        (Some(c), None) => (1..=4).contains(&c),
        (None, Some(t)) => t.chars().count() <= MAX_TEXT,
        _ => false,
    };
    if !shaped || !fits {
        return Err(ApiError::to_python("a request protovalidate refuses"));
    }
    if call.p.is_node() {
        return Err(ApiError::to_python("a node's call"));
    }
    Ok(id)
}

/// Under the lock: decision `id`, open and plain, that `me` may answer (`asker_too`: or settle, as its asker): its
/// channel, its thread (its own when it's in the channel itself), its meta and `me`'s handle; or why it's Python's.
async fn open_plain(
    tx: &Tx<'_>,
    id: i64,
    me: i64,
    asker_too: bool,
) -> Result<Result<(i64, i64, Value, String), &'static str>, ApiError> {
    let r = tx.query_one("SELECT channel_id, in_thread, deleted, meta FROM messages WHERE id = $1", &[&id]).await?;
    let (channel, in_thread, deleted, meta): (i64, Option<i64>, i32, Option<String>) =
        (r.get(0), r.get(1), r.get(2), r.get(3));
    let Some(meta) = meta.as_deref().map_or(Some(json!({})), |m| serde_json::from_str::<Value>(m).ok()) else {
        return Ok(Err("a decision's meta serde can't read"));
    };
    let d = meta.get("decision").filter(|d| d.is_object() && crate::extensions::truthy(d));
    let Some(d) = d.filter(|_| deleted == 0) else { return Ok(Err("a post that isn't a decision (Python's refusal)")) };
    if d.get("status").and_then(Value::as_str) != Some("open") {
        return Ok(Err("a decision answered or settled already (Python's refusal)"));
    }
    let handle: String = tx.query_one("SELECT handle FROM members WHERE id = $1", &[&me]).await?.get(0);
    let mine = d.get("for").and_then(Value::as_array).is_some_and(|f| f.iter().any(|m| m.as_i64() == Some(me)))
        || (asker_too && d.get("asker").and_then(Value::as_str) == Some(handle.as_str()));
    if !mine || d.get("asker").and_then(Value::as_str).is_none() || !d.get("options").is_some_and(Value::is_array) {
        return Ok(Err("a decision this member may not decide (Python's refusal)"));
    }
    if let Some(why) = crate::post_thread::python_settles(tx, id, &meta).await? {
        return Ok(Err(why));
    }
    Ok(Ok((channel, in_thread.unwrap_or(id), meta, handle)))
}

/// Option `n` of the decision's options, from 1.
fn option(meta: &Value, n: i32) -> Option<String> {
    let o = meta["decision"]["options"].as_array()?.get(usize::try_from(n).ok()?.checked_sub(1)?)?;
    Some(o.as_str().map_or_else(|| o.to_string(), str::to_string))
}

/// The decision's ask after the write, and what the response links.
async fn answered(call: &Call, w: &Workspace, mut out: Value, meta: &Value, of: &str) -> Result<Value, ApiError> {
    out["ask"] = crate::posts::decision_ask(call, meta.as_object().unwrap_or(&serde_json::Map::new())).await?;
    out["linked"] = linked(call, w, &[(&out, of)]).await?;
    Ok(out)
}

pub async fn answer_decision(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::AnswerDecisionRequest = call.parse(given)?;
    let (choice, text) = match &req.answer {
        Some(Answer::Choice(c)) => (Some(*c), None),
        Some(Answer::Text(t)) => (None, Some(t.as_str())),
        None => (None, None),
    };
    let decision = checked(&call, &req.workspace, req.decision.as_option(), choice, text)?;
    let w = call.workspace(&req.workspace).await?;
    let (id, _, _) = crate::channels::post_row(&call, &w, &decision).await?;
    let (me, p) = (call.p.member_id, call.p.clone());
    let wrote = call.wrote.clone();
    let tx = call.write().await?;
    let (channel, thread, mut meta, handle) = match open_plain(&tx, id, me, false).await? {
        Ok(found) => found,
        Err(why) => return Err(tx.hand_over(&wrote, why).await),
    };
    // decisions.answer: "Option 2: its label", or their own words, posted as their reply mentioning the asker
    let said = match (choice, text.map(words)) {
        (Some(n), _) => option(&meta, n).map(|label| (format!("Option {n}: {label}"), label)),
        (None, Some(Some(t))) if !t.is_empty() => Some((t.clone(), t)),
        _ => None,
    };
    let Some((body, label)) = said else {
        return Err(tx.hand_over(&wrote, "an option it hasn't, or no words (Python's refusal)").await);
    };
    let asker = meta["decision"]["asker"].as_str().unwrap_or_default().to_string();
    let text = format!("@{asker} {body}").trim_matches(py_space).to_string();
    let block: pointman_types::pb::Block = serde_json::from_value(json!({"text": {"markdown": text}}))
        .map_err(|_| ApiError::new(500, "internal", "a text block its own types refuse"))?;
    let shown = crate::post_display::checked(std::slice::from_ref(&block));
    let Some(display) = shown.filter(|_| crate::text_refs::python_only(&text).is_none()) else {
        return Err(tx.hand_over(&wrote, "words only Python reads").await);
    };
    let posted = json!({"answer": {"to": id, "choice": choice}});
    let placed = crate::post_create::write(
        &tx,
        me,
        channel,
        Some(thread),
        Some(id),
        false,
        None,
        &text,
        &[],
        display.rows,
        Some(&posted),
    );
    let reply = match placed.await? {
        Ok(reply) => reply,
        Err(why) => return Err(tx.hand_over(&wrote, why).await),
    };
    meta["decision"]["status"] = json!("answered");
    meta["decision"]["answer"] = json!({"member_id": me, "handle": handle, "choice": choice, "text": label,
                                        "at": now(), "message_id": reply});
    let sql = "UPDATE messages SET meta = $1, updated_at = $2 WHERE id = $3";
    tx.execute(sql, &[&py::dumps(&meta, true), &now(), &id]).await?;
    let detail = json!({"choice": choice, "text": text_of(&req.answer)});
    crate::chanwrites::audit(&tx, &p, true, w.id, "decision.answer", &format!("post_{id}"), Some(detail)).await?;
    tx.commit().await?;

    let (mut posts, _) = crate::posts::render(&call, &w, &[reply]).await?;
    let out = json!({"reply": posts.remove(0)});
    let out = answered(&call, &w, out, &meta, "pointman.v1.AnswerDecisionResponse").await?;
    call.answer::<pointman_types::pb::AnswerDecisionResponse>(out)
}

/// The request's own words, as the audit row keeps them (null for a choice).
fn text_of(a: &Option<Answer>) -> Option<&str> {
    match a {
        Some(Answer::Text(t)) => Some(t),
        _ => None,
    }
}

pub async fn settle_decision(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::SettleDecisionRequest = call.parse(given)?;
    let (choice, text) = match &req.outcome {
        Some(Outcome::Choice(c)) => (Some(*c), None),
        Some(Outcome::Text(t)) => (None, Some(t.as_str())),
        None => (None, None),
    };
    let decision = checked(&call, &req.workspace, req.decision.as_option(), choice, text)?;
    let w = call.workspace(&req.workspace).await?;
    let (id, _, _) = crate::channels::post_row(&call, &w, &decision).await?;
    let (me, p) = (call.p.member_id, call.p.clone());
    let wrote = call.wrote.clone();
    let tx = call.write().await?;
    let (_, _, mut meta, handle) = match open_plain(&tx, id, me, true).await? {
        Ok(found) => found,
        Err(why) => return Err(tx.hand_over(&wrote, why).await),
    };
    // decisions.settle (how "marked"): the option's label, or what was decided in words
    let settled = match (choice, text.map(words)) {
        (Some(n), _) => option(&meta, n),
        (None, Some(Some(t))) => Some(t.chars().take(MAX_TEXT).collect::<String>()).filter(|t| !t.is_empty()),
        _ => None,
    };
    let Some(settled) = settled else {
        return Err(tx.hand_over(&wrote, "an option it hasn't, or no words (Python's refusal)").await);
    };
    meta["decision"]["status"] = json!("settled");
    meta["decision"]["answer"] = json!({"member_id": me, "handle": handle, "choice": choice, "text": settled,
                                        "at": now(), "message_id": null, "how": "marked"});
    let sql = "UPDATE messages SET meta = $1, updated_at = $2 WHERE id = $3";
    tx.execute(sql, &[&py::dumps(&meta, true), &now(), &id]).await?;
    let detail = json!({"choice": choice, "text": text});
    crate::chanwrites::audit(&tx, &p, true, w.id, "decision.settle", &format!("post_{id}"), Some(detail)).await?;
    tx.commit().await?;

    let out = answered(&call, &w, json!({}), &meta, "pointman.v1.SettleDecisionResponse").await?;
    call.answer::<pointman_types::pb::SettleDecisionResponse>(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_as_python_closes_them_up() {
        assert_eq!(
            words("  FLUX   on\tthis Mac \n\n\n\n then  ship \n").as_deref(),
            Some("FLUX on this Mac\n\nthen ship")
        );
        assert_eq!(words("\n\n a \n").as_deref(), Some("a"));
        assert_eq!(words("a\r\nb"), None);
    }
}
