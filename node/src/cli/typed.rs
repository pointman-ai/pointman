//! The commands read from the .proto files (TYPES-4, TYPES-8, docs/dev/types.md): a command per method of every
//! service (`pointman posts create`, `pointman tasks list`), built when the CLI starts from the API's descriptors
//! (types.rs) and the doors derived from them (doors.rs), not written here: its request's fields its arguments and
//! flags, their comments its help. A group clap has too (`secrets`) gets them beside its own verbs, which do what only
//! a machine does for itself (`secrets run`) or what no method does yet (`themes new`). Each calls its method's route
//! in core (under /next until the switch, TYPES-12) in protobuf's standard JSON, and prints core's answer for people to
//! read (printer.rs), or as it is with --json. Their twins are core's slash commands, from the same doors
//! (cli_mirror.rs keeps them mirrored).
//!
//! An argument is read as its field's type says: an id as its text (`post_19443`, or its number), a reference by its
//! name (`--task MB-12`, an @ or # taken off) or its id (`--task-id task_412`; TYPES-20), a block as words (a text
//! block) or `@file.json` (a block from a file), a map's entry as `key=value`, a list's page as `--after` and
//! `--limit`. The request is checked against its message before it's sent, and the answer against its own.

use std::sync::OnceLock;

use anyhow::{bail, Context, Result};
use buffa_descriptor::{
    DescriptorPool, DynamicMessage, FieldKind, MessageDescriptor, MessageIndex, ScalarType, SingularKind,
};
use clap::{Arg, ArgAction, ArgGroup, ArgMatches, Command};
use serde_json::{json, Map, Value};

use super::api::{self, Core};
use super::doors::{self, kebab, Door, Field, Service};
use crate::types;

/// clap's own groups that typed commands join (each keeps verbs no method has: `secrets run`). Named here so that
/// `pointman mcp` and hooks start without deriving the doors; a test holds it to them.
pub const SHARED: [&str; 9] =
    ["agents", "config", "github", "permissions", "projects", "secrets", "themes", "traces", "workflows"];

/// Where core serves the routes from the .proto files: at their own paths since the switch (TYPES-12), /next before.
pub const BASE: &str = "";

/// Every service's doors, derived once.
pub fn services() -> &'static [Service] {
    static DOORS: OnceLock<Vec<Service>> = OnceLock::new();
    DOORS.get_or_init(|| doors::doors(types::pool()))
}

/// A command group: its name (`tasks`), what it's for, and its methods' doors, in the .proto's order. A service may
/// make several (MeService: `me`, `avatar` …), and two services one (`sign-ins`).
pub struct Group {
    pub name: String,
    pub about: String,
    pub doors: Vec<&'static Door>,
}

/// Every group: what each is for is its service's doc when the service makes only it, else its verbs.
pub fn groups() -> Vec<Group> {
    let mut out: Vec<Group> = vec![];
    for s in services() {
        let mine: Vec<&str> = s.methods.iter().map(|d| words(d).0).collect();
        for d in s.methods.iter().filter(|d| commanded(d)) {
            let name = words(d).0;
            match out.iter_mut().find(|g| g.name == name) {
                Some(g) => g.doors.push(d),
                None => {
                    let only = mine.iter().all(|n| *n == name) && !s.doc.is_empty();
                    let about = if only { s.doc.clone() } else { String::new() };
                    out.push(Group { name: name.to_string(), about, doors: vec![d] })
                }
            }
        }
    }
    for g in out.iter_mut().filter(|g| g.about.is_empty()) {
        let verbs: Vec<&str> = g.doors.iter().map(|d| words(d).1).collect();
        g.about = format!("{}: {}", g.name, verbs.join(", "));
    }
    out
}

/// Routes an approval card never carries (core's approvals.NEVER, under /v1): a token, a pairing, a device's key, an
/// approval itself. What only people may call there is made in an app alone, never from a machine (James, thread 7431
/// [13870]), so it has no command here; core's table marks its group `app`, and cli_mirror.rs holds the two equal.
const NEVER: [&str; 11] = [
    "/v1/node",
    "/v1/auth",
    "/v1/admin",
    "/v1/stream",
    "/v1/me/pairings",
    "/v1/me/devices",
    "/v1/me/tokens",
    "/v1/me/nodes",
    "/v1/me/machines",
    "/v1/workspaces/*/tokens",
    "/v1/workspaces/*/approvals",
];

/// A method only people may call, at a route an approval card never carries: an app's alone (`pairings create`).
pub fn app_only(d: &Door) -> bool {
    let Some(path) = d.path.as_deref() else { return false };
    let parts: Vec<&str> = path.split(':').next().unwrap_or("").split('/').collect();
    let under = |n: &str| {
        let want: Vec<&str> = n.split('/').collect();
        parts.len() >= want.len() && want.iter().zip(&parts).all(|(w, p)| w == p || (*w == "*" && !p.is_empty()))
    };
    d.callers.iter().all(|c| c == "people") && NEVER.iter().any(|n| under(n))
}

/// Whether a method has a command: not one an app alone makes, and not one on the caller's own machine, which core
/// takes from an agent's session (`from_machine`, TYPES-14: an MCP tool only; `secrets share|add` are hand verbs).
pub fn commanded(d: &Door) -> bool {
    !app_only(d) && !d.from_machine
}

/// `cli` with a command for each group (`posts`) and, under it, one for each method (`posts create`); a group clap
/// has already (`secrets`) gets its methods beside its own verbs.
pub fn with_commands(mut cli: Command) -> Command {
    for g in groups() {
        if cli.find_subcommand(&g.name).is_some() {
            cli = cli.mut_subcommand(&g.name, |own| g.doors.iter().fold(own, |own, d| own.subcommand(command(d))));
        } else {
            let mut c =
                Command::new(g.name.clone()).about(g.about).subcommand_required(true).arg_required_else_help(true);
            for d in &g.doors {
                c = c.subcommand(command(d));
            }
            cli = cli.subcommand(c);
        }
    }
    cli
}

/// A door's command words: `posts`, `create`.
fn words(d: &Door) -> (&str, &str) {
    let mut w = d.cli.split(' ').skip(1);
    (w.next().unwrap_or(""), w.next().unwrap_or(""))
}

/// A field's help: what its comment says, then its limits.
pub fn help(f: &Field) -> String {
    if f.limits.is_empty() {
        f.doc.clone()
    } else {
        format!("{} ({})", f.doc, f.limits.join("; "))
    }
}

