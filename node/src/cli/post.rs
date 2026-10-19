//! `pointman post '#channel' text…`: a post from a script or a hook, as this machine (or `--token`'s
//! member), as `mb post` does. With no text, it's what's on stdin. `--task PFE-12` says which project item
//! it's about, as post_message's task_id does.

use std::io::Read;

use anyhow::{bail, Result};
use serde_json::{json, Value};

use super::api::Core;

pub fn run(core: &Core, channel: &str, text: &[String], reply_to: Option<i64>, task: Option<&str>) -> Result<()> {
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
    let m = core.post(&format!("/v1/node/channels/{id}/messages"), &post)?;
    println!("posted [{}] in {}", m["id"], ch["title"].as_str().unwrap_or(channel));
    Ok(())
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
