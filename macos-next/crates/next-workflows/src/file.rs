//! A workflow's file as the editor's fields hold it (Swift's `WorkflowFile`, ios/MessageBoard/Support/Workflows.swift):
//! its name and `on`, the trigger with its own fields and `where`, and its steps, each with its id, its `if` and its
//! fields in the file's order. Read from the file's TOML, and written back the way docs/dev/workflows.md writes one, so
//! a file the fields can show comes back as it was. A file they can't show (a graph's `[[node]]`s, a key they don't
//! know) says why, and the editor shows it as text.
//!
//! The schema (`Schema`) is core's GetWorkflowSchema: each trigger's and step's fields, in core's order, and what each
//! gives the steps after it (the `{{ }}` picker's rows).

use next_board::WorkflowSchema;
use serde_json::Value;

/// A value in the file, as TOML has it (Swift's `TOMLValue`).
#[derive(Clone, Debug, PartialEq)]
pub enum V {
    Str(String),
    Int(i64),
    Float(f64),
    Bool(bool),
    List(Vec<V>),
    Table(Vec<(String, V)>),
}

impl V {
    pub fn text(&self) -> Option<&str> {
        match self {
            V::Str(s) => Some(s),
            _ => None,
        }
    }

    /// As TOML writes it (Swift's `TOMLWrite.value`).
    pub fn toml(&self) -> String {
        match self {
            V::Str(s) => quoted(s),
            V::Int(i) => i.to_string(),
            V::Float(f) if f.is_nan() => "nan".into(),
            V::Float(f) if f.is_infinite() => if *f > 0. { "inf".into() } else { "-inf".into() },
            V::Float(f) if *f == f.round() && f.abs() < 1e15 => format!("{f:.1}"),
            V::Float(f) => f.to_string(),
            V::Bool(b) => b.to_string(),
            V::List(a) => format!("[{}]", a.iter().map(V::toml).collect::<Vec<_>>().join(", ")),
            V::Table(t) => inline(t),
        }
    }

    /// As a person reads it, without quotes (Swift's `TOMLWrite.plain`).
    pub fn plain(&self) -> String {
        match self {
            V::Str(s) => s.clone(),
            V::Int(i) => i.to_string(),
            V::Float(f) => f.to_string(),
            V::Bool(b) => b.to_string(),
            V::List(_) | V::Table(_) => self.toml(),
        }
    }
}

