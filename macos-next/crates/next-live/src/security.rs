//! VEL-105 step 3 (dd-security): Settings › Privacy & Security on the live board (next_board::security has the words,
//! the types and the fixture's). The machines' keys (`ListMachines`): read the first time they're asked for, again after
//! each write to one, and on `reload_machine_keys`. A vault item's page (`GetSecret`, its log 200 long). And the page's
//! four writes: `ApproveMachine`, `RejectMachine`, `UpdateSecret {accessRemove}` and `RevokeSecret`.
//!
//! Each write goes once, on a thread of its own, and nothing here changes until core says yes: then what it changed is
//! read again (the keys; the item and the vault's list). A refusal changes nothing, and its words wait in
//! `take_security_said`. After an approve, this Mac trusts the machine's key to seal terminals to only if the key core
//! answers with has the fingerprint the person compared, worked out here from the key and never core's text
//! (next_device::trust, as Swift's MachinesSection.approve); otherwise its line says why.
//!
//! Never a value: none of these calls carries one, and GetSecret's answer has names, machines and paths only.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use next_board::security::{Done, Said, Write, machine_shown, no_key, not_trusted};
use next_board::{Machine, pb};
use next_device::trust::{fingerprint_of_key, same};
use pointman_client::Client;
use serde_json::{Map, Value, json};

use crate::Shared;

/// The live board's: the machines' keys, the items' pages, and the writes on their way and what they came to.
#[derive(Default)]
pub(crate) struct Security {
    /// ListMachines' last answer; None: none yet
    keys: Option<Vec<Machine>>,
    /// they've been asked for (a failed read isn't asked again until a reload)
    keys_read: bool,
    /// items' pages as GetSecret last answered, by name; Err: core's words, before any page came
    items: HashMap<String, Result<pb::Secret, String>>,
    /// items asked for and not answered yet
    items_asked: HashSet<String>,
    /// writes sent and not answered yet
    busy: usize,
    said: Vec<Said>,
}

fn spawn(name: &str, f: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new().name(name.into()).spawn(f) {
        eprintln!("pointman-next: {name}: {e}");
    }
}