/// One method's command: its words, its doc, the usage its door gives; its positional fields as arguments, the rest
/// as flags, each with its type and help. `--json` prints core's answer as it is; `--token` and `--server` (hidden)
/// say who calls, as for `projects`, unless a field has that name (`push-tokens create --token`: $POINTMAN_TOKEN).
pub fn command(d: &Door) -> Command {
    let mut c = Command::new(words(d).1.to_string()).about(d.doc.clone()).override_usage(d.usage.clone());
    for p in &d.positional {
        let Some(f) = d.fields.iter().find(|f| &f.name == p) else { continue };
        let a = Arg::new(p.clone()).value_name(p.clone()).required(f.either.is_none()).help(help(f));
        c = c.arg(if f.typ.starts_with("list of") { a.num_args(1..) } else { a });
    }
    for f in d.fields.iter().filter(|f| !d.positional.contains(&f.name)) {
        let a =
            Arg::new(f.name.clone()).long(kebab(&f.name)).value_name(f.typ.clone()).required(f.required).help(help(f));
        c = c.arg(if f.typ.starts_with("list of") { a.action(ArgAction::Append) } else { a });
    }
    // a required reference: its name or its id (`<task>` or `--task-id`), or both when they agree
    let mut pairs: Vec<&str> = vec![];
    for g in d.fields.iter().filter_map(|f| f.either.as_deref()) {
        if !pairs.contains(&g) {
            pairs.push(g);
        }
    }
    for g in pairs {
        let both = d.fields.iter().filter(|f| f.either.as_deref() == Some(g)).map(|f| f.name.clone());
        c = c.group(ArgGroup::new(format!("{g} (either)")).args(both).required(true).multiple(true));
    }
    let free = |name: &str| !d.fields.iter().any(|f| f.name == name);
    if free("json") {
        c = c.arg(
            Arg::new("json")
                .long("json")
                .action(ArgAction::SetTrue)
                .help("Core's answer as it is: protobuf's standard JSON"),
        );
    }
    for (name, about) in
        [("token", "A person's or agent's token"), ("server", "Core's URL")].into_iter().filter(|(n, _)| free(n))
    {
        c = c.arg(Arg::new(name).long(name).hide(true).help(about));
    }
    c
}

/// Whether `pointman <group> <verb>` is a method's command.
pub fn is_method(group: &str, verb: &str) -> bool {
    services().iter().flat_map(|s| &s.methods).any(|d| words(d) == (group, verb) && commanded(d))
}

/// The door of the command `m` holds, and that command's own matches, when it's one of these.
pub fn matched(m: &ArgMatches) -> Option<(&'static Door, &ArgMatches)> {
    let (group, sub) = m.subcommand()?;
    let (verb, args) = sub.subcommand()?;
    // only a door with a command: a from_machine one's words may be a hand verb's (`secrets share`), which clap matched
    let door = services().iter().flat_map(|s| &s.methods).find(|d| words(d) == (group, verb) && commanded(d))?;
    Some((door, args))
}

/// Run the method's command: its request from the arguments, sent to core's route, core's answer printed.
pub fn run(d: &Door, m: &ArgMatches) -> Result<()> {
    let given =
        |id: &str| -> Vec<String> { m.get_many::<String>(id).map(|v| v.cloned().collect()).unwrap_or_default() };
    let own = |id: &str| m.try_get_one::<String>(id).ok().flatten().filter(|_| !d.fields.iter().any(|f| f.name == id));
    let core = connect(d, own("token").map(String::as_str), own("server").map(String::as_str))?;
    let ws = if in_workspace(d)? { Some(api::workspace(&core)?) } else { None };
    let args: Vec<(&Field, Vec<String>)> = d.fields.iter().map(|f| (f, given(&f.name))).collect();
    let req = request(d, ws.as_deref(), &args)?;
    let (path, query) = route(d, &req, &args)?;
    let body = (d.place == "body").then_some(&req);
    let (status, out) = core.request(&d.http, &format!("{path}{query}"), body, &[])?;
    if status >= 400 {
        bail!("server: {}", out["message"].as_str().unwrap_or("no reason given"));
    }
    let out = answer(d, &out)?;
    let json = m.try_get_one::<bool>("json").ok().flatten().copied().unwrap_or(false);
    if json {
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else {
        println!("{}", super::printer::readable(&d.output, &out)?);
    }
    Ok(())
}

/// One method's call from the CLI's own commands (TYPES-12: every call core answers is a typed one), by its full name
/// (`HealthService.CheckHealth`): `req` in protobuf's standard JSON, checked against its message; the workspace is
/// the caller's when the request has one and doesn't say. The answer is read as the method's response message.
pub fn call(core: &Core, method: &str, req: Value) -> Result<Value> {
    let (status, out) = send(core, method, req)?;
    if status >= 400 {
        bail!("server: {}", out["message"].as_str().unwrap_or("no reason given"));
    }
    Ok(out)
}

/// [`call`] with core's status, for a caller that reads what an error holds (a file's `problems`, a conflict's
/// `current`): the answer read as the method's response, else core's error as /v1 gives it (`{"code", "message",
/// …}`).
pub fn send(core: &Core, method: &str, mut req: Value) -> Result<(u16, Value)> {
    let d = door_of(method)?;
    let pool = types::pool();
    if in_workspace(d)? && req.get("workspace").is_none() {
        req["workspace"] = json!({"id": api::workspace(core)?});
    }
    let idx = pool.message_index(&d.input).with_context(|| format!("no {} in the API's descriptors", d.input))?;
    DynamicMessage::from_json(pool.clone(), idx, &req.to_string())
        .with_context(|| format!("{method}: not a {}: {req}", d.input))?;
    // the fields the request has, as route() reads them from it (a page's, its query)
    let given: Vec<(&Field, Vec<String>)> = d
        .fields
        .iter()
        .map(|f| {
            let has = leaf(pool, &d.input, &f.at).is_ok_and(|(names, _)| {
                let mut v = &req;
                names.iter().all(|n| {
                    v = &v[n.as_str()];
                    !v.is_null()
                })
            });
            (f, if has { vec![String::new()] } else { vec![] })
        })
        .collect();
    let (path, query) = route(d, &req, &given)?;
    let body = (d.place == "body").then_some(&req);
    let (status, out) = core.request(&d.http, &format!("{path}{query}"), body, &[])?;
    if status >= 400 {
        return Ok((status, out));
    }
    Ok((status, answer(d, &out)?))
}

/// A method's door by its full name (`PostService.CreatePost`).
pub fn door_of(method: &str) -> Result<&'static Door> {
    let (service, name) = method.split_once('.').with_context(|| format!("{method}: Service.Method"))?;
    services()
        .iter()
        .filter(|s| s.service == service)
        .flat_map(|s| &s.methods)
        .find(|d| d.method == name)
        .with_context(|| format!("no {method} in the API's descriptors"))
}

