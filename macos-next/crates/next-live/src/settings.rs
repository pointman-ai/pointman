//! Settings' reads (VEL-47): the workspace's Traces kept for (GetWorkspace's `trace_days`), the vault's items by
//! name (ListSecrets), where web links open, your terminal panes' settings and whether this Mac checks for updates
//! (GetConfig's `app.links.open`, `app.panes.terminal.*`, `app.mac.updates`). Read-only: changing them is VEL-46's.
//! Also where a post is (GetPost), for a link to it.
//!
//! The vault is names only. ListSecrets never carries a value (core has none: values are sealed to machines' keys), and
//! nothing here calls GetSecret, RevealSecret, UseSecret or any other call that opens one.

use next_board::pb;
use pointman_client::Client;
use serde_json::json;

use crate::{Shared, call};

/// The workspace as core has it now (GetWorkspace): its `trace_days`, 0 for good. The client says which workspace.
pub(crate) fn workspace_of(shared: &Shared, client: &Client) -> Result<(), String> {
    let got: pb::GetWorkspaceResponse = call(client, "GetWorkspace", json!({}))?;
    shared.state.lock().unwrap().trace_days = got.workspace.as_option().and_then(|w| w.trace_days);
    Ok(())
}

/// The vault's items (ListSecrets: all of them, the latest used first).
pub(crate) fn secrets_of(shared: &Shared, client: &Client) -> Result<(), String> {
    let got: pb::ListSecretsResponse = call(client, "ListSecrets", json!({}))?;
    shared.state.lock().unwrap().secrets = got.secrets;
    Ok(())
}

/// Your settings as this device has them (GetConfig): where web links open, Today's sections and your terminal panes'
/// settings. Read as JSON, as a value there is whatever app.toml's setting takes.
pub(crate) fn config_of(shared: &Shared, client: &Client) -> Result<(), String> {
    let got: serde_json::Value = call(client, "GetConfig", json!({}))?;
    let values = got.pointer("/config/values");
    let open = values.and_then(|v| v.get(next_board::LINKS_KEY)).and_then(|v| v.as_str());
    let today = next_board::today_from_config(values.and_then(|v| v.get(next_board::TODAY_KEY)));
    let terminal = values.and_then(|v| v.as_object()).map(next_board::TerminalConfig::from_config).unwrap_or_default();
    // as the Mac app reads it: a bool, else on
    let updates = values.and_then(|v| v.get(next_board::MAC_UPDATES_KEY)).and_then(|v| v.as_bool()).unwrap_or(true);
    let mut st = shared.state.lock().unwrap();
    st.links_open = next_board::LinksOpen::from_config(open);
    st.today_sections = Some(today);
    st.terminal_config = terminal;
    st.mac_updates = Some(updates);
    Ok(())
}

