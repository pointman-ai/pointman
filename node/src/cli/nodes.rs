//! Which nodes a command acts on (James, thread 6914 [9855], [9856]): `--nodes mac-m4,nixos`, `--nodes all` for
//! every node in the workspace, or neither for this machine's own. Each node gets its own line: one that's offline
//! or that core doesn't know says so, and the rest go on.

use std::io::Write;
use std::time::Duration;

use anyhow::{bail, Result};
use serde_json::Value;

/// `--nodes all`: every node in the workspace, so no node is called that.
pub const ALL: &str = "all";

/// `--nodes`, as clap gives it.
#[derive(clap::Args, Debug, Default, Clone)]
pub struct NodesArg {
    /// Which nodes, comma-separated, or `all` for every one in the workspace [default: this machine's]
    #[arg(long, value_delimiter = ',', value_name = "NODE,…|all")]
    pub nodes: Vec<String>,
}

/// What `--nodes` asked for.
#[derive(Debug, PartialEq, Clone)]
pub enum Pick {
    /// Nothing: this machine's node.
    Here,
    Named(Vec<String>),
    All,
}

pub fn pick(nodes: &[String]) -> Result<Pick> {
    let mut names: Vec<String> = Vec::new();
    for n in nodes.iter().map(|n| n.trim()).filter(|n| !n.is_empty()) {
        if !names.iter().any(|x| x == n) {
            names.push(n.to_string());
        }
    }
    if names.is_empty() {
        return Ok(Pick::Here);
    }
    if names.iter().any(|n| n == ALL) {
        if names.len() > 1 {
            bail!("--nodes all is every node: give it on its own");
        }
        return Ok(Pick::All);
    }
    Ok(Pick::Named(names))
}

/// `--nodes` where none means every node (James, thread 10562 [10776]): `add`, `remove`, `list`, `sign-in`.
pub fn pick_all(nodes: &[String]) -> Result<Pick> {
    Ok(match pick(nodes)? {
        Pick::Here => Pick::All,
        p => p,
    })
}

impl Pick {
    /// Only this machine's node, whether or not it was named.
    pub fn only_here(&self, here: &str) -> bool {
        match self {
            Pick::Here => true,
            Pick::Named(n) => n.len() == 1 && n[0] == here,
            Pick::All => false,
        }
    }
}

/// One node a command acts on.
#[derive(Debug, PartialEq, Clone)]
pub struct Node {
    pub name: String,
    /// This machine's node: done here, not by a job.
    pub here: bool,
    pub reach: Reach,
}

#[derive(Debug, PartialEq, Clone)]
pub enum Reach {
    Online,
    Offline,
    /// Core lists no node by that name.
    Unknown,
}

/// The nodes picked, as core lists the workspace's (NodeService.ListNodes' `nodes`), in the order asked, or core's
/// for `all`. This machine's node is reached from here whatever core says of it.
pub fn targets(pick: &Pick, here: &str, listed: &[Value]) -> Vec<Node> {
    let names: Vec<String> = match pick {
        Pick::Here => vec![here.to_string()],
        Pick::Named(names) => names.clone(),
        Pick::All => {
            let mut names: Vec<String> = Vec::new();
            for n in listed.iter().filter_map(|n| n["name"].as_str()) {
                if !names.iter().any(|x| x == n) {
                    names.push(n.to_string());
                }
            }
            names
        }
    };
    names
        .into_iter()
        .map(|name| {
            let here = name == here;
            let named = |n: &&Value| n["name"] == name.as_str() || n["machine"]["value"] == name.as_str();
            let reach = match listed.iter().find(named) {
                _ if here => Reach::Online,
                None => Reach::Unknown,
                Some(n) if n["online"] == true => Reach::Online,
                Some(_) => Reach::Offline,
            };
            Node { name, here, reach }
        })
        .collect()
}

impl Node {
    /// Its line when nothing can be sent to it; None when it can be.
    pub fn unreachable(&self) -> Option<String> {
        match self.reach {
            Reach::Online => None,
            Reach::Offline => Some(format!("{}: offline, so nothing was sent", self.name)),
            Reach::Unknown => {
                Some(format!("{}: core knows no node called that (pointman status --nodes all)", self.name))
            }
        }
    }
}

/// A job sent to a node, and what it's doing ("adding spacesheep").
pub struct Sent {
    pub node: String,
    pub doing: String,
    pub job: String,
}