/// A list method's `list` across all its pages, as [`call`] gets each: its `page.next` asked for as `page.after`
/// until there's none. A call on a card asks for `"page": {"limit": 200}`, the most a page holds, so one call
/// is all it takes.
pub fn every(core: &Core, method: &str, mut req: Value, list: &str) -> Result<Vec<Value>> {
    let mut out = vec![];
    loop {
        let got = call(core, method, req.clone())?;
        out.extend(got[list].as_array().cloned().unwrap_or_default());
        match got["page"]["next"].as_str() {
            Some(next) if req["page"]["after"] == next => bail!("{method}: core gave page {next} twice"),
            Some(next) => req["page"]["after"] = json!(next),
            None => return Ok(out),
        }
    }
}

/// True when this call is a method's route (api.rs checks each call the CLI makes against what it knows).
pub fn routed(method: &str, path: &str) -> bool {
    services().iter().flat_map(|s| &s.methods).any(|d| {
        let patterns =
            [&d.path, &d.twin].into_iter().flatten().map(|p| format!("{BASE}{}", p.replace("{workspace.id}", "{ws}")));
        d.http == method && patterns.into_iter().any(|p| api::matches(&p, path))
    })
}

/// Whether the method acts in a workspace (its request has one: the caller's), or outside one (`me`'s own).
fn in_workspace(d: &Door) -> Result<bool> {
    let msg =
        types::pool().message_by_name(&d.input).with_context(|| format!("no {} in the API's descriptors", d.input))?;
    Ok(msg.field_by_name("workspace").is_some())
}

/// The reads a person's terminal makes as them, though nodes may make them: core answers each caller with its own.
const YOURS: [&str; 2] = ["ListSecrets", "GetSecret"];

/// Core as whoever runs the command (TYPES-24): the token given (`--token`, $POINTMAN_TOKEN); else, in an agent's run
/// (MB_RUN_ID), this machine's own token where nodes may make the call, and never its person (a run never acts as
/// them: no card on their phone); else, in a person's terminal, them on their device for what only people may do
/// (DeletePost), this machine's own token for a read nodes may make (ListExtensions; not the vault's, [`YOURS`]) or a call only
/// machines and agents may, and them on their device again for the rest, so a write from a terminal is theirs. agent.toml's
/// projects_token reaches only the project files since the switch (board.rs's Projects), so it isn't used here.
fn connect(d: &Door, token: Option<&str>, server: Option<&str>) -> Result<Core> {
    let command = d.cli.trim_start_matches("pointman ");
    let may = |who: &str| d.callers.iter().any(|c| c == who);
    if let Some(core) = super::board::given(token, server)? {
        return Ok(core);
    }
    if crate::config::env("RUN_ID").is_some() {
        if may("nodes") {
            return super::board()?.core(None);
        }
        bail!(
            "pointman {command} would act as this machine's person, which an agent's run never does: give the \
             agent's token with --token or $POINTMAN_TOKEN"
        );
    }
    if d.callers.iter().all(|c| c == "people") {
        return as_person(d);
    }
    // the vault's reads are theirs too (MB-928): core shows a machine only the secrets it stored or was given, so
    // with its own token `secrets list` said "None." in the terminal of someone whose vault is full
    if may("nodes") && (d.http == "GET" || !may("people")) && !(may("people") && YOURS.contains(&d.method.as_str())) {
        return super::board()?.core(None);
    }
    if may("people") {
        return as_person(d);
    }
    bail!("pointman {command} is an agent's: give its token with --token or $POINTMAN_TOKEN")
}

/// This machine's person, once their device approves the one call: its summary, the method's first sentence.
fn as_person(d: &Door) -> Result<Core> {
    let summary = d.doc.split_inclusive(". ").next().unwrap_or(&d.doc).trim().to_string();
    // (by a name, the twin's route: TYPES-20)
    let mut card = api::Card::new(summary, 1);
    for p in [&d.path, &d.twin].into_iter().flatten() {
        card = card.route(&d.http, &format!("{BASE}{p}").replace("{workspace.id}", "{ws}"));
    }
    super::board()?.as_person(card)
}

/// The request, in standard JSON: the workspace's (when it acts in one), then each argument given, where its field
/// is, as its type reads it; checked against the request's message.
pub fn request(d: &Door, ws: Option<&str>, args: &[(&Field, Vec<String>)]) -> Result<Value> {
    let pool = types::pool();
    let mut req = match ws {
        Some(ws) => json!({"workspace": {"id": ws}}),
        None => json!({}),
    };
    for (f, given) in args.iter().filter(|(_, g)| !g.is_empty()) {
        if let Some(half) = f.half.as_deref() {
            reference(pool, d, f, half, given, &mut req)?;
            continue;
        }
        let (names, kind) = leaf(pool, &d.input, &f.at)?;
        let value = match kind {
            FieldKind::List(k) => Value::Array(given.iter().map(|g| read(pool, k, g, &f.name)).collect::<Result<_>>()?),
            FieldKind::Singular(k) => read(pool, k, &given[0], &f.name)?,
            FieldKind::Map { value, .. } => map(pool, value, given, &f.name)?,
        };
        let mut at = &mut req;
        for n in &names[..names.len() - 1] {
            at = at.as_object_mut().expect("an object").entry(n.clone()).or_insert_with(|| json!({}));
        }
        let last = names.last().expect("a field").as_str();
        match (&mut at[last], value) {
            // a map's entries and its keys taken off (`--values`, `--values-remove`) go in one object
            (Value::Object(have), Value::Object(more)) => have.extend(more),
            (slot, value) => *slot = value,
        }
    }
    let idx = pool.message_index(&d.input).with_context(|| format!("no {} in the API's descriptors", d.input))?;
    DynamicMessage::from_json(pool.clone(), idx, &req.to_string())
        .with_context(|| format!("{}: these arguments don't make a {}", d.cli, d.input))?;
    Ok(req)
}

