//! VEL-105 step 3 (dd-security): Settings › Privacy & Security's writes, as the Swift app has them
//! (ios/MessageBoard/Support/Machines.swift's MachinesSection; Vault.swift's VaultSection and VaultItemSheet).
//!
//! - **Machine keys:** Approve… a waiting key or a new one, by the fingerprint the person compared with what the
//!   machine shows (`ApproveMachine {machine, fingerprint}`), or Turn Down (`RejectMachine {machine}`). After an approve,
//!   this Mac trusts the key to seal terminals to only if the key core answers with has the fingerprint compared, worked
//!   out here from the key and never core's text (Swift's MachineTrust, shipwright [4204]). Otherwise it says so in words
//!   ([`not_trusted`], [`no_key`]).
//! - **A vault item's own page:** `GetSecret` with its log, 200 long: what it holds, who can use it, the machines that
//!   can open it, its log. Remove takes one member's access away (`UpdateSecret {accessRemove}`); Revoke… takes the item
//!   away for everyone (`RevokeSecret`), and says which files it was saved to.
//!
//! The screen asks before each write (Swift's confirmation dialogs: [`approve_ask`], [`revoke_ask`], [`remove_ask`]).
//! Each is sent once, and nothing changes here until core says yes: a refusal leaves the row as it was, with core's
//! words ([`Said::line`]). Storing is the reply box's `/secrets add` (vault.rs): Swift's Security page has no Store.
//! Never a value: core has none, and nothing here reveals one.
//!
//! Plain data and words, no GPUI: next-settings draws them, next-live sends them (its security.rs), and the fixture
//! board keeps its own in [`FixtureSecurity`].

use serde_json::{Value, json};

use crate::{FixtureBoard, Machine, from, pb};

/// One of the page's writes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Write {
    /// a machine's key, by its id (its name where core gave none), and the fingerprint the person compared
    Approve { machine: String, fingerprint: String },
    TurnDown { machine: String },
    /// one member's access to an item, by their handle
    RemoveAccess { name: String, handle: String },
    /// the whole item, for everyone
    Revoke { name: String },
}

impl Write {
    /// The machine or the item it's about.
    pub fn about(&self) -> &str {
        match self {
            Write::Approve { machine, .. } | Write::TurnDown { machine } => machine,
            Write::RemoveAccess { name, .. } | Write::Revoke { name } => name,
        }
    }

    /// As core is asked, for the fixture's list of what it sent (`acts`): never a value, which none of these has.
    pub fn act(&self) -> String {
        match self {
            Write::Approve { machine, fingerprint } => format!("ApproveMachine {machine} {fingerprint}"),
            Write::TurnDown { machine } => format!("RejectMachine {machine}"),
            Write::RemoveAccess { name, handle } => format!("UpdateSecret {name} accessRemove {handle}"),
            Write::Revoke { name } => format!("RevokeSecret {name}"),
        }
    }

    /// What a refusal says first, then core's words.
    fn couldnt(&self, shown: &str) -> String {
        match self {
            Write::Approve { .. } => format!("Couldn't approve {shown}"),
            Write::TurnDown { .. } => format!("Couldn't turn down {shown}"),
            Write::RemoveAccess { name, handle } => format!("Couldn't take {name} away from @{handle}"),
            Write::Revoke { name } => format!("Couldn't revoke {name}"),
        }
    }
}

/// What a write came to, once core said yes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Done {
    /// approved; None: this Mac trusts the key now, else why it doesn't
    Approved { not_trusted: Option<String> },
    TurnedDown,
    Removed,
    /// where its versions were saved as files ("~/rota/.env on jamess-macbook-air (v1)"), newest first
    Revoked { saved: Vec<String> },
}

/// A write's answer: what it came to, or core's words for why not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Said {
    pub write: Write,
    /// the machine's name or the item's, as the page shows it
    pub shown: String,
    pub result: Result<Done, String>,
}

impl Said {
    /// The line the page shows under its section (Swift's `problem`), or None when it went as asked and needs no
    /// words. A revoke's own words are its notice's ([`revoked_title`], [`revoked_words`]).
    pub fn line(&self) -> Option<String> {
        match &self.result {
            Err(why) => Some(format!("{}: {why}", self.write.couldnt(&self.shown))),
            Ok(Done::Approved { not_trusted }) => not_trusted.clone(),
            Ok(_) => None,
        }
    }
}