/// Follows jobs sent to nodes (`get`: JobService.GetJob's `job`) until each is done, failed or cancelled, or `wait`
/// passes: a line each, as each ends, but with `done` a node whose job is done goes there instead (for one line
/// after). How many didn't go well (failed, cancelled, or still going).
pub fn follow(
    sent: Vec<Sent>,
    get: &mut dyn FnMut(&str) -> Result<Value>,
    wait: Duration,
    tick: Duration,
    sleep: &mut dyn FnMut(Duration),
    out: &mut dyn Write,
    mut done: Option<&mut Vec<String>>,
) -> Result<usize> {
    let mut left = sent;
    let mut bad = 0;
    let rounds = (wait.as_millis() / tick.as_millis().max(1)).max(1);
    for round in 0..=rounds {
        let mut going = Vec::new();
        for s in left {
            let got = match get(&s.job) {
                Ok(v) => v,
                Err(e) => {
                    writeln!(out, "{}: {} ({}), but core didn't say how it went: {e:#}", s.node, s.doing, s.job)?;
                    bad += 1;
                    continue;
                }
            };
            let said = got["message"].as_str().filter(|m| !m.is_empty());
            match got["state"].as_str().unwrap_or_default() {
                "STATE_DONE" => match done.as_deref_mut() {
                    Some(nodes) => nodes.push(s.node),
                    None => writeln!(
                        out,
                        "{}: {}",
                        s.node,
                        said.map_or_else(|| format!("{}: done", s.doing), str::to_string)
                    )?,
                },
                "STATE_FAILED" => {
                    writeln!(out, "{}: {} failed: {}", s.node, s.doing, said.unwrap_or("it didn't say why"))?;
                    bad += 1;
                }
                "STATE_CANCELLED" => {
                    writeln!(out, "{}: {} was cancelled", s.node, s.doing)?;
                    bad += 1;
                }
                _ => going.push(s),
            }
        }
        left = going;
        if left.is_empty() {
            break;
        }
        if round < rounds {
            sleep(tick);
        }
    }
    for s in &left {
        writeln!(
            out,
            "{}: still {} after {} s ({}): pointman list --nodes {} shows it once it's done",
            s.node,
            s.doing,
            wait.as_secs(),
            s.job,
            s.node
        )?;
    }
    Ok(bad + left.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn v(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn nodes_are_named_listed_or_all() {
        assert_eq!(pick(&[]).unwrap(), Pick::Here);
        assert_eq!(pick(&v(&["", " "])).unwrap(), Pick::Here);
        assert_eq!(pick(&v(&["mac-m4", " nixos", "mac-m4"])).unwrap(), Pick::Named(v(&["mac-m4", "nixos"])));
        assert_eq!(pick(&v(&["all"])).unwrap(), Pick::All);
        assert_eq!(
            pick(&v(&["all", "nixos"])).unwrap_err().to_string(),
            "--nodes all is every node: give it on its own"
        );
        assert!(Pick::Named(v(&["mac-m4"])).only_here("mac-m4") && Pick::Here.only_here("mac-m4"));
        assert!(!Pick::Named(v(&["mac-m4", "nixos"])).only_here("mac-m4") && !Pick::All.only_here("mac-m4"));

        let listed = vec![
            json!({"name": "mac-m4", "machine": {"value": "mac-m4"}, "online": true}),
            json!({"name": "nixos", "machine": {"value": "nixos"}}),
            json!({"name": "box", "machine": {"value": "studio"}, "online": true}),
        ];
        let got = targets(&Pick::All, "mac-m4", &listed);
        let names: Vec<&str> = got.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["mac-m4", "nixos", "box"]);
        assert_eq!((got[0].here, &got[0].reach), (true, &Reach::Online));
        assert_eq!(got[1].unreachable().unwrap(), "nixos: offline, so nothing was sent");
        assert_eq!(got[2].unreachable(), None);
        let got = targets(&Pick::Named(v(&["laptop", "studio"])), "mac-m4", &listed);
        assert_eq!(
            got[0].unreachable().unwrap(),
            "laptop: core knows no node called that (pointman status --nodes all)"
        );
        assert!(!got[1].here);
        // this machine's own, whatever core's list says of it
        let got = targets(&Pick::Here, "mac-m4", &[]);
        assert_eq!(got, [Node { name: "mac-m4".into(), here: true, reach: Reach::Online }]);
    }

    #[test]
    fn each_node_says_how_it_went() {
        let sent =
            |node: &str, job: &str| Sent { node: node.into(), doing: "adding spacesheep".into(), job: job.into() };
        let jobs =
            || vec![sent("nixos", "job_1"), sent("studio", "job_2"), sent("laptop", "job_3"), sent("old", "job_4")];
        let answer = |job: &str, asked: u32| match (job, asked) {
            ("job_1", _) => json!({"state": "STATE_DONE", "message": "spacesheep 0.2.0 is running"}),
            ("job_2", n) if n < 5 => json!({"state": "STATE_RUNNING"}),
            ("job_2", _) => json!({"state": "STATE_FAILED", "message": "core has no spacesheep for linux-arm64"}),
            ("job_3", _) => json!({"state": "STATE_QUEUED"}),
            _ => json!({"state": "STATE_CANCELLED"}),
        };
        let mut asked = 0;
        let mut get = |job: &str| -> Result<Value> {
            asked += 1;
            Ok(answer(job, asked))
        };
        let mut slept = Duration::ZERO;
        let mut out = Vec::new();
        let tick = Duration::from_secs(1);
        let bad = follow(jobs(), &mut get, Duration::from_secs(5), tick, &mut |d| slept += d, &mut out, None).unwrap();
        assert_eq!(bad, 3);
        assert_eq!(slept, Duration::from_secs(5));
        let said =
            "old: adding spacesheep was cancelled\nstudio: adding spacesheep failed: core has no spacesheep for \
                    linux-arm64\nlaptop: still adding spacesheep after 5 s (job_3): pointman list --nodes laptop shows \
                    it once it's done\n";
        assert_eq!(String::from_utf8(out).unwrap(), format!("nixos: spacesheep 0.2.0 is running\n{said}"));
        // the nodes that took it, for one line after (`pointman add`'s): only the others say how they went
        let mut asked = 0;
        let mut get = |job: &str| -> Result<Value> {
            asked += 1;
            Ok(answer(job, asked))
        };
        let (mut out, mut done) = (Vec::new(), Vec::new());
        let bad =
            follow(jobs(), &mut get, Duration::from_secs(5), tick, &mut |_| {}, &mut out, Some(&mut done)).unwrap();
        assert_eq!((bad, done), (3, vec!["nixos".to_string()]));
        assert_eq!(String::from_utf8(out).unwrap(), said);
    }
}
