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
//! - **Settings › Account (step 2):** Pair a Device's code (CreatePairing); Remove (Not mine's, and for a device that's
//!   in, `device.leave` signed by this Mac: LeaveDevice); Sign Out on another app (DeleteApp); Sign Out of this Mac
//!   (Next's kept token forgotten, the client handed none, so core's next refusal signs it out, as VEL-87's).

use std::sync::Arc;

use next_board::approvals::{self as rules, Approval, Kept};
use next_board::pb;
use pointman_client::Client;
use serde_json::{Value, json};

use crate::writes::{Job, Work, send, send_work, words};
use crate::{LiveBoard, Shared, State, call, call_as, posts};

/// What the live board keeps for approvals and the let-in sheet: one field of `State`.
#[derive(Default)]
pub(crate) struct Approvals {
    pub kept: Kept,
    /// your devices as ListDevices last gave them (the let-in sheet's); None until asked
    pub devices: Option<Vec<pb::Device>>,
    /// a device changed since they were read (`device.updated`): read again when next asked
    pub devices_stale: bool,
    /// they've been asked for once already (the first `devices()` reads them, with your apps and you)
    pub devices_asked: bool,
    /// the owner's check: None asks the system's; a test's own otherwise (`LiveBoard::with_owner_check`)
    pub check: Option<next_device::owner::Check>,
    /// step 2: Pair a Device's code once core has answered
    pub pairing: Option<Result<next_board::account::Pairing, String>>,
    /// the apps signed in as you (ListApps), read with the devices; None until then
    pub apps: Option<Vec<pb::App>>,
    /// Sign Out of this Mac: what forgets the kept token (None: the Keychain's item); and that it's been done
    pub forget_token: Option<TokenForget>,
    pub signed_out_here: bool,
    /// VEL-181: how many times (`Board::sign_outs`)
    pub sign_outs: u64,
    /// you as GetMe has you, read with your devices and after your picture changes (Settings › Account's card)
    pub profile: Option<pb::Member>,
    /// step 4: the last sign-in started, by its extension's id, and where it got to
    pub sign_in: Option<(String, Result<next_board::agents_writes::SignIn, String>)>,
    /// EXT-197: a form's last sign-in, and where it's got to
    pub form_sign_in: Option<Result<next_board::agents_writes::FormSignIn, String>>,
    /// MB-1052: the last sign-in opened in your browser (OpenSignIn), by its hash, and where it got to
    pub opening: Option<(String, next_board::agents_writes::Opening)>,
    /// VEL-189: each extension's last change from here, and where it's got to
    pub changing: std::collections::HashMap<String, next_board::extensions::Changing>,
}

