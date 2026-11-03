//! `pointman post ch_2800 text…` (or `@handle` for your DM with them): a post from a script or a hook, as this
//! machine (or `--token`'s member), as `mb post` does. With no text, it's what's on stdin. `--in-thread N` makes it a
//! reply in post N's thread. `--task PFE-12` says which project item it's about, as create_post's task does.
//! `--blocks FILE` draws the file's blocks under the text, as create_post's blocks do (core's post_blocks.py checks
//! them, and refuses the post saying where and why).

use std::io::Read;
use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};

use super::api::Core;

pub fn run(
    core: &Core,
    channel: &str,
    text: &[String],
    in_thread: Option<&str>,
    task: Option<&str>,
    blocks: Option<&Path>,
) -> Result<()> {
    let blocks = blocks.map(read_blocks).transpose()?;
    let in_thread = in_thread.map(post_number).transpose()?;
    let id = channel_id(core, channel)?;
    let body = if text.is_empty() {
        let mut s = String::new();
        std::io::stdin().read_to_string(&mut s)?;
        s
    } else {
        text.join(" ")
    };
    if body.trim().is_empty() {
        bail!("nothing to post: give the text, or pipe it in");
    }
    let mut post = json!({"body": body, "in_thread": in_thread});
    if let Some(task) = task {
        post["item"] = json!(task);
    }
    if let Some(blocks) = blocks {
        post["blocks"] = blocks;
    }
    let m = core.post(&format!("/v1/node/channels/{id}/messages"), &post)?;
    let thread = m["in_thread"].as_i64().map(|t| format!(", in [{t}]'s thread")).unwrap_or_default();
    println!("posted [{}] in ch_{id}{thread}", m["id"]);
    Ok(())
}

/// A file's blocks: a JSON list of them, or a pane's `{"blocks": [...]}`.
fn read_blocks(path: &Path) -> Result<Value> {
    let raw = std::fs::read_to_string(path).with_context(|| format!("--blocks {}", path.display()))?;
    let v: Value = serde_json::from_str(&raw).with_context(|| format!("--blocks {}: not JSON", path.display()))?;
    match v {
        Value::Array(_) => Ok(v),
        Value::Object(mut o) if o.get("blocks").is_some_and(Value::is_array) => Ok(o.remove("blocks").unwrap()),
        _ => bail!("--blocks {}: a JSON list of blocks (or {{\"blocks\": [...]}})", path.display()),
    }
}

/// A channel by its id as typed, `ch_2800` or `2800`: its number. Names repeat, so a channel is never found by one.
pub fn channel_number(reference: &str) -> Result<i64> {
    let r = reference.trim();
    let n = r.strip_prefix("ch_").unwrap_or(r);
    n.parse::<i64>()
        .ok()
        .filter(|n| *n > 0)
        .ok_or_else(|| anyhow!("{r}: a channel is its id (ch_2800, or 2800), or @handle for your DM with them"))
}

/// The channel to post in: `ch_N` (or N), or `@handle`, your DM with them, opened if it isn't yet (one DM per set of
/// people). Its number.
pub fn channel_id(core: &Core, reference: &str) -> Result<i64> {
    match reference.trim().strip_prefix('@') {
        Some(handle) => {
            let dm = core.post("/v1/node/dms", &json!({"handle": handle}))?;
            dm["id"].as_i64().ok_or_else(|| anyhow!("core opened no DM with @{handle}"))
        }
        None => channel_number(reference),
    }
}

/// A post by its id as typed, `post_33052`, `[33052]` or `33052`: its number (a thread is its first post's).
pub fn post_number(reference: &str) -> Result<i64> {
    let r = reference.trim();
    let n = r.strip_prefix("post_").unwrap_or(r).trim_matches(|c| c == '[' || c == ']');
    n.parse::<i64>()
        .ok()
        .filter(|n| *n > 0)
        .ok_or_else(|| anyhow!("{r}: a post is its id (post_33052, or 33052)"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channels_and_posts_by_their_ids_as_typed() {
        assert_eq!(channel_number("ch_2800").unwrap(), 2800);
        assert_eq!(channel_number(" 2800 ").unwrap(), 2800);
        for bad in ["#general", "general", "thr_2800", "ch_0", "ch_x"] {
            assert!(channel_number(bad).unwrap_err().to_string().contains("a channel is its id"), "{bad}");
        }
        assert_eq!(post_number("post_33052").unwrap(), 33052);
        assert_eq!(post_number("[33052]").unwrap(), 33052);
        assert_eq!(post_number("33052").unwrap(), 33052);
        assert!(post_number("thr_5").is_err() && post_number("0").is_err());
    }
}
