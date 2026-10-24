//! Core's API as Rust types (TYPES-4, docs/dev/types.md): buffa generates them from proto/pointman/v1 when the node is
//! built (build.rs, from the descriptors core keeps), each in protobuf's standard JSON through serde, with reflection.
//! `pointman::v1` holds the messages (`CreatePostRequest`, `PostId`, …) and our options (`__buffa::ext::CALLERS`);
//! [`pool`] is the descriptors with our own files' comments, which cli/typed.rs builds its commands from.

use std::sync::{Arc, OnceLock};

use buffa_descriptor::DescriptorPool;

include!(concat!(env!("OUT_DIR"), "/types.rs"));

/// The descriptors of proto/pointman/v1 and what they import, with our own files' comments (build.rs).
pub const DESCRIPTORS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/descriptors.pb"));

/// [`DESCRIPTORS`] as buffa's pool, read once.
pub fn pool() -> &'static Arc<DescriptorPool> {
    static POOL: OnceLock<Arc<DescriptorPool>> = OnceLock::new();
    POOL.get_or_init(|| Arc::new(DescriptorPool::decode(DESCRIPTORS).expect("the built-in descriptors are a set")))
}

/// Installs, once, what reads and writes a `google.protobuf.Any` in the standard JSON: the well-known types (Struct,
/// Value, ListValue, Timestamp…), so a Custom block's value (a Struct today) reads back rather than as empty bytes. An
/// extension's own kinds join it with their .proto, later. Called first thing in `main`, and by tests that read one.
pub fn install_registry() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let mut reg = buffa::type_registry::TypeRegistry::new();
        buffa_types::register_wkt_types(&mut reg);
        buffa::type_registry::set_type_registry(reg);
    });
}

#[cfg(test)]
mod tests {
    use buffa::{ExtensionSet, Message};
    use buffa_descriptor::{DynamicMessage, Reflectable};
    use serde_json::{json, Value};

    use super::pointman::v1::*;

    /// core's tests/test_types_proto.py, the same post: one text block, a reply.
    fn post_request() -> CreatePostRequest {
        CreatePostRequest {
            workspace: WorkspaceId { value: "ws_1".into(), ..Default::default() }.into(),
            thread: ThreadId { value: "thr_868".into(), ..Default::default() }.into(),
            blocks: vec![Block {
                family: Some(block::Family::Text(Box::new(Text {
                    markdown: "Release 50 is live.".into(),
                    ..Default::default()
                }))),
                ..Default::default()
            }],
            reply_to: PostId { value: "post_19443".into(), ..Default::default() }.into(),
            ..Default::default()
        }
    }

    const WIRE: &str = r#"{"workspace": {"value": "ws_1"}, "thread": {"value": "thr_868"},
        "blocks": [{"text": {"markdown": "Release 50 is live."}}], "replyTo": {"value": "post_19443"}}"#;

    #[test]
    fn a_post_is_standard_json_both_ways() {
        let req = post_request();
        let wire: Value = serde_json::from_str(WIRE).unwrap();
        assert_eq!(serde_json::to_value(&req).unwrap(), wire, "as core's Python writes it");
        let back: CreatePostRequest = serde_json::from_value(wire).unwrap();
        assert_eq!(back, req);
        // and in binary, the same message
        assert_eq!(CreatePostRequest::decode_from_slice(&req.encode_to_vec()).unwrap(), req);
    }

    #[test]
    fn what_core_answers_reads_as_its_message() {
        // ids, a time, an optional id left out, a page; and an unknown field skipped (rule 4: skip the unknown)
        let wire = json!({
            "posts": [{"id": {"value": "post_19443"}, "thread": {"value": "thr_5918"}, "author": {"value": "mem_7"},
                       "createdAt": "2026-10-23T10:11:00Z", "blocks": [{"text": {"markdown": "On it."}}]}],
            "linked": {},
            "page": {"next": "c2"},
        });
        let got: ListPostsResponse = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(got.posts[0].id.value, "post_19443");
        assert_eq!(got.posts[0].created_at.seconds, 1_792_750_260);
        assert!(got.posts[0].reply_to.is_unset());
        assert_eq!(got.page.next.as_deref(), Some("c2"));
        let mut tomorrow = wire.clone();
        tomorrow["posts"][0]["pinnedBy"] = json!("a field from a later core");
        assert_eq!(serde_json::from_value::<ListPostsResponse>(tomorrow).unwrap(), got);
        // what it writes back is what it read: empty fields left out, names in lowerCamelCase
        let mut written = serde_json::to_value(&got).unwrap();
        written.as_object_mut().unwrap().entry("linked").or_insert(json!({}));
        assert_eq!(written, wire);
    }

    #[test]
    fn enums_are_their_prefixed_names() {
        let item = list::Item { title: "Tests".into(), tone: Tone::TONE_GOOD.into(), ..Default::default() };
        let wire = json!({"title": "Tests", "tone": "TONE_GOOD"});
        assert_eq!(serde_json::to_value(&item).unwrap(), wire);
        assert_eq!(serde_json::from_value::<list::Item>(wire).unwrap(), item);
    }

    /// Reflection: a generated message reads by descriptor, the same as one built from JSON with no generated type,
    /// and our own options are there to read (custom options kept).
    #[test]
    fn reflection_reads_the_same_message_and_our_options() {
        let req = post_request();
        let pool = super::pool();
        let idx = pool.message_index("pointman.v1.CreatePostRequest").unwrap();
        let dynamic = DynamicMessage::from_json(pool.clone(), idx, WIRE).unwrap();
        assert_eq!(dynamic.to_message::<CreatePostRequest>().unwrap(), req);
        let thread = pool.message(idx).field_by_name("thread").unwrap();
        assert!(req.reflect().has(thread));

        let post_id = pool.message_by_name("pointman.v1.PostId").unwrap();
        let prefix = post_id.options().and_then(|o| o.extension(&__buffa::ext::ID_PREFIX));
        assert_eq!(prefix.as_deref(), Some("post"));
        let delete = pool.service_by_name("pointman.v1.PostService").unwrap().method("DeletePost").unwrap();
        let callers = delete.options().map(|o| o.extension(&__buffa::ext::CALLERS)).unwrap_or_default();
        assert_eq!(callers, [Caller::CALLER_PERSON as i32]);
    }
}
