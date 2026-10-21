//! `pointman post '#channel' text…`: a post from a script or a hook, as this machine (or `--token`'s
//! member), as `mb post` does. With no text, it's what's on stdin. `--task PFE-12` says which project item
//! it's about, as post_message's task_id does. `--blocks FILE` draws the file's blocks under the text, as
//! post_message's blocks do (core's post_blocks.py checks them, and refuses the post saying where and why).

use std::io::Read;
use std::path::Path;

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

use super::api::Core;

pub fn run(
    core: &Core,
    channel: &str,
    text: &[String],
    reply_to: Option<i64>,
    task: Option<&str>,
    blocks: Option<&Path>,
) -> Result<()> {
    let blocks = blocks.map(read_blocks).transpose()?;
    let ch = channel_for(core, channel)?;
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
    let id = ch["id"].as_i64().unwrap_or_default();
    let mut post = json!({"body": body, "thread_id": reply_to});
    if let Some(task) = task {
        post["item"] = json!(task);
    }
    if let Some(blocks) = blocks {
        post["blocks"] = blocks;
    }
    let m = core.post(&format!("/v1/node/channels/{id}/messages"), &post)?;
    println!("posted [{}] in {}", m["id"], ch["title"].as_str().unwrap_or(channel));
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

/// `#name` (or `name`) is a channel; `@handle` is a DM with them, opened if it isn't yet.
pub fn channel_for(core: &Core, reference: &str) -> Result<Value> {
    let r = reference.trim();
    if let Some(handle) = r.strip_prefix('@') {
        return core.post("/v1/node/dms", &json!({"handle": handle}));
    }
    let name = r.trim_start_matches('#').to_lowercase();
    let channels = core.get("/v1/node/channels")?;
    match channels.as_array().into_iter().flatten().find(|c| c["name"] == name.as_str()) {
        Some(c) => Ok(c.clone()),
        None => bail!("no channel {r}"),
    }
}
