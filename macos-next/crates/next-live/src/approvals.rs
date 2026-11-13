//! VEL-105 step 1: approvals and letting a device in, on the live board, as Swift's AppModel does them
//! (Approvals.swift's approve/deny, TrustedDevices.swift's letIn/remove). next-board's approvals.rs has the card, its
//! hash and its words.
//!
//! - **The list:** ListApprovals with the inbox's load (`attention`), and each card as `approval.created` and
//!   `approval.updated` bring it, kept as Swift keeps them (`Kept`).
//! - **Approve:** refused in words when it can't be; else the owner's check (Touch ID or the password) on a thread of
//!   its own, so nothing waits behind the prompt; then, on the writer, signed by this Mac's device over the card's
//!   hash (`{op: "approval", id, request_sha256}` with the workspace, the card's machines and a nonce) and sent
//!   (ApproveApproval). A 409 or 404 reads the card back (GetApproval): approved already is this tap's own, sent again.
//!   Cancelled or failed, nothing is signed and nothing is sent.
//! - **Deny:** unsigned and unasked (DenyApproval), as it grants nothing.
//! - **Let in:** the owner's check, then `device.join` signed by this Mac with no machine (JoinDevice).
//! - **Not mine:** the owner's check (Swift's remove asks it too), then the waiting device off your list, unsigned
//!   (DeleteDevice), and its own sign-in ended when it has one (DeleteApp).

use std::sync::Arc;

use next_board::approvals::{self as rules, Approval, Kept};
use next_board::pb;
use pointman_client::Client;
use serde_json::{Value, json};

use crate::writes::{Work, send_work, words};
use crate::{LiveBoard, Shared, State, call, call_as, posts};

/// What the live board keeps for approvals and the let-in sheet: one field of `State`.
#[derive(Default)]
pub(crate) struct Approvals {
    pub kept: Kept,
    /// your devices as ListDevices last gave them (the let-in sheet's); None until asked
    pub devices: Option<Vec<pb::Device>>,
    /// a device changed since they were read (`device.updated`): read again when next asked
    pub devices_stale: bool,
    /// the owner's check: None asks the system's; a test's own otherwise (`LiveBoard::with_owner_check`)
    pub check: Option<next_device::owner::Check>,
}

/// Now, in unix seconds with its fraction (a card's expiry has milliseconds).
pub(crate) fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.)
}

/// Approve or Let in on a card or device that's gone from the list here.
const GONE: &str = "That approval isn't here any more.";
const DEVICE_GONE: &str = "That device isn't on your list any more.";

impl LiveBoard {
    /// Uses `check` for the owner's check in place of the system's (tests: it answers at once).
    pub fn with_owner_check(self, check: next_device::owner::Check) -> LiveBoard {
        self.shared.state.lock().unwrap().approvals.check = Some(check);
        self
    }
}

pub(crate) fn check_of(st: &State) -> next_device::owner::Check {
    st.approvals.check.clone().unwrap_or_else(next_device::owner::system)
}

/// The workspace calls are made in (GetMe's first), which a signature names.
fn workspace(client: &Client) -> Result<String, String> {
    let me: Value = call(client, "GetMe", json!({}))?;
    me["me"]["workspaces"][0]["id"].as_str().filter(|w| !w.is_empty()).map(str::to_string).ok_or_else(|| "You're in no workspace here.".into())
}

/// The card an answer carries (`{approval: …}`).
fn card_of(v: &Value) -> Option<Approval> {
    serde_json::from_value::<pb::Approval>(v.get("approval")?.clone()).ok().map(|a| Approval::of(&a))
}

// ---------------------------------------------------------------- the list

/// Core's cards for you (ListApprovals), kept as Swift keeps them. A core from before approvals, or a member who isn't
/// an owner, answers with none or a refusal: what's here stays, quietly, as Swift's loadApprovals.
pub(crate) fn load(shared: &Shared, client: &Client) {
    if let Ok(got) = call::<pb::ListApprovalsResponse>(client, "ListApprovals", json!({})) {
        let list: Vec<Approval> = got.approvals.iter().map(Approval::of).collect();
        shared.state.lock().unwrap().approvals.kept.keep_all(list);
        shared.changed();
    }
}

