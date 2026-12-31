//! Settings' reads (VEL-47): the workspace's Traces kept for (GetWorkspace's `trace_days`, and your `role` there),
//! the vault's items by name (ListSecrets), where web links open, your terminal panes' settings and whether this Mac
//! checks for updates (GetConfig's `app.links.open`, `app.panes.terminal.*`, `app.mac.updates`: read in
//! config_writes.rs, which changes them too). Also where a post is (GetPost), for a link to it.
//!
//! One write (VEL-46): an owner's or admin's Traces kept for (UpdateWorkspace `{changes: {traceDays}}`, as Swift's
//! `setTraceDays`), shown at once and sent on the writer (writes.rs): one core turns down is put back unless it's been
//! changed since, and its line waits in `take_refused`.
//!
//! The vault is names only. ListSecrets never carries a value (core has none: values are sealed to machines' keys), and
//! nothing here calls GetSecret, RevealSecret, UseSecret or any other call that opens one.

use next_board::{ListLoad, pb};
use pointman_client::Client;
use serde_json::json;

use std::sync::Arc;

use crate::writes::{Job, send, words};
use crate::{Shared, call};

/// The workspace's owners and admins change it (Swift's `TraceKeep.canChange`).
fn owns(w: &pb::Workspace) -> bool {
    matches!(w.role.as_known(), Some(pb::member::Role::ROLE_OWNER | pb::member::Role::ROLE_ADMIN))
}

/// The workspace as core has it now (GetWorkspace): its `trace_days`, 0 for good, and your role in it. The client says
/// which workspace.
pub(crate) fn workspace_of(shared: &Shared, client: &Client) -> Result<(), String> {
    let got: pb::GetWorkspaceResponse = call(client, "GetWorkspace", json!({}))?;
    let mut st = shared.state.lock().unwrap();
    st.trace_days = got.workspace.as_option().and_then(|w| w.trace_days);
    st.workspace_name = got.workspace.as_option().map(|w| w.name.trim().to_string()).filter(|n| !n.is_empty());
    st.owns_workspace = got.workspace.as_option().map(owns);
    st.owner_of_workspace = got.workspace.as_option().map(|w| w.role.as_known() == Some(pb::member::Role::ROLE_OWNER));
    Ok(())
}

/// Traces kept for changed: here at once, then UpdateWorkspace with `traceDays` alone (0, for good, as itself: core
/// changes only what's given). Core's answer is the workspace as it has it now, unless it's been changed here since.
pub(crate) fn set_trace_days(shared: &Arc<Shared>, client: &Client, days: i32) -> Result<(), String> {
    let was = {
        let mut st = shared.state.lock().unwrap();
        if st.owns_workspace != Some(true) {
            return Err(next_board::TRACES_NOT_YOURS.into());
        }
        let Some(was) = st.trace_days else { return Err("Traces kept for isn't known yet".into()) };
        if days < 0 {
            return Err("Traces are kept a number of days, or for good (0)".into());
        }
        if was == days {
            return Ok(());
        }
        st.trace_days = Some(days);
        was
    };
    shared.changed();
    send(shared, client, Job {
        method: "UpdateWorkspace",
        req: json!({"changes": {"traceDays": days}}),
        late: None,
        back: Box::new(move |st, e| {
            (st.trace_days == Some(days)).then(|| {
                st.trace_days = Some(was);
                format!("{}: {}", next_board::TRACES_REFUSED, words(e))
            })
        }),
        took: Box::new(move |st, v| {
            let Ok(r) = serde_json::from_value::<pb::UpdateWorkspaceResponse>(v) else { return };
            let Some(w) = r.workspace.as_option() else { return };
            if st.trace_days == Some(days) {
                st.trace_days = w.trace_days.or(Some(days));
            }
        }),
    });
    Ok(())
}