/// A reference's half as given (TYPES-20): `--task MB-12` sets the request's `task.name`, `--task-id task_412` (or
/// its number) its `task.id`; a list's go in as one each (`--reviewers scene --reviewers-ids mem_7`: two). A name's
/// leading @ or # comes off: the wire has neither.
fn reference(pool: &DescriptorPool, d: &Door, f: &Field, half: &str, given: &[String], req: &mut Value) -> Result<()> {
    let (names, kind) = leaf(pool, &d.input, &f.at[..f.at.len() - 1])?;
    let (FieldKind::Singular(SingularKind::Message(idx)) | FieldKind::List(SingularKind::Message(idx))) = kind else {
        bail!("--{}: {} isn't a reference", kebab(&f.name), names.join("."))
    };
    let prefix = id_prefix(pool.message(idx)).unwrap_or_default();
    let text = |g: &str| {
        if half == "id" {
            id(&prefix, g)
        } else {
            g.strip_prefix(['@', '#']).unwrap_or(g).to_string()
        }
    };
    let mut at = &mut *req;
    for n in &names[..names.len() - 1] {
        at = at.as_object_mut().expect("an object").entry(n.clone()).or_insert_with(|| json!({}));
    }
    at = at.as_object_mut().expect("an object").entry(names.last().expect("a field").clone()).or_insert(Value::Null);
    if matches!(kind, FieldKind::List(_)) {
        if !at.is_array() {
            *at = json!([]);
        }
        let items = at.as_array_mut().expect("a list");
        items.extend(given.iter().map(|g| Value::Object(Map::from_iter([(half.to_string(), json!(text(g)))]))));
    } else {
        if !at.is_object() {
            *at = json!({});
        }
        at[half] = json!(text(&given[0]));
    }
    Ok(())
}

/// A map's entries as typed, `key=value` each (its value as its type reads it); a `_remove` input's are its keys,
/// each sent as null, which takes it off (UpdateConfig's `values`).
fn map(pool: &DescriptorPool, value: SingularKind, given: &[String], name: &str) -> Result<Value> {
    let mut out = Map::new();
    for g in given {
        if name.ends_with("_remove") {
            out.insert(g.clone(), Value::Null);
            continue;
        }
        let Some((k, v)) = g.split_once('=') else { bail!("--{}: key=value, not {g:?}", kebab(name)) };
        out.insert(k.to_string(), read(pool, value, v, name)?);
    }
    Ok(Value::Object(out))
}

/// The field at `at` (its names from the request down): its JSON names on the way, and its kind.
fn leaf(pool: &DescriptorPool, input: &str, at: &[String]) -> Result<(Vec<String>, FieldKind)> {
    let mut msg = pool.message_by_name(input).with_context(|| format!("no {input} in the API's descriptors"))?;
    let mut names = vec![];
    for (i, n) in at.iter().enumerate() {
        let f = msg.field_by_name(n).with_context(|| format!("{} has no field {n}", msg.full_name()))?;
        names.push(f.json_name().to_string());
        if i + 1 == at.len() {
            return Ok((names, f.kind()));
        }
        let FieldKind::Singular(SingularKind::Message(idx)) = f.kind() else { bail!("{n} isn't a message") };
        msg = pool.message(idx);
    }
    bail!("no field to put it in")
}

/// One argument as its field's type reads it, in standard JSON.
fn read(pool: &DescriptorPool, kind: SingularKind, text: &str, name: &str) -> Result<Value> {
    let flag = || format!("--{}", kebab(name));
    Ok(match kind {
        SingularKind::Scalar(ScalarType::String) => json!(text),
        SingularKind::Scalar(ScalarType::Bool) => match text {
            "true" | "yes" => json!(true),
            "false" | "no" => json!(false),
            _ => bail!("{}: true or false, not {text:?}", flag()),
        },
        SingularKind::Scalar(ScalarType::Bytes) => bail!("{}: bytes aren't taken from the command line", flag()),
        SingularKind::Scalar(ScalarType::Double | ScalarType::Float) => {
            json!(text.parse::<f64>().with_context(|| format!("{}: a number, not {text:?}", flag()))?)
        }
        // 64-bit integers are strings in standard JSON
        SingularKind::Scalar(ScalarType::Int64 | ScalarType::Sint64 | ScalarType::Sfixed64) => {
            json!(text.parse::<i64>().with_context(|| format!("{}: a whole number, not {text:?}", flag()))?.to_string())
        }
        SingularKind::Scalar(ScalarType::Uint64 | ScalarType::Fixed64) => {
            json!(text.parse::<u64>().with_context(|| format!("{}: a whole number, not {text:?}", flag()))?.to_string())
        }
        SingularKind::Scalar(_) => {
            json!(text.parse::<i64>().with_context(|| format!("{}: a whole number, not {text:?}", flag()))?)
        }
        SingularKind::Enum(idx) => {
            // as people type it (`good`) or as it's named (TONE_GOOD)
            let e = pool.enumeration(idx);
            let short = e.full_name().rsplit('.').next().unwrap_or("");
            let prefix = format!("{}_", doors::snake(short).to_uppercase());
            let named = e.values().iter().map(|v| v.name()).find(|n| {
                !n.ends_with("UNSPECIFIED")
                    && (n.eq_ignore_ascii_case(text) || n.strip_prefix(&prefix) == Some(&text.to_uppercase()))
            });
            json!(named.with_context(|| format!("{}: no {short} {text:?}", flag()))?)
        }
        SingularKind::Message(idx) => message(pool, pool.message(idx), text, &flag())?,
    })
}

/// An argument whose field is a message: an id as its text, a ref as its id or name, a block as words or a file, a
/// time as it's written; any other message as its JSON, or `@file.json`.
fn message(_pool: &DescriptorPool, msg: &MessageDescriptor, text: &str, flag: &str) -> Result<Value> {
    // a reference that isn't a door's pair (a map's value): an id by its shape, which a name never has, else a name
    if let Some(prefix) = id_prefix(msg) {
        let named = msg.field_by_name("name").is_some();
        let by_id = !named || text.starts_with(&format!("{prefix}_")) || text.bytes().all(|b| b.is_ascii_digit());
        return Ok(if by_id { json!({"id": id(&prefix, text)}) } else { json!({"name": text}) });
    }
    match msg.full_name() {
        "pointman.v1.Block" => return block(text),
        // any value: JSON when it is one (true, 3, ["a"]), else the text itself
        "google.protobuf.Value" => return Ok(serde_json::from_str(text).unwrap_or_else(|_| json!(text))),
        "google.protobuf.Timestamp" | "google.protobuf.Duration" => return Ok(json!(text)),
        "google.type.Date" => {
            let parts: Vec<u32> = text.split('-').filter_map(|p| p.parse().ok()).collect();
            let [year, month, day] = parts[..] else { bail!("{flag}: a date is YYYY-MM-DD, not {text:?}") };
            return Ok(json!({"year": year, "month": month, "day": day}));
        }
        _ => {}
    }
    json_of(text).with_context(|| format!("{flag}: a {} as JSON, or @file.json", msg.full_name()))
}

