//! `pointman themes list | new | check` (MB-382; docs/dev/themes.md): the built-in themes, built into this
//! binary from the repo's themes/, and yours in `~/.config/pointman/themes/`, which the node keeps in step
//! with core so every device of yours has them (themes.rs).

use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Result};
use clap::{Args, Subcommand};
use serde_json::{json, Value};

use crate::appconfig;
use crate::themes::{self, Problem, Schema};

#[derive(Args)]
#[command(
    after_help = "Yours are in ~/.config/pointman/themes/, one <id>.toml each: the node sends each save to core, \
                        and your apps show them in Settings › Theme. The format: docs/dev/themes.md"
)]
pub struct ThemesArgs {
    #[command(subcommand)]
    pub cmd: ThemesCmd,
}

#[derive(Subcommand)]
pub enum ThemesCmd {
    /// The built-in themes and yours, with what's wrong with any of yours
    List {
        /// As JSON
        #[arg(long)]
        json: bool,
    },
    /// A theme of yours to edit: a copy of another (built-in or yours) in your folder, under its own id
    New {
        /// Its id, and its file's name: a-z, 0-9 and -, starting with a letter
        id: String,
        /// The theme to copy [default: the first built-in]
        #[arg(long, value_name = "THEME")]
        from: Option<String>,
        /// Replace one of yours with this id
        #[arg(long)]
        force: bool,
    },
    /// Check theme files: every problem, with its key and line. A file beside a schema.toml (the repo's
    /// themes/) is checked against that schema, as a built-in
    Check {
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
}

pub fn run(a: ThemesArgs) -> Result<()> {
    match a.cmd {
        ThemesCmd::List { json } => list(&themes::folder(), json),
        ThemesCmd::New { id, from, force } => new(&themes::folder(), &id, from.as_deref(), force),
        ThemesCmd::Check { files } => check(&files),
    }
}

/// One theme as the list shows it.
struct Row {
    id: String,
    name: String,
    scheme: String,
    family: String,
    builtin: bool,
    problems: Vec<Problem>,
}

fn row(id: &str, text: &str, builtin: bool) -> Row {
    let schema = Schema::builtin();
    let problems = if builtin { themes::check(text, schema).1 } else { themes::check_theme(id, text, schema) };
    let doc = themes::parse(text).ok().unwrap_or_default();
    let said = |k: &str| doc.get("theme").and_then(|t| t[k].as_str()).unwrap_or_default().to_string();
    Row { id: id.into(), name: said("name"), scheme: said("scheme"), family: said("family"), builtin, problems }
}

fn list(dir: &Path, as_json: bool) -> Result<()> {
    let builtins: Vec<Row> = themes::BUILTIN.iter().map(|(id, text)| row(id, text, true)).collect();
    let folder = themes::read_folder(dir).map_err(anyhow::Error::msg)?;
    let yours: Vec<Row> = folder.files.iter().map(|(id, text)| row(id, text, false)).collect();
    if as_json {
        let out: Vec<Value> = builtins
            .iter()
            .chain(&yours)
            .map(|r| {
                json!({"id": r.id, "name": r.name, "scheme": r.scheme, "family": r.family, "builtin": r.builtin,
                       "problems": r.problems.iter().map(|p| json!({"path": p.path, "line": p.line, "message": p.message}))
                                             .collect::<Vec<_>>()})
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }
    let line = |r: &Row| {
        let family = if r.family.is_empty() { String::new() } else { format!("  ({})", r.family) };
        match r.problems.first() {
            None => format!("  {:<22} {:<24} {:<5}{family}", r.id, r.name, r.scheme),
            Some(p) => {
                let more =
                    if r.problems.len() > 1 { format!(" (and {} more)", r.problems.len() - 1) } else { String::new() };
                format!("  {:<22} not a theme: {p}{more}", r.id)
            }
        }
    };
    println!("Built in ({})", builtins.len());
    for r in &builtins {
        println!("{}", line(r));
    }
    println!("\nYours, in {} ({})", dir.display(), yours.len());
    if yours.is_empty() {
        println!("  none yet: `pointman themes new <id> --from <theme>` makes one");
    }
    for r in &yours {
        println!("{}", line(r));
    }
    for (id, why) in &folder.unreadable {
        println!("  {id:<22} {id}.toml {why}: left be");
    }
    for name in themes::misnamed(dir) {
        println!("  {name:<22} not a theme's name (a-z, 0-9 and -, starting with a letter): left be");
    }
    Ok(())
}

/// "my-outrun" as a name: "My outrun", at most 24 characters.
fn name_for(id: &str) -> String {
    let words = id.replace('-', " ");
    let mut c = words.chars();
    let name: String = c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default();
    name.chars().take(24).collect::<String>().trim_end().to_string()
}

/// `text` with its `[theme]` id and name changed, the rest as it was (comments too).
fn renamed(text: &str, id: &str) -> Result<String> {
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e| anyhow!("isn't TOML: {e}"))?;
    let theme = doc.get_mut("theme").and_then(|t| t.as_table_like_mut()).ok_or_else(|| anyhow!("it has no [theme]"))?;
    let keep = |old: Option<&toml_edit::Item>, new: &str| {
        let mut v = toml_edit::Value::from(new);
        if let Some(d) = old.and_then(|o| o.as_value()).map(|o| o.decor().clone()) {
            *v.decor_mut() = d;
        }
        toml_edit::Item::Value(v)
    };
    let item = keep(theme.get("id"), id);
    theme.insert("id", item);
    let item = keep(theme.get("name"), &name_for(id));
    theme.insert("name", item);
    Ok(doc.to_string())
}

fn new(dir: &Path, id: &str, from: Option<&str>, force: bool) -> Result<()> {
    if !themes::is_id(id) {
        bail!("'{id}' isn't an id: a-z, 0-9 and -, 2 to 32, starting with a letter");
    }
    if themes::builtin(id).is_some() {
        bail!("{id} is a built-in theme's id: yours need their own, like `pointman themes new my-{id} --from {id}`");
    }
    let file = dir.join(format!("{id}.toml"));
    if file.exists() && !force {
        bail!("you have a theme called {id} already: {} (--force replaces it)", file.display());
    }
    let first = || {
        let mut all: Vec<(i64, &str)> = themes::BUILTIN
            .iter()
            .map(|(i, t)| {
                let doc = themes::parse(t).ok().unwrap_or_default();
                (doc.get("theme").and_then(|t| t["order"].as_i64()).unwrap_or(100), *i)
            })
            .collect();
        all.sort();
        all.first().map(|(_, i)| i.to_string())
    };
    let from = match from {
        Some(f) => f.trim_end_matches(".toml").to_string(),
        None => first().ok_or_else(|| anyhow!("this build has no built-in themes: say which with --from"))?,
    };
    let source = match themes::builtin(&from) {
        Some(t) => t.to_string(),
        None => std::fs::read_to_string(dir.join(format!("{from}.toml")))
            .map_err(|_| anyhow!("no theme called {from}: `pointman themes list` lists them"))?,
    };
    let text = renamed(&source, id).map_err(|e| anyhow!("{from} can't be copied: {e}"))?;
    let problems = themes::check_theme(id, &text, Schema::builtin());
    if let Some(p) = problems.first() {
        bail!("{from} isn't a theme to copy: {p}");
    }
    appconfig::write(&file, &text).map_err(anyhow::Error::msg)?;
    println!("Made {} from {from}.", file.display());
    println!("Edit it: the node sends each save to core, and your apps show it in Settings › Theme.");
    Ok(())
}

fn check(files: &[PathBuf]) -> Result<()> {
    let mut bad = 0;
    for f in files {
        let text = std::fs::read_to_string(f).map_err(|e| anyhow!("{}: {e}", f.display()))?;
        let id = f.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let beside = f.parent().map(|d| d.join("schema.toml")).filter(|s| s.is_file() && s.as_path() != f.as_path());
        let problems = match &beside {
            // a built-in, in the repo's themes/: its schema, its own id
            Some(schema) => {
                let schema = Schema::parse(&std::fs::read_to_string(schema)?).map_err(anyhow::Error::msg)?;
                let (doc, mut problems) = themes::check(&text, &schema);
                let said = doc.as_ref().and_then(|d| d.get("theme")).and_then(|t| t["id"].as_str()).map(str::to_string);
                if problems.is_empty() && said.as_deref() != Some(id.as_str()) {
                    problems.push(Problem {
                        path: "theme.id".into(),
                        message: format!(
                            "is '{}', but the file is {id}.toml: a theme's id is its file's name",
                            said.unwrap_or_default()
                        ),
                        line: None,
                    });
                }
                problems
            }
            None => themes::check_theme(&id, &text, Schema::builtin()),
        };
        if problems.is_empty() {
            let doc = themes::parse(&text).ok().unwrap_or_default();
            let said = |k: &str| doc.get("theme").and_then(|t| t[k].as_str()).unwrap_or_default().to_string();
            println!("ok  {}: {} ({})", f.display(), said("name"), said("scheme"));
            continue;
        }
        bad += 1;
        for p in problems {
            let at = p.line.map(|n| format!(":{n}")).unwrap_or_default();
            let what = if p.path.is_empty() { p.message } else { format!("{}: {}", p.path, p.message) };
            println!("{}{at}: {what}", f.display());
        }
    }
    if bad > 0 {
        bail!("{bad} of {} file(s) aren't themes", files.len());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINE: &str = include_str!("../../../tests/fixtures/themes/mine.toml");

    #[test]
    fn a_copy_gets_its_own_id_and_name_and_keeps_the_rest() {
        assert_eq!(name_for("my-outrun"), "My outrun");
        assert_eq!(name_for("a-very-long-theme-name-that-goes-on"), "A very long theme name t");
        let text = renamed(MINE, "my-copy").unwrap();
        assert!(text.contains("id = \"my-copy\"\nname = \"My copy\"\n"), "{text}");
        assert!(text.starts_with("# A theme of someone's own"), "comments stay");
        assert_eq!(text.replace("id = \"my-copy\"\nname = \"My copy\"", "id = \"mine\"\nname = \"Mine\""), MINE);
        assert!(themes::check_theme("my-copy", &text, Schema::builtin()).is_empty());
    }
}
