//! The node's own tools (node_tools.rs, TYPES-14): exactly NodeToolService's agent methods, each listed as core's
//! machinery would list it; no input schema written by hand anywhere else in node/src; and look answers as before.

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::time::Duration;

use base64::Engine as _;

use super::*;
use crate::call_sight::{Frame, Kind, Live, Picture, Shares, Sight};
use crate::secrets::Vault;
use crate::sessions::{self, Sessions};
use crate::stream::Stream;

/// The node's tools as core's own machinery would list them (proto/tools/node_tools.py: typed/mcp.py over doors.py's
/// `node_tools`), run through uv in core's environment, as doors.rs's test runs surfaces.py.
fn cores() -> Value {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let out = std::process::Command::new("uv")
        .args(["run", "--frozen", "python", "proto/tools/node_tools.py"])
        .current_dir(&repo)
        .output()
        .expect("this test runs core's tool machinery (proto/tools/node_tools.py) through uv, which isn't here");
    assert!(out.status.success(), "node_tools.py: {}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).expect("node_tools.py prints JSON")
}

/// NodeToolService's methods agents may call, read from the descriptors themselves.
fn agent_methods() -> Vec<String> {
    let pool = types::pool();
    let svc = pool
        .files()
        .iter()
        .filter(|f| f.package.as_deref() == Some("pointman.node.v1"))
        .flat_map(|f| f.service.iter())
        .find(|s| s.name.as_deref() == Some("NodeToolService"))
        .expect("node_tools.proto has NodeToolService");
    svc.method
        .iter()
        .filter(|m| {
            let callers = m.options.as_option().and_then(|o| doors::option(pool, o, "pointman.v1.callers"));
            match callers {
                Some(Reflected::List(c)) => c.iter().any(|c| matches!(c, Reflected::EnumNumber(2))),
                Some(Reflected::EnumNumber(n)) => n == 2,
                _ => true, // unsaid: people and agents
            }
        })
        .filter_map(|m| m.name.clone())
        .collect()
}

#[test]
fn the_node_s_tools_are_node_tool_service_s_agent_methods() {
    let methods = agent_methods();
    assert!(methods.contains(&"Look".to_string()), "{methods:?}");
    let mut table: Vec<String> = TABLE.iter().map(|e| e.method.to_string()).collect();
    let mut want = methods.clone();
    table.sort();
    want.sort();
    assert_eq!(table, want, "a handler for each NodeToolService method agents may call, and nothing else");
    let ours: Vec<&str> = tools().iter().map(|(t, _)| t.mcp.as_str()).collect();
    let snaked: Vec<String> = methods.iter().map(|m| doors::snake(m)).collect();
    assert_eq!(ours, snaked);
    assert_eq!(ours, NAMES, "the relay's names for them");
    // each named, described and taking its inputs as core lists its own tools (typed/mcp.py's rules)
    let listed: Vec<Value> = tools()
        .iter()
        .map(|(t, _)| json!({"name": t.mcp, "description": t.doc, "inputSchema": input_schema(t)}))
        .collect();
    assert_eq!(Value::Array(listed), cores());
}

/// No tool's input schema is written by hand in node/src: the node's are derived here. The one exception is the
/// extension bridge's `<id>_sign_in`, which is on an extension's server, not ours (mcp_bridge.rs), and the
/// `[[tools]]` of running extensions, whose schema is their command's `params` as its manifest wrote it (agent_tools.rs).
/// It counts `"inputSchema":`, a schema's key in a `json!`, so reading one (`t.get("inputSchema")`) isn't counted.
#[test]
fn node_src_writes_no_input_schema_by_hand() {
    fn walk(dir: &std::path::Path, root: &std::path::Path, found: &mut BTreeMap<String, usize>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let path = e.path();
            if path.is_dir() {
                walk(&path, root, found);
            } else if path.extension().is_some_and(|x| x == "rs") {
                let rel = path.strip_prefix(root).unwrap().to_string_lossy().to_string();
                let n = std::fs::read_to_string(&path).unwrap().matches("\"inputSchema\":").count();
                if n > 0 && rel != "node_tools/tests.rs" {
                    found.insert(rel, n);
                }
            }
        }
    }
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut found = BTreeMap::new();
    walk(&src, &src, &mut found);
    let want: BTreeMap<String, usize> = [("agent_tools.rs".to_string(), 1), ("mcp_bridge.rs".to_string(), 1), ("node_tools.rs".to_string(), 1)].into();
    assert_eq!(found, want, "an input schema written by hand in node/src");
}