/// A card as an event brings it (approval.created, approval.updated).
pub(crate) fn heard(shared: &Shared, a: Option<&pb::Approval>) {
    let Some(a) = a else { return };
    shared.state.lock().unwrap().approvals.kept.keep(Approval::of(a));
    shared.changed();
}

/// One of your devices changed: the let-in sheet's list is read again when it's next asked.
pub(crate) fn devices_changed(shared: &Shared) {
    let mut st = shared.state.lock().unwrap();
    if st.approvals.devices.is_some() {
        st.approvals.devices_stale = true;
    }
}

/// Your devices read again (ListDevices), for the let-in sheet.
pub(crate) fn reload_devices(shared: &Arc<Shared>, client: &Client) {
    send_work(shared, client, Work::Run {
        run: Box::new(|_, c| call(c, "ListDevices", json!({"page": {"limit": 200}}))),
        // a list that didn't come keeps the one here; the sheet says "…" until one has
        back: Box::new(|_, _| None),
        took: Box::new(|st, v| {
            let list: Vec<pb::Device> = serde_json::from_value(v["devices"].clone()).unwrap_or_default();
            st.approvals.devices = Some(list);
            st.approvals.devices_stale = false;
        }),
    });
}

// ---------------------------------------------------------------- Approve and Deny

