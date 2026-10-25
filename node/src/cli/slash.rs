//! The board's slash commands from the command line (James, thread 7431 [13755]: "CLI and slash commands must
//! always mirror each other"). `pointman pin`, `unpin`, `github`, `agent`, `machine rename` and an extension's own
//! (`pointman rota usage`) each make the slash command's text, in the same words, and run it through core's
//! CommandService.RunCommand (`POST …/commands/{command}:run`) as you, approved on your device, as `pointman spawn`
//! does. Core runs it through the handler a post uses. `--thread` is the thread a thread-bound one runs in. /token, /member add|remove and /pair make a token
//! or a pairing, which only the apps do (commands.json's `app`), so they have no `pointman` form (James, [13870]).

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};

use super::api::{Card, Core};

/// Core's table of commands (CommandService.ListCommands), where an extension's verbs are.
const TABLE: &str = "/v1/workspaces/{ws}/commands";

/// RunCommand's route for `command` alone, as a card names it: a card for /spawn runs /spawn, no other.
pub fn run_route(command: &str) -> String {
    format!("/v1/workspaces/{{ws}}/commands/{command}:run")
}

/// A slash command to run: its text and, for a thread-bound one, its thread (`thr_N`).
#[derive(Debug, Clone, PartialEq)]
pub struct Slash {
    pub text: String,
    pub thread: Option<String>,
}

impl Slash {
    fn new(text: String, thread: Option<&str>) -> Result<Slash> {
        Ok(Slash { text, thread: thread.map(thread_ref).transpose()? })
    }
}

/// A thread as /v1 names it (thr_N), from its number as typed (4841, thr_4841, [4841]).
pub fn thread_ref(t: &str) -> Result<String> {
    let n = t.trim().trim_start_matches("thr_").trim_matches(|c| c == '[' || c == ']');
    n.parse::<u64>().map(|n| format!("thr_{n}")).map_err(|_| anyhow!("--thread: a thread's number, like 4841"))
}

/// Words for a command core reads with shlex (/member, /token, /machine, /pair, an extension's): each as a shell
/// takes it back, so one with a space stays one word.
fn shell_words(words: &[String]) -> String {
    words.iter().map(|w| super::quoted(w)).collect::<Vec<_>>().join(" ")
}

/// `/name` and its words, the words left out when there are none.
fn line(name: &str, words: &str) -> String {
    if words.trim().is_empty() {
        name.to_string()
    } else {
        format!("{name} {words}")
    }
}

// ------------------------------------------------------------------------------- each command's text

/// `/pin <link> [title]`.
pub fn pin(link: &str, title: &[String], thread: &str) -> Result<Slash> {
    Slash::new(line(&format!("/pin {}", link.trim()), &title.join(" ")), Some(thread))
}

/// `/unpin <link or title>`.
pub fn unpin(pin: &[String], thread: &str) -> Result<Slash> {
    Slash::new(format!("/unpin {}", pin.join(" ")), Some(thread))
}

/// `/agent <name> [add|remove <extension> | notes <text> | profile <id|none>]`: alone, what it has; notes with no
/// text clears them.
pub fn agent(name: &str, verb: Option<&str>, rest: &[String]) -> Result<Slash> {
    let name = name.trim_start_matches('@');
    let text = match verb {
        None if rest.is_empty() => format!("/agent {name}"),
        None => bail!("pointman agent {name} add|remove <extension> | notes <text> | profile <id|none>"),
        Some("notes") => line(&format!("/agent {name} notes"), &rest.join(" ")),
        Some(v @ ("add" | "remove")) if !rest.is_empty() => format!("/agent {name} {v} {}", rest.join(" ")),
        Some("profile") if rest.len() == 1 => format!("/agent {name} profile {}", rest[0]),
        Some(v @ ("add" | "remove")) => bail!("pointman agent {name} {v} <extension>"),
        Some("profile") => bail!("pointman agent {name} profile <id|none>"),
        Some(v) => bail!("pointman agent {name} {v}: add, remove, notes or profile"),
    };
    Slash::new(text, None)
}

/// `/machine rename <old> <new>`.
pub fn machine_rename(old: &str, new: &str) -> Result<Slash> {
    Slash::new(format!("/machine rename {}", shell_words(&[old.to_string(), new.to_string()])), None)
}