/// What forgets Next's kept token for the board (the Keychain item, or a test's stand-in).
pub(crate) type TokenForget = Arc<dyn Fn() -> Result<(), String> + Send + Sync>;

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

    /// Uses `forget` in place of the Keychain when this Mac signs out (tests).
    pub fn with_token_forgetter(self, forget: impl Fn() -> Result<(), String> + Send + Sync + 'static) -> LiveBoard {
        self.shared.state.lock().unwrap().approvals.forget_token = Some(Arc::new(forget));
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

/// Your devices read again (ListDevices), for the let-in sheet and Settings › Account, and the apps signed in as you
/// with them (ListApps).
pub(crate) fn reload_devices(shared: &Arc<Shared>, client: &Client) {
    reload_profile(shared, client);
    send_work(shared, client, Work::Run {
        run: Box::new(|_, c| call(c, "ListApps", json!({}))),
        back: Box::new(|_, _| None),
        took: Box::new(|st, v| {
            st.approvals.apps = Some(serde_json::from_value(v["apps"].clone()).unwrap_or_default());
        }),
    });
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

/// Not mine (see the top of this file): Remove, for a device that isn't in.
pub(crate) fn not_mine(shared: &Arc<Shared>, client: &Client, id: &str) -> Result<(), String> {
    {
        let st = shared.state.lock().unwrap();
        let devices = st.approvals.devices.clone().unwrap_or_default();
        let d = devices.iter().find(|d| d.id == id).ok_or(DEVICE_GONE)?;
        if rules::is_in(d) {
            return Err(format!("{} is in: remove it in Settings › Account.", rules::device_name(d)));
        }
    }
    remove(shared, client, id, rules::NOT_MINE_REFUSED)
}

/// Remove (Settings › Account): the owner's check, then `device.leave` signed by this Mac for a device that's in
/// (LeaveDevice) or the device forgotten unsigned for one that isn't (DeleteDevice), and its own sign-in ended
/// (DeleteApp) when it has one. `refused`: its line's start when core turns it down.
pub(crate) fn remove_device(shared: &Arc<Shared>, client: &Client, id: &str) -> Result<(), String> {
    remove(shared, client, id, next_board::account::REMOVE_REFUSED)
}

fn remove(shared: &Arc<Shared>, client: &Client, id: &str, refused: &'static str) -> Result<(), String> {
    let (d, app, leaving, check) = {
        let st = shared.state.lock().unwrap();
        let devices = st.approvals.devices.clone().unwrap_or_default();
        let d = devices.iter().find(|d| d.id == id).cloned().ok_or(DEVICE_GONE)?;
        let app = match next_board::account::sign_in_of(&d, &devices) {
            next_board::account::SignIn::SignsOut(app) => Some(app),
            _ => None,
        };
        let leaving: Vec<String> = next_board::account::leaving_with(&d, &devices).into_iter().map(|x| x.id).collect();
        (d, app, leaving, check_of(&st))
    };
    // one that's in leaves signed by this Mac: none to sign with, nothing changes
    let key = if rules::is_in(&d) { Some(posts::signer(shared).ok_or(rules::NO_KEY)?) } else { None };
    let (shared, client) = (shared.clone(), client.clone());
    std::thread::Builder::new()
        .name("remove-check".into())
        .spawn(move || {
            if let Err(why) = check(rules::remove_reason(&d).as_str()) {
                shared.state.lock().unwrap().refused.push(format!("{refused}: {why}"));
                shared.changed();
                return;
            }
            let name = rules::device_name(&d);
            let (id_back, id_took, name_back) = (d.id.clone(), d.id.clone(), name.clone());
            send_work(&shared, &client, Work::Run {
                run: Box::new(move |_, c| {
                    match key {
                        Some(k) => {
                            let ws = workspace(c)?;
                            let payload = next_device::payload(&ws, None, &rules::leave_fields(&d), next_device::now(), &next_device::nonce());
                            let signed = k.sign(&payload).map_err(|e| e.to_string())?.json();
                            call::<Value>(c, "LeaveDevice", rules::device_request(&d.id, signed))?;
                        }
                        None => {
                            call::<Value>(c, "DeleteDevice", json!({"device": {"id": d.id}}))?;
                        }
                    }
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
                    Some(format!("{refused}: {}", words(e)))
                }),
                took: Box::new(move |st, _| {
                    if let Some(list) = st.approvals.devices.as_mut() {
                        list.retain(|x| x.id != id_took && !leaving.contains(&x.id));
                    }
                    st.approvals.devices_stale = true;
                }),
            });
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

// ---------------------------------------------------------------- Settings › Account (step 2)

/// You as GetMe has you now (your picture with it).
fn reload_profile(shared: &Arc<Shared>, client: &Client) {
    send_work(shared, client, Work::Run {
        run: Box::new(|_, c| call(c, "GetMe", json!({}))),
        back: Box::new(|_, _| None),
        took: Box::new(|st, v| {
            st.approvals.profile = serde_json::from_value(v["me"].clone()).ok();
        }),
    });
}

/// Your picture from the image file at `path` (UpdateAvatar): an upright JPEG no bigger than 1024 px, as Swift's
/// ProfilePicture.jpeg; a file ImageIO can't read says so at once. Then you're read again.
pub(crate) fn set_avatar(shared: &Arc<Shared>, client: &Client, path: &std::path::Path) -> Result<(), String> {
    use base64::Engine;
    let bytes = std::fs::read(path).map_err(|_| next_board::account::AVATAR_UNREADABLE.to_string())?;
    let (jpeg, _) = crate::image_prep::shrink(&bytes, 1024, 0.9).ok_or(next_board::account::AVATAR_UNREADABLE)?;
    let image = base64::engine::general_purpose::STANDARD.encode(jpeg);
    let (s2, c2) = (shared.clone(), client.clone());
    send(shared, client, Job {
        method: "UpdateAvatar",
        req: json!({"changes": {"image": image}}),
        late: None,
        back: Box::new(|_, e| Some(format!("{}: {}", next_board::account::AVATAR_REFUSED, words(e)))),
        took: Box::new(move |_, _| reload_profile(&s2, &c2)),
    });
    Ok(())
}

// ---------------------------------------------------------------- Settings › Agents (step 4)

/// The change `made` was, unless another has been made since.
pub(crate) fn settle(st: &mut State, id: &str, made: &next_board::extensions::Changing, f: impl FnOnce(&mut next_board::extensions::Changing)) {
    if let Some(c) = st.approvals.changing.get_mut(id).filter(|c| *c == made) {
        f(c);
    }
}

/// An extension added to machines or brought to its newest there (InstallExtension), or taken off them
/// (UninstallExtension); the list read again once core says so, a refusal as a line. Where it's got to is kept
/// (`extension_change`) until its next change.
pub(crate) fn change_extension(shared: &Arc<Shared>, client: &Client, id: &str, change: next_board::agents_writes::Change) {
    use next_board::extensions::Changing;
    let (method, req, refused) = next_board::agents_writes::change_call(id, &change);
    let made = Changing { change, since: next_board::unix_now(), taken: false, refused: None };
    shared.state.lock().unwrap().approvals.changing.insert(id.to_string(), made.clone());
    let s2 = shared.clone();
    let (i1, m1, i2, m2) = (id.to_string(), made.clone(), id.to_string(), made);
    send(shared, client, Job {
        method,
        req,
        late: None,
        back: Box::new(move |st, e| {
            settle(st, &i1, &m1, |c| c.refused = Some(words(e)));
            Some(format!("{refused}: {}", words(e)))
        }),
        took: Box::new(move |st, _| {
            settle(st, &i2, &m2, |c| c.taken = true);
            s2.want(crate::Want::Extensions);
        }),
    });
    shared.changed();
}

/// Sign in to an extension or an MCP server (CreateSignIn): where it got to comes as `sign_in`.
pub(crate) fn start_sign_in(shared: &Arc<Shared>, client: &Client, id: &str) {
    use next_board::agents_writes::{self as aw, SignIn};
    shared.state.lock().unwrap().approvals.sign_in = None;
    let (i1, i2) = (id.to_string(), id.to_string());
    send(shared, client, Job {
        method: "CreateSignIn",
        req: json!({"extension": {"id": id}}),
        late: None,
        back: Box::new(move |st, e| {
            st.approvals.sign_in = Some((i1, Err(words(e))));
            Some(format!("{}: {}", aw::SIGN_IN_REFUSED, words(e)))
        }),
        took: Box::new(move |st, v| st.approvals.sign_in = Some((i2, Ok(SignIn::of(&v["signIn"]))))),
    });
}

/// EXT-197: one of an extension's forms signed in on its machine (CreateSignIn with `form`, `label` and Sign in
/// yourself's `start`), as Swift's `ExtensionSignIn.start`: where it got to comes as `form_sign_in`.
pub(crate) fn start_form_sign_in(shared: &Arc<Shared>, client: &Client, req: Value) {
    use next_board::agents_writes::{self as aw, FormSignIn};
    shared.state.lock().unwrap().approvals.form_sign_in = None;
    send(shared, client, Job {
        method: "CreateSignIn",
        req,
        late: None,
        back: Box::new(|st, e| {
            st.approvals.form_sign_in = Some(Err(format!("{}: {}", aw::SIGN_IN_REFUSED, words(e))));
            None
        }),
        took: Box::new(|st, v| st.approvals.form_sign_in = Some(Ok(FormSignIn::of(&v["signIn"])))),
    });
}

/// That sign-in read again (GetSignIn) or answered (AnswerSignIn: its code, or Save): core's answer takes its place; a
/// refusal is said on it and it goes on, as Swift's `problem`.
pub(crate) fn form_sign_in_call(shared: &Arc<Shared>, client: &Client, method: &'static str, req: Value) {
    use next_board::agents_writes::FormSignIn;
    send(shared, client, Job {
        method,
        req,
        late: None,
        back: Box::new(|st, e| {
            if let Some(Ok(s)) = st.approvals.form_sign_in.as_mut() {
                s.problem = Some(words(e));
            }
            None
        }),
        took: Box::new(|st, v| st.approvals.form_sign_in = Some(Ok(FormSignIn::of(&v["signIn"])))),
    });
}

/// MB-1052: a sign-in's go link opened in your browser (OpenSignIn, by its hash): core's link with a one-time key comes
/// as `opening`; its 404 (not your own waiting sign-in) says so in its own words.
pub(crate) fn open_sign_in(shared: &Arc<Shared>, client: &Client, hash: &str) {
    use next_board::agents_writes::Opening;
    shared.state.lock().unwrap().approvals.opening = Some((hash.to_string(), Opening::Asking));
    let (h1, h2) = (hash.to_string(), hash.to_string());
    send(shared, client, Job {
        method: "OpenSignIn",
        req: json!({"hash": hash}),
        late: None,
        back: Box::new(move |st, e| {
            st.approvals.opening = Some((h1, if crate::writes::not_found(e) { Opening::NotYours } else { Opening::Failed(words(e)) }));
            None
        }),
        took: Box::new(move |st, v| {
            let got = v["url"].as_str().filter(|u| !u.is_empty()).map_or_else(|| Opening::Failed("core gave no link".into()), |u| Opening::Open(u.into()));
            st.approvals.opening = Some((h2, got));
        }),
    });
}

/// Your picture taken off (DeleteAvatar). Then you're read again.
pub(crate) fn remove_avatar(shared: &Arc<Shared>, client: &Client) {
    let (s2, c2) = (shared.clone(), client.clone());
    send(shared, client, Job {
        method: "DeleteAvatar",
        req: json!({}),
        late: None,
        back: Box::new(|_, e| Some(format!("{}: {}", next_board::account::AVATAR_REFUSED, words(e)))),
        took: Box::new(move |_, _| reload_profile(&s2, &c2)),
    });
}

/// Pair a Device's code (CreatePairing): it comes as `pairing`, a refusal there and as a line.
pub(crate) fn make_pairing(shared: &Arc<Shared>, client: &Client) {
    shared.state.lock().unwrap().approvals.pairing = None;
    send_work(shared, client, Work::Run {
        run: Box::new(|_, c| call(c, "CreatePairing", json!({"pairing": {}}))),
        back: Box::new(|st, e| {
            st.approvals.pairing = Some(Err(words(e)));
            Some(format!("{}: {}", next_board::account::PAIR_REFUSED, words(e)))
        }),
        took: Box::new(|st, v| {
            st.approvals.pairing = match serde_json::from_value::<pb::Pairing>(v["pairing"].clone()) {
                Ok(p) if !p.link.is_empty() => Some(Ok(next_board::account::Pairing::of(&p, now()))),
                _ => Some(Err("Core made no code.".into())),
            };
        }),
    });
}

/// Sign Out on another app (DeleteApp): off the list once core says so; a refusal as a line.
pub(crate) fn sign_out_app(shared: &Arc<Shared>, client: &Client, id: &str) -> Result<(), String> {
    {
        let st = shared.state.lock().unwrap();
        let a = st.approvals.apps.as_ref().and_then(|l| l.iter().find(|a| a.id == id)).ok_or("That app isn't signed in any more.")?;
        if a.current {
            return Err("That's this app: use Sign Out of This Mac.".into());
        }
    }
    let gone = id.to_string();
    send(shared, client, Job {
        method: "DeleteApp",
        req: json!({"app": {"id": id}}),
        late: None,
        back: Box::new(|_, e| Some(format!("{}: {}", next_board::account::SIGN_OUT_APP_REFUSED, words(e)))),
        took: Box::new(move |st, _| {
            if let Some(list) = st.approvals.apps.as_mut() {
                list.retain(|a| a.id != gone);
            }
        }),
    });
    Ok(())
}

/// Sign Out of this Mac (SignOutSection): Next's kept token forgotten (`forget`), and the client handed none, so the
/// board asks to sign in again (`signed_out`). The device key stays, as Swift's unpair leaves it.
pub(crate) fn sign_out_here(shared: &Shared, client: &Client, address: &str) -> Result<(), String> {
    let forget = shared.state.lock().unwrap().approvals.forget_token.clone();
    match forget {
        Some(f) => f()?,
        None => {
            let host = crate::sign_in::address(address)?;
            next_device::set_keychain_item(crate::board::TOKEN_SERVICE, &host, b"").map_err(|e| format!("Next couldn't forget its sign-in: {e}"))?;
        }
    }
    client.set_token("");
    // MB-1125: what this Mac kept of the board goes with the sign-in
    crate::disk::forget(shared);
    {
        let mut st = shared.state.lock().unwrap();
        st.approvals.signed_out_here = true;
        st.approvals.sign_outs += 1;
    }
    shared.changed();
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

    use super::now;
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
            "command": "pm post ch_9 hi", "summary": "Posts as you", "routes": [{"method": "POST", "path": "/v1/workspaces/*/posts"}],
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
                    {"id": "dev_13", "label": "James's iPad", "state": "STATE_WAITING", "fingerprint": "C0FF-EE12-3456-7890", "key": "BAAA", "app": {"id": "app_7"}},
                    {"id": "dev_12", "label": "James's iPhone", "state": "STATE_JOINED", "fingerprint": "9F8E-7D6C-5B4A-3928", "approvedBy": "1A2B-3C4D-5E6F-7A8B"},
                    {"id": "dev_15", "label": "James's old Mac", "state": "STATE_JOINED", "fingerprint": "AAAA-BBBB-CCCC-DDDD", "approvedBy": "9F8E-7D6C-5B4A-3928"}]})),
                ("GET", "/v1/me/apps") => (200, json!({"apps": [{"id": "app_1", "name": "Mac mini (Pointman Next)", "current": true},
                    {"id": "app_7", "name": "James's iPad", "current": false}]})),
                ("POST", "/v1/me/pairings") => {
                    if s != 200 {
                        return (s, json!({"error": {"code": "forbidden", "message": "not an owner"}}));
                    }
                    (200, json!({"pairing": {"code": "ABC123", "link": "pointman://pair?url=https%3A%2F%2Fpointman.ai&code=ABC123",
                        "expiresAt": next_board::approvals::written((next_board::unix_now() + 600, 0))}}))
                }
                ("POST", r) if r.ends_with(":install") || r.ends_with(":uninstall") => {
                    (s, if s == 200 { json!({"extension": {"id": "linear"}}) } else { json!({"error": {"code": "forbidden_role", "message": "an owner's"}}) })
                }
                ("POST", "/v1/workspaces/ws_1/signIns") => (200, json!({"signIn": {"id": "sgn_1", "state": "STATE_WAITING", "url": "https://linear.app/oauth?x=1"}})),
                ("POST", r) if r.ends_with(":leave") => (s, if s == 200 { json!({"device": {"id": "dev_12"}}) } else { json!({"error": {"code": "conflict", "message": "no"}}) }),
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
        assert_eq!(asked.lock().unwrap().clone(), vec!["let mac-m4 run pm post ch_9 hi as you".to_string()]);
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

    /// Step 2: Pair a Device's code comes from CreatePairing with its link and ten minutes; a refusal says core's words.
    #[test]
    fn pair_a_device_makes_a_code() {
        let (mut b, seen, status, _, _, _) = board(Ok(()));
        b.make_pairing().unwrap();
        until("the code", || b.pairing().is_some());
        let p = b.pairing().unwrap().unwrap();
        assert_eq!(p.code, "ABC123");
        assert!(p.link.starts_with("pointman://pair?") && p.left(now()).is_some_and(|l| l > 590 && l <= 600));
        assert!(seen.lock().unwrap().iter().any(|(m, path, _)| m == "POST" && path == "/v1/me/pairings"));
        // (422: a 401 or 403 would read as core refusing the token itself)
        status.store(422, Ordering::SeqCst);
        b.make_pairing().unwrap();
        until("the refusal", || matches!(b.pairing(), Some(Err(_))));
        assert_eq!(b.pairing(), Some(Err("not an owner".into())));
        assert_eq!(b.take_refused(), vec![format!("{}: not an owner", next_board::account::PAIR_REFUSED)]);
    }

    /// Remove on a device that's in asks the owner, then signs device.leave (no machine) and sends LeaveDevice; the
    /// devices it let in come off with it. Cancelled, nothing's signed or sent.
    #[test]
    fn remove_signs_a_leave_for_a_device_thats_in() {
        let (mut b, seen, _, asked, public, fp) = board(Ok(()));
        b.reload_devices();
        until("the devices", || b.devices_loaded() && b.devices().len() == 4);
        b.remove_device("dev_12").unwrap();
        until("LeaveDevice", || !writes(&seen).is_empty());
        let (m, path, req) = writes(&seen)[0].clone();
        assert_eq!((m.as_str(), path.as_str()), ("POST", "/v1/me/devices/dev_12:leave"));
        let p = signed_payload(&req, &public, &fp);
        assert_eq!(p, json!({"op": "device.leave", "device": "9F8E-7D6C-5B4A-3928", "ws": "ws_1", "ts": p["ts"], "nonce": p["nonce"]}));
        assert_eq!(asked.lock().unwrap().clone(), vec!["remove James's iPhone".to_string()]);
        until("off the list, with the Mac it let in", || b.devices().iter().all(|d| d.id != "dev_12" && d.id != "dev_15"));
        // cancelled: nothing
        let (mut b, seen, _, _, _, _) = board(Err(next_device::owner::CANCELLED.into()));
        b.reload_devices();
        until("the devices", || b.devices_loaded());
        b.remove_device("dev_12").unwrap();
        until("the line", || !b.shared.state.lock().unwrap().refused.is_empty());
        assert_eq!(b.take_refused(), vec![format!("{}: Cancelled.", next_board::account::REMOVE_REFUSED)]);
        std::thread::sleep(Duration::from_millis(200));
        assert!(writes(&seen).is_empty());
    }

    /// Sign Out on another app sends DeleteApp and takes it off the list; this app's isn't Sign Out's; a refusal says
    /// core's words and leaves it.
    #[test]
    fn sign_out_on_another_app() {
        let (mut b, seen, status, _, _, _) = board(Ok(()));
        b.reload_devices();
        until("the apps", || b.apps().len() == 2);
        assert!(b.sign_out_app("app_1").is_err(), "this app: Sign Out of This Mac");
        status.store(409, Ordering::SeqCst);
        b.sign_out_app("app_7").unwrap();
        until("the line", || !b.shared.state.lock().unwrap().refused.is_empty());
        assert!(b.take_refused()[0].starts_with(next_board::account::SIGN_OUT_APP_REFUSED));
        assert_eq!(b.apps().len(), 2, "still there");
        status.store(200, Ordering::SeqCst);
        b.sign_out_app("app_7").unwrap();
        until("off the list", || b.apps().iter().all(|a| a.id != "app_7"));
        assert!(writes(&seen).iter().any(|(m, path, _)| m == "DELETE" && path == "/v1/me/apps/app_7"));
    }

    /// Sign Out of this Mac forgets the kept token (a stand-in here, never the Keychain) and the board is signed out.
    #[test]
    fn sign_out_of_this_mac_forgets_the_token() {
        let (b, _, _, _, _, _) = board(Ok(()));
        let forgot = Arc::new(Mutex::new(0));
        let f2 = forgot.clone();
        let mut b = b.with_token_forgetter(move || {
            *f2.lock().unwrap() += 1;
            Ok(())
        });
        assert!(!b.signed_out());
        assert_eq!(b.sign_outs(), 0);
        b.sign_out_here().unwrap();
        assert_eq!(b.sign_outs(), 1, "chosen: the window's forms go");
        assert_eq!(*forgot.lock().unwrap(), 1, "the token forgotten");
        assert!(b.signed_out(), "the app asks to sign in again");
    }

    /// Step 4: an extension added to one machine (InstallExtension with its node), taken off every one
    /// (UninstallExtension, no nodes), a refusal in core's words; a sign-in's link as CreateSignIn gives it.
    #[test]
    fn extensions_change_machines_and_sign_in() {
        use next_board::agents_writes::{Change, SignIn};
        let (mut b, seen, status, _, _, _) = board(Ok(()));
        b.change_extension("linear", Change::Add(Some(vec!["nixos".into()]))).unwrap();
        b.change_extension("linear", Change::Remove(None)).unwrap();
        until("both", || writes(&seen).len() == 2);
        let w = writes(&seen);
        assert_eq!((w[0].1.as_str(), w[0].2["nodes"].clone()), ("/v1/workspaces/ws_1/extensions/linear:install", json!([{"name": "nixos"}])));
        assert_eq!(w[1].1, "/v1/workspaces/ws_1/extensions/linear:uninstall");
        assert!(w[1].2.get("nodes").is_none(), "every node");
        status.store(422, Ordering::SeqCst);
        b.change_extension("linear", Change::Add(None)).unwrap();
        until("the line", || !b.shared.state.lock().unwrap().refused.is_empty());
        assert_eq!(b.take_refused(), vec![format!("{}: an owner's", next_board::agents_writes::ADD_REFUSED)]);
        assert_eq!(b.extension_change("linear").unwrap().refused.as_deref(), Some("an owner's"), "kept for its page");
        status.store(200, Ordering::SeqCst);
        // VEL-189: an update is an install of the newest, whatever the machine kept to
        b.change_extension("linear", Change::Update(vec!["nixos".into()])).unwrap();
        assert!(!b.extension_change("linear").unwrap().taken, "on its way");
        until("taken", || b.extension_change("linear").unwrap().taken);
        let update = writes(&seen).pop().unwrap();
        assert_eq!(update.1, "/v1/workspaces/ws_1/extensions/linear:install");
        assert_eq!((update.2["nodes"].clone(), update.2["want"].as_str()), (json!([{"name": "nixos"}]), Some("")));
        b.start_sign_in("linear").unwrap();
        until("the sign-in", || b.sign_in().is_some());
        assert_eq!(b.sign_in(), Some(("linear".to_string(), Ok(SignIn::Link("https://linear.app/oauth?x=1".into())))));
    }

    /// Held to the scratch thread or read-only, none of these goes: refused before anything is asked.
    #[test]
    fn a_held_board_approves_and_lets_in_nothing() {
        let (b, seen, _, asked, _, _) = board(Ok(()));
        let mut b = b.with_writes(Writes::Thread("ch_9".into()));
        assert!(b.approve_approval("apr_1").unwrap_err().contains("Next writes only in ch_9"));
        assert!(b.deny_approval("apr_1").is_err());
        assert!(b.let_in_device("dev_13").is_err());
        assert!(b.not_my_device("dev_13").is_err());
        std::thread::sleep(Duration::from_millis(200));
        assert!(writes(&seen).is_empty() && asked.lock().unwrap().is_empty());
    }
}
