//! The workspace's extensions (ListExtensions: every page, its agents by handle from `linked`), loaded with everything
//! and again on `extension.updated`; and its MCP servers' writes as Swift's `api.saveMcpServer` and `removeMcpServer`
//! send them (ios/MessageBoard/Networking/V1/BoardV1+McpServers.swift): CreateMcpServer `{name, mcpServer}` for a new
//! one, UpdateMcpServer `{mcpServer: {id}, changes, updateMask}` with every field for a change, DeleteMcpServer
//! `{mcpServer: {id}}`. Each shows in the list at once and goes to core on the writer (writes.rs), in order; one core
//! turns down is put back as it was, unless it's been changed again since, and its line waits for the app. A removal
//! core says isn't there (its 404) is gone all the same.

use std::sync::Arc;

use next_board::mcp_writes::{MCP_NOT_YOURS, is_server};
use next_board::{Extension, McpDraft, pb};
use pointman_client::Client;
use serde_json::json;

use crate::writes::{Job, not_found, send, words};
use crate::{Shared, State};

/// What an update of a server changes: all of it (Swift's `McpServers.fields`), so it's as the form says.
pub(crate) const FIELDS: [&str; 8] = ["transport", "url", "command", "args", "oauth", "headers", "env", "scope"];

const PAGE: i32 = 200;

/// Agents by handle: a ref core sends by id alone named from `linked`'s members.
fn named(refs: &mut [pb::MemberRef], linked: &pb::Linked) {
    for r in refs.iter_mut().filter(|r| r.name.is_empty()) {
        if let Some(m) = linked.members.iter().find(|m| m.id == r.id) {
            r.name = if m.handle.is_empty() { m.name.clone() } else { m.handle.clone() };
        }
    }
}

/// Everything added to the workspace (ListExtensions), every page.
pub(crate) fn extensions_of(shared: &Shared, client: &Client) -> Result<(), String> {
    let mut all: Vec<Extension> = vec![];
    let mut after: Option<String> = None;
    loop {
        let mut page = json!({"limit": PAGE});
        if let Some(a) = &after {
            page["after"] = json!(a);
        }
        let got: pb::ListExtensionsResponse = match crate::call_as(client, "ListExtensions", json!({"page": page})) {
            Ok(got) => got,
            Err(e) => {
                shared.state.lock().unwrap().extensions_load = Some(crate::failed(&e));
                return Err(e.to_string());
            }
        };
        let linked = got.linked.as_option().cloned().unwrap_or_default();
        for mut e in got.extensions {
            named(&mut e.agents, &linked);
            if let Some(s) = e.mcp_server.as_option_mut() {
                named(&mut s.agents, &linked);
            }
            all.push(e);
        }
        after = got.page.as_option().and_then(|p| p.next.clone()).filter(|n| !n.is_empty());
        if after.is_none() {
            break;
        }
    }
    let mut st = shared.state.lock().unwrap();
    st.extensions = Some(all);
    st.extensions_load = Some(next_board::ListLoad::Loaded);
    Ok(())
}

fn at(st: &State, name: &str) -> Option<usize> {
    st.extensions.as_ref()?.iter().position(|e| e.id == name)
}

/// The server back as it was (None: not there), if it's still as the write left it (`made`). True: put back.
fn put_back(st: &mut State, name: &str, was: Option<Extension>, made: Option<&Extension>) -> bool {
    let i = at(st, name);
    let Some(list) = st.extensions.as_mut() else { return false };
    if i.map(|i| &list[i]) != made {
        return false;
    }
    match (i, was) {
        (Some(i), Some(e)) => list[i] = e,
        (Some(i), None) => {
            list.remove(i);
        }
        (None, Some(e)) => list.push(e),
        (None, None) => return false,
    }
    true
}