/// The vault's items (ListSecrets: all of them, the latest used first). A failure is kept as a list's is (VEL-130:
/// `/secrets list`'s Failed and offline lines), the list already here staying.
pub(crate) fn secrets_of(shared: &Shared, client: &Client) -> Result<(), String> {
    let got: pb::ListSecretsResponse = match crate::call_as(client, "ListSecrets", json!({})) {
        Ok(got) => got,
        Err(e) => {
            shared.state.lock().unwrap().secrets_load = Some(crate::failed(&e));
            return Err(e.to_string());
        }
    };
    let mut st = shared.state.lock().unwrap();
    st.secrets = got.secrets;
    st.secrets_load = Some(ListLoad::Loaded);
    st.secrets_at = Some(next_board::unix_now());
    Ok(())
}

/// The channel a post is in (GetPost), for a link that names the post alone. A refusal or a post that's gone is kept
/// as none, not the board's problem: the link says so.
pub(crate) fn post_thread_of(shared: &Shared, client: &Client, post: &str) -> Result<(), String> {
    let got: Result<pb::GetPostResponse, String> = call(client, "GetPost", json!({"post": {"id": post}}));
    let side = got.as_ref().ok().and_then(|r| r.post.as_option()).and_then(|p| p.in_thread.as_option().map(|s| s.id.clone()));
    let thread = match got {
        Ok(r) => r.post.as_option().map(|p| p.channel.id.clone()).filter(|t| !t.is_empty()),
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

    /// A stand-in core with a workspace that keeps traces 90 days, you there as `role`: UpdateWorkspace takes the
    /// traceDays it's sent (a moment later, to see the change shown before core's answer), and turns 30 down.
    fn keep_core(role: &'static str) -> (String, next_device::stand_in::Seen) {
        let days = std::sync::Mutex::new(90);
        next_device::stand_in::core(move |method, path, body| {
            let ws = |d: i64| json!({"workspace": {"id": "ws_1", "slug": "jb", "name": "James's", "role": role, "traceDays": d}});
            match (method, path.split('?').next().unwrap()) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1") => (200, ws(*days.lock().unwrap())),
                ("PATCH", "/v1/workspaces/ws_1") => {
                    std::thread::sleep(Duration::from_millis(150));
                    match body.pointer("/changes/traceDays").and_then(Value::as_i64) {
                        Some(30) => (422, json!({"error": {"code": "invalid_request", "message": "this plan keeps them 90 days or more"}})),
                        Some(d) => {
                            *days.lock().unwrap() = d;
                            (200, ws(d))
                        }
                        None => (400, json!({"error": {"code": "invalid_request", "message": "no changes"}})),
                    }
                }
                _ => (200, json!({})),
            }
        })
    }

    fn patches(seen: &next_device::stand_in::Seen) -> Vec<Value> {
        seen.lock().unwrap().iter().filter(|(m, _, _)| m == "PATCH").map(|(_, p, b)| json!({"path": p, "body": b})).collect()
    }

    #[test]
    fn an_owners_traces_kept_for_shows_at_once_then_goes_to_core_with_swifts_fields() {
        let (url, seen) = keep_core("ROLE_OWNER");
        let mut b = LiveBoard::open(&url, "tok");
        assert_eq!(b.owns_workspace(), None, "not known until core says");
        until("the first load", || b.loaded());
        assert_eq!((b.trace_days(), b.owns_workspace()), (Some(90), Some(true)));
        b.set_trace_days(365).unwrap();
        assert_eq!(b.trace_days(), Some(365), "at once");
        until("UpdateWorkspace", || patches(&seen).len() == 1);
        let sent = &patches(&seen)[0];
        assert_eq!(sent["path"], json!("/v1/workspaces/ws_1"));
        assert_eq!(sent["body"]["changes"], json!({"traceDays": 365}), "traceDays alone, as Swift's: {sent}");
        // 0 (for good) goes as itself, and again as it is sends nothing
        b.set_trace_days(0).unwrap();
        b.set_trace_days(0).unwrap();
        until("the second", || patches(&seen).len() == 2);
        assert_eq!(patches(&seen)[1]["body"]["changes"], json!({"traceDays": 0}));
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(patches(&seen).len(), 2, "nothing more sent");
        assert_eq!(b.trace_days(), Some(0));
        assert!(b.take_refused().is_empty());
    }

    #[test]
    fn a_members_traces_kept_for_cant_change_and_nothing_is_sent() {
        let (url, seen) = keep_core("ROLE_MEMBER");
        let mut b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded());
        assert_eq!(b.owns_workspace(), Some(false));
        assert_eq!(b.set_trace_days(365), Err(next_board::TRACES_NOT_YOURS.into()));
        assert_eq!(b.trace_days(), Some(90), "nothing changed");
        std::thread::sleep(Duration::from_millis(300));
        assert!(patches(&seen).is_empty(), "nothing sent");
        // an admin changes it, as Swift's canChange
        let (url, _) = keep_core("ROLE_ADMIN");
        let b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded());
        assert_eq!(b.owns_workspace(), Some(true));
    }

    #[test]
    fn a_change_core_turns_down_goes_back_saying_why_in_cores_words() {
        let (url, seen) = keep_core("ROLE_OWNER");
        let mut b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded());
        b.set_trace_days(30).unwrap();
        assert_eq!(b.trace_days(), Some(30), "shown at once");
        until("put back", || b.trace_days() == Some(90));
        assert_eq!(patches(&seen)[0]["body"]["changes"], json!({"traceDays": 30}));
        let lines = b.take_refused();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].starts_with("Couldn't change Traces kept for: ") && lines[0].ends_with("this plan keeps them 90 days or more"), "{lines:?}");
        assert!(b.take_refused().is_empty(), "said once");
    }

    #[test]
    fn a_turned_down_change_changed_again_since_is_left_as_it_is_now() {
        let (url, seen) = keep_core("ROLE_OWNER");
        let mut b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded());
        b.set_trace_days(30).unwrap();
        b.set_trace_days(365).unwrap();
        until("both answers", || patches(&seen).len() == 2);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(b.trace_days(), Some(365), "the later change stands");
        assert!(b.take_refused().is_empty(), "nothing put back, so nothing said");
    }

    /// A stand-in core whose GetConfig says `open` for app.links.open (none: not set), and whose GetPost knows
    /// post_77 (in ch_9) and nothing else.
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
                ("GET", "/v1/workspaces/ws_1/posts/post_77") => (200, json!({"post": {"id": "post_77", "channel": {"id": "ch_9"}}})),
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
    fn your_look_settings_load_with_everything_and_follow_config_updated() {
        use next_board::{LookConfig, PaneBar};
        // James's: the bar hidden, the vignette set to 0; then another device sets the opacity and a vignette
        let answers = std::sync::atomic::AtomicUsize::new(0);
        let (url, _) = next_device::stand_in::core(move |method, path, _| match (method, path.split('?').next().unwrap()) {
            ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
            ("GET", r) if r.ends_with("/config") => {
                let values = match answers.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
                    0 => json!({"app.panes.bar": "hidden", "app.vignette": 0}),
                    _ => json!({"app.panes.opacity": 0.5, "app.vignette": 1.5}),
                };
                (200, json!({"config": {"version": 3, "values": values}}))
            }
            _ => (200, json!({})),
        });
        let b = LiveBoard::open(&url, "tok");
        assert_eq!(b.look_config(), LookConfig::default(), "app.toml's defaults until core says");
        assert_eq!(LookConfig::default(), LookConfig { bar: PaneBar::Hover, opacity: 1., blur: 0., vignette: 0., hints: true });
        until("the first load", || b.loaded());
        assert_eq!(b.look_config(), LookConfig { bar: PaneBar::Hidden, opacity: 1., blur: 0., vignette: 0., hints: true });
        let event = serde_json::from_value::<next_board::pb::Event>(json!({"configUpdated": {"config": {"version": 4}}})).unwrap();
        crate::apply(&b.shared, event);
        until("GetConfig again", || b.look_config().opacity == 0.5);
        assert_eq!(b.look_config(), LookConfig { bar: PaneBar::Hover, opacity: 0.5, blur: 0., vignette: 1., hints: true }, "unset: hover again; kept to 0–1");
    }

    /// Where a post is (GetPost, for a link to it) comes while the first load's other channels are still loading: a
    /// link waits only PENDING_LINK for it, and asked on the same loader it waited behind them, on a big board past
    /// that wait (a side thread's reply opened nothing: VEL-95). Here the 25th channel's threads take 3 s.
    #[test]
    fn where_a_post_is_comes_while_the_first_loads_other_channels_still_load() {
        let loads = std::sync::atomic::AtomicUsize::new(0);
        let (url, _seen) = next_device::stand_in::core_parallel(move |method, path, _| {
            let route = path.split('?').next().unwrap();
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1/channels") => {
                    let channels: Vec<Value> =
                        (1..=25).map(|i| json!({"id": format!("ch_{i}"), "kind": "KIND_CHANNEL", "name": format!("c{i:02}")})).collect();
                    (200, json!({"channels": channels}))
                }
                // slow once the first load is in: the loader's lists, read again, are behind it
                ("GET", "/v1/workspaces/ws_1/projects") => {
                    if loads.fetch_add(1, std::sync::atomic::Ordering::SeqCst) > 0 {
                        std::thread::sleep(Duration::from_secs(3));
                    }
                    (200, json!({"projects": []}))
                }
                ("GET", "/v1/workspaces/ws_1/posts/post_77") => {
                    (200, json!({"post": {"id": "post_77", "channel": {"id": "ch_9"}, "inThread": {"id": "post_70"}}}))
                }
                _ => (200, json!({})),
            }
        });
        let b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded());
        b.shared.want(crate::Want::Lists);
        let asked = Instant::now();
        assert_eq!(b.post_channel("post_77"), None, "not known yet: asked");
        until("GetPost's answer", || b.post_channel("post_77").is_some());
        assert!(asked.elapsed() < Duration::from_secs(2), "answered after {:?}: behind the slow lists", asked.elapsed());
        assert_eq!(b.post_channel("post_77").as_deref(), Some("ch_9"));
        assert_eq!(b.post_in_thread("post_77").as_deref(), Some("post_70"), "and the side thread it's in");
    }

    #[test]
    fn a_post_named_alone_finds_its_thread_once_and_a_gone_one_is_not_asked_again() {
        let (url, seen) = config_core(None);
        let b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded());
        let gets = |s: &next_device::stand_in::Seen, post: &str| {
            asked(s).iter().filter(|(m, p)| m == "GET" && p.split('?').next() == Some(&format!("/v1/workspaces/ws_1/posts/{post}"))).count()
        };
        assert_eq!(b.post_channel("post_77"), None, "not known yet: asked");
        until("GetPost's answer", || b.post_channel("post_77").is_some());
        assert_eq!(b.post_channel("post_77").as_deref(), Some("ch_9"));
        assert_eq!(gets(&seen, "post_77"), 1, "asked once");
        // one core hasn't (gone, or not yours): none, kept, and not the board's problem
        assert_eq!(b.post_channel("post_5"), None);
        until("GetPost's refusal", || gets(&seen, "post_5") >= 1 && b.shared.state.lock().unwrap().post_threads.contains_key("post_5"));
        for _ in 0..3 {
            assert_eq!(b.post_channel("post_5"), None);
        }
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(gets(&seen, "post_5"), 1, "not asked again");
        assert_eq!(b.error(), None, "a post that's gone isn't the board's problem");
    }
}
