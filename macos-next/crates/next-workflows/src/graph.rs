//! A workflow as a graph (docs/dev/workflow-graph.md), as the SwiftUI app reads it (ios/MessageBoard/Workflows/
//! WorkflowGraph.swift): nodes with typed ports joined by run-order wires and data wires, the ports each node shows,
//! a run's trace (each wire's values, each node's outcome), and the layout: left to right in run order, or where the
//! workflow's layout record puts a node. Core parses the file; nothing here parses TOML. Nothing here draws.
//!
//! Units are the layout record's points; the canvas turns them into rems (16 points a rem), so the zoom follows.

use std::collections::{HashMap, HashSet};

use next_board::pb;
use serde_json::{Map, Value};

use crate::words::json;

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub id: String,
    pub kind: String,
    /// its literals: the data inputs the file fills in
    pub with: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Wire {
    /// `ask.choice`: a node and its output
    pub from: String,
    /// `real.a`: a node and its input
    pub to: String,
    pub data: bool,
    /// made from a `{{ }}` in a literal, not a wire in the file
    pub derived: bool,
}

pub fn node_of(end: &str) -> &str {
    end.split('.').next().unwrap_or("")
}

pub fn port_of(end: &str) -> &str {
    end.split_once('.').map(|(_, p)| p).unwrap_or("")
}

