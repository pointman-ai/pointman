//! The commands read from the .proto files (TYPES-4, docs/dev/types.md): `pointman posts create|list|get|delete`
//! are built when the CLI starts, from the API's descriptors (types.rs) and the doors derived from them (doors.rs),
//! not written here: a command per method, its request's fields its arguments and flags, their comments its help.
//! Each calls its method's route in core (under /next until the switch, TYPES-12) in protobuf's standard JSON, and
//! prints core's answer the same way. Their twins are /posts … in core's table (cli_mirror.rs keeps them mirrored).
//!
//! An argument is read as its field's type says: an id as its text (`post_19443`, or its number), a task as its id or
//! ref (MB-12), a block as words (a text block) or `@file.json` (a block from a file), a list's page as `--after` and
//! `--limit`. The request is checked against its message before it's sent, and the answer against its own.

use std::sync::OnceLock;

use anyhow::{bail, Context, Result};
use buffa_descriptor::{DescriptorPool, DynamicMessage, FieldKind, MessageDescriptor, ScalarType, SingularKind};
use clap::{Arg, ArgAction, ArgMatches, Command};
use serde_json::{json, Map, Value};

use super::api::{self, Core};
use super::doors::{self, kebab, Door, Field, Service};
use crate::types;

/// The services whose commands come from the .proto files so far (step 1: posts); the rest with TYPES-8.
pub const SERVICES: [&str; 1] = ["PostService"];

/// Where core serves the routes from the .proto files until the switch (TYPES-12).
pub const BASE: &str = "/next";

/// The doors of [`SERVICES`], derived once.
pub fn services() -> &'static [Service] {
    static DOORS: OnceLock<Vec<Service>> = OnceLock::new();
    DOORS.get_or_init(|| {
        doors::doors(types::pool()).into_iter().filter(|s| SERVICES.contains(&s.service.as_str())).collect()
    })
}

/// `cli` with a command for each service (`posts`) and, under it, one for each method (`posts create`).
pub fn with_commands(mut cli: Command) -> Command {
    for s in services() {
        cli = cli.subcommand(group(s));
    }
    cli
}

/// A door's command words: `posts`, `create`.
fn words(d: &Door) -> (&str, &str) {
    let mut w = d.cli.split(' ').skip(1);
    (w.next().unwrap_or(""), w.next().unwrap_or(""))
}