/// `/secrets add NAME pointman://secret/NAME`: what's said once a value is sealed here, the value never in it.
pub fn secrets_add(name: &str, thread: Option<&str>) -> Result<Slash> {
    Slash::new(format!("/secrets add {name} {}", pointer(name)), thread)
}

/// `/secrets share NAME`: one that's stored already, its pointer posted in the thread for the apps' chip (James, thread
/// 649 [15747]); core checks you may use it, and the value never comes here.
pub fn secrets_share(name: &str, thread: &str) -> Result<Slash> {
    Slash::new(format!("/secrets share {name}"), Some(thread))
}

/// A secret in the vault, as a post points at it.
pub fn pointer(name: &str) -> String {
    format!("pointman://secret/{name}")
}

// ------------------------------------------------------------------------------- running one

/// Core's answer to one, as you on `core` (RunCommandResponse: `reply`, and `setup` or `post`). What core turns
/// down reads as `server: <why>`.
pub fn send(core: &Core, text: &str, thread: Option<&str>) -> Result<Value> {
    let (command, args) = split(text)?;
    let mut req = json!({"command": command, "args": args});
    if let Some(t) = thread {
        req["thread"] = json!({"value": t});
    }
    super::typed::call(core, "CommandService.RunCommand", req)
}

/// A command's text as RunCommand takes it: its name and the rest of the line (`/pin 3 notes` is `pin`, `3 notes`).
pub fn split(text: &str) -> Result<(&str, &str)> {
    let line = text.trim().strip_prefix('/').ok_or_else(|| anyhow!("{text}: a slash command starts with /"))?;
    let (name, args) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    Ok((name, args.trim_start()))
}

/// The card for running `slash`: one call to the run route.
pub fn card(slash: &Slash) -> Card {
    let name = split(&slash.text).map_or("", |(name, _)| name);
    Card::new(format!("Run {}", slash.text), 1).route("POST", &run_route(name))
}

/// What to print of core's answer: its reply, plain, else the post it made.
pub fn said(answer: &Value) -> String {
    let reply = answer["reply"].as_str().unwrap_or_default().replace("**", "");
    match answer["post"]["value"].as_str() {
        _ if !reply.trim().is_empty() => reply,
        Some(post) => format!("Posted ({post})"),
        None => "Done".into(),
    }
}

/// Runs `slash` as you, once your device approves it, and prints what core said.
pub fn run_here(slash: Result<Slash>) -> Result<()> {
    let slash = slash?;
    let core = super::board()?.as_person(card(&slash))?;
    println!("{}", said(&send(&core, &slash.text, slash.thread.as_deref())?));
    Ok(())
}

// ------------------------------------------------------------------------------- an extension's own

/// `pointman <extension> <verb> [words…] [--machine M] --thread N`, as typed.
#[derive(Debug, PartialEq)]
pub struct ExtensionArgs {
    pub ext: String,
    /// None: list its verbs.
    pub verb: Option<String>,
    pub words: Vec<String>,
    pub machine: Option<String>,
    pub thread: Option<String>,
}

/// Its words and flags (`--machine M`, `--thread N`, either with `=`; `--` ends them); `-h` or `--help` asks for
/// its verbs.
pub fn extension_args(args: &[String]) -> Result<ExtensionArgs> {
    let mut it = args.iter();
    let ext = it.next().cloned().unwrap_or_default();
    let (mut words, mut machine, mut thread, mut help, mut flags) = (vec![], None, None, false, true);
    while let Some(w) = it.next() {
        let mut flag = |name: &str| -> Result<Option<String>> {
            if !flags {
                return Ok(None);
            }
            if let Some(v) = w.strip_prefix(&format!("--{name}=")) {
                return Ok(Some(v.to_string()));
            }
            if w == &format!("--{name}") {
                return it.next().cloned().map(Some).ok_or_else(|| anyhow!("--{name} needs a value"));
            }
            Ok(None)
        };
        if let Some(m) = flag("machine")? {
            machine = Some(m);
        } else if let Some(t) = flag("thread")? {
            thread = Some(t);
        } else if flags && (w == "-h" || w == "--help") {
            help = true;
        } else if flags && w == "--" {
            flags = false;
        } else {
            words.push(w.clone());
        }
    }
    let verb = if help || words.is_empty() { None } else { Some(words.remove(0)) };
    Ok(ExtensionArgs { ext, verb, words, machine, thread })
}