impl Wire {
    pub fn from_node(&self) -> &str {
        node_of(&self.from)
    }
    pub fn from_port(&self) -> &str {
        port_of(&self.from)
    }
    pub fn to_node(&self) -> &str {
        node_of(&self.to)
    }
    pub fn to_port(&self) -> &str {
        port_of(&self.to)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub wires: Vec<Wire>,
}

impl Graph {
    pub fn of(g: &pb::WorkflowGraph) -> Graph {
        let nodes = g
            .nodes
            .iter()
            .map(|n| Node {
                id: n.id.clone(),
                kind: n.kind.clone(),
                with: n.with.as_option().map(|s| json(s)).and_then(|v| v.as_object().cloned()).unwrap_or_default(),
            })
            .collect();
        let wires = g.wires.iter().map(|w| Wire { from: w.from.clone(), to: w.to.clone(), data: w.data, derived: w.derived }).collect();
        Graph { nodes, wires }
    }

    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Port {
    pub name: String,
    pub out: bool,
    /// a run-order port; else data
    pub order: bool,
    /// text, number, list…; empty for run order
    pub ty: String,
    pub required: bool,
    /// a who-port: a handle written in the file, never a wire
    pub literal_only: bool,
    pub help: String,
    /// one its kind hasn't, that a wire names (a typo core's problems point at)
    pub unknown: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Kind {
    pub ports: Vec<Port>,
    pub pure: bool,
    pub help: String,
}

/// The schema's node kinds, by kind.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Kinds(pub HashMap<String, Kind>);

pub fn is_trigger(kind: &str) -> bool {
    kind.starts_with("trigger.")
}

impl Kinds {
    pub fn of(s: &pb::WorkflowSchema) -> Kinds {
        Kinds(
            s.nodes
                .iter()
                .map(|k| {
                    let ports = k
                        .ports
                        .iter()
                        .map(|p| Port {
                            name: p.name.clone(),
                            out: p.out,
                            order: p.order,
                            ty: p.r#type.clone(),
                            required: p.required,
                            literal_only: p.literal_only,
                            help: p.help.clone(),
                            unknown: false,
                        })
                        .collect();
                    (k.kind.clone(), Kind { ports, pure: k.pure, help: k.help.clone() })
                })
                .collect(),
        )
    }

    pub fn is_pure(&self, kind: &str) -> bool {
        self.0.get(kind).is_some_and(|k| k.pure)
    }

    pub fn help(&self, kind: &str) -> &str {
        self.0.get(kind).map(|k| k.help.as_str()).unwrap_or("")
    }

    /// A kind whose answer's fields are outputs too, by their names (call, run): a wire from one isn't a typo.
    fn answers(&self, kind: &str) -> bool {
        self.0.get(kind).is_some_and(|k| k.ports.iter().any(|p| p.out && p.help.contains("each top-level field is an output too")))
    }

    /// Every port of `node`: its kind's (a template's inputs are the `{name}`s in its text, a const's output has the
    /// type its `with` says), then any a wire names that the kind hasn't, so a wrong one still draws where core points.
    pub fn ports(&self, node: &Node, graph: &Graph) -> Vec<Port> {
        let mut ports = self.0.get(&node.kind).map(|k| k.ports.clone()).unwrap_or_default();
        if node.kind == "template" {
            let text = node.with.get("text").and_then(|v| v.as_str()).unwrap_or("");
            let mut seen = HashSet::new();
            let names: Vec<String> = text
                .split('{')
                .skip(1)
                .filter_map(|s| s.split_once('}').map(|(n, _)| n))
                .filter(|n| !n.is_empty() && n.chars().all(|c| c.is_alphanumeric() || c == '_'))
                .filter(|n| seen.insert(n.to_string()))
                .map(str::to_string)
                .collect();
            ports.retain(|p| p.out);
            ports.extend(names.into_iter().map(|name| Port { name, ty: "text".into(), required: true, ..Port::default() }));
        }
        if node.kind == "const" {
            let ty = node.with.get("type").and_then(|v| v.as_str()).unwrap_or("text").to_string();
            for p in ports.iter_mut().filter(|p| p.out && p.name == "value") {
                p.ty = ty.clone();
            }
        }
        let answers = self.answers(&node.kind);
        for w in &graph.wires {
            if w.from_node() == node.id && !ports.iter().any(|p| p.out && p.name == w.from_port()) {
                let ty = if w.data { "any" } else { "" };
                ports.push(Port { name: w.from_port().into(), out: true, order: !w.data, ty: ty.into(), unknown: !(answers && w.data), ..Port::default() });
            }
            if w.to_node() == node.id && !w.derived && !ports.iter().any(|p| !p.out && p.name == w.to_port()) {
                let ty = if w.data { "any" } else { "" };
                ports.push(Port { name: w.to_port().into(), order: !w.data, ty: ty.into(), unknown: true, ..Port::default() });
            }
        }
        ports
    }

    /// The type a data wire carries: its output's.
    pub fn wire_type(&self, w: &Wire, graph: &Graph) -> String {
        graph
            .node(w.from_node())
            .and_then(|n| self.ports(n, graph).into_iter().find(|p| p.out && p.name == w.from_port()))
            .map(|p| p.ty)
            .unwrap_or_else(|| "any".into())
    }
}

// ---- a run on the graph

#[derive(Clone, Debug, PartialEq)]
pub struct Carried {
    pub from: String,
    pub to: String,
    /// the nth time it carried one in the run, from 1
    pub iteration: i32,
    /// what a data wire carried (null too); none on a run-order wire, which a token went along
    pub value: Option<Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    pub node: String,
    pub iteration: i32,
    /// ran, skipped, failed, waiting; a newer core's own word
    pub outcome: String,
}

/// A run's trace: each value a wire carried and each node's outcome, each time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Trace {
    pub wires: Vec<Carried>,
    pub nodes: Vec<Outcome>,
}

impl Trace {
    pub fn of(run: &pb::WorkflowRun) -> Trace {
        let wires = run
            .wires
            .iter()
            .map(|v| {
                let w = v.wire.as_option();
                Carried {
                    from: w.map(|w| w.from.clone()).unwrap_or_default(),
                    to: w.map(|w| w.to.clone()).unwrap_or_default(),
                    iteration: v.iteration.max(1),
                    value: v.value.as_option().map(json),
                }
            })
            .collect();
        let nodes = run
            .nodes
            .iter()
            .map(|o| Outcome { node: o.node.clone(), iteration: o.iteration.max(1), outcome: if o.outcome.is_empty() { "ran".into() } else { o.outcome.clone() } })
            .collect();
        Trace { wires, nodes }
    }

