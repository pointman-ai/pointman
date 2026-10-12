//! `pointman agents register [handle…]` (boardsmith, #board-eng [7940]): agents that post under a name
//! nothing wakes (a session that chose its name, like shipwright, or an agent with its own token that no
//! machine runs), registered where they run so a mention wakes them there. Core lists them with where each
//! seems to run (`GET …/agents/unregistered`); registering is an owner's or admin's, as you
//! (`PUT …/agents/{handle}/registration`). A folder on this machine is checked against its allowlist first,
//! as its node checks every wake.

use std::io::Write;
use std::path::Path;

use anyhow::{bail, Result};
use serde_json::{json, Value};

use crate::wakes::Allow;

/// Core as the command needs it (a test's own stands in).
pub trait Registry {
    /// `GET /v1/workspaces/{ws}/agents/unregistered`.
    fn unregistered(&self) -> Result<Vec<Value>>;
    /// `PUT /v1/workspaces/{ws}/agents/{handle}/registration`.
    fn register(&self, handle: &str, body: &Value) -> Result<Value>;
}

/// What the command was given.
pub struct Register<'a> {
    pub handles: &'a [String],
    pub machine: Option<&'a str>,
    pub folder: Option<&'a str>,
    /// Register every one listed without asking.
    pub yes: bool,
}

/// One to register: handle, machine, folder.
type Plan = (String, String, String);

fn text(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string)
}

fn line(a: &Value) -> String {
    let h = text(a, "handle").unwrap_or_default();
    let where_ = match (text(a, "machine"), text(a, "folder")) {
        (Some(m), Some(f)) => format!("{m}  {f}"),
        (Some(m), None) => format!("{m}  (folder unknown)"),
        _ => "(where it runs is unknown)".into(),
    };
    let what = if a["session"] == true {
        if a["open"] == true {
            "a named session, open now"
        } else {
            "a named session, closed"
        }
    } else {
        "its own token"
    };
    format!("  @{h:<20} {where_}  ({what})")
}

/// `here`: this machine's name, whose allowlist (`allow_file`) a folder here must pass; `ask` says yes or no.
pub fn register(
    a: &Register,
    core: &dyn Registry,
    here: &str,
    allow_file: &Path,
    ask: &mut dyn FnMut(&str) -> bool,
    out: &mut dyn Write,
) -> Result<()> {
    if (a.machine.is_some() || a.folder.is_some()) && a.handles.len() != 1 {
        bail!("--machine and --folder are for one agent: pointman agents register <handle> --machine M --folder F");
    }
    let listed = core.unregistered()?;
    let mut plan: Vec<Plan> = vec![];
    if a.handles.is_empty() {
        if listed.is_empty() {
            writeln!(out, "Every agent that posts is registered: a mention wakes each where it runs.")?;
            return Ok(());
        }
        writeln!(out, "Agents that post under a name nothing wakes ({}):", listed.len())?;
        for x in &listed {
            writeln!(out, "{}", line(x))?;
        }
        let (known, unknown): (Vec<&Value>, Vec<&Value>) =
            listed.iter().partition(|x| text(x, "machine").is_some() && text(x, "folder").is_some());
        for x in &unknown {
            let h = text(x, "handle").unwrap_or_default();
            writeln!(out, "@{h}: where it runs is unknown, so: pointman agents register {h} --machine M --folder F")?;
        }
        if known.is_empty() {
            return Ok(());
        }
        if !a.yes && !ask(&format!("Register {} where each runs, so a mention wakes it there? [y/N] ", known.len())) {
            writeln!(out, "Nothing registered.")?;
            return Ok(());
        }
        plan.extend(known.iter().map(|x| {
            (
                text(x, "handle").unwrap_or_default(),
                text(x, "machine").unwrap_or_default(),
                text(x, "folder").unwrap_or_default(),
            )
        }));
    } else {
        for h in a.handles {
            let h = h.trim_start_matches('@').to_lowercase();
            let seen = listed.iter().find(|x| text(x, "handle").as_deref() == Some(h.as_str()));
            let machine = a.machine.map(str::to_string).or_else(|| seen.and_then(|x| text(x, "machine")));
            let folder = a.folder.map(str::to_string).or_else(|| seen.and_then(|x| text(x, "folder")));
            match (machine, folder) {
                (Some(m), Some(f)) => plan.push((h, m, f)),
                _ if seen.is_none() && a.machine.is_none() => bail!(
                    "@{h} isn't an agent core lists as unregistered (registered already, or never posted): give \
                     --machine and --folder to register it anyway"
                ),
                _ => bail!("where @{h} runs is unknown: pointman agents register {h} --machine M --folder F"),
            }
        }
    }
    let mut failed = 0;
    for (h, machine, folder) in plan {
        if machine == here {
            // this machine's node would refuse every wake outside its allowlist: say so now
            if let Err(e) = Allow::load(allow_file).and_then(|al| al.check_folder(&folder)) {
                writeln!(out, "@{h} not registered: {e}")?;
                failed += 1;
                continue;
            }
        }
        match core.register(&h, &json!({"machine": machine, "folder": folder})) {
            Ok(_) => writeln!(out, "@{h} registered on {machine} in {folder}: a mention wakes it there.")?,
            Err(e) => {
                writeln!(out, "@{h} not registered: {e:#}")?;
                failed += 1;
            }
        }
    }
    if failed > 0 {
        bail!("{failed} not registered");
    }
    Ok(())
}