/// An extension's verbs in core's table (ListCommands): its entry's `verbs`, or None when it has no entry there
/// (no machine of the workspace has it).
pub fn verbs_of(table: &Value, ext: &str) -> Option<Vec<(String, String)>> {
    let entry = table["commands"].as_array()?.iter().find(|c| c["name"] == ext && c["extension"].is_string())?;
    let verbs = entry["verbs"].as_array().map(Vec::as_slice).unwrap_or_default();
    Some(
        verbs
            .iter()
            .filter_map(|v| {
                let name = v["name"].as_str()?;
                Some((name.to_string(), v["summary"].as_str().unwrap_or_default().to_string()))
            })
            .collect(),
    )
}

/// `/ext verb words… [machine]`, once the verb is one of `verbs`.
pub fn extension(a: &ExtensionArgs, verbs: &[(String, String)]) -> Result<Slash> {
    let ext = &a.ext;
    let names: Vec<&str> = verbs.iter().map(|(v, _)| v.as_str()).collect();
    let Some(verb) = a.verb.as_deref().filter(|v| names.contains(v)) else {
        bail!("pointman {ext} takes one of: {}", names.join(", "))
    };
    let thread = a.thread.as_deref().ok_or_else(|| anyhow!("pointman {ext} {verb} runs in a thread: --thread N"))?;
    let words: Vec<String> = a.words.iter().chain(&a.machine).cloned().collect();
    Slash::new(line(&format!("/{ext} {verb}"), &shell_words(&words)), Some(thread))
}

/// A name a slash command can have (core's ext_commands.COMMAND: `[a-z][a-z0-9_]{1,31}`), so anything else is no
/// extension's, without asking core.
fn command_name(name: &str) -> bool {
    let mut c = name.chars();
    c.next().is_some_and(|f| f.is_ascii_lowercase())
        && (2..=32).contains(&name.len())
        && c.all(|x| x.is_ascii_lowercase() || x.is_ascii_digit() || x == '_')
}

/// Whether the workspace has an extension `ext` with commands, from its list (ListExtensions, which the node's own
/// token reads): only then is your device asked.
pub fn has_commands(listed: &[Value], ext: &str) -> bool {
    listed
        .iter()
        .any(|e| e["id"]["value"] == ext && e["adds"].as_array().into_iter().flatten().any(|a| a == "ADDS_COMMANDS"))
}

/// A command clap doesn't know, as an extension's: its verb run from core's table, or its verbs listed.
pub fn extension_here(args: &[String]) -> Result<()> {
    let a = extension_args(args)?;
    let ext = a.ext.as_str();
    let not_one = |why: String| anyhow!("no command `{ext}`: pointman --help lists them{why}");
    if !command_name(ext) {
        return Err(not_one(String::new()));
    }
    let board = super::board().map_err(|e| not_one(format!(" ({e:#})")))?;
    let listed = board
        .workspace()
        .and_then(|ws| {
            let req = json!({"workspace": {"value": ws}});
            super::typed::every(&board.core(None)?, "ExtensionService.ListExtensions", req, "extensions")
        })
        .map_err(|e| not_one(format!(" (and core couldn't say whether an extension has it: {e:#})")))?;
    if !has_commands(&listed, ext) {
        return Err(not_one(", and the workspace has no extension by that name with commands".into()));
    }
    if let (Some(verb), None) = (&a.verb, &a.thread) {
        // your device isn't asked: a thread is needed whatever the verb
        bail!("pointman {ext} {verb} runs in a thread: --thread N");
    }
    let person = board.as_person(extension_card(&a))?;
    let table = super::typed::call(&person, "CommandService.ListCommands", json!({}))?;
    let verbs = verbs_of(&table, ext)
        .ok_or_else(|| anyhow!("{ext} isn't on any machine here, so it has no commands to run: pointman add {ext}"))?;
    if a.verb.is_none() {
        println!("{}", verbs_lines(ext, &verbs));
        return Ok(());
    }
    let slash = extension(&a, &verbs)?;
    println!("{}", said(&send(&person, &slash.text, slash.thread.as_deref())?));
    Ok(())
}

/// Its card: core's table, then the run (or only the table, to list its verbs).
fn extension_card(a: &ExtensionArgs) -> Card {
    match &a.verb {
        None => Card::new(format!("List the verbs of /{}", a.ext), 1).route("GET", TABLE),
        Some(verb) => {
            Card::new(format!("Run /{} {verb}", a.ext), 2).route("GET", TABLE).route("POST", &run_route(&a.ext))
        }
    }
}

