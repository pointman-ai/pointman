//! EXT-197: an extension's command typed with a value it can't run without missing, or with no machine where it's on
//! several and the verb runs on one (core's "/" menu: `required`, `machines: "one"`), as the iPhone's MachinePick
//! (ios/MessageBoard/Support/MachinePicks.swift): the reply box asks, with a labelled field for each param it needs (the
//! typed ones filled in) and, when one needs choosing, the machines, online ones first and the others with why. It
//! sends `/ext verb <words> <param=value…> <machine>` as the post core runs. A verb that opens a form opens that
//! instead (ext_forms.rs).

use crate::{Command, Node};

/// A machine the extension is on, and why it can't run it now (None: it can).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickMachine {
    pub name: String,
    pub why: Option<String>,
}

/// A param the verb can't run without: its name, its label (the schema's title, else its name in words), its hint,
/// whether it's written over several lines (Return breaks the line, ⌘↩ runs), and what was typed for it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PickField {
    pub name: String,
    pub label: String,
    pub hint: Option<String>,
    pub lines: bool,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachinePick {
    pub ext: String,
    pub verb: String,
    /// the other words typed (optional params), as typed
    pub words: String,
    /// the machines to choose from: none when none needs choosing (one named, on one, or any will do)
    pub machines: Vec<PickMachine>,
    pub machine: Option<String>,
    /// each param it can't run without, the typed ones filled in
    pub fields: Vec<PickField>,
}

impl MachinePick {
    /// Where the machine last used for it is kept: `browser run`.
    pub fn key(&self) -> String {
        format!("{} {}", self.ext, self.verb)
    }

