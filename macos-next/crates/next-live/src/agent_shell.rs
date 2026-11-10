//! A shell an agent opened on your screen (VEL-85; docs/dev/agent-terminals.md; Swift's AppModel.openForAgent): an
//! agent's `open_pane(shell=…)` puts `{kind: "terminal", terminal: {kind: "shell", machine, folder?, command?,
//! driver}, ref}` in this device's layout, and the app opens it at once, signed by this Mac's device as any terminal
//! it opens, with the agent let type in it for an hour (Swift's TerminalDriver.until), signed too, so core can't grant
//! it. The layout pane's `ref` goes with it (unsigned): core routes the agent's typing by it. Each pane opens once
//! while the app runs (Swift's AgentShells.claim), whatever happens to the open; the terminal it opened is kept by its
//! ref, for its panel to show.

use std::collections::HashMap;

use serde_json::{Map, Value};

use crate::open::{Kind, Target};

/// How long an agent's shell lets its agent type: an hour (Swift's TerminalDriver.until).
pub(crate) const DRIVER_FOR: i64 = 3600;

/// The shells opened for agents' panes, by what they are (their ref, else machine|folder|driver): the terminal each
/// opened as, once core answered (None until then, or when it didn't open).
#[derive(Default)]
pub(crate) struct Shells(HashMap<String, Option<String>>);

impl Shells {
    /// true the first time for a pane, false after (Swift's AgentShells.claim)
    pub(crate) fn claim(&mut self, key: &str) -> bool {
        if self.0.contains_key(key) {
            return false;
        }
        self.0.insert(key.to_string(), None);
        true
    }

    pub(crate) fn opened(&mut self, key: &str, terminal: &str) {
        self.0.insert(key.to_string(), Some(terminal.to_string()));
    }

    pub(crate) fn terminal(&self, key: &str) -> Option<String> {
        self.0.get(key).cloned().flatten()
    }
}

/// What a layout's shell pane opens, and the key it's opened once by; why not, for a pane that isn't an agent's shell.
pub(crate) fn target(spec: &Map<String, Value>, now: i64) -> Result<(Target, String), String> {
    let t = spec.get("terminal").and_then(Value::as_object).ok_or("That pane holds no terminal.")?;
    let word = |k: &str| t.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    if word("kind").as_deref() != Some("shell") {
        return Err("That pane's terminal isn't a shell.".into());
    }
    let machine = word("machine").ok_or("That shell names no machine.")?;
    let driver = word("driver").map(|d| d.trim_start_matches('@').to_string()).ok_or("No agent asked to type in that shell.")?;
    let pane_ref = spec.get("ref").and_then(Value::as_str).filter(|r| !r.is_empty()).map(str::to_string);
    let (folder, command) = (word("folder"), word("command"));
    let key = pane_ref.clone().unwrap_or_else(|| format!("{machine}|{}|{driver}", folder.as_deref().unwrap_or_default()));
    Ok((
        Target { machine, kind: Kind::Shell, handle: None, folder, command, driver: Some((driver, now + DRIVER_FOR)), pane_ref },
        key,
    ))
}

/// The key a layout's shell pane is opened once by (`target`'s), for its panel to find its terminal.
pub fn key_of(spec: &Map<String, Value>) -> Option<String> {
    target(spec, 0).ok().map(|(_, k)| k)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn m(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    #[test]
    fn an_agents_shell_pane_opens_its_shell_with_the_agent_typing_for_an_hour() {
        let spec = m(json!({"kind": "terminal", "terminal": {"kind": "shell", "machine": "mac-m4", "folder": "~/vel29", "command": "nvim .", "driver": "@velocity"}, "ref": "Rk3x9QpLm2Ab", "opened_by": "velocity"}));
        let (t, key) = target(&spec, 1_000).unwrap();
        assert_eq!(t, Target { machine: "mac-m4".into(), kind: Kind::Shell, handle: None, folder: Some("~/vel29".into()), command: Some("nvim .".into()), driver: Some(("velocity".into(), 4_600)), pane_ref: Some("Rk3x9QpLm2Ab".into()) });
        assert_eq!(key, "Rk3x9QpLm2Ab");
        assert_eq!(key_of(&spec).as_deref(), Some("Rk3x9QpLm2Ab"));
        let no_ref = m(json!({"kind": "terminal", "terminal": {"kind": "shell", "machine": "mac-m4", "driver": "velocity"}}));
        assert_eq!(target(&no_ref, 0).unwrap().1, "mac-m4||velocity", "no ref: by machine, folder and agent");
    }

    #[test]
    fn only_a_shell_an_agent_asked_to_type_in_opens_by_itself() {
        let session = m(json!({"kind": "terminal", "terminal": {"kind": "session", "machine": "mac-m4", "agent": {"name": "velocity"}}}));
        assert!(target(&session, 0).is_err(), "an agent's session: the person picks it");
        let mine = m(json!({"kind": "terminal", "terminal": {"kind": "shell", "machine": "mac-m4", "folder": "~"}}));
        assert_eq!(target(&mine, 0).unwrap_err(), "No agent asked to type in that shell.");
        assert!(target(&m(json!({"kind": "terminal", "terminal": {"kind": "shell", "driver": "x"}})), 0).is_err(), "no machine");
        assert!(target(&m(json!({"kind": "page", "url": "https://a.test"})), 0).is_err());
    }

    #[test]
    fn each_pane_opens_once() {
        let mut s = Shells::default();
        assert!(s.claim("r1"));
        assert!(!s.claim("r1"), "again: nothing");
        assert_eq!(s.terminal("r1"), None, "not opened yet");
        s.opened("r1", "term_9");
        assert_eq!(s.terminal("r1").as_deref(), Some("term_9"));
        assert!(!s.claim("r1"));
        assert!(s.claim("r2"));
    }
}