    pub fn is_empty(&self) -> bool {
        self.wires.is_empty() && self.nodes.is_empty()
    }

    /// The values `w` carried, in order.
    pub fn values(&self, w: &Wire) -> Vec<&Carried> {
        let mut v: Vec<&Carried> = self.wires.iter().filter(|c| c.from == w.from && c.to == w.to).collect();
        v.sort_by_key(|c| c.iteration);
        v
    }

    /// A token or a value went along it.
    pub fn carried(&self, w: &Wire) -> bool {
        self.wires.iter().any(|c| c.from == w.from && c.to == w.to)
    }

    /// What `w` carried the `pass`th time (its last when it carried fewer); None when it carried nothing.
    pub fn value(&self, w: &Wire, pass: Option<i32>) -> Option<&Carried> {
        let all = self.values(w);
        match pass {
            None => all.last().copied(),
            Some(p) => all.iter().rev().find(|c| c.iteration <= p).or(all.first()).copied(),
        }
    }

    /// The node's outcome the `pass`th time (its last when it ran fewer times); None when the run never reached it.
    pub fn outcome(&self, node: &str, pass: Option<i32>) -> Option<&str> {
        let mut all: Vec<&Outcome> = self.nodes.iter().filter(|o| o.node == node).collect();
        all.sort_by_key(|o| o.iteration);
        let o = match pass {
            None => all.last().copied(),
            Some(p) => all.iter().rev().find(|o| o.iteration <= p).or(all.first()).copied(),
        };
        o.map(|o| o.outcome.as_str())
    }

    /// How many times through its loops the run went: the most times a for-each sent a token out of `each` (its last
    /// visit, which leaves by `finished`, isn't one). With no for-each, the most times a data wire carried a value.
    pub fn passes(&self, graph: &Graph) -> i32 {
        let loops: Vec<String> = graph.nodes.iter().filter(|n| n.kind == "foreach").map(|n| format!("{}.each", n.id)).collect();
        if !loops.is_empty() {
            return loops.iter().map(|each| self.wires.iter().filter(|c| &c.from == each).map(|c| c.iteration).max().unwrap_or(0)).max().unwrap_or(0);
        }
        self.wires.iter().filter(|c| c.value.is_some()).map(|c| c.iteration).max().unwrap_or(0)
    }
}

// ---- where each node sits

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn max_x(&self) -> f32 {
        self.x + self.w
    }
    pub fn max_y(&self) -> f32 {
        self.y + self.h
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Placed {
    pub frame: Rect,
    /// the run-order input on the header's left, and the output on its right
    pub head_in: Option<String>,
    pub head_out: Option<String>,
    /// the rows under the header: inputs, outputs
    pub left: Vec<Port>,
    pub right: Vec<Port>,
    /// data inputs not shown: optional, empty and unwired
    pub hidden: usize,
}

pub const WIDTH: f32 = 216.;
pub const HEADER: f32 = 36.;
pub const ROW: f32 = 20.;
pub const FOOT: f32 = 8.;
/// room between columns for a wire's value on its middle
pub const COLUMN_GAP: f32 = 96.;
pub const ROW_GAP: f32 = 28.;
pub const MARGIN: f32 = 24.;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub placed: HashMap<String, Placed>,
    /// the nodes by column, left to right, each top to bottom: the keys' order
    pub columns: Vec<Vec<String>>,
    pub size: (f32, f32),
}

impl Layout {
    /// left to right, column by column
    pub fn order(&self) -> Vec<String> {
        self.columns.iter().flatten().cloned().collect()
    }