/// The thread a post is in (GetPost), for a link that names the post alone. A refusal or a post that's gone is kept
/// as none, not the board's problem: the link says so.
pub(crate) fn post_thread_of(shared: &Shared, client: &Client, post: &str) -> Result<(), String> {
    let got: Result<pb::GetPostResponse, String> = call(client, "GetPost", json!({"post": {"id": post}}));
    let side = got.as_ref().ok().and_then(|r| r.post.as_option()).and_then(|p| p.side_of.as_option().map(|s| s.id.clone()));
    let thread = match got {
        Ok(r) => r.post.as_option().map(|p| p.thread.id.clone()).filter(|t| !t.is_empty()),
        Err(e) => {
            eprintln!("pointman-next: where {post} is: {e}");
            None
        }
    };
    let mut st = shared.state.lock().unwrap();
    st.post_threads.insert(post.to_string(), thread);
    if let Some(root) = side {
        st.post_sides.insert(post.to_string(), root);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use next_board::Board;
    use serde_json::{Value, json};

    use crate::LiveBoard;

    fn until(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// A stand-in core with a workspace that keeps traces `days` and a vault of two items (every field it sends set).
    fn core(days: Option<i32>) -> (String, next_device::stand_in::Seen) {
        next_device::stand_in::core(move |method, path, _| {
            let route = path.split('?').next().unwrap();
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1") => {
                    let mut ws = json!({"id": "ws_1", "slug": "jb", "name": "James's", "role": "ROLE_OWNER"});
                    if let Some(d) = days {
                        ws["traceDays"] = json!(d);
                    }
                    (200, json!({"workspace": ws}))
                }
                ("GET", "/v1/workspaces/ws_1/secrets") => (200, json!({"secrets": [
                    {"name": "GRAFANA_API_KEY", "note": "Grafana Cloud", "kind": "KIND_VALUE", "version": 2,
                     "access": [{"id": "mem_5", "name": "velocity"}], "machines": [{"id": "machine_1", "name": "mac-m4"}],
                     "log": [{"action": "ACTION_RUN", "by": {"id": "mem_5", "name": "velocity"}, "detail": "curl grafana",
                              "at": "2026-11-07T07:00:00Z"}]},
                    {"name": "rota.work", "kind": "KIND_ENV", "keys": ["ROTA_USER"], "expiresAt": "2026-12-31T00:00:00Z"}]})),
                _ => (200, json!({})),
            }
        })
    }

    fn asked(seen: &next_device::stand_in::Seen) -> Vec<(String, String)> {
        seen.lock().unwrap().iter().map(|(m, p, _): &(String, String, Value)| (m.clone(), p.clone())).collect()
    }

    #[test]
    fn the_workspaces_trace_days_load_with_everything() {
        let (url, seen) = core(Some(365));
        let b = LiveBoard::open(&url, "tok");
        assert_eq!(b.trace_days(), None, "not loaded yet");
        until("the first load", || b.loaded());
        assert_eq!(b.trace_days(), Some(365));
        assert!(asked(&seen).contains(&("GET".into(), "/v1/workspaces/ws_1".into())));
        // 0 is for good, not "not loaded"
        let (url, _) = core(Some(0));
        let b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded());
        assert_eq!(b.trace_days(), Some(0));
    }

    #[test]
    fn the_vaults_names_load_with_everything_and_nothing_that_opens_one_is_called() {
        let (url, seen) = core(Some(90));
        let mut b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded());
        let vault = b.secrets();
        assert_eq!(vault.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["GRAFANA_API_KEY", "rota.work"]);
        assert_eq!(vault[1].kind, next_board::pb::secret::Kind::KIND_ENV);
        assert!(vault[1].expires_at.is_set());
        // a refresh asks again
        let lists = |s: &next_device::stand_in::Seen| {
            asked(s).iter().filter(|(_, p)| p.split('?').next() == Some("/v1/workspaces/ws_1/secrets")).count()
        };
        let before = lists(&seen);
        b.refresh();
        until("the vault asked again", || lists(&seen) > before);
        // only the list: never one item, nor revealing, using or saving one
        for (m, p) in asked(&seen) {
            assert!(!p.contains("/secrets/") && !p.contains("secrets:") && !p.contains("signIns"), "{m} {p}");
        }
    }

    #[test]
    fn a_core_that_refuses_them_leaves_them_not_known_and_the_board_working() {
        let (url, seen) = next_device::stand_in::core(|_, path, _| match path.split('?').next().unwrap() {
            "/v1/me" => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
            "/v1/workspaces/ws_1" | "/v1/workspaces/ws_1/secrets" => (403, json!({"code": "permission_denied", "message": "not yours"})),
            _ => (200, json!({})),
        });
        let b = LiveBoard::open(&url, "tok");
        // loaded: the first load went on past them (a refusal there would have stopped it as the board's)
        until("the first load", || b.loaded());
        assert_eq!((b.trace_days(), b.secrets().len()), (None, 0));
        let asked = asked(&seen);
        for p in ["/v1/workspaces/ws_1", "/v1/workspaces/ws_1/secrets"] {
            assert!(asked.iter().any(|(_, x)| x.split('?').next() == Some(p)), "{p} asked: {asked:?}");
        }
    }

    /// A stand-in core whose GetConfig says `open` for app.links.open (none: not set), and whose GetPost knows
    /// post_77 (in thr_9) and nothing else.
    fn config_core(open: Option<&'static str>) -> (String, next_device::stand_in::Seen) {
        next_device::stand_in::core(move |method, path, _| {
            let route = path.split('?').next().unwrap();
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", r) if r.ends_with("/config") => {
                    let mut values = json!({"app.panes.bar": true});
                    if let Some(o) = open {
                        values["app.links.open"] = json!(o);
                        values["app.today.sections"] = json!(["todos", "ext:github/reviews", 7]);
                    }
                    (200, json!({"config": {"version": 3, "values": values}}))
                }
                ("GET", "/v1/workspaces/ws_1/posts/post_77") => (200, json!({"post": {"id": "post_77", "thread": {"id": "thr_9"}}})),
                ("GET", r) if r.starts_with("/v1/workspaces/ws_1/posts/") => (404, json!({"code": "not_found", "message": "no such post"})),
                _ => (200, json!({})),
            }
        })
    }

    #[test]
    fn where_web_links_open_loads_with_everything_and_again_when_your_settings_change() {
        use next_board::LinksOpen;
        let (url, seen) = config_core(Some("browser"));
        let b = LiveBoard::open(&url, "tok");
        assert_eq!(b.links_open(), LinksOpen::Pane, "app.toml's default until core says");
        assert_eq!(b.today_sections(), next_board::TODAY_DEFAULT, "Today's default order until core says");
        until("the first load", || b.loaded());
        assert_eq!(b.links_open(), LinksOpen::Browser);
        assert_eq!(b.today_sections(), ["todos", "ext:github/reviews"], "your order, in the same answer; what isn't a name is left out");
        let configs = |s: &next_device::stand_in::Seen| asked(s).iter().filter(|(_, p)| p.split('?').next().unwrap().ends_with("/config")).count();
        assert_eq!(configs(&seen), 1);
        // config.updated: asked again, as this device has it now
        let event = serde_json::from_value::<next_board::pb::Event>(json!({"configUpdated": {"config": {"version": 4}}})).unwrap();
        crate::apply(&b.shared, event);
        until("GetConfig again", || configs(&seen) == 2);
        // not set: the default
        let (url, _) = config_core(None);
        let b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded());
        assert_eq!(b.links_open(), LinksOpen::Pane);
        assert_eq!(b.today_sections(), next_board::TODAY_DEFAULT);
    }

    #[test]
    fn your_terminal_panes_settings_load_with_everything_and_follow_config_updated() {
        use next_board::{OnExit, TerminalConfig};
        // core's first answer has them set; once your settings change (config.updated), its next has them as now
        let answers = std::sync::atomic::AtomicUsize::new(0);
        let (url, seen) = next_device::stand_in::core(move |method, path, _| match (method, path.split('?').next().unwrap()) {
            ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
            ("GET", r) if r.ends_with("/config") => {
                let values = match answers.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
                    0 => json!({"app.panes.terminal.on_exit": "retry", "app.panes.terminal.theme": "amber",
                                "app.panes.terminal.opacity": 0.6, "app.links.open": "browser", "app.mac.updates": false}),
                    _ => json!({"app.panes.terminal.theme": "synthwave", "app.panes.terminal.opacity": 0.05}),
                };
                (200, json!({"config": {"version": 3, "values": values}}))
            }
            _ => (200, json!({})),
        });
        let b = LiveBoard::open(&url, "tok");
        assert_eq!(b.terminal_config(), TerminalConfig::default(), "app.toml's defaults until core says");
        assert!(b.mac_updates(), "updates checked by themselves until core says");
        until("the first load", || b.loaded());
        assert_eq!(b.terminal_config(), TerminalConfig { on_exit: OnExit::Retry, theme: "amber".into(), opacity: 0.6 });
        assert_eq!(b.links_open(), next_board::LinksOpen::Browser, "the same answer as the rest");
        assert!(!b.mac_updates(), "app.mac.updates off, in the same answer");
        let configs = |s: &next_device::stand_in::Seen| asked(s).iter().filter(|(_, p)| p.split('?').next().unwrap().ends_with("/config")).count();
        assert_eq!(configs(&seen), 1, "asked once with everything: no call of its own");
        // config.updated: asked again, and what's no longer set is its default again
        let event = serde_json::from_value::<next_board::pb::Event>(json!({"configUpdated": {"config": {"version": 4}}})).unwrap();
        crate::apply(&b.shared, event);
        until("GetConfig again", || b.terminal_config().theme == "synthwave");
        assert_eq!(b.terminal_config(), TerminalConfig { on_exit: OnExit::Close, theme: "synthwave".into(), opacity: next_board::LEAST_OPACITY });
        assert!(b.mac_updates(), "no longer set: on again");
        assert_eq!(configs(&seen), 2);
    }

    #[test]
    fn a_post_named_alone_finds_its_thread_once_and_a_gone_one_is_not_asked_again() {
        let (url, seen) = config_core(None);
        let b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded());
        let gets = |s: &next_device::stand_in::Seen, post: &str| {
            asked(s).iter().filter(|(m, p)| m == "GET" && p.split('?').next() == Some(&format!("/v1/workspaces/ws_1/posts/{post}"))).count()
        };
        assert_eq!(b.post_thread("post_77"), None, "not known yet: asked");
        until("GetPost's answer", || b.post_thread("post_77").is_some());
        assert_eq!(b.post_thread("post_77").as_deref(), Some("thr_9"));
        assert_eq!(gets(&seen, "post_77"), 1, "asked once");
        // one core hasn't (gone, or not yours): none, kept, and not the board's problem
        assert_eq!(b.post_thread("post_5"), None);
        until("GetPost's refusal", || gets(&seen, "post_5") >= 1 && b.shared.state.lock().unwrap().post_threads.contains_key("post_5"));
        for _ in 0..3 {
            assert_eq!(b.post_thread("post_5"), None);
        }
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(gets(&seen, "post_5"), 1, "not asked again");
        assert_eq!(b.error(), None, "a post that's gone isn't the board's problem");
    }
}
