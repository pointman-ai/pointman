//! `pointman agents export <name> [folder]` (AP2, MB-400; the design doc in thread 7431, "Save a live agent as a
//! profile"): an agent as the repo of an agent profile, to change and release as `pointman-<id>`. Its extension.toml
//! has `[agent]` from the agent's settings in core (harness, model, resident, behaviours and MCP servers as
//! dependencies, permission rules), then its face, an AGENT.md persona to write, a README and an MIT licence: the
//! layout of every profile repo (approf, thread 7431 [13369]). `sdk/agent-template` is the same files for no agent in
//! particular, which `pointman-ai/pointman-agent-template` publishes. Reading the agent's settings acts as you (one
//! card); its face and the workspace's MCP servers are read as this machine.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

use super::api::{self, Card};

/// What an exported profile is made from: the agent as core has it.
#[derive(Debug, Clone, Default)]
pub struct Agent {
    pub handle: String,
    pub name: String,
    pub description: String,
    pub harness: String,
    pub model: Option<String>,
    pub resident: bool,
    /// Its folder where it runs now, said beside `folder` (which stays the default).
    pub folder: Option<String>,
    /// Behaviours granted it, by extension id.
    pub behaviors: Vec<String>,
    /// The workspace's MCP servers it has, by name.
    pub servers: Vec<String>,
    /// claude.ai connectors granted it (`claude.ai Gmail`).
    pub connectors: Vec<String>,
    pub rules: Vec<String>,
}

/// How the repo is named and published.
#[derive(Debug, Clone)]
pub struct Repo {
    pub id: String,
    pub publisher: String,
    /// The face's file name and bytes, when it has one.
    pub avatar: Option<(String, Vec<u8>)>,
    /// (year, month, day), for the first comment and the licence.
    pub today: (i64, u32, u32),
    /// The template repo's own: for no agent in particular.
    pub template: bool,
}

/// What `--publisher` is when it isn't given: a GitHub account's name to replace.
pub const NO_PUBLISHER: &str = "your-github-account";

/// The id a profile from `handle` takes: its letters, digits and `_` (a handle's `-` is `_`).
pub fn id_for(handle: &str) -> Option<String> {
    let id: String = handle.trim_start_matches('@').to_lowercase().replace('-', "_");
    let mut chars = id.chars();
    let ok = (2..=32).contains(&id.len())
        && chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    ok.then_some(id)
}

/// An extension's id, as core's manifest takes them: what a dependency can name.
fn extension_id(name: &str) -> bool {
    id_for(name).as_deref() == Some(name)
}

/// The profile's files, path in the repo and contents: extension.toml, AGENT.md, README.md, LICENSE and its face.
pub fn files(a: &Agent, r: &Repo) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = vec![
        (PathBuf::from("extension.toml"), manifest(a, r).into_bytes()),
        (PathBuf::from("AGENT.md"), persona(a).into_bytes()),
        (PathBuf::from("README.md"), readme(a, r).into_bytes()),
        (PathBuf::from("LICENSE"), licence(r).into_bytes()),
    ];
    if let Some((name, bytes)) = &r.avatar {
        out.push((PathBuf::from(name), bytes.clone()));
    }
    out
}

/// A TOML string, quoted and escaped.
fn q(s: &str) -> String {
    toml::Value::String(s.to_string()).to_string()
}

/// `s` in at most `max` characters: whole sentences if they fit, else whole words and "…".
fn within(s: &str, max: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= max {
        return s;
    }
    let cut: String = s.chars().take(max).collect();
    if let Some(end) = cut.rfind(". ").filter(|e| *e > max / 3) {
        return cut[..=end].to_string();
    }
    let words = cut.rsplit_once(' ').map_or(cut.as_str(), |(w, _)| w);
    format!("{}…", words.trim_end_matches([',', ';', ':']))
}

/// Its first sentence, for `summary`.
fn first_sentence(s: &str) -> String {
    let s = within(s, 200);
    match s.find(". ") {
        Some(end) => s[..=end].to_string(),
        None => s,
    }
}

