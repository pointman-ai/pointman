//! The doors each .proto service gets (TYPES-4, docs/dev/types.md "What it looks like"; James, thread 5918 [19442]):
//! each method's web route, MCP tool and CLI command, and their inputs, flags and help, derived by convention from
//! its name and kind, its resource's address and its request's fields and comments. Core derives them from the same
//! descriptors (src/messageboard/typed/doors.py); this is the same derivation over buffa's, read by reflection, and
//! tests/cli_typed.rs holds the two equal. cli/typed.rs builds the commands from them.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use buffa_descriptor::generated::descriptor::field_descriptor_proto::{Label, Type};
use buffa_descriptor::generated::descriptor::{
    DescriptorProto, FieldDescriptorProto, FileDescriptorProto, MethodDescriptorProto,
};
use buffa_descriptor::{DescriptorPool, DynamicMessage, ReflectMessage, Value};
use serde::Serialize;

use crate::types::pointman::v1::Caller;

const STANDARD: [&str; 5] = ["Create", "Get", "List", "Update", "Delete"];
/// The caller's own: never an input.
const IMPLIED: [&str; 1] = ["workspace"];
/// Messages taken as one plain value.
const PLAIN: [&str; 3] = [".google.protobuf.Timestamp", ".google.type.Date", ".google.protobuf.Duration"];
/// google.api.FieldBehavior's.
const REQUIRED: i32 = 2;
const OUTPUT_ONLY: i32 = 3;
const IDENTIFIER: i32 = 8;

/// A pointman service and its methods' doors.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Service {
    pub service: String,
    pub doc: String,
    pub file: String,
    pub methods: Vec<Door>,
}

/// One method's doors: its route, MCP tool and command, as core's doors.py gives them.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Door {
    pub method: String,
    pub doc: String,
    pub http: String,
    pub path: Option<String>,
    /// The same call by a name (TYPES-20): its path without the reference's id, which goes in the query or the body
    /// as its name (`…/tasks:get?task=MB-12`); none when the path's last part isn't a named kind's id.
    pub twin: Option<String>,
    #[serde(rename = "where")]
    pub place: String,
    pub rest: Vec<String>,
    pub mcp: Option<String>,
    pub cli: String,
    pub slash: String,
    pub usage: String,
    pub callers: Vec<String>,
    /// It works on the caller's own machine, which core takes from its session (options.proto `from_machine`,
    /// TYPES-14): an MCP tool only, so no command (cli/typed.rs) and no slash command.
    pub from_machine: bool,
    pub fields: Vec<Field>,
    pub positional: Vec<String>,
    pub response: String,
    /// Its request's and response's full names (`pointman.v1.CreatePostRequest`).
    #[serde(skip)]
    pub input: String,
    #[serde(skip)]
    pub output: String,
}

/// An input: a flag or an argument.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Field {
    pub name: String,
    #[serde(rename = "type")]
    pub typ: String,
    pub required: bool,
    pub optional: bool,
    pub doc: String,
    pub limits: Vec<String>,
    /// Plain words where a block goes are a text block (5918 [19472]); unsaid for the page's inputs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub words: Option<bool>,
    /// Which half of a reference it is (TYPES-20): `name` or `id`; unsaid for any other input.
    #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
    pub half: Option<String>,
    /// A required reference's inputs, one of which is needed (`task` for `task` and `task_id`); unsaid otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub either: Option<String>,
    /// Where it goes in the request: its fields' names from the top (`thread`, `page.after`).
    #[serde(skip)]
    pub at: Vec<String>,
}

pub fn snake(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if i > 0 && c.is_uppercase() {
            out.push('_');
        }
        out.extend(c.to_lowercase());
    }
    out
}

pub fn kebab(name: &str) -> String {
    snake(name).replace('_', "-")
}

/// Memory -> Memories, Process -> Processes, Post -> Posts (doors.py has the same).
fn plural(word: &str) -> String {
    let before_y = word.strip_suffix('y').and_then(|w| w.chars().last());
    if before_y.is_some_and(|c| !"aeiouAEIOU".contains(c)) {
        format!("{}ies", &word[..word.len() - 1])
    } else if ["s", "sh", "ch", "x"].iter().any(|e| word.ends_with(e)) {
        format!("{word}es")
    } else {
        format!("{word}s")
    }
}

/// Memories -> Memory, Posts -> Post.
fn singular(word: &str) -> String {
    match word.strip_suffix("ies") {
        Some(stem) => format!("{stem}y"),
        None => word.strip_suffix('s').unwrap_or(word).to_string(),
    }
}

/// `{a}` and `{a.id}` in a path: their names (`a`, `a.id`).
fn vars(path: &str) -> Vec<&str> {
    path.split('{').skip(1).filter_map(|p| p.split_once('}').map(|(v, _)| v)).collect()
}

/// The name a path variable starts with (`post` of `{post.id}`), as `\{(\w+)` finds it.
fn var_name(var: &str) -> &str {
    var.split(|c: char| !(c.is_alphanumeric() || c == '_')).next().unwrap_or("")
}

/// `12345` as `12,345`.
fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Each element's comment: the one above it, else the one after it on its line.
fn comments(f: &FileDescriptorProto) -> HashMap<Vec<i32>, String> {
    let mut out = HashMap::new();
    for loc in f.source_code_info.location.iter() {
        let text = [&loc.leading_comments, &loc.trailing_comments].into_iter().flatten().find(|c| !c.is_empty());
        if let Some(text) = text {
            out.insert(loc.path.clone(), text.split_whitespace().collect::<Vec<_>>().join(" "));
        }
    }
    out
}

