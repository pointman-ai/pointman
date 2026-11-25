//! The command tree as JSON (`pointman cli-tree`, hidden), for tests/cli_mirror.rs to check against the slash
//! commands in docs/dev/commands.json (James, thread 7431 [13755]: "CLI and slash commands must always mirror each
//! other"): each command by its path (`machine`, `core ext`), its verbs, whether it runs in a channel (`--channel`),
//! whether it's hidden (what Claude Code or the node runs, not a person), and whether it's a method's (typed.rs).

use clap::Command;
use serde_json::{json, Value};

pub fn of(cli: &Command) -> Value {
    let mut out = vec![];
    walk(cli, "", &mut out);
    Value::Array(out)
}

fn shown(cmd: &Command) -> impl Iterator<Item = &Command> {
    cmd.get_subcommands().filter(|c| !c.is_hide_set() && c.get_name() != "help")
}

fn walk(cmd: &Command, path: &str, out: &mut Vec<Value>) {
    for sub in cmd.get_subcommands().filter(|c| c.get_name() != "help") {
        let p = if path.is_empty() { sub.get_name().to_string() } else { format!("{path} {}", sub.get_name()) };
        let typed = !path.is_empty() && super::typed::is_method(path, sub.get_name());
        out.push(json!({"path": p, "verbs": verbs(sub), "channel": channel(sub, &p), "hidden": sub.is_hide_set(),
                        "typed": typed}));
        walk(sub, &p, out);
    }
}

/// Its subcommands, else the choices of its first positional that has some (`health show|check|fix`, `agent <name>
/// add|remove|notes|profile`).
fn verbs(cmd: &Command) -> Vec<String> {
    let subs: Vec<String> = shown(cmd).map(|c| c.get_name().to_string()).collect();
    if !subs.is_empty() {
        return subs;
    }
    let choices = cmd.get_positionals().map(|a| a.get_possible_values()).find(|v| !v.is_empty()).unwrap_or_default();
    choices.iter().filter(|v| !v.is_hide_set()).map(|v| v.get_name().to_string()).collect()
}

/// It needs `--channel` (an optional one, `secrets add --channel`, isn't running in one), or each of its own verbs
/// does: a method's (`github get`, typed.rs) is the API's, and runs in no channel of its own.
fn channel(cmd: &Command, path: &str) -> bool {
    let subs: Vec<&Command> = shown(cmd).filter(|s| !super::typed::is_method(path, s.get_name())).collect();
    cmd.get_arguments().any(|a| a.get_long() == Some("channel") && a.is_required_set())
        || (!subs.is_empty() && subs.iter().all(|s| channel(s, &format!("{path} {}", s.get_name()))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::{Arg, Command};

    #[test]
    fn paths_verbs_and_channels() {
        let cli = Command::new("pointman")
            .subcommand(
                Command::new("github")
                    .subcommand(Command::new("watch").arg(Arg::new("channel").long("channel").required(true)))
                    .subcommand(Command::new("watching").arg(Arg::new("channel").long("channel").required(true))),
            )
            .subcommand(Command::new("health").arg(Arg::new("action").value_parser(["show", "check"])))
            .subcommand(Command::new("core").subcommand(Command::new("ext").subcommand(Command::new("list"))))
            .subcommand(Command::new("mcp").hide(true));
        let t = of(&cli);
        let paths: Vec<&str> = t.as_array().unwrap().iter().map(|e| e["path"].as_str().unwrap()).collect();
        assert_eq!(
            paths,
            ["github", "github watch", "github watching", "health", "core", "core ext", "core ext list", "mcp"]
        );
        assert_eq!(
            t[0],
            json!({"path": "github", "verbs": ["watch", "watching"], "channel": true, "hidden": false, "typed": false})
        );
        assert_eq!(
            t[3],
            json!({"path": "health", "verbs": ["show", "check"], "channel": false, "hidden": false, "typed": false})
        );
        assert_eq!(t[5]["verbs"], json!(["list"]));
        assert_eq!(t[7]["hidden"], true);
    }
}