/// A reference's id prefix (`post` makes post_19443): our option `id_prefix` on its Ref, read by reflection; none for
/// a kind whose id isn't a prefix and a number (an extension's), or any other message.
pub(crate) fn id_prefix(msg: &MessageDescriptor) -> Option<String> {
    use buffa::ExtensionSet;
    let first_id = msg.fields().first().is_some_and(|f| f.name() == "id");
    let prefix = msg.options().and_then(|o| o.extension(&types::pointman::v1::__buffa::ext::ID_PREFIX));
    prefix.filter(|p| first_id && !p.is_empty())
}

/// An id as it's typed: its text (post_19443), or its number with the type's prefix.
pub(crate) fn id(prefix: &str, text: &str) -> String {
    if !prefix.is_empty() && !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) {
        format!("{prefix}_{text}")
    } else {
        text.to_string()
    }
}

/// A post's argument (James, 5918): its words are a text block, and `@file.json` a block from that file.
fn block(text: &str) -> Result<Value> {
    match file_arg(text) {
        Some(path) => json_of(text).with_context(|| format!("{path}: a block, in JSON")),
        None => Ok(json!({"text": {"markdown": text}})),
    }
}

/// `@x.json` as one word: a file's name (an @mention in words isn't one).
fn file_arg(text: &str) -> Option<&str> {
    text.strip_prefix('@').filter(|p| p.ends_with(".json") && !p.chars().any(char::is_whitespace))
}

/// JSON as typed, or from `@file.json`.
fn json_of(text: &str) -> Result<Value> {
    let text = match file_arg(text) {
        Some(path) => std::fs::read_to_string(path).with_context(|| format!("can't read {path}"))?,
        None => text.to_string(),
    };
    Ok(serde_json::from_str(&text)?)
}

/// The route's path under [`BASE`], each `{variable}` the request's value there (an id as its text), and the query
/// of what isn't in the path, when the request goes in the query (GET, DELETE): an id as its text, a reference by its
/// field's name (`task=MB-12`, `in_thread=post_7`), the page's `after` and `limit` by their names. A named kind given by its
/// name alone, where the path wants its id, goes to the door's twin instead (`…/tasks:get?task=MB-12`; TYPES-20),
/// or, where it has none (`…/projects/{project.id}/file`), puts its name in the id's place.
pub fn route(d: &Door, req: &Value, args: &[(&Field, Vec<String>)]) -> Result<(String, String)> {
    let Some(pattern) = d.path.as_deref() else { bail!("{} has no route", d.method) };
    let pool = types::pool();
    let input = pool.message_by_name(&d.input).with_context(|| format!("no {}", d.input))?;
    let at = |var: &str| {
        let mut v = req;
        for n in var.split('.') {
            let json = input.field_by_name(n).map(|f| f.json_name().to_string()).unwrap_or_else(|| n.to_string());
            v = &v[json.as_str()];
        }
        plain(v)
    };
    // the reference the twin leaves out of the path (the last part's), when it has a name and no id
    let by_name = d.twin.as_deref().and_then(|_| {
        let last = pattern.rsplit('/').next().unwrap_or("");
        let var = last.strip_prefix('{')?.split_once(".id}")?.0;
        (at(&format!("{var}.id")).is_none()).then_some(var)
    });
    let mut path = String::from(BASE);
    for (i, part) in by_name.and(d.twin.as_deref()).unwrap_or(pattern).split('{').enumerate() {
        let Some((var, rest)) = part.split_once('}').filter(|_| i > 0) else {
            path.push_str(part);
            continue;
        };
        // (a named kind given by its name where the path has no twin: the name in its place, which core reads as one)
        let named = || var.strip_suffix(".id").and_then(|f| at(&format!("{f}.name")));
        let text = at(var).or_else(named).with_context(|| format!("{}: no {var} for its route", d.cli))?;
        path.push_str(&api::part(&text));
        path.push_str(rest);
    }
    let mut pairs: Vec<(String, String)> = vec![];
    if let (Some(var), "query") = (by_name, d.place.as_str()) {
        let name = at(&format!("{var}.name")).with_context(|| format!("{}: no {var} for its route", d.cli))?;
        pairs.push((var.to_string(), name));
    }
    if d.place == "query" {
        for (f, given) in args.iter().filter(|(f, g)| d.rest.contains(&f.name) && !g.is_empty()) {
            let (names, _) = leaf(pool, &d.input, &f.at)?;
            let mut v = req;
            for n in &names {
                v = &v[n.as_str()];
            }
            let values = match v {
                Value::Array(items) => items.iter().map(plain).collect::<Option<Vec<_>>>(),
                v => plain(v).map(|t| vec![t]),
            };
            let values = values.with_context(|| format!("--{}: {given:?} doesn't go in a query", kebab(&f.name)))?;
            // a reference by its field's name, either half: core reads which by its shape (`task=MB-12`, `task=task_412`)
            let key = if f.half.is_some() { f.at[..f.at.len() - 1].join(".") } else { f.name.clone() };
            pairs.extend(values.into_iter().map(|t| (key.clone(), t)));
        }
    }
    let pairs: Vec<(&str, &str)> = pairs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    Ok((path, api::query(&pairs)))
}