    /// The graph laid out: run order left to right, a node's column one past the longest run-order path to it (a
    /// loop's way back into a foreach's `next` doesn't count), a pure node one column before the first node that reads
    /// it, under that column's run order. A node in `saved` (the layout record, points) sits there instead.
    pub fn make(graph: &Graph, kinds: &Kinds, saved: &HashMap<String, (f32, f32)>) -> Layout {
        let mut out = Layout::default();
        let ids: Vec<&str> = graph.nodes.iter().map(|n| n.id.as_str()).collect();
        let known: HashSet<&str> = ids.iter().copied().collect();
        let kind_of: HashMap<&str, &str> = graph.nodes.iter().map(|n| (n.id.as_str(), n.kind.as_str())).collect();
        let pure: HashSet<&str> = graph.nodes.iter().filter(|n| kinds.is_pure(&n.kind)).map(|n| n.id.as_str()).collect();
        let ports: HashMap<&str, Vec<Port>> = graph.nodes.iter().map(|n| (n.id.as_str(), kinds.ports(n, graph))).collect();

        // each node's shape
        for n in &graph.nodes {
            let all = &ports[n.id.as_str()];
            let order_ins: Vec<&Port> = all.iter().filter(|p| !p.out && p.order).collect();
            let order_outs: Vec<&Port> = all.iter().filter(|p| p.out && p.order).collect();
            let wired_in: HashSet<&str> = graph.wires.iter().filter(|w| w.to_node() == n.id).map(|w| w.to_port()).collect();
            let wired_out: HashSet<&str> = graph.wires.iter().filter(|w| w.from_node() == n.id).map(|w| w.from_port()).collect();
            let mut data_ins = vec![];
            let mut hidden = 0;
            for p in all.iter().filter(|p| !p.out && !p.order) {
                if p.required || p.unknown || wired_in.contains(p.name.as_str()) || n.with.contains_key(&p.name) {
                    data_ins.push(p.clone());
                } else {
                    hidden += 1;
                }
            }
            // every action has a `failed` exit; with no wire on it a failure fails the run, so it shows only wired
            let mut left: Vec<Port> = order_ins.iter().skip(1).map(|p| (*p).clone()).collect();
            left.extend(data_ins);
            let mut right: Vec<Port> =
                order_outs.iter().skip(1).filter(|p| p.name != "failed" || wired_out.contains("failed")).map(|p| (*p).clone()).collect();
            right.extend(all.iter().filter(|p| p.out && !p.order).cloned());
            let rows = (left.len() + usize::from(hidden > 0)).max(right.len()) as f32;
            out.placed.insert(
                n.id.clone(),
                Placed {
                    frame: Rect { x: 0., y: 0., w: WIDTH, h: HEADER + rows * ROW + FOOT },
                    head_in: order_ins.first().map(|p| p.name.clone()),
                    head_out: order_outs.first().map(|p| p.name.clone()),
                    left,
                    right,
                    hidden,
                },
            );
        }

        // run order, without a loop's way back; each node's wires in its outputs' order (true before false)
        let rank = |w: &Wire| -> usize {
            ports.get(w.from_node()).and_then(|ps| ps.iter().filter(|p| p.out).position(|p| p.name == w.from_port())).unwrap_or(usize::MAX)
        };
        let mut order_wires: Vec<(usize, &Wire)> = graph.wires.iter().enumerate().filter(|(_, w)| !w.data).collect();
        order_wires.sort_by_key(|(i, w)| (rank(w), *i));
        let mut next: HashMap<&str, Vec<&str>> = HashMap::new();
        let mut has_in: HashSet<&str> = HashSet::new();
        for (_, w) in &order_wires {
            if !known.contains(w.from_node()) || !known.contains(w.to_node()) {
                continue;
            }
            has_in.insert(w.to_node());
            if kind_of.get(w.to_node()) == Some(&"foreach") && w.to_port() == "next" {
                continue;
            }
            next.entry(w.from_node()).or_default().push(w.to_node());
        }

        // columns: the longest path from the trigger, a cycle core refuses cut where it closes
        let mut column: HashMap<&str, i32> = HashMap::new();
        let mut seq: HashMap<&str, usize> = HashMap::new();
        fn visit<'a>(
            id: &'a str,
            depth: i32,
            path: &mut Vec<&'a str>,
            next: &HashMap<&'a str, Vec<&'a str>>,
            column: &mut HashMap<&'a str, i32>,
            seq: &mut HashMap<&'a str, usize>,
        ) {
            if path.contains(&id) {
                return;
            }
            let n = seq.len();
            seq.entry(id).or_insert(n);
            if column.get(id).is_some_and(|c| *c >= depth) {
                return;
            }
            column.insert(id, depth);
            path.push(id);
            for to in next.get(id).cloned().unwrap_or_default() {
                visit(to, depth + 1, path, next, column, seq);
            }
            path.pop();
        }
        for n in graph.nodes.iter().filter(|n| is_trigger(&n.kind)) {
            visit(&n.id, 0, &mut vec![], &next, &mut column, &mut seq);
        }
        // what nothing leads to: in a column of its own past the rest
        let end = column.values().max().copied().unwrap_or(-1) + 1;
        for id in &ids {
            if !column.contains_key(id) && !pure.contains(id) && !has_in.contains(id) {
                visit(id, end, &mut vec![], &next, &mut column, &mut seq);
            }
        }
        for id in &ids {
            if !column.contains_key(id) && !pure.contains(id) {
                visit(id, end, &mut vec![], &next, &mut column, &mut seq);
            }
        }
        // pure nodes: one column before their first reader
        let mut changed = true;
        let mut rounds = 0;
        while changed && rounds < ids.len() + 1 {
            changed = false;
            rounds += 1;
            for id in ids.iter().filter(|id| pure.contains(*id)) {
                let first = graph.wires.iter().filter(|w| w.data && w.from_node() == *id).filter_map(|w| column.get(w.to_node())).min().copied();
                let c = (first.unwrap_or(1) - 1).max(0);
                if column.get(id) != Some(&c) {
                    column.insert(id, c);
                    changed = true;
                }
            }
        }