fn manifest(a: &Agent, r: &Repo) -> String {
    let (y, m, d) = r.today;
    let mut t = String::new();
    let h = &a.handle;
    if r.template {
        let _ =
            writeln!(t, "# An agent profile: give it an id and a name (and its repo pointman-<id>), set publisher to");
        let _ =
            writeln!(t, "# your GitHub account, write AGENT.md, then release it as README.md says. `pointman agents");
        let _ = writeln!(t, "# export <name>` writes one like it from an agent you have.");
    } else {
        let _ = writeln!(
            t,
            "# @{h} as an agent profile, written by `pointman agents export {h}` on {y}-{m:02}-{d:02} from its settings."
        );
        let _ = writeln!(t, "# Write AGENT.md, check each line here, then release it as README.md says.");
    }
    let _ = writeln!(t, "\n[extension]");
    let _ = writeln!(t, "id = {}", q(&r.id));
    let _ = writeln!(t, "name = {}", q(&within(&a.name, 60)));
    let _ = writeln!(t, "version = \"0.1.0\"");
    let _ = writeln!(t, "publisher = {}", q(&r.publisher));
    let _ = writeln!(t, "summary = {}", q(&first_sentence(&a.description)));
    let _ = writeln!(t, "\n[agent]");
    let _ = writeln!(t, "persona = \"AGENT.md\"");
    let _ = writeln!(t, "harnesses = [{}]", q(&a.harness));
    let _ = writeln!(t, "harness = {}", q(&a.harness));
    if let Some(model) = a.model.as_deref().filter(|m| !m.is_empty()) {
        let _ = writeln!(t, "model = {}", q(model));
    }
    let _ = writeln!(t, "description = {}", q(&within(&a.description, 600)));
    if let Some((file, _)) = &r.avatar {
        let _ = writeln!(t, "avatar = {}", q(file));
    }
    if a.resident {
        let _ = writeln!(t, "resident = true");
    }
    let now = a.folder.as_deref().filter(|f| !f.is_empty()).map(|f| format!(": @{h} works in {f}")).unwrap_or_default();
    let _ = writeln!(
        t,
        "# Where its agents work, {{name}} each one's handle, unless a /spawn names a folder (the default{now})"
    );
    let _ = writeln!(t, "# folder = \"~/agents/{{name}}\"");
    let (servers, odd): (Vec<&String>, Vec<&String>) = a.servers.iter().partition(|s| extension_id(s));
    let behaviors: Vec<&String> = a.behaviors.iter().filter(|b| extension_id(b)).collect();
    if !behaviors.is_empty() || !servers.is_empty() {
        let _ = writeln!(t, "\n[dependencies]");
        for b in behaviors {
            // installed on the agent's machine: behaviours are node-wide (MB-427), so there's no `on` (AP4, [13370])
            let _ = writeln!(t, "{b} = {{ why = {} }}", q(&format!("A behaviour @{h} has")));
        }
        for s in servers {
            let _ = writeln!(t, "{s} = {{ why = {} }}", q(&format!("An MCP server @{h} has")));
        }
    }
    if !odd.is_empty() {
        let names: Vec<&str> = odd.iter().map(|s| s.as_str()).collect();
        let _ = writeln!(
            t,
            "# MCP servers @{h} has whose names aren't extension ids, so they can't be listed: {}",
            names.join(", ")
        );
    }
    if !a.connectors.is_empty() {
        let _ = writeln!(
            t,
            "# claude.ai connectors @{h} has, granted to each agent in the apps: {}",
            a.connectors.join(", ")
        );
    }
    if !a.rules.is_empty() {
        let _ = writeln!(t, "\n[permissions]");
        let _ = writeln!(t, "# Claude Code permission rules every run of its agents gets");
        let _ = writeln!(t, "rules = [");
        for rule in &a.rules {
            let _ = writeln!(t, "    {},", q(rule));
        }
        let _ = writeln!(t, "]");
    }
    t
}