// ---- machine keys (Machines.swift)

/// The name a machine key's row shows: its name, else its id.
pub fn machine_shown(m: &Machine) -> String {
    if m.name.is_empty() { m.id.clone() } else { m.name.clone() }
}

/// What the write names a machine by: its id (TYPES-20: kept by id, shown by name), else its name.
pub fn machine_ref(m: &Machine) -> String {
    if m.id.is_empty() { m.name.clone() } else { m.id.clone() }
}

/// Approve and Turn Down wait on it: any key not approved (Swift's `m.status != "approved"`), a turned-down one too.
pub fn waits(m: &Machine) -> bool {
    m.state != pb::machine::State::STATE_APPROVED
}

/// Approve…'s question (Swift's confirmationDialog), its yes, and its words.
pub fn approve_ask(machine: &str) -> String {
    format!("Approve {machine}?")
}
pub fn approve_yes(fingerprint: &str) -> String {
    format!("It shows {fingerprint}: Approve")
}
pub fn approve_why(machine: &str, fingerprint: &str) -> String {
    format!("Only if {machine} shows {fingerprint}. Then secrets for its agents are sealed to its key.")
}
pub const APPROVE_NO: &str = "Cancel";
pub const TURN_DOWN: &str = "Turn Down";

/// Approved, but the key core holds isn't the one the person compared (Swift's words, "this device" as this Mac).
pub fn not_trusted(machine: &str, held: &str, compared: &str) -> String {
    format!("Approved, but the key the board holds for {machine} is {held}, not {compared}: this Mac won't seal terminals to it.")
}

/// Approved, but core's answer had no key this Mac can read, so there's nothing to check the fingerprint against.
pub fn no_key(machine: &str) -> String {
    format!("Approved, but the board sent no key for {machine} that this Mac can check: it won't seal terminals to it.")
}

/// The Machine keys footer, Swift's words with Next's own command.
pub const MACHINES_FOOTER: &str = "Machines whose agents can hold secrets. Approve one only if its fingerprint matches what it shows: its agent's log, or `pointman machine fingerprint` on it.";

// ---- the vault (Vault.swift)

/// The Vault footer (VaultSection's).
pub const VAULT_FOOTER: &str = "Secrets agents keep by name. They use them without seeing them, on machines you've approved. Every use is logged here; values never are.";

/// Revoke…'s button, its question, its words and its yes (VaultItemSheet's).
pub fn revoke_button(name: &str) -> String {
    format!("Revoke {name}…")
}
pub fn revoke_ask(name: &str) -> String {
    format!("Revoke {name}?")
}
pub const REVOKE_WHY: &str = "No agent will be able to use it again.";
pub const REVOKE_YES: &str = "Revoke for Everyone";
pub const REVOKE_FOOTER: &str = "Deletes every seal, so no agent can use it again. Files it was already saved to stay where they are; revoking lists them.";

/// What revoking says once it's done (VaultItemSheet's alert).
pub fn revoked_title(name: &str) -> String {
    format!("Revoked {name}")
}
pub fn revoked_words(saved: &[String]) -> String {
    if saved.is_empty() { "It was never saved to a file.".into() } else { format!("It's still in these files:\n{}", saved.join("\n")) }
}

/// Remove's question and its yes.
pub fn remove_ask(name: &str, handle: &str) -> String {
    format!("Take {name} away from @{handle}?")
}
pub fn remove_yes(handle: &str) -> String {
    format!("Remove @{handle}")
}

/// Who can use it, by handle (core lists whoever stored it first).
pub fn access(s: &pb::Secret) -> Vec<String> {
    s.access.iter().map(|m| m.name.clone()).filter(|h| !h.is_empty()).collect()
}

/// Whoever stored it first, by handle.
pub fn stored_by(s: &pb::Secret) -> Option<String> {
    s.created_by.as_option().map(|m| m.name.clone()).filter(|h| !h.is_empty())
}

/// Remove is offered for everyone on its list but whoever stored it (VaultItemSheet: `handle != item.createdBy`).
pub fn removable(s: &pb::Secret, handle: &str) -> bool {
    stored_by(s).as_deref() != Some(handle)
}