pub(crate) fn save(shared: &Arc<Shared>, client: &Client, draft: McpDraft, adding: bool) -> Result<(), String> {
    let name = draft.name.clone();
    let (was, made) = {
        let mut st = shared.state.lock().unwrap();
        if st.owns_workspace != Some(true) {
            return Err(MCP_NOT_YOURS.into());
        }
        if let Some(p) = draft.problem() {
            return Err(p);
        }
        let i = at(&st, &name);
        let Some(list) = st.extensions.as_mut() else { return Err("The extensions aren't loaded yet".into()) };
        let was = i.map(|i| list[i].clone());
        match (adding, &was) {
            (true, Some(_)) => return Err(format!("There's one called {name} already")),
            (false, None) => return Err(format!("There's no {name} to change")),
            (false, Some(e)) if !is_server(e) => return Err(format!("{name} isn't an MCP server")),
            _ => {}
        }
        let made = draft.extension(was.as_ref());
        match i {
            Some(i) => list[i] = made.clone(),
            None => list.push(made.clone()),
        }
        (was, made)
    };
    shared.changed();
    let (method, req, line) = if adding {
        ("CreateMcpServer", json!({"name": name, "mcpServer": draft.server_json()}), format!("Couldn't add {name}"))
    } else {
        (
            "UpdateMcpServer",
            json!({"mcpServer": {"id": name}, "changes": draft.server_json(), "updateMask": FIELDS.join(",")}),
            format!("Couldn't save {name}"),
        )
    };
    let (n1, n2, made2) = (name.clone(), name, made.clone());
    send(shared, client, Job {
        method,
        req,
        late: None,
        back: Box::new(move |st, e| put_back(st, &n1, was, Some(&made)).then(|| format!("{line}: {}", words(e)))),
        // core's server, its agents named: the row's now (unless it's been changed here since)
        took: Box::new(move |st, v| {
            let (server, linked) = if adding {
                let Ok(r) = serde_json::from_value::<pb::CreateMcpServerResponse>(v) else { return };
                (r.mcp_server, r.linked)
            } else {
                let Ok(r) = serde_json::from_value::<pb::UpdateMcpServerResponse>(v) else { return };
                (r.mcp_server, r.linked)
            };
            let Some(mut server) = server.into_option() else { return };
            named(&mut server.agents, &linked.into_option().unwrap_or_default());
            let i = at(st, &n2);
            if let (Some(i), Some(list)) = (i, st.extensions.as_mut())
                && list[i] == made2
            {
                list[i].mcp_server = server.into();
            }
        }),
    });
    Ok(())
}