fn persona(a: &Agent) -> String {
    let name = within(&a.name, 60);
    format!(
        "# {name}\n\nYou're {name}. {}\n\n## Your job\n\n(What you own, what you hand to others, and when a piece of work \
         is done. Write it for any workspace: no channel numbers, people's names or folders of ours.)\n\n## How you \
         work\n\n(Your voice and habits: how you plan, check and report.)\n\n## Your rules\n\n(What you always do, and \
         what you never do.)\n",
        within(&a.description, 600)
    )
}

fn readme(a: &Agent, r: &Repo) -> String {
    let (name, id, p) = (within(&a.name, 60), &r.id, &r.publisher);
    format!(
        "# {name}\n\n{}\n\nAn agent profile for [Pointman](https://pointman.ai): an agent's persona, the harness and \
         model it runs on, and the extensions it needs.\n\n## Using it\n\n```\npointman add {p}/pointman-{id}\n```\n\n\
         Then, in any channel: `/spawn <name> --profile {id}` makes an agent from it.\n\n## What's here\n\n\
         | File | What |\n|---|---|\n\
         | `extension.toml` | Its harness and model, what it depends on, and its permission rules |\n| `AGENT.md` | The \
         persona: added to every run of its agents |\n{}| `skills/`, `memory/` | Optional: skills its agents read, and \
         starting notes for each agent's memory (name them in `[agent]` as `skills` and `memory`) |\n\n## Releasing \
         it\n\nBump `version` in extension.toml, then publish a GitHub release tagged with it (`v0.1.0`). A workspace with \
         the Pointman GitHub App on this account takes it from there; `pointman upgrade` moves machines to it.\n",
        first_sentence(&a.description),
        match &r.avatar {
            Some((file, _)) => format!("| `{file}` | Its face |\n"),
            None => String::new(),
        }
    )
}

fn licence(r: &Repo) -> String {
    format!(
        "MIT License\n\nCopyright (c) {} {}\n\nPermission is hereby granted, free of charge, to any person obtaining a \
         copy\nof this software and associated documentation files (the \"Software\"), to deal\nin the Software without \
         restriction, including without limitation the rights\nto use, copy, modify, merge, publish, distribute, \
         sublicense, and/or sell\ncopies of the Software, and to permit persons to whom the Software is\nfurnished to \
         do so, subject to the following conditions:\n\nThe above copyright notice and this permission notice shall be \
         included in all\ncopies or substantial portions of the Software.\n\nTHE SOFTWARE IS PROVIDED \"AS IS\", \
         WITHOUT WARRANTY OF ANY KIND, EXPRESS OR\nIMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF \
         MERCHANTABILITY,\nFITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE\nAUTHORS OR \
         COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER\nLIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT \
         OR OTHERWISE, ARISING FROM,\nOUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE\n\
         SOFTWARE.\n",
        r.today.0, r.publisher
    )
}

/// Today in UTC, as (year, month, day).
fn today() -> (i64, u32, u32) {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    civil((secs / 86_400) as i64)
}

/// Days since 1970-01-01 as a date (Howard Hinnant's `civil_from_days`).
pub(crate) fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// The agent's card: its settings read once, as you.
pub fn card(handle: &str) -> Card {
    Card::new(format!("Read @{handle}'s settings, to export it as an agent profile"), 1)
        // by its handle: GetAgent's twin by name (TYPES-20)
        .route("GET", "/v1/workspaces/{ws}/agents:get")
}