/// A TOML basic string, escaped as Swift's `TOMLWrite.string`.
pub fn quoted(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if (c as u32) < 0x20 || c as u32 == 0x7F => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A key, bare when it can be.
pub fn key(k: &str) -> String {
    if !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') { k.to_string() } else { quoted(k) }
}

/// `{ a = 1, b = "x" }`, or `{}`.
pub fn inline(pairs: &[(String, V)]) -> String {
    if pairs.is_empty() {
        return "{}".into();
    }
    format!("{{ {} }}", pairs.iter().map(|(k, v)| format!("{} = {}", key(k), v.toml())).collect::<Vec<_>>().join(", "))
}

/// A table's fields in the file's order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fields(pub Vec<(String, V)>);

impl Fields {
    pub fn get(&self, k: &str) -> Option<&V> {
        self.0.iter().find(|(n, _)| n == k).map(|(_, v)| v)
    }

    pub fn string(&self, k: &str) -> Option<&str> {
        self.get(k).and_then(V::text)
    }

    /// Set in its place, or added at the end; None takes it out.
    pub fn put(&mut self, k: &str, v: Option<V>) {
        match (self.0.iter().position(|(n, _)| n == k), v) {
            (Some(i), Some(v)) => self.0[i].1 = v,
            (None, Some(v)) => self.0.push((k.to_string(), v)),
            (Some(i), None) => {
                self.0.remove(i);
            }
            (None, None) => {}
        }
    }

    /// A text field: empty takes it out of the file.
    pub fn set_text(&mut self, k: &str, text: &str) {
        self.put(k, (!text.is_empty()).then(|| V::Str(text.to_string())));
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// One of `where`'s or `if`'s conditions: a field, a test (is, is_not, has, exists, above, below), and its value.
#[derive(Clone, Debug, PartialEq)]
pub struct Condition {
    pub field: String,
    pub test: String,
    pub value: V,
}

impl Condition {
    /// "action is opened": the field without `event.`, as Swift's rows show it.
    pub fn words(&self) -> String {
        let field = self.field.strip_prefix("event.").unwrap_or(&self.field);
        let test = if self.test == "is_not" { "is not" } else { &self.test };
        format!("{field} {test} {}", self.value.plain())
    }

    /// `{ field = "event.action", is = "opened" }`
    pub fn toml(&self) -> String {
        format!("{{ field = {}, {} = {} }}", quoted(&self.field), self.test, self.value.toml())
    }
}

pub const TESTS: [&str; 6] = ["is", "is_not", "has", "exists", "above", "below"];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Trigger {
    pub kind: String,
    /// its own fields (verify, header, cron, zone, event): not `kind` or `where`
    pub fields: Fields,
    /// `where`: every one must hold of the event for a run to start
    pub conditions: Vec<Condition>,
}

impl Trigger {
    pub fn of(kind: &str) -> Trigger {
        Trigger { kind: kind.to_string(), ..Default::default() }
    }
}

/// One step. Its `tag` is the editor's own, so a card keeps its fields while its id is edited; two steps are the same
/// when all but their tags are.
#[derive(Clone, Debug)]
pub struct Step {
    pub tag: u64,
    /// its name in later steps (`steps.<id>.post`)
    pub id: String,
    pub kind: String,
    pub fields: Fields,
    /// `if`: every one must hold, else it's skipped
    pub conditions: Vec<Condition>,
}

impl PartialEq for Step {
    fn eq(&self, o: &Step) -> bool {
        self.id == o.id && self.kind == o.kind && self.fields == o.fields && self.conditions == o.conditions
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct WorkflowFile {
    pub name: String,
    pub on: bool,
    pub trigger: Trigger,
    pub steps: Vec<Step>,
    /// the next step's tag
    next_tag: u64,
}

impl Default for WorkflowFile {
    fn default() -> Self {
        WorkflowFile { name: String::new(), on: false, trigger: Trigger::of("webhook"), steps: vec![], next_tag: 1 }
    }
}

/// The triggers a workflow can start from in the editor, in Swift's order (`Workflows.triggerKinds`).
pub const TRIGGER_KINDS: [&str; 4] = ["webhook", "canary", "schedule", "event"];
/// The steps the editor adds, in Swift's order (`Workflows.stepKinds`).
pub const STEP_KINDS: [&str; 7] = ["post", "wake", "panel", "needs_you", "ask", "wait", "stop"];

/// A trigger's kind in words (Swift's `Workflows.triggerName`).
pub fn trigger_name(kind: &str) -> String {
    match kind {
        "webhook" => "Webhook",
        "canary" => "Canary",
        "schedule" => "Schedule",
        "event" => "Board event",
        "extension" => "Extension event",
        "manual" => "Started by hand",
        "" => "No trigger",
        other => other,
    }
    .to_string()
}

/// A step's kind in words (Swift's `Workflows.stepName`).
pub fn step_name(kind: &str) -> String {
    match kind {
        "post" => "Post",
        "wake" => "Wake an agent",
        "panel" => "Open a panel",
        "needs_you" => "Needs you",
        "ask" => "Ask",
        "wait" => "Wait",
        "stop" => "Stop",
        "call" => "Run a command",
        other => other,
    }
    .to_string()
}

/// A board event in words (Swift's `WorkflowTriggerSection.eventName`).
pub fn event_name(e: &str) -> String {
    match e {
        "post.created" => "A post",
        "channel.created" => "A new channel",
        "item.created" => "A task made",
        "item.updated" => "A task changed",
        "item.moved" => "A task moved",
        "run.updated" => "An agent's run",
        "job.updated" => "A job",
        "node.updated" => "A machine",
        "needs_you.changed" => "Needs you",
        other => other,
    }
    .to_string()
}

/// A webhook's signatures, as Swift's picker has them: what the file says, and its words.
pub const VERIFY: [(&str, &str); 4] = [
    ("secret-url", "The address is the secret"),
    ("hmac-sha256", "HMAC-SHA256, in a header"),
    ("github", "GitHub (sha256 header)"),
    ("stripe", "Stripe"),
];

/// Swift's `Workflows.validStepID`.
pub fn valid_step_id(id: &str) -> bool {
    let mut c = id.chars();
    c.next().is_some_and(|f| f.is_ascii_lowercase())
        && id.len() <= 32
        && c.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

/// Swift's `Workflows.validField`: `event.x` or `steps.id.x`, up to 8 deep.
pub fn valid_field(f: &str) -> bool {
    let mut parts = f.split('.');
    matches!(parts.next(), Some("event" | "steps"))
        && {
            let rest: Vec<&str> = parts.collect();
            (1..=8).contains(&rest.len()) && rest.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        }
}

fn value(v: &toml_edit::Value) -> Result<V, String> {
    use toml_edit::Value as T;
    Ok(match v {
        T::String(s) => V::Str(s.value().clone()),
        T::Integer(i) => V::Int(*i.value()),
        T::Float(f) => V::Float(*f.value()),
        T::Boolean(b) => V::Bool(*b.value()),
        T::Datetime(d) => V::Str(d.value().to_string()),
        T::Array(a) => V::List(a.iter().map(value).collect::<Result<_, _>>()?),
        T::InlineTable(t) => V::Table(t.iter().map(|(k, v)| Ok((k.to_string(), value(v)?))).collect::<Result<_, String>>()?),
    })
}

fn item(i: &toml_edit::Item) -> Result<V, String> {
    match i {
        toml_edit::Item::Value(v) => value(v),
        toml_edit::Item::Table(t) => Ok(V::Table(t.iter().map(|(k, i)| Ok((k.to_string(), item(i)?))).collect::<Result<_, String>>()?)),
        toml_edit::Item::ArrayOfTables(a) => Ok(V::List(
            a.iter().map(|t| Ok(V::Table(t.iter().map(|(k, i)| Ok((k.to_string(), item(i)?))).collect::<Result<_, String>>()?))).collect::<Result<_, String>>()?,
        )),
        toml_edit::Item::None => Err("nothing there".into()),
    }
}

fn table(v: &V) -> Option<&[(String, V)]> {
    match v {
        V::Table(t) => Some(t),
        _ => None,
    }
}

fn get<'a>(t: &'a [(String, V)], k: &str) -> Option<&'a V> {
    t.iter().find(|(n, _)| n == k).map(|(_, v)| v)
}

fn conditions(v: Option<&V>, at: &str) -> Result<Vec<Condition>, String> {
    let Some(v) = v else { return Ok(vec![]) };
    let V::List(list) = v else { return Err(format!("{at}: a list of conditions")) };
    list.iter()
        .enumerate()
        .map(|(n, c)| {
            let bad = || format!("{at}[{}]: {{field, and one test}}", n + 1);
            let t = table(c).ok_or_else(bad)?;
            let Some(V::Str(field)) = get(t, "field") else { return Err(bad()) };
            let tests: Vec<&(String, V)> = t.iter().filter(|(k, _)| k != "field").collect();
            match tests.as_slice() {
                [(test, v)] if TESTS.contains(&test.as_str()) => Ok(Condition { field: field.clone(), test: test.clone(), value: v.clone() }),
                _ => Err(format!("{at}[{}]: one test: is, is_not, has, exists, above or below", n + 1)),
            }
        })
        .collect()
}

/// TOML that doesn't read, as Swift's TOMLError says it: "line 2: invalid string; expected `"`, `'`".
fn toml_why(e: &toml_edit::TomlError) -> String {
    let text = e.to_string();
    let line = text.lines().next().and_then(|l| l.split("line ").nth(1)?.split(',').next().map(str::to_string));
    // after the caret's lines, what's wrong
    let what: Vec<&str> = text.lines().skip(1).map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('|') && !l.contains(" | ") && !l.chars().next().is_some_and(|c| c.is_ascii_digit())).collect();
    match line {
        Some(n) => format!("line {n}: {}", what.join("; ")),
        None => what.join("; "),
    }
}

impl WorkflowFile {
    /// The file `text` says; Err why when the fields can't show it (Swift's `WorkflowFile(toml:)` and `why`), so it
    /// opens as text.
    pub fn parse(text: &str) -> Result<WorkflowFile, String> {
        let doc: toml_edit::DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| toml_why(&e))?;
        let top: Vec<(String, V)> = doc.iter().map(|(k, i)| Ok((k.to_string(), item(i)?))).collect::<Result<_, String>>()?;
        let mut f = WorkflowFile::default();
        for (k, v) in &top {
            match (k.as_str(), v) {
                ("name", V::Str(s)) => f.name = s.clone(),
                ("name", _) => return Err("name: a name is text".into()),
                ("on", V::Bool(b)) => f.on = *b,
                ("on", _) => return Err("on: true or false".into()),
                ("trigger", V::Table(t)) => {
                    let Some(V::Str(kind)) = get(t, "kind") else { return Err("trigger.kind: the trigger's kind".into()) };
                    f.trigger.kind = kind.clone();
                    f.trigger.fields = Fields(t.iter().filter(|(k, _)| k != "kind" && k != "where").cloned().collect());
                    f.trigger.conditions = conditions(get(t, "where"), "trigger.where")?;
                }
                ("trigger", _) => return Err("trigger: a [trigger] table".into()),
                ("step", V::List(list)) => {
                    for (n, s) in list.iter().enumerate() {
                        let at = format!("step {}", n + 1);
                        let t = table(s).ok_or_else(|| format!("{at}: a [[step]] table"))?;
                        let id = match get(t, "id") {
                            Some(V::Str(s)) => s.clone(),
                            None => format!("step{}", n + 1),
                            Some(_) => return Err(format!("{at}.id: a short id")),
                        };
                        let kinds: Vec<&(String, V)> = t.iter().filter(|(k, _)| k != "id" && k != "if").collect();
                        let [(kind, V::Table(args))] = kinds.as_slice() else {
                            return Err(format!("{at}: one kind of step, as a table of its fields"));
                        };
                        let tag = f.tag();
                        f.steps.push(Step { tag, id, kind: kind.clone(), fields: Fields(args.clone()), conditions: conditions(get(t, "if"), &format!("{at}.if"))? });
                    }
                }
                ("step", _) => return Err("step: [[step]] tables".into()),
                (k, _) => return Err(format!("{k}: not a workflow's field")),
            }
        }
        Ok(f)
    }

    fn tag(&mut self) -> u64 {
        let t = self.next_tag;
        self.next_tag += 1;
        t
    }

    /// The file as TOML, in docs/dev/workflows.md's order (Swift's `toml`): name and on, the trigger with its `where`,
    /// then each step's id, `if` and fields.
    pub fn toml(&self) -> String {
        let mut out = format!("name = {}\non = {}\n\n[trigger]\nkind = {}\n", quoted(&self.name), self.on, quoted(&self.trigger.kind));
        for (k, v) in &self.trigger.fields.0 {
            out += &format!("{} = {}\n", key(k), v.toml());
        }
        if !self.trigger.conditions.is_empty() {
            out += "where = [\n";
            for c in &self.trigger.conditions {
                out += &format!("  {},\n", c.toml());
            }
            out += "]\n";
        }
        for s in &self.steps {
            out += &format!("\n[[step]]\nid = {}\n", quoted(&s.id));
            if !s.conditions.is_empty() {
                out += &format!("if = [{}]\n", s.conditions.iter().map(Condition::toml).collect::<Vec<_>>().join(", "));
            }
            out += &format!("{} = {}\n", key(&s.kind), inline(&s.fields.0));
        }
        out
    }

    /// A new step of `kind` at the end, with an id no other step has (`post`, then `post2`): its tag.
    pub fn add(&mut self, kind: &str) -> u64 {
        let id = self.free_id(kind);
        let tag = self.tag();
        self.steps.push(Step { tag, id, kind: kind.to_string(), fields: Fields::default(), conditions: vec![] });
        tag
    }

    /// An id like `base` that no step has yet, as core reads ids.
    pub fn free_id(&self, base: &str) -> String {
        let mut stem = base.to_lowercase().replace(' ', "_");
        if !valid_step_id(&stem) {
            stem = "step".into();
        }
        let taken = |s: &str| self.steps.iter().any(|x| x.id == s);
        if !taken(&stem) {
            return stem;
        }
        (2..).map(|n| format!("{stem}{n}")).find(|s| !taken(s)).expect("a free one")
    }

    pub fn step(&self, tag: u64) -> Option<&Step> {
        self.steps.iter().find(|s| s.tag == tag)
    }

    pub fn step_mut(&mut self, tag: u64) -> Option<&mut Step> {
        self.steps.iter_mut().find(|s| s.tag == tag)
    }

    /// Moves a step by `by` places, staying in the list.
    pub fn move_step(&mut self, tag: u64, by: isize) {
        let Some(i) = self.steps.iter().position(|s| s.tag == tag) else { return };
        let j = i as isize + by;
        if j >= 0 && (j as usize) < self.steps.len() {
            self.steps.swap(i, j as usize);
        }
    }

    pub fn remove(&mut self, tag: u64) {
        self.steps.retain(|s| s.tag != tag);
    }

    /// The trigger, picked: a new one of `kind` (its fields and `where` go), unless it's that already.
    pub fn set_trigger(&mut self, kind: &str) {
        if self.trigger.kind != kind {
            self.trigger = Trigger::of(kind);
        }
    }

    /// The steps before the one tagged `tag`: what its fields can read.
    pub fn steps_before(&self, tag: u64) -> &[Step] {
        let n = self.steps.iter().position(|s| s.tag == tag).unwrap_or(self.steps.len());
        &self.steps[..n]
    }
}

/// One of a trigger's or a step's fields, as core's schema has it.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub name: String,
    pub required: bool,
    pub help: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Kind {
    pub fields: Vec<Field>,
    pub gives: Vec<String>,
}

/// GetWorkflowSchema's triggers and steps by their kind's word, fields in core's order (Swift's `WorkflowSchema`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Schema {
    pub triggers: Vec<(String, Kind)>,
    pub steps: Vec<(String, Kind)>,
    pub board_events: Vec<String>,
}

/// The order fields show in: core's own (server/workflows.py), as Swift's `WorkflowSchema.order`.
fn order(kind: &str) -> &'static [&'static str] {
    match kind {
        "post" => &["channel", "thread", "reply_to", "text"],
        "wake" => &["agent", "thread", "instructions"],
        "panel" => &["person", "device", "thread", "project", "page", "extension", "pane", "instructions"],
        "needs_you" => &["person", "title", "text"],
        "ask" => &["person", "text", "options", "thread"],
        "wait" => &["for", "in", "from", "minutes"],
        "stop" => &["as", "why"],
        "webhook" => &["verify", "header"],
        "schedule" => &["cron", "zone"],
        "event" => &["event"],
        _ => &[],
    }
}

