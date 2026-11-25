//! VEL-44's check list (docs/dev/next-real-core.md) as a script: Next's live board against a test board, reads first,
//! then each write, stopping at the first failure and saying which row it was.
//!
//!     cargo run -p next-live --example core_check -- --board https://test.example [--channel general] [--task VEL-1]
//!     cargo run -p next-live --example core_check -- --stand-in --all
//!
//! `--board` must pass `next_live::test_board::allowed` (never James's real board); its token comes from
//! `POINTMAN_TEST_TOKEN`, never from POINTMAN_TOKEN. `--stand-in` runs a stand-in core on this Mac instead (the dry
//! run). `--all` reports every row rather than stopping at the first failure. Rows that need something the board may
//! not have are skipped unless it's given (`--task`, `--file`, `--machine`); rows only James can unblock say so.
//!
//! Each write cleans up after itself where Next can: a pin is unpinned, a follow taken back, an MCP server removed, the
//! check's workflow switched off, archived and deleted. The thread it posts in stays (Next can't delete a thread).

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use next_board::{Board, McpDraft};
use next_live::LiveBoard;
use serde_json::{Value, json};

/// One row of the check list: its words as the doc's first column has them, and how it's checked.
struct Check {
    row: &'static str,
    write: bool,
    run: fn(&mut Ctx) -> Outcome,
}

enum Outcome {
    Pass(String),
    Fail(String),
    /// not run: what it needs (a flag, or James)
    Skip(String),
}

struct Ctx {
    b: LiveBoard,
    channel: Option<String>,
    task: Option<String>,
    file: Option<String>,
    machine: Option<String>,
    /// the thread the writes post in, and the post they pin and follow
    thread: Option<String>,
    post: Option<String>,
    stamp: String,
    url: String,
    token: String,
}

