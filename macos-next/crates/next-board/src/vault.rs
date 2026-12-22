//! dd-files (VEL-102): a secret stored from the app, as the Mac app's VaultWrite (Secrets.swift): core makes the
//! version and says which machines to seal it to, this Mac seals the value to each, and core keeps only the sealed
//! copies. Core never has the value. An agent's ask for a secret (an Ask's `secret`) is answered so, from its card's
//! Add it: core then answers the ask, and tells the agent it's in (never the value).

use serde_json::Value;

use crate::FixtureBoard;

/// One named value of a form with several (MB-926); `plain`: shown as it's typed.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct SecretVar {
    pub name: String,
    pub value: String,
    pub plain: bool,
}

/// What a store sends: the item's name and value (or `vars`, several values in one record), when to use it (agents
/// read it: it isn't sealed), the ask it answers (its post), the thread it was added in (core says there that it's in),
/// who else may use it (member ids, mem_N: VEL-231), and who typed it (their member id): not stored once core says someone else is signed
/// in (empty: whoever is).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct SecretDraft {
    pub name: String,
    pub value: String,
    pub vars: Vec<SecretVar>,
    pub note: Option<String>,
    pub request: Option<String>,
    pub thread: Option<String>,
    /// MB-1190: the command's card it was typed for (`/rota add work`): core moves that card, and posts nothing else
    pub post: Option<String>,
    pub access: Vec<String>,
    pub person: String,
}

/// Never its value.
impl std::fmt::Debug for SecretDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SecretDraft")
            .field("name", &self.name)
            .field("value", &"…")
            .field("vars", &self.vars.iter().map(|v| &v.name).collect::<Vec<_>>())
            .field("note", &self.note)
            .field("request", &self.request)
            .field("thread", &self.thread)
            .field("post", &self.post)
            .field("access", &self.access)
            .field("person", &self.person)
            .finish()
    }
}

/// What core made: the item (by its name: a pointer names it, never by id) and its version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stored {
    pub item: String,
    pub version: Option<i64>,
}

impl Stored {
    /// What the app says once it's in (SecretSheet's notice).
    pub fn said(&self) -> String {
        format!("Stored {}{} in the vault", self.item, self.version.map(|v| format!(" v{v}")).unwrap_or_default())
    }
}

/// A store's answer: what core made, or why it isn't in (core's words).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretStored {
    pub name: String,
    pub result: Result<Stored, String>,
}

/// What a board that can't take secrets says (VaultWrite's `missing`).
pub const NO_SECRETS: &str = "This board can't take secrets from the app yet.";

/// The handles typed for who else may use it (HandleList.handles): whatever's between them, each without its @ and
/// lowercase, once.
pub fn handles(typed: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for w in typed.split(|c: char| !(c.is_alphanumeric() || matches!(c, '@' | '_' | '-' | '.'))) {
        let h = w.trim_start_matches('@').trim_end_matches('.').to_lowercase();
        if !h.is_empty() && !out.contains(&h) {
            out.push(h);
        }
    }
    out
}

impl FixtureBoard {
    /// The fixture's store: it's asked of core (never with the value) and answered at once, the ask it names answered
    /// by you, as core's card says once it's in. With writes turned down, core's words come back instead.
    pub(crate) fn fixture_store_secret(&mut self, d: SecretDraft) -> Result<(), String> {
        if d.name.trim().is_empty() || (d.value.is_empty() && d.vars.is_empty()) {
            return Err("A secret needs a name and a value.".into());
        }
        let mut act = format!("StoreSecret {}", d.name);
        if let Some(p) = &d.request {
            act.push_str(&format!(" for {p}"));
        }
        if let Some(p) = &d.post {
            act.push_str(&format!(" card {p}"));
        }
        if !d.access.is_empty() {
            act.push_str(&format!(" access {}", d.access.join(",")));
        }
        if !d.vars.is_empty() {
            act.push_str(&format!(" vars {}", d.vars.iter().map(|v| v.name.as_str()).collect::<Vec<_>>().join(",")));
        }
        if let Some(n) = &d.note {
            act.push_str(&format!(" note {n}"));
        }
        self.writes.acts.push(act);
        let result = match self.writes.refuse.clone() {
            Some(why) => Err(why),
            None => {
                if let Some(post) = &d.request {
                    self.answer_secret_ask(post);
                }
                Ok(Stored { item: d.name.clone(), version: Some(1) })
            }
        };
        self.writes.secrets.push(SecretStored { name: d.name, result });
        self.changes += 1;
        Ok(())
    }