/// "WORKFLOW_STEP_KIND_NEEDS_YOU" → "needs_you"
fn word(v: &Value, prefix: &str) -> Option<String> {
    let s = v.as_str()?.strip_prefix(prefix)?.to_lowercase();
    (s != "unspecified").then_some(s)
}

/// A step's text fields can fill from: `{{ field }}`, and where it comes from ("The event", or the step's id).
#[derive(Clone, Debug, PartialEq)]
pub struct Pick {
    pub field: String,
    pub from: String,
}

impl Schema {
    pub fn of(s: &WorkflowSchema) -> Schema {
        let v = serde_json::to_value(s).unwrap_or_default();
        let kinds = |list: &str, prefix: &str| -> Vec<(String, Kind)> {
            v[list]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|t| {
                    let name = word(&t["kind"], prefix)?;
                    let at = |f: &Field| order(&name).iter().position(|n| *n == f.name).unwrap_or(usize::MAX);
                    let mut fields: Vec<Field> = t["fields"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|f| Field {
                            name: f["name"].as_str().unwrap_or_default().to_string(),
                            required: f["required"].as_bool().unwrap_or(false),
                            help: f["help"].as_str().unwrap_or_default().to_string(),
                        })
                        .collect();
                    fields.sort_by(|a, b| at(a).cmp(&at(b)).then_with(|| a.name.cmp(&b.name)));
                    let gives = t["gives"].as_array().into_iter().flatten().filter_map(|g| g.as_str().map(str::to_string)).collect();
                    Some((name, Kind { fields, gives }))
                })
                .collect()
        };
        Schema {
            triggers: kinds("triggers", "WORKFLOW_TRIGGER_KIND_"),
            steps: kinds("steps", "WORKFLOW_STEP_KIND_"),
            board_events: v["boardEvents"].as_array().into_iter().flatten().filter_map(|e| e.as_str().map(str::to_string)).collect(),
        }
    }

    pub fn trigger(&self, kind: &str) -> Option<&Kind> {
        self.triggers.iter().find(|(k, _)| k == kind).map(|(_, k)| k)
    }

    pub fn step(&self, kind: &str) -> Option<&Kind> {
        self.steps.iter().find(|(k, _)| k == kind).map(|(_, k)| k)
    }

    /// A step's field rows: the schema's for its kind, then any others the file has (Swift's `fields(for:)`).
    pub fn fields_for(&self, step: &Step) -> Vec<Field> {
        let mut out = self.step(&step.kind).map(|k| k.fields.clone()).unwrap_or_default();
        for (k, _) in &step.fields.0 {
            if !out.iter().any(|f| &f.name == k) {
                out.push(Field { name: k.clone(), required: false, help: String::new() });
            }
        }
        out
    }

    /// What a step's text can read (Swift's `picks`): the trigger's fields the schema names, then what each earlier
    /// step gives (`steps.<id>.<field>`), each once.
    pub fn picks(&self, file: &WorkflowFile, tag: u64) -> Vec<Pick> {
        let mut out: Vec<Pick> = self
            .trigger(&file.trigger.kind)
            .map(|k| k.gives.iter().filter(|g| valid_field(g)).map(|g| Pick { field: g.clone(), from: "The event".into() }).collect())
            .unwrap_or_default();
        for s in file.steps_before(tag) {
            for g in self.step(&s.kind).map(|k| k.gives.as_slice()).unwrap_or_default() {
                out.push(Pick { field: format!("steps.{}.{g}", s.id), from: s.id.clone() });
            }
        }
        let mut seen = std::collections::HashSet::new();
        out.retain(|p| seen.insert(p.field.clone()));
        out
    }
}

