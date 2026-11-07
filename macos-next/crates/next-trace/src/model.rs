//! A trace with no drawing in it, so the tests can read it (ios/MessageBoard/Panes/PaneTrace.swift, ported): the
//! spans as a tree ordered by start (not list order: a live trace can break it); repeated calls grouped ("Bash ×12");
//! the rows that show, folded and filtered; and the time axis, fitted to what's open, with idle gaps over 30 s folded
//! into a marked break. Times are ms from the trace's start, as the API sends them.

use std::collections::{HashMap, HashSet};

use next_board::pb;
use pb::waterfall_view::span::{Kind as PbKind, State as PbState};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Agent,
    Run,
    Llm,
    Tool,
    Task,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum State {
    Running,
    Ok,
    Error,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub id: String,
    pub parent: Option<String>,
    pub kind: Kind,
    pub name: String,
    pub detail: String,
    /// whose: a handle
    pub agent: Option<String>,
    pub model: Option<String>,
    pub service: Option<String>,
    /// ms from the trace's start
    pub start: f64,
    /// none while it runs
    pub end: Option<f64>,
    /// none when unknown: a model call's own cost isn't
    pub cost: Option<f64>,
    pub tokens_in: Option<f64>,
    pub tokens_out: Option<f64>,
    pub tokens_cached: Option<f64>,
    pub state: State,
    pub input: Option<String>,
    pub output: Option<String>,
    /// its run's words are kept from this reader
    pub withheld: bool,
}