fn verbs_lines(ext: &str, verbs: &[(String, String)]) -> String {
    let mut out = vec![format!("pointman {ext} <verb> [words…] [--machine M] --thread N, as /{ext} <verb> …:")];
    out.extend(verbs.iter().map(|(v, summary)| format!("  {v:<12} {summary}").trim_end().to_string()));
    out.join("\n")
}

/// `pointman <extension> …`'s card as a test sees it.
#[cfg(test)]
fn card_of(args: &[&str]) -> Card {
    extension_card(&extension_args(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>()).unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn pins_as_the_slash_commands_say_them() {
        let p = pin("https://x.dev/docs", &s(&["Dev", "docs"]), "812").unwrap();
        assert_eq!(p, Slash { text: "/pin https://x.dev/docs Dev docs".into(), thread: Some("thr_812".into()) });
        assert_eq!(pin("pointman://thread/3", &[], "[812]").unwrap().text, "/pin pointman://thread/3");
        assert_eq!(unpin(&s(&["Dev", "docs"]), "thr_812").unwrap().text, "/unpin Dev docs");
        assert!(pin("https://x.dev", &[], "eight").unwrap_err().to_string().contains("a thread's number"));
    }

    #[test]
    fn agent_as_slash_agent() {
        assert_eq!(agent("@cairn", None, &[]).unwrap().text, "/agent cairn");
        assert_eq!(agent("cairn", Some("add"), &s(&["karpathy"])).unwrap().text, "/agent cairn add karpathy");
        assert_eq!(
            agent("scene", Some("remove"), &s(&["claude.ai", "Gmail"])).unwrap().text,
            "/agent scene remove claude.ai Gmail"
        );
        assert_eq!(
            agent("cairn", Some("notes"), &s(&["Ship", "on", "Fridays."])).unwrap().text,
            "/agent cairn notes Ship on Fridays."
        );
        assert_eq!(agent("cairn", Some("notes"), &[]).unwrap().text, "/agent cairn notes", "clears them");
        assert_eq!(agent("cairn", Some("profile"), &s(&["none"])).unwrap().text, "/agent cairn profile none");
        assert!(agent("cairn", Some("add"), &[]).unwrap_err().to_string().contains("add <extension>"));
        assert!(agent("cairn", Some("profile"), &s(&["a", "b"])).is_err());
        assert!(agent("cairn", None, &s(&["x"])).is_err());
        assert!(agent("cairn", None, &[]).unwrap().thread.is_none());
    }

    #[test]
    fn a_machines_name_stays_one_word() {
        assert_eq!(machine_rename("James's Mac", "studio").unwrap().text, "/machine rename 'James'\\''s Mac' studio");
    }

    #[test]
    fn a_secret_by_its_pointer_never_its_value() {
        let s = secrets_add("GRAFANA_API_KEY", Some("812")).unwrap();
        assert_eq!(s.text, "/secrets add GRAFANA_API_KEY pointman://secret/GRAFANA_API_KEY");
        assert_eq!(s.thread.as_deref(), Some("thr_812"));
        assert!(secrets_add("X", None).unwrap().thread.is_none());
        let s = secrets_share("GRAFANA_API_KEY", "[812]").unwrap();
        assert_eq!((s.text.as_str(), s.thread.as_deref()), ("/secrets share GRAFANA_API_KEY", Some("thr_812")));
        assert!(secrets_share("X", "general").is_err());
    }

    #[test]
    fn what_core_said_plainly() {
        assert_eq!(said(&json!({"reply": "**cairn** has karpathy now."})), "cairn has karpathy now.");
        assert_eq!(said(&json!({"post": {"value": "pst_9"}})), "Posted (pst_9)");
        assert_eq!(said(&json!({})), "Done");
        let c = card(&agent("cairn", None, &[]).unwrap());
        assert_eq!((c.summary.as_str(), c.limit), ("Run /agent cairn", 1));
        assert!(c.allows("POST", "/v1/workspaces/ws_1/commands/agent:run"));
        assert!(!c.allows("POST", "/v1/workspaces/ws_1/commands/spawn:run"), "its own command only");
    }

    #[test]
    fn a_line_as_runcommand_takes_it() {
        assert_eq!(split("/pin 3 the notes").unwrap(), ("pin", "3 the notes"));
        assert_eq!(split("/spawn docs\n  studio").unwrap(), ("spawn", "docs\n  studio"));
        assert_eq!(split(" /despawn ").unwrap(), ("despawn", ""));
        assert!(split("pin 3").is_err());
    }

    #[test]
    fn an_extensions_words_and_flags() {
        let a = extension_args(&s(&["rota", "usage", "--thread", "812", "week", "--machine=mac-m4"])).unwrap();
        assert_eq!(
            a,
            ExtensionArgs {
                ext: "rota".into(),
                verb: Some("usage".into()),
                words: s(&["week"]),
                machine: Some("mac-m4".into()),
                thread: Some("812".into()),
            }
        );
        let verbs = vec![("usage".to_string(), "Usage by account".to_string()), ("add".into(), String::new())];
        let slash = extension(&a, &verbs).unwrap();
        assert_eq!(slash, Slash { text: "/rota usage week mac-m4".into(), thread: Some("thr_812".into()) });
        // a word with a space stays one, as core's shlex reads it; `--` ends the flags
        let a = extension_args(&s(&["linear", "add", "--thread=5", "--", "Fix it", "--machine"])).unwrap();
        assert_eq!((a.words.clone(), a.machine.clone()), (s(&["Fix it", "--machine"]), None));
        assert_eq!(extension(&a, &[("add".into(), String::new())]).unwrap().text, "/linear add 'Fix it' --machine");
        // no verb, or --help: its verbs, listed
        assert_eq!(extension_args(&s(&["rota"])).unwrap().verb, None);
        assert_eq!(extension_args(&s(&["rota", "usage", "--help"])).unwrap().verb, None);
        // a verb it hasn't, and none without a thread
        let a = extension_args(&s(&["rota", "swap", "--thread", "5"])).unwrap();
        assert_eq!(extension(&a, &verbs).unwrap_err().to_string(), "pointman rota takes one of: usage, add");
        let a = extension_args(&s(&["rota", "usage"])).unwrap();
        assert!(extension(&a, &verbs).unwrap_err().to_string().contains("--thread N"));
        assert!(extension_args(&s(&["rota", "usage", "--thread"])).is_err());
    }

    #[test]
    fn an_extensions_verbs_from_cores_table() {
        let table = json!({"commands": [
            {"name": "spawn", "usage": "/spawn …"},
            {"name": "rota", "extension": "rota", "verbs": [{"name": "usage", "summary": "Usage by account"},
                                                            {"name": "add", "form": "account"}]},
        ]});
        assert_eq!(
            verbs_of(&table, "rota").unwrap(),
            [("usage".to_string(), "Usage by account".to_string()), ("add".into(), String::new())]
        );
        assert_eq!(verbs_of(&table, "spawn"), None, "core's own isn't an extension's");
        assert_eq!(verbs_of(&table, "cam"), None);
        assert!(command_name("rota") && command_name("github") && command_name("x_2"));
        assert!(!command_name("mcp-servers") && !command_name("Rota") && !command_name("x") && !command_name("2fa"));
        let listed = [
            json!({"id": {"value": "rota"}, "adds": ["ADDS_COMMANDS", "ADDS_EVENTS"]}),
            json!({"id": {"value": "spacesheep"}, "adds": ["ADDS_MCP"]}),
        ];
        assert!(has_commands(&listed, "rota"));
        assert!(!has_commands(&listed, "spacesheep") && !has_commands(&listed, "nope"));
        let c = card_of(&["rota", "usage", "--thread", "5"]);
        assert_eq!((c.summary.as_str(), c.limit), ("Run /rota usage", 2));
        assert!(
            c.allows("GET", "/v1/workspaces/ws_1/commands")
                && c.allows("POST", "/v1/workspaces/ws_1/commands/rota:run")
        );
        let c = card_of(&["rota"]);
        assert_eq!((c.limit, c.allows("POST", "/v1/workspaces/ws_1/commands/rota:run")), (1, false));
        assert_eq!(
            verbs_lines("rota", &verbs_of(&table, "rota").unwrap()),
            "pointman rota <verb> [words…] [--machine M] --thread N, as /rota <verb> …:\n  usage        Usage by \
             account\n  add"
        );
    }
}