/// A field's placeholder, as Swift's step cards have them.
pub fn placeholder(name: &str) -> &'static str {
    match name {
        "channel" => "ch_101 or @handle",
        "agent" => "shipwright",
        "person" => "james",
        "thread" => "steps.<id>.post",
        "reply_to" | "in" => "steps.<id>.post",
        "for" => "reply or time",
        "as" => "done or failed",
        "page" => "https://…",
        "options" => "Real, A test",
        "minutes" => "30",
        "cron" => "0 9 * * 1-5",
        "header" => "X-Signature",
        _ => "",
    }
}

/// A field that takes a paragraph, and has the `{{ }}` picker (Swift's `long`, and its title and page).
pub fn long(name: &str) -> bool {
    matches!(name, "text" | "instructions" | "why")
}

pub fn fills(name: &str) -> bool {
    long(name) || matches!(name, "title" | "page")
}

/// A step's field as typed in its box: options as "a, b", minutes as a number, the rest as text.
pub fn shown(step: &Step, name: &str) -> String {
    match (name, step.fields.get(name)) {
        ("options", Some(V::List(a))) => a.iter().filter_map(V::text).collect::<Vec<_>>().join(", "),
        (_, Some(v)) => v.plain(),
        (_, None) => String::new(),
    }
}

/// What's typed in a step's field, into the file: options split on commas, minutes a whole number (else none), empty
/// taken out.
pub fn typed(step: &mut Step, name: &str, text: &str) {
    match name {
        "options" => {
            let o: Vec<V> = text.split(',').map(str::trim).filter(|s| !s.is_empty()).map(|s| V::Str(s.to_string())).collect();
            step.fields.put("options", (!o.is_empty()).then_some(V::List(o)));
        }
        "minutes" => step.fields.put("minutes", text.trim().parse::<i64>().ok().map(V::Int)),
        _ => step.fields.set_text(name, text),
    }
}