#[test]
fn pydantic_s_titles() {
    assert_eq!(title("share"), "Share");
    assert_eq!(title("reply_to"), "Reply To");
    assert_eq!(title("ab_c1d"), "Ab C1D");
}

// ------------------------------------------------------------------ look

/// A call's shares: each with its newest frame, when it has one.
#[derive(Default)]
struct Store {
    live: Mutex<Vec<Live>>,
    frames: Mutex<HashMap<String, Frame>>,
}

impl Store {
    fn share(&self, id: &str, handle: &str, kind: Kind, title: &str, frame: Option<(i64, &Picture)>) {
        let changed_ms = frame.map(|(ms, _)| ms);
        self.live.lock().unwrap().push(Live {
            id: id.into(),
            handle: handle.into(),
            kind,
            title: title.into(),
            changed_ms,
        });
        if let Some((ms, p)) = frame {
            self.frames.lock().unwrap().insert(id.into(), Frame { ms, jpeg: p.jpeg(90).unwrap().into() });
        }
    }
}

impl Shares for Store {
    fn live(&self) -> Vec<Live> {
        self.live.lock().unwrap().clone()
    }

    fn at_or_before(&self, share: &str, ms: i64) -> Option<Frame> {
        self.frames.lock().unwrap().get(share).filter(|f| f.ms <= ms).cloned()
    }

    fn newest(&self, share: &str) -> Option<Frame> {
        self.frames.lock().unwrap().get(share).cloned()
    }
}

/// A 1920×1080 grey picture.
fn grey() -> Picture {
    Picture { w: 1920, h: 1080, rgb: vec![128; 1920 * 1080 * 3] }
}

/// A node whose sessions sess-1, sess-2, sess-3 and sess-5 are in calls (live 7, 8, 9 and 10): call_2's store `store`
/// (sess-3's call_3 has nothing shared). sess-4 is in none.
fn node(store: Arc<Store>) -> Ctx {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("pointman-node-tools-{}-{n}", std::process::id()));
    let sight = Sight::new();
    sight.set_sessions(Arc::new(|s: &str| match s {
        "sess-1" => Some(7),
        "sess-2" => Some(8),
        "sess-3" => Some(9),
        "sess-5" => Some(10),
        _ => None,
    }));
    sight.set_stores(Arc::new(move |call: &str| (call == "call_2").then(|| store.clone() as Arc<dyn Shares>)));
    sight.joined(7, "call_2");
    sight.joined(8, "call_2");
    sight.joined(9, "call_3");
    sight.joined(10, "call_2");
    Ctx {
        stream: Stream::with_wait(Duration::from_millis(50), crate::proto::Offer::default()),
        vault: Vault::new(dir.join("k"), "studio".into(), dir.clone()),
        sessions: Sessions::new(sessions::Options {
            state_dir: dir.clone(),
            exe: "pointman-node".into(),
            node_exe: "pointman-node".into(),
            shell: "/bin/sh".into(),
            settle: Duration::from_secs(1),
            alone: Duration::from_secs(5),
            starts_within: crate::sessions::STARTS_WITHIN,
        }),
        machine: "studio".into(),
        extensions: None,
        added_kinds: vec![],
        moves: None,
        restarts: None,
        status: crate::status::Status::new(None),
        reports: None,
        sight: Some(sight),
        note_channel: None,
    }
}