    pub(crate) fn fixture_take_secret(&mut self) -> Option<SecretStored> {
        (!self.writes.secrets.is_empty()).then(|| self.writes.secrets.remove(0))
    }

    /// VEL-105: the first answer for `name`, the others left for whoever stored them.
    pub(crate) fn fixture_take_secret_named(&mut self, name: &str) -> Option<SecretStored> {
        let at = self.writes.secrets.iter().position(|s| s.name == name)?;
        Some(self.writes.secrets.remove(at))
    }

    /// The secret ask on `post`, answered by you.
    fn answer_secret_ask(&mut self, post: &str) {
        let me = crate::Board::me(self);
        for (_, ps) in self.posts.iter_mut() {
            let Some(at) = ps.iter().position(|p| p.id == post) else { continue };
            let ps = std::sync::Arc::make_mut(ps);
            let Ok(mut v) = serde_json::to_value(&ps[at]) else { return };
            for b in v["blocks"].as_array_mut().into_iter().flatten() {
                if b["ask"]["secret"].is_object() {
                    b["ask"]["state"] = Value::from("STATE_ANSWERED");
                    b["ask"]["answer"] = serde_json::json!({"by": {"id": "mem_2", "name": me}});
                }
            }
            if let Ok(p) = serde_json::from_value(v) {
                ps[at] = p;
            }
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Board;

    #[test]
    fn handles_are_each_one_lowercase_whatever_is_between_them() {
        assert_eq!(handles("@Boardsmith, @patchbay  velocity;@boardsmith"), ["boardsmith", "patchbay", "velocity"]);
        assert!(handles("  ,, ").is_empty());
    }

    #[test]
    fn a_drafts_value_is_never_printed() {
        let vars = vec![SecretVar { name: "PASSWORD".into(), value: "s3cret".into(), plain: false }];
        let d = SecretDraft { name: "GRAFANA_API_KEY".into(), value: "s3cret".into(), vars, ..Default::default() };
        assert!(!format!("{d:?}").contains("s3cret"));
    }

    /// The fixture's store answers the ask it names, and asks core without the value.
    #[test]
    fn storing_answers_the_ask_and_core_never_hears_the_value() {
        let mut b = FixtureBoard::new();
        let d = SecretDraft { name: "linear.work".into(), value: "lin_123".into(), request: Some("post_70007".into()), access: vec!["patchbay".into()], ..Default::default() };
        b.store_secret(d).unwrap();
        assert_eq!(b.acts().last().map(String::as_str), Some("StoreSecret linear.work for post_70007 access patchbay"));
        assert!(!b.acts().iter().any(|a| a.contains("lin_123")));
        assert_eq!(b.take_secret_stored().map(|s| s.result), Some(Ok(Stored { item: "linear.work".into(), version: Some(1) })));
        let post = b.posts("ch_30003").into_iter().find(|p| p.id == "post_70007").unwrap();
        let v = serde_json::to_value(&post).unwrap();
        assert_eq!(v["blocks"][0]["ask"]["state"], "STATE_ANSWERED", "its card: in the vault");
        b.refuse_writes(Some("No machine may open it"));
        b.store_secret(SecretDraft { name: "X".into(), value: "y".into(), ..Default::default() }).unwrap();
        assert_eq!(b.take_secret_stored().map(|s| s.result), Some(Err("No machine may open it".into())));
    }

    /// VEL-105: a window takes only its own store's answer by name; another's stays for it.
    #[test]
    fn a_store_taken_by_name_leaves_the_others() {
        let mut b = FixtureBoard::new();
        for name in ["A", "B"] {
            b.store_secret(SecretDraft { name: name.into(), value: "v".into(), ..Default::default() }).unwrap();
        }
        assert_eq!(b.take_secret_stored_named("B").map(|s| s.name).as_deref(), Some("B"));
        assert_eq!(b.take_secret_stored_named("B"), None, "once");
        assert_eq!(b.take_secret_stored_named("C"), None);
        assert_eq!(b.take_secret_stored().map(|s| s.name).as_deref(), Some("A"), "A's still there");
    }
}