        // rows: each column's run order top to bottom, level with what leads to it, then its pure nodes under them
        let count = (column.values().max().copied().unwrap_or(-1) + 1).max(0) as usize;
        out.columns = vec![vec![]; count];
        let mut preds: HashMap<&str, Vec<&str>> = HashMap::new();
        for (from, tos) in &next {
            for to in tos {
                preds.entry(to).or_default().push(from);
            }
        }
        for c in 0..count {
            let x = MARGIN + c as f32 * (WIDTH + COLUMN_GAP);
            let here: Vec<&str> = ids.iter().copied().filter(|id| column.get(id) == Some(&(c as i32))).collect();
            let wanted = |id: &str, out: &Layout| -> f32 {
                preds
                    .get(id)
                    .map(|ps| {
                        ps.iter()
                            .filter(|p| column.get(*p).is_some_and(|pc| (*pc as usize) < c))
                            .filter_map(|p| out.placed.get(*p).map(|pl| pl.frame.y))
                            .fold(f32::INFINITY, f32::min)
                    })
                    .filter(|y| y.is_finite())
                    .unwrap_or(MARGIN)
            };
            let mut flow: Vec<&str> = here.iter().copied().filter(|id| !pure.contains(id)).collect();
            let keyed: HashMap<&str, (f32, usize)> = flow.iter().map(|id| (*id, (wanted(id, &out), seq.get(id).copied().unwrap_or(0)))).collect();
            flow.sort_by(|a, b| keyed[a].partial_cmp(&keyed[b]).unwrap_or(std::cmp::Ordering::Equal));
            let helpers: Vec<&str> = here.iter().copied().filter(|id| pure.contains(id)).collect();
            let mut bottom = MARGIN - ROW_GAP;
            for id in &flow {
                let y = keyed[id].0.max(bottom + ROW_GAP);
                let p = out.placed.get_mut(*id).unwrap();
                p.frame.x = x;
                p.frame.y = y;
                bottom = y + p.frame.h;
            }
            for id in &helpers {
                let y = bottom + ROW_GAP;
                let p = out.placed.get_mut(*id).unwrap();
                p.frame.x = x;
                p.frame.y = y;
                bottom = y + p.frame.h;
            }
            out.columns[c] = flow.iter().chain(helpers.iter()).map(|s| s.to_string()).collect();
        }
        for (id, (x, y)) in saved {
            if let Some(p) = out.placed.get_mut(id) {
                p.frame.x = *x;
                p.frame.y = *y;
            }
        }
        let w = out.placed.values().map(|p| p.frame.max_x()).fold(0., f32::max) + MARGIN;
        let h = out.placed.values().map(|p| p.frame.max_y()).fold(0., f32::max) + MARGIN;
        out.size = (w, h);
        out
    }