    /// The post it sends, with each field's value as it is now (in `fields`' order) by name, so they land whatever was
    /// typed before them, and the other words.
    pub fn line(&self, values: &[String], words: &str) -> String {
        let more = self.fields.iter().zip(values).map(|(f, v)| format!("{}={}", f.name, quoted(v.trim())));
        let head = [format!("/{} {}", self.ext, self.verb), words.trim().to_string()];
        head.into_iter().chain(more).chain(self.machine.clone()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
    }

    /// A machine that can run it (when there's one to choose), and every field filled in.
    pub fn ready(&self, values: &[String]) -> bool {
        (self.machines.is_empty() || self.machines.iter().any(|m| Some(&m.name) == self.machine.as_ref() && m.why.is_none()))
            && (0..self.fields.len()).all(|i| values.get(i).is_some_and(|v| !v.trim().is_empty()))
    }

    /// ↑ (-1) and ↓ (1): the next machine that can run it, round.
    pub fn step(&mut self, by: i32) {
        let up: Vec<&String> = self.machines.iter().filter(|m| m.why.is_none()).map(|m| &m.name).collect();
        if up.is_empty() {
            return;
        }
        let n = up.len() as i32;
        let at = self.machine.as_ref().and_then(|m| up.iter().position(|u| *u == m)).map(|i| i as i32).unwrap_or(-by);
        self.machine = Some(up[(at + by).rem_euclid(n) as usize].clone());
    }

    /// The typed command, if it's one to ask about (None: it's sent as it is). `last`: the machine last used for it here.
    pub fn needed(text: &str, commands: &[Command], nodes: &[Node], last: Option<&str>, now: i64) -> Option<MachinePick> {
        let tokens = words(text.trim());
        let ext = tokens.first()?.strip_prefix('/')?;
        let cmd = commands.iter().find(|c| c.name == ext && c.extension.as_option().is_some())?;
        let verb = cmd.verbs.iter().find(|v| Some(&v.name) == tokens.get(1))?;
        if verb.form.as_deref().is_some_and(|f| !f.is_empty()) {
            return None;
        }
        let names: &[String] = cmd.args.iter().find(|a| a.name == "machine").map(|a| a.choices.as_slice()).unwrap_or_default();
        let mut typed: Vec<String> = tokens[2..].to_vec();
        let named = typed.last().filter(|w| names.contains(w)).cloned();
        if named.is_some() {
            typed.pop();
        }
        // core's _params: `name=value` by name, loose words fill the others in the menu's order, the last taking the rest
        let params: Vec<_> = cmd.args.iter().filter(|a| a.name != "verb" && a.name != "machine" && (a.verbs.is_empty() || a.verbs.contains(&verb.name))).collect();
        let required = |n: &str| verb.required.iter().any(|r| r == n);
        let (mut given, mut words, mut loose) = (std::collections::HashMap::<String, String>::new(), vec![], vec![]);
        for w in typed {
            match w.split_once('=').filter(|(k, _)| params.iter().any(|p| p.name == *k)) {
                Some((k, v)) if required(k) => {
                    given.insert(k.to_string(), unquoted(v).to_string());
                }
                Some(_) => words.push(w),
                None => loose.push(w),
            }
        }
        let free: Vec<_> = params.iter().filter(|p| !words.iter().any(|w| w.starts_with(&format!("{}=", p.name))) && !given.contains_key(&p.name)).collect();
        for (i, p) in free.iter().enumerate().take(loose.len()) {
            let w = if i == free.len() - 1 { &loose[i..] } else { &loose[i..=i] };
            if required(&p.name) {
                given.insert(p.name.clone(), w.iter().map(|x| unquoted(x)).collect::<Vec<_>>().join(" "));
            } else {
                words.extend(w.iter().cloned());
            }
        }
        if free.is_empty() {
            words.extend(loose); // extra words: core says so
        }
        let fields: Vec<PickField> = params
            .iter()
            .filter(|p| required(&p.name))
            .map(|p| PickField {
                name: p.name.clone(),
                label: p.title.clone().filter(|t| !t.is_empty()).unwrap_or_else(|| label_of(&p.name)),
                hint: p.hint.clone().filter(|h| !h.is_empty()),
                lines: p.lines,
                value: given.get(&p.name).cloned().unwrap_or_default(),
            })
            .collect();
        let ask = verb.machines.as_deref() == Some("one") && names.len() > 1 && named.is_none();
        if !ask && !fields.iter().any(|f| f.value.is_empty()) {
            return None;
        }
        let id = cmd.extension.as_option().map(|e| e.id.clone()).filter(|i| !i.is_empty()).unwrap_or_else(|| cmd.name.clone());
        let all: Vec<PickMachine> = names.iter().filter(|_| ask).map(|m| PickMachine { name: m.clone(), why: why(&id, m, nodes, now) }).collect();
        let (up, down): (Vec<_>, Vec<_>) = all.into_iter().partition(|m| m.why.is_none());
        let machines: Vec<PickMachine> = up.into_iter().chain(down).collect();
        let usable = |m: &&PickMachine| m.why.is_none();
        let pick = machines.iter().filter(usable).find(|m| Some(m.name.as_str()) == last).or(machines.iter().find(usable)).map(|m| m.name.clone());
        Some(MachinePick { ext: ext.to_string(), verb: verb.name.clone(), words: words.join(" "), machines, machine: named.or(pick), fields })
    }
}

/// The machine last used for each extension's verb, kept on this Mac (`browser run` → `mac-m4`), in `path`.
pub fn last_used(path: &std::path::Path, key: &str) -> Option<String> {
    let kept: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    kept[key].as_str().map(String::from)
}

/// Keeps the machine a pick ran on, for its verb next time.
pub fn keep(path: &std::path::Path, pick: &MachinePick) {
    let Some(machine) = pick.machine.clone() else { return };
    let mut kept: serde_json::Map<String, serde_json::Value> =
        std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    kept.insert(pick.key(), machine.into());
    let _ = std::fs::write(path, serde_json::Value::Object(kept).to_string());
}

/// A param's label when its schema has no title: `page_url` is "Page URL".
fn label_of(name: &str) -> String {
    let words: Vec<String> = name.split('_').map(|w| if ["url", "id", "api", "ssh"].contains(&w) { w.to_uppercase() } else { w.to_string() }).collect();
    let words = words.join(" ");
    let mut chars = words.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// Why a machine can't run the extension's command now, from its nodes; None: it can.
pub fn why(ext: &str, machine: &str, nodes: &[Node], now: i64) -> Option<String> {
    let mine: Vec<&Node> = nodes.iter().filter(|n| crate::ext_forms::machine_of(n) == machine).collect();
    let Some(up) = mine.iter().find(|n| n.online) else {
        let seen = mine.iter().filter_map(|n| n.last_seen_at.as_option().map(|t| t.seconds)).max();
        return Some(match seen {
            Some(t) => format!("offline \u{b7} last seen {}", crate::agent_profiles::ago(t, now)),
            None => "offline".into(),
        });
    };
    let state = up.extensions.iter().find(|e| e.id == ext).and_then(|e| e.state.clone())?;
    (state != "running").then(|| format!("{ext} is {state} there"))
}

/// Words as core's shlex reads them: a quoted run is one word, quotes kept.
pub fn words(text: &str) -> Vec<String> {
    // (a quoted run inside a word too: checklist="a b")
    static WORD: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"(?:[^\s"']|"[^"]*"?|'[^']*'?)+"#).expect("a pattern"));
    WORD.find_iter(text).map(|m| m.as_str().to_string()).collect()
}

/// A word without the quotes around it.
fn unquoted(w: &str) -> &str {
    let q = w.chars().next().filter(|q| (*q == '"' || *q == '\'') && w.len() >= 2 && w.ends_with(*q));
    if q.is_some() { &w[1..w.len() - 1] } else { w }
}

fn quoted(v: &str) -> String {
    if v.contains(|c: char| c.is_whitespace() || c == '\'' || c == '"') { format!("\"{}\"", v.replace('"', "'")) } else { v.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn menu() -> Vec<Command> {
        let browser = json!({"name": "browser", "usage": "", "summary": "", "extension": {"id": "browser"},
            "args": [{"name": "verb", "choices": ["add", "test", "status"]}, {"name": "url", "verbs": ["test"], "hint": "the page to test"},
                     {"name": "checklist", "verbs": ["test"], "hint": "Markdown: one step per line", "lines": true},
                     {"name": "max_pages", "verbs": ["test"], "title": "Most pages"},
                     {"name": "machine", "omittable": true, "choices": ["jamess-macbook-air", "mac-m4", "nixos"]}],
            "verbs": [{"name": "add", "summary": "", "form": "login", "machines": "one"}, {"name": "test", "summary": "", "machines": "one", "required": ["url", "checklist"]},
                      {"name": "status", "summary": "", "machines": "any"}]});
        vec![serde_json::from_value(browser).unwrap()]
    }

    fn nodes() -> Vec<Node> {
        let n = |v: serde_json::Value| crate::from::<Node>(v);
        vec![
            n(json!({"name": "air", "machine": {"name": "jamess-macbook-air"}, "online": false, "lastSeenAt": "2026-12-01T06:00:00Z"})),
            n(json!({"name": "m4", "machine": {"name": "mac-m4"}, "online": true, "extensions": [{"id": "browser", "state": "running"}]})),
            n(json!({"name": "nixos", "machine": {"name": "nixos"}, "online": true, "extensions": [{"id": "browser", "state": "failed"}]})),
        ]
    }

    const NOW: i64 = 1796112000; // 2026-12-01T08:00:00Z

    /// EXT-197: `/browser test https://x` with no machine asks which: online first (nixos's browser failed, the Air's
    /// offline, each with why), the last one used picked if it can run it; a field for each param it needs, labelled
    /// in words, the typed one filled in.
    #[test]
    fn a_command_with_no_machine_asks_which_and_for_what_it_needs() {
        let p = MachinePick::needed("/browser test https://x", &menu(), &nodes(), Some("nixos"), NOW).expect("asks");
        let ms: Vec<_> = p.machines.iter().map(|m| (m.name.as_str(), m.why.as_deref())).collect();
        assert_eq!(ms, [("mac-m4", None), ("jamess-macbook-air", Some("offline \u{b7} last seen 2\u{a0}hr.\u{a0}ago")), ("nixos", Some("browser is failed there"))]);
        assert_eq!(p.machine.as_deref(), Some("mac-m4"), "the last one used can't run it: the first that can");
        let fs: Vec<_> = p.fields.iter().map(|f| (f.label.as_str(), f.value.as_str(), f.lines)).collect();
        assert_eq!(fs, [("URL", "https://x", false), ("Checklist", "", true)]);
        let v = |a: &str, b: &str| vec![a.to_string(), b.to_string()];
        assert!(!p.ready(&v("https://x", "")) && p.ready(&v("https://x", "- Open it")));
        assert_eq!(p.line(&v("https://x", "Open\nCheck"), ""), "/browser test url=https://x checklist=\"Open\nCheck\" mac-m4");
    }

    /// A value missing opens it with a machine typed too (no machines to choose); everything given, or a form's verb,
    /// or a verb that runs on any machine with nothing missing, is sent as it is.
    #[test]
    fn it_opens_for_a_missing_value_and_lists_machines_only_to_choose_one() {
        let (m, n) = (menu(), nodes());
        assert_eq!(MachinePick::needed("/browser test https://x c mac-m4", &m, &n, None, NOW), None, "a machine named last, nothing missing");
        let p = MachinePick::needed("/browser test nixos", &m, &n, None, NOW).expect("its url and checklist are missing");
        assert_eq!((p.machines.len(), p.machine.as_deref(), p.words.as_str()), (0, Some("nixos"), ""));
        assert_eq!(p.line(&["u".into(), "a".into()], ""), "/browser test url=u checklist=a nixos");
        assert_eq!(MachinePick::needed("/browser add spacesheep", &m, &n, None, NOW), None, "a form's verb opens its form");
        assert_eq!(MachinePick::needed("/browser status", &m, &n, None, NOW), None, "runs on any");
        assert_eq!(MachinePick::needed("hello", &m, &n, None, NOW), None);
        let p = MachinePick::needed(r#"/browser test checklist="a b" max_pages=3 mac-m4"#, &m, &n, None, NOW).unwrap();
        assert_eq!((p.fields[0].value.as_str(), p.fields[1].value.as_str(), p.words.as_str()), ("", "a b", "max_pages=3"), "a name=value fills its own");
        assert_eq!(label_of("page_url"), "Page URL");
    }

    #[test]
    fn arrows_step_round_the_machines_that_can_run_it() {
        let mut more = nodes();
        more[2] = crate::from(json!({"name": "nixos", "machine": {"name": "nixos"}, "online": true}));
        let mut q = MachinePick::needed("/browser test a b", &menu(), &more, Some("nixos"), NOW).unwrap();
        assert_eq!(q.machine.as_deref(), Some("nixos"), "the last one used");
        q.step(1);
        assert_eq!(q.machine.as_deref(), Some("mac-m4"), "round");
        assert_eq!(words(r#"/a b "c d" e k="f g""#), ["/a", "b", r#""c d""#, "e", r#"k="f g""#]);
    }
}