fn texts(result: &Value) -> Vec<String> {
    let content = result["content"].as_array().unwrap();
    content
        .iter()
        .map(|c| c["text"].as_str().map_or_else(|| c["type"].as_str().unwrap().to_string(), str::to_string))
        .collect()
}

#[tokio::test]
async fn look_answers_each_caption_then_its_picture() {
    let store = Arc::new(Store::default());
    store.share("share_1", "james", Kind::Screen, "Display 1", Some((2000, &grey())));
    store.share("share_2", "loupe", Kind::Camera, "FaceTime", None);
    let ctx = node(store);

    let got = call(&ctx, "sess-1", "look", &json!({})).await.unwrap();
    let content = got["content"].as_array().unwrap();
    assert_eq!(content.len(), 3, "{got}");
    assert!(got.get("isError").is_none(), "{got}");
    let first = content[0]["text"].as_str().unwrap();
    assert!(first.starts_with("caption: [james's screen, \"Display 1\" (share_1), at "), "{first}");
    assert_eq!((content[1]["type"].as_str(), content[1]["mimeType"].as_str()), (Some("image"), Some("image/jpeg")));
    let jpeg = base64::engine::general_purpose::STANDARD.decode(content[1]["data"].as_str().unwrap()).unwrap();
    let pic = Picture::decode(&jpeg).unwrap();
    assert_eq!((pic.w, pic.h), (1280, 720), "scaled to 1280 px, as before");
    assert_eq!(
        content[2],
        json!({"type": "text", "text": "caption: [loupe's camera, \"FaceTime\" (share_2): no picture yet]"})
    );

    // at most every 2 s: an error. (A share with no picture yet makes the first look quick: a picture's takes over
    // 2 s in a debug build on a busy Mac, which would let the second through.)
    // (a share's number is its id, as core's tools take one: 2 is share_2)
    let quick = call(&ctx, "sess-2", "look", &json!({"share": 2})).await.unwrap();
    assert_eq!(texts(&quick), ["caption: [loupe's camera, \"FaceTime\" (share_2): no picture yet]"]);
    let again = call(&ctx, "sess-2", "look", &json!({"share": "share_1"})).await.unwrap();
    assert_eq!(again, json!({"content": [{"type": "text", "text": call_sight::TOO_SOON}], "isError": true}));

    // a part of it up close, for another session in the same call
    let close = call(
        &ctx,
        "sess-5",
        "look",
        &json!({"share": "share_1", "region": {"x": 0.5, "y": 0.5, "w": 0.25, "h": 0.25}}),
    )
    .await
    .unwrap();
    assert!(texts(&close)[0].contains("the part at x 0.50 y 0.50, 0.25 × 0.25 of it"), "{close}");
    assert_eq!(texts(&close)[1], "image");
}