/// A value as one word: text, a number, true or false.
fn plain(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// Core's answer read as the method's response (fields and enum values a later core added skipped), in standard JSON.
pub fn answer(d: &Door, out: &Value) -> Result<Value> {
    let pool = types::pool();
    let idx = pool.message_index(&d.output).with_context(|| format!("no {} in the API's descriptors", d.output))?;
    let mut out = if out.is_null() { Value::Object(Map::new()) } else { out.clone() };
    drop_unknown_enums(pool, idx, &mut out);
    let msg = DynamicMessage::from_json_ignoring_unknown(pool.clone(), idx, &out.to_string())
        .with_context(|| format!("core's answer isn't a {}", d.output))?;
    Ok(serde_json::from_str(&msg.to_json()?)?)
}

/// A later core's enum values this build doesn't know, dropped as its unknown fields are (protobuf's JSON rule when
/// unknown fields are ignored): a field naming none of its enum's values, and such items of a list or a map
/// (TYPES-22: 0.2.0's CLI couldn't read ListJobs once core's members could be KIND_ROBOT).
fn drop_unknown_enums(pool: &DescriptorPool, idx: MessageIndex, v: &mut Value) {
    let Value::Object(map) = v else { return };
    let md = pool.message(idx);
    if md.full_name().starts_with("google.protobuf.") {
        return; // Struct, Value, Any and the rest: their JSON isn't fields
    }
    map.retain(|key, val| {
        let Some(fd) = md.field_by_name(key) else { return true };
        match fd.kind() {
            FieldKind::Singular(k) => known(pool, k, val),
            FieldKind::List(k) => {
                if let Value::Array(items) = val {
                    items.retain_mut(|i| known(pool, k, i));
                }
                true
            }
            FieldKind::Map { value: k, .. } => {
                if let Value::Object(m) = val {
                    m.retain(|_, i| known(pool, k, i));
                }
                true
            }
        }
    });
}

/// Whether `v` stays: false for an enum's name this build hasn't got; a message is cleaned of its own on the way.
fn known(pool: &DescriptorPool, k: SingularKind, v: &mut Value) -> bool {
    match k {
        SingularKind::Enum(e) => !matches!(v, Value::String(s) if pool.enumeration(e).value_by_name(s).is_none()),
        SingularKind::Message(m) => {
            drop_unknown_enums(pool, m, v);
            true
        }
        SingularKind::Scalar(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn door(cli: &str) -> &'static Door {
        services().iter().flat_map(|s| &s.methods).find(|d| d.cli == cli).unwrap()
    }

    fn args<'a>(d: &'a Door, given: &[(&str, &[&str])]) -> Vec<(&'a Field, Vec<String>)> {
        d.fields
            .iter()
            .map(|f| {
                let g =
                    given.iter().find(|(n, _)| *n == f.name).map(|(_, v)| v.iter().map(|s| s.to_string()).collect());
                (f, g.unwrap_or_default())
            })
            .collect()
    }

    #[test]
    fn agents_register_and_update_take_any_client_extension_id() {
        for cli in ["pointman agents register", "pointman agents update"] {
            let d = door(cli);
            let field = d.fields.iter().find(|f| f.name == "client_extension").unwrap();
            assert_eq!(field.half.as_deref(), Some("id"));
            for id in ["codex", "grok", "zcode", "my-custom-client"] {
                let req = request(d, Some("ws_1"), &args(d, &[("client_extension", &[id])])).unwrap();
                let client =
                    if cli.ends_with("update") { &req["changes"]["clientExtension"] } else { &req["clientExtension"] };
                assert_eq!(*client, json!({"id": id}), "{cli}: {req}");
            }
        }
        let d = door("pointman agents get");
        let out = json!({"agent": {"id": "mem_7", "clientExtension": {"id": "grok"}},
                         "linked": {"members": [{"id": "mem_7", "clientExtension": {"id": "grok"}}]}});
        assert_eq!(answer(d, &out).unwrap(), out);
        let old = json!({"agent": {"id": "mem_7", "clientExtension": "CLIENT_CODEX"}});
        assert!(answer(d, &old).is_err());
        let retired = json!({"agent": {"id": "mem_7", "client": "CLIENT_CODEX"}});
        assert_eq!(answer(d, &retired).unwrap(), json!({"agent": {"id": "mem_7"}}));
    }

    #[test]
    fn an_answer_with_an_enum_value_this_build_lacks_still_reads() {
        // a later core's member kind (TYPES-22): the field reads as unset, its neighbours as they came
        let d = door("pointman members get");
        let out = json!({"member": {"id": "mem_9", "handle": "spacesheep", "kind": "KIND_FROM_LATER",
                                    "role": "ROLE_AGENT"}});
        let got = answer(d, &out).unwrap();
        assert_eq!(got["member"]["handle"], "spacesheep");
        assert_eq!(got["member"]["role"], "ROLE_AGENT");
        assert!(got["member"].get("kind").is_none(), "{got}");
        // the case that found it: a job list whose linked members include a robot, read by a 0.2.0 CLI
        let d = door("pointman jobs list");
        let out = json!({"jobs": [], "linked": {"members": [
            {"id": "mem_1", "kind": "KIND_PERSON", "handle": "james"},
            {"id": "mem_2", "kind": "KIND_FROM_LATER", "handle": "mac"}]}});
        let got = answer(d, &out).unwrap();
        let members = got["linked"]["members"].as_array().unwrap();
        assert_eq!(members.len(), 2, "{got}");
        assert_eq!((members[0]["kind"].as_str(), members[1]["handle"].as_str()), (Some("KIND_PERSON"), Some("mac")));
        assert!(members[1].get("kind").is_none(), "{got}");
    }

    #[test]
    fn a_post_from_its_words_and_flags() {
        let d = door("pointman posts create");
        let a = args(
            d,
            &[
                ("blocks", &["Release 50 is live.", "@shipwright: done"]),
                ("channel", &["5918"]),
                ("reply_to", &["post_19443"]),
                ("task", &["TYPES-4"]),
            ],
        );
        let req = request(d, Some("ws_1"), &a).unwrap();
        assert_eq!(
            req,
            json!({"workspace": {"id": "ws_1"}, "channel": {"id": "ch_5918"},
                   "blocks": [{"text": {"markdown": "Release 50 is live."}}, {"text": {"markdown": "@shipwright: done"}}],
                   "replyTo": {"id": "post_19443"}, "task": {"name": "TYPES-4"}})
        );
        assert_eq!(route(d, &req, &a).unwrap(), ("/v1/workspaces/ws_1/posts".into(), String::new()));
        // a task by its id (`--task-id`), or its number; both halves when both are given (TYPES-20)
        for t in ["task_412", "412"] {
            let a = args(d, &[("blocks", &["x"]), ("channel", &["ch_1"]), ("task_id", &[t])]);
            assert_eq!(request(d, Some("ws_1"), &a).unwrap()["task"], json!({"id": "task_412"}));
        }
        let a =
            args(d, &[("blocks", &["x"]), ("channel", &["ch_1"]), ("task", &["MB-12"]), ("task_id", &["task_412"])]);
        assert_eq!(request(d, Some("ws_1"), &a).unwrap()["task"], json!({"id": "task_412", "name": "MB-12"}));
        // a list's names and ids, one reference each; a leading @ off a name
        let a = args(d, &[("blocks", &["x"]), ("channel", &["ch_1"]), ("needs", &["@scene"]), ("needs_ids", &["7"])]);
        assert_eq!(request(d, Some("ws_1"), &a).unwrap()["needs"], json!([{"name": "scene"}, {"id": "mem_7"}]));
    }

    #[test]
    fn a_post_takes_its_links_and_never_the_nodes_own_field() {
        // `as_extension` is set by the node alone (options.proto `set_by`, EXT-83): no flag for it
        let d = door("pointman posts create");
        let flags: Vec<&str> = d.fields.iter().map(|f| f.name.as_str()).collect();
        assert!(flags.contains(&"links") && !flags.contains(&"as_extension"), "{flags:?}");
    }

    #[test]
    fn a_block_from_a_file() {
        let dir = std::env::temp_dir().join(format!("pm-typed-block-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("chart.json");
        std::fs::write(&file, r#"{"chart": {"type": "TYPE_STAT", "title": "Tests"}}"#).unwrap();
        let at = format!("@{}", file.display());
        let d = door("pointman posts create");
        let req = request(d, Some("ws_1"), &args(d, &[("blocks", &[&at]), ("channel", &["ch_1"])])).unwrap();
        assert_eq!(req["blocks"], json!([{"chart": {"type": "TYPE_STAT", "title": "Tests"}}]));
        // a block that isn't one is said before anything is sent
        std::fs::write(&file, r#"{"chart": {"colour": "red"}}"#).unwrap();
        let e = request(d, Some("ws_1"), &args(d, &[("blocks", &[&at]), ("channel", &["ch_1"])])).unwrap_err();
        assert!(format!("{e:#}").contains("don't make a pointman.v1.CreatePostRequest"), "{e:#}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reads_go_in_the_path_and_query() {
        let d = door("pointman posts list");
        let a = args(d, &[("channel", &["ch_868"]), ("after", &["c2"]), ("limit", &["20"])]);
        let req = request(d, Some("ws_1"), &a).unwrap();
        assert_eq!(
            req,
            json!({"workspace": {"id": "ws_1"}, "channel": {"id": "ch_868"},
                               "page": {"after": "c2", "limit": 20}})
        );
        assert_eq!(
            route(d, &req, &a).unwrap(),
            ("/v1/workspaces/ws_1/posts".into(), "?channel=ch_868&after=c2&limit=20".into())
        );
        for (cli, method) in [("pointman posts get", "GET"), ("pointman posts delete", "DELETE")] {
            let d = door(cli);
            assert_eq!(d.http, method);
            let a = args(d, &[("post", &["19443"])]);
            let req = request(d, Some("ws_1"), &a).unwrap();
            assert_eq!(route(d, &req, &a).unwrap(), ("/v1/workspaces/ws_1/posts/post_19443".into(), String::new()));
        }
        let e = request(d, Some("ws_1"), &args(d, &[("channel", &["ch_1"]), ("limit", &["many"])])).unwrap_err();
        assert_eq!(e.to_string(), "--limit: a whole number, not \"many\"");
        // a reference in the path (TYPES-20): its id there; by its name, the door's twin with the name in the query
        // (or the body), or, with no twin, the name in the id's place
        for (cli, field, given, path, query) in [
            ("pointman project-files get", "project", "MB", "/v1/workspaces/ws_1/projects/MB/file", ""),
            (
                "pointman project-files get",
                "project_id",
                "project_5",
                "/v1/workspaces/ws_1/projects/project_5/file",
                "",
            ),
            ("pointman workflows get", "workflow", "canary", "/v1/workspaces/ws_1/workflows:get", "?workflow=canary"),
            ("pointman tasks get", "task", "MB-12", "/v1/workspaces/ws_1/tasks:get", "?task=MB-12"),
            ("pointman tasks get", "task_id", "412", "/v1/workspaces/ws_1/tasks/task_412", ""),
        ] {
            let d = door(cli);
            let a = args(d, &[(field, &[given])]);
            let req = request(d, Some("ws_1"), &a).unwrap();
            assert_eq!(route(d, &req, &a).unwrap(), (path.into(), query.into()), "{cli} {given}");
        }
        // a write by a name: the twin, the name in the body
        let d = door("pointman tasks move");
        let a = args(d, &[("task", &["MB-12"]), ("to", &["GTM"])]);
        let req = request(d, Some("ws_1"), &a).unwrap();
        assert_eq!(req["task"], json!({"name": "MB-12"}));
        assert_eq!(route(d, &req, &a).unwrap(), ("/v1/workspaces/ws_1/tasks:move".into(), String::new()));
    }

    #[test]
    fn each_route_is_a_call_the_cli_knows() {
        for d in services().iter().flat_map(|s| &s.methods) {
            for p in [&d.path, &d.twin].into_iter().flatten() {
                let path = format!("{BASE}{p}").replace("{workspace.id}", "{ws}");
                assert!(routed(&d.http, &path), "{} {path}", d.http);
            }
        }
        assert!(routed("GET", "/v1/workspaces/ws_1/posts/post_19443"));
        assert!(!routed("PUT", "/v1/workspaces/ws_1/posts/post_19443"));
        assert!(!routed("GET", "/v1/workspaces/ws_1/nothing"));
    }

    /// What only an app can do has no command: a pairing, a device's key, an approval.
    #[test]
    fn what_only_an_app_does_has_no_command() {
        let app: Vec<&str> =
            services().iter().flat_map(|s| &s.methods).filter(|d| app_only(d)).map(|d| d.cli.as_str()).collect();
        for cli in ["pointman pairings create", "pointman devices join", "pointman approvals approve"] {
            assert!(app.contains(&cli), "{cli}: {app:?}");
        }
        assert!(!app_only(door("pointman posts delete")), "a person's, through the card");
        assert!(!app_only(door("pointman agents list")));
        let cli = with_commands(Command::new("pointman"));
        assert!(cli.find_subcommand("pairings").is_none() && cli.find_subcommand("approvals").is_none());
    }

    /// The groups clap has too are [`SHARED`]: clap's own verbs there beside the methods', none of the same name.
    #[test]
    fn shared_groups_are_the_ones_clap_has_too() {
        let own = <crate::Cli as clap::CommandFactory>::command();
        let mut both: Vec<String> =
            groups().into_iter().map(|g| g.name).filter(|n| own.find_subcommand(n).is_some()).collect();
        both.sort();
        assert_eq!(both, SHARED);
        for g in groups().iter().filter(|g| SHARED.contains(&g.name.as_str())) {
            let mine = own.find_subcommand(&g.name).unwrap();
            for d in &g.doors {
                let verb = words(d).1;
                assert!(mine.find_subcommand(verb).is_none(), "`pointman {} {verb}` is clap's and a method's", g.name);
            }
        }
    }

    /// A map's entries as key=value, and a `_remove`'s keys as null; a value is JSON when it is one.
    #[test]
    fn a_map_from_its_entries() {
        let d = door("pointman config update");
        let a =
            args(d, &[("values", &["app.theme=blacklight", "app.panes.max=3", "app.ok=true"]), ("version", &["7"])]);
        let req = request(d, None, &a).unwrap();
        assert_eq!(
            req,
            json!({"version": 7, "values": {"app.theme": "blacklight", "app.panes.max": 3, "app.ok": true}})
        );
        let e = request(d, None, &args(d, &[("values", &["app.theme"])])).unwrap_err();
        assert_eq!(e.to_string(), "--values: key=value, not \"app.theme\"");
        let pool = types::pool();
        let kind = SingularKind::Message(pool.message_index("google.protobuf.Value").unwrap());
        assert_eq!(map(pool, kind, &["app.theme".into()], "values_remove").unwrap(), json!({"app.theme": null}));
    }

    /// A list field changes by its `_add` and `_remove`, each flag given as often as there are items.
    #[test]
    fn a_list_changes_by_its_add_and_remove() {
        let d = door("pointman tasks update");
        let a = args(d, &[("task", &["MB-12"]), ("labels_add", &["voice", "ios"]), ("doers_remove", &["@loupe"])]);
        let req = request(d, Some("ws_1"), &a).unwrap();
        assert_eq!(req["labelsAdd"], json!(["voice", "ios"]));
        let cmd = command(d);
        let m = cmd
            .try_get_matches_from([
                "update",
                "MB-12",
                "--labels-add",
                "voice",
                "--labels-add",
                "ios",
                "--labels-remove",
                "old",
            ])
            .unwrap();
        let got: Vec<&String> = m.get_many::<String>("labels_add").unwrap().collect();
        assert_eq!(got, ["voice", "ios"]);
    }

    #[test]
    fn the_answer_is_read_as_its_message() {
        let d = door("pointman posts get");
        let out = json!({"post": {"id": "post_1", "createdAt": "2026-10-23T10:11:00Z", "later": 1},
                         "linked": {}});
        assert_eq!(
            answer(d, &out).unwrap(),
            json!({"post": {"id": "post_1", "createdAt": "2026-10-23T10:11:00Z"}, "linked": {}})
        );
        assert!(answer(d, &json!({"post": {"id": 7}})).is_err());
        assert_eq!(answer(door("pointman posts delete"), &Value::Null).unwrap(), json!({}));
    }

    /// Each command's usage, arguments, flags and help are what core's derivation gives (proto/tools/surfaces.py),
    /// for every method of every service: the commands clap has, as main.rs adds them.
    #[test]
    fn each_command_is_what_cores_derivation_says() {
        let theirs = doors::tests::surfaces();
        let mut cli = with_commands(Command::new("pointman"));
        let mut checked = vec![];
        for s in theirs["services"].as_array().unwrap() {
            for m in s["methods"].as_array().unwrap() {
                if !commanded(door(m["cli"].as_str().unwrap())) {
                    continue;
                }
                let words: Vec<&str> = m["cli"].as_str().unwrap().split(' ').collect();
                let cmd = cli.find_subcommand_mut(words[1]).unwrap().find_subcommand_mut(words[2]).unwrap();
                assert_eq!(cmd.render_usage().to_string(), format!("Usage: {}", m["usage"].as_str().unwrap()));
                assert_eq!(cmd.get_about().map(|a| a.to_string()).unwrap_or_default(), m["doc"].as_str().unwrap());
                let help = |f: &Value| {
                    let limits: Vec<&str> =
                        f["limits"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect();
                    let doc = f["doc"].as_str().unwrap();
                    if limits.is_empty() {
                        doc.to_string()
                    } else {
                        format!("{doc} ({})", limits.join("; "))
                    }
                };
                let positional: Vec<&str> =
                    m["positional"].as_array().unwrap().iter().map(|p| p.as_str().unwrap()).collect();
                let fields = m["fields"].as_array().unwrap();
                let field = |n: &str| fields.iter().find(|f| f["name"] == n).unwrap();
                // its arguments, in order, each with its help
                let args: Vec<(String, String)> = cmd
                    .get_positionals()
                    .map(|a| (a.get_id().to_string(), a.get_help().unwrap().to_string()))
                    .collect();
                let want: Vec<(String, String)> = positional.iter().map(|p| (p.to_string(), help(field(p)))).collect();
                assert_eq!(args, want, "{}", m["cli"]);
                // its flags: each field that isn't an argument, its type, whether it's required, its help
                let flags: Vec<Value> = cmd
                    .get_arguments()
                    .filter(|a| {
                        !a.is_positional() && !a.is_hide_set() && !["help", "json"].contains(&a.get_id().as_str())
                    })
                    .map(|a| {
                        json!({"flag": a.get_long().unwrap(), "type": a.get_value_names().unwrap()[0].to_string(),
                               "required": a.is_required_set(), "help": a.get_help().unwrap().to_string()})
                    })
                    .collect();
                let want: Vec<Value> = fields
                    .iter()
                    .filter(|f| !positional.contains(&f["name"].as_str().unwrap()))
                    .map(|f| {
                        json!({"flag": kebab(f["name"].as_str().unwrap()), "type": f["type"], "required": f["required"],
                               "help": help(f)})
                    })
                    .collect();
                assert_eq!(flags, want, "{}", m["cli"]);
                checked.push(m["cli"].as_str().unwrap().to_string());
            }
        }
        let all: Vec<&str> =
            services().iter().flat_map(|s| &s.methods).filter(|d| commanded(d)).map(|d| d.cli.as_str()).collect();
        assert_eq!(checked, all);
        assert!(checked.len() > 250, "{}", checked.len());
        // every command takes --json, but for none of its own fields
        let d = door("pointman tasks list");
        assert!(command(d).get_arguments().any(|a| a.get_id() == "json"));
    }

    #[test]
    fn words_with_an_at_are_words() {
        assert_eq!(file_arg("@chart.json"), Some("chart.json"));
        assert_eq!(file_arg("@james see notes.json"), None);
        assert_eq!(file_arg("@james"), None);
        assert_eq!(id("post", "19443"), "post_19443");
        assert_eq!(id("post", "post_19443"), "post_19443");
    }
}
