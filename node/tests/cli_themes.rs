//! `pointman themes list | new | check` (MB-382, docs/dev/themes.md): the real binary, with HOME and
//! XDG_CONFIG_HOME in a scratch folder, so nobody's real themes are read or written. No core: the node
//! sends the folder's files (tests/themes.rs).

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

const MINE: &str = include_str!("../../tests/fixtures/themes/mine.toml");

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("pm-cli-themes-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("home/.config/pointman/themes")).unwrap();
    d
}

fn pointman(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pointman"))
        .args(args)
        .env("HOME", dir.join("home"))
        .env("XDG_CONFIG_HOME", dir.join("home/.config"))
        .env_remove("POINTMAN_TOKEN")
        .output()
        .unwrap()
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// The repo's built-in themes, which this build has in it.
fn builtins() -> Vec<String> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../themes");
    let mut ids: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.strip_suffix(".toml").map(str::to_string))
        .filter(|id| id != "schema")
        .collect();
    ids.sort();
    ids
}

#[test]
fn list_shows_the_built_in_ones_and_yours_with_what_is_wrong() {
    let d = scratch("list");
    let folder = d.join("home/.config/pointman/themes");
    std::fs::write(folder.join("mine.toml"), MINE).unwrap();
    std::fs::write(folder.join("broken.toml"), MINE.replace("id = \"mine\"", "id = \"broken\"").replace("dark", "dim"))
        .unwrap();
    std::fs::write(folder.join("Odd Name.toml"), MINE).unwrap();
    let out = pointman(&d, &["themes", "list"]);
    let said = text(&out.stdout);
    assert!(out.status.success(), "{said}{}", text(&out.stderr));
    assert!(said.contains(&format!("Built in ({})", builtins().len())), "{said}");
    assert!(said.contains(&format!("Yours, in {} (2)", folder.display())), "{said}");
    assert!(said.lines().any(|l| l.split_whitespace().collect::<Vec<_>>() == ["mine", "Mine", "dark"]), "{said}");
    assert!(said.contains("broken                 not a theme: line 8: theme.scheme: is one of light, dark"), "{said}");
    assert!(said.contains("Odd Name.toml          not a theme's name"), "{said}");

    let out = pointman(&d, &["themes", "list", "--json"]);
    let all: Vec<Value> = serde_json::from_slice(&out.stdout).unwrap();
    let ids: Vec<(String, bool)> =
        all.iter().map(|t| (t["id"].as_str().unwrap().to_string(), t["builtin"].as_bool().unwrap())).collect();
    let mut want: Vec<(String, bool)> = builtins().into_iter().map(|i| (i, true)).collect();
    want.extend([("broken".to_string(), false), ("mine".to_string(), false)]);
    assert_eq!(ids, want);
    let broken = all.iter().find(|t| t["id"] == "broken").unwrap();
    assert_eq!(broken["problems"][0]["path"], "theme.scheme");
    assert_eq!(broken["problems"][0]["line"], 8);
}