/// A custom option's value, read by reflection: extension `name` in `options` (any `*Options`).
pub(crate) fn option<O: buffa::Message + buffa::MessageName>(
    pool: &Arc<DescriptorPool>,
    options: &O,
    name: &str,
) -> Option<Value> {
    let ext = pool.extension_by_name(name)?;
    DynamicMessage::from_options(pool.clone(), options)?.field_by_number(ext.field().number()).cloned()
}

/// A field of a message value by name: its value when it's set.
pub(crate) fn get<'a>(m: &'a DynamicMessage, name: &str) -> Option<&'a Value> {
    let f = m.message_descriptor().field_by_name(name)?;
    m.field_by_number(f.number())
}

fn enum_numbers(v: Option<Value>) -> Vec<i32> {
    match v {
        Some(Value::List(items)) => {
            items.iter().filter_map(|i| if let Value::EnumNumber(n) = i { Some(*n) } else { None }).collect()
        }
        Some(Value::EnumNumber(n)) => vec![n],
        _ => vec![],
    }
}

pub(crate) fn number(v: Option<&Value>) -> u64 {
    match v {
        Some(Value::U64(n)) => *n,
        Some(Value::U32(n)) => u64::from(*n),
        Some(Value::I64(n)) => (*n).max(0) as u64,
        Some(Value::I32(n)) => (*n).max(0) as u64,
        _ => 0,
    }
}

fn type_of(f: &FieldDescriptorProto) -> i32 {
    f.r#type.map(|t| t as i32).unwrap_or(0)
}

fn repeated(f: &FieldDescriptorProto) -> bool {
    f.label == Some(Label::LABEL_REPEATED)
}

fn message_typed(f: &FieldDescriptorProto) -> bool {
    f.r#type == Some(Type::TYPE_MESSAGE)
}

fn type_name(f: &FieldDescriptorProto) -> &str {
    f.type_name.as_deref().unwrap_or("")
}

fn name(f: &FieldDescriptorProto) -> &str {
    f.name.as_deref().unwrap_or("")
}

/// A oneof of its own, not the hidden one proto3 makes for each `optional` field.
fn real_oneof(msg: &DescriptorProto) -> bool {
    msg.field.iter().any(|f| f.oneof_index.is_some() && !f.proto3_optional.unwrap_or(false))
}

struct Schema<'a> {
    pool: &'a Arc<DescriptorPool>,
    /// full name (`.pointman.v1.Post`) -> its message, its file's comments, its path in the file
    messages: HashMap<String, (&'a DescriptorProto, usize, Vec<i32>)>,
    notes: Vec<HashMap<Vec<i32>, String>>,
    /// full name -> its values as people type them (normal, not PRIORITY_NORMAL)
    enums: HashMap<String, Vec<String>>,
    /// a resource's short name -> its address
    resources: HashMap<String, String>,
    /// a resource's short name -> its declared plural (google.api.resource's `plural`: me, memories)
    plurals: HashMap<String, String>,
}

impl<'a> Schema<'a> {
    fn new(pool: &'a Arc<DescriptorPool>) -> Schema<'a> {
        let mut s =
            Schema {
                pool,
                messages: HashMap::new(),
                notes: vec![],
                enums: HashMap::new(),
                resources: HashMap::new(),
                plurals: HashMap::new(),
            };
        for (fi, f) in pool.files().iter().enumerate() {
            s.notes.push(comments(f));
            let prefix = format!(".{}", f.package.as_deref().unwrap_or(""));
            for (i, m) in f.message_type.iter().enumerate() {
                s.walk(m, &prefix, vec![4, i as i32], fi);
            }
            for e in &f.enum_type {
                s.enums.insert(format!("{prefix}.{}", e.name.as_deref().unwrap_or("")), words(e));
            }
        }
        s
    }

    /// The resource a plural names: by its declared plural, else by the rule (Memories -> Memory).
    fn one(&self, word: &str) -> Option<String> {
        let named = self.plurals.iter().find(|(_, pl)| pl.eq_ignore_ascii_case(word)).map(|(r, _)| r.clone());
        named.or_else(|| Some(singular(word)).filter(|w| self.resources.contains_key(w)))
    }

    fn walk(&mut self, msg: &'a DescriptorProto, prefix: &str, path: Vec<i32>, file: usize) {
        let full = format!("{prefix}.{}", msg.name.as_deref().unwrap_or(""));
        if let Some(Value::Message(r)) =
            msg.options.as_option().and_then(|o| option(self.pool, o, "google.api.resource"))
        {
            if let Some(Value::List(patterns)) = get(&r, "pattern") {
                if let Some(Value::String(p)) = patterns.first() {
                    self.resources.insert(msg.name.clone().unwrap_or_default(), p.clone());
                }
            }
            if let Some(Value::String(pl)) = get(&r, "plural") {
                if !pl.is_empty() {
                    self.plurals.insert(msg.name.clone().unwrap_or_default(), pl.clone());
                }
            }
        }
        for (i, inner) in msg.nested_type.iter().enumerate() {
            let mut p = path.clone();
            p.extend([3, i as i32]);
            self.walk(inner, &full, p, file);
        }
        for e in &msg.enum_type {
            self.enums.insert(format!("{full}.{}", e.name.as_deref().unwrap_or("")), words(e));
        }
        self.messages.insert(full, (msg, file, path));
    }

    fn message(&self, full: &str) -> Option<&'a DescriptorProto> {
        self.messages.get(full).map(|m| m.0)
    }

