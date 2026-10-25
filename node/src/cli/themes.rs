//! `pointman themes new | check` (MB-382; docs/dev/themes.md): the built-in themes, built into this binary from the
//! repo's themes/, and yours in `~/.config/pointman/themes/`, which the node keeps in step with core so every device
//! of yours has them (themes.rs). `pointman themes list`, from the .proto files, lists yours as core has them.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Result};
use clap::{Args, Subcommand};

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
    /// A theme of yours to edit: a copy of another (built-in or yours) in your folder, under its own id
    New {
        /// Its id, and its file's name: a-z, 0-9 and -, starting with a letter
        id: String,
        #[arg(long, value_name = "THEME", help = from_help())]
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
        ThemesCmd::New { id, from, force } => new(&themes::folder(), &id, from.as_deref(), force),
        ThemesCmd::Check { files } => check(&files),
    }
}

/// The built-in themes' ids, as this build has them.
fn builtin_ids() -> String {
    themes::BUILTIN.iter().map(|(id, _)| *id).collect::<Vec<_>>().join(", ")
}

/// `--from`'s help: what it copies, the built-in ones named.
fn from_help() -> String {
    format!("The theme to copy: one of yours, or built in ({}) [default: the first built-in]", builtin_ids())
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
        None => std::fs::read_to_string(dir.join(format!("{from}.toml"))).map_err(|_| {
            anyhow!(
                "no theme called {from}: the built-in ones are {}, and yours are in {}",
                builtin_ids(),
                dir.display()
            )
        })?,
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