pub(crate) fn remove(shared: &Arc<Shared>, client: &Client, name: &str) -> Result<(), String> {
    let was = {
        let mut st = shared.state.lock().unwrap();
        if st.owns_workspace != Some(true) {
            return Err(MCP_NOT_YOURS.into());
        }
        let i = at(&st, name);
        let list = st.extensions.as_mut();
        let Some((i, list)) = i.zip(list).filter(|(i, l)| is_server(&l[*i])) else {
            return Err(format!("There's no MCP server called {name}"));
        };
        list.remove(i)
    };
    shared.changed();
    let n = name.to_string();
    send(shared, client, Job {
        method: "DeleteMcpServer",
        req: json!({"mcpServer": {"id": name}}),
        late: None,
        back: Box::new(move |st, e| {
            // not on core: gone all the same
            if not_found(e) {
                return None;
            }
            put_back(st, &n, Some(was), None).then(|| format!("Couldn't remove it: {}", words(e)))
        }),
        took: Box::new(|_, _| {}),
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use next_board::mcp_writes::{Auth, McpSecret, Transport};
    use next_board::{Board, McpDraft};
    use serde_json::{Value, json};

    use crate::LiveBoard;

    fn until(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    /// A stand-in core with GitHub and one server (linear) over two pages, you its `role`; writes are answered a moment
    /// later (to see them shown before), or turned down while `refuse`. CreateMcpServer answers with the server and an
    /// agent by id, named in `linked`.
    fn core(role: &'static str, refuse: Arc<AtomicBool>) -> (String, next_device::stand_in::Seen) {
        next_device::stand_in::core(move |method, path, body| {
            let (route, query) = path.split_once('?').unwrap_or((path, ""));
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1") => (200, json!({"workspace": {"id": "ws_1", "role": role, "traceDays": 90}})),
                ("GET", "/v1/workspaces/ws_1/extensions") if query.contains("after=p2") => (200, json!({"extensions": [
                    {"id": "linear", "name": "linear", "version": "", "kind": "KIND_MCP", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE",
                     "state": "STATE_READY", "agents": [{"id": "mem_5"}],
                     "mcpServer": {"name": {"id": "linear"}, "transport": "TRANSPORT_HTTP", "url": "https://mcp.linear.app/mcp",
                                   "headers": {"Authorization": "secret:LINEAR_TOKEN"}}}],
                    "linked": {"members": [{"id": "mem_5", "handle": "velocity", "name": "Velocity"}]}})),
                ("GET", "/v1/workspaces/ws_1/extensions") => (200, json!({"extensions": [
                    {"id": "github", "name": "GitHub", "version": "1", "kind": "KIND_EXTENSION", "runsIn": "RUNS_IN_CORE", "state": "STATE_READY",
                     "panes": [{"id": "view", "title": "GitHub", "format": "FORMAT_BLOCKS", "opens": ["OPENS_LINK", "OPENS_MENU"]},
                               {"id": "pr", "title": "Pull request", "format": "FORMAT_BLOCKS", "opens": ["OPENS_LINK"]}]}],
                    "page": {"next": "p2"}})),
                (_, r) if r.contains("/mcp-servers") => {
                    std::thread::sleep(Duration::from_millis(150));
                    if refuse.load(Ordering::SeqCst) {
                        return (409, json!({"error": {"code": "already_exists", "message": "that name is taken"}}));
                    }
                    let mut s = body.get("mcpServer").or(body.get("changes")).cloned().unwrap_or(json!({}));
                    s["name"] = json!({"id": body["name"].as_str().or(body["mcpServer"]["id"].as_str()).unwrap_or_default()});
                    s["agents"] = json!([{"id": "mem_5"}]);
                    (200, json!({"mcpServer": s, "linked": {"members": [{"id": "mem_5", "handle": "velocity"}]}}))
                }
                _ => (200, json!({})),
            }
        })
    }

    fn writes(seen: &next_device::stand_in::Seen) -> Vec<(String, String, Value)> {
        seen.lock().unwrap().iter().filter(|(m, _, _)| m != "GET").cloned().collect()
    }

    fn board(role: &'static str) -> (LiveBoard, next_device::stand_in::Seen, Arc<AtomicBool>) {
        let refuse = Arc::new(AtomicBool::new(false));
        let (url, seen) = core(role, refuse.clone());
        let b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded());
        (b, seen, refuse)
    }

    fn ids(b: &LiveBoard) -> Vec<String> {
        b.extensions().into_iter().map(|e| e.id).collect()
    }

    #[test]
    fn the_extensions_load_with_everything_every_page_their_agents_by_handle() {
        let (b, seen, _) = board("ROLE_OWNER");
        assert_eq!(ids(&b), ["github", "linear"], "both pages");
        // VEL-203: What goes here?'s rows from core's list: GitHub's pane picked by hand, not the one a link opens
        let menu: Vec<(String, String)> = next_board::extensions::menu_panes(&b.extensions()).into_iter().map(|p| (p.extension, p.title)).collect();
        assert_eq!(menu, [("github".to_string(), "GitHub".to_string())]);
        let linear = b.extensions().into_iter().find(|e| e.id == "linear").unwrap();
        assert_eq!(linear.agents[0].name, "velocity", "named from linked");
        let d = McpDraft::of(&linear).unwrap();
        assert_eq!((d.auth, d.secrets[0].secret.as_str()), (Auth::Header, "LINEAR_TOKEN"));
        // extension.updated: read again
        let lists = |s: &next_device::stand_in::Seen| s.lock().unwrap().iter().filter(|(_, p, _)| p.starts_with("/v1/workspaces/ws_1/extensions")).count();
        let before = lists(&seen);
        let e = serde_json::from_value::<next_board::pb::Event>(json!({"extensionUpdated": {"extension": {"id": "linear"}}})).unwrap();
        crate::apply(&b.shared, e);
        until("ListExtensions again", || lists(&seen) >= before + 2);
    }

    #[test]
    fn adding_shows_at_once_then_goes_to_core_as_swift_sends_it() {
        let (mut b, seen, _) = board("ROLE_OWNER");
        let mut d = McpDraft { name: "git".into(), transport: Transport::Stdio, command: "npx".into(), args: "-y @mcp/github".into(), ..Default::default() };
        d.secrets = vec![McpSecret { key: "GITHUB_TOKEN".into(), secret: "GH_PAT".into() }];
        d.all_nodes = false;
        d.nodes = vec!["mac-m4".into()];
        b.save_mcp_server(d, true).unwrap();
        assert!(ids(&b).contains(&"git".to_string()), "in the list at once");
        until("CreateMcpServer", || !writes(&seen).is_empty());
        let (m, path, body) = writes(&seen)[0].clone();
        assert_eq!((m.as_str(), path.as_str()), ("POST", "/v1/workspaces/ws_1/mcp-servers"));
        assert_eq!(
            body,
            json!({"workspace": {"id": "ws_1"}, "name": "git", "mcpServer": {"scope": {"machines": [{"name": "mac-m4"}]},
                   "transport": "TRANSPORT_STDIO", "command": "npx", "args": ["-y", "@mcp/github"], "env": {"GITHUB_TOKEN": "secret:GH_PAT"}}})
        );
        until("core's server, its agent named", || {
            b.extensions().iter().find(|e| e.id == "git").and_then(|e| e.mcp_server.as_option().map(|s| s.agents.len())) == Some(1)
        });
        let git = b.extensions().into_iter().find(|e| e.id == "git").unwrap();
        assert_eq!(git.mcp_server.as_option().unwrap().agents[0].name, "velocity");
        assert!(b.take_refused().is_empty());
    }

    #[test]
    fn a_change_sends_every_field_and_a_removal_its_name() {
        let (mut b, seen, _) = board("ROLE_ADMIN");
        let linear = b.extensions().into_iter().find(|e| e.id == "linear").unwrap();
        let mut d = McpDraft::of(&linear).unwrap();
        d.auth = Auth::Oauth;
        b.save_mcp_server(d, false).unwrap();
        b.remove_mcp_server("linear").unwrap();
        assert_eq!(ids(&b), ["github"], "gone at once");
        until("both", || writes(&seen).len() == 2);
        let w = writes(&seen);
        assert_eq!((w[0].0.as_str(), w[0].1.as_str()), ("PATCH", "/v1/workspaces/ws_1/mcp-servers/linear"));
        assert_eq!(w[0].2["updateMask"], json!("transport,url,command,args,oauth,headers,env,scope"));
        assert_eq!(w[0].2["changes"], json!({"scope": {"all": true}, "transport": "TRANSPORT_HTTP", "url": "https://mcp.linear.app/mcp", "oauth": true, "headers": {}}));
        assert_eq!(w[0].2["mcpServer"], json!({"id": "linear"}));
        assert_eq!((w[1].0.as_str(), w[1].1.as_str()), ("DELETE", "/v1/workspaces/ws_1/mcp-servers/linear"));
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(ids(&b), ["github"], "core's answer to the change doesn't bring back the one removed since");
        assert!(b.take_refused().is_empty());
    }

    #[test]
    fn writes_core_turns_down_go_back_and_say_why_in_cores_words() {
        let (mut b, seen, refuse) = board("ROLE_OWNER");
        refuse.store(true, Ordering::SeqCst);
        b.save_mcp_server(McpDraft { name: "git".into(), url: "https://x.example/mcp".into(), ..Default::default() }, true).unwrap();
        b.remove_mcp_server("linear").unwrap();
        assert_eq!(ids(&b), ["github", "git"], "both shown at once");
        until("both answers", || writes(&seen).len() == 2 && ids(&b) == ["github", "linear"]);
        assert_eq!(b.take_refused(), ["Couldn't add git: that name is taken", "Couldn't remove it: that name is taken"]);
        let linear = b.extensions().into_iter().find(|e| e.id == "linear").unwrap();
        assert_eq!(linear.agents[0].name, "velocity", "back as it was");
    }

    #[test]
    fn a_member_cant_and_nothing_is_sent() {
        let (mut b, seen, _) = board("ROLE_MEMBER");
        let r = b.save_mcp_server(McpDraft { name: "git".into(), url: "https://x.example/mcp".into(), ..Default::default() }, true);
        assert_eq!(r, Err(next_board::mcp_writes::MCP_NOT_YOURS.into()));
        assert!(b.remove_mcp_server("linear").is_err());
        assert_eq!(ids(&b), ["github", "linear"]);
        std::thread::sleep(Duration::from_millis(200));
        assert!(writes(&seen).is_empty());
    }
}