    /// A map field: a list of its entry messages.
    fn map_entry(&self, f: &FieldDescriptorProto) -> bool {
        message_typed(f)
            && self.message(type_name(f)).and_then(|m| m.options.as_option()).and_then(|o| o.map_entry) == Some(true)
    }

    /// An update's way to take keys off a map of Values (a config's values): `<map>_remove`, each key sent as null,
    /// which removes it (pm-cli, 5918 [19978]).
    fn removal(&self, f: &FieldDescriptorProto, at: &[String]) -> Vec<Field> {
        let values = self.message(type_name(f)).is_some_and(|m| {
            m.field.iter().any(|v| name(v) == "value" && type_name(v) == ".google.protobuf.Value")
        });
        if !self.map_entry(f) || !values {
            return vec![];
        }
        vec![Field {
            name: format!("{}_remove", name(f)),
            typ: "list of text".into(),
            required: false,
            optional: false,
            doc: "Take these keys off.".into(),
            limits: vec![],
            words: Some(false),
            half: None,
            either: None,
            at: at.to_vec(),
        }]
    }

    /// Set only by callers other than people and agents (options.proto `set_by`: a post's `as_extension`, EXT-83):
    /// no flag or help line.
    fn node_only(&self, f: &FieldDescriptorProto) -> bool {
        let by = enum_numbers(f.options.as_option().and_then(|o| option(self.pool, o, "pointman.v1.set_by")));
        let (person, agent) = (Caller::CALLER_PERSON as i32, Caller::CALLER_AGENT as i32);
        !by.is_empty() && !by.iter().any(|c| *c == person || *c == agent)
    }

    fn behaviors(&self, f: &FieldDescriptorProto) -> Vec<i32> {
        enum_numbers(f.options.as_option().and_then(|o| option(self.pool, o, "google.api.field_behavior")))
    }