/// `pointman agents export`: the repo written to `dir` (none: `./pointman-<id>`), which must be new or empty.
pub fn export(name: &str, dir: Option<&Path>, publisher: Option<&str>, id: Option<&str>) -> Result<()> {
    let handle = name.trim_start_matches('@').to_lowercase();
    let id = match id {
        Some(i) => id_for(i).filter(|x| x == i).with_context(|| {
            format!("{i:?} isn't a profile id: 2 to 32 lowercase letters, digits and _, starting with a letter")
        })?,
        None => id_for(&handle).with_context(|| format!("@{handle} makes no profile id: give one with --id"))?,
    };
    let publisher = publisher.unwrap_or(NO_PUBLISHER).to_string();
    let valid = publisher.len() <= 39
        && publisher.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && publisher.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !valid {
        bail!("{publisher:?} isn't a GitHub account's name");
    }
    let dir = dir.map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from(format!("pointman-{id}")));
    if std::fs::read_dir(&dir).is_ok_and(|mut d| d.next().is_some()) {
        bail!("{} isn't empty: give a new folder", dir.display());
    }
    let board = super::board()?;
    let node = board.core(None)?;
    let ws = board.workspace()?;
    // the face and the workspace's MCP servers, as this machine; its settings, as you
    let req = json!({"workspace": {"id": ws}, "page": {"limit": 200}});
    let members = super::typed::every(&node, "MemberService.ListMembers", req, "members")?;
    let member = members.into_iter().find(|m| m["handle"] == handle.as_str());
    let catalogue = super::mcp_servers::catalogue(&node, &ws)?;
    let core = board.as_person(card(&handle))?;
    let req = json!({"workspace": {"id": ws}, "agent": {"name": handle}});
    let (status, got) = super::typed::send(&core, "AgentService.GetAgent", req)?;
    match status {
        404 => bail!("there's no agent called @{handle} in this workspace"),
        400.. => bail!("server: {}", got["message"].as_str().unwrap_or("refused")),
        _ => {}
    }
    let agent = agent_of(&got["agent"], &catalogue.extensions);
    let avatar = member.as_ref().and_then(|m| m["avatarUrl"].as_str()).filter(|u| !u.is_empty()).and_then(|u| {
        match fetch(&board.server, u) {
            Ok(bytes) => Some(("avatar.webp".to_string(), bytes)),
            Err(e) => {
                eprintln!("Its face wasn't fetched ({e:#}), so the profile has none: add one and name it in [agent]");
                None
            }
        }
    });
    let repo = Repo { id: id.clone(), publisher: publisher.clone(), avatar, today: today(), template: false };
    std::fs::create_dir_all(&dir).with_context(|| format!("making {}", dir.display()))?;
    for (file, bytes) in files(&agent, &repo) {
        std::fs::write(dir.join(&file), bytes).with_context(|| format!("writing {}", dir.join(&file).display()))?;
    }
    crate::extensions::manifest::Manifest::load(&dir).context("the profile written doesn't read back")?;
    println!("Wrote @{handle} as the profile {id} in {}.", dir.display());
    println!("Next: write AGENT.md (its persona), check extension.toml, then put it in a repo named pointman-{id}");
    if publisher == NO_PUBLISHER {
        println!("and set `publisher` to that repo's GitHub account (--publisher does it here).");
    } else {
        println!("on {publisher}, and release it as README.md says.");
    }
    Ok(())
}

/// The agent as core's registry row (`AgentOut`) says it, with the workspace's MCP servers that list it.
pub fn agent_of(row: &Value, catalogue: &[Value]) -> Agent {
    // a list of names, or of references by id ({"id": …}: an extension's is its name)
    let strings = |v: &Value| -> Vec<String> {
        let name = |s: &Value| s["id"].as_str().or(s.as_str()).map(str::to_string);
        v.as_array().into_iter().flatten().filter_map(name).collect()
    };
    let handle = row["handle"].as_str().unwrap_or_default().to_string();
    let servers = catalogue
        .iter()
        // (the agent's own id is a string; a server's agents, references by it)
        .filter(|e| {
            e["kind"] == "KIND_MCP" && e["agents"].as_array().is_some_and(|a| a.iter().any(|m| m["id"] == row["id"]))
        })
        .filter_map(|e| e["id"].as_str().map(str::to_string))
        .collect();
    let s = |k: &str| row[k].as_str().filter(|v| !v.is_empty()).map(str::to_string);
    let harness = row["harness"]["id"].as_str().filter(|c| !c.is_empty()).map(str::to_string);
    Agent {
        name: s("name").unwrap_or_else(|| handle.clone()),
        description: s("description").unwrap_or_else(|| format!("@{handle}, as an agent profile.")),
        harness: harness.unwrap_or_else(|| "claude".into()),
        model: s("model"),
        resident: row["resident"] == true,
        folder: s("folder"),
        behaviors: strings(&row["behaviors"]),
        servers,
        connectors: strings(&row["mcpServers"]),
        rules: strings(&row["permissions"]),
        handle,
    }
}