#[tokio::test]
async fn nothing_shared_is_words_and_the_rest_are_errors() {
    let store = Arc::new(Store::default());
    store.share("share_1", "james", Kind::Screen, "Display 1", Some((2000, &grey())));
    let ctx = node(store);
    // nothing shared in its call: not an error
    let nothing = call(&ctx, "sess-3", "look", &json!({})).await.unwrap();
    assert_eq!(nothing, json!({"content": [{"type": "text", "text": "nothing is shared"}], "isError": false}));
    // read strictly, before anything is looked at
    for (arguments, why) in [
        (json!({"share": "share_x"}), "share.id: must match ^share_[1-9][0-9]*$"),
        (json!({"share": 0}), "share.id: must match ^share_[1-9][0-9]*$, not \"share_0\""),
        (json!({"share": true}), "share: text or a whole number, not true"),
        (json!({"share": 2.5}), "share: text or a whole number, not 2.5"),
        (json!({"share": {"id": "share_1"}}), "share: text or a whole number, not {"),
        (json!({"regoin": {"x": 0}}), "regoin: look takes no such input (it takes share, region)"),
        (json!({"region": {"x": 0, "y": 0, "w": 1}}), "region.h: missing"),
        (json!({"region": {"x": 1.5, "y": 0, "w": 1, "h": 1}}), "region.x: at most 1, not 1.5"),
        (json!({"region": {"x": 0, "y": 0, "w": 0, "h": 1}}), "region.w: over 0, not 0"),
        (json!({"region": {"x": 0, "y": 0, "w": 1, "h": 1, "z": 2}}), "region.z: no such field"),
        (json!({"region": "the top"}), "region: an object, not \"the top\""),
        (json!([1]), "arguments: an object"),
    ] {
        let got = call(&ctx, "sess-1", "look", &arguments).await.unwrap();
        assert_eq!(got["isError"], true, "{arguments}: {got}");
        let text = got["content"][0]["text"].as_str().unwrap();
        assert!(text.starts_with(why), "{arguments}: {text}");
    }
    // a share that isn't there: an error (sess-1 hasn't looked yet: the strict reads above never reached it); its id
    // trimmed, as core's tools trim it
    let none = call(&ctx, "sess-1", "look", &json!({"share": " share_9 "})).await.unwrap();
    assert_eq!(none, json!({"content": [{"type": "text", "text": call_sight::NO_SUCH}], "isError": true}));
}

#[tokio::test]
async fn a_session_in_no_call_has_no_look() {
    let ctx = node(Arc::new(Store::default()));
    assert!(call(&ctx, "sess-4", "look", &json!({})).await.is_none(), "core's, as any tool");
    assert!(!any_open(&ctx, "sess-4") && listed(&ctx, "sess-4").is_empty());
    assert!(any_open(&ctx, "sess-1"));
    assert!(call(&ctx, "sess-1", "create_post", &json!({})).await.is_none(), "not the node's");
}

#[test]
fn look_goes_after_core_s_tools_in_place_of_a_twin() {
    let ctx = node(Arc::new(Store::default()));
    let raw = |v: Value| serde_json::value::to_raw_value(&v).unwrap();
    let core =
        raw(json!({"jsonrpc": "2.0", "id": 3, "result": {"tools": [{"name": "create_post"}, {"name": "look"}]}}));
    let got: Value = serde_json::from_str(with_node_tools(Some(core), listed(&ctx, "sess-1")).unwrap().get()).unwrap();
    let tools = got["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["create_post", "look"]);
    assert_eq!(tools[1], listed(&ctx, "sess-1")[0]);
    assert_eq!(tools[1]["_meta"], json!({"anthropic/alwaysLoad": true}), "loaded with the session");
    assert!(tools[1]["inputSchema"]["properties"]["region"]["description"].as_str().unwrap().contains("{x, y, w, h}"));
    let error = raw(json!({"jsonrpc": "2.0", "id": 3, "error": {"code": -1, "message": "no"}}));
    assert_eq!(with_node_tools(Some(error.clone()), listed(&ctx, "sess-1")).unwrap().get(), error.get());
    assert!(with_node_tools(None, vec![]).is_none());
}

/// The answer's parts, as the response gives them: each item's words then its picture; a response with no picture
/// is its text alone.
#[test]
fn a_picture_goes_right_after_the_words_that_hold_it() {
    let (tool, _) = &tools()[0];
    let out = json!({"shown": [{"caption": "[a]", "jpeg": "/9j/2Q=="}, {"caption": "[b]"}]});
    assert_eq!(
        answer(tool, Ok(out)),
        json!({"content": [
            {"type": "text", "text": "caption: [a]"},
            {"type": "image", "data": "/9j/2Q==", "mimeType": "image/jpeg"},
            {"type": "text", "text": "caption: [b]"},
        ]})
    );
    assert_eq!(answer(tool, Ok(json!({}))), json!({"content": [{"type": "text", "text": "None."}]}));
}