    fn field_doc(&self, msg_full: &str, field: &FieldDescriptorProto, at: Vec<String>) -> Field {
        let (msg, file, path) = &self.messages[msg_full];
        let idx = msg.field.iter().position(|f| std::ptr::eq(f, field)).expect("a field of its message");
        let mut key = path.clone();
        key.extend([2, idx as i32]);
        let doc = self.notes[*file].get(&key).cloned().unwrap_or_default();
        let opts = field.options.as_option();
        let rules = match opts.and_then(|o| option(self.pool, o, "buf.validate.field")) {
            Some(Value::Message(m)) => Some(m),
            _ => None,
        };
        let kind = match opts.and_then(|o| option(self.pool, o, "pointman.v1.text")) {
            Some(Value::EnumNumber(n)) => n,
            _ => 0,
        };
        let tn = type_name(field);
        let mut typ = if message_typed(field) {
            let short = tn.rsplit('.').next().unwrap_or("");
            if short == "ItemRef" {
                "task, epic, project or initiative id".to_string()
            } else if PLAIN.contains(&tn) {
                match short {
                    "Timestamp" => "time",
                    "Date" => "date (YYYY-MM-DD)",
                    _ => "duration",
                }
                .to_string()
            } else if let Some(base) = short.strip_suffix("Ref") {
                // an id, or the name people use
                let base = base.to_lowercase();
                let name = match base.as_str() {
                    "project" => "key",
                    "member" => "handle",
                    _ => "ref",
                };
                format!("{base} id or {name}")
            } else if self.map_entry(field) {
                // a map: its entries as people type them
                "key=value".to_string()
            } else if let Some(base) = short.strip_suffix("Id") {
                format!("{} id", base.to_lowercase())
            } else {
                short.to_string()
            }
        } else if field.r#type == Some(Type::TYPE_ENUM) {
            // its values as people type them
            let values =
                self.enums.get(tn).cloned().unwrap_or_else(|| vec![tn.rsplit('.').next().unwrap_or("").into()]);
            format!("one of {}", values.join(", "))
        } else {
            match type_of(field) {
                1 | 2 => "number",
                3 | 4 | 5 | 13 | 17 | 18 => "integer",
                8 => "true or false",
                12 => "bytes",
                _ => "text",
            }
            .to_string()
        };
        let mut limits = vec![];
        if kind == 1 {
            typ = "Markdown".into();
            limits.push("at most 40,000 characters".to_string());
        } else if kind == 2 {
            typ = "a title".into();
            limits.push("one line, at most 200 characters".to_string());
        }
        let mut required = self.behaviors(field).contains(&REQUIRED);
        // a field that can be left out (proto3 `optional`, or one of a oneof's) is checked only when it's given, so its
        // own min_len or min_items doesn't make it required; a oneof's `required` says one of them is (doors.py too)
        let present = field.proto3_optional.unwrap_or(false) || field.oneof_index.is_some();
        if let Some(rules) = &rules {
            if matches!(get(rules, "required"), Some(Value::Bool(true))) {
                required = true;
            }
            if let Some(Value::Message(s)) = get(rules, "string") {
                if number(get(s, "min_len")) > 0 && !present {
                    required = true;
                }
                let max = number(get(s, "max_len"));
                if max > 0 {
                    limits.push(format!("at most {} characters", thousands(max)));
                }
                if let Some(Value::String(p)) = get(s, "pattern") {
                    if !p.is_empty() {
                        limits.push(format!("matches {p}"));
                    }
                }
            }
            if let Some(Value::Message(r)) = get(rules, "repeated") {
                let min = number(get(r, "min_items"));
                if min > 0 {
                    required = required || !present;
                    if min > 1 {
                        limits.push(format!("at least {min}"));
                    }
                }
            }
        }
        Field {
            name: name(field).to_string(),
            typ: if repeated(field) { format!("list of {typ}") } else { typ },
            required,
            optional: field.proto3_optional.unwrap_or(false),
            doc,
            limits,
            words: Some(tn == ".pointman.v1.Block"),
            half: None,
            either: None,
            at,
        }
    }

    /// One kind's Ref (refs.proto, TYPES-20): its kind in words and whether it has a name; none for anything else
    /// (ObjectRef, a oneof of them, is one value).
    fn ref_of(&self, type_name: &str) -> Option<(String, bool)> {
        let kind = type_name.strip_prefix(".pointman.v1.")?.strip_suffix("Ref")?;
        let msg = self.message(type_name)?;
        if kind.contains('.') || msg.field.first().map(name) != Some("id") {
            return None;
        }
        let words = if kind == "Item" { "task, epic, project or initiative".into() } else { snake(kind).replace('_', " ") };
        Some((words, msg.field.iter().any(|f| name(f) == "name")))
    }

    /// A reference's inputs, which say which half they are by their names (TYPES-20, docs/dev/types.md): `task`, its
    /// name (MB-12), and `task_id`, its id (a list: `reviewers` and `reviewers_ids`); one of the two when it's
    /// required (`needed`: the path holds it). A kind with no name: its id alone, under the field's name (`thread`).
    fn ref_docs(&self, msg_full: &str, field: &FieldDescriptorProto, at: Vec<String>, needed: bool) -> Vec<Field> {
        let (kind, named) = self.ref_of(type_name(field)).expect("a kind's Ref");
        let d = self.field_doc(msg_full, field, at.clone());
        let many = repeated(field);
        let list = if many { "list of " } else { "" };
        let fname = name(field);
        let inner = |half: &str| {
            let r = self.message(type_name(field)).expect("a kind's Ref");
            let f = r.field.iter().find(|f| name(f) == half).expect("its half");
            [d.limits.clone(), self.field_doc(type_name(field), f, vec![]).limits].concat()
        };
        let id = Field {
            name: if named { format!("{fname}_id{}", if many { "s" } else { "" }) } else { fname.to_string() },
            typ: format!("{list}{kind} id"),
            limits: inner("id"),
            half: Some("id".into()),
            at: [at.clone(), vec!["id".into()]].concat(),
            ..d.clone()
        };
        if !named {
            return vec![id];
        }
        let either = (d.required || needed).then(|| fname.to_string());
        let doc = if many {
            format!("`{fname}` by their ids, instead of their names.")
        } else {
            format!("`{fname}` by its id, instead of its name.")
        };
        // (neither is required alone: one of the two is, when the field is)
        vec![
            Field {
                typ: format!("{list}{kind} name"),
                limits: inner("name"),
                half: Some("name".into()),
                either: either.clone(),
                required: false,
                at: [at, vec!["name".into()]].concat(),
                ..d
            },
            Field { doc, either, required: false, ..id },
        ]
    }

    /// A resource's fields as inputs, one each (cairn, 5918 [19459]): never what core sets (output only, its id),
    /// and one level into a message it holds (Task's Work), so `--title`, not `--work`; an optional one (a project's
    /// `source`) stays one input, so its fields can't take its holder's names (typesmcp, 5918 [19925]).
    fn settable(&self, msg_full: &str, update: bool, depth: usize, at: &[String]) -> Vec<Field> {
        let msg = self.messages[msg_full].0;
        let mut out = vec![];
        for g in &msg.field {
            let b = self.behaviors(g);
            if b.contains(&OUTPUT_ONLY) || b.contains(&IDENTIFIER) || self.node_only(g) {
                continue;
            }
            let here = [at, &[name(g).to_string()]].concat();
            let inner = type_name(g);
            if message_typed(g)
                && !repeated(g)
                && !g.proto3_optional.unwrap_or(false)
                && depth == 0
                && !inner.starts_with(".google.") // (a Struct is one value)
                && !inner.ends_with("Id")
                && !inner.ends_with("Ref")
                && self.message(inner).is_some_and(|m| !real_oneof(m))
            {
                out.extend(self.settable(inner, update, depth + 1, &here));
                continue;
            }
            if self.ref_of(inner).is_some() {
                for mut d in self.ref_docs(msg_full, g, here.clone(), false) {
                    if update {
                        d.required = false;
                        d.either = None;
                    }
                    out.push(d);
                }
                continue;
            }
            let mut d = self.field_doc(msg_full, g, here.clone());
            if update {
                d.required = false;
            }
            out.push(d);
            if update {
                out.extend(self.removal(g, &here));
            }
        }
        out
    }

    /// A request's fields as a method's inputs, and the resource kept as one input (its id the argument), if any: a
    /// reference in the path (`in_path`) needs one of its two halves.
    fn inputs(&self, req_full: &str, verb: &str, in_path: &HashSet<&str>) -> (Vec<Field>, Option<String>) {
        let req = self.messages[req_full].0;
        let mut docs: Vec<Field> = vec![];
        // a resource kept as one input, its id the argument (a block: one of many kinds)
        let mut whole: Option<String> = None;
        for fl in &req.field {
            let fname = name(fl);
            if IMPLIED.contains(&fname) || type_name(fl) == ".google.protobuf.FieldMask" {
                continue; // the change list: the fields given
            }
            if self.node_only(fl) {
                continue; // the node's own (as_extension): no flag for people or agents
            }
            let held = self.message(type_name(fl));
            let resource = held.filter(|h| self.resources.contains_key(h.name.as_deref().unwrap_or("")));
            if (verb == "Create" || verb == "Update") && message_typed(fl) && !repeated(fl) {
                if let Some(h) = resource {
                    if real_oneof(h) {
                        whole = Some(fname.to_string());
                        let mut d = self.field_doc(req_full, fl, vec![fname.into()]);
                        d.typ = format!("{} (JSON file)", h.name.as_deref().unwrap_or(""));
                        docs.push(d);
                    } else {
                        // a list is changed by its _add and _remove when the request has them
                        let edits: HashSet<&str> =
                            req.field.iter().filter_map(|f| name(f).strip_suffix("_add")).collect();
                        let set = self.settable(type_name(fl), verb == "Update", 0, &[fname.into()]);
                        docs.extend(set.into_iter().filter(|d| !edits.contains(field_of(d))));
                    }
                    continue;
                }
            }
            if fname.ends_with("_add") || fname.ends_with("_remove") {
                let (base, op) = fname.rsplit_once('_').unwrap_or((fname, ""));
                let doc = if op == "add" {
                    format!("Add to its {base}, keeping what's there.")
                } else {
                    format!("Take these from its {base}.")
                };
                let mut ds = if self.ref_of(type_name(fl)).is_some() {
                    self.ref_docs(req_full, fl, vec![fname.into()], false)
                } else {
                    vec![self.field_doc(req_full, fl, vec![fname.into()])]
                };
                // (a reference's id input keeps its own words)
                ds[0].doc = doc;
                docs.extend(ds);
                continue;
            }
            if type_name(fl).ends_with(".PageRequest") {
                // every list pages the same way
                let page = |n: &str, typ: &str, doc: &str| Field {
                    name: n.into(),
                    typ: typ.into(),
                    required: false,
                    optional: true,
                    doc: doc.into(),
                    limits: vec![],
                    words: None,
                    half: None,
                    either: None,
                    at: vec![fname.into(), n.into()],
                };
                docs.push(page("after", "text", "The page after this one: the `next` of the last."));
                docs.push(page("limit", "integer", "How many at most."));
                continue;
            }
            if self.ref_of(type_name(fl)).is_some() {
                docs.extend(self.ref_docs(req_full, fl, vec![fname.into()], in_path.contains(fname)));
                continue;
            }
            docs.push(self.field_doc(req_full, fl, vec![fname.into()]));
            if verb == "Update" {
                docs.extend(self.removal(fl, &[fname.into()]));
            }
        }
        (docs, whole)
    }
}