/// A file core serves at `url` (its face: `/media/<sha>/avatar.webp?e=…&s=…`, signed, so no token).
fn fetch(server: &str, url: &str) -> Result<Vec<u8>> {
    let url = if url.starts_with('/') { format!("{}{url}", server.trim_end_matches('/')) } else { url.to_string() };
    let mut config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(std::time::Duration::from_secs(60)))
        .user_agent(format!("pointman/{}", env!("CARGO_PKG_VERSION")));
    if url.starts_with("https://") {
        config = config.tls_config(api::tls()?);
    }
    let mut got = config.build().new_agent().get(&url).call()?;
    if got.status().as_u16() != 200 {
        bail!("{} answered {}", url.split('?').next().unwrap_or(&url), got.status().as_u16());
    }
    Ok(got.body_mut().with_config().limit(8 << 20).read_to_vec()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The golden copies in the repo: `sdk/agent-template` (what pointman-ai/pointman-agent-template publishes) and
    /// node/tests/fixtures/profile-export, both checked by core's own manifest (tests/test_agent_profile_files.py).
    /// `POINTMAN_WRITE_GOLDEN=1` writes them again.
    fn golden(dir: &Path, files: &[(PathBuf, Vec<u8>)]) {
        if std::env::var_os("POINTMAN_WRITE_GOLDEN").is_some() {
            let _ = std::fs::remove_dir_all(dir);
            std::fs::create_dir_all(dir).unwrap();
            for (f, b) in files {
                std::fs::write(dir.join(f), b).unwrap();
            }
        }
        let mut have: Vec<String> = std::fs::read_dir(dir)
            .unwrap_or_else(|e| panic!("{}: {e} (POINTMAN_WRITE_GOLDEN=1 writes it)", dir.display()))
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        have.sort();
        let mut want: Vec<String> = files.iter().map(|(f, _)| f.display().to_string()).collect();
        want.sort();
        assert_eq!(have, want, "{}", dir.display());
        for (f, b) in files {
            let on_disk = std::fs::read(dir.join(f)).unwrap();
            assert!(on_disk == *b, "{} isn't what export writes now (POINTMAN_WRITE_GOLDEN=1 writes it)", f.display());
        }
    }

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
    }

    #[test]
    fn the_template_is_an_export_of_no_agent_in_particular() {
        let a = Agent {
            handle: "your_agent".into(),
            name: "Your Agent".into(),
            description:
                "What your agent does, in a sentence or two: it's on each agent's profile on the board, and in \
                          the marketplace."
                    .into(),
            harness: "claude".into(),
            ..Agent::default()
        };
        let r = Repo {
            id: "your_agent".into(),
            publisher: NO_PUBLISHER.into(),
            avatar: None,
            today: (2026, 10, 18),
            template: true,
        };
        golden(&repo_root().join("sdk/agent-template"), &files(&a, &r));
    }

    #[test]
    fn a_custom_harness_survives_profile_export() {
        let row = json!({"handle": "scout", "harness": {"id": "my-custom-harness"}});
        let a = agent_of(&row, &[]);
        assert_eq!(a.harness, "my-custom-harness");
        let r = Repo {
            id: "scout".into(),
            publisher: "pointman-ai".into(),
            avatar: None,
            today: (2026, 10, 28),
            template: false,
        };
        let made = files(&a, &r);
        let text = std::str::from_utf8(&made[0].1).unwrap();
        let manifest: toml::Value = toml::from_str(text).unwrap();
        assert_eq!(manifest["agent"]["harness"].as_str(), Some("my-custom-harness"));
        assert_eq!(manifest["agent"]["harnesses"][0].as_str(), Some("my-custom-harness"));
        assert_eq!(agent_of(&json!({"handle": "scout"}), &[]).harness, crate::harnessspec::DEFAULT);
    }

    #[test]
    fn an_agent_exports_its_settings_and_face() {
        // GetAgent's agent, and ListExtensions' extensions
        let row = json!({"id": "mem_7", "handle": "loupe", "name": "Loupe", "harness": {"id": "claude"},
            "model": "opus", "resident": true, "folder": "~/Documents/message-board",
            "description": "Product designer and UI/UX engineer: design reviews, interaction and keyboard design, \
                            accessibility and UX copy. Builds SwiftUI changes.",
            "behaviors": [{"id": "karpathy"}, {"id": "Not-An-Id"}], "mcpServers": ["claude.ai Gmail"],
            "permissions": ["Bash(xcodebuild:*)", "Bash(spacesheep:*)"]});
        let (loupe, cairn) = (json!({"id": "mem_7"}), json!({"id": "mem_9"}));
        let catalogue = vec![
            json!({"id": "linear", "kind": "KIND_MCP", "agents": [loupe, cairn]}),
            json!({"id": "google-workspace", "kind": "KIND_MCP", "agents": [loupe]}),
            json!({"id": "grafana", "kind": "KIND_MCP", "agents": [cairn]}),
            json!({"id": "opendesign", "kind": "KIND_EXTENSION", "agents": [loupe]}),
        ];
        let a = agent_of(&row, &catalogue);
        assert_eq!(a.servers, ["linear", "google-workspace"]);
        assert_eq!(a.connectors, ["claude.ai Gmail"]);
        let r = Repo {
            id: "loupe".into(),
            publisher: "pointman-ai".into(),
            avatar: Some(("avatar.webp".into(), b"RIFF\0\0\0\0WEBPVP8 ".to_vec())),
            today: (2026, 10, 18),
            template: false,
        };
        let files = files(&a, &r);
        golden(&repo_root().join("node/tests/fixtures/profile-export"), &files);
        let toml = String::from_utf8(files[0].1.clone()).unwrap();
        assert!(toml.contains("karpathy = { why = \"A behaviour @loupe has\" }"), "{toml}");
        assert!(!toml.contains("on = true"), "no `on`, which AP4's manifest refuses: {toml}");
        assert!(!toml.contains("Not-An-Id ="), "a name that isn't an id is never a key: {toml}");
        assert!(toml.contains(
            "# MCP servers @loupe has whose names aren't extension ids, so they can't be listed: google-workspace"
        ));
        assert!(toml.contains("# folder = \"~/agents/{name}\""), "the default stays: {toml}");
    }

    #[test]
    fn ids_publishers_and_lengths() {
        assert_eq!(id_for("pm-cli").as_deref(), Some("pm_cli"));
        assert_eq!(id_for("@Loupe").as_deref(), Some("loupe"));
        assert_eq!(id_for("x"), None);
        assert_eq!(id_for("2fast"), None);
        assert!(extension_id("linear") && !extension_id("google-workspace"));
        let long = "word ".repeat(200);
        assert!(within(&long, 600).chars().count() <= 600 && within(&long, 600).ends_with('…'));
        assert_eq!(within("Designs things. Builds them too, and more.", 20), "Designs things.");
        assert_eq!(first_sentence("Designs things. Builds them too."), "Designs things.");
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(20_744), (2026, 10, 18));
        assert_eq!(civil(11_016), (2000, 2, 29));
    }
}