fn group(s: &Service) -> Command {
    let name = s.methods.first().map(|d| words(d).0).unwrap_or_default();
    let verbs: Vec<&str> = s.methods.iter().map(|d| words(d).1).collect();
    let about = if s.doc.is_empty() { format!("{name}: {}", verbs.join(", ")) } else { s.doc.clone() };
    let mut g = Command::new(name.to_string()).about(about).subcommand_required(true).arg_required_else_help(true);
    for d in &s.methods {
        g = g.subcommand(command(d));
    }
    g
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
/// as flags, each with its type and help. `--token` and `--server` (hidden) say who calls, as for `tasks`.
pub fn command(d: &Door) -> Command {
    let mut c = Command::new(words(d).1.to_string()).about(d.doc.clone()).override_usage(d.usage.clone());
    for p in &d.positional {
        let Some(f) = d.fields.iter().find(|f| &f.name == p) else { continue };
        let a = Arg::new(p.clone()).value_name(p.clone()).required(true).help(help(f));
        c = c.arg(if f.typ.starts_with("list of") { a.num_args(1..) } else { a });
    }
    for f in d.fields.iter().filter(|f| !d.positional.contains(&f.name)) {
        let a =
            Arg::new(f.name.clone()).long(kebab(&f.name)).value_name(f.typ.clone()).required(f.required).help(help(f));
        c = c.arg(if f.typ.starts_with("list of") { a.action(ArgAction::Append) } else { a });
    }
    c.arg(Arg::new("token").long("token").hide(true).help("A person's or agent's token"))
        .arg(Arg::new("server").long("server").hide(true).help("Core's URL"))
}

/// The door of the command `m` holds, and that command's own matches, when it's one of these.
pub fn matched(m: &ArgMatches) -> Option<(&'static Door, &ArgMatches)> {
    let (group, sub) = m.subcommand()?;
    let (verb, args) = sub.subcommand()?;
    let door = services().iter().flat_map(|s| &s.methods).find(|d| words(d) == (group, verb))?;
    Some((door, args))
}

/// Run the method's command: its request from the arguments, sent to core's route, core's answer printed.
pub fn run(d: &Door, m: &ArgMatches) -> Result<()> {
    let given =
        |id: &str| -> Vec<String> { m.get_many::<String>(id).map(|v| v.cloned().collect()).unwrap_or_default() };
    let core = connect(d, given("token").first().map(String::as_str), given("server").first().map(String::as_str))?;
    let ws = api::workspace(&core)?;
    let args: Vec<(&Field, Vec<String>)> = d.fields.iter().map(|f| (f, given(&f.name))).collect();
    let req = request(d, &ws, &args)?;
    let (path, query) = route(d, &req, &args)?;
    let body = (d.place == "body").then_some(&req);
    let (status, out) = core.request(&d.http, &format!("{path}{query}"), body, &[])?;
    if status >= 400 {
        bail!("server: {}", out["message"].as_str().unwrap_or("no reason given"));
    }
    println!("{}", serde_json::to_string_pretty(&answer(d, &out)?)?);
    Ok(())
}

/// Core as whoever may call the method: as this machine's person, approved on their device, for what only people
/// may do (DeletePost); else a person's or agent's token, as `tasks` signs in (core refuses the machine's own).
fn connect(d: &Door, token: Option<&str>, server: Option<&str>) -> Result<Core> {
    let command = d.cli.trim_start_matches("pointman ");
    if d.callers.iter().all(|c| c == "people") {
        let summary = d.doc.split_inclusive(". ").next().unwrap_or(&d.doc).trim().to_string();
        let pattern = format!("{BASE}{}", d.path.as_deref().unwrap_or("")).replace("{workspace}", "{ws}");
        let card = api::Card::new(summary, 1).route(&d.http, &pattern);
        return super::board()?.as_person(card);
    }
    super::board::person_or_agent(token, server, command)
}

/// The request, in standard JSON: the workspace's, then each argument given, where its field is, as its type reads
/// it; checked against the request's message.
pub fn request(d: &Door, ws: &str, args: &[(&Field, Vec<String>)]) -> Result<Value> {
    let pool = types::pool();
    let mut req = json!({"workspace": {"value": ws}});
    for (f, given) in args.iter().filter(|(_, g)| !g.is_empty()) {
        let (names, kind) = leaf(pool, &d.input, &f.at)?;
        let value = match kind {
            FieldKind::List(k) => Value::Array(given.iter().map(|g| read(pool, k, g, &f.name)).collect::<Result<_>>()?),
            FieldKind::Singular(k) => read(pool, k, &given[0], &f.name)?,
            FieldKind::Map { .. } => bail!("--{}: a map isn't taken from the command line", kebab(&f.name)),
        };
        let mut at = &mut req;
        for n in &names[..names.len() - 1] {
            at = at.as_object_mut().expect("an object").entry(n.clone()).or_insert_with(|| json!({}));
        }
        at[names.last().expect("a field").as_str()] = value;
    }
    let idx = pool.message_index(&d.input).with_context(|| format!("no {} in the API's descriptors", d.input))?;
    DynamicMessage::from_json(pool.clone(), idx, &req.to_string())
        .with_context(|| format!("{}: these arguments don't make a {}", d.cli, d.input))?;
    Ok(req)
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
fn message(pool: &DescriptorPool, msg: &MessageDescriptor, text: &str, flag: &str) -> Result<Value> {
    if let Some(prefix) = id_prefix(msg) {
        return Ok(json!({"value": id(&prefix, text)}));
    }
    // an id with no prefix, keyed by a name (MachineId mac-m4, ExtensionId rota): its text too (typesattn, 5918
    // [19779])
    if msg.fields().len() == 1 && msg.fields()[0].name() == "value" {
        return Ok(json!({"value": text}));
    }
    match msg.full_name() {
        "pointman.v1.Block" => return block(text),
        "google.protobuf.Timestamp" | "google.protobuf.Duration" => return Ok(json!(text)),
        "google.type.Date" => {
            let parts: Vec<u32> = text.split('-').filter_map(|p| p.parse().ok()).collect();
            let [year, month, day] = parts[..] else { bail!("{flag}: a date is YYYY-MM-DD, not {text:?}") };
            return Ok(json!({"year": year, "month": month, "day": day}));
        }
        _ => {}
    }
    // a ref (TaskRef): one of an id and the name people use (MB-12)
    let oneof = msg.oneofs().iter().find(|o| !o.is_synthetic());
    if let Some(o) = oneof {
        let fields: Vec<_> = o.field_indices().iter().map(|&i| &msg.fields()[usize::from(i)]).collect();
        let by_id = fields.iter().find_map(|f| match f.kind() {
            FieldKind::Singular(SingularKind::Message(i)) => id_prefix(pool.message(i)).map(|p| (f, p)),
            _ => None,
        });
        let by_name =
            fields.iter().find(|f| matches!(f.kind(), FieldKind::Singular(SingularKind::Scalar(ScalarType::String))));
        if let (Some((f, prefix)), Some(name)) = (by_id, by_name) {
            let digits = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
            let (key, value) = if digits || text.starts_with(&format!("{prefix}_")) {
                (f.json_name(), json!({"value": id(&prefix, text)}))
            } else {
                (name.json_name(), json!(text))
            };
            return Ok(Value::Object(Map::from_iter([(key.to_string(), value)])));
        }
    }
    json_of(text).with_context(|| format!("{flag}: a {} as JSON, or @file.json", msg.full_name()))
}

/// An id message's prefix (`post` makes post_19443): our option `id_prefix`, read by reflection.
fn id_prefix(msg: &MessageDescriptor) -> Option<String> {
    use buffa::ExtensionSet;
    let only_value = msg.fields().len() == 1 && msg.fields()[0].name() == "value";
    let prefix = msg.options().and_then(|o| o.extension(&types::pointman::v1::__buffa::ext::ID_PREFIX));
    prefix.filter(|p| only_value && !p.is_empty())
}

/// An id as it's typed: its text (post_19443), or its number with the type's prefix.
fn id(prefix: &str, text: &str) -> String {
    if !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) {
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
/// of what isn't in the path, when the request goes in the query (GET, DELETE): an id as its text, the page's
/// `after` and `limit` by their names.
pub fn route(d: &Door, req: &Value, args: &[(&Field, Vec<String>)]) -> Result<(String, String)> {
    let Some(pattern) = d.path.as_deref() else { bail!("{} has no route", d.method) };
    let pool = types::pool();
    let input = pool.message_by_name(&d.input).with_context(|| format!("no {}", d.input))?;
    let mut path = String::from(BASE);
    for (i, part) in pattern.split('{').enumerate() {
        let Some((var, rest)) = part.split_once('}').filter(|_| i > 0) else {
            path.push_str(part);
            continue;
        };
        let mut v = req;
        for n in var.split('.') {
            let json = input.field_by_name(n).map(|f| f.json_name().to_string()).unwrap_or_else(|| n.to_string());
            v = &v[json.as_str()];
        }
        let text = plain(v).with_context(|| format!("{}: no {var} for its route", d.cli))?;
        path.push_str(&api::part(&text));
        path.push_str(rest);
    }
    let mut pairs: Vec<(String, String)> = vec![];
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
            pairs.extend(values.into_iter().map(|t| (f.name.clone(), t)));
        }
    }
    let pairs: Vec<(&str, &str)> = pairs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    Ok((path, api::query(&pairs)))
}

/// A value as one word: text, a number, true or false, or an id (`{"value": "post_1"}`) as its text.
fn plain(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Object(o) if o.len() == 1 => o.get("value").and_then(plain),
        _ => None,
    }
}