/// Core as you, in your workspace.
struct AsPerson {
    core: super::api::Core,
    ws: String,
}

impl Registry for AsPerson {
    fn unregistered(&self) -> Result<Vec<Value>> {
        let v = self.core.get(&format!("/v1/workspaces/{}/agents/unregistered", self.ws))?;
        Ok(v.as_array().cloned().unwrap_or_default())
    }

    fn register(&self, handle: &str, body: &Value) -> Result<Value> {
        let path = format!("/v1/workspaces/{}/agents/{}/registration", self.ws, super::health::encode(handle));
        self.core.call("PUT", &path, Some(body))
    }
}

pub fn register_here(a: &Register) -> Result<()> {
    let board = super::board()?;
    let core = board
        .as_person()
        .map_err(|e| anyhow::anyhow!(e.to_string().replacen("this acts", "registering an agent acts", 1)))?;
    let ws = super::api::workspace(&core)?;
    let allow = match crate::config::env("NODE_ALLOW") {
        Some(p) => crate::config::expand(Path::new(&p)),
        None => crate::wakes::default_allow_file(),
    };
    let mut ask = |prompt: &str| {
        print!("{prompt}");
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).is_ok() && matches!(line.trim().to_lowercase().as_str(), "y" | "yes")
    };
    register(a, &AsPerson { core, ws }, &board.name, &allow, &mut ask, &mut std::io::stdout())
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::path::PathBuf;

    use super::*;

    struct Fake {
        listed: Vec<Value>,
        put: RefCell<Vec<(String, Value)>>,
    }

    impl Registry for Fake {
        fn unregistered(&self) -> Result<Vec<Value>> {
            Ok(self.listed.clone())
        }
        fn register(&self, handle: &str, body: &Value) -> Result<Value> {
            if handle == "taken" {
                bail!("PUT /v1/workspaces/ws_1/agents/taken/registration: 403 only a workspace's owners and admins register an agent");
            }
            self.put.borrow_mut().push((handle.to_string(), body.clone()));
            Ok(json!({}))
        }
    }

    fn scratch(tag: &str) -> (PathBuf, PathBuf) {
        let d = std::env::temp_dir().join(format!("mbn-cli-agents-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("agents/ship")).unwrap();
        let root = d.join("agents").canonicalize().unwrap();
        std::fs::write(d.join("node-allow.toml"), format!("folders = [{:?}]\n", root.to_string_lossy())).unwrap();
        (d.clone(), d.join("node-allow.toml"))
    }

    fn listed(d: &Path) -> Vec<Value> {
        vec![
            json!({"handle": "shipwright", "session": true, "open": false, "machine": "studio",
                   "folder": d.join("agents/ship").to_string_lossy()}),
            json!({"handle": "spark-triage", "session": true, "open": true, "machine": "laptop", "folder": "/Users/j/spark"}),
            json!({"handle": "nightly", "session": false, "open": false, "machine": null, "folder": null}),
        ]
    }

    fn run(a: &Register, fake: &Fake, allow: &Path, answer: bool) -> (Result<()>, String, Vec<String>) {
        let (mut out, mut asked) = (Vec::new(), vec![]);
        let r = register(
            a,
            fake,
            "studio",
            allow,
            &mut |p: &str| {
                asked.push(p.to_string());
                answer
            },
            &mut out,
        );
        (r, String::from_utf8(out).unwrap(), asked)
    }

    #[test]
    fn with_no_handle_it_lists_them_and_asks_first() {
        let (d, allow) = scratch("list");
        let fake = Fake { listed: listed(&d), put: RefCell::default() };
        let none = Register { handles: &[], machine: None, folder: None, yes: false };
        let (r, said, asked) = run(&none, &fake, &allow, false);
        assert!(r.is_ok());
        assert!(said.contains("Agents that post under a name nothing wakes (3):"), "{said}");
        assert!(said.contains("  @spark-triage         laptop  /Users/j/spark  (a named session, open now)"), "{said}");
        assert!(said.contains(
            "@nightly: where it runs is unknown, so: pointman agents register nightly --machine M --folder F"
        ));
        assert_eq!(asked, ["Register 2 where each runs, so a mention wakes it there? [y/N] "]);
        assert!(said.ends_with("Nothing registered.\n") && fake.put.borrow().is_empty());
        // yes: both where they run (spark-triage's folder is another machine's, its node checks it)
        let (r, said, _) = run(&none, &fake, &allow, true);
        assert!(r.is_ok(), "{said}");
        let put = fake.put.borrow();
        assert_eq!(
            put.iter().map(|(h, b)| (h.as_str(), b["machine"].as_str().unwrap())).collect::<Vec<_>>(),
            [("shipwright", "studio"), ("spark-triage", "laptop")]
        );
        assert!(said.contains("@spark-triage registered on laptop in /Users/j/spark: a mention wakes it there."));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn named_ones_and_a_folder_here_this_node_wouldn_t_wake_in() {
        let (d, allow) = scratch("named");
        let fake = Fake { listed: listed(&d), put: RefCell::default() };
        let ship = vec!["@shipwright".to_string()];
        let (r, said, asked) =
            run(&Register { handles: &ship, machine: None, folder: None, yes: false }, &fake, &allow, false);
        assert!(r.is_ok() && asked.is_empty(), "{said}");
        assert_eq!(fake.put.borrow()[0].0, "shipwright");
        // on this machine, outside its allowlist: refused here, never sent
        let night = vec!["nightly".to_string()];
        let (r, said, _) = run(
            &Register { handles: &night, machine: Some("studio"), folder: Some("/tmp"), yes: false },
            &fake,
            &allow,
            false,
        );
        assert!(r.is_err() && said.contains("@nightly not registered: the folder /tmp"), "{said}");
        assert_eq!(fake.put.borrow().len(), 1);
        // where it runs unknown, or not listed at all
        let (r, _, _) =
            run(&Register { handles: &night, machine: None, folder: None, yes: false }, &fake, &allow, false);
        assert!(r.unwrap_err().to_string().contains("where @nightly runs is unknown"));
        let ghost = vec!["ghost".to_string()];
        let (r, _, _) =
            run(&Register { handles: &ghost, machine: None, folder: None, yes: false }, &fake, &allow, false);
        assert!(r.unwrap_err().to_string().contains("isn't an agent core lists as unregistered"));
        // --machine and --folder name one agent
        let two = vec!["a".to_string(), "b".to_string()];
        let (r, _, _) =
            run(&Register { handles: &two, machine: Some("studio"), folder: None, yes: false }, &fake, &allow, false);
        assert!(r.unwrap_err().to_string().starts_with("--machine and --folder are for one agent"));
        // core refuses: said, and the command fails
        let taken = vec!["taken".to_string()];
        let (r, said, _) = run(
            &Register { handles: &taken, machine: Some("laptop"), folder: Some("/x"), yes: false },
            &fake,
            &allow,
            false,
        );
        assert!(r.is_err() && said.contains("@taken not registered: PUT"), "{said}");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn nothing_to_register() {
        let (d, allow) = scratch("none");
        let fake = Fake { listed: vec![], put: RefCell::default() };
        let (r, said, asked) =
            run(&Register { handles: &[], machine: None, folder: None, yes: false }, &fake, &allow, true);
        assert!(r.is_ok() && asked.is_empty());
        assert_eq!(said, "Every agent that posts is registered: a mention wakes each where it runs.\n");
        std::fs::remove_dir_all(&d).ok();
    }
}