/// `machine_17`, `secret_4`: one of core's ids, not a name.
fn is_id(s: &str, prefix: &str) -> bool {
    s.strip_prefix(prefix).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

// ---- the machines' keys

/// The keys as last read; the first ask reads them.
pub(crate) fn machine_keys(shared: &Arc<Shared>, client: &Client) -> Vec<Machine> {
    let (keys, ask) = {
        let mut st = shared.state.lock().unwrap();
        let ask = !std::mem::replace(&mut st.security.keys_read, true);
        (st.security.keys.clone().unwrap_or_default(), ask)
    };
    if ask {
        read_keys(shared, client);
    }
    keys
}

/// ListMachines, on a thread.
pub(crate) fn read_keys(shared: &Arc<Shared>, client: &Client) {
    shared.state.lock().unwrap().security.keys_read = true;
    let (s, c) = (shared.clone(), client.clone());
    spawn("live-machine-keys", move || {
        keys_of(&s, &c);
        s.changed();
    });
}

/// ListMachines now: the keys here once it answers; a failure keeps those already here.
fn keys_of(shared: &Shared, client: &Client) {
    match crate::call::<pb::ListMachinesResponse>(client, "ListMachines", json!({"page": {"limit": 200}})) {
        Ok(got) => shared.state.lock().unwrap().security.keys = Some(got.machines),
        Err(e) => eprintln!("pointman-next: the machines' keys: {e}"),
    }
}

/// A machine as the write names it (its id where core gave one, its name too) and as the page shows it.
fn machine_ref(shared: &Shared, machine: &str) -> (Value, String) {
    let st = shared.state.lock().unwrap();
    let known = st.security.keys.iter().flatten().find(|m| m.id == machine || m.name == machine);
    let shown = known.map(machine_shown).unwrap_or_else(|| machine.to_string());
    let id = known.map(|m| m.id.clone()).filter(|i| is_id(i, "machine_")).or_else(|| is_id(machine, "machine_").then(|| machine.to_string()));
    let name = known.map(|m| m.name.clone()).filter(|n| !n.is_empty()).or_else(|| (!is_id(machine, "machine_")).then(|| machine.to_string()));
    let mut r = Map::new();
    if let Some(id) = id {
        r.insert("id".into(), id.into());
    }
    if let Some(name) = name {
        r.insert("name".into(), name.into());
    }
    (Value::Object(r), shown)
}

// ---- a vault item's page

/// The item as last read; the first ask reads it. None: not read yet.
pub(crate) fn vault_item(shared: &Arc<Shared>, client: &Client, name: &str) -> Option<Result<pb::Secret, String>> {
    let (got, ask) = {
        let mut st = shared.state.lock().unwrap();
        let got = st.security.items.get(name).cloned();
        let ask = got.is_none() && st.security.items_asked.insert(name.to_string());
        (got, ask)
    };
    if ask {
        read_item(shared, client, name);
    }
    got
}

/// GetSecret, on a thread.
pub(crate) fn read_item(shared: &Arc<Shared>, client: &Client, name: &str) {
    shared.state.lock().unwrap().security.items_asked.insert(name.to_string());
    let (s, c, name) = (shared.clone(), client.clone(), name.to_string());
    spawn("live-vault-item", move || {
        item_of(&s, &c, &name);
        s.changed();
    });
}

/// GetSecret now, with its log 200 long (VaultItemSheet's): a failure keeps a page already here, else says why.
fn item_of(shared: &Shared, client: &Client, name: &str) {
    let req = json!({"secret": secret_ref(shared, name), "logLimit": 200});
    let got = crate::call::<pb::GetSecretResponse>(client, "GetSecret", req)
        .map_err(|e| crate::writes::words(&e))
        .and_then(|r| r.secret.as_option().cloned().ok_or_else(|| "Core's answer had no secret.".to_string()));
    let mut st = shared.state.lock().unwrap();
    st.security.items_asked.remove(name);
    match got {
        Ok(item) => {
            st.security.items.insert(name.to_string(), Ok(item));
        }
        Err(why) => {
            eprintln!("pointman-next: {name}'s page: {why}");
            if !matches!(st.security.items.get(name), Some(Ok(_))) {
                st.security.items.insert(name.to_string(), Err(why));
            }
        }
    }
}

/// An item as the call names it: by its id where the vault's list has one (its name too), else by its name.
fn secret_ref(shared: &Shared, name: &str) -> Value {
    let st = shared.state.lock().unwrap();
    let id = st
        .secrets
        .iter()
        .chain(st.security.items.values().filter_map(|r| r.as_ref().ok()))
        .find(|s| s.name == name)
        .map(|s| s.id.clone())
        .filter(|id| is_id(id, "secret_"));
    match id {
        Some(id) => json!({"id": id, "name": name}),
        None => json!({"name": name}),
    }
}

// ---- the writes

/// `w` sent once, on a thread: what it came to waits in `take_security_said`, and what it changed is read again.
pub(crate) fn write(shared: &Arc<Shared>, client: &Client, w: Write) -> Result<(), String> {
    let (method, req, shown) = match &w {
        Write::Approve { machine, fingerprint } => {
            if fingerprint.trim().is_empty() {
                return Err("Approve needs the fingerprint you compared.".into());
            }
            let (m, shown) = machine_ref(shared, machine);
            ("ApproveMachine", json!({"machine": m, "fingerprint": fingerprint}), shown)
        }
        Write::TurnDown { machine } => {
            let (m, shown) = machine_ref(shared, machine);
            ("RejectMachine", json!({"machine": m}), shown)
        }
        Write::RemoveAccess { name, handle } => {
            ("UpdateSecret", json!({"secret": secret_ref(shared, name), "accessRemove": [{"name": handle}]}), name.clone())
        }
        Write::Revoke { name } => ("RevokeSecret", json!({"secret": secret_ref(shared, name)}), name.clone()),
    };
    shared.state.lock().unwrap().security.busy += 1;
    shared.changed();
    let (s, c) = (shared.clone(), client.clone());
    spawn("live-security", move || {
        let result = crate::call::<Value>(&c, method, req).map_err(|e| crate::writes::words(&e)).map(|got| done(&s, &w, &got, &shown));
        // what it changed, read again before it's said done (a refusal changed nothing)
        if result.is_ok() {
            match &w {
                Write::Approve { .. } | Write::TurnDown { .. } => keys_of(&s, &c),
                Write::RemoveAccess { name, .. } => {
                    item_of(&s, &c, name);
                    let _ = crate::settings::secrets_of(&s, &c);
                }
                Write::Revoke { name } => {
                    s.state.lock().unwrap().security.items.remove(name);
                    let _ = crate::settings::secrets_of(&s, &c);
                }
            }
        }
        let mut st = s.state.lock().unwrap();
        st.security.busy = st.security.busy.saturating_sub(1);
        st.security.said.push(Said { write: w, shown, result });
        drop(st);
        s.changed();
    });
    Ok(())
}

/// What core's yes came to. An approve: the key core now holds, checked against the fingerprint compared, trusted here
/// only when they're alike.
fn done(shared: &Shared, w: &Write, got: &Value, shown: &str) -> Done {
    match w {
        Write::Approve { machine, fingerprint } => {
            let m = &got["machine"];
            let id = m["id"].as_str().filter(|i| !i.is_empty()).unwrap_or(machine);
            let name = m["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(shown);
            let not_trusted = match m["key"].as_str().and_then(fingerprint_of_key) {
                None => Some(no_key(name)),
                Some(held) if !same(&held, fingerprint) => Some(not_trusted(name, &held, fingerprint)),
                Some(held) => shared.trust().trust(&held, id).err().map(|e| format!("Approved, but this Mac couldn't keep {name}'s key: {e}")),
            };
            Done::Approved { not_trusted }
        }
        Write::TurnDown { .. } => Done::TurnedDown,
        Write::RemoveAccess { .. } => Done::Removed,
        Write::Revoke { .. } => {
            Done::Revoked { saved: got["saved"].as_array().into_iter().flatten().filter_map(|p| p.as_str().map(str::to_string)).collect() }
        }
    }
}

pub(crate) fn take_said(shared: &Shared) -> Option<Said> {
    let mut st = shared.state.lock().unwrap();
    (!st.security.said.is_empty()).then(|| st.security.said.remove(0))
}

pub(crate) fn busy(shared: &Shared) -> bool {
    shared.state.lock().unwrap().security.busy > 0
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    use base64::Engine;
    use base64::engine::general_purpose::STANDARD as B64;
    use next_board::Board;
    use next_board::security::Done;
    use next_device::trust::{MachineTrust, fingerprint_of_key};
    use pointman_client::Writes;
    use serde_json::{Value, json};

    use crate::LiveBoard;

    /// open.rs's tests' machine: its private key is 32 nines
    const MACHINE_PUBLIC: &str = "V9tLNZ8jrl4Ubk4lEgVnBHIlBjSMFQwUdT0Mkz0E1CE=";

    fn until(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn said(b: &mut LiveBoard) -> next_board::security::Said {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(s) = b.take_security_said() {
                return s;
            }
            assert!(Instant::now() < end, "timed out waiting for the write's answer");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn me() -> (u16, Value) {
        (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}}))
    }

    fn studio(state: &str, key: Option<&str>) -> Value {
        let mut m = json!({"id": "machine_9", "name": "studio", "state": state, "fingerprint": "DEAD-BEEF-0000-1111"});
        if let Some(k) = key {
            m["key"] = json!(k);
        }
        m
    }

    /// GRAFANA_API_KEY as core has it, `access` its list (whoever stored it first).
    fn item(access: &[&str]) -> Value {
        json!({"name": "GRAFANA_API_KEY", "id": "secret_41", "kind": "KIND_VALUE", "version": 3,
            "createdBy": {"id": "mem_1", "name": "james"},
            "access": access.iter().map(|h| json!({"id": format!("mem_{}", h.len()), "name": h})).collect::<Vec<_>>(),
            "machines": [{"id": "machine_1", "name": "mac-m4"}],
            "log": [{"action": "ACTION_RUN", "version": 3, "by": {"id": "mem_8", "name": "velocity"}, "machine": {"name": "mac-m4"},
                     "detail": "curl grafana", "at": "2026-11-07T07:00:00Z"}]})
    }

    /// A stand-in core with one machine waiting (studio) and one item (GRAFANA_API_KEY, secret_41): ApproveMachine
    /// answers with `held` as the key it holds, and `refuse` turns every write down as core's 403 does.
    fn core(held: Option<&'static str>, refuse: bool) -> (String, next_device::stand_in::Seen) {
        let approved = Mutex::new(false);
        let access = Mutex::new(vec!["james", "velocity"]);
        next_device::stand_in::core(move |method, path, _| {
            let no = || (403, json!({"error": {"code": "forbidden", "message": "whoever stored it, or a workspace's owner or admin, through an app"}}));
            match (method, path.split('?').next().unwrap()) {
                ("GET", "/v1/me") => me(),
                ("GET", "/v1/workspaces/ws_1/machines") => {
                    let state = if *approved.lock().unwrap() { "STATE_APPROVED" } else { "STATE_PENDING" };
                    (200, json!({"machines": [studio(state, held)]}))
                }
                ("POST", "/v1/workspaces/ws_1/machines/machine_9:approve") if refuse => no(),
                ("POST", "/v1/workspaces/ws_1/machines/machine_9:approve") => {
                    *approved.lock().unwrap() = true;
                    (200, json!({"machine": studio("STATE_APPROVED", held)}))
                }
                ("POST", "/v1/workspaces/ws_1/machines/machine_9:reject") if refuse => no(),
                ("POST", "/v1/workspaces/ws_1/machines/machine_9:reject") => (200, json!({})),
                ("GET", "/v1/workspaces/ws_1/secrets") => (200, json!({"secrets": [item(access.lock().unwrap().as_slice())]})),
                ("GET", "/v1/workspaces/ws_1/secrets/secret_41") => (200, json!({"secret": item(access.lock().unwrap().as_slice())})),
                ("PATCH", "/v1/workspaces/ws_1/secrets/secret_41") if refuse => no(),
                ("PATCH", "/v1/workspaces/ws_1/secrets/secret_41") => {
                    access.lock().unwrap().retain(|h| *h != "velocity");
                    (200, json!({"secret": item(access.lock().unwrap().as_slice())}))
                }
                ("POST", "/v1/workspaces/ws_1/secrets/secret_41:revoke") if refuse => no(),
                ("POST", "/v1/workspaces/ws_1/secrets/secret_41:revoke") => (200, json!({"saved": ["~/grafana.hdr on mac-m4 (v3)"]})),
                _ => (200, json!({})),
            }
        })
    }

    fn asked(seen: &next_device::stand_in::Seen, method: &str, path: &str) -> Vec<Value> {
        seen.lock().unwrap().iter().filter(|(m, p, _)| m == method && p.split('?').next() == Some(path)).map(|(_, _, r)| r.clone()).collect()
    }

    fn board(url: &str) -> LiveBoard {
        let b = LiveBoard::open(url, "tok").with_trust(MachineTrust::in_memory());
        until("the first load", || b.loaded());
        b
    }

    #[test]
    fn the_machines_keys_load_the_first_time_theyre_asked_for() {
        let (url, seen) = core(Some(MACHINE_PUBLIC), false);
        let b = board(&url);
        until("the keys", || !b.machine_keys().is_empty());
        let keys = b.machine_keys();
        assert_eq!((keys[0].name.as_str(), keys[0].fingerprint.as_str()), ("studio", "DEAD-BEEF-0000-1111"));
        assert_eq!(asked(&seen, "GET", "/v1/workspaces/ws_1/machines").len(), 1, "read once, not every time they're drawn");
    }

    /// Approve sends the fingerprint compared, and this Mac trusts the key core answers with only because it has it.
    #[test]
    fn approving_sends_the_fingerprint_compared_and_trusts_the_key_core_holds_when_its_that_one() {
        let (url, seen) = core(Some(MACHINE_PUBLIC), false);
        let mut b = board(&url);
        until("the keys", || !b.machine_keys().is_empty());
        let fp = fingerprint_of_key(MACHINE_PUBLIC).unwrap();
        b.approve_machine_key("machine_9", &fp).unwrap();
        let s = said(&mut b);
        assert_eq!(s.result, Ok(Done::Approved { not_trusted: None }));
        assert_eq!(s.line(), None);
        let sent = asked(&seen, "POST", "/v1/workspaces/ws_1/machines/machine_9:approve");
        assert_eq!(sent.len(), 1, "sent once");
        assert_eq!(sent[0]["fingerprint"].as_str(), Some(fp.as_str()));
        assert!(b.shared.trust().is_trusted(&fp, &["machine_9"]));
        // the keys read again: approved now
        until("the keys again", || b.machine_keys().first().is_some_and(|m| m.state == next_board::pb::machine::State::STATE_APPROVED));
        assert!(!b.security_busy());
    }

    /// The key core answers with isn't the one compared: approved in core, but not trusted here, and the line says so.
    #[test]
    fn a_key_core_holds_that_isnt_the_one_compared_isnt_trusted_and_the_line_says_why() {
        let other: &'static str = Box::leak(B64.encode([7u8; 32]).into_boxed_str());
        let (url, _) = core(Some(other), false);
        let mut b = board(&url);
        until("the keys", || !b.machine_keys().is_empty());
        b.approve_machine_key("machine_9", "DEAD-BEEF-0000-1111").unwrap();
        let s = said(&mut b);
        let held = fingerprint_of_key(other).unwrap();
        let why = next_board::security::not_trusted("studio", &held, "DEAD-BEEF-0000-1111");
        assert_eq!(s.result, Ok(Done::Approved { not_trusted: Some(why.clone()) }));
        assert_eq!(s.line(), Some(why));
        assert!(!b.shared.trust().is_trusted(&held, &["machine_9", "studio"]), "never trusted");
        assert!(b.shared.trust().trusted("machine_9").is_empty());
        // and with no key at all in core's answer: nothing to check, so nothing trusted
        let (url, _) = core(None, false);
        let mut b = board(&url);
        until("the keys", || !b.machine_keys().is_empty());
        b.approve_machine_key("machine_9", "DEAD-BEEF-0000-1111").unwrap();
        assert_eq!(said(&mut b).line(), Some(next_board::security::no_key("studio")));
        assert!(b.shared.trust().trusted("machine_9").is_empty());
    }

    #[test]
    fn a_refused_approve_trusts_nothing_and_leaves_the_key_waiting_with_cores_words() {
        let (url, seen) = core(Some(MACHINE_PUBLIC), true);
        let mut b = board(&url);
        until("the keys", || !b.machine_keys().is_empty());
        let fp = fingerprint_of_key(MACHINE_PUBLIC).unwrap();
        b.approve_machine_key("machine_9", &fp).unwrap();
        let s = said(&mut b);
        assert_eq!(s.line().as_deref(), Some("Couldn't approve studio: whoever stored it, or a workspace's owner or admin, through an app"));
        assert!(b.shared.trust().trusted("machine_9").is_empty());
        assert_eq!(b.machine_keys()[0].state, next_board::pb::machine::State::STATE_PENDING);
        assert_eq!(asked(&seen, "GET", "/v1/workspaces/ws_1/machines").len(), 1, "a refusal reads nothing again");
        b.turn_down_machine_key("machine_9").unwrap();
        assert!(said(&mut b).line().unwrap().starts_with("Couldn't turn down studio: "));
    }

    #[test]
    fn turning_down_sends_reject_and_reads_the_keys_again() {
        let (url, seen) = core(Some(MACHINE_PUBLIC), false);
        let mut b = board(&url);
        until("the keys", || !b.machine_keys().is_empty());
        b.turn_down_machine_key("machine_9").unwrap();
        assert_eq!(said(&mut b).result, Ok(Done::TurnedDown));
        assert_eq!(asked(&seen, "POST", "/v1/workspaces/ws_1/machines/machine_9:reject").len(), 1);
        assert_eq!(asked(&seen, "GET", "/v1/workspaces/ws_1/machines").len(), 2);
    }

    #[test]
    fn an_items_page_is_read_once_by_its_id_with_its_log_and_never_opens_it() {
        let (url, seen) = core(None, false);
        let b = board(&url);
        until("the vault", || !b.secrets().is_empty());
        assert_eq!(b.vault_item("GRAFANA_API_KEY"), None, "not read yet");
        until("its page", || b.vault_item("GRAFANA_API_KEY").is_some());
        let item = b.vault_item("GRAFANA_API_KEY").unwrap().unwrap();
        assert_eq!(next_board::security::access(&item), ["james", "velocity"]);
        assert_eq!(next_board::security::action(&item.log[0]), "@velocity ran a command with v3 on mac-m4");
        assert_eq!(asked(&seen, "GET", "/v1/workspaces/ws_1/secrets/secret_41").len(), 1);
        for (m, p, _) in seen.lock().unwrap().iter() {
            assert!(!p.contains(":reveal") && !p.contains(":use") && !p.contains(":save"), "{m} {p}");
        }
    }

    #[test]
    fn removing_someone_sends_access_remove_and_their_name_leaves_the_page() {
        let (url, seen) = core(None, false);
        let mut b = board(&url);
        until("the vault", || !b.secrets().is_empty());
        until("its page", || b.vault_item("GRAFANA_API_KEY").is_some());
        b.remove_vault_access("GRAFANA_API_KEY", "velocity").unwrap();
        assert_eq!(said(&mut b).result, Ok(Done::Removed));
        let sent = asked(&seen, "PATCH", "/v1/workspaces/ws_1/secrets/secret_41");
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["accessRemove"], json!([{"name": "velocity"}]));
        let item = b.vault_item("GRAFANA_API_KEY").unwrap().unwrap();
        assert_eq!(next_board::security::access(&item), ["james"], "read again before it was said done");
    }

    #[test]
    fn a_refused_remove_or_revoke_leaves_the_item_as_it_was() {
        let (url, _) = core(None, true);
        let mut b = board(&url);
        until("the vault", || !b.secrets().is_empty());
        until("its page", || b.vault_item("GRAFANA_API_KEY").is_some());
        b.remove_vault_access("GRAFANA_API_KEY", "velocity").unwrap();
        assert_eq!(said(&mut b).line().as_deref(),
                   Some("Couldn't take GRAFANA_API_KEY away from @velocity: whoever stored it, or a workspace's owner or admin, through an app"));
        assert_eq!(next_board::security::access(&b.vault_item("GRAFANA_API_KEY").unwrap().unwrap()), ["james", "velocity"]);
        b.revoke_secret("GRAFANA_API_KEY").unwrap();
        assert!(said(&mut b).line().unwrap().starts_with("Couldn't revoke GRAFANA_API_KEY: "));
        assert!(b.vault_item("GRAFANA_API_KEY").unwrap().is_ok(), "its page stays");
        assert_eq!(b.secrets().len(), 1);
    }

    #[test]
    fn revoking_says_which_files_it_is_still_in_and_reads_the_vault_again() {
        let (url, seen) = core(None, false);
        let mut b = board(&url);
        until("the vault", || !b.secrets().is_empty());
        let lists = asked(&seen, "GET", "/v1/workspaces/ws_1/secrets").len();
        b.revoke_secret("GRAFANA_API_KEY").unwrap();
        let s = said(&mut b);
        assert_eq!(s.result, Ok(Done::Revoked { saved: vec!["~/grafana.hdr on mac-m4 (v3)".into()] }));
        assert_eq!(asked(&seen, "POST", "/v1/workspaces/ws_1/secrets/secret_41:revoke").len(), 1);
        assert!(asked(&seen, "GET", "/v1/workspaces/ws_1/secrets").len() > lists);
    }

    /// Next on a board it may only read sends none of them, and says so.
    #[test]
    fn a_read_only_board_sends_none_of_the_writes() {
        let (url, seen) = core(Some(MACHINE_PUBLIC), false);
        let mut b = LiveBoard::open(&url, "tok").with_writes(Writes::None).with_trust(MachineTrust::in_memory());
        until("the first load", || b.loaded());
        until("the keys", || !b.machine_keys().is_empty());
        assert!(b.approve_machine_key("machine_9", "DEAD-BEEF-0000-1111").unwrap_err().contains("read-only"));
        assert!(b.turn_down_machine_key("machine_9").is_err());
        assert!(b.remove_vault_access("GRAFANA_API_KEY", "velocity").is_err());
        assert!(b.revoke_secret("GRAFANA_API_KEY").is_err());
        for (m, p, _) in seen.lock().unwrap().iter() {
            assert!(m != "PATCH" && !p.contains(":approve") && !p.contains(":reject") && !p.contains(":revoke"), "sent {m} {p}");
        }
    }
}