/// What a person typed as the value a condition tests (Swift's `TOMLWrite.typed`): a number or true/false when it reads
/// as one, else text; `exists` takes true unless it says false.
pub fn typed_value(text: &str, test: &str) -> V {
    let t = text.trim();
    if test == "exists" {
        return V::Bool(t.to_lowercase() != "false");
    }
    match t {
        "true" => V::Bool(true),
        "false" => V::Bool(false),
        _ => match (t.parse::<i64>(), t.parse::<f64>()) {
            (Ok(i), _) => V::Int(i),
            (_, Ok(f)) if t.contains('.') => V::Float(f),
            _ => V::Str(text.to_string()),
        },
    }
}

impl Condition {
    /// The next test, as Swift's picker sets one: `exists` tests true, `above` and `below` a number (0 if it wasn't).
    pub fn next_test(&mut self) {
        let at = TESTS.iter().position(|t| *t == self.test).map(|i| (i + 1) % TESTS.len()).unwrap_or(0);
        self.test = TESTS[at].to_string();
        if self.test == "exists" {
            self.value = V::Bool(true);
        }
        if matches!(self.test.as_str(), "above" | "below") && !matches!(self.value, V::Int(_) | V::Float(_)) {
            self.value = V::Int(0);
        }
    }
}

impl WorkflowFile {
    /// The trigger's `where` (owner None) or a step's `if`.
    pub fn conditions_mut(&mut self, owner: Option<u64>) -> Option<&mut Vec<Condition>> {
        match owner {
            None => Some(&mut self.trigger.conditions),
            Some(tag) => self.step_mut(tag).map(|s| &mut s.conditions),
        }
    }

    pub fn conditions(&self, owner: Option<u64>) -> &[Condition] {
        match owner {
            None => &self.trigger.conditions,
            Some(tag) => self.step(tag).map(|s| s.conditions.as_slice()).unwrap_or_default(),
        }
    }
}

/// The test's words in a row (`is_not` reads "is not").
pub fn test_words(test: &str) -> &str {
    if test == "is_not" { "is not" } else { test }
}

// ---- the Filter's event (Swift's EventField, Condition.picked and holds)

/// A number as TOML keeps it (Swift's `TOMLWrite.number`): whole, an integer; else a float.
pub fn number(n: f64) -> V {
    if n == n.round() && n.abs() < 9e15 { V::Int(n as i64) } else { V::Float(n) }
}

/// One field of an event as the Filter lists it (Swift's `EventField`): the keys from the event's top, and its value.
#[derive(Clone, Debug, PartialEq)]
pub struct EventField {
    pub path: Vec<String>,
    pub value: Value,
}

impl EventField {
    /// `pull_request.base.ref`
    pub fn id(&self) -> String {
        self.path.join(".")
    }

    pub fn key(&self) -> &str {
        self.path.last().map(String::as_str).unwrap_or("")
    }

    pub fn depth(&self) -> usize {
        self.path.len().saturating_sub(1)
    }

    /// How conditions and `{{ }}` read it: `event.pull_request.base.ref`.
    pub fn field(&self) -> String {
        format!("event.{}", self.id())
    }

    /// Core can read it: each key letters, digits and _, at most 8 deep.
    pub fn usable(&self) -> bool {
        valid_field(&self.field())
    }

    pub fn opens(&self) -> bool {
        matches!(self.value, Value::Object(_) | Value::Array(_))
    }

    /// The value as the row shows it: text in quotes, a number or true/false as it is, ▾ for what opens.
    pub fn shown_value(&self) -> String {
        match &self.value {
            Value::String(s) => format!("“{}”", s.split_whitespace().collect::<Vec<_>>().join(" ")),
            Value::Number(n) => number(n.as_f64().unwrap_or_default()).plain(),
            Value::Bool(b) => b.to_string(),
            Value::Null => "null".into(),
            Value::Object(o) if o.is_empty() => "{}".into(),
            Value::Object(_) => "▾".into(),
            Value::Array(a) if a.is_empty() => "[]".into(),
            Value::Array(a) => format!("▾ {}", a.len()),
        }
    }
}

/// What an event's field names, when it's an id or a name the app opens (Swift's `WorkflowFilterSection.ref`): its
/// words, its kind (as the board's links name it) and its id. The field's menu opens it.
#[derive(Clone, Debug, PartialEq)]
pub struct Named {
    /// the value as the row shows it
    pub title: String,
    /// thread, channel, workflow, run, job, call, approval, member, machine
    pub kind: &'static str,
    pub id: String,
}

impl Named {
    /// The board's own link to it, as a post's words give one: `pm:channel:ch_12`.
    pub fn link(&self) -> String {
        format!("pm:{}:{}", self.kind, self.id)
    }

    /// "a channel", "a person or an agent"
    pub fn kind_words(&self) -> &'static str {
        match self.kind {
            "post" => "a post",
            "channel" => "a channel",
            "workflow" => "a workflow",
            "run" => "a workflow's run",
            "job" => "a job",
            "call" => "a call",
            "approval" => "an approval",
            "member" => "a person or an agent",
            "machine" => "a machine",
            _ => "something on the board",
        }
    }
}