/// Polls `ok` until it's true or `secs` pass.
fn until(secs: u64, mut ok: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    loop {
        if ok() {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// After a write shown at once: core's refusal, if one comes within `secs` (the write is put back and says why).
fn refused_within(b: &mut LiveBoard, secs: u64) -> Option<String> {
    let mut line = None;
    until(secs, || {
        line = b.take_refused().into_iter().next();
        line.is_some()
    });
    line
}

fn need<T: Clone>(v: &Option<T>, what: &str) -> Result<T, Outcome> {
    v.clone().ok_or_else(|| Outcome::Skip(what.into()))
}

macro_rules! try_skip {
    ($e:expr) => {
        match $e {
            Ok(v) => v,
            Err(o) => return o,
        }
    };
}

// ---- reads

fn reads_the_board(c: &mut Ctx) -> Outcome {
    if !until(20, || c.b.loaded()) {
        return Outcome::Fail(format!("the first load didn't finish in 20 s: {}", c.b.error().unwrap_or_default()));
    }
    if let Some(e) = c.b.error() {
        return Outcome::Fail(e);
    }
    let channels = c.b.channels();
    if channels.is_empty() {
        return Outcome::Fail("no channels".into());
    }
    let picked = match &c.channel {
        Some(name) => channels.iter().find(|ch| ch.name.as_deref() == Some(name.as_str()) || ch.id == *name).map(|ch| ch.id.clone()),
        None => channels.iter().find(|ch| !next_board::is_dm(ch)).map(|ch| ch.id.clone()),
    };
    let Some(ch) = picked else { return Outcome::Fail(format!("no channel {:?}", c.channel)) };
    c.channel = Some(ch.clone());
    until(10, || !c.b.posts(&ch).is_empty());
    Outcome::Pass(format!("signed in as {}, {} channels, {} posts read in {ch}", c.b.me(), channels.len(), c.b.posts(&ch).len()))
}

fn settings_read_only_rows(c: &mut Ctx) -> Outcome {
    let _ = c.b.trace_days();
    if !until(10, || c.b.trace_days().is_some()) {
        return Outcome::Fail("GetWorkspace's trace_days didn't come in 10 s".into());
    }
    let days = c.b.trace_days().unwrap_or_default();
    let secrets = c.b.secrets();
    Outcome::Pass(format!("traces kept {days} days, {} secrets listed", secrets.len()))
}

fn config(c: &mut Ctx) -> Outcome {
    let _ = c.b.links_open();
    std::thread::sleep(Duration::from_secs(2));
    if let Some(e) = c.b.error() {
        return Outcome::Fail(e);
    }
    Outcome::Pass(format!("links open in {:?}, Today's sections {:?}, terminal {:?}", c.b.links_open(), c.b.today_sections(), c.b.terminal_config()))
}

fn pins(c: &mut Ctx) -> Outcome {
    let _ = c.b.pins();
    if !until(10, || c.b.pins().is_some()) {
        return Outcome::Fail("ListPostPins didn't come in 10 s (a core before MB-624 refuses it)".into());
    }
    Outcome::Pass(format!("{} pins", c.b.pins().unwrap_or_default().len()))
}

fn link_to_a_post(c: &mut Ctx) -> Outcome {
    let ch = try_skip!(need(&c.channel, "a channel"));
    let t = ch.clone();
    until(10, || !c.b.posts(&t).is_empty());
    let Some(p) = c.b.posts(&t).first().map(|p| p.id.clone()) else { return Outcome::Skip("a post in the channel".into()) };
    let _ = c.b.post_channel(&p);
    if !until(10, || c.b.post_channel(&p).is_some()) {
        return Outcome::Fail(format!("GetPost {p} didn't come in 10 s"));
    }
    match c.b.post_channel(&p) {
        Some(found) if found == t => Outcome::Pass(format!("{p} is in {t}")),
        other => Outcome::Fail(format!("GetPost {p} says {other:?}, not {t}")),
    }
}

fn terminals_and_machines(c: &mut Ctx) -> Outcome {
    let _ = (c.b.terminals(), c.b.nodes());
    std::thread::sleep(Duration::from_secs(2));
    if let Some(e) = c.b.error() {
        return Outcome::Fail(e);
    }
    Outcome::Pass(format!("{} terminals, {} machines' nodes", c.b.terminals().len(), c.b.nodes().len()))
}

fn shares_panes(c: &mut Ctx) -> Outcome {
    let _ = c.b.shares_panes();
    std::thread::sleep(Duration::from_secs(2));
    Outcome::Pass(match c.b.shares_panes() {
        Some(on) => format!("this device shares its panes: {on}"),
        None => "this device isn't listed yet (it's let in by James first)".into(),
    })
}

fn workflows(c: &mut Ctx) -> Outcome {
    let _ = c.b.workflows();
    until(10, || !c.b.workflows().is_empty());
    let all = c.b.workflows();
    let Some(first) = all.first().map(|w| w.name.clone()) else { return Outcome::Pass("no workflows on the board".into()) };
    let _ = c.b.workflow(&first);
    if !until(10, || c.b.workflow(&first).is_some()) {
        return Outcome::Fail(format!("GetWorkflow {first} didn't come in 10 s"));
    }
    let got = c.b.workflow(&first).unwrap();
    let rev = got.file.as_option().map(|f| f.revision).unwrap_or_default();
    // the editor's step cards and pickers read core's schema
    let _ = c.b.workflow_schema();
    if !until(10, || !c.b.workflow_schema().steps.is_empty()) {
        return Outcome::Fail("GetWorkflowSchema gave no steps in 10 s".into());
    }
    let s = c.b.workflow_schema();
    // the editor's Filter reads what the trigger saw (none is an answer too: a trigger that's seen nothing)
    let _ = c.b.workflow_events(&first);
    until(5, || !c.b.workflow_events(&first).is_empty());
    let events = c.b.workflow_events(&first).len();
    Outcome::Pass(format!(
        "{} workflows; {first}'s file at revision {rev}, {events} events from its trigger; the schema has {} triggers and {} steps",
        all.len(),
        s.triggers.len(),
        s.steps.len()
    ))
}

// ---- writes

/// A post in the channel, then a reply in its thread (CreatePost with `channel`, then with `in_thread`): the check's
/// post is what the later rows pin, follow and share into. (The name is the old one: VEL-186.)
fn starts_a_thread(c: &mut Ctx) -> Outcome {
    let ch = try_skip!(need(&c.channel, "a channel"));
    let words = format!("Pointman Next core check {}: a check of Next's live board (VEL-44).", c.stamp);
    let post = match c.b.send(&ch, next_board::Outgoing { text: words, ..Default::default() }) {
        Ok(p) => p,
        Err(e) => return Outcome::Fail(format!("the post: {}", e.0)),
    };
    if let Some(why) = refused_within(&mut c.b, 5) {
        return Outcome::Fail(why);
    }
    // core's own post, in place of the one shown before its answer
    let stamp = c.stamp.to_string();
    let core_post = |b: &LiveBoard| b.posts(&ch).iter().rev().find(|p| p.id.starts_with("post_") && !p.id.contains("pending") && next_board::post_text(p).contains(&stamp)).map(|p| p.id.clone());
    if !until(10, || core_post(&c.b).is_some()) {
        return Outcome::Fail(format!("{ch} doesn't show core's post after 10 s (shown before its answer: {})", post.id));
    }
    let root = core_post(&c.b).unwrap_or_default();
    c.thread = Some(ch.clone());
    c.post = Some(root.clone());
    let reply = next_board::Outgoing { text: "A reply in its thread.".into(), in_thread: Some(root.clone()), ..Default::default() };
    if let Err(e) = c.b.send(&ch, reply) {
        return Outcome::Fail(format!("the reply in {root}'s thread: {}", e.0));
    }
    if let Some(why) = refused_within(&mut c.b, 5) {
        return Outcome::Fail(why);
    }
    Outcome::Pass(format!("{root} in {ch}, and a reply in its thread"))
}

fn pins_and_unpins(c: &mut Ctx) -> Outcome {
    let p = try_skip!(need(&c.post, "the check's thread"));
    if let Err(e) = c.b.pin_post(&p, false) {
        return Outcome::Fail(e);
    }
    if let Some(why) = refused_within(&mut c.b, 5) {
        return Outcome::Fail(why);
    }
    // pinned(): None not pinned, Some(side) pinned (with its side thread or not)
    if c.b.pinned(&p).is_none() {
        return Outcome::Fail(format!("{p} isn't pinned after PinPost"));
    }
    if let Err(e) = c.b.unpin_post(&p) {
        return Outcome::Fail(e);
    }
    if let Some(why) = refused_within(&mut c.b, 5) {
        return Outcome::Fail(why);
    }
    if c.b.pinned(&p).is_some() {
        return Outcome::Fail(format!("{p} is still pinned after UnpinPost"));
    }
    Outcome::Pass(format!("{p} pinned, then unpinned"))
}

fn follows(c: &mut Ctx) -> Outcome {
    let p = try_skip!(need(&c.post, "the check's thread"));
    let _ = c.b.following(&p);
    until(10, || c.b.following(&p).is_some());
    let was = c.b.following(&p).unwrap_or(false);
    if let Err(e) = c.b.follow(&p, !was) {
        return Outcome::Fail(e);
    }
    if let Some(why) = refused_within(&mut c.b, 5) {
        return Outcome::Fail(why);
    }
    if let Err(e) = c.b.follow(&p, was) {
        return Outcome::Fail(e);
    }
    if let Some(why) = refused_within(&mut c.b, 5) {
        return Outcome::Fail(why);
    }
    Outcome::Pass(format!("{p}'s side thread followed {} and back", if was { "off" } else { "on" }))
}

fn changes_settings(c: &mut Ctx) -> Outcome {
    // the value it has now, written again: nothing changes for James
    let now = c.b.links_open();
    let value = if now == next_board::LinksOpen::Browser { "browser" } else { "pane" };
    if let Err(e) = c.b.set_config(vec![("app.links.open".into(), json!(value))]) {
        return Outcome::Fail(e);
    }
    if let Some(why) = refused_within(&mut c.b, 5) {
        return Outcome::Fail(why);
    }
    Outcome::Pass(format!("app.links.open written as it was ({now:?})"))
}

fn mcp_server(c: &mut Ctx) -> Outcome {
    let name = format!("next-core-check-{}", c.stamp.replace(':', ""));
    let draft = McpDraft { name: name.clone(), url: "https://example.invalid/mcp".into(), ..McpDraft::default() };
    if let Err(e) = c.b.save_mcp_server(draft, true) {
        return Outcome::Fail(e);
    }
    if let Some(why) = refused_within(&mut c.b, 5) {
        return Outcome::Fail(why);
    }
    if let Err(e) = c.b.remove_mcp_server(&name) {
        return Outcome::Fail(format!("saved, but removing it: {e}"));
    }
    if let Some(why) = refused_within(&mut c.b, 5) {
        return Outcome::Fail(format!("saved, but removing it: {why}"));
    }
    Outcome::Pass(format!("{name} saved, then removed"))
}

fn edits_a_workflow(c: &mut Ctx) -> Outcome {
    let name = format!("next-core-check-{}", c.stamp.replace(':', ""));
    // the smallest core takes: a trigger and one step (workflow_graph.py), here the one that only ends the run
    let text = format!("name = \"{name}\"\non = false\n\n[trigger]\nkind = \"webhook\"\n\n[[step]]\nid = \"end\"\nstop = {{}}\n");
    let wait = |b: &LiveBoard, t: u64| -> Option<Result<next_board::Workflow, next_board::workflow_writes::Refused>> {
        let mut got = None;
        until(15, || {
            got = b.saved(t);
            got.is_some()
        });
        got
    };
    // a dry run of the file as typed
    let t = match c.b.test_workflow_text("new", &text) {
        Ok(t) => t,
        Err(e) => return Outcome::Fail(e),
    };
    if !until(15, || c.b.tested(t).is_some()) {
        return Outcome::Fail("TestWorkflow didn't answer in 15 s".into());
    }
    if let Some(Err(e)) = c.b.tested(t) {
        return Outcome::Fail(format!("TestWorkflow: {e:?}"));
    }
    // a new one, off, at revision 0
    let t = match c.b.save_workflow(&name, &text, 0) {
        Ok(t) => t,
        Err(e) => return Outcome::Fail(e),
    };
    let row = match wait(&c.b, t) {
        Some(Ok(w)) => w,
        Some(Err(e)) => return Outcome::Fail(format!("SaveWorkflow: {e:?}")),
        None => return Outcome::Fail("SaveWorkflow didn't answer in 15 s".into()),
    };
    // saved again from the revision read: the next revision
    let again = text.replace("kind = \"webhook\"", "kind = \"webhook\"\n# saved again");
    let t = match c.b.save_workflow(&name, &again, row.revision) {
        Ok(t) => t,
        Err(e) => return Outcome::Fail(e),
    };
    let row2 = match wait(&c.b, t) {
        Some(Ok(w)) => w,
        Some(Err(e)) => return Outcome::Fail(format!("SaveWorkflow from revision {}: {e:?}", row.revision)),
        None => return Outcome::Fail("the second SaveWorkflow didn't answer in 15 s".into()),
    };
    // from the old revision now: core's 409, with the revision it has
    let t = match c.b.save_workflow(&name, &again, row.revision) {
        Ok(t) => t,
        Err(e) => return Outcome::Fail(e),
    };
    match wait(&c.b, t) {
        Some(Err(e)) if e.status == 409 && e.revision == Some(row2.revision) => {}
        other => return Outcome::Fail(format!("a save from revision {} after {} wasn't core's 409: {other:?}", row.revision, row2.revision)),
    }
    // Delete: core deletes only an archived one, so Next's Delete is put back saying so
    if let Err(e) = c.b.delete_workflow(&name) {
        return Outcome::Fail(e);
    }
    let Some(refused) = refused_within(&mut c.b, 5) else {
        return Outcome::Pass(format!("{name}: tried, saved, the stale save refused; Delete was taken though it isn't archived: tell velocity"));
    };
    // cleaning up: archived (Next has no Archive: the client's own call), then Next's Delete takes it
    let raw = pointman_client::Client::new(&c.url, &c.token);
    let archived: Result<Value, _> = futures::executor::block_on(raw.call("ArchiveWorkflow", &json!({"workflow": {"name": name}})));
    let deleted = match archived {
        Err(e) => format!("left on the board: archiving it to clean up failed ({e})"),
        Ok(_) => {
            if let Err(e) = c.b.delete_workflow(&name) {
                return Outcome::Fail(format!("archived, but Next's Delete: {e}"));
            }
            match refused_within(&mut c.b, 5) {
                // core's rule (v1/workflows.py): only a workspace's owner deletes one, never an agent's login
                Some(why) => match futures::executor::block_on(raw.call::<Value, Value>("DeleteWorkflow", &json!({"workflow": {"name": name}}))) {
                    Err(pointman_client::Error::Status { status: 403, .. }) => format!("archived, and left so: this login may not delete it ({why})"),
                    _ => return Outcome::Fail(format!("archived, but Next's Delete was refused: {why}")),
                },
                None => "archived, then deleted".to_string(),
            }
        }
    };
    Outcome::Pass(format!(
        "{name}: tried, made at revision {}, saved at {}, the stale save refused (409); Delete before archiving refused ({refused}); {deleted}",
        row.revision, row2.revision
    ))
}

fn moves_a_task(c: &mut Ctx) -> Outcome {
    let task = try_skip!(need(&c.task, "--task REF: a task on the test board to move a column and back"));
    let project = task.split('-').next().unwrap_or_default().to_string();
    let _ = c.b.tasks(&project);
    until(10, || c.b.tasks(&project).iter().any(|t| t.r#ref == task));
    let Some(t) = c.b.tasks(&project).into_iter().find(|t| t.r#ref == task) else { return Outcome::Fail(format!("{task} isn't on the board")) };
    // the column it's in, by name, and another: Todo and In progress, as the board's columns are named
    let from = t.work.as_option().and_then(|w| w.state.as_option().map(|s| s.name.clone())).unwrap_or_default();
    let to = if from == "In progress" { "Todo" } else { "In progress" };
    if c.b.move_task(&t.id, to).is_none() {
        return Outcome::Fail(format!("{task} couldn't be moved to {to}"));
    }
    if let Some(why) = refused_within(&mut c.b, 5) {
        return Outcome::Fail(why);
    }
    if c.b.undo_move(&t.id, &from).is_none() {
        return Outcome::Fail(format!("{task} moved to {to}, but Undo couldn't start: move it back to {from} by hand"));
    }
    if let Some(why) = refused_within(&mut c.b, 5) {
        return Outcome::Fail(format!("Undo: {why} ({task} is in {to}: move it back by hand)"));
    }
    Outcome::Pass(format!("{task} {from} → {to}, and Undo"))
}

fn shares_a_file(c: &mut Ctx) -> Outcome {
    let file = try_skip!(need(&c.file, "--file ID: a file on the test board to share into the check's thread"));
    let t = try_skip!(need(&c.thread, "the check's thread"));
    if let Err(e) = c.b.share_file(&file, None, &t, "Shared by the core check") {
        return Outcome::Fail(e);
    }
    if let Some(why) = refused_within(&mut c.b, 5) {
        return Outcome::Fail(why);
    }
    Outcome::Pass(format!("{file} shared into {t} (Delete is left out: it can't be undone)"))
}

fn keep_awake(c: &mut Ctx) -> Outcome {
    let _ = try_skip!(need(&c.machine, "--machine NAME: a test machine whose Keep awake can change and change back"));
    Outcome::Skip("Keep awake changes a machine's settings: run it by hand on a test machine, from Settings › Machines".into())
}

fn james(_: &mut Ctx) -> Outcome {
    Outcome::Skip("James first: approve Next's device on the test board".into())
}

const CHECKS: &[Check] = &[
    Check { row: "Reads the board (GetMe, ListChannels, ListPosts)", write: false, run: reads_the_board },
    Check { row: "Settings' read-only rows", write: false, run: settings_read_only_rows },
    Check { row: "Opens web links as you set, shows Today's sections, your terminal panes' settings, checks for updates by itself", write: false, run: config },
    Check { row: "Lists your pins", write: false, run: pins },
    Check { row: "Opens a link to a post", write: false, run: link_to_a_post },
    Check { row: "Lists terminals and machines", write: false, run: terminals_and_machines },
    Check { row: "Says whether this Mac shares its panes", write: false, run: shares_panes },
    Check { row: "Edits a workflow (reads: ListWorkflows, GetWorkflow, GetWorkflowSchema, ListWorkflowEvents)", write: false, run: workflows },
    Check { row: "Posts in the channel and replies in its thread (the check's own, where its writes go)", write: true, run: starts_a_thread },
    Check { row: "Pins and unpins (⇧P, ⌥⇧P, ⌫ in Pinned, Undo)", write: true, run: pins_and_unpins },
    Check { row: "Follows a side thread (F, the header's Follow)", write: true, run: follows },
    Check { row: "Changes your settings kept in core (Open web links in, Today's sections, terminal panes, Updates' checks)", write: true, run: changes_settings },
    Check { row: "Saves and removes an MCP server (Settings › Extensions' form)", write: true, run: mcp_server },
    Check { row: "Edits a workflow (Workflows: ↩ or N opens its editor; ⌃⌘↩, ⌃⌘O, ⌘↩, ⌃⌘⌫)", write: true, run: edits_a_workflow },
    Check { row: "Moves a task on its board (a drop, ⌘→, the task's columns) and Undo", write: true, run: moves_a_task },
    Check { row: "Shares a file to a thread and deletes one from the board (Files: Share…, Delete…)", write: true, run: shares_a_file },
    Check { row: "Changes a machine's Keep awake (Settings › Machines: 1–4, Z, S, its rows)", write: true, run: keep_awake },
    Check { row: "Registers this Mac", write: true, run: james },
    Check { row: "Opens a terminal, signed", write: true, run: james },
];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let all = args.iter().any(|a| a == "--all");
    let (url, token) = if args.iter().any(|a| a == "--stand-in") {
        let (url, _seen) = next_device::stand_in::core(stand_in::answer());
        (url, "stand-in".to_string())
    } else {
        let Some(url) = flag("--board") else {
            eprintln!("--board https://… (a test board) or --stand-in");
            std::process::exit(2);
        };
        if let Err(why) = next_live::test_board::allowed(&url) {
            eprintln!("Refused: {why}");
            std::process::exit(2);
        }
        let Ok(token) = std::env::var("POINTMAN_TEST_TOKEN") else {
            eprintln!("POINTMAN_TEST_TOKEN: the test board's agent login (from the vault)");
            std::process::exit(2);
        };
        (url, token)
    };
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let mut c = Ctx {
        b: LiveBoard::open(&url, &token),
        channel: flag("--channel"),
        task: flag("--task"),
        file: flag("--file"),
        machine: flag("--machine"),
        thread: None,
        post: None,
        stamp: format!("{:02}:{:02}", (secs / 3600) % 24, (secs / 60) % 60),
        url: url.clone(),
        token: token.clone(),
    };
    println!("Pointman Next core check against {url}");
    let (mut passed, mut failed, mut skipped) = (0, 0, 0);
    let mut writes_started = false;
    for (i, check) in CHECKS.iter().enumerate() {
        if check.write && !writes_started {
            writes_started = true;
            println!("-- writes");
        }
        let started = Instant::now();
        let out = (check.run)(&mut c);
        let took = started.elapsed().as_secs_f32();
        match out {
            Outcome::Pass(what) => {
                passed += 1;
                println!("✓ {:>2} {} — {what} ({took:.1} s)", i + 1, check.row);
            }
            Outcome::Skip(why) => {
                skipped += 1;
                println!("· {:>2} {} — skipped: {why}", i + 1, check.row);
            }
            Outcome::Fail(why) => {
                failed += 1;
                println!("✗ {:>2} {} — {why} ({took:.1} s)", i + 1, check.row);
                if !all {
                    println!("Stopped at row {}: {}", i + 1, check.row);
                    std::process::exit(1);
                }
            }
        }
    }
    println!("{passed} passed, {failed} failed, {skipped} skipped");
    std::process::exit(if failed > 0 { 1 } else { 0 });
}

/// The dry run's core: a stand-in on this Mac that answers what the checks ask, the way the API's types say, and keeps
/// what it's told (a pin, a follow, a workflow's revisions).
mod stand_in {
    use super::*;

    #[derive(Default)]
    struct St {
        pins: Vec<String>,
        follows: Vec<String>,
        posts: Vec<Value>,
        workflows: Vec<(String, i32, String, bool)>,
        archived: Vec<String>,
        n: u64,
    }

    fn post(id: &str, channel: &str, text: &str) -> Value {
        json!({"id": id, "channel": {"id": channel}, "author": {"id": "mem_1", "name": "james"}, "createdAt": "2026-11-08T01:00:00Z",
               "blocks": [{"id": format!("block_{id}"), "text": {"markdown": text}}]})
    }

    fn channel() -> Value {
        json!({"id": "ch_1", "kind": "KIND_CHANNEL", "name": "general", "joined": true, "postCount": 1, "lastPostAt": "2026-11-07T10:00:00Z"})
    }

    fn pin(post: &str) -> Value {
        json!({"post": {"id": post}, "channel": {"id": "ch_1"}, "author": {"id": "mem_1", "name": "james"}, "pinnedAt": "2026-11-08T01:00:00Z"})
    }

    /// Core's 422 for a step list with no step (workflow_graph.py's E_MISSING_INPUT), as its error says it.
    fn no_step(text: &str) -> Option<(u16, Value)> {
        if text.contains("[[step]]") || text.contains("[[node]]") {
            return None;
        }
        let problem = json!({"code": "E_MISSING_INPUT", "at": "step", "message": "A step list has at least one [[step]].", "fix": "Add a [[step]]."});
        Some((422, json!({"error": {"code": "invalid_request", "message": "step: A step list has at least one [[step]].", "problems": [problem]}})))
    }

    fn workflow(name: &str, revision: i32, on: bool) -> Value {
        json!({"id": format!("flow_{name}"), "name": name, "title": name, "on": on, "trigger": "WORKFLOW_TRIGGER_KIND_WEBHOOK",
               "revision": revision, "liveRevision": revision})
    }

    pub fn answer() -> impl Fn(&str, &str, &Value) -> (u16, Value) + Send + 'static {
        let st = Arc::new(Mutex::new(St {
            posts: vec![post("post_1", "ch_1", "Welcome to the test board.")],
            workflows: vec![("canary".into(), 2, "name = \"canary\"\non = true\n\n[trigger]\nkind = \"canary\"\n\n[[step]]\nid = \"end\"\nstop = {}\n".into(), true)],
            ..St::default()
        }));
        move |method: &str, path: &str, body: &Value| {
            let mut s = st.lock().unwrap();
            let route = path.split('?').next().unwrap_or_default().to_string();
            let query = path.split_once('?').map(|(_, q)| q.to_string()).unwrap_or_default();
            let ws = "/v1/workspaces/ws_1";
            let r = route.strip_prefix(ws).unwrap_or(&route);
            match (method, r) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "name": "James", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "") => (200, json!({"workspace": {"id": "ws_1", "name": "Test", "traceDays": 90, "role": "ROLE_OWNER"}})),
                ("GET", "/channels") => (200, json!({"channels": [channel()]})),
                ("GET", "/channels/ch_1") => (200, json!({"channel": channel()})),
                ("GET", "/groups") => (200, json!({"groups": []})),
                // a channel's own posts, or a post's thread (the post first): one or the other, as core takes it
                ("GET", "/posts") => {
                    let asked = |key: &str| query.split('&').find_map(|kv| kv.strip_prefix(key)).map(str::to_string);
                    let mut posts: Vec<Value> = match (asked("channel="), asked("in_thread=")) {
                        (Some(ch), None) => s.posts.iter().filter(|p| p["channel"]["id"] == ch.as_str() && p["inThread"].is_null()).cloned().collect(),
                        (None, Some(root)) => s.posts.iter().filter(|p| p["id"] == root.as_str() || p["inThread"]["id"] == root.as_str()).cloned().collect(),
                        _ => return (400, json!({"error": {"code": "invalid_request", "message": "a channel or a thread"}})),
                    };
                    if query.contains("ORDER_NEWEST") {
                        posts.reverse();
                    }
                    (200, json!({"posts": posts, "page": {}}))
                }
                ("POST", "/posts") => {
                    let root = body["inThread"]["id"].as_str();
                    let channel = match (body["channel"]["id"].as_str(), root) {
                        (Some(ch), None) => Some(ch.to_string()),
                        (None, Some(root)) => s.posts.iter().find(|p| p["id"] == root).and_then(|p| p["channel"]["id"].as_str()).map(str::to_string),
                        _ => return (400, json!({"error": {"code": "invalid_request", "message": "a channel or a thread"}})),
                    };
                    let Some(channel) = channel else {
                        return (404, json!({"error": {"code": "not_found", "message": "no such post"}}));
                    };
                    s.n += 1;
                    let mut p = post(&format!("post_{}", 100 + s.n), &channel, body["blocks"][0]["text"]["markdown"].as_str().unwrap_or_default());
                    if let Some(root) = root {
                        p["inThread"] = json!({"id": root});
                    }
                    s.posts.push(p.clone());
                    (200, json!({"post": p}))
                }
                ("GET", "/projects") => (200, json!({"projects": [{"id": "project_1", "key": "TST", "work": {"title": "Test"}}]})),
                ("GET", "/tasks") => (200, json!({"tasks": [{"id": "task_1", "ref": "TST-1", "work": {"title": "A task to move", "state": {"name": "Todo", "category": "CATEGORY_TODO"}}}]})),
                ("POST", r) if r.ends_with(":transition") => {
                    let to = body["to"].as_str().unwrap_or("active").to_string();
                    (200, json!({"task": {"id": "task_1", "ref": "TST-1", "work": {"title": "A task to move", "state": {"name": to}}}, "move": {"id": "move_1"}}))
                }
                (_, r) if r.ends_with(":undo") => (200, json!({"task": {"id": "task_1", "ref": "TST-1", "work": {"title": "A task to move", "state": {"name": "Todo"}}}})),
                ("GET", "/panes") => (200, json!({"panes": []})),
                ("GET", "/inbox") => (200, json!({"items": [], "unread": 0})),
                ("GET", "/needsYou") => (200, json!({"items": []})),
                ("GET", "/members") => (200, json!({"members": [{"id": "mem_1", "handle": "james", "name": "James"}]})),
                ("GET", "/secrets") => (200, json!({"secrets": [{"name": "GITHUB_TOKEN"}]})),
                ("GET", "/v1/me/config") => (200, json!({"version": 3, "values": {"app.links.open": "pane"}, "sources": {"app.links.open": "user"}})),
                ("PATCH", "/v1/me/config") | ("POST", "/v1/me/config") | ("PUT", "/v1/me/config") => (200, json!({"version": 4, "values": {"app.links.open": "pane"}})),
                ("GET", "/pins") => (200, json!({"postPins": s.pins.iter().map(|p| pin(p)).collect::<Vec<_>>(), "linked": {"channels": [channel()]}})),
                ("GET", "/follows") => (200, json!({"follows": s.follows.iter().map(|p| json!({"post": {"id": p}, "channel": {"id": "ch_1"}})).collect::<Vec<_>>()})),
                ("POST", "/follows") => {
                    let p = body["post"]["id"].as_str().unwrap_or_default().to_string();
                    s.follows.push(p.clone());
                    (200, json!({"follow": {"post": {"id": p}, "channel": {"id": "ch_1"}}}))
                }
                ("GET", "/terminals") => (200, json!({"terminals": []})),
                ("GET", "/nodes") => (200, json!({"nodes": [{"id": "node_1", "name": "mac-test", "online": true}]})),
                ("GET", "/v1/me/devices") => (200, json!({"devices": []})),
                ("GET", "/extensions") => (200, json!({"extensions": []})),
                ("POST", "/mcp-servers") => {
                    let mut server = body["mcpServer"].clone();
                    server["name"] = json!({"id": body["name"]});
                    (200, json!({"mcpServer": server}))
                }
                ("GET", "/workflowSchema") => (200, json!({"workflowSchema": serde_json::to_value(next_board::Board::workflow_schema(&next_board::FixtureBoard::new())).unwrap()})),
                ("GET", "/workflows") => (200, json!({"workflows": s.workflows.iter().map(|(n, r, _, on)| workflow(n, *r, *on)).collect::<Vec<_>>()})),
                ("GET", r) if r.starts_with("/workflows/") && r.ends_with("/events") => {
                    (200, json!({"events": [{"id": "flowevt_1", "at": "2026-11-08T00:00:00Z", "matched": true, "event": {"branch": "main"}}]}))
                }
                ("GET", "/workflows:get") => {
                    let name = query.split('&').find_map(|kv| kv.strip_prefix("workflow=")).unwrap_or_default().to_string();
                    match s.workflows.iter().find(|w| w.0 == name) {
                        Some((n, r, t, on)) => (200, json!({"workflow": workflow(n, *r, *on), "file": {"revision": r, "text": t}})),
                        None => (404, json!({"error": {"code": "not_found", "message": format!("no workflow {name}")}})),
                    }
                }
                ("POST", "/workflows:test") => match no_step(body["text"].as_str().unwrap_or_default()) {
                    Some(refused) => refused,
                    None => (200, json!({"event": {"sample": true}, "steps": [{"step": "end", "kind": "WORKFLOW_STEP_KIND_STOP", "would": "end the run"}]})),
                },
                ("POST", "/workflows:save") => {
                    let name = body["workflow"]["name"].as_str().or(body["workflow"]["id"].as_str()).unwrap_or_default().to_string();
                    let text = body["text"].as_str().unwrap_or_default().to_string();
                    if let Some(refused) = no_step(&text) {
                        return refused;
                    }
                    let rev = body["revision"].as_i64().unwrap_or(0) as i32;
                    let on = text.contains("on = true");
                    match s.workflows.iter_mut().find(|w| w.0 == name) {
                        Some(w) if rev == 0 => (409, json!({"error": {"code": "conflict", "message": format!("{} is taken", w.0)}})),
                        // core's Stale: its message and the revision it has (server/v1/workflows.py)
                        Some(w) if w.1 != rev => (409, json!({"error": {"code": "conflict", "message": format!("revision {} is the newest", w.1), "revision": w.1}})),
                        Some(w) => {
                            w.1 += 1;
                            w.2 = text;
                            w.3 = on;
                            (200, json!({"workflow": workflow(&w.0, w.1, on), "saved": true}))
                        }
                        None => {
                            s.workflows.push((name.clone(), 1, text, on));
                            (200, json!({"workflow": workflow(&name, 1, on), "saved": true}))
                        }
                    }
                }
                (_, r) if r.starts_with("/workflows") && r.ends_with(":archive") => {
                    let name = body["workflow"]["name"].as_str().unwrap_or_default().to_string();
                    s.archived.push(name.clone());
                    (200, json!({"workflow": workflow(&name, 1, false)}))
                }
                (_, r) if r.starts_with("/workflows") && (method == "DELETE" || r.ends_with(":delete")) => {
                    let name = body["workflow"]["name"].as_str().map(str::to_string).or_else(|| query.split('&').find_map(|kv| kv.strip_prefix("workflow=").map(str::to_string))).unwrap_or_else(|| r.trim_start_matches("/workflows/").to_string());
                    if s.archived.contains(&name) {
                        s.workflows.retain(|w| w.0 != name);
                        (200, json!({}))
                    } else {
                        (409, json!({"error": {"code": "conflict", "message": "it isn't archived: archive it first"}}))
                    }
                }
                (_, r) if r.ends_with(":pin") => {
                    let p = r.trim_start_matches("/posts/").trim_end_matches(":pin").to_string();
                    s.pins.push(p.clone());
                    (200, json!({"pin": pin(&p), "linked": {"channels": [channel()]}}))
                }
                (_, r) if r.ends_with(":unpin") => {
                    let p = r.trim_start_matches("/posts/").trim_end_matches(":unpin").to_string();
                    s.pins.retain(|x| *x != p);
                    (200, json!({}))
                }
                ("DELETE", r) if r.starts_with("/follows/") => {
                    let p = r.trim_start_matches("/follows/").to_string();
                    s.follows.retain(|x| *x != p);
                    (200, json!({}))
                }
                ("DELETE", r) if r.starts_with("/mcp-servers/") => (200, json!({})),
                ("GET", r) if r.starts_with("/posts/") => {
                    let id = r.trim_start_matches("/posts/");
                    match s.posts.iter().find(|p| p["id"] == id) {
                        Some(p) => (200, json!({"post": p})),
                        None => (404, json!({"error": {"code": "not_found", "message": "no such post"}})),
                    }
                }
                (_, "/v1/stream") => (404, json!({})),
                _ => {
                    eprintln!("  (stand-in: nothing for {method} {path})");
                    (404, json!({"error": {"code": "not_found", "message": format!("the stand-in doesn't answer {method} {route}")}}))
                }
            }
        }
    }
}