/// Revoked items aren't on the list; one read before it went shows no Revoke… (Swift: `item.revokedAt == nil`).
pub fn revoked(s: &pb::Secret) -> bool {
    s.log.iter().any(|u| u.action == pb::secret::r#use::Action::ACTION_REVOKED)
}

/// What it holds, in words (VaultText.what): an .env's variable names, "A file", or "–". Never what's in it.
pub fn what(s: &pb::Secret) -> String {
    use pb::secret::Kind::*;
    match s.kind.as_known() {
        Some(KIND_ENV) if !s.keys.is_empty() => s.keys.join(", "),
        Some(KIND_FILE) => "A file".into(),
        _ => "–".into(),
    }
}

/// The machines that can open its current version, by name.
pub fn sealed_for(s: &pb::Secret) -> Vec<String> {
    s.machines.iter().map(|m| if m.name.is_empty() { m.id.clone() } else { m.name.clone() }).filter(|n| !n.is_empty()).collect()
}

/// One use as words (VaultText.action): "@velocity ran a command with v3 on mac-m4".
pub fn action(u: &pb::secret::Use) -> String {
    use pb::secret::r#use::Action::*;
    let by = u.by.as_option().map(|m| m.name.clone()).filter(|h| !h.is_empty()).map_or_else(|| "Someone".to_string(), |h| format!("@{h}"));
    let on = u.machine.as_option().map(|m| if m.name.is_empty() { m.id.clone() } else { m.name.clone() }).filter(|m| !m.is_empty()).map(|m| format!(" on {m}")).unwrap_or_default();
    let v = u.version.map(|v| format!(" v{v}")).unwrap_or_default();
    match u.action.as_known() {
        Some(ACTION_STORED) => format!("{by} stored{v}{on}"),
        Some(ACTION_SAVED) => format!("{by} saved{v}{on}"),
        Some(ACTION_RUN) => format!("{by} ran a command with{v}{on}"),
        Some(ACTION_RESEALED) => format!("Sealed{v}{on}"),
        Some(ACTION_GRANTED) => format!("{by} gave access"),
        Some(ACTION_UNGRANTED) => "Access taken away".into(),
        Some(ACTION_REVOKED) => "Revoked".into(),
        Some(ACTION_REVEALED) => format!("{by} revealed{v}{on}"),
        _ => format!("{by} used{v}{on}"),
    }
}

/// When a use was, unix seconds.
pub fn at(u: &pb::secret::Use) -> Option<i64> {
    u.at.as_option().map(|t| t.seconds)
}

/// A row's line under its name (VaultText.summary): who can use it, then its latest use and when it was, `when`
/// writing the time ("@velocity, @loupe · @velocity ran a command with v3 on mac-m4 · 2026-11-07 15:55"). Core lists
/// the latest use first. Empty for nobody and no use.
pub fn summary(s: &pb::Secret, when: impl Fn(i64) -> String) -> String {
    let who = access(s).iter().map(|h| format!("@{h}")).collect::<Vec<_>>().join(", ");
    let last = s.log.first().map(|u| match at(u) {
        Some(t) => format!("{} · {}", action(u), when(t)),
        None => action(u),
    });
    [Some(who).filter(|w| !w.is_empty()), last].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

// ---- the fixture board's

/// The fixture board's: machine keys as its writes left them, how its core answers an approve, and what each write
/// came to.
#[derive(Debug, Default)]
pub struct FixtureSecurity {
    /// the machine keys once a write changed one (None: the fixture's own, settings_fixture::machine_keys)
    pub keys: Option<Vec<Machine>>,
    /// set: the fingerprint of the key core answers an approve with, in place of the one compared (a core that holds
    /// another key)
    pub approve_holds: Option<String>,
    /// set: core answers an approve with no key at all
    pub approve_no_key: bool,
    said: Vec<Said>,
}

impl FixtureBoard {
    pub(crate) fn fixture_machine_keys(&self) -> Vec<Machine> {
        self.security.keys.clone().unwrap_or_else(crate::settings_fixture::machine_keys)
    }

    /// The item as GetSecret has it: the fixture's vault holds every field already (its log included).
    pub(crate) fn fixture_vault_item(&self, name: &str) -> Option<Result<pb::Secret, String>> {
        Some(self.vault.iter().find(|s| s.name == name).cloned().ok_or_else(|| format!("there's no {name} in the vault")))
    }

    /// One write, asked of core (`acts`) and answered at once: core's words when writes are turned down
    /// (`writes.refuse`), and nothing here changed then.
    pub(crate) fn fixture_security(&mut self, write: Write) -> Result<(), String> {
        let shown = match &write {
            Write::Approve { machine, .. } | Write::TurnDown { machine } => {
                let keys = self.fixture_machine_keys();
                let Some(m) = keys.iter().find(|m| m.id == *machine || m.name == *machine) else {
                    return Err(format!("There's no machine {machine} here."));
                };
                machine_shown(m)
            }
            Write::RemoveAccess { name, .. } | Write::Revoke { name } => {
                if !self.vault.iter().any(|s| s.name == *name) {
                    return Err(format!("There's no {name} in the vault."));
                }
                name.clone()
            }
        };
        self.writes.acts.push(write.act());
        let result = match self.writes.refuse.clone() {
            Some(why) => Err(why),
            None => Ok(self.fixture_done(&write)),
        };
        self.security.said.push(Said { write, shown, result });
        self.changes += 1;
        Ok(())
    }

    /// What core's yes did, on the fixture's own copies.
    fn fixture_done(&mut self, write: &Write) -> Done {
        let now = crate::iso(crate::unix_now());
        match write {
            Write::Approve { machine, fingerprint } => {
                let mut keys = self.fixture_machine_keys();
                let mut shown = machine.clone();
                for m in keys.iter_mut().filter(|m| m.id == *machine || m.name == *machine) {
                    shown = machine_shown(m);
                    let mut v = serde_json::to_value(&*m).unwrap_or(Value::Null);
                    v["state"] = json!("STATE_APPROVED");
                    v["fingerprint"] = json!(self.security.approve_holds.clone().unwrap_or_else(|| fingerprint.clone()));
                    v["approvedBy"] = json!({"id": "mem_1", "name": "james"});
                    v["approvedAt"] = json!(now);
                    if let Some(o) = v.as_object_mut() {
                        o.remove("approvedFingerprint");
                    }
                    *m = from(v);
                }
                self.security.keys = Some(keys);
                let not_trusted = if self.security.approve_no_key {
                    Some(no_key(&shown))
                } else {
                    self.security.approve_holds.as_ref().filter(|held| !same_fp(held, fingerprint)).map(|held| not_trusted(&shown, held, fingerprint))
                };
                Done::Approved { not_trusted }
            }
            Write::TurnDown { machine } => {
                let mut keys = self.fixture_machine_keys();
                for m in keys.iter_mut().filter(|m| m.id == *machine || m.name == *machine) {
                    m.state = pb::machine::State::STATE_REJECTED.into();
                }
                self.security.keys = Some(keys);
                Done::TurnedDown
            }
            Write::RemoveAccess { name, handle } => {
                if let Some(s) = self.vault.iter_mut().find(|s| s.name == *name) {
                    s.access.retain(|m| m.name != *handle);
                    let gone: pb::secret::Use = from(json!({"action": "ACTION_UNGRANTED", "by": {"id": "mem_1", "name": "james"}, "at": now}));
                    s.log.insert(0, gone);
                }
                Done::Removed
            }
            Write::Revoke { name } => {
                let mut saved = vec![];
                if let Some(at) = self.vault.iter().position(|s| s.name == *name) {
                    let s = self.vault.remove(at);
                    for u in s.log.iter().filter(|u| u.action == pb::secret::r#use::Action::ACTION_SAVED) {
                        let on = u.machine.as_option().map(|m| m.name.clone()).unwrap_or_default();
                        let line = format!("{} on {on}{}", u.detail.clone().unwrap_or_default(), u.version.map(|v| format!(" (v{v})")).unwrap_or_default());
                        if !saved.contains(&line) {
                            saved.push(line);
                        }
                    }
                }
                Done::Revoked { saved }
            }
        }
    }

    pub(crate) fn fixture_take_security_said(&mut self) -> Option<Said> {
        (!self.security.said.is_empty()).then(|| self.security.said.remove(0))
    }
}

/// Two fingerprints alike, written however: letters and digits, upper case (next-device's `same`, which this crate
/// doesn't depend on).
pub fn same_fp(a: &str, b: &str) -> bool {
    let plain = |s: &str| s.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_uppercase()).collect::<String>();
    plain(a) == plain(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Board;

    fn key(b: &FixtureBoard, name: &str) -> Machine {
        b.machine_keys().into_iter().find(|m| m.name == name).unwrap()
    }

    #[test]
    fn approving_a_waiting_key_asks_core_by_the_fingerprint_compared_and_this_mac_trusts_it() {
        let mut b = FixtureBoard::new();
        let studio = key(&b, "studio");
        assert!(waits(&studio));
        b.approve_machine_key(&machine_ref(&studio), &studio.fingerprint).unwrap();
        assert_eq!(b.acts().last().map(String::as_str), Some("ApproveMachine machine_9 DEAD-BEEF-0000-1111"));
        let said = b.take_security_said().unwrap();
        assert_eq!(said.result, Ok(Done::Approved { not_trusted: None }));
        assert_eq!(said.line(), None);
        assert_eq!(key(&b, "studio").state, pb::machine::State::STATE_APPROVED);
        assert!(!waits(&key(&b, "studio")));
        assert_eq!(b.take_security_said(), None, "said once");
    }

    /// Swift's check after an approve: a key core holds that isn't the one compared isn't trusted, and the page says so.
    #[test]
    fn a_key_core_holds_that_isnt_the_one_compared_is_approved_but_not_trusted_and_says_why() {
        let mut b = FixtureBoard::new();
        b.security.approve_holds = Some("0000-0000-0000-0001".into());
        let nixos = key(&b, "nixos");
        b.approve_machine_key(&machine_ref(&nixos), &nixos.fingerprint).unwrap();
        let said = b.take_security_said().unwrap();
        let why = not_trusted("nixos", "0000-0000-0000-0001", "77AA-1234-BEEF-0042");
        assert_eq!(said.result, Ok(Done::Approved { not_trusted: Some(why.clone()) }));
        assert_eq!(said.line(), Some(why));
        assert!(said.line().unwrap().contains("won't seal terminals to it"));
        // core's answer with no key: nothing to check, so not trusted either
        let mut b = FixtureBoard::new();
        b.security.approve_no_key = true;
        let studio = key(&b, "studio");
        b.approve_machine_key(&machine_ref(&studio), &studio.fingerprint).unwrap();
        assert_eq!(b.take_security_said().unwrap().line(), Some(no_key("studio")));
    }

    #[test]
    fn a_refused_approve_or_turn_down_leaves_the_key_as_it_was_with_cores_words() {
        let mut b = FixtureBoard::new();
        b.writes.refuse = Some("only the workspace's owners and admins decide which machines get secrets".into());
        let studio = key(&b, "studio");
        b.approve_machine_key(&machine_ref(&studio), &studio.fingerprint).unwrap();
        let said = b.take_security_said().unwrap();
        assert_eq!(said.line().as_deref(), Some("Couldn't approve studio: only the workspace's owners and admins decide which machines get secrets"));
        assert_eq!(key(&b, "studio").state, pb::machine::State::STATE_PENDING);
        b.turn_down_machine_key("machine_9").unwrap();
        assert!(b.take_security_said().unwrap().line().unwrap().starts_with("Couldn't turn down studio: "));
        assert_eq!(key(&b, "studio").state, pb::machine::State::STATE_PENDING);
        // a machine that isn't here: nothing asked
        let before = b.acts().len();
        assert!(b.turn_down_machine_key("machine_404").is_err());
        assert_eq!(b.acts().len(), before);
    }

    #[test]
    fn turning_down_a_new_key_asks_core_and_the_row_says_turned_down() {
        let mut b = FixtureBoard::new();
        b.turn_down_machine_key("machine_3").unwrap();
        assert_eq!(b.acts().last().map(String::as_str), Some("RejectMachine machine_3"));
        assert_eq!(b.take_security_said().unwrap().result, Ok(Done::TurnedDown));
        assert_eq!(key(&b, "nixos").state, pb::machine::State::STATE_REJECTED);
        // still offered: a turned-down key can be approved after all (Swift's `status != "approved"`)
        assert!(waits(&key(&b, "nixos")));
    }

    #[test]
    fn an_items_page_has_who_can_use_it_and_its_log_never_a_value() {
        let b = FixtureBoard::new();
        let s = b.vault_item("GRAFANA_API_KEY").unwrap().unwrap();
        assert_eq!(access(&s), ["velocity", "vel29-trace"]);
        assert_eq!(stored_by(&s).as_deref(), Some("james"));
        assert_eq!(sealed_for(&s), ["mac-m4", "nixos"]);
        assert_eq!(action(&s.log[0]), "@velocity ran a command with v3 on mac-m4");
        assert_eq!(summary(&s, |t| format!("<{t}>")), "@velocity, @vel29-trace · @velocity ran a command with v3 on mac-m4 · <1794038100>");
        assert_eq!(summary(&b.vault_item("NEW_TOKEN").unwrap().unwrap(), |_| unreachable!("no use")), "@james", "never used: who, alone");
        let mut nobody = s.clone();
        nobody.access.clear();
        assert_eq!(summary(&nobody, |_| "then".into()), "@velocity ran a command with v3 on mac-m4 · then");
        nobody.log.clear();
        assert_eq!(summary(&nobody, |_| "then".into()), "");
        let rota = b.vault_item("rota.work").unwrap().unwrap();
        assert_eq!(what(&rota), "ROTA_USER, ROTA_PASSWORD");
        assert_eq!(what(&b.vault_item("YOUTUBE_OAUTH").unwrap().unwrap()), "A file");
        assert!(b.vault_item("NOPE").unwrap().is_err());
        assert!(!removable(&s, "james") && removable(&s, "velocity"));
    }

    #[test]
    fn removing_someones_access_asks_core_and_their_name_leaves_the_list() {
        let mut b = FixtureBoard::new();
        b.remove_vault_access("GRAFANA_API_KEY", "vel29-trace").unwrap();
        assert_eq!(b.acts().last().map(String::as_str), Some("UpdateSecret GRAFANA_API_KEY accessRemove vel29-trace"));
        assert_eq!(b.take_security_said().unwrap().result, Ok(Done::Removed));
        let s = b.vault_item("GRAFANA_API_KEY").unwrap().unwrap();
        assert_eq!(access(&s), ["velocity"]);
        assert_eq!(action(&s.log[0]), "Access taken away");
    }

    #[test]
    fn a_refused_remove_or_revoke_leaves_the_item_as_it_was() {
        let mut b = FixtureBoard::new();
        b.writes.refuse = Some("whoever stored it, or a workspace's owner or admin, through an app".into());
        b.remove_vault_access("GRAFANA_API_KEY", "velocity").unwrap();
        assert_eq!(b.take_security_said().unwrap().line().as_deref(),
                   Some("Couldn't take GRAFANA_API_KEY away from @velocity: whoever stored it, or a workspace's owner or admin, through an app"));
        assert_eq!(access(&b.vault_item("GRAFANA_API_KEY").unwrap().unwrap()), ["velocity", "vel29-trace"]);
        b.revoke_secret("rota.work").unwrap();
        assert!(b.take_security_said().unwrap().line().unwrap().starts_with("Couldn't revoke rota.work: "));
        assert!(b.secrets().iter().any(|s| s.name == "rota.work"));
    }

    #[test]
    fn revoking_takes_the_item_off_the_list_and_says_which_files_it_is_still_in() {
        let mut b = FixtureBoard::new();
        b.revoke_secret("rota.work").unwrap();
        assert_eq!(b.acts().last().map(String::as_str), Some("RevokeSecret rota.work"));
        let said = b.take_security_said().unwrap();
        let Ok(Done::Revoked { saved }) = said.result else { panic!("{said:?}") };
        assert_eq!(saved, ["~/rota/.env on jamess-macbook-air (v1)"]);
        assert_eq!(revoked_words(&saved), "It's still in these files:\n~/rota/.env on jamess-macbook-air (v1)");
        assert!(!b.secrets().iter().any(|s| s.name == "rota.work"));
        // one never saved to a file
        b.revoke_secret("YOUTUBE_OAUTH").unwrap();
        let Ok(Done::Revoked { saved }) = b.take_security_said().unwrap().result else { panic!() };
        assert_eq!(revoked_words(&saved), "It was never saved to a file.");
    }

    #[test]
    fn the_questions_are_swifts() {
        assert_eq!(approve_yes("DEAD-BEEF-0000-1111"), "It shows DEAD-BEEF-0000-1111: Approve");
        assert_eq!(approve_why("studio", "DEAD-BEEF-0000-1111"), "Only if studio shows DEAD-BEEF-0000-1111. Then secrets for its agents are sealed to its key.");
        assert_eq!(remove_ask("GRAFANA_API_KEY", "velocity"), "Take GRAFANA_API_KEY away from @velocity?");
        assert_eq!(revoke_ask("rota.work"), "Revoke rota.work?");
        assert!(same_fp("dead-beef 0000 1111", "DEAD-BEEF-0000-1111"));
    }
}