impl EventField {
    /// What it names, if it's an id or a name the app opens: `ch_12`, `flow_4`, `run_56`, `job_`, `call_`,
    /// `apr_`; a channel's number, or a thread's (its first post's), under its key; an author's handle; a machine's name.
    pub fn names(&self) -> Option<Named> {
        let key = self.key().to_lowercase();
        let named = |kind: &'static str, id: String| Some(Named { title: self.shown_value().trim_matches(['“', '”']).to_string(), kind, id });
        match &self.value {
            Value::String(v) => {
                if let Some((prefix, n)) = v.split_once('_')
                    && !n.is_empty()
                    && n.bytes().all(|b| b.is_ascii_digit())
                {
                    let kind = match prefix {
                        "ch" => "channel",
                        "flow" => "workflow",
                        "run" => "run",
                        "job" => "job",
                        "call" => "call",
                        "apr" => "approval",
                        _ => return None,
                    };
                    return named(kind, v.clone());
                }
                let word = !v.is_empty() && !v.contains(char::is_whitespace);
                if word && ["author", "handle", "by", "member", "agent", "person"].contains(&key.as_str()) {
                    return named("member", v.clone());
                }
                if word && key == "machine" {
                    return named("machine", v.clone());
                }
                None
            }
            Value::Number(n) => {
                let n = n.as_f64().filter(|n| *n == n.round() && *n > 0.)? as u64;
                match key.as_str() {
                    "thread" | "thread_id" | "in_thread" => named("post", format!("post_{n}")),
                    "channel" | "channel_id" => named("channel", format!("ch_{n}")),
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

/// The most rows an event's fields take, so a huge payload can't swamp the screen.
pub const EVENT_ROWS: usize = 400;

/// Every field of `event`, depth first, an object's keys A to Z, at most `limit` rows (Swift's `EventField.rows`).
pub fn event_fields(event: &Value, limit: usize) -> Vec<EventField> {
    fn walk(v: &Value, path: &mut Vec<String>, out: &mut Vec<EventField>, limit: usize) {
        if out.len() >= limit {
            return;
        }
        if !path.is_empty() {
            out.push(EventField { path: path.clone(), value: v.clone() });
        }
        match v {
            Value::Object(o) => {
                let mut keys: Vec<&String> = o.keys().collect();
                keys.sort();
                for k in keys {
                    path.push(k.clone());
                    walk(&o[k], path, out, limit);
                    path.pop();
                }
            }
            Value::Array(a) => {
                for (i, x) in a.iter().enumerate() {
                    path.push(i.to_string());
                    walk(x, path, out, limit);
                    path.pop();
                }
            }
            _ => {}
        }
    }
    let mut out = vec![];
    walk(event, &mut vec![], &mut out, limit);
    out
}

/// The value at a field (`event.a.b`, `event.list.0`) of `ctx`, if it's there.
pub fn at<'a>(ctx: &'a Value, field: &str) -> Option<&'a Value> {
    field.split('.').try_fold(ctx, |v, k| match v {
        Value::Object(o) => o.get(k),
        Value::Array(a) => k.parse::<usize>().ok().and_then(|i| a.get(i)),
        _ => None,
    })
}

impl Condition {
    /// The condition a field of the event picks (Swift's `Condition.picked`): text, a number or true/false is it;
    /// null doesn't exist; an object or a list exists.
    pub fn picked(field: &str, value: &Value) -> Condition {
        let (test, value) = match value {
            Value::String(s) => ("is", V::Str(s.clone())),
            Value::Number(n) => ("is", number(n.as_f64().unwrap_or_default())),
            Value::Bool(b) => ("is", V::Bool(*b)),
            Value::Null => ("exists", V::Bool(false)),
            Value::Object(_) | Value::Array(_) => ("exists", V::Bool(true)),
        };
        Condition { field: field.to_string(), test: test.into(), value }
    }

    /// Whether it holds of `ctx` (`{event, steps}`), as core's `holds` decides (Swift's `Condition.holds`): for the
    /// Filter's ticks, never to decide what runs.
    pub fn holds(&self, ctx: &Value) -> bool {
        let got = at(ctx, &self.field);
        match self.test.as_str() {
            "exists" => match self.value {
                V::Bool(want) => got.is_some_and(|g| !g.is_null()) == want,
                _ => false,
            },
            "is" => same(got, &self.value),
            "is_not" => !same(got, &self.value),
            "has" => text(got).to_lowercase().contains(&self.value.plain().to_lowercase()),
            "above" | "below" => {
                let want = match self.value {
                    V::Int(i) => i as f64,
                    V::Float(f) => f,
                    _ => return false,
                };
                match got.and_then(Value::as_f64) {
                    Some(n) if self.test == "above" => n > want,
                    Some(n) => n < want,
                    None => false,
                }
            }
            _ => false,
        }
    }
}

fn same(got: Option<&Value>, want: &V) -> bool {
    match (got, want) {
        (Some(Value::String(a)), V::Str(b)) => a == b,
        (Some(Value::Number(a)), V::Int(b)) => a.as_f64() == Some(*b as f64),
        (Some(Value::Number(a)), V::Float(b)) => a.as_f64() == Some(*b),
        (Some(Value::Bool(a)), V::Bool(b)) => a == b,
        _ => false,
    }
}

/// What `has` looks in: text as it is, a number or true/false as Python writes it, an object or list as JSON.
fn text(got: Option<&Value>) -> String {
    match got {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => match n.as_f64().unwrap_or_default() {
            0.0 => String::new(),
            f => number(f).plain(),
        },
        Some(Value::Bool(b)) => if *b { "True".into() } else { String::new() },
        Some(v @ (Value::Object(_) | Value::Array(_))) => v.to_string(),
        Some(Value::Null) | None => String::new(),
    }
}

impl WorkflowFile {
    /// A field of the event clicked: its condition into the trigger's `where`, or out again when one on it's there.
    pub fn toggle(&mut self, c: Condition) {
        match self.trigger.conditions.iter().position(|x| x.field == c.field) {
            Some(i) => {
                self.trigger.conditions.remove(i);
            }
            None => self.trigger.conditions.push(c),
        }
    }

    /// Whether a condition on `field` is in the trigger's `where`.
    pub fn filters(&self, field: &str) -> bool {
        self.trigger.conditions.iter().any(|c| c.field == field)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use next_board::workflow_writes::{CANARY, GTM_DRAFT, GTM_LIVE};

    #[test]
    fn an_events_fields_list_depth_first_their_keys_a_to_z() {
        let e = serde_json::json!({"ref": "refs/heads/main", "repo": {"name": "pointman", "stars": 3}, "tags": ["a", {"x": null}], "big key": 1, "forced": false});
        let rows = event_fields(&e, EVENT_ROWS);
        let ids: Vec<String> = rows.iter().map(EventField::id).collect();
        assert_eq!(ids, ["big key", "forced", "ref", "repo", "repo.name", "repo.stars", "tags", "tags.0", "tags.1", "tags.1.x"]);
        let shown: Vec<String> = rows.iter().map(EventField::shown_value).collect();
        assert_eq!(shown, ["1", "false", "“refs/heads/main”", "▾", "“pointman”", "3", "▾ 2", "“a”", "▾", "null"]);
        assert_eq!((rows[4].depth(), rows[4].key(), rows[4].field()), (1, "name", "event.repo.name".to_string()));
        assert!(!rows[0].usable(), "core can't read a key with a space");
        assert!(rows[3].opens() && !rows[2].opens());
        assert_eq!(event_fields(&e, 3).len(), 3, "at most the limit");
    }

    #[test]
    fn a_picked_field_toggles_its_condition_and_holds_of_its_event() {
        let e = serde_json::json!({"event": {"ref": "refs/heads/main", "n": 4, "ok": true, "gone": null, "repo": {"name": "Pointman"}, "l": [1, 2]}});
        let c = |f: &str| Condition::picked(&format!("event.{f}"), at(&e, &format!("event.{f}")).unwrap());
        assert_eq!(c("ref").toml(), "{ field = \"event.ref\", is = \"refs/heads/main\" }");
        assert_eq!(c("n").toml(), "{ field = \"event.n\", is = 4 }");
        assert_eq!(c("ok").toml(), "{ field = \"event.ok\", is = true }");
        assert_eq!(c("gone").toml(), "{ field = \"event.gone\", exists = false }");
        assert_eq!(c("repo").toml(), "{ field = \"event.repo\", exists = true }");
        for f in ["ref", "n", "ok", "gone", "repo", "l"] {
            assert!(c(f).holds(&e), "{f} picked from the event holds of it");
        }
        let cond = |field: &str, test: &str, value: V| Condition { field: field.into(), test: test.into(), value };
        assert!(cond("event.repo.name", "has", V::Str("point".into())).holds(&e), "has: any case");
        assert!(cond("event.n", "above", V::Int(3)).holds(&e) && !cond("event.n", "below", V::Int(3)).holds(&e));
        assert!(cond("event.ref", "is_not", V::Str("main".into())).holds(&e));
        assert!(!cond("event.n", "is", V::Str("4".into())).holds(&e), "a number isn't its text");
        assert!(cond("event.l.1", "is", V::Int(2)).holds(&e), "a list's item by its place");
        assert!(cond("event.nope", "exists", V::Bool(false)).holds(&e) && !cond("event.nope", "is", V::Str(String::new())).holds(&e));
        let mut f = WorkflowFile::parse(CANARY).unwrap();
        assert!(!f.filters("event.ref"));
        f.toggle(c("ref"));
        assert!(f.filters("event.ref"));
        assert!(f.toml().contains("where = [\n  { field = \"event.ref\", is = \"refs/heads/main\" },\n]"), "{}", f.toml());
        f.toggle(c("ref"));
        assert!(!f.filters("event.ref") && f.trigger.conditions.is_empty(), "clicked again, it's out");
    }

    #[test]
    fn a_step_list_reads_and_writes_back_as_it_was() {
        for text in [CANARY, GTM_LIVE, GTM_DRAFT] {
            let f = WorkflowFile::parse(text).unwrap();
            assert_eq!(f.toml(), text, "written back as read");
        }
        let f = WorkflowFile::parse(CANARY).unwrap();
        assert_eq!((f.name.as_str(), f.on, f.trigger.kind.as_str()), ("Canary fired", true, "canary"));
        assert_eq!(f.steps.iter().map(|s| (s.id.as_str(), s.kind.as_str())).collect::<Vec<_>>(), [("say", "post"), ("check", "wake")]);
        assert_eq!(f.steps[0].fields.string("channel"), Some("#security"));
    }

    #[test]
    fn conditions_and_odd_values_round_trip() {
        let text = "name = \"Q \\\"x\\\"\\n2\"\non = false\n\n[trigger]\nkind = \"event\"\nevent = \"post.created\"\nwhere = [\n  { field = \"event.channel\", is = \"#support\" },\n  { field = \"event.n\", above = 2 },\n]\n\n[[step]]\nid = \"ask\"\nif = [{ field = \"event.ok\", exists = true }]\nask = { person = \"james\", text = \"Real?\", options = [\"Real\", \"A test\"] }\n\n[[step]]\nid = \"w\"\nwait = { for = \"time\", minutes = 30 }\n";
        let f = WorkflowFile::parse(text).unwrap();
        assert_eq!(f.name, "Q \"x\"\n2");
        assert_eq!(f.trigger.conditions.len(), 2);
        assert_eq!(f.trigger.conditions[1].words(), "n above 2");
        assert_eq!(f.steps[0].conditions[0].words(), "ok exists true");
        assert_eq!(shown(&f.steps[0], "options"), "Real, A test");
        assert_eq!(f.toml(), text);
    }

    #[test]
    fn what_the_fields_cant_show_says_why() {
        let graph = "name = \"g\"\n\n[[node]]\nid = \"t\"\nkind = \"trigger.canary\"\n";
        assert_eq!(WorkflowFile::parse(graph).unwrap_err(), "node: not a workflow's field");
        assert_eq!(WorkflowFile::parse("on = \"yes\"\n").unwrap_err(), "on: true or false");
        assert_eq!(WorkflowFile::parse("[[step]]\nid = \"a\"\npost = {}\nwake = {}\n").unwrap_err(), "step 1: one kind of step, as a table of its fields");
        assert_eq!(WorkflowFile::parse("[trigger]\nkind = \"webhook\"\nwhere = [{ field = \"x\" }]\n").unwrap_err(), "trigger.where[1]: one test: is, is_not, has, exists, above or below");
        let why = WorkflowFile::parse("name = \"a\"\non = \n").unwrap_err();
        assert!(why.starts_with("line 2: ") && why.len() > 9, "TOML that doesn't read, by its line: {why}");
    }

    #[test]
    fn steps_are_added_with_free_ids_moved_and_taken_out() {
        let mut f = WorkflowFile::parse(CANARY).unwrap();
        let a = f.add("post");
        let b = f.add("post");
        assert_eq!(f.steps.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["say", "check", "post", "post2"]);
        f.move_step(b, -1);
        assert_eq!(f.steps[2].tag, b);
        f.move_step(f.steps[0].tag, -1);
        assert_eq!(f.steps[0].id, "say", "the first stays first");
        f.remove(a);
        assert_eq!(f.steps.len(), 3);
        assert!(f.toml().ends_with("[[step]]\nid = \"post2\"\npost = {}\n"));
        f.set_trigger("schedule");
        assert_eq!(f.trigger, Trigger::of("schedule"));
        f.trigger.fields.set_text("cron", "0 9 * * 1-5");
        f.set_trigger("schedule");
        assert_eq!(f.trigger.fields.string("cron"), Some("0 9 * * 1-5"), "the same kind keeps its fields");
    }

    #[test]
    fn the_schema_orders_fields_as_core_and_picks_read_earlier_steps() {
        let b = next_board::FixtureBoard::new();
        let s = Schema::of(&next_board::Board::workflow_schema(&b));
        assert_eq!(s.triggers.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), TRIGGER_KINDS);
        assert_eq!(s.steps.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), STEP_KINDS);
        let post = s.step("post").unwrap();
        assert_eq!(post.fields.iter().map(|f| (f.name.as_str(), f.required)).collect::<Vec<_>>(), [("channel", false), ("thread", false), ("reply_to", false), ("text", true)]);
        assert!(s.board_events.contains(&"post.created".to_string()));
        let mut f = WorkflowFile::parse(CANARY).unwrap();
        f.steps[1].fields.set_text("odd", "x");
        assert_eq!(s.fields_for(&f.steps[1]).iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["agent", "thread", "instructions", "odd"]);
        let picks = s.picks(&f, f.steps[1].tag);
        assert_eq!(picks.first().map(|p| p.field.as_str()), Some("event.memo"));
        assert_eq!(picks.last(), Some(&Pick { field: "steps.say.post".into(), from: "say".into() }));
        assert!(s.picks(&f, f.steps[0].tag).iter().all(|p| p.from == "The event"), "the first step reads only the event");
    }

    #[test]
    fn a_conditions_value_is_typed_and_its_test_goes_round() {
        assert_eq!(typed_value("42", "is"), V::Int(42));
        assert_eq!(typed_value("4.5", "above"), V::Float(4.5));
        assert_eq!(typed_value("true", "is"), V::Bool(true));
        assert_eq!(typed_value("opened", "is"), V::Str("opened".into()));
        assert_eq!(typed_value("no", "exists"), V::Bool(true));
        assert_eq!(typed_value("False", "exists"), V::Bool(false));
        let mut c = Condition { field: "event.action".into(), test: "has".into(), value: V::Str("x".into()) };
        c.next_test();
        assert_eq!((c.test.as_str(), &c.value), ("exists", &V::Bool(true)));
        c.next_test();
        assert_eq!((c.test.as_str(), &c.value), ("above", &V::Int(0)));
        c.next_test();
        c.next_test();
        assert_eq!(c.test, "is", "round to the first");
        assert_eq!(c.toml(), "{ field = \"event.action\", is = 0 }");
    }

    #[test]
    fn typed_fields_go_into_the_file_as_their_kind() {
        let mut f = WorkflowFile::default();
        let t = f.add("ask");
        let s = f.step_mut(t).unwrap();
        typed(s, "options", "Real, , A test ");
        typed(s, "text", "Real?");
        assert_eq!(s.fields.get("options"), Some(&V::List(vec![V::Str("Real".into()), V::Str("A test".into())])));
        typed(s, "text", "");
        assert_eq!(s.fields.get("text"), None, "empty is taken out");
        let w = f.add("wait");
        let s = f.step_mut(w).unwrap();
        typed(s, "minutes", "45");
        assert_eq!(s.fields.get("minutes"), Some(&V::Int(45)));
        typed(s, "minutes", "soon");
        assert_eq!(s.fields.get("minutes"), None);
    }

    /// A field names what the app opens as Swift's `ref` reads it: an id by its prefix, a channel's or thread's number
    /// under its key, a handle under an author's key, a machine's name; nothing else does
    #[test]
    fn a_field_names_what_it_opens_as_swift_reads_it() {
        let ev = serde_json::json!({
            "place": "ch_12", "channel": 3, "thread_id": 40, "flow": "flow_4", "run": "run_56", "job": "job_7",
            "call": "call_8", "approval": "apr_9", "author": "velocity", "machine": "mac-m4", "title": "ch_x",
            "by": "two words", "count": 3, "other": "abc_12", "post": {"author": "loupe", "id": "post_5"}
        });
        let names: Vec<(String, Option<(&str, String)>)> = event_fields(&ev, EVENT_ROWS).iter().map(|f| (f.id(), f.names().map(|n| (n.kind, n.id)))).collect();
        let got = |id: &str| names.iter().find(|(i, _)| i == id).and_then(|(_, n)| n.clone());
        assert_eq!(got("place"), Some(("channel", "ch_12".into())));
        assert_eq!(got("channel"), Some(("channel", "ch_3".into())), "a channel's number under its key");
        assert_eq!(got("thread_id"), Some(("post", "post_40".into())), "a thread is named by its first post");
        assert_eq!(got("flow"), Some(("workflow", "flow_4".into())));
        assert_eq!(got("run"), Some(("run", "run_56".into())));
        assert_eq!(got("job"), Some(("job", "job_7".into())));
        assert_eq!(got("call"), Some(("call", "call_8".into())));
        assert_eq!(got("approval"), Some(("approval", "apr_9".into())));
        assert_eq!(got("author"), Some(("member", "velocity".into())));
        assert_eq!(got("post.author"), Some(("member", "loupe".into())), "the key, at any depth");
        assert_eq!(got("machine"), Some(("machine", "mac-m4".into())));
        for none in ["title", "by", "count", "other", "post", "post.id"] {
            assert_eq!(got(none), None, "{none} names nothing the app opens");
        }
        let f = event_fields(&ev, EVENT_ROWS).into_iter().find(|f| f.id() == "place").unwrap().names().unwrap();
        assert_eq!((f.title.as_str(), f.link(), f.kind_words()), ("ch_12", "pm:channel:ch_12".to_string(), "a channel"));
    }
}
