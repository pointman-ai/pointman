//! Settings' reads (VEL-47): the workspace's Traces kept for (GetWorkspace's `trace_days`) and the vault's items by
//! name (ListSecrets). Read-only: changing them is VEL-46's.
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
}