    /// Where a wire's end meets its node: an output on the right edge, an input on the left, at its row's middle.
    pub fn anchor(&self, end: &str, out: bool) -> Option<(f32, f32)> {
        let (id, name) = (node_of(end), port_of(end));
        let p = self.placed.get(id)?;
        let f = p.frame;
        let x = if out { f.max_x() } else { f.x };
        let head = if out { &p.head_out } else { &p.head_in };
        if head.as_deref() == Some(name) {
            return Some((x, f.y + HEADER / 2.));
        }
        let rows = if out { &p.right } else { &p.left };
        match rows.iter().position(|r| r.name == name) {
            Some(i) => Some((x, f.y + HEADER + (i as f32 + 0.5) * ROW)),
            None => Some((x, f.y + HEADER / 2.)),
        }
    }

    /// A wire's way across the canvas: a curve from an output on a node's right to an input on another's left; a way
    /// back (a loop, or a node in the same column) goes round through the gap between them, or under.
    pub fn route(&self, w: &Wire) -> Option<Route> {
        let a = self.anchor(&w.from, true)?;
        let b = self.anchor(&w.to, false)?;
        let fa = self.placed.get(w.from_node())?.frame;
        let fb = self.placed.get(w.to_node())?.frame;
        let mut segs = vec![Seg::Move(a)];
        let mid;
        if b.0 > a.0 + 16. {
            let dx = ((b.0 - a.0) / 2.).max(28.);
            let (c1, c2) = ((a.0 + dx, a.1), (b.0 - dx, b.1));
            segs.push(Seg::Cubic(c1, c2, b));
            mid = ((a.0 + 3. * c1.0 + 3. * c2.0 + b.0) / 8., (a.1 + 3. * c1.1 + 3. * c2.1 + b.1) / 8.);
        } else {
            let lane = if fb.y > fa.max_y() {
                (fa.max_y() + fb.y) / 2.
            } else if fa.y > fb.max_y() {
                (fb.max_y() + fa.y) / 2.
            } else {
                fa.max_y().max(fb.max_y()) + 14.
            };
            let r = 14.;
            segs.push(Seg::Cubic((a.0 + 2. * r, a.1), (a.0 + 2. * r, lane), (a.0 + r, lane)));
            segs.push(Seg::Line((b.0 - r, lane)));
            segs.push(Seg::Cubic((b.0 - 2. * r, lane), (b.0 - 2. * r, b.1), b));
            mid = ((a.0 + b.0) / 2., lane);
        }
        Some(Route { segs, mid })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Seg {
    Move((f32, f32)),
    Line((f32, f32)),
    /// two control points, then where it ends
    Cubic((f32, f32), (f32, f32), (f32, f32)),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Route {
    pub segs: Vec<Seg>,
    /// where its value's label sits
    pub mid: (f32, f32),
}

// ---- the canvas's own state

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Move {
    Next,
    Previous,
    Down,
    Up,
    First,
    Last,
}

/// The node picked out, which wires show, whether its details are open, which time through a loop the values are
/// from, and whether the whole graph fits its canvas or it's at full size.
#[derive(Clone, Debug, PartialEq)]
pub struct GraphState {
    pub selected: Option<String>,
    pub show_order: bool,
    pub show_data: bool,
    pub details: bool,
    pub pass: Option<i32>,
    pub all_values: bool,
    /// at full size; else the whole graph fits
    pub zoomed: bool,
}

impl Default for GraphState {
    fn default() -> Self {
        GraphState { selected: None, show_order: true, show_data: true, details: false, pass: None, all_values: false, zoomed: false }
    }
}

impl GraphState {
    /// Picks out another node: next/previous along the columns left to right (each top to bottom), down/up in its
    /// column. It goes in from the whole graph to full size.
    pub fn go(&mut self, m: Move, layout: &Layout) {
        let order = layout.order();
        if order.is_empty() {
            return;
        }
        self.zoomed = true;
        let Some(i) = self.selected.as_ref().and_then(|s| order.iter().position(|o| o == s)) else {
            self.selected = Some(if matches!(m, Move::Last | Move::Previous) { order.last() } else { order.first() }.unwrap().clone());
            return;
        };
        let at = order[i].clone();
        self.selected = Some(match m {
            Move::Next => order[(i + 1).min(order.len() - 1)].clone(),
            Move::Previous => order[i.saturating_sub(1)].clone(),
            Move::First => order[0].clone(),
            Move::Last => order[order.len() - 1].clone(),
            Move::Down | Move::Up => {
                let Some(col) = layout.columns.iter().find(|c| c.contains(&at)) else { return };
                let j = col.iter().position(|x| *x == at).unwrap();
                col[if m == Move::Down { (j + 1).min(col.len() - 1) } else { j.saturating_sub(1) }].clone()
            }
        });
    }

    /// The next or previous time through a loop, within a run's `passes`.
    pub fn step(&mut self, by: i32, passes: i32) {
        if passes <= 1 {
            self.pass = None;
            return;
        }
        let now = self.pass.unwrap_or(passes);
        self.pass = Some((now + by).clamp(1, passes));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use next_board::{Board, FixtureBoard};

    fn load(name: &str) -> (Graph, Kinds, FixtureBoard) {
        let b = FixtureBoard::new();
        let g = Graph::of(b.workflow(name).unwrap().graph.as_option().unwrap());
        (g, Kinds::of(&b.workflow_schema()), b)
    }

    #[test]
    fn a_chain_runs_left_to_right_along_the_headers() {
        let (g, k, _) = load("canary");
        let l = Layout::make(&g, &k, &HashMap::new());
        let cols: Vec<Vec<&str>> = l.columns.iter().map(|c| c.iter().map(String::as_str).collect()).collect();
        assert_eq!(cols, vec![vec!["t"], vec!["say"], vec!["check"], vec!["ask"], vec!["if_step4"], vec!["step4"]]);
        let t = &l.placed["t"];
        assert_eq!(t.head_out.as_deref(), Some("fire"));
        assert_eq!(t.frame.x, MARGIN);
        assert_eq!(l.placed["say"].frame.x, MARGIN + WIDTH + COLUMN_GAP);
        // the trigger's run-order output on its header's right, level with `say`'s input on its header's left
        assert_eq!(l.anchor("t.fire", true), Some((MARGIN + WIDTH, MARGIN + HEADER / 2.)));
        assert_eq!(l.anchor("say.in", false).unwrap().1, l.anchor("t.fire", true).unwrap().1);
        // say's text is required, its post an output: rows under the header; its optional reply_to is counted, not shown
        let say = &l.placed["say"];
        assert!(say.left.iter().any(|p| p.name == "text") && say.right.iter().any(|p| p.name == "post"));
        assert_eq!(say.hidden, 1);
        assert!(!say.right.iter().any(|p| p.name == "failed"), "an unwired failed exit doesn't show");
    }

    #[test]
    fn branches_stack_and_pure_nodes_sit_before_their_reader() {
        let (g, k, b) = load("release-push-checks");
        let l = Layout::make(&g, &k, &HashMap::new());
        // head and branch are pure fields that checks reads: one column before it, under the trigger
        assert_eq!(l.columns[0], vec!["start", "head", "branch"]);
        assert_eq!(l.columns[1], vec!["checks"]);
        assert!(l.placed["head"].frame.y > l.placed["start"].frame.max_y());
        // a call's answer fields (scan.new, smoke.passed) are outputs, not typos
        let (g, k, _) = load("cve-scan-fix");
        let scan = g.node("scan").unwrap();
        let ports = k.ports(scan, &g);
        assert!(ports.iter().any(|p| p.name == "new" && p.out && !p.unknown));
        let l = Layout::make(&g, &k, &HashMap::new());
        // if_quiet → if_quiet_2 → if_morning → if_waiting_quiet → remind/quiet: the longest path decides the column
        let col = |id: &str| l.columns.iter().position(|c| c.iter().any(|x| x == id)).unwrap();
        assert_eq!((col("t"), col("scan"), col("if_quiet"), col("if_quiet_2"), col("if_morning")), (0, 1, 2, 3, 4));
        assert_eq!(col("quiet"), 6, "after if_waiting_quiet, the longer way to it");
        assert_eq!(col("fix"), 6);
        // the saved place wins
        let saved = HashMap::from([("broken".to_string(), (960., 200.))]);
        let (g, k, _) = (Graph::of(b.workflow("keys-smoke-daily").unwrap().graph.as_option().unwrap()), k, ());
        let l = Layout::make(&g, &k, &saved);
        assert_eq!((l.placed["broken"].frame.x, l.placed["broken"].frame.y), (960., 200.));
        assert!(l.size.0 >= 960. + WIDTH);
    }

    #[test]
    fn a_run_lights_its_path() {
        let (g, _, b) = load("cve-scan-fix");
        let runs = b.workflow_runs("cve-scan-fix");
        let failed = Trace::of(&runs[0]);
        assert_eq!(failed.outcome("scan", None), Some("failed"));
        assert_eq!(failed.outcome("say", None), Some("skipped"));
        let done = Trace::of(&runs[3]);
        let w = g.wires.iter().find(|w| w.from == "say.post").unwrap();
        assert!(done.carried(w));
        assert_eq!(done.value(w, None).unwrap().value, Some(serde_json::json!(39568)));
        let order = g.wires.iter().find(|w| w.from == "t.fire").unwrap();
        assert_eq!(done.value(order, None).unwrap().value, None, "a token, no value");
        assert!(!done.carried(g.wires.iter().find(|w| w.from == "if_waiting.true").unwrap()));
        assert_eq!(done.passes(&g), 1);
    }

    #[test]
    fn keys_move_between_nodes() {
        let (g, k, _) = load("cve-scan-fix");
        let l = Layout::make(&g, &k, &HashMap::new());
        let mut s = GraphState::default();
        s.go(Move::Next, &l);
        assert_eq!(s.selected.as_deref(), Some("t"));
        assert!(s.zoomed);
        s.go(Move::Next, &l);
        assert_eq!(s.selected.as_deref(), Some("scan"));
        s.go(Move::Last, &l);
        let last = l.order().last().unwrap().clone();
        assert_eq!(s.selected.as_deref(), Some(last.as_str()));
        let col = l.columns.iter().find(|c| c.len() > 1).unwrap().clone();
        s.selected = Some(col[0].clone());
        s.go(Move::Down, &l);
        assert_eq!(s.selected.as_ref(), Some(&col[1]));
        s.go(Move::Up, &l);
        s.go(Move::Up, &l);
        assert_eq!(s.selected.as_ref(), Some(&col[0]));
        s.step(1, 1);
        assert_eq!(s.pass, None);
        s.step(-1, 3);
        assert_eq!(s.pass, Some(2));
    }

    #[test]
    fn wires_curve_forward_and_go_round_back() {
        let (g, k, _) = load("canary");
        let l = Layout::make(&g, &k, &HashMap::new());
        let r = l.route(&g.wires[0]).unwrap();
        assert!(matches!(r.segs[1], Seg::Cubic(..)));
        assert_eq!(r.segs.len(), 2);
        // a wire into a node in the same column goes round under
        let mut l2 = l.clone();
        let say_x = l2.placed["say"].frame.x;
        l2.placed.get_mut("check").unwrap().frame.x = say_x;
        l2.placed.get_mut("check").unwrap().frame.y = 300.;
        let back = l2.route(g.wires.iter().find(|w| w.from == "say.done").unwrap()).unwrap();
        assert_eq!(back.segs.len(), 4);
    }
}