/// Core's answer read as the method's response (fields a later core added skipped), in standard JSON.
pub fn answer(d: &Door, out: &Value) -> Result<Value> {
    let pool = types::pool();
    let idx = pool.message_index(&d.output).with_context(|| format!("no {} in the API's descriptors", d.output))?;
    let out = if out.is_null() { Value::Object(Map::new()) } else { out.clone() };
    let msg = DynamicMessage::from_json_ignoring_unknown(pool.clone(), idx, &out.to_string())
        .with_context(|| format!("core's answer isn't a {}", d.output))?;
    Ok(serde_json::from_str(&msg.to_json()?)?)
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
    fn a_post_from_its_words_and_flags() {
        let d = door("pointman posts create");
        let a = args(
            d,
            &[
                ("blocks", &["Release 50 is live.", "@shipwright: done"]),
                ("thread", &["5918"]),
                ("reply_to", &["post_19443"]),
                ("task", &["TYPES-4"]),
            ],
        );
        let req = request(d, "ws_1", &a).unwrap();
        assert_eq!(
            req,
            json!({"workspace": {"value": "ws_1"}, "thread": {"value": "thr_5918"},
                   "blocks": [{"text": {"markdown": "Release 50 is live."}}, {"text": {"markdown": "@shipwright: done"}}],
                   "replyTo": {"value": "post_19443"}, "task": {"ref": "TYPES-4"}})
        );
        assert_eq!(route(d, &req, &a).unwrap(), ("/next/v1/workspaces/ws_1/posts".into(), String::new()));
        // a task by its id, or its number
        for t in ["task_412", "412"] {
            let req =
                request(d, "ws_1", &args(d, &[("blocks", &["x"]), ("thread", &["thr_1"]), ("task", &[t])])).unwrap();
            assert_eq!(req["task"], json!({"id": {"value": "task_412"}}));
        }
    }

    #[test]
    fn a_block_from_a_file() {
        let dir = std::env::temp_dir().join(format!("pm-typed-block-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("chart.json");
        std::fs::write(&file, r#"{"chart": {"type": "TYPE_STAT", "title": "Tests"}}"#).unwrap();
        let at = format!("@{}", file.display());
        let d = door("pointman posts create");
        let req = request(d, "ws_1", &args(d, &[("blocks", &[&at]), ("thread", &["thr_1"])])).unwrap();
        assert_eq!(req["blocks"], json!([{"chart": {"type": "TYPE_STAT", "title": "Tests"}}]));
        // a block that isn't one is said before anything is sent
        std::fs::write(&file, r#"{"chart": {"colour": "red"}}"#).unwrap();
        let e = request(d, "ws_1", &args(d, &[("blocks", &[&at]), ("thread", &["thr_1"])])).unwrap_err();
        assert!(format!("{e:#}").contains("don't make a pointman.v1.CreatePostRequest"), "{e:#}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reads_go_in_the_path_and_query() {
        let d = door("pointman posts list");
        let a = args(d, &[("thread", &["thr_868"]), ("after", &["c2"]), ("limit", &["20"])]);
        let req = request(d, "ws_1", &a).unwrap();
        assert_eq!(
            req,
            json!({"workspace": {"value": "ws_1"}, "thread": {"value": "thr_868"},
                               "page": {"after": "c2", "limit": 20}})
        );
        assert_eq!(
            route(d, &req, &a).unwrap(),
            ("/next/v1/workspaces/ws_1/posts".into(), "?thread=thr_868&after=c2&limit=20".into())
        );
        for (cli, method) in [("pointman posts get", "GET"), ("pointman posts delete", "DELETE")] {
            let d = door(cli);
            assert_eq!(d.http, method);
            let a = args(d, &[("post", &["19443"])]);
            let req = request(d, "ws_1", &a).unwrap();
            assert_eq!(
                route(d, &req, &a).unwrap(),
                ("/next/v1/workspaces/ws_1/posts/post_19443".into(), String::new())
            );
        }
        let e = request(d, "ws_1", &args(d, &[("thread", &["thr_1"]), ("limit", &["many"])])).unwrap_err();
        assert_eq!(e.to_string(), "--limit: a whole number, not \"many\"");
    }

    #[test]
    fn each_route_is_in_the_paths_the_cli_calls() {
        for d in services().iter().flat_map(|s| &s.methods) {
            let path = format!("{BASE}{}", d.path.as_deref().unwrap());
            let listed = (d.http.as_str(), path.replace("{workspace}", "{ws}"));
            assert!(
                api::PATHS.iter().any(|(m, p)| (*m, p.to_string()) == (listed.0, listed.1.clone())),
                "{} {path}",
                d.http
            );
        }
    }

    #[test]
    fn the_answer_is_read_as_its_message() {
        let d = door("pointman posts get");
        let out = json!({"post": {"id": {"value": "post_1"}, "createdAt": "2026-10-23T10:11:00Z", "later": 1},
                         "linked": {}});
        assert_eq!(
            answer(d, &out).unwrap(),
            json!({"post": {"id": {"value": "post_1"}, "createdAt": "2026-10-23T10:11:00Z"}, "linked": {}})
        );
        assert!(answer(d, &json!({"post": {"id": 7}})).is_err());
        assert_eq!(answer(door("pointman posts delete"), &Value::Null).unwrap(), json!({}));
    }

    /// Each posts command's usage, arguments, flags and help are what core's derivation gives
    /// (proto/tools/surfaces.py): the commands clap has, as main.rs adds them.
    #[test]
    fn each_command_is_what_cores_derivation_says() {
        let theirs = doors::tests::surfaces();
        let mut cli = with_commands(Command::new("pointman"));
        let mut checked = vec![];
        for s in
            theirs["services"].as_array().unwrap().iter().filter(|s| SERVICES.contains(&s["service"].as_str().unwrap()))
        {
            for m in s["methods"].as_array().unwrap() {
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
                    .filter(|a| !a.is_positional() && !a.is_hide_set() && a.get_id() != "help")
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
        assert_eq!(
            checked,
            [
                "pointman posts create",
                "pointman posts list",
                "pointman posts get",
                "pointman posts update",
                "pointman posts delete",
                "pointman posts search",
                "pointman posts pin",
                "pointman posts unpin"
            ]
        );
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