/// A method's callers (options.proto `callers`): people and agents when it says none.
fn callers_of(pool: &Arc<DescriptorPool>, m: &MethodDescriptorProto) -> Vec<i32> {
    let callers =
        m.options.as_option().map(|o| enum_numbers(option(pool, o, "pointman.v1.callers"))).unwrap_or_default();
    if callers.is_empty() {
        vec![1, 2]
    } else {
        callers
    }
}

/// Callers as the doors say them.
fn said_as(callers: &[i32]) -> Vec<String> {
    callers
        .iter()
        .map(|c| match c {
            1 => "people",
            2 => "agents",
            3 => "nodes",
            4 => "anyone",
            _ => "unknown",
        })
        .map(str::to_string)
        .collect()
}

/// A method's verb: a standard one (Create…Delete), else its first word (Look, MoveBlock's Move).
fn verb_of(method: &str) -> &str {
    if let Some(v) = STANDARD.iter().find(|v| method.starts_with(*v)) {
        return v;
    }
    let end = method.char_indices().skip(1).find(|(_, c)| !c.is_lowercase()).map_or(method.len(), |(i, _)| i);
    &method[..end]
}

/// One of the node's own tools (TYPES-14): a NodeToolService method agents may call, which the node serves itself
/// (node_tools.rs), as core's doors.py gives it under `node_tools`. No route and no command.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct NodeTool {
    pub mcp: String,
    pub doc: String,
    pub fields: Vec<Field>,
    pub callers: Vec<String>,
    /// Its method's name (`Look`), and its request's and response's full names (`pointman.node.v1.LookRequest`).
    #[serde(skip)]
    pub method: String,
    #[serde(skip)]
    pub input: String,
    #[serde(skip)]
    pub output: String,
}

/// The node's own tools in `pool`: each NodeToolService method agents may call, with its inputs derived as a method's
/// are.
pub fn node_tools(pool: &Arc<DescriptorPool>) -> Vec<NodeTool> {
    service_tools(pool, "NodeToolService")
}

/// Each method agents may call of one of the node's services (`McpGatewayService`'s, the gateway's: EXT-174), as a
/// tool, its inputs derived as a method's are.
pub fn service_tools(pool: &Arc<DescriptorPool>, service: &str) -> Vec<NodeTool> {
    let s = Schema::new(pool);
    let mut out = vec![];
    for (fi, f) in pool.files().iter().enumerate() {
        if f.package.as_deref() != Some("pointman.node.v1") {
            continue;
        }
        for (si, svc) in f.service.iter().enumerate() {
            if svc.name.as_deref() != Some(service) {
                continue;
            }
            for (mi, m) in svc.method.iter().enumerate() {
                let callers = callers_of(pool, m);
                if !callers.contains(&(Caller::CALLER_AGENT as i32)) {
                    continue;
                }
                let mname = m.name.as_deref().unwrap_or("");
                let input = m.input_type.clone().unwrap_or_default();
                let output = m.output_type.clone().unwrap_or_default();
                out.push(NodeTool {
                    mcp: snake(mname),
                    doc: s.notes[fi].get(&vec![6, si as i32, 2, mi as i32]).cloned().unwrap_or_default(),
                    fields: s.inputs(&input, verb_of(mname), &HashSet::new()).0,
                    callers: said_as(&callers),
                    method: mname.to_string(),
                    input: input.trim_start_matches('.').to_string(),
                    output: output.trim_start_matches('.').to_string(),
                });
            }
        }
    }
    out
}