#[test]
fn new_copies_a_theme_under_its_own_id() {
    let d = scratch("new");
    let folder = d.join("home/.config/pointman/themes");
    std::fs::write(folder.join("mine.toml"), MINE).unwrap();
    let out = pointman(&d, &["themes", "new", "my-copy", "--from", "mine"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let made = std::fs::read_to_string(folder.join("my-copy.toml")).unwrap();
    assert!(made.contains("id = \"my-copy\"\nname = \"My copy\"\n") && made.contains("[[scene.layer]]"), "{made}");
    assert!(text(&out.stdout).contains("Made ") && text(&out.stdout).contains("from mine"));
    assert!(pointman(&d, &["themes", "check", folder.join("my-copy.toml").to_str().unwrap()]).status.success());

    // one of yours already, unless --force
    let again = pointman(&d, &["themes", "new", "my-copy", "--from", "mine"]);
    assert!(!again.status.success() && text(&again.stderr).contains("you have a theme called my-copy already"));
    assert!(pointman(&d, &["themes", "new", "my-copy", "--from", "mine", "--force"]).status.success());
    // no such theme, an id that isn't one
    let none = pointman(&d, &["themes", "new", "other", "--from", "nope"]);
    assert!(!none.status.success() && text(&none.stderr).contains("no theme called nope"), "{}", text(&none.stderr));
    let bad = pointman(&d, &["themes", "new", "Not An Id", "--from", "mine"]);
    assert!(!bad.status.success() && text(&bad.stderr).contains("isn't an id"));

    match builtins().first() {
        // a built-in's id is taken; with no --from, the first built-in is copied
        Some(first) => {
            let taken = pointman(&d, &["themes", "new", first, "--from", "mine"]);
            assert!(!taken.status.success() && text(&taken.stderr).contains("is a built-in theme's id"));
            let out = pointman(&d, &["themes", "new", "from-built-in"]);
            assert!(out.status.success(), "{}", text(&out.stderr));
            let made = std::fs::read_to_string(folder.join("from-built-in.toml")).unwrap();
            assert!(made.contains("id = \"from-built-in\""));
        }
        None => {
            let out = pointman(&d, &["themes", "new", "from-built-in"]);
            assert!(!out.status.success() && text(&out.stderr).contains("no built-in themes"));
        }
    }
}

#[test]
fn check_names_each_problem_with_its_line() {
    let d = scratch("check");
    let good = d.join("mine.toml");
    std::fs::write(&good, MINE).unwrap();
    let out = pointman(&d, &["themes", "check", good.to_str().unwrap()]);
    assert!(out.status.success(), "{}", text(&out.stdout));
    assert!(text(&out.stdout).contains("ok  ") && text(&out.stdout).contains("Mine (dark)"));

    let bad = d.join("bad.toml");
    std::fs::write(
        &bad,
        MINE.replace("id = \"mine\"", "id = \"bad\"")
            .replace("accent = \"#FF2E97\"", "accent = \"#FF2E9\"")
            .replace("count = 80", "count = 80.5"),
    )
    .unwrap();
    let misnamed = d.join("other.toml");
    std::fs::write(&misnamed, MINE).unwrap();
    let out =
        pointman(&d, &["themes", "check", good.to_str().unwrap(), bad.to_str().unwrap(), misnamed.to_str().unwrap()]);
    let said = text(&out.stdout);
    assert!(!out.status.success());
    assert!(said.contains(&format!("{}:19: hues.accent: is a colour", bad.display())), "{said}");
    assert!(
        said.contains(&format!("{}:60: scene.layer[1].count: is a whole number, not 80.5", bad.display())),
        "{said}"
    );
    assert!(said.contains(&format!("{}:5: theme.id: is 'mine', but this is 'other'", misnamed.display())), "{said}");
    assert!(text(&out.stderr).contains("2 of 3 file(s) aren't themes"), "{}", text(&out.stderr));

    // beside a schema.toml (the repo's themes/): that schema's keys, as a built-in
    let repo = d.join("themes");
    std::fs::create_dir_all(&repo).unwrap();
    let schema = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../themes/schema.toml")).unwrap();
    std::fs::write(
        repo.join("schema.toml"),
        schema.replace("[hues]\n", "[hues]\nkeys.glitter = { type = \"color\" }\n"),
    )
    .unwrap();
    let shiny = MINE.replace("alert = \"system.red\"", "alert = \"system.red\"\nglitter = \"#FFFFFF\"");
    std::fs::write(repo.join("mine.toml"), &shiny).unwrap();
    std::fs::write(d.join("mine.toml"), &shiny).unwrap();
    assert!(pointman(&d, &["themes", "check", repo.join("mine.toml").to_str().unwrap()]).status.success());
    let out = pointman(&d, &["themes", "check", d.join("mine.toml").to_str().unwrap()]);
    assert!(!out.status.success() && text(&out.stdout).contains("hues.glitter: isn't a key of [hues]"));
}
