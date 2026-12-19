//! A screen pane's Mac controlled from here (EXT-60; Swift's `AppModel.setControl`, `PaneSession.control` and
//! `sendRemote`; next-board's pane_control.rs). On: this Mac's device signs `pane.control` for an hour and sends it
//! (`ControlPane {pane, signed}`), on a thread of its own, as a video pane's open is; the node's `paneCtl controlled`
//! says what it holds after. Off: given back here at once, then `ControlPane {pane}` with no grant. While a grant holds,
//! each input goes up as the pane's next `pane` frame, and nothing waits for an answer.

use std::sync::Arc;

use next_board::{PaneControl, RemoteEvent, pb, unix_now};
use pointman_client::Client;
use serde_json::{Value, json};

use crate::{Shared, call, writes};

/// The device's key: without one, a grant can't be signed
const NO_KEY: &str = "This device has no key of its own to sign with, so it can't control a Mac.";
const NOT_SCREEN: &str = "That pane's Mac can't be controlled from here.";

/// The signed grant's payload (Swift's `TerminalSigning.paneControlPayload`): `op`, `extension`, `pane` and `until`
/// (unix seconds), with `ws`, `machine`, `ts` and `nonce` as every signed request has them.
pub(crate) fn payload(ext: &str, pane: &str, machine: &str, ws: &str, until: i64, ts: i64, nonce: &str) -> String {
    let fields = [
        ("op", Value::from("pane.control")),
        ("extension", ext.into()),
        ("pane", pane.into()),
        ("until", until.into()),
    ];
    next_device::payload(ws, Some(machine), &fields, ts, nonce)
}

/// What each controlled pane's input came to since its switch went on (EXT-219): how many went up to core, and the
/// last reason one didn't, so next.log says where a click went. Nothing else on this path is logged.
static TALLY: std::sync::Mutex<Option<std::collections::HashMap<String, (u64, Option<String>)>>> = std::sync::Mutex::new(None);

fn tally(pane: &str, f: impl FnOnce(&mut (u64, Option<String>))) {
    let mut t = TALLY.lock().unwrap_or_else(|p| p.into_inner());
    f(t.get_or_insert_with(Default::default).entry(pane.to_string()).or_default());
}

/// The tally's line, and the tally gone (the switch went off).
fn tally_taken(pane: &str) -> String {
    let mut t = TALLY.lock().unwrap_or_else(|p| p.into_inner());
    let (sent, why) = t.get_or_insert_with(Default::default).remove(pane).unwrap_or_default();
    match why {
        Some(why) => format!("{sent} inputs sent, and some not: {why}"),
        None => format!("{sent} inputs sent"),
    }
}

/// The pane's control as it is now (off for one never asked).
pub(crate) fn control(shared: &Shared, pane: &str) -> PaneControl {
    shared.state.lock().unwrap().controls.get(pane).cloned().unwrap_or_default()
}

/// A listed pane's extension and machine (its name, else its id), and whether it's open; None: not listed.
fn about(shared: &Shared, pane: &str) -> Option<(String, String, bool)> {
    let st = shared.state.lock().unwrap();
    let p = st.panes.iter().find(|p| p.id.as_deref() == Some(pane))?;
    let ext = p.extension.as_option().map(|e| e.id.clone()).unwrap_or_default();
    let machine = p
        .machine
        .as_option()
        .map(|m| if m.name.is_empty() { m.id.clone() } else { m.name.clone() })
        .unwrap_or_default();
    Some((ext, machine, p.state == pb::pane::State::STATE_OPEN))
}

