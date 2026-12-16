//! An extension's `page` pane (EXT-220; docs/dev/panes.md, "On the node" and "Safety"), as iOS's PanePage.swift has
//! it: the page's files come through the pane's own frames (`paneCtl get {path, req}` out, `pane file` back in parts),
//! what it posts (`window.postMessage({kind, block, value})`) becomes the pane's input, and its node's messages
//! (`pane message {data}`) are handed to it as `pointman` events. This is what the board and the web view share; the
//! web view's sandbox is next-panes' web.rs.

use std::collections::VecDeque;

use serde_json::{Value, json};

/// A page's file, all its parts joined.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageFile {
    pub status: u16,
    /// its media type, as the node said it (`text/html; charset=utf-8`)
    pub content_type: String,
    pub data: Vec<u8>,
}

/// Why a file didn't come: the pane closed, or 30 s passed with no last part (Swift's URLError.timedOut).
pub const FILE_GONE: &str = "The pane's file didn't come.";

/// What a page posts, as its pane's input (stream.proto's PaneInput in JSON), or None if it isn't one: iOS's
/// `PanePageSandbox.input`, which takes these four kinds only (core's list passes them), each on a named block.
pub fn page_input(body: &Value) -> Option<Value> {
    let kind = body["kind"].as_str()?;
    let block = body["block"].as_str().filter(|b| !b.is_empty())?;
    let value = &body["value"];
    let value = match kind {
        "tap" => value.clone(),
        "submit" if value.is_object() => value.clone(),
        "select" => Value::String(value.as_str()?.to_string()),
        "scroll_end" => Value::Null,
        _ => return None,
    };
    Some(json!({"kind": kind, "fields": {"block": block, "value": value}}))
}

/// How many of the node's messages wait for a page that hasn't loaded yet; past that the oldest goes.
pub const MESSAGES_KEPT: usize = 64;

/// A page's messages from its node, in order, waiting until it can take them.
#[derive(Debug, Default)]
pub struct Messages {
    waiting: VecDeque<Value>,
}

impl Messages {
    /// one more, the oldest dropped past `MESSAGES_KEPT`
    pub fn push(&mut self, data: Value) {
        if self.waiting.len() == MESSAGES_KEPT {
            self.waiting.pop_front();
        }
        self.waiting.push_back(data);
    }

    /// all of them, oldest first, and none left
    pub fn take(&mut self) -> Vec<Value> {
        self.waiting.drain(..).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_posts_only_ioss_four_kinds_each_on_a_named_block() {
        let tap = page_input(&json!({"kind": "tap", "block": "change", "value": [{"id": "a"}]}));
        assert_eq!(tap, Some(json!({"kind": "tap", "fields": {"block": "change", "value": [{"id": "a"}]}})));
        let submit = page_input(&json!({"kind": "submit", "block": "form", "value": {"name": "x"}}));
        assert_eq!(submit.unwrap()["fields"]["value"], json!({"name": "x"}));
        assert_eq!(page_input(&json!({"kind": "select", "block": "tabs", "value": "b"})).unwrap()["fields"]["value"], json!("b"));
        assert_eq!(page_input(&json!({"kind": "scroll_end", "block": "list", "value": 3})).unwrap()["fields"]["value"], Value::Null);
        // not one: another kind, no block, a submit that isn't fields, a select that isn't text
        assert_eq!(page_input(&json!({"kind": "change", "block": "scene", "value": []})), None);
        assert_eq!(page_input(&json!({"kind": "tap", "block": "", "value": 1})), None);
        assert_eq!(page_input(&json!({"kind": "tap", "value": 1})), None);
        assert_eq!(page_input(&json!({"kind": "submit", "block": "form", "value": "x"})), None);
        assert_eq!(page_input(&json!({"kind": "select", "block": "tabs", "value": 2})), None);
        assert_eq!(page_input(&json!("tap")), None);
    }

    #[test]
    fn messages_wait_in_order_and_keep_the_newest_64() {
        let mut m = Messages::default();
        for i in 0..70 {
            m.push(json!(i));
        }
        let all = m.take();
        assert_eq!(all.len(), MESSAGES_KEPT);
        assert_eq!(all.first(), Some(&json!(6)));
        assert_eq!(all.last(), Some(&json!(69)));
        assert!(m.is_empty());
    }
}