/// The request field an input sets: a reference's (`reviewers` for `reviewers_ids`), else its own name.
fn field_of(d: &Field) -> &str {
    match d.half {
        Some(_) => d.at.get(d.at.len().wrapping_sub(2)).map_or(d.name.as_str(), String::as_str),
        None => &d.name,
    }
}

/// An enum's values as people type them: `normal`, not `PRIORITY_NORMAL`, and never the unspecified one.
fn words(e: &buffa_descriptor::generated::descriptor::EnumDescriptorProto) -> Vec<String> {
    let prefix = format!("{}_", snake(e.name.as_deref().unwrap_or("")).to_uppercase());
    e.value
        .iter()
        .filter_map(|v| v.name.as_deref())
        .filter(|n| !n.ends_with("UNSPECIFIED"))
        .map(|n| n.strip_prefix(&prefix).unwrap_or(n).to_lowercase())
        .collect()
}

/// Each pointman service in `pool`, with its methods' doors.
pub fn doors(pool: &Arc<DescriptorPool>) -> Vec<Service> {
    let s = Schema::new(pool);
    let mut services = vec![];
    for (fi, f) in pool.files().iter().enumerate() {
        // the web API's; other surfaces' calls (pointman.extension.v1, pointman.node.v1) aren't doors
        if f.package.as_deref() != Some("pointman.v1") {
            continue;
        }
        let notes = &s.notes[fi];
        for (si, svc) in f.service.iter().enumerate() {
            let mut methods = vec![];
            for (mi, m) in svc.method.iter().enumerate() {
                let mname = m.name.as_deref().unwrap_or("");
                let (verb, noun) = match STANDARD.iter().find(|v| mname.starts_with(*v)) {
                    Some(v) => {
                        let noun = &mname[v.len()..];
                        (v.to_string(), if *v == "List" { s.one(noun).unwrap_or_else(|| singular(noun)) } else { noun.to_string() })
                    }
                    None => {
                        // the custom verb: its first word (MoveBlock's Move)
                        let end = mname
                            .char_indices()
                            .skip(1)
                            .find(|(_, c)| !c.is_lowercase())
                            .map_or(mname.len(), |(i, _)| i);
                        (mname[..end].to_string(), mname[end..].to_string())
                    }
                };
                let custom = !STANDARD.contains(&verb.as_str());
                // (named in the plural: RecallMemories, SearchPosts)
                let noun = if custom && !s.resources.contains_key(&noun) { s.one(&noun).unwrap_or(noun) } else { noun };
                let req_full = m.input_type.clone().unwrap_or_default();
                let req = s.messages[&req_full].0;
                let fields: HashMap<&str, &FieldDescriptorProto> = req.field.iter().map(|f| (name(f), f)).collect();
                // a custom verb acts on an item when its request names it (a field of the resource's name, or its id:
                // ArchiveProject's `project`), else on the whole collection (RecallMemories, OpenDm: POST
                // …/dms:open, AIP-136; typesconv [19716], typesfiles [19703])
                let own = snake(&noun);
                // (a singleton, its pattern ending in a word of its own, has no collection: me/avatar:generate;
                // typesasks, 5918 [19929])
                let singleton =
                    s.resources.get(&noun).is_some_and(|p| !p.rsplit('/').next().unwrap_or("").starts_with('{'));
                let on_collection = custom
                    && !singleton
                    && !fields.contains_key(own.as_str())
                    && !fields.contains_key(format!("{own}_id").as_str());
                let path = s.resources.get(&noun).map(|pattern| {
                    let item = format!("/v1/{pattern}");
                    let collection = item.rsplit_once('/').map_or(item.as_str(), |(c, _)| c).to_string();
                    let mut path = match verb.as_str() {
                        "Create" | "List" => collection,
                        "Get" | "Update" | "Delete" => item.clone(),
                        _ => format!(
                            "{}:{}{}",
                            if on_collection { &collection } else { &item },
                            verb[..1].to_lowercase(),
                            &verb[1..]
                        ),
                    };
                    // a path variable is the request's field of that name, or the resource inside it (its id), or
                    // a reference's id (TYPES-20)
                    for var in vars(&path.clone()) {
                        let held = fields.get(var);
                        if held.is_some_and(|h| {
                            message_typed(h)
                                && (type_name(h).ends_with(&format!(".{noun}")) || s.ref_of(type_name(h)).is_some())
                        }) {
                            path = path.replace(&format!("{{{var}}}"), &format!("{{{var}.id}}"));
                        }
                    }
                    path
                });
                // the same call by a name: when the path ends in a named kind's id (not the workspace's), the path
                // without it, the name going in the query or the body (`…/tasks:get?task=MB-12`)
                let by_name = path.as_deref().and_then(|p| {
                    let last = p.rsplit('/').next().unwrap_or("");
                    let var = last.strip_prefix('{')?.split_once(".id}")?.0;
                    let named = fields.get(var).and_then(|h| s.ref_of(type_name(h))).is_some_and(|(_, n)| n);
                    (named && var != "workspace").then(|| var.to_string())
                });
                let twin = by_name.as_ref().zip(path.as_deref()).map(|(var, p)| {
                    let bare = p.replacen(&format!("/{{{var}.id}}"), "", 1);
                    if bare.rsplit('/').next().unwrap_or("").contains(':') {
                        bare
                    } else {
                        format!("{bare}:{}", verb.to_lowercase())
                    }
                });
                let http = match verb.as_str() {
                    "Create" => "POST",
                    "Get" | "List" => "GET",
                    "Update" => "PATCH",
                    "Delete" => "DELETE",
                    _ => "POST",
                };
                let in_path: HashSet<&str> =
                    path.as_deref().map(vars).unwrap_or_default().into_iter().map(var_name).collect();
                let (mut docs, whole) = s.inputs(&req_full, &verb, &in_path);
                // (a reference in the path, by either half: `task` and `task_id`)
                let pathed = |d: &Field| {
                    in_path.contains(d.name.as_str()) || (d.half.is_some() && d.at.len() == 2 && in_path.contains(field_of(d)))
                };
                for d in docs.iter_mut().filter(|d| pathed(d) && d.either.is_none()) {
                    d.required = true;
                }
                let rest: Vec<String> = docs.iter().filter(|d| !pathed(d)).map(|d| d.name.clone()).collect();
                let callers = callers_of(pool, m);
                let own = noun.to_lowercase();
                // (an input: a workspace is the caller's own, so `workspaces get` takes none; typesmcp, 5918)
                let mut positional: Vec<String> = if docs.iter().any(|d| d.name == own)
                    && verb != "Create"
                    && verb != "List"
                    && whole.as_deref() != Some(own.as_str())
                {
                    vec![own.clone()]
                } else {
                    vec![]
                };
                if let (Some(w), "Update") = (&whole, verb.as_str()) {
                    // the id from the path is the argument; the block itself a file
                    positional = vec![format!("{own}_id")];
                    docs.insert(
                        0,
                        Field {
                            name: format!("{own}_id"),
                            typ: format!("{own} id"),
                            required: true,
                            optional: false,
                            doc: format!("The {own}."),
                            limits: vec![],
                            words: None,
                            half: None,
                            either: None,
                            at: vec![w.clone(), "id".into()],
                        },
                    );
                }
                if verb == "Create" {
                    // what it's called or says: a required title or text first, else its words
                    let first = |keep: &dyn Fn(&Field) -> bool| docs.iter().find(|d| keep(d)).map(|d| d.name.clone());
                    positional = first(&|d| d.required && ["Markdown", "a title", "text"].contains(&d.typ.as_str()))
                        .or_else(|| first(&|d| ["Markdown", "a title"].contains(&d.typ.as_str())))
                        .or_else(|| first(&|d| d.words == Some(true) && d.typ.starts_with("list of")))
                        .into_iter()
                        .collect();
                }
                let flags: Vec<&Field> = docs.iter().filter(|d| !positional.contains(&d.name)).collect();
                let command = format!(
                    "{} {}",
                    kebab(&s.plurals.get(&noun).cloned().unwrap_or_else(|| plural(&noun))), // a singleton's own: `me`
                    if STANDARD.contains(&verb.as_str()) { verb.to_lowercase() } else { kebab(&verb) }
                );
                let mut usage = format!("pointman {command}");
                for p in &positional {
                    let many = docs.iter().any(|d| &d.name == p && d.words == Some(true));
                    usage.push_str(&format!(" <{p}>{}", if many { "..." } else { "" }));
                }
                for d in flags.iter().filter(|d| d.required) {
                    usage.push_str(&format!(" --{} <{}>", kebab(&d.name), d.typ));
                }
                // one of a required reference's two: (--to <project name> | --to-id <project id>)
                let mut pairs: Vec<&str> = vec![];
                for g in flags.iter().filter_map(|d| d.either.as_deref()) {
                    if !pairs.contains(&g) && !positional.iter().any(|p| p == g) {
                        pairs.push(g);
                    }
                }
                for g in pairs.iter().copied() {
                    let half = |h: &str| {
                        flags.iter().find(|d| d.either.as_deref() == Some(g) && d.half.as_deref() == Some(h)).copied()
                    };
                    if let (Some(n), Some(i)) = (half("name"), half("id")) {
                        usage.push_str(&format!(" (--{} <{}> | --{} <{}>)", kebab(&n.name), n.typ, kebab(&i.name), i.typ));
                    }
                }
                // (a pair shown above isn't among them)
                if flags.iter().any(|d| !d.required && !d.either.as_deref().is_some_and(|g| pairs.contains(&g))) {
                    usage.push_str(" [flags]");
                }
                let callers = said_as(&callers);
                let output = m.output_type.clone().unwrap_or_default();
                methods.push(Door {
                    method: mname.to_string(),
                    doc: notes.get(&vec![6, si as i32, 2, mi as i32]).cloned().unwrap_or_default(),
                    http: http.to_string(),
                    place: if http == "POST" || http == "PATCH" { "body" } else { "query" }.to_string(),
                    rest,
                    mcp: callers.iter().any(|c| c == "agents").then(|| snake(mname)),
                    cli: format!("pointman {command}"),
                    slash: format!("/{command}"),
                    usage,
                    callers,
                    from_machine: m
                        .options
                        .as_option()
                        .and_then(|o| option(pool, o, "pointman.v1.from_machine"))
                        .is_some_and(|v| matches!(v, Value::Bool(true))),
                    fields: docs,
                    positional,
                    response: output.rsplit('.').next().unwrap_or("").to_string(),
                    input: req_full.trim_start_matches('.').to_string(),
                    output: output.trim_start_matches('.').to_string(),
                    path,
                    twin,
                });
            }
            services.push(Service {
                service: svc.name.clone().unwrap_or_default(),
                doc: notes.get(&vec![6, si as i32]).cloned().unwrap_or_default(),
                file: f.name.clone().unwrap_or_default(),
                methods,
            });
        }
    }
    services
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::Value;

    /// Core's doors: its own derivation (src/messageboard/typed/doors.py) over the same descriptors, as
    /// proto/tools/surfaces.py prints them, run through uv in core's environment.
    pub(crate) fn surfaces() -> Value {
        surfaces_of(None)
    }

    /// The same over another descriptor set (a fixture's), from its file.
    fn surfaces_of(set: Option<&std::path::Path>) -> Value {
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut args = vec!["run", "--frozen", "python", "proto/tools/surfaces.py"];
        let set = set.map(|p| p.to_string_lossy().to_string());
        args.extend(set.as_deref());
        let out = std::process::Command::new("uv")
            .args(&args)
            .current_dir(&repo)
            .output()
            .expect("this test runs core's derivation (proto/tools/surfaces.py) through uv, which isn't here");
        assert!(out.status.success(), "surfaces.py: {}", String::from_utf8_lossy(&out.stderr));
        serde_json::from_slice(&out.stdout).expect("surfaces.py prints JSON")
    }

    /// Every service's doors, as core derives them: routes, tools, commands, inputs, help; and the node's own tools.
    #[test]
    fn the_same_doors_as_cores() {
        let all = surfaces();
        let ours = serde_json::to_value(doors(crate::types::pool())).unwrap();
        let theirs = all["services"].clone();
        let names = |v: &Value| -> Vec<String> {
            v.as_array().unwrap().iter().map(|s| s["service"].as_str().unwrap().to_string()).collect()
        };
        assert_eq!(names(&ours), names(&theirs));
        for (o, t) in ours.as_array().unwrap().iter().zip(theirs.as_array().unwrap()) {
            for (om, tm) in o["methods"].as_array().unwrap().iter().zip(t["methods"].as_array().unwrap()) {
                assert_eq!(om, tm, "{}.{}", o["service"], om["method"]);
            }
            assert_eq!(o, t);
        }
        // and the node's own tools (TYPES-14)
        let ours = serde_json::to_value(node_tools(crate::types::pool())).unwrap();
        assert_eq!(ours, all["node_tools"]);
        assert!(!ours.as_array().unwrap().is_empty(), "NodeToolService has a tool for agents: look");
    }

    /// A method on the caller's own machine (`from_machine`, TYPES-14) says so on both sides, and has no command. The
    /// secrets a machine seals, saves or reads have it, and a fixture marks one more: PostService.CreatePost.
    #[test]
    fn a_method_on_the_callers_machine_says_so_and_has_no_command() {
        use buffa::{ExtensionSet, Message};
        use buffa_descriptor::generated::descriptor::FileDescriptorSet;
        let mut fds = FileDescriptorSet::decode_from_slice(crate::types::DESCRIPTORS).unwrap();
        let m = fds
            .file
            .iter_mut()
            .flat_map(|f| f.service.iter_mut())
            .filter(|s| s.name.as_deref() == Some("PostService"))
            .flat_map(|s| s.method.iter_mut())
            .find(|m| m.name.as_deref() == Some("CreatePost"))
            .unwrap();
        m.options.get_or_insert_default().set_extension(&crate::types::pointman::v1::__buffa::ext::FROM_MACHINE, true);
        let bytes = fds.encode_to_vec();
        let pool = Arc::new(DescriptorPool::decode(&bytes).unwrap());
        let ours = doors(&pool);
        let marked: Vec<&Door> = ours.iter().flat_map(|s| &s.methods).filter(|d| d.from_machine).collect();
        let secrets = ["ShareSecret", "StoreSecret", "SaveSecret", "UseSecret"];
        assert_eq!(marked.iter().map(|d| d.method.as_str()).collect::<Vec<_>>(), [&["CreatePost"][..], &secrets].concat());
        assert!(marked.iter().all(|d| !crate::cli::typed::commanded(d)), "MCP tools only");
        let real = crate::cli::typed::services().iter().flat_map(|s| &s.methods).filter(|d| d.from_machine);
        assert_eq!(real.map(|d| d.method.as_str()).collect::<Vec<_>>(), secrets);
        // core's derivation over the same fixture says the same
        let file = std::env::temp_dir().join(format!("pointman-doors-from-machine-{}.pb", std::process::id()));
        std::fs::write(&file, &bytes).unwrap();
        let theirs = surfaces_of(Some(&file));
        std::fs::remove_file(&file).ok();
        let theirs: Vec<Value> = theirs["services"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|s| s["methods"].as_array().unwrap().clone())
            .filter(|m| m["from_machine"] == true)
            .collect();
        assert_eq!(theirs, marked.iter().map(|d| serde_json::to_value(d).unwrap()).collect::<Vec<_>>());
    }

    #[test]
    fn names() {
        assert_eq!(snake("CreatePost"), "create_post");
        assert_eq!(kebab("reply_to"), "reply-to");
        assert_eq!(plural("Post"), "Posts");
        assert_eq!(plural("Search"), "Searches");
        assert_eq!(singular("Posts"), "Post");
        assert_eq!(thousands(40_000), "40,000");
        assert_eq!(thousands(200), "200");
        assert_eq!(thousands(1_234_567), "1,234,567");
        assert_eq!(vars("/v1/workspaces/{workspace}/posts/{post.id}:move"), ["workspace", "post.id"]);
        assert_eq!(var_name("post.id"), "post");
    }
}