/// The Control switch, as Swift's `setControl`.
pub(crate) fn set(shared: &Arc<Shared>, client: &Client, pane: &str, on: bool) -> Result<(), String> {
    let Some((ext, machine, open)) = about(shared, pane) else {
        return Err(format!("There's no pane {pane} open here."));
    };
    if !on {
        eprintln!("pointman-next: pane {pane}: control given back: {}", tally_taken(pane));
        let was = control(shared, pane);
        shared.state.lock().unwrap().controls.remove(pane);
        shared.changed();
        if !was.on(unix_now()) && !was.asking(unix_now()) {
            return Ok(());
        }
        // Swift only logs a stop core turns down: the node ends the grant at its time anyway
        writes::send(
            shared,
            client,
            writes::Job {
                method: "ControlPane",
                req: json!({"pane": {"id": pane}}),
                late: None,
                back: Box::new(|_, _| None),
                took: Box::new(|_, _| {}),
            },
        );
        return Ok(());
    }
    // a video pane listed open that can be controlled (only those come here with on: the view's switch)
    let flagged = crate::video::feed(shared, pane).is_some_and(|f| next_board::VideoFeed::controllable(&*f));
    if !open || !next_board::pane_control::controllable(&ext, true, flagged) || machine.is_empty() {
        return Err(NOT_SCREEN.into());
    }
    shared.state.lock().unwrap().controls.entry(pane.to_string()).or_default().asked(unix_now());
    shared.changed();
    let (s, c, pane) = (shared.clone(), client.clone(), pane.to_string());
    let p = pane.clone();
    let spawned = std::thread::Builder::new().name("live-pane-control".into()).spawn(move || {
        let asked = (|| -> Result<(), String> {
            let device = s.key.lock().unwrap().clone().ok_or(NO_KEY)?;
            let me: Value = call(&c, "GetMe", json!({}))?;
            let ws = me["me"]["workspaces"][0]["id"]
                .as_str()
                .filter(|w| !w.is_empty())
                .ok_or("Couldn't find the workspace.")?;
            let now = next_device::now();
            let payload =
                payload(&ext, &p, &machine, ws, now + next_board::pane_control::HOUR, now, &next_device::nonce());
            let signed = device.sign(&payload).map_err(|e| e.to_string())?;
            let _: Value = call(&c, "ControlPane", json!({"pane": {"id": p}, "signed": signed.json()}))?;
            Ok(())
        })();
        if let Err(why) = asked {
            // turned off meanwhile: nothing to say
            if let Some(ctl) = s.state.lock().unwrap().controls.get_mut(&p) {
                ctl.refused(&writes::words(&why));
            }
            s.changed();
        }
    });
    if spawned.is_err() {
        shared.state.lock().unwrap().controls.remove(&pane);
        return Err("Couldn't ask for control.".into());
    }
    Ok(())
}

/// `paneCtl` for a pane: `controlled` is what its node holds now; `closed` ends it here.
pub(crate) fn ctl(shared: &Shared, pane: &str, f: &Value) {
    let mut st = shared.state.lock().unwrap();
    if let Some(c) = f.get("controlled") {
        let (until, person, device, reason) = next_board::pane_control::controlled_of(c);
        // the node's word, as read here: a grant that holds turns the picture's surface on (EXT-219)
        eprintln!("pointman-next: pane {pane}: its node says controlled until {until:?} by {person:?} ({})", reason.as_deref().unwrap_or("-"));
        let ctl = st.controls.entry(pane.to_string()).or_default();
        ctl.controlled(until, person, device, reason, unix_now());
    } else if f.get("closed").is_some() {
        if let Some(ctl) = st.controls.get_mut(pane) {
            ctl.stop();
        }
    }
}

/// One input to the controlled Mac, as the pane's next input: only while its grant holds and the stream is there.
pub(crate) fn send(shared: &Arc<Shared>, pane: &str, event: RemoteEvent) -> Result<(), String> {
    let sent = if control(shared, pane).on(unix_now()) {
        crate::panes::send_unanswered(shared, pane, event.typed())
    } else {
        Err("control is off".into())
    };
    tally(pane, |(n, last)| match &sent {
        Ok(()) => *n += 1,
        Err(why) => {
            // each new reason once, not each input
            if last.as_deref() != Some(why.as_str()) {
                eprintln!("pointman-next: pane {pane}: an input not sent: {why}");
                *last = Some(why.clone());
            }
        }
    });
    sent
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The grant is signed as Swift signs it: its fields sorted, `until` an hour on, the machine by its name.
    #[test]
    fn a_grant_is_signed_as_swift_signs_it() {
        let p = payload(
            "screen",
            "pane_8",
            "mac-m4",
            "ws_1",
            1_791_803_600,
            1_791_800_000,
            "000102030405060708090a0b0c0d0e0f",
        );
        assert_eq!(
            p,
            r#"{"extension":"screen","machine":"mac-m4","nonce":"000102030405060708090a0b0c0d0e0f","op":"pane.control","pane":"pane_8","ts":1791800000,"until":1791803600,"ws":"ws_1"}"#
        );
    }
}