impl Span {
    /// a model or tool call: the leaves the axis measures work by
    pub fn is_call(&self) -> bool {
        matches!(self.kind, Kind::Llm | Kind::Tool)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Totals {
    pub ms: Option<f64>,
    pub cost: Option<f64>,
    pub tokens: Option<f64>,
    pub tokens_cached: Option<f64>,
    pub llm_calls: Option<f64>,
    pub tool_calls: Option<f64>,
    pub errors: Option<f64>,
}

impl Totals {
    pub fn from_pb(t: &pb::waterfall_view::Totals) -> Totals {
        Totals {
            ms: Some(t.ms as f64),
            cost: Some(t.cost_usd),
            tokens: Some(t.tokens as f64),
            tokens_cached: Some(t.tokens_cached as f64),
            llm_calls: Some(t.llm_calls as f64),
            tool_calls: Some(t.tool_calls as f64),
            errors: Some(t.errors as f64),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Trace {
    pub title: String,
    pub live: bool,
    /// when it starts, unix ms: every span's start and end count from it
    pub started: Option<f64>,
    pub totals: Totals,
    pub spans: Vec<Span>,
    /// the Live pane's one-line form
    pub compact: bool,
    /// the thread it traces
    pub thread: Option<String>,
}

/// Idle stretches longer than this fold into a break on the axis.
pub const IDLE: f64 = 30_000.;
/// the few calls of one tool in a row that make a group
pub const GROUP_FROM: usize = 2;

impl Trace {
    pub fn from_pb(v: &pb::WaterfallView) -> Trace {
        let spans = v
            .spans
            .iter()
            .map(|s| Span {
                id: s.id.clone(),
                parent: s.parent.clone(),
                kind: match s.kind.as_known() {
                    Some(PbKind::KIND_AGENT) => Kind::Agent,
                    Some(PbKind::KIND_RUN) => Kind::Run,
                    Some(PbKind::KIND_LLM) => Kind::Llm,
                    Some(PbKind::KIND_TASK) => Kind::Task,
                    _ => Kind::Tool,
                },
                name: s.name.clone(),
                detail: s.detail.clone().unwrap_or_default(),
                agent: s.agent.as_option().map(|a| a.name.clone()).filter(|n| !n.is_empty()),
                model: s.model.clone(),
                service: s.service.clone(),
                start: s.start_ms as f64,
                end: s.end_ms.map(|e| e as f64),
                cost: s.cost_usd,
                tokens_in: s.tokens_in.map(|t| t as f64),
                tokens_out: s.tokens_out.map(|t| t as f64),
                tokens_cached: s.tokens_cached.map(|t| t as f64),
                state: match s.state.as_known() {
                    Some(PbState::STATE_RUNNING) => State::Running,
                    Some(PbState::STATE_ERROR) => State::Error,
                    _ => State::Ok,
                },
                input: s.input.clone(),
                output: s.output.clone(),
                withheld: s.withheld,
            })
            .collect();
        Trace {
            title: v.title.clone(),
            live: v.state == pb::waterfall_view::State::STATE_LIVE,
            started: v.started.as_option().map(|t| t.seconds as f64 * 1000. + t.nanos as f64 / 1e6),
            totals: v.totals.as_option().map(Totals::from_pb).unwrap_or_default(),
            spans,
            compact: v.compact,
            thread: v.thread.as_option().map(|t| t.id.clone()),
        }
    }

    /// The trace's last moment: the latest start or end any span has, or its totals' length if that's later.
    pub fn last(&self) -> f64 {
        self.spans.iter().fold(self.totals.ms.unwrap_or(0.), |m, s| m.max(s.end.unwrap_or(s.start)).max(s.start))
    }

    /// Now, in the trace's ms: the clock while it's live (never before what's already happened), else its end.
    pub fn now(&self, unix_ms: f64) -> f64 {
        match (self.live, self.started) {
            (true, Some(started)) => self.last().max(unix_ms - started),
            _ => self.last(),
        }
    }

    /// This trace with an older page of the same thread's work before it (`GetTrace {since, until}`): one trace that
    /// counts from the older page's start. A span both pages have (an agent, or a run across the pages' boundary) is
    /// kept once, where the older page has it, as the newer page has it, over both pages' time; the totals count it
    /// once. A page with no start can't be placed, and changes nothing.
    pub fn with_older(self, older: Trace) -> Trace {
        let (Some(new_start), Some(old_start)) = (self.started, older.started) else { return self };
        let shift = new_start - old_start;
        let index: HashMap<&str, usize> = self.spans.iter().enumerate().map(|(i, s)| (s.id.as_str(), i)).collect();
        let mut taken = vec![false; self.spans.len()];
        let mut twice = Totals::default();
        let mut spans = Vec::with_capacity(older.spans.len() + self.spans.len());
        for o in &older.spans {
            let Some(&j) = index.get(o.id.as_str()) else {
                spans.push(o.clone());
                continue;
            };
            taken[j] = true;
            let mut n = self.spans[j].clone();
            n.start = (n.start + shift).min(o.start);
            n.end = n.end.map(|e| e + shift);
            if n.kind != Kind::Agent {
                // the same work, sent twice: count it once
                add(&mut twice, o, -1.);
            }
            spans.push(n);
        }
        for (j, mut n) in self.spans.into_iter().enumerate() {
            if !taken[j] {
                n.start += shift;
                n.end = n.end.map(|e| e + shift);
                spans.push(n);
            }
        }
        let sum = |a: Option<f64>, b: Option<f64>, c: Option<f64>| match (a, b) {
            (None, None) => None,
            _ => Some(a.unwrap_or(0.) + b.unwrap_or(0.) + c.unwrap_or(0.)),
        };
        let (n, o) = (&self.totals, &older.totals);
        let totals = Totals {
            ms: n.ms.map(|ms| ms + shift).or(o.ms),
            cost: sum(n.cost, o.cost, twice.cost),
            tokens: sum(n.tokens, o.tokens, twice.tokens),
            tokens_cached: sum(n.tokens_cached, o.tokens_cached, twice.tokens_cached),
            llm_calls: sum(n.llm_calls, o.llm_calls, twice.llm_calls),
            tool_calls: sum(n.tool_calls, o.tool_calls, twice.tool_calls),
            errors: sum(n.errors, o.errors, twice.errors),
        };
        Trace { started: Some(old_start), totals, spans, ..self }
    }

    /// the thread's number: `thr_21420` → 21420
    pub fn thread_number(&self) -> Option<u64> {
        self.thread.as_deref().and_then(|t| t.trim_start_matches("thr_").parse().ok())
    }
}

/// Adds what a span counts in a trace's totals to `t`, `by` times (-1: takes it off).
fn add(t: &mut Totals, s: &Span, by: f64) {
    let put = |slot: &mut Option<f64>, v: f64| *slot = Some(slot.unwrap_or(0.) + v * by);
    match s.kind {
        Kind::Llm => {
            put(&mut t.llm_calls, 1.);
            put(&mut t.tokens, s.tokens_in.unwrap_or(0.) + s.tokens_out.unwrap_or(0.));
            put(&mut t.tokens_cached, s.tokens_cached.unwrap_or(0.));
        }
        Kind::Tool => put(&mut t.tool_calls, 1.),
        _ => {}
    }
    if s.kind != Kind::Agent {
        if let Some(c) = s.cost {
            put(&mut t.cost, c);
        }
    }
    if s.state == State::Error && s.is_call() {
        put(&mut t.errors, 1.);
    }
}

// MARK: the tree

/// A row's place in the tree: a span, or a group of repeated calls under one parent (an index into `Tree::groups`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Item {
    Span(usize),
    Group(usize),
}

/// Calls of one tool in a row, with the model calls that asked for them: "Bash ×12".
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    /// "g:" and its first span's id, so it keeps its place (and stays open) as it grows
    pub id: String,
    pub name: String,
    /// how many calls of the tool
    pub count: usize,
    /// its spans, by start
    pub members: Vec<usize>,
    pub start: f64,
    /// its last end; none while one of them runs
    pub end: Option<f64>,
    pub errors: usize,
}

impl Group {
    pub fn title(&self) -> String {
        format!("{} ×{}", self.name, self.count)
    }
}

/// The spans as a tree, worked out once for each trace the board sends.
pub struct Tree {
    pub trace: Trace,
    pub index: HashMap<String, usize>,
    /// the top spans, by start
    pub roots: Vec<usize>,
    /// each span's children, by start
    pub children: Vec<Vec<usize>>,
    /// each span's children as rows: repeats grouped
    pub items: Vec<Vec<Item>>,
    pub parent_of: Vec<Option<usize>>,
    /// each span's top ancestor (an agent's index for its calls)
    pub top: Vec<usize>,
    /// how many spans are under each
    pub below: Vec<usize>,
    /// how many of the spans under each ended in an error
    pub errors_below: Vec<usize>,
    pub groups: Vec<Group>,
    pub group_ix: HashMap<String, usize>,
    /// each agent's slowest finished call
    pub slowest: HashSet<usize>,
}

/// One row that shows: a span or a group, how deep, and whether it's open.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: String,
    pub item: Item,
    pub depth: usize,
    /// it has rows under it
    pub foldable: bool,
    pub open: bool,
    /// the row it's under
    pub parent: Option<String>,
}

/// Whether a span matches a filter: its name, detail, agent or service has the words (`q` lowercased).
pub fn matches(s: &Span, q: &str) -> bool {
    s.name.to_lowercase().contains(q)
        || s.detail.to_lowercase().contains(q)
        || format!("@{}", s.agent.as_deref().unwrap_or("")).to_lowercase().contains(q)
        || s.service.as_deref().is_some_and(|x| x.to_lowercase().contains(q))
}

impl Tree {
    pub fn new(trace: Trace) -> Tree {
        let spans = &trace.spans;
        let n = spans.len();
        let mut index: HashMap<String, usize> = HashMap::with_capacity(n);
        for (i, s) in spans.iter().enumerate() {
            index.entry(s.id.clone()).or_insert(i);
        }
        let mut children = vec![Vec::new(); n];
        let mut roots = vec![];
        let mut parent_of = vec![None; n];
        for (i, s) in spans.iter().enumerate() {
            // a parent the trace hasn't sent (or one after it, or itself) puts it at the top
            match s.parent.as_ref().and_then(|p| index.get(p)).copied() {
                Some(p) if p < i => {
                    children[p].push(i);
                    parent_of[i] = Some(p);
                }
                _ => roots.push(i),
            }
        }
        // by start, not by list order; ties keep the list's order
        let by_start = |list: &mut Vec<usize>| {
            if list.windows(2).all(|w| spans[w[0]].start <= spans[w[1]].start) {
                return;
            }
            list.sort_by(|a, b| spans[*a].start.total_cmp(&spans[*b].start).then(a.cmp(b)));
        };
        by_start(&mut roots);
        for c in children.iter_mut() {
            by_start(c);
        }
        let mut top = vec![0; n];
        for i in 0..n {
            top[i] = parent_of[i].map_or(i, |p| top[p]); // a parent comes first
        }
        let mut below = vec![0; n];
        let mut errors_below = vec![0; n];
        for i in (0..n).rev() {
            if let Some(p) = parent_of[i] {
                below[p] += below[i] + 1;
                errors_below[p] += errors_below[i] + usize::from(spans[i].state == State::Error);
            }
        }
        let mut groups = vec![];
        let items: Vec<Vec<Item>> = children.iter().map(|kids| grouped(kids, spans, &children, &mut groups)).collect();
        let group_ix = groups.iter().enumerate().map(|(i, g): (usize, &Group)| (g.id.clone(), i)).collect();
        let mut slowest: HashMap<usize, (usize, f64)> = HashMap::new();
        for (i, s) in spans.iter().enumerate() {
            if !s.is_call() || s.state == State::Running {
                continue;
            }
            let Some(end) = s.end else { continue };
            let took = end - s.start;
            if took > slowest.get(&top[i]).map_or(-1., |x| x.1) {
                slowest.insert(top[i], (i, took));
            }
        }
        let slowest = slowest.values().map(|x| x.0).collect();
        Tree { trace, index, roots, children, items, parent_of, top, below, errors_below, groups, group_ix, slowest }
    }

    pub fn spans(&self) -> &[Span] {
        &self.trace.spans
    }

    pub fn span(&self, id: &str) -> Option<&Span> {
        self.index.get(id).map(|i| &self.trace.spans[*i])
    }

    /// What's under a row when it's open.
    pub fn items_of(&self, item: Item) -> Vec<Item> {
        match item {
            Item::Span(i) => self.items[i].clone(),
            Item::Group(g) => self.groups[g].members.iter().map(|m| Item::Span(*m)).collect(),
        }
    }

    pub fn row_id(&self, item: Item) -> String {
        match item {
            Item::Span(i) => self.trace.spans[i].id.clone(),
            Item::Group(g) => self.groups[g].id.clone(),
        }
    }

    pub fn item(&self, row_id: &str) -> Option<Item> {
        if let Some(g) = self.group_ix.get(row_id) {
            return Some(Item::Group(*g));
        }
        self.index.get(row_id).map(|i| Item::Span(*i))
    }

    pub fn title(&self, item: Item) -> String {
        match item {
            Item::Span(i) => self.trace.spans[i].name.clone(),
            Item::Group(g) => self.groups[g].title(),
        }
    }

    /// The rows that show, top to bottom: only what's open is laid out. With a filter, the rows that match and the
    /// rows they're under (opened for them); a match shows what's under it as it's folded.
    pub fn rows(&self, open: &HashSet<String>, filter: &str) -> Vec<Row> {
        let spans = &self.trace.spans;
        let q = filter.trim().to_lowercase();
        let mut keep: Option<HashSet<String>> = None;
        let mut hits: HashSet<String> = HashSet::new();
        if !q.is_empty() {
            let mut k: HashSet<String> = HashSet::new();
            for (i, s) in spans.iter().enumerate() {
                if !matches(s, &q) {
                    continue;
                }
                hits.insert(s.id.clone());
                let mut at = Some(i);
                while let Some(x) = at {
                    if !k.insert(spans[x].id.clone()) {
                        break;
                    }
                    at = self.parent_of[x];
                }
            }
            for g in &self.groups {
                if g.members.iter().any(|m| k.contains(&spans[*m].id)) {
                    k.insert(g.id.clone());
                    if g.title().to_lowercase().contains(&q) {
                        hits.insert(g.id.clone());
                    }
                }
            }
            keep = Some(k);
        }
        let mut out = vec![];
        self.walk(&self.roots.iter().map(|r| Item::Span(*r)).collect::<Vec<_>>(), 0, None, false, open, &keep, &hits, &mut out);
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn walk(
        &self,
        list: &[Item],
        depth: usize,
        under: Option<&str>,
        in_match: bool,
        open: &HashSet<String>,
        keep: &Option<HashSet<String>>,
        hits: &HashSet<String>,
        out: &mut Vec<Row>,
    ) {
        for item in list {
            let id = self.row_id(*item);
            if let Some(keep) = keep
                && !in_match
                && !keep.contains(&id)
            {
                continue;
            }
            let kids = self.items_of(*item);
            let matched = in_match || hits.contains(&id);
            // with a filter, a row that doesn't match itself is opened for the matches under it
            let is_open = !kids.is_empty() && if keep.is_some() && !matched { true } else { open.contains(&id) };
            out.push(Row {
                id: id.clone(),
                item: *item,
                depth,
                foldable: !kids.is_empty(),
                open: is_open,
                parent: under.map(str::to_string),
            });
            if is_open {
                self.walk(&kids, depth + 1, Some(&id), matched, open, keep, hits, out);
            }
        }
    }

    /// The row a hidden span or group shows in: itself, the group it's in, or the nearest row above it.
    pub fn shown(&self, id: &str, rows: &[Row]) -> Option<String> {
        let ids: HashSet<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        if ids.contains(id) {
            return Some(id.to_string());
        }
        let spans = &self.trace.spans;
        let mut at = self.index.get(id).copied();
        if at.is_none()
            && let Some(g) = self.group_ix.get(id)
        {
            at = self.groups[*g].members.first().copied();
        }
        while let Some(i) = at {
            if let Some(g) = self.groups.iter().find(|g| g.members.contains(&i))
                && ids.contains(g.id.as_str())
            {
                return Some(g.id.clone());
            }
            if ids.contains(spans[i].id.as_str()) {
                return Some(spans[i].id.clone());
            }
            at = self.parent_of[i];
        }
        rows.first().map(|r| r.id.clone())
    }

    /// The span or group a row is: start, and end (none while it runs).
    pub fn extent(&self, item: Item) -> (f64, Option<f64>) {
        match item {
            Item::Span(i) => {
                let s = &self.trace.spans[i];
                (s.start, if s.state == State::Running { None } else { s.end })
            }
            Item::Group(g) => (self.groups[g].start, self.groups[g].end),
        }
    }

    /// The calls under a row, by start: what a folded row's strip marks.
    pub fn calls_under(&self, item: Item) -> Vec<usize> {
        match item {
            Item::Span(i) => {
                let mut out = vec![];
                let mut stack: Vec<usize> = self.children[i].iter().rev().copied().collect();
                while let Some(c) = stack.pop() {
                    if self.trace.spans[c].is_call() {
                        out.push(c);
                    }
                    stack.extend(self.children[c].iter().rev());
                }
                out
            }
            Item::Group(g) => self.groups[g].members.clone(),
        }
    }

    /// The agent or run to fit the axis to: the innermost open one the selected row is in (or is), none at the top.
    pub fn scope(&self, selected: Option<&str>, rows: &[Row]) -> Option<usize> {
        let row = rows.iter().find(|r| Some(r.id.as_str()) == selected)?;
        let by_id: HashMap<&str, &Row> = rows.iter().map(|r| (r.id.as_str(), r)).collect();
        let mut id = Some(row.id.as_str());
        let mut open_here = row.open;
        while let Some(at) = id {
            let r = by_id.get(at)?;
            if open_here
                && let Item::Span(i) = r.item
                && matches!(self.trace.spans[i].kind, Kind::Agent | Kind::Run)
            {
                return Some(i);
            }
            id = r.parent.as_deref();
            open_here = true; // a row's parent shows it, so it's open
        }
        None
    }

    /// The axis for a scope (an agent or run, or the whole trace for none), or a pinned row (`z`): from its start to
    /// its end, or while it's live to now and a quarter more, which grows in steps so rows that don't run stay put.
    pub fn axis(&self, scope: Option<Item>, now: f64) -> Axis {
        let spans = &self.trace.spans;
        let live = self.trace.live;
        let (from, mut end, calls): (f64, f64, Vec<usize>) = match scope {
            Some(item) => {
                let (s, e) = self.extent(item);
                let calls = match item {
                    Item::Span(i) if spans[i].is_call() => vec![i],
                    _ => self.calls_under(item),
                };
                (s, e.unwrap_or(now), calls)
            }
            None => {
                let from = spans.iter().map(|s| s.start).fold(f64::INFINITY, f64::min);
                let from = if from.is_finite() { from } else { 0. };
                let end = spans.iter().fold(from, |m, s| m.max(s.end.unwrap_or(if live { now } else { s.start })));
                let calls = (0..spans.len()).filter(|i| spans[*i].is_call() && self.children[*i].is_empty()).collect();
                (from, end, calls)
            }
        };
        let running = live && scope.is_none_or(|s| self.extent(s).1.is_none());
        end = end.max(from + 1000.);
        // room after the last bar for its time and cost
        let mut to = end + (end - from) * 0.06;
        if running {
            // headroom past now, in steps of a quarter, so the bars that don't run don't creep
            let length = (now - from).max(10_000.);
            to = end.max(from + 1.25f64.powf(((length * 1.1 / 10_000.).ln() / 1.25f64.ln()).ceil()) * 10_000.);
        }
        let intervals: Vec<(f64, f64)> = calls
            .iter()
            .map(|i| {
                let s = &spans[*i];
                (s.start, if s.state == State::Running { now } else { s.end.unwrap_or(now).max(s.start) })
            })
            .collect();
        Axis::fitted(&intervals, from, to, if running { now } else { end })
    }
}

/// A parent's children as rows: each model call and the tool calls after it are a step, and steps in a row whose tool
/// calls are all of one tool become one group once they've made `GROUP_FROM` calls of it.
fn grouped(kids: &[usize], spans: &[Span], children: &[Vec<usize>], groups: &mut Vec<Group>) -> Vec<Item> {
    struct Step {
        names: Vec<String>,
        members: Vec<usize>,
        tools: usize,
    }
    let mut out = vec![];
    let mut steps: Vec<Step> = vec![];
    let flush = |steps: &mut Vec<Step>, out: &mut Vec<Item>, groups: &mut Vec<Group>| {
        let mut k = 0;
        while k < steps.len() {
            let key = if steps[k].names.len() == 1 { Some(steps[k].names[0].clone()) } else { None };
            let mut j = k;
            if let Some(key) = &key {
                while j + 1 < steps.len() && steps[j + 1].names.len() == 1 && &steps[j + 1].names[0] == key {
                    j += 1;
                }
            }
            let members: Vec<usize> = steps[k..=j].iter().flat_map(|s| s.members.iter().copied()).collect();
            let tools: usize = steps[k..=j].iter().map(|s| s.tools).sum();
            match key {
                Some(key) if tools >= GROUP_FROM => {
                    let running = members.iter().any(|m| spans[*m].state == State::Running || spans[*m].end.is_none());
                    let end = if running { None } else { members.iter().filter_map(|m| spans[*m].end).reduce(f64::max) };
                    groups.push(Group {
                        id: format!("g:{}", spans[members[0]].id),
                        name: key,
                        count: tools,
                        start: members.iter().map(|m| spans[*m].start).fold(f64::INFINITY, f64::min),
                        end,
                        errors: members.iter().filter(|m| spans[**m].state == State::Error).count(),
                        members,
                    });
                    out.push(Item::Group(groups.len() - 1));
                }
                _ => out.extend(members.iter().map(|m| Item::Span(*m))),
            }
            k = j + 1;
        }
        steps.clear();
    };
    for &c in kids {
        let s = &spans[c];
        if !s.is_call() || !children[c].is_empty() {
            // a run, a task with its own calls: on its own
            flush(&mut steps, &mut out, groups);
            out.push(Item::Span(c));
            continue;
        }
        if s.kind == Kind::Llm || steps.is_empty() {
            steps.push(Step { names: vec![], members: vec![], tools: 0 });
        }
        let step = steps.last_mut().unwrap();
        step.members.push(c);
        if s.kind == Kind::Tool {
            if !step.names.contains(&s.name) {
                step.names.push(s.name.clone());
            }
            step.tools += 1;
        }
    }
    flush(&mut steps, &mut out, groups);
    out
}

// MARK: the time axis

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Break {
    pub from: f64,
    pub to: f64,
}

impl Break {
    pub fn length(&self) -> f64 {
        self.to - self.from
    }
}

/// The time axis: from and to (ms), and idle gaps folded to a sliver each. `x` maps a time to 0…1 across it.
#[derive(Clone, Debug, PartialEq)]
pub struct Axis {
    pub from: f64,
    pub to: f64,
    pub breaks: Vec<Break>,
    /// how much of the axis each break takes, in the ms it stands for
    pub break_width: f64,
    /// the axis's length in its own units (`units`), worked out once
    units: f64,
    /// before each break, the ms the breaks before it take out (each its length less its sliver): `x` adds up no
    /// breaks, as a trace of many days has hundreds and every bar, mark and tick asks for an `x`
    cut: Vec<f64>,
}

impl Axis {
    pub fn new(from: f64, to: f64, breaks: Vec<Break>) -> Axis {
        let to = to.max(from + 1.);
        let kept = (to - from - breaks.iter().map(Break::length).sum::<f64>()).max(1.);
        let break_width = if breaks.is_empty() { 0. } else { (kept * 0.025).max(1.) };
        let units = to - from - breaks.iter().map(Break::length).sum::<f64>() + break_width * breaks.len() as f64;
        let mut cut = Vec::with_capacity(breaks.len() + 1);
        let mut sum = 0.;
        cut.push(0.);
        for b in &breaks {
            sum += b.length() - break_width;
            cut.push(sum);
        }
        Axis { from, to, breaks, break_width, units, cut }
    }

    /// the axis's length in its own units: the time kept, and a sliver for each break
    pub fn units(&self) -> f64 {
        self.units
    }

    /// A time's place across the axis, 0 at `from` and 1 at `to` (beyond them outside): a time in a break is in its
    /// sliver.
    pub fn x(&self, t: f64) -> f64 {
        // the breaks it's past (by start, they don't overlap), then whether it's in the next
        let k = self.breaks.partition_point(|b| t >= b.to);
        let mut u = t - self.from - self.cut[k];
        if let Some(b) = self.breaks.get(k)
            && t > b.from
        {
            u -= t - b.from;
            u += self.break_width * (t - b.from) / b.length();
        }
        u / self.units
    }

    /// Where a break's sliver starts and ends, 0…1.
    pub fn place(&self, b: &Break) -> (f64, f64) {
        (self.x(b.from), self.x(b.to))
    }

    /// Ticks at round times about every `every` points across `width`, and where each break ends and the axis starts:
    /// none in a break, none crowding another, and each with `room` for its label before the next break or the end.
    pub fn ticks(&self, width: f64, every: f64, room: f64) -> Vec<(f64, f64)> {
        if width <= 0. {
            return vec![];
        }
        let want = (width / every).max(2.);
        const STEPS: [f64; 18] =
            [100., 200., 500., 1e3, 2e3, 5e3, 1e4, 15e3, 3e4, 6e4, 12e4, 3e5, 6e5, 9e5, 18e5, 36e5, 72e5, 144e5];
        let per_unit = self.units() / want;
        let step = STEPS.iter().copied().find(|s| *s >= per_unit).unwrap_or(STEPS[STEPS.len() - 1]);
        let mut times: Vec<f64> = vec![self.from];
        times.extend(self.breaks.iter().map(|b| b.to));
        // round times in each stretch the axis keeps, never through a break: a break folds hours (days, once older
        // pages are in), and stepping through them at the kept stretches' step was most of a frame
        let mut kept_from = self.from;
        for (b_from, b_to) in self.breaks.iter().map(|b| (b.from, b.to)).chain(std::iter::once((self.to, self.to))) {
            let mut t = (kept_from / step).ceil() * step;
            while t <= b_from.min(self.to) {
                times.push(t);
                t += step;
            }
            kept_from = kept_from.max(b_to);
        }
        times.sort_by(f64::total_cmp);
        times.dedup();
        let mut out = vec![];
        let mut last_x = f64::NEG_INFINITY;
        // where each break starts across the width: in order, as the breaks are, so a tick finds its neighbours by halving
        let bxs: Vec<f64> = self.breaks.iter().map(|b| self.x(b.from) * width).collect();
        for t in times {
            let px = self.x(t) * width;
            let k = self.breaks.partition_point(|b| b.to <= t);
            let in_break = self.breaks.get(k).is_some_and(|b| t > b.from && t < b.to);
            let j = bxs.partition_point(|&bx| bx <= px - 4.);
            let crowded = bxs.get(j).is_some_and(|&bx| bx < px + room);
            let blocked = in_break || crowded;
            if !blocked && px - last_x >= every * 0.6 && px <= width - room {
                out.push((t, px));
                last_x = px;
            }
        }
        out
    }

    /// The axis for these calls: fitted to [from, to], with the stretches where none of them runs folded once they're
    /// longer than `IDLE`, up to `now` (what's after it hasn't happened yet).
    pub fn fitted(calls: &[(f64, f64)], from: f64, to: f64, now: f64) -> Axis {
        let up_to = to.min(now);
        let mut breaks = vec![];
        let mut at = from;
        let mut sorted = calls.to_vec();
        sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (s, e) in sorted {
            let a = s.max(from);
            let b = e.max(s).min(up_to);
            if a > up_to {
                break;
            }
            if a - at > IDLE {
                breaks.push(Break { from: at, to: a });
            }
            at = at.max(b);
        }
        if up_to - at > IDLE {
            breaks.push(Break { from: at, to: up_to });
        }
        Axis::new(from, to, breaks)
    }
}

// MARK: words

/// 964ms, 6.1s, 23s, 8m 49s, 1h 15m
pub fn duration(ms: f64) -> String {
    let ms = ms.max(0.);
    if ms < 1000. {
        return format!("{}ms", ms.round() as i64);
    }
    let s = ms / 1000.;
    if s < 10. {
        return format!("{s:.1}s");
    }
    if s < 60. {
        return format!("{}s", s as i64);
    }
    let m = (s / 60.) as i64;
    if m < 60 {
        return format!("{m}m {:02}s", s as i64 % 60);
    }
    format!("{}h {:02}m", m / 60, m % 60)
}

/// an axis tick: 0s, 45s, 15m, 7m 45s, 1h 15m
pub fn tick(ms: f64) -> String {
    if ms <= 0. {
        return "0s".into();
    }
    if ms < 1000. {
        return format!("{}ms", ms as i64);
    }
    let s = (ms / 1000.).round() as i64;
    let (h, m, r) = (s / 3600, s % 3600 / 60, s % 60);
    if h > 0 {
        return if m > 0 { format!("{h}h {m}m") } else { format!("{h}h") };
    }
    if m > 0 {
        return if r > 0 { format!("{m}m {r}s") } else { format!("{m}m") };
    }
    format!("{r}s")
}

/// $7.11, $0.004, —
pub fn money(v: Option<f64>) -> String {
    let Some(v) = v else { return "—".into() };
    if v == 0. {
        return "$0.00".into();
    }
    if v < 0.01 {
        return format!("${v:.3}");
    }
    if v < 1000. {
        return format!("${v:.2}");
    }
    format!("${}", grouped_thousands(v.round() as i64))
}

/// 12,345
pub fn grouped_thousands(n: i64) -> String {
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

/// 514, 2.5k, 25k, 2.46M, 216M
pub fn count(n: Option<f64>) -> String {
    let Some(n) = n else { return "—".into() };
    if n < 1000. {
        return format!("{}", n as i64);
    }
    if n < 1e6 {
        return if n < 1e4 { format!("{:.1}k", n / 1e3) } else { format!("{:.0}k", n / 1e3) };
    }
    if n < 1e7 {
        format!("{:.2}M", n / 1e6)
    } else if n < 1e8 {
        format!("{:.1}M", n / 1e6)
    } else if n < 1e9 {
        format!("{:.0}M", n / 1e6)
    } else {
        format!("{:.2}B", n / 1e9)
    }
}

/// A model's id as people say it: claude-opus-5-5 → Opus 5.5, claude-fable-5-1 → Fable 5.1; anything else as it is.
pub fn model(id: Option<&str>) -> Option<String> {
    let id = id.filter(|s| !s.is_empty())?;
    let parts: Vec<&str> = id.split('-').filter(|p| !(p.len() == 8 && p.parse::<u64>().is_ok())).collect();
    if parts.first() != Some(&"claude") || parts.len() < 2 {
        return Some(id.to_string());
    }
    let words: Vec<String> = parts[1..]
        .iter()
        .filter(|p| p.parse::<u64>().is_err())
        .map(|w| {
            let mut c = w.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        })
        .collect();
    let version: Vec<&str> = parts[1..].iter().filter(|p| p.parse::<u64>().is_ok()).copied().collect();
    let mut out = words;
    if !version.is_empty() {
        out.push(version.join("."));
    }
    Some(out.join(" "))
}

/// what a row says after its name, dimmed: a model call's tools and model, a tool's detail or service, an agent's model
pub fn dim(s: &Span) -> String {
    match s.kind {
        Kind::Agent => model(s.model.as_deref()).or(s.service.clone()).unwrap_or_else(|| s.detail.clone()),
        Kind::Run => s.detail.clone(),
        Kind::Llm => [s.detail.clone(), model(s.model.as_deref()).unwrap_or_default()]
            .into_iter()
            .filter(|x| !x.is_empty())
            .collect::<Vec<_>>()
            .join(" · "),
        Kind::Tool | Kind::Task => {
            if s.detail.is_empty() {
                s.service.clone().unwrap_or_default()
            } else {
                s.detail.clone()
            }
        }
    }
}

/// what it is, for its card and the screen reader: "Tool call · shell", "Model call · Opus 5.5", "Run · @pm-cli"
pub fn kind_words(s: &Span) -> String {
    let parts: Vec<Option<String>> = match s.kind {
        Kind::Agent => vec![Some("Agent".into()), model(s.model.as_deref())],
        Kind::Run => vec![Some("Run".into()), s.agent.as_ref().map(|a| format!("@{a}"))],
        Kind::Llm => vec![Some("Model call".into()), model(s.model.as_deref())],
        Kind::Tool => vec![Some("Tool call".into()), s.service.clone()],
        Kind::Task => vec![Some("Sub-agent".into()), s.agent.as_ref().map(|a| format!("@{a}"))],
    };
    parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// A glyph for a span, by its kind and tool (where the SwiftUI app has an SF Symbol).
pub fn glyph(s: &Span) -> &'static str {
    match s.kind {
        Kind::Agent | Kind::Llm => "✳",
        Kind::Run => "▸",
        Kind::Task => "⑂",
        Kind::Tool => tool_glyph(&s.name, s.service.as_deref()),
    }
}

pub fn tool_glyph(name: &str, service: Option<&str>) -> &'static str {
    match name {
        "Bash" | "BashOutput" | "KillShell" => return "❯",
        "Read" | "NotebookRead" => return "≡",
        "Edit" | "MultiEdit" | "NotebookEdit" | "Write" => return "✎",
        "Grep" | "Glob" | "WebSearch" | "ToolSearch" => return "⌕",
        "WebFetch" => return "◍",
        "Monitor" => return "∿",
        "TaskStop" | "KillBash" => return "■",
        "Task" | "Agent" => return "⑂",
        _ => {}
    }
    match service.map(|s| s.to_lowercase()).as_deref() {
        Some("pointman") => "◆",
        Some("shell") => "❯",
        Some("web") => "◍",
        Some("files") => "≡",
        Some("github") | Some("git") => "⑂",
        _ => "⚙",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(id: &str, parent: Option<&str>, kind: Kind, name: &str, start: f64, end: Option<f64>) -> Span {
        Span {
            id: id.into(),
            parent: parent.map(Into::into),
            kind,
            name: name.into(),
            detail: String::new(),
            agent: None,
            model: None,
            service: None,
            start,
            end,
            cost: None,
            tokens_in: None,
            tokens_out: None,
            tokens_cached: None,
            state: if end.is_some() { State::Ok } else { State::Running },
            input: None,
            output: None,
            withheld: false,
        }
    }

    fn trace(spans: Vec<Span>, live: bool) -> Trace {
        Trace { title: "T".into(), live, started: Some(0.), totals: Totals::default(), spans, compact: false, thread: None }
    }

    /// an agent with a run: a model call, three Bash steps, a Read, then a model call that ends it
    fn sample() -> Trace {
        let mut s = vec![
            span("a:x", None, Kind::Agent, "@x", 0., Some(20_000.)),
            span("r:1", Some("a:x"), Kind::Run, "Run 1", 0., Some(20_000.)),
        ];
        let mut t = 0.;
        for i in 0..3 {
            s.push(span(&format!("l:{i}"), Some("r:1"), Kind::Llm, "Model call", t, Some(t + 1000.)));
            s.push(span(&format!("t:{i}"), Some("r:1"), Kind::Tool, "Bash", t + 1000., Some(t + 2000.)));
            t += 2000.;
        }
        s.push(span("l:3", Some("r:1"), Kind::Llm, "Model call", t, Some(t + 1000.)));
        s.push(span("t:3", Some("r:1"), Kind::Tool, "Read", t + 1000., Some(t + 9000.)));
        s.push(span("l:4", Some("r:1"), Kind::Llm, "Model call", t + 9000., Some(t + 10_000.)));
        s[5].state = State::Error; // t:1
        trace(s, false)
    }

    #[test]
    fn repeated_calls_group_and_the_tree_counts() {
        let tree = Tree::new(sample());
        assert_eq!(tree.roots, vec![0]);
        let run = &tree.items[1];
        // Bash ×3 (with its model calls), then the Read step's model call and Read, then the last model call
        assert_eq!(run.len(), 4);
        let Item::Group(g) = run[0] else { panic!("a group first") };
        assert_eq!(tree.groups[g].title(), "Bash ×3");
        assert_eq!(tree.groups[g].members.len(), 6);
        assert_eq!(tree.groups[g].errors, 1);
        assert_eq!(tree.below[0], 10);
        assert_eq!(tree.errors_below[0], 1);
        assert!(tree.slowest.contains(&tree.index["t:3"]), "the Read is the agent's slowest call");
    }

    #[test]
    fn rows_fold_open_and_filter() {
        let tree = Tree::new(sample());
        let none = HashSet::new();
        let rows = tree.rows(&none, "");
        assert_eq!(rows.len(), 1, "folded to agents");
        assert!(rows[0].foldable && !rows[0].open);
        let open: HashSet<String> = ["a:x", "r:1"].iter().map(|s| s.to_string()).collect();
        let rows = tree.rows(&open, "");
        assert_eq!(rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["a:x", "r:1", "g:l:0", "l:3", "t:3", "l:4"]);
        assert_eq!(rows[2].depth, 2);
        assert_eq!(rows[2].parent.as_deref(), Some("r:1"));
        // a filter opens what's above its matches
        let rows = tree.rows(&none, "read");
        assert_eq!(rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["a:x", "r:1", "t:3"]);
        let rows = tree.rows(&none, "bash");
        assert!(rows.iter().any(|r| r.id == "g:l:0"), "a group whose calls match");
        assert!(tree.rows(&none, "nothing like it").is_empty());
        // a hidden span shows in its group, else the row above
        let rows = tree.rows(&open, "");
        assert_eq!(tree.shown("t:1", &rows).as_deref(), Some("g:l:0"));
        assert_eq!(tree.shown("t:3", &tree.rows(&none, "")).as_deref(), Some("a:x"));
    }

    #[test]
    fn children_order_by_start_not_list_order() {
        let t = trace(
            vec![
                span("a", None, Kind::Agent, "@a", 0., Some(10.)),
                span("late", Some("a"), Kind::Tool, "Read", 5., Some(6.)),
                span("early", Some("a"), Kind::Tool, "Edit", 1., Some(2.)),
                span("orphan", Some("missing"), Kind::Tool, "Grep", 0., Some(1.)),
            ],
            false,
        );
        let tree = Tree::new(t);
        assert_eq!(tree.children[0], vec![2, 1]);
        assert_eq!(tree.roots.len(), 2, "a parent it hasn't sent puts it at the top");
    }

    #[test]
    fn the_axis_folds_idle_gaps() {
        let a = Axis::fitted(&[(0., 1000.), (100_000., 101_000.)], 0., 101_000., 101_000.);
        assert_eq!(a.breaks, vec![Break { from: 1000., to: 100_000. }]);
        assert!(a.x(1000.) < 0.5 && a.x(100_000.) > 0.5, "the break is a sliver");
        assert!((a.x(0.)).abs() < 1e-9 && (a.x(101_000.) - 1.).abs() < 1e-9);
        let (bx0, bx1) = a.place(&a.breaks[0]);
        assert!(bx1 - bx0 < 0.1);
        // no gap: no break; ticks keep apart
        let a = Axis::fitted(&[(0., 50_000.)], 0., 50_000., 50_000.);
        assert!(a.breaks.is_empty());
        let ticks = a.ticks(600., 90., 44.);
        assert!(ticks.len() >= 3);
        assert!(ticks.windows(2).all(|w| w[1].1 - w[0].1 >= 54.));
    }

    /// Ticks as they were worked out before: every round time from the axis's start to its end, breaks and all.
    fn ticks_through_breaks(a: &Axis, width: f64, every: f64, room: f64) -> Vec<(f64, f64)> {
        let want = (width / every).max(2.);
        const STEPS: [f64; 18] =
            [100., 200., 500., 1e3, 2e3, 5e3, 1e4, 15e3, 3e4, 6e4, 12e4, 3e5, 6e5, 9e5, 18e5, 36e5, 72e5, 144e5];
        let per_unit = a.units() / want;
        let step = STEPS.iter().copied().find(|s| *s >= per_unit).unwrap_or(STEPS[STEPS.len() - 1]);
        let mut times: Vec<f64> = vec![a.from];
        times.extend(a.breaks.iter().map(|b| b.to));
        let mut t = (a.from / step).ceil() * step;
        while t <= a.to {
            times.push(t);
            t += step;
        }
        times.sort_by(f64::total_cmp);
        times.dedup();
        let (mut out, mut last_x) = (vec![], f64::NEG_INFINITY);
        for t in times {
            let px = a.x(t) * width;
            let blocked = a.breaks.iter().any(|b| {
                let bx = a.x(b.from) * width;
                (t > b.from && t < b.to) || (bx > px - 4. && bx < px + room)
            });
            if !blocked && px - last_x >= every * 0.6 && px <= width - room {
                out.push((t, px));
                last_x = px;
            }
        }
        out
    }

    #[test]
    fn ticks_skip_the_breaks_hours_and_come_out_as_before() {
        // a day: a 20 s call every 10 minutes, so each gap between them is a break
        let calls: Vec<(f64, f64)> = (0..144).map(|i| (i as f64 * 600_000., i as f64 * 600_000. + 20_000.)).collect();
        let a = Axis::fitted(&calls, 0., 86_400_000., 86_400_000.);
        assert_eq!(a.breaks.len(), 144);
        // x as it was: walking the breaks and adding up their lengths
        let walked = |t: f64| {
            let units = a.to - a.from - a.breaks.iter().map(Break::length).sum::<f64>() + a.break_width * a.breaks.len() as f64;
            let mut u = t - a.from;
            for b in &a.breaks {
                if t >= b.to {
                    u -= b.length() - a.break_width;
                } else if t > b.from {
                    u -= t - b.from;
                    u += a.break_width * (t - b.from) / b.length();
                    break;
                } else {
                    break;
                }
            }
            u / units
        };
        for i in -10..=8_650 {
            let t = i as f64 * 10_000. + 3.;
            assert!((a.x(t) - walked(t)).abs() < 1e-9, "x({t})");
        }
        for b in &a.breaks {
            for t in [b.from, b.to, (b.from + b.to) / 2.] {
                assert!((a.x(t) - walked(t)).abs() < 1e-9, "x({t}) at a break");
            }
        }
        for (width, every, room) in [(600., 90., 44.), (1200., 90., 44.), (300., 60., 20.)] {
            assert_eq!(a.ticks(width, every, room), ticks_through_breaks(&a, width, every, room));
        }
        // and with none, and one
        for a in [Axis::fitted(&[(0., 50_000.)], 0., 50_000., 50_000.), Axis::fitted(&[(0., 1000.), (100_000., 101_000.)], 0., 101_000., 101_000.)] {
            assert_eq!(a.ticks(600., 90., 44.), ticks_through_breaks(&a, 600., 90., 44.));
        }
    }

    #[test]
    fn an_older_page_goes_under_the_newer_counted_from_its_start() {
        let mut older = trace(
            vec![
                span("a:x", None, Kind::Agent, "@x", 0., Some(5_000.)),
                span("r:1", Some("a:x"), Kind::Run, "Run 1", 0., Some(5_000.)),
                span("l:1", Some("r:1"), Kind::Llm, "Model call", 0., Some(2_000.)),
                span("r:2", Some("a:x"), Kind::Run, "Run 2", 4_000., Some(9_000.)),
                span("t:2", Some("r:2"), Kind::Tool, "Bash", 4_000., Some(4_500.)),
            ],
            false,
        );
        older.started = Some(1_000_000.);
        older.totals = Totals { ms: Some(9_000.), llm_calls: Some(1.), tool_calls: Some(1.), ..Totals::default() };
        // the newer page starts 8 s later; run 2 crosses the pages' boundary, so both have it and its Bash
        let mut newer = trace(
            vec![
                span("a:x", None, Kind::Agent, "@x", 0., Some(20_000.)),
                span("r:2", Some("a:x"), Kind::Run, "Run 2", -4_000., Some(1_000.)),
                span("t:2", Some("r:2"), Kind::Tool, "Bash", -4_000., Some(-3_500.)),
                span("r:3", Some("a:x"), Kind::Run, "Run 3", 10_000., Some(20_000.)),
                span("l:3", Some("r:3"), Kind::Llm, "Model call", 10_000., Some(12_000.)),
            ],
            false,
        );
        newer.started = Some(1_008_000.);
        newer.totals = Totals { ms: Some(20_000.), llm_calls: Some(1.), tool_calls: Some(1.), ..Totals::default() };
        let t = newer.with_older(older);
        assert_eq!(t.started, Some(1_000_000.));
        let ids: Vec<&str> = t.spans.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["a:x", "r:1", "l:1", "r:2", "t:2", "r:3", "l:3"], "once each, the older page's first");
        let at = |id: &str| t.spans.iter().find(|s| s.id == id).map(|s| (s.start, s.end)).unwrap();
        assert_eq!(at("a:x"), (0., Some(28_000.)), "the agent over both pages");
        assert_eq!(at("r:2"), (4_000., Some(9_000.)));
        assert_eq!(at("l:3"), (18_000., Some(20_000.)), "the newer page's times, from the older page's start");
        assert_eq!(t.totals.ms, Some(28_000.));
        assert_eq!((t.totals.llm_calls, t.totals.tool_calls), (Some(2.), Some(1.)), "the Bash both pages sent counts once");
        let tree = Tree::new(t);
        assert_eq!(tree.roots.len(), 1);
        assert_eq!(tree.children[0].len(), 3, "the agent's three runs, by start");
    }

    #[test]
    fn a_live_trace_runs_to_now() {
        let mut s = sample().spans;
        s.push(span("t:run", Some("r:1"), Kind::Tool, "Bash", 25_000., None));
        let mut t = trace(s, true);
        t.started = Some(1_000_000.);
        assert_eq!(t.now(1_000_000. + 60_000.), 60_000.);
        let tree = Tree::new(t);
        let axis = tree.axis(None, 60_000.);
        assert!(axis.to > 60_000., "headroom past now");
        // scoped to the run: from its start
        let open: HashSet<String> = ["a:x", "r:1"].iter().map(|s| s.to_string()).collect();
        let rows = tree.rows(&open, "");
        assert_eq!(tree.scope(Some("l:3"), &rows), Some(1));
        assert_eq!(tree.scope(Some("a:x"), &rows), Some(0));
        assert_eq!(tree.scope(Some("a:x"), &tree.rows(&HashSet::new(), "")), None);
    }

    #[test]
    fn words() {
        assert_eq!(duration(964.), "964ms");
        assert_eq!(duration(6_100.), "6.1s");
        assert_eq!(duration(23_000.), "23s");
        assert_eq!(duration(529_000.), "8m 49s");
        assert_eq!(duration(4_500_000.), "1h 15m");
        assert_eq!(tick(465_000.), "7m 45s");
        assert_eq!(tick(4_500_000.), "1h 15m");
        assert_eq!(money(Some(7.111)), "$7.11");
        assert_eq!(money(Some(0.004)), "$0.004");
        assert_eq!(money(Some(2202.2)), "$2,202");
        assert_eq!(money(None), "—");
        assert_eq!(count(Some(514.)), "514");
        assert_eq!(count(Some(2_500.)), "2.5k");
        assert_eq!(count(Some(2_460_000.)), "2.46M");
        assert_eq!(count(Some(216_000_000.)), "216M");
        assert_eq!(model(Some("claude-opus-5-5")).as_deref(), Some("Opus 5.5"));
        assert_eq!(model(Some("claude-haiku-4-5-20251001")).as_deref(), Some("Haiku 4.5"));
        assert_eq!(model(Some("gpt-5")).as_deref(), Some("gpt-5"));
    }

    #[test]
    fn the_fixture_trace_reads() {
        let b = next_board::fixture();
        let v = b.borrow().trace("thr_28818").unwrap();
        let t = Trace::from_pb(&v);
        assert!(t.live);
        assert_eq!(t.spans.len(), 554);
        let tree = Tree::new(t);
        // the helpers an agent spawned are under it: velocity at the top, its eight helpers inside
        let rows = tree.rows(&HashSet::new(), "");
        assert_eq!(rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["a:velocity"]);
        let open: HashSet<String> = ["a:velocity".to_string()].into();
        let rows = tree.rows(&open, "");
        let helpers = rows.iter().filter(|r| r.depth == 1 && matches!(r.item, Item::Span(i) if tree.spans()[i].kind == Kind::Agent)).count();
        assert_eq!(helpers, 8);
        // every span shows somewhere once everything's open
        let all: HashSet<String> = tree.spans().iter().map(|s| s.id.clone()).chain(tree.groups.iter().map(|g| g.id.clone())).collect();
        let rows = tree.rows(&all, "");
        let shown: usize = rows.iter().filter(|r| matches!(r.item, Item::Span(_))).count();
        assert_eq!(shown, tree.spans().len());
    }
}