/// Approve (see the top of this file). Err: why it can't be, at once; a cancelled check or core's refusal comes back
/// as a line.
pub(crate) fn approve(shared: &Arc<Shared>, client: &Client, id: &str) -> Result<(), String> {
    let (a, check) = {
        let mut st = shared.state.lock().unwrap();
        let a = st.approvals.kept.get(id).cloned().ok_or(GONE)?;
        if let Some(why) = a.refusal(now()) {
            return Err(why);
        }
        if !st.approvals.kept.start(id) {
            return Ok(()); // being decided already, wherever it was pressed
        }
        (a, check_of(&st))
    };
    let Some(key) = posts::signer(shared) else {
        shared.state.lock().unwrap().approvals.kept.finish(id);
        return Err(rules::NO_KEY.into());
    };
    let (shared, client) = (shared.clone(), client.clone());
    std::thread::Builder::new()
        .name("approval-check".into())
        .spawn(move || {
            // the owner's check first: cancelled or failed, nothing is signed or sent
            let asked = check(a.check_reason().as_str()).and_then(|_| a.refusal(now()).map_or(Ok(()), Err)); // (the prompt took its time)
            if let Err(why) = asked {
                let mut st = shared.state.lock().unwrap();
                st.approvals.kept.finish(&a.id);
                st.refused.push(format!("{}: {why}", rules::APPROVE_REFUSED));
                drop(st);
                shared.changed();
                return;
            }
            let (id1, id2) = (a.id.clone(), a.id.clone());
            send_work(&shared, &client, Work::Run {
                run: Box::new(move |_, c| {
                    let ws = workspace(c)?;
                    let payload = next_device::payload(&ws, Some(a.machine.as_str()), &a.approve_fields(), next_device::now(), &next_device::nonce());
                    let signed = key.sign(&payload).map_err(|e| e.to_string())?.json();
                    match call_as::<Value>(c, "ApproveApproval", rules::approve_request(&ws, &a.id, signed)) {
                        Ok(v) => Ok(v),
                        // decided or gone before the tap: the card as core has it now; approved, it was this tap's own
                        Err(pointman_client::Error::Status { status: 404 | 409, message, .. }) => {
                            let now: Value = call(c, "GetApproval", rules::card_request(&ws, &a.id)).map_err(|_| message.clone())?;
                            match card_of(&now) {
                                Some(card) if card.approved_now() => Ok(now),
                                _ => Err(message),
                            }
                        }
                        Err(e) => Err(e.to_string()),
                    }
                }),
                back: Box::new(move |st, e| {
                    st.approvals.kept.finish(&id1);
                    Some(format!("{}: {}", rules::APPROVE_REFUSED, words(e)))
                }),
                took: Box::new(move |st, v| {
                    st.approvals.kept.finish(&id2);
                    st.approvals.kept.decided_here.push(id2.clone());
                    if let Some(card) = card_of(&v) {
                        st.approvals.kept.keep(card);
                    }
                }),
            });
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Deny: an open card only; unsigned, nothing asked. A 409 or 404 reads the card back: denied already is this tap's own.
pub(crate) fn deny(shared: &Arc<Shared>, client: &Client, id: &str) -> Result<(), String> {
    let a = {
        let mut st = shared.state.lock().unwrap();
        let a = st.approvals.kept.get(id).cloned().ok_or(GONE)?;
        if !a.is_open(now()) {
            return Err(a.refusal(now()).unwrap_or_else(|| format!("It's {} already.", a.state.word())));
        }
        if !st.approvals.kept.start(id) {
            return Ok(());
        }
        a
    };
    let (id1, id2) = (a.id.clone(), a.id.clone());
    send_work(shared, client, Work::Run {
        run: Box::new(move |_, c| {
            let ws = workspace(c)?;
            match call_as::<Value>(c, "DenyApproval", rules::card_request(&ws, &a.id)) {
                Ok(v) => Ok(v),
                Err(pointman_client::Error::Status { status: 404 | 409, message, .. }) => {
                    let now: Value = call(c, "GetApproval", rules::card_request(&ws, &a.id)).map_err(|_| message.clone())?;
                    match card_of(&now) {
                        Some(card) if card.state == rules::State::Denied => Ok(now),
                        _ => Err(message),
                    }
                }
                Err(e) => Err(e.to_string()),
            }
        }),
        back: Box::new(move |st, e| {
            st.approvals.kept.finish(&id1);
            Some(format!("{}: {}", rules::DENY_REFUSED, words(e)))
        }),
        took: Box::new(move |st, v| {
            st.approvals.kept.finish(&id2);
            st.approvals.kept.decided_here.push(id2.clone());
            if let Some(card) = card_of(&v) {
                st.approvals.kept.keep(card);
            }
        }),
    });
    Ok(())
}

// ---------------------------------------------------------------- Let in and Not mine

/// Let in (see the top of this file): the sheet's words when it can't be, at once; a cancelled check or core's refusal
/// comes back as a line.
pub(crate) fn let_in(shared: &Arc<Shared>, client: &Client, id: &str) -> Result<(), String> {
    let (d, check) = {
        let st = shared.state.lock().unwrap();
        let devices = st.approvals.devices.clone().unwrap_or_default();
        if let Some(why) = rules::let_in_words(id, &devices, st.approvals.devices.is_some()) {
            return Err(why);
        }
        (devices.into_iter().find(|d| d.id == id).ok_or(DEVICE_GONE)?, check_of(&st))
    };
    let key = posts::signer(shared).ok_or(rules::NO_KEY)?;
    let (shared, client) = (shared.clone(), client.clone());
    std::thread::Builder::new()
        .name("let-in-check".into())
        .spawn(move || {
            if let Err(why) = check(rules::let_in_reason(&d).as_str()) {
                shared.state.lock().unwrap().refused.push(format!("{}: {why}", rules::LET_IN_REFUSED));
                shared.changed();
                return;
            }
            let id = d.id.clone();
            send_work(&shared, &client, Work::Run {
                run: Box::new(move |_, c| {
                    let ws = workspace(c)?;
                    let payload = next_device::payload(&ws, None, &rules::join_fields(&d), next_device::now(), &next_device::nonce());
                    let signed = key.sign(&payload).map_err(|e| e.to_string())?.json();
                    call(c, "JoinDevice", rules::device_request(&d.id, signed))
                }),
                back: Box::new(|_, e| Some(format!("{}: {}", rules::LET_IN_REFUSED, words(e)))),
                took: Box::new(move |st, v| {
                    // in now: as core answered it, else marked in until the list is read again
                    let came: Option<pb::Device> = serde_json::from_value(v["device"].clone()).ok().filter(|d: &pb::Device| !d.id.is_empty());
                    if let Some(list) = st.approvals.devices.as_mut() {
                        if let Some(d) = list.iter_mut().find(|d| d.id == id) {
                            match came {
                                Some(c) => *d = c,
                                None => d.state = pb::device::State::STATE_JOINED.into(),
                            }
                        }
                    }
                    st.approvals.devices_stale = true;
                }),
            });
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Not mine (see the top of this file).
pub(crate) fn not_mine(shared: &Arc<Shared>, client: &Client, id: &str) -> Result<(), String> {
    let (d, app, check) = {
        let st = shared.state.lock().unwrap();
        let devices = st.approvals.devices.clone().unwrap_or_default();
        let d = devices.iter().find(|d| d.id == id).cloned().ok_or(DEVICE_GONE)?;
        if rules::is_in(&d) {
            return Err(format!("{} is in: remove it in Settings › Account.", rules::device_name(&d)));
        }
        let app = rules::signs_out(&d, &devices);
        (d, app, check_of(&st))
    };
    let (shared, client) = (shared.clone(), client.clone());
    std::thread::Builder::new()
        .name("not-mine-check".into())
        .spawn(move || {
            if let Err(why) = check(rules::remove_reason(&d).as_str()) {
                shared.state.lock().unwrap().refused.push(format!("{}: {why}", rules::NOT_MINE_REFUSED));
                shared.changed();
                return;
            }
            let name = rules::device_name(&d);
            let (id_back, id_took, name_back) = (d.id.clone(), d.id.clone(), name.clone());
            send_work(&shared, &client, Work::Run {
                run: Box::new(move |_, c| {
                    call::<Value>(c, "DeleteDevice", json!({"device": {"id": d.id}}))?;
                    if let Some(app) = app {
                        call::<Value>(c, "DeleteApp", json!({"app": {"id": app}})).map_err(|e| rules::still_signed_in(&name, &words(&e)))?;
                    }
                    Ok(Value::Null)
                }),
                back: Box::new(move |st, e| {
                    // off your list, but its sign-in didn't end: said whole, and off the list here too
                    if e.starts_with(&format!("{name_back} is removed but still signed in")) {
                        if let Some(list) = st.approvals.devices.as_mut() {
                            list.retain(|x| x.id != id_back);
                        }
                        return Some(e.to_string());
                    }
                    Some(format!("{}: {}", rules::NOT_MINE_REFUSED, words(e)))
                }),
                took: Box::new(move |st, _| {
                    if let Some(list) = st.approvals.devices.as_mut() {
                        list.retain(|x| x.id != id_took);
                    }
                }),
            });
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU16, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use next_board::Board;
    use next_board::approvals as rules;
    use pointman_client::Writes;
    use serde_json::{Value, json};
    use sha2::{Digest, Sha256};

    use crate::LiveBoard;

    fn until(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn writes(seen: &next_device::stand_in::Seen) -> Vec<(String, String, Value)> {
        seen.lock().unwrap().iter().filter(|(m, _, _)| m != "GET").cloned().collect()
    }

    /// A pending command card expiring in ten minutes, its hash its own; `apr_2`'s hash isn't (its Approve is off).
    fn cards() -> Value {
        let at = |s: i64| next_board::approvals::written((s, 0));
        let t = next_board::unix_now();
        let mut good = json!({"id": "apr_1", "kind": "KIND_COMMAND", "machines": [{"name": "mac-m4"}], "askedBy": "mac-m4",
            "command": "pm post thr_9 hi", "summary": "Posts as you", "routes": [{"method": "POST", "path": "/v1/workspaces/*/posts"}],
            "limit": 1, "state": "STATE_PENDING", "createdAt": at(t), "expiresAt": at(t + 600)});
        let card = next_board::approvals::Approval::of(&serde_json::from_value(good.clone()).unwrap());
        let text = card.card().unwrap().text();
        good["requestSha256"] = json!(Sha256::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect::<String>());
        let mut bad = good.clone();
        bad["id"] = json!("apr_2");
        bad["createdAt"] = json!(at(t - 5));
        bad["requestSha256"] = json!("0".repeat(64));
        json!({"approvals": [good, bad]})
    }

    /// core: GetMe, the two cards, two devices (this Mac in, an iPad waiting with its own sign-in); `status` is what
    /// the writes answer (200 unless a test sets it).
    fn core(status: Arc<AtomicU16>) -> (String, next_device::stand_in::Seen) {
        let list = cards();
        next_device::stand_in::core_parallel(move |method, path, _| {
            let (route, _) = path.split_once('?').unwrap_or((path, ""));
            let s = status.load(Ordering::SeqCst);
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1/approvals") => (200, list.clone()),
                ("GET", "/v1/workspaces/ws_1/approvals/apr_1") => {
                    let mut a = list["approvals"][0].clone();
                    a["state"] = json!("STATE_APPROVED");
                    a["approvedAt"] = a["createdAt"].clone();
                    (200, json!({"approval": a}))
                }
                ("GET", "/v1/me/devices") => (200, json!({"devices": [
                    {"id": "dev_11", "label": "James's Mac mini", "state": "STATE_ROOT", "fingerprint": "1A2B-3C4D-5E6F-7A8B", "current": true, "app": {"id": "app_1"}},
                    {"id": "dev_13", "label": "James's iPad", "state": "STATE_WAITING", "fingerprint": "C0FF-EE12-3456-7890", "key": "BAAA", "app": {"id": "app_7"}}]})),
                ("POST", r) if r.ends_with(":approve") || r.ends_with(":deny") || r.ends_with(":join") => {
                    if s != 200 {
                        return (s, json!({"error": {"code": "conflict", "message": "it's denied: nothing to approve"}}));
                    }
                    let mut a = list["approvals"][0].clone();
                    a["state"] = json!(if r.ends_with(":approve") { "STATE_APPROVED" } else { "STATE_DENIED" });
                    (200, json!({"approval": a}))
                }
                ("DELETE", _) => (s, if s == 200 { json!({}) } else { json!({"error": {"code": "conflict", "message": "no"}}) }),
                _ => (200, json!({})),
            }
        })
    }

    /// The board on `core`, this Mac's stand-in device key in, and an owner's check that answers `answer` and keeps
    /// what it was asked.
    fn board(answer: Result<(), String>) -> (LiveBoard, next_device::stand_in::Seen, Arc<AtomicU16>, Arc<Mutex<Vec<String>>>, Vec<u8>, String) {
        let status = Arc::new(AtomicU16::new(200));
        let (url, seen) = core(status.clone());
        let asked = Arc::new(Mutex::new(vec![]));
        let a2 = asked.clone();
        let check: next_device::owner::Check = Arc::new(move |why: &str| {
            a2.lock().unwrap().push(why.to_string());
            answer.clone()
        });
        let b = LiveBoard::open(&url, "tok").with_writes(Writes::All).with_owner_check(check);
        until("the first load", || b.loaded());
        until("the approvals", || b.approvals().len() == 2);
        let signer = Arc::new(next_device::stand_in::StandIn::new());
        let public = signer.public_key_bytes();
        let key = next_device::DeviceKey::new(signer);
        let fp = key.fingerprint().unwrap();
        *b.shared.key.lock().unwrap() = Some(key);
        *b.shared.device.lock().unwrap() = Some(next_board::DeviceState::In);
        (b, seen, status, asked, public, fp)
    }

    fn signed_payload(req: &Value, public: &[u8], fp: &str) -> Value {
        use base64::Engine;
        let s = &req["signed"];
        assert_eq!(s["device"].as_str(), Some(fp), "signed by this Mac's device");
        let payload = s["payload"].as_str().expect("a payload");
        let sig = base64::engine::general_purpose::STANDARD.decode(s["signature"].as_str().unwrap()).unwrap();
        assert!(next_device::stand_in::verify(public, format!("{}{payload}", next_device::DOMAIN).as_bytes(), &sig), "a good signature");
        serde_json::from_str(payload).unwrap()
    }

    /// Approve asks the owner, then signs `{op: "approval", id, request_sha256}` with the workspace and the card's
    /// machine, and sends ApproveApproval; the card shows approved. A card whose hash isn't its own can't be approved,
    /// and nothing is asked or sent for it. The badge counts the open ones.
    #[test]
    fn approve_asks_the_owner_then_signs_the_cards_hash() {
        let (mut b, seen, _, asked, public, fp) = board(Ok(()));
        assert_eq!(b.approvals_waiting(), 2);
        assert_eq!(b.approve_approval("apr_2"), Err(rules::NOT_THIS_CARD.into()));
        b.approve_approval("apr_1").unwrap();
        until("ApproveApproval", || !writes(&seen).is_empty());
        assert_eq!(asked.lock().unwrap().clone(), vec!["let mac-m4 run pm post thr_9 hi as you".to_string()]);
        let (m, path, req) = writes(&seen)[0].clone();
        assert_eq!((m.as_str(), path.as_str()), ("POST", "/v1/workspaces/ws_1/approvals/apr_1:approve"));
        let card = b.approvals().into_iter().find(|a| a.id == "apr_1").unwrap();
        let p = signed_payload(&req, &public, &fp);
        assert_eq!(p, json!({"op": "approval", "id": "apr_1", "request_sha256": card.request_sha256, "ws": "ws_1", "machine": "mac-m4",
            "ts": p["ts"], "nonce": p["nonce"]}));
        until("shown approved", || b.approvals().iter().any(|a| a.id == "apr_1" && a.state == rules::State::Approved));
        assert_eq!(b.approvals_waiting(), 1, "the badge drops");
        assert_eq!(writes(&seen).len(), 1, "nothing sent for apr_2");
        assert!(b.take_refused().is_empty());
    }

    /// Cancelled, the owner's check stops it: nothing signed, nothing sent, the card still open, and the line says so.
    #[test]
    fn a_cancelled_owner_check_sends_nothing() {
        let (mut b, seen, _, asked, _, _) = board(Err(next_device::owner::CANCELLED.into()));
        b.approve_approval("apr_1").unwrap();
        until("the line", || !b.shared.state.lock().unwrap().refused.is_empty());
        assert_eq!(b.take_refused(), vec![format!("{}: Cancelled.", rules::APPROVE_REFUSED)]);
        assert_eq!(asked.lock().unwrap().len(), 1);
        b.reload_devices();
        until("the devices", || b.devices_loaded());
        b.let_in_device("dev_13").unwrap();
        until("the let-in line", || !b.shared.state.lock().unwrap().refused.is_empty());
        assert_eq!(b.take_refused(), vec![format!("{}: Cancelled.", rules::LET_IN_REFUSED)]);
        std::thread::sleep(Duration::from_millis(200));
        assert!(writes(&seen).is_empty(), "nothing sent: {:?}", writes(&seen));
        assert!(b.approvals().iter().any(|a| a.id == "apr_1" && a.is_pending()), "still open");
    }

    /// Deny goes unsigned and asks nothing; a 409 for a card core has approved is read back (GetApproval) and, not
    /// denied, comes back as the line, the card still open.
    #[test]
    fn deny_is_unsigned_and_unasked() {
        let (mut b, seen, status, asked, _, _) = board(Ok(()));
        status.store(409, Ordering::SeqCst);
        b.deny_approval("apr_1").unwrap();
        until("the line", || !b.shared.state.lock().unwrap().refused.is_empty());
        let lines = b.take_refused();
        assert!(lines.len() == 1 && lines[0].starts_with(rules::DENY_REFUSED), "{lines:?}");
        let (m, path, req) = writes(&seen)[0].clone();
        assert_eq!((m.as_str(), path.as_str()), ("POST", "/v1/workspaces/ws_1/approvals/apr_1:deny"));
        assert!(req.get("signed").is_none(), "unsigned");
        assert!(asked.lock().unwrap().is_empty(), "nothing asked");
        status.store(200, Ordering::SeqCst);
        b.deny_approval("apr_1").unwrap();
        until("shown denied", || b.approvals().iter().any(|a| a.id == "apr_1" && a.state == rules::State::Denied));
    }

    /// Approve answered 409 for a card core has approved already (this tap's own, sent again): read back, kept
    /// approved, no line.
    #[test]
    fn an_approve_sent_twice_is_settled_by_reading_the_card() {
        let (mut b, seen, status, _, _, _) = board(Ok(()));
        status.store(409, Ordering::SeqCst);
        b.approve_approval("apr_1").unwrap();
        until("shown approved", || b.approvals().iter().any(|a| a.id == "apr_1" && a.state == rules::State::Approved));
        assert!(seen.lock().unwrap().iter().any(|(m, p, _)| m == "GET" && p.starts_with("/v1/workspaces/ws_1/approvals/apr_1")));
        assert!(b.take_refused().is_empty());
    }

    /// Let in asks the owner, then signs device.join with the iPad's fingerprint, key and name and no machine
    /// (JoinDevice); Not mine asks too, takes the device off (DeleteDevice) and signs out its own app (DeleteApp).
    #[test]
    fn let_in_signs_the_join_and_not_mine_forgets_and_signs_out() {
        let (mut b, seen, _, asked, public, fp) = board(Ok(()));
        assert!(b.let_in_device("dev_13").is_err(), "not read yet: the sheet says so");
        b.reload_devices();
        until("the devices", || b.devices_loaded());
        b.let_in_device("dev_13").unwrap();
        until("JoinDevice", || !writes(&seen).is_empty());
        let (m, path, req) = writes(&seen)[0].clone();
        assert_eq!((m.as_str(), path.as_str()), ("POST", "/v1/me/devices/dev_13:join"));
        let p = signed_payload(&req, &public, &fp);
        assert_eq!(p, json!({"op": "device.join", "device": "C0FF-EE12-3456-7890", "key": "BAAA", "name": "James's iPad", "ws": "ws_1",
            "ts": p["ts"], "nonce": p["nonce"]}), "no machine: a join holds on every machine");
        assert_eq!(asked.lock().unwrap().clone(), vec!["let James's iPad in".to_string()]);
        until("in", || b.devices().iter().any(|d| d.id == "dev_13" && rules::is_in(d)));
        // Not mine, on a fresh board where the iPad still waits
        let (mut b, seen, _, asked, _, _) = board(Ok(()));
        b.reload_devices();
        until("the devices", || b.devices_loaded());
        b.not_my_device("dev_13").unwrap();
        until("both writes", || writes(&seen).len() == 2);
        let w = writes(&seen);
        assert_eq!((w[0].0.as_str(), w[0].1.as_str()), ("DELETE", "/v1/me/devices/dev_13"));
        assert_eq!(w[1].0.as_str(), "DELETE");
        assert!(w[1].1.contains("app_7"), "its own sign-in: {}", w[1].1);
        assert_eq!(asked.lock().unwrap().clone(), vec!["remove James's iPad".to_string()]);
        until("off the list", || b.devices().iter().all(|d| d.id != "dev_13"));
        assert!(b.not_my_device("dev_11").is_err(), "this Mac is in");
    }

    /// Held to the scratch thread or read-only, none of these goes: refused before anything is asked.
    #[test]
    fn a_held_board_approves_and_lets_in_nothing() {
        let (b, seen, _, asked, _, _) = board(Ok(()));
        let mut b = b.with_writes(Writes::Thread("thr_9".into()));
        assert!(b.approve_approval("apr_1").unwrap_err().contains("Next writes only in thr_9"));
        assert!(b.deny_approval("apr_1").is_err());
        assert!(b.let_in_device("dev_13").is_err());
        assert!(b.not_my_device("dev_13").is_err());
        std::thread::sleep(Duration::from_millis(200));
        assert!(writes(&seen).is_empty() && asked.lock().unwrap().is_empty());
    }
}
