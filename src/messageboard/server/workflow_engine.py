"""Workflows' graph runner (docs/dev/workflow-graph.md, section 6; FLOW-10): a run is tokens on a graph's run-order
wires, kept in core, one node a write transaction, so it runs with every machine asleep.

- **Tokens:** the trigger fires one; a node runs once per token at its order input, then sends one out of each exit
  it chose, along every wire from it, in the file's order. Tokens wait in a queue, first in first out, so the
  branches of a fork take turns and none holds up another.
- **Flow:** `if` sends one token, on true or false; `join` counts tokens per input and fires once each has had one,
  then resets; `foreach` takes its list at `in`, sends `each` per item and waits at `next`, then `finished`.
- **Data:** a node reads its inputs as it runs: a literal (its {{ refs }} filled in), a stored output of a node that
  ran, or a pure node worked out there and then. Every text reaching a post, wake, ask, panel or Needs you is
  neutralised as workflows.fill does it (no value mentions anyone; a post's escaped for Markdown), whether it came by a
  ref or a wire.
- **Waits:** an ask, a wait or a call parks its branch as a row of workflow_waits; the answer, the reply, the call's
  job ending (`jobs`) or the clock (the run's resume_at is its soonest) sends it on, out of answered, done or
  timed_out, or a call's failed. The other branches go on.
- **Calls** (CVE-14): a call queues its extension's command as a job, as the workflow's person, and waits for it as
  any wait does, no thread held: its answer's top-level fields are its outputs, its list `items`, out of done; its
  job's error, its machine off or no answer within its timeout_minutes go out of failed with `why`, else the run
  fails. A job still open when the call stops waiting, or its run ends, is cancelled.
- **Run steps** (FLOW-37) wait on their workflow.run job the same way: its result is the step's outputs, out of done or
  failed alike (`ran_of`), why it failed is its exit code and stderr's end (`_script_failed`), and a node that hasn't
  taken it in 3 minutes is one to upgrade (`_claimed`). A script that failed is never run again.
- **Failure:** an action that fails is tried 3 times a minute apart (one that can't be done, at once); then its
  `failed` exit, or the run fails. A limit (500 node runs, 200 items, 20 wakes a day) fails the run.
- **What it records:** each wire as it's taken (`wires`: a data wire's value as its reader read it, an order wire with
  none) and each node's outcome each time (`nodes`: ran, skipped, failed, waiting), on a real run as on a dry run, so
  the canvas draws both alike. When a run ends, a node that never ran is `skipped`, and a join still holding part of
  its inputs names those that never came.

The effects themselves are v1's (workflow_runs.perform): a graph's nodes post, wake, ask and wait as steps did.
"""

from __future__ import annotations

import copy
import json
import logging
import re

from . import db
from . import workflow_graph as graph
from . import workflows as wf
from .workflow_runs import RETRY_SECONDS, RUN_KIND, TRIES, Limit, StepError, _end, _failed, perform

log = logging.getLogger(__name__)

MAX_NODE_RUNS = 500
MAX_ITEMS = 200
VALUE_SHOWN = 4000              # a value on a wire, as JSON, at most: longer is kept cut short, as text
READERS = ("post", "wake", "ask", "panel", "needs_you")          # what reads text a person or agent sees
EFFECTS = (*READERS, "wait", "call", "run", "stop")                # each has a line in the log: what it did
JOBS = ("call", "run")                                             # waits on a job a machine does
MARKDOWN = {("post", "text"), ("ask", "text")}                     # escaped as a post's Markdown
POSTS = {("post", "reply_to"), ("post", "thread"), ("wake", "thread"), ("ask", "thread"), ("wait", "reply_in"),
         ("panel", "thread")}                                      # a post, by its id
NONE = object()


def start() -> dict:
    """A new run's machine: nothing fired yet."""
    return {"started": False, "queue": [], "joins": {}, "loops": {}, "runs": 0, "seen": {}, "crossed": {}}


def shown(value):
    """`value` as a wire's record keeps it: JSON as it is, or cut short as text past VALUE_SHOWN."""
    try:
        text = json.dumps(value, ensure_ascii=False)
    except (TypeError, ValueError):
        value = str(value)
        text = json.dumps(value, ensure_ascii=False)
    return value if len(text) <= VALUE_SHOWN else text[:VALUE_SHOWN - 13] + "… (cut short)"


def as_text(value, *, neutral: bool, markdown: bool = False) -> str:
    """A value written into text, as workflows.fill writes it: JSON for a record or list; neutralised (`@` followed by
    a word joiner, a post's Markdown escaped) where a person or agent reads it."""
    s = "" if value is None else (json.dumps(value) if isinstance(value, (dict, list)) else str(value))
    if not neutral:
        return s
    s = s.replace("@", "@⁠")
    return re.sub(r"([\\`*_\[\]<>|~])", r"\\\1", s) if markdown else s


class Unfit(Exception):
    """A field's value that doesn't fit its `as` when it's read: the run fails at that field node, whatever failed
    exits the reader has (a pure node has none of its own)."""

    def __init__(self, node: str, why: str):
        super().__init__(why)
        self.node = node


class Engine:
    """One run's interpreter over `flow`'s graph: `state` (the machine: queue, joins, loops, counts) and `out` (each
    node's latest outputs, as runs' `gave`) change as it goes; `wires`, `nodes` and `log` collect what this step
    added. `act(node, kind, inputs)` does an action's effect: workflow_runs.perform for a real run, samples for a dry
    one."""

    def __init__(self, flow: wf.Workflow, event: dict, state: dict, out: dict, act, *, dry: bool = False):
        self.flow, self.event, self.state, self.out, self.act, self.dry = flow, event, state, out, act, dry
        g = flow.graph
        self.nodes = {n["id"]: n for n in g["nodes"]}
        self.kinds = {nid: graph.ports_of(n) for nid, n in self.nodes.items()}
        self.order: dict[str, list[str]] = {}          # an exit -> the inputs its wires go to, in the file's order
        self.data: dict[str, str] = {}                 # a data input -> the output wired to it
        for frm, to in g["edges"]:
            fn, fp = frm.split(".", 1)
            # out(), not outs: a call's answer fields are outputs too, as the validator reads them (release-pointman's
            # flowrun_3: `prepare.server -> core_changed.a` was dropped, so every gate read false)
            port = self.kinds[fn].out(fp) if self.kinds.get(fn) else None
            if port is not None and port.order:
                self.order.setdefault(frm, []).append(to)
            elif port is not None:
                self.data[to] = frm
        self.trigger = next(n["id"] for n in g["nodes"] if n["kind"].startswith("trigger."))
        self.wires: list[dict] = []
        self.outcomes: list[dict] = []
        self.log: list[dict] = []
        self.evaluating: set[str] = set()

    # ------------------------------------------------------------------------------------------- what it records

    def took(self, frm: str, to: str, value=NONE) -> None:
        key = f"{frm} -> {to}"
        n = self.state["crossed"][key] = self.state["crossed"].get(key, 0) + 1
        entry = {"wire": {"from": frm, "to": to}, "iteration": n}
        if value is not NONE:
            entry["value"] = shown(value)
        self.wires.append(entry)

    def ran(self, nid: str, outcome: str = "ran") -> int:
        n = self.state["seen"][nid] = self.state["seen"].get(nid, 0) + 1
        self.outcomes.append({"node": nid, "iteration": n, "outcome": outcome})
        return n

    def said(self, nid: str, did: str | None = None, error: str | None = None) -> None:
        entry = {"id": nid, "kind": self.nodes[nid]["kind"], "at": db.now()}
        if did:
            entry["did"] = did[:500]
        if error:
            entry["error"] = error[:500]
        self.log.append(entry)

    def send(self, nid: str, exit: str) -> None:
        frm = f"{nid}.{exit}"
        for to in self.order.get(frm, []):
            self.took(frm, to)
            self.state["queue"].append(to.split(".", 1))

    # ------------------------------------------------------------------------------------------- reading inputs

    def value_of(self, frm: str):
        fn, fp = frm.split(".", 1)
        k = self.kinds.get(fn)
        if k is not None and k.pure:
            return self.evaluate(fn).get(fp)
        return (self.out.get(fn) or {}).get(fp)

    def evaluate(self, nid: str) -> dict:
        """A pure node, worked out now from what it reads."""
        if nid in self.evaluating:          # data that reads itself: nothing
            return {}
        self.evaluating.add(nid)
        try:
            n, ins = self.nodes[nid], self.read(nid)
            if n["kind"] == "field":
                value = wf.value_at(ins.get("record"), str(ins.get("path") or "")) \
                    if isinstance(ins.get("record"), (dict, list)) else None
                want = (n.get("with") or {}).get("as")
                if want in graph.TYPES and (typed := graph.fitted(value, want)) is graph.NOTHING:
                    self.ran(nid, "failed")
                    raise Unfit(nid, f"{nid}: {json.dumps(value, ensure_ascii=False)[:200]} isn't a {want}")
                got = {"value": typed if want in graph.TYPES else value}
            elif n["kind"] == "const":
                got = {"value": (n.get("with") or {}).get("value")}
            else:                           # template: each {name} filled from its input
                got = {"text": graph.PLACEHOLDER.sub(lambda m: as_text(ins.get(m.group(1)), neutral=False),
                                                     str((n.get("with") or {}).get("text") or ""))}
            self.ran(nid)
            return got
        finally:
            self.evaluating.discard(nid)

    def read(self, nid: str) -> dict:
        """A node's data inputs as it runs: each wire's value (recorded as read), each literal with its {{ refs }}
        filled in (each recorded on its derived wire). Text reaching a reader is neutralised."""
        n, k = self.nodes[nid], self.kinds[nid]
        neutral = n["kind"] in READERS
        w = n.get("with") or {}
        got: dict = {}
        for p in k.ins:
            if p.order:
                continue
            at = f"{nid}.{p.name}"
            markdown = (n["kind"], p.name) in MARKDOWN and not self.dry
            if at in self.data:
                frm = self.data[at]
                fn, fp = frm.split(".", 1)
                k_from = self.kinds.get(fn)
                gave = self.evaluate(fn) if k_from is not None and k_from.pure else (self.out.get(fn) or {})
                if fp not in gave and not self.dry:
                    # FLOW-31: a wire whose source gave nothing fails the run, never reads as an empty value (a
                    # dropped edge read every gate of release-pointman's flowrun_3 as false, and it released nothing)
                    raise Unfit(nid, f"{at}: {frm} gave no value: {fn} hasn't run on this way through, or "
                                     f"gave no {fp}")
                value = gave.get(fp)
                self.took(frm, at, value)
                shown_text = neutral and p.type == "text" and (n["kind"], p.name) not in POSTS
                got[p.name] = as_text(value, neutral=True, markdown=markdown) if shown_text else value
            elif p.name in w:
                value = w[p.name]
                if p.verbatim:              # a run step's script, as the file has it
                    pass
                elif isinstance(value, str) and "{{" in value:
                    value = self.fill(value, at, neutral=neutral, markdown=markdown)
                elif isinstance(value, (dict, list)) and any("{{" in t for t in graph.ref_texts(value)):
                    value = self.filled(value, at, neutral=neutral)
                got[p.name] = value
        return got

    def filled(self, v, at: str, *, neutral: bool):
        """A record or list literal with the {{ refs }} nested in it filled in (FLOW-30: a call's params), each recorded
        on its derived wire: a string that's one whole ref takes the value as it is, of its type (`{{ loop.index }}`
        stays a number); one with text around its refs is text."""
        if isinstance(v, dict):
            return {k: self.filled(x, at, neutral=neutral) for k, x in v.items()}
        if isinstance(v, list):
            return [self.filled(x, at, neutral=neutral) for x in v]
        if not (isinstance(v, str) and "{{" in v):
            return v
        if (ref := graph.whole_ref(v)) is not None:
            value = self.value_of(ref)
            self.took(ref, at, value)
            return as_text(value, neutral=True) if neutral and isinstance(value, str) else value
        return self.fill(v, at, neutral=neutral, markdown=False)

    def fill(self, text: str, at: str, *, neutral: bool, markdown: bool) -> str:
        def one(m: re.Match) -> str:
            if not graph.REF.fullmatch(m.group(1)):
                return m.group(0)
            value = self.value_of(m.group(1))
            self.took(m.group(1), at, value)
            return as_text(value, neutral=neutral, markdown=markdown)
        return graph.TEMPLATE.sub(one, text)

    # ------------------------------------------------------------------------------------------- running

    def fire(self) -> None:
        """The trigger fires: its outputs are the event's, and a token goes out of `fire`."""
        t = self.trigger
        k = self.kinds[t]
        self.out[t] = {p.name: (self.event if p.name == "event" else self.event.get(p.name))
                       for p in k.outs if not p.order}
        self.state["started"] = True
        self.ran(t)
        self.send(t, "fire")

    def step(self, failing: str | None = None, preset: dict | None = None) -> dict:
        """Run the token at the head of the queue: {"went"} when it ran on, {"wait": …} when it parked, {"stop": …}
        to end the run, {"fail": why} when the run fails, {"outside": fn} when its effect runs after the
        transaction (call again with `preset`, what fn gave). `failing`: it failed (after its tries); out of its
        failed exit, or the run fails."""
        nid, port = self.state["queue"].pop(0)
        n = self.nodes[nid]
        kind = n["kind"]
        if failing is not None:
            self.ran(nid, "failed")
            self.said(nid, error=failing)
            if self.order.get(f"{nid}.failed"):
                self.out[nid] = {"why": failing} if kind in JOBS else {}
                self.send(nid, "failed")
                return {"went": nid}
            return {"fail": f"{nid}: {failing}"}
        self.state["runs"] += 1
        if self.state["runs"] > MAX_NODE_RUNS:
            raise Limit(f"{MAX_NODE_RUNS} node runs is the most a run makes")
        if kind == "if":
            ins = self.read(nid)
            test = ins.get("test") or "is"
            b = ins.get("b", True if test == "exists" else None)
            way = "true" if wf.holds([{"field": "a", test: b}], {"a": ins.get("a")}) else "false"
            self.ran(nid)
            self.send(nid, way)
            return {"went": nid}
        if kind == "join":
            have = self.state["joins"].setdefault(nid, {})
            have[port] = have.get(port, 0) + 1
            needed = [p.name for p in self.kinds[nid].ins if p.order]
            if not all(have.get(p, 0) for p in needed):
                return {"went": nid}
            ins = self.read(nid)
            for p in needed:
                have[p] -= 1
            self.state["joins"][nid] = {p: c for p, c in have.items() if c}
            if not self.state["joins"][nid]:
                del self.state["joins"][nid]
            self.out[nid] = {"merged": "\n".join(as_text(ins.get(x), neutral=False) for x in ("x", "y")
                                                 if ins.get(x) is not None)}
            self.ran(nid)
            self.send(nid, "done")
            return {"went": nid}
        if kind == "foreach":
            if port == "in":
                items = self.read(nid).get("list")
                items = [] if items is None else items if isinstance(items, list) else [items]
                if len(items) > MAX_ITEMS:
                    raise Limit(f"{nid}: {len(items)} items; a foreach takes at most {MAX_ITEMS}")
                loop = self.state["loops"][nid] = {"items": items, "at": 0}
            else:
                loop = self.state["loops"].get(nid) or {"items": [], "at": -1}
                loop["at"] += 1
            self.ran(nid)
            if loop["at"] < len(loop["items"]):
                self.state["loops"][nid] = loop
                self.out[nid] = {"item": loop["items"][loop["at"]], "index": loop["at"] + 1}
                self.send(nid, "each")
            else:
                self.state["loops"].pop(nid, None)
                self.send(nid, "finished")
            return {"went": nid}
        # an action: its effect, then on out of its main exit, or park, or stop
        got = preset if preset is not None else self.act(nid, kind, self.inputs(nid, kind))
        if "outside" in got:
            return got
        if "stop" in got:
            self.ran(nid)
            self.said(nid, got.get("did"))
            return {"stop": got["stop"], "why": got.get("why")}
        if "wait" in got:
            n = self.ran(nid, "waiting")
            self.said(nid, got.get("did"))
            return {"wait": {**got["wait"], "node": nid, "iteration": n}}
        self.out[nid] = got.get("gave") or {}
        self.ran(nid)
        self.said(nid, got.get("did"))
        self.send(nid, got.get("exit") or next(p.name for p in self.kinds[nid].outs if p.order))
        return {"went": nid}

    def inputs(self, nid: str, kind: str) -> dict:
        """An action's inputs as workflow_runs.perform takes them: text filled in and neutralised, posts as ids."""
        a = self.read(nid)
        typed = {p.name: p.type for p in self.kinds[nid].ins}
        posts = {p: self.post(a.get(p), typed.get(p) == "post") for k, p in POSTS if k == kind}
        if kind == "post":
            title = a.get("thread") if isinstance(a.get("thread"), str) and posts["thread"] is None else None
            return {"channel": a.get("channel"), "thread": title, "reply_to": posts["reply_to"],
                    "at": posts["reply_to"] if a.get("reply_to") is not None else posts["thread"],
                    "text": a.get("text") or ""}
        if kind == "wake":
            return {"agent": a.get("agent"), "instructions": a.get("instructions") or "", "thread": posts["thread"]}
        if kind == "ask":
            return {"person": a.get("person"), "text": a.get("text") or "", "options": a.get("options") or [],
                    "thread": posts["thread"], "minutes": a.get("minutes")}
        if kind == "wait":
            return {"for": a.get("for"), "minutes": a.get("minutes"), "reply_in": posts["reply_in"],
                    "said": a.get("reply_in"), "from": a.get("from")}
        if kind == "needs_you":     # one card a run, as v1's; a graph with more has one each
            one = sum(1 for n in self.nodes.values() if n["kind"] == "needs_you") == 1
            return {"person": a.get("person"), "title": a.get("title") or "", "text": a.get("text") or "",
                    "card": "" if one else f"/{nid}"}
        if kind == "panel":
            return {"person": a.get("person"), "thread": posts["thread"], "said": a.get("thread"),
                    "project": a.get("project"), "page": a.get("page"), "extension": a.get("extension"),
                    "pane": a.get("pane"), "instructions": a.get("instructions")}
        if kind == "call":
            return {"kind": a.get("kind"), "machine": a.get("machine"), "params": a.get("params"),
                    "minutes": a.get("timeout_minutes") or graph.CALL_MINUTES}
        if kind == "run":
            return {"machine": a.get("machine"), "shell": a.get("shell") or "bash", "script": a.get("script") or "",
                    "secrets": list(a.get("secrets") or []), "input": a.get("input"),
                    "minutes": a.get("timeout_minutes") or graph.RUN_MINUTES}
        return {"as": a.get("as") or "done", "why": a.get("why") or ""}

    def post(self, value, typed: bool):
        """A value naming a post as the post's id, or None: a post output's (an int), or a post-typed input's literal
        (post_12 or 12); a text input (post.thread, a thread's title) is a post only when a post is wired to it. A dry
        run's samples are text."""
        if isinstance(value, bool):
            return None
        if isinstance(value, int):
            return value
        if typed and isinstance(value, str) and (m := re.fullmatch(r"(?:post_)?([1-9][0-9]{0,17})", value)):
            return int(m.group(1))
        return value if self.dry and isinstance(value, str) and value.startswith("<") else None

    def resume(self, nid: str, exit: str, gave: dict, *, did: str | None = None, error: str | None = None) -> None:
        """A parked node's answer, reply or time came: its outputs, and on out of `exit` (`error`: why it failed)."""
        self.out[nid] = gave
        if error is not None:
            self.said(nid, error=error)
        else:
            self.said(nid, did or {"answered": "answered", "done": "went on", "timed_out": "timed out"}.get(exit, exit))
        self.send(nid, exit)

    def left_waiting(self) -> list[str]:
        """The join inputs that never came, of joins holding part of theirs."""
        out = []
        for j, have in self.state["joins"].items():
            out += [f"{j}.{p.name}" for p in self.kinds[j].ins if p.order and not have.get(p.name)]
        return out

    def never_ran(self) -> list[dict]:
        """`skipped` for each node that never ran (pure ones get no outcome unless read); each such action's line in
        the log says so, as v1's skipped steps did."""
        out = [{"node": nid, "iteration": 1, "outcome": "skipped"} for nid, k in self.kinds.items()
               if k is not None and not k.pure and not self.state["seen"].get(nid)]
        for o in out:
            if self.nodes[o["node"]]["kind"] in EFFECTS:
                self.said(o["node"], "skipped: not reached")
        return out


# ------------------------------------------------------------------------------------------- dry runs


def dry_act(nid: str, kind: str, a: dict) -> dict:
    """What an action would do, doing none of it: a line, the schema's samples for what it gives, and its main exit."""
    sample = f"<{nid}'s post>"
    if kind == "post":
        where = a.get("channel") or a.get("at") or a.get("reply_to") or "(no channel)"
        return {"gave": {"post": sample}, "did": f"post in {where}" + (f" › {a['thread']}" if a.get("thread") else "")
                + f": {a['text']}"}
    if kind == "wake":
        return {"gave": {"post": sample, "run": f"<{nid}'s run>"}, "did": f"wake @{a['agent']}: {a['instructions']}"}
    if kind == "ask":
        options = list(a.get("options") or [])
        return {"gave": {"choice": 1, "answer": options[0] if options else "", "by": a.get("person"), "post": sample},
                "exit": "answered",
                "did": f"ask @{a['person']}: {a['text']} ({' / '.join(map(str, options))}), then wait for the answer"}
    if kind == "wait":
        did = f"wait for a reply in {a.get('reply_in') or a.get('said')}" if a.get("for") == "reply" else \
            f"wait {a.get('minutes')} min"
        return {"gave": {"post": f"<{nid}'s reply>"}, "exit": "done", "did": did}
    if kind == "needs_you":
        return {"gave": {}, "did": f"put in @{a['person']}'s Needs you: {a['title']}"}
    if kind == "call":
        return {"gave": {"items": [f"<{nid}'s first item>", f"<{nid}'s second item>"]},
                "did": f"run {a['kind']} on {a.get('machine') or 'a machine running it'}, then wait for its answer "
                       f"(up to {a['minutes']} min)"}
    if kind == "run":
        names = ", ".join(a["secrets"]) or "no secrets"
        return {"gave": {"answer": {}, "text": f"<{nid}'s output>", "code": 0},
                "did": f"run its {a['shell']} script ({len(a['script'].encode())} bytes) on {a['machine']} as the "
                       f"workflow's robot, with {names}, then wait for it (up to {a['minutes']} min)"}
    if kind == "panel":
        return {"gave": {}, "did": f"open a pane for @{a['person']}"
                + (f" with: {a['instructions']}" if a.get("instructions") else "")}
    return {"stop": a.get("as") or "done", "why": a.get("why") or None, "did": f"stop, {a.get('as') or 'done'}"}


def dry_run(flow: wf.Workflow, event: dict) -> dict:
    """A graph run with `event`, doing none of its effects: each action's line (`steps`), and the run's `wires` and
    `nodes` as a real run records them. An ask is answered with its first option; a wait goes on; the rest give the
    schema's samples."""
    e = Engine(flow, event, start(), {}, dry_act, dry=True)
    lines: list[dict] = []
    ended = "done"
    e.fire()
    while e.state["queue"]:
        nid = e.state["queue"][0][0]
        try:
            got = e.step()
        except StepError as err:
            e.state["queue"].insert(0, [nid, "in"])
            got = e.step(failing=str(err))
        except (Limit, Unfit) as err:
            ended = f"failed: {err}"
            break
        if e.nodes[nid]["kind"] in EFFECTS and e.log and e.log[-1]["id"] == nid \
                and e.log[-1].get("did"):
            lines.append({"id": nid, "kind": e.nodes[nid]["kind"], "would": e.log[-1]["did"]})
        if "stop" in got:
            ended = f"stopped, {got['stop']}"
            break
        if "fail" in got:
            ended = f"failed: {got['fail']}"
            break
    return {"steps": lines, "wires": e.wires, "nodes": e.outcomes + e.never_ran(), "ended": ended,
            "never_came": e.left_waiting()}


# ------------------------------------------------------------------------------------------- real runs, durably


def _load(conn, run):
    """A run's workflow row, the file at the revision it runs, and its event."""
    row = conn.execute("SELECT * FROM workflows WHERE id = ?", (run["workflow_id"],)).fetchone()
    text = conn.execute("SELECT text FROM workflow_revisions WHERE workflow_id = ? AND revision = ?",
                        (run["workflow_id"], run["revision"])).fetchone()
    flow = wf.parse(text[0] if text else row["text"]) if row is not None else None
    return row, flow, db.loads(run["event"], {}) or {}


def _mine(conn, pid, ws: int) -> int | None:
    """A post's id when it's a live post in workspace `ws`, else None."""
    if not isinstance(pid, int):
        return None
    got = conn.execute("""SELECT m.id FROM messages m JOIN channels c ON c.id = m.channel_id
                          WHERE m.id = ? AND c.workspace_id = ? AND m.deleted = 0""", (pid, ws)).fetchone()
    return got[0] if got else None


def _engine(conn, row, flow, run, event) -> Engine:
    def act(nid: str, kind: str, a: dict) -> dict:
        if kind == "needs_you":
            a = {**a, "id": f"workflows/{row['name']}/{run['id']}{a.pop('card')}"}
        for k in ("reply_to", "at", "thread", "reply_in"):     # posts only of this workspace, as v1's refs were
            if k in a and not (kind == "post" and k == "thread"):
                a[k] = _mine(conn, a[k], row["workspace_id"])
        return perform(conn, row, flow, run, nid, kind, a, event)
    return Engine(flow, event, copy.deepcopy(db.loads(run["machine"], None) or start()),
                  copy.deepcopy(db.loads(run["gave"], {}) or {}), act)


def _save(conn, run, e: Engine, *, state: str = "running") -> None:
    conn.execute("""UPDATE workflow_runs SET machine = ?, gave = ?, step = ?, tries = 0, resume_at = NULL, state = ?,
                        wires = (CAST(wires AS jsonb) || CAST(? AS jsonb))::text,
                        nodes = (CAST(nodes AS jsonb) || CAST(? AS jsonb))::text,
                        log = (CAST(log AS jsonb) || CAST(? AS jsonb))::text, updated_at = ?
                    WHERE id = ?""",
                 (db.dumps(e.state), db.dumps(e.out), e.state["runs"], state, db.dumps(e.wires), db.dumps(e.outcomes),
                  db.dumps(e.log), db.now(), run["id"]))


def _park(conn, run, wait: dict) -> None:
    conn.execute("""INSERT INTO workflow_waits (run_id, node, iteration, ask, reply, job, from_member, after, until,
                                                claim_by, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)""",
                 (run["id"], wait["node"], wait["iteration"], wait.get("ask"), wait.get("reply"), wait.get("job"),
                  wait.get("from"), wait.get("after"), wait.get("until"), wait.get("claim_by"), db.now()))


def _next_due(conn, run_id: int) -> None:
    """Its waits changed: the run looks again at the soonest of them."""
    conn.execute("""UPDATE workflow_runs SET resume_at = (SELECT MIN(LEAST(until, claim_by)) FROM workflow_waits
                                                          WHERE run_id = ?) WHERE id = ?""", (run_id, run_id))


def _finish(conn, run, row, flow, e: Engine) -> None:
    """No tokens left: waiting while a branch is parked, else done, naming the join inputs that never came."""
    soonest = conn.execute("SELECT COUNT(*), MIN(LEAST(until, claim_by)) FROM workflow_waits WHERE run_id = ?",
                           (run["id"],)).fetchone()
    if soonest[0]:
        conn.execute("UPDATE workflow_runs SET state = 'waiting', resume_at = ?, updated_at = ? WHERE id = ?",
                     (soonest[1], db.now(), run["id"]))
        return
    if (missing := e.left_waiting()):
        e.log.append({"id": missing[0].split(".")[0], "kind": "join", "at": db.now(),
                      "did": f"never came: {', '.join(missing)}"})
    _close(conn, run, e, "done", None)


def _close(conn, run, e: Engine, state: str, why: str | None) -> None:
    """End the run, however it ended: each node that never ran is `skipped`."""
    e.outcomes += e.never_ran()
    _save(conn, run, e)
    _end(conn, run, state, why)


def _closed(conn, run, row, flow, event, state: str, why: str, node: str | None = None) -> None:
    """End the run from what's kept (an action's step thrown away: a limit, or a field's value that didn't fit, at
    `node`), with each node that never ran `skipped`."""
    e = _engine(conn, row, flow, run, event)
    if node is not None:
        e.ran(node, "failed")
    e.said(node or (e.state["queue"][0][0] if e.state["queue"] else e.trigger), error=why)
    _close(conn, run, e, state, why)


def _switched_off(conn, run, flow) -> bool:
    """Its workflow is off (FLOW-28; boardsmith, #general 17856 [23746]): a run that hasn't started doesn't, and one
    going finishes, as whoever it acts as, since stopping it could cut a call's job off halfway (a deploy). Its log
    says so, once. Whether it ended."""
    if run["state"] == "queued" and not (db.loads(run["machine"], {}) or {}).get("started"):
        _end(conn, run, "failed", "the workflow was switched off before it started")
        return True
    trigger, kind = next(((n["id"], n["kind"]) for n in flow.graph["nodes"] if n["kind"].startswith("trigger.")),
                         ("trigger", None))
    if not conn.execute("""SELECT 1 FROM workflow_runs WHERE id = ? AND CAST(log AS jsonb) @> '[{"off": 1}]'""",
                        (run["id"],)).fetchone():
        conn.execute("""UPDATE workflow_runs SET log = (CAST(log AS jsonb) || CAST(? AS jsonb))::text WHERE id = ?""",
                     (db.dumps([{"id": trigger, "kind": kind, "at": db.now(), "off": 1,
                                 "did": "the workflow was switched off meanwhile: this run finishes"}]), run["id"]))
    return False


def advance(conn, rid: int) -> int:
    """Run graph run `rid`'s tokens, one node a transaction, until it waits, ends or a node's retry is due later: how
    many nodes it took."""
    taken, preset, failing = 0, None, None
    while True:
        outside = None
        with db.transaction(conn):
            run = conn.execute("SELECT * FROM workflow_runs WHERE id = ? FOR UPDATE", (rid,)).fetchone()
            if run is None or run["state"] not in ("queued", "running", "waiting"):
                return taken
            row, flow, event = _load(conn, run)
            if row is None:
                _end(conn, run, "failed", "the workflow was deleted")
                return taken
            if not row["enabled"] and _switched_off(conn, run, flow):
                return taken
            now = db.now()
            due = conn.execute("""SELECT * FROM workflow_waits WHERE run_id = ? AND LEAST(until, claim_by) <= ?
                                  ORDER BY LEAST(until, claim_by), id""", (rid, now)).fetchall()
            if due:
                for w in due:
                    run = conn.execute("SELECT * FROM workflow_runs WHERE id = ?", (rid,)).fetchone()
                    if run["state"] not in ("queued", "running", "waiting"):
                        break                   # a call that failed with no failed exit ended it
                    if w["ask"] is not None:
                        _resume(conn, run, flow, event, w, "timed_out", {"post": w["ask"]})
                    elif w["reply"] is not None:
                        _resume(conn, run, flow, event, w, "timed_out", {"post": None})
                    elif w["job"] is not None and w["until"] is not None and w["until"] > now:
                        _claimed(conn, run, row, flow, event, w)            # only its claim_by is due
                    elif w["job"] is not None:
                        _took(conn, run, row, flow, event, w)
                    else:
                        _resume(conn, run, flow, event, w, "done", {})
                taken += len(due)
                continue
            if run["state"] == "waiting" or (run["resume_at"] and run["resume_at"] > db.now()):
                return taken
            e = _engine(conn, row, flow, run, event)
            if not e.state["started"]:
                e.fire()
                _save(conn, run, e)
                taken += 1
                continue
            if not e.state["queue"]:
                _finish(conn, run, row, flow, e)
                return taken
            head = list(e.state["queue"][0])
            try:
                if failing is not None:
                    got = e.step(failing=failing)
                else:
                    got = e.step(preset=preset[1] if preset and preset[0] == head else None)
            except StepError as err:
                e = _engine(conn, row, flow, run, event)
                got = e.step(failing=str(err))
            except (Limit, Unfit) as err:
                _closed(conn, run, row, flow, event, "failed", str(err), getattr(err, "node", None))
                _failed(conn, row, flow, str(err), run)
                return taken + 1
            except Exception as err:  # noqa: BLE001 - an action's own failure: tried again, then its failed exit
                why = f"{type(err).__name__}: {err}"
                if run["tries"] + 1 >= TRIES:
                    e = _engine(conn, row, flow, run, event)
                    got = e.step(failing=why)
                else:
                    log.exception("workflow %s run %d: node %s", row["name"], rid, head[0])
                    conn.execute("""UPDATE workflow_runs SET state = 'queued', tries = tries + 1, resume_at = ?,
                                        log = (CAST(log AS jsonb) || CAST(? AS jsonb))::text, updated_at = ?
                                    WHERE id = ?""",
                                 (db.now() + RETRY_SECONDS, db.dumps([{"id": head[0], "kind": e.nodes[head[0]]["kind"],
                                                                       "at": db.now(), "error": why[:500]}]),
                                  db.now(), rid))
                    return taken + 1
            preset, failing = None, None
            if "outside" in got:
                outside = got["outside"]
            else:
                taken += 1
                if "stop" in got:
                    _close(conn, run, e, "failed" if got["stop"] == "failed" else "done", got.get("why"))
                    return taken
                if "fail" in got:
                    _close(conn, run, e, "failed", got["fail"])
                    _failed(conn, row, flow, got["fail"], run)
                    return taken
                _save(conn, run, e)
                if "wait" in got:
                    _park(conn, run, got["wait"])
                continue
        # a panel: a person's layout saves in a transaction of its own (panes.save_layout), so after this one
        try:
            preset = (head, outside())
        except StepError as err:
            failing = str(err)


def _resume(conn, run, flow, event, wait, exit: str, gave: dict, *, did: str | None = None,
            error: str | None = None) -> Engine:
    """Inside the caller's transaction: parked node `wait` goes on out of `exit` with `gave`; its outcome for that
    time is `ran` now (`failed`, with `error`), and the run is queued to go on. Its engine."""
    e = Engine(flow, event, db.loads(run["machine"], None) or start(), db.loads(run["gave"], {}) or {}, None)
    e.resume(wait["node"], exit, gave, did=did, error=error)
    nodes = db.loads(run["nodes"], []) or []
    for o in reversed(nodes):
        if (o["node"], o["iteration"], o["outcome"]) == (wait["node"], wait["iteration"], "waiting"):
            o["outcome"] = "ran" if error is None else "failed"
            break
    conn.execute("DELETE FROM workflow_waits WHERE id = ?", (wait["id"],))
    conn.execute("""UPDATE workflow_runs SET machine = ?, gave = ?, state = 'queued', resume_at = NULL, nodes = ?,
                        wires = (CAST(wires AS jsonb) || CAST(? AS jsonb))::text,
                        log = (CAST(log AS jsonb) || CAST(? AS jsonb))::text, updated_at = ?
                    WHERE id = ?""",
                 (db.dumps(e.state), db.dumps(e.out), db.dumps(nodes + e.outcomes), db.dumps(e.wires),
                  db.dumps(e.log), db.now(), run["id"]))
    return e


def answered(conn, message_id: int, member_id: int, choice: int | None) -> None:
    """A decision was answered (decisions.py, through workflow_runs.on_decided): the graph runs whose ask waits on it
    go on out of answered, with what was decided."""
    from . import board

    for w in conn.execute("SELECT * FROM workflow_waits WHERE ask = ?", (message_id,)).fetchall():
        run = conn.execute("SELECT * FROM workflow_runs WHERE id = ? FOR UPDATE", (w["run_id"],)).fetchone()
        if run is None or run["state"] not in ("queued", "running", "waiting"):
            continue
        _, flow, event = _load(conn, run)
        d = (db.loads(board.message(conn, message_id)["meta"], {}) or {}).get("decision") or {}
        answer = d.get("answer") or {}
        _resume(conn, run, flow, event, w, "answered", {
            "choice": answer.get("choice", choice), "answer": answer.get("text"),
            "by": answer.get("handle") or board.member(conn, member_id)["handle"], "post": message_id})


def replies(conn) -> int:
    """Graph runs waiting for a reply that's come: each goes on out of done, with it. How many."""
    moved = 0
    for w in conn.execute("SELECT * FROM workflow_waits WHERE reply IS NOT NULL ORDER BY id").fetchall():
        got = conn.execute(
            f"""SELECT id FROM messages WHERE reply_to = ? AND id > ? AND deleted = 0
                {'AND author_id = ?' if w['from_member'] else ''} ORDER BY id LIMIT 1""",
            (w["reply"], w["after"], *([w["from_member"]] if w["from_member"] else []))).fetchone()
        if got is None:
            continue
        run = conn.execute("SELECT * FROM workflow_runs WHERE id = ? FOR UPDATE", (w["run_id"],)).fetchone()
        if run is None or run["state"] not in ("queued", "running", "waiting"):
            continue
        _, flow, event = _load(conn, run)
        _resume(conn, run, flow, event, w, "done", {"post": got[0]})
        moved += 1
    return moved


# ------------------------------------------------------------------------------------------- calls' jobs


def answer_of(result) -> dict:
    """A call's outputs from its job's result: each top-level field by its name, the whole as `answer`, and its list on
    `items` (the result's `items`, or the result when it's a list)."""
    fields = result if isinstance(result, dict) else {}
    items = result if isinstance(result, list) else fields.get("items")
    return {**fields, "answer": fields, "items": items if isinstance(items, list) else []}


def ran_of(result) -> dict:
    """A run step's outputs from its job's result (FLOW-37), done or failed alike: stdout's JSON object's top-level
    fields by their names and the whole as `answer`, or stdout as `text`, and its exit `code`."""
    r = result if isinstance(result, dict) else {}
    answer = r.get("answer") if isinstance(r.get("answer"), dict) else None
    out = {**(answer or {}), "answer": answer or {}}
    if isinstance(r.get("text"), str):
        out["text"] = r["text"]
    if isinstance(r.get("code"), int) and not isinstance(r.get("code"), bool):
        out["code"] = r["code"]
    return out


def _script_failed(job, minutes: int) -> str | None:
    """Why a run step's script failed, from its job's result: its exit code and stderr's end, its timeout, or too much
    output; None when it never ran (a refused secret: the job's own message says)."""
    r = db.loads(job["result"], None)
    if not isinstance(r, dict):
        return None
    tail = (r.get("stderr") or "").strip() if isinstance(r.get("stderr"), str) else ""
    if r.get("timed_out"):
        why = f"timed out after {minutes} min, so it was killed"
    elif r.get("too_long"):
        why = "its stdout was over 256 KB"
    elif isinstance(r.get("code"), int) and r["code"] != 0:
        why = f"exit {r['code']}"
    else:
        return None
    return f"{why}: {tail}" if tail else why


def _ended(job) -> str:
    """Why a call's job that ended other than done failed it: its node's word on it."""
    said = job["message"] if job["message"] and job["message"] != job["kind"] else None
    result = db.loads(job["result"], None)
    said = said or (result.get("error") if isinstance(result, dict) and isinstance(result.get("error"), str) else None)
    where = f" on {job['machine']}" if job["machine"] else ""
    if job["status"] == "cancelled":
        return f"{job['kind']} (job {job['id']}) was cancelled{where}" + (f": {said}" if said else "")
    return f"{job['kind']} (job {job['id']}) {job['status']}{where}: {said or 'no reason given'}"


def _late(conn, wait, job) -> str:
    """A call's time ran out with its job still open (or gone): the job is cancelled, and why the call failed."""
    minutes = round((wait["until"] - wait["created_at"]) / 60)
    if job is None:
        return f"no answer in {minutes} min: its job is gone"
    conn.execute("""UPDATE requests SET status = 'cancelled', message = 'its workflow stopped waiting for it',
                        updated_at = ? WHERE id = ? AND status IN ('queued', 'running')""", (db.now(), job["id"]))
    where = job["machine"] or "any machine running it"
    still = f"still queued for {where}: is it on?" if job["status"] == "queued" else \
        f"still running on {job['claimed_by'] or where}"
    return f"no answer from {job['kind']} (job {job['id']}) in {minutes} min, {still}; cancelled it"


def _called(conn, run, row, flow, event, wait, *, gave: dict | None = None, why: str | None = None) -> None:
    """Inside the caller's transaction: parked call `wait` goes on, out of done with its answer (`gave`), or, failed
    (`why`), out of its failed exit with why (and a run step's outputs, `gave`), else the run fails and its person
    hears."""
    nid = wait["node"]
    if why is None:
        _resume(conn, run, flow, event, wait, "done", gave or {}, did=f"answered (job {wait['job']})")
        return
    e = _resume(conn, run, flow, event, wait, "failed", {**(gave or {}), "why": why}, error=why)
    if e.order.get(f"{nid}.failed"):
        return
    run = conn.execute("SELECT * FROM workflow_runs WHERE id = ?", (run["id"],)).fetchone()
    _close(conn, run, _engine(conn, row, flow, run, event), "failed", f"{nid}: {why}")
    _failed(conn, row, flow, f"{nid}: {why}", run)


def _took(conn, run, row, flow, event, wait) -> None:
    """Inside the caller's transaction: parked call `wait`'s job ended, or its time ran out first: it goes on with its
    answer, or failed, saying why."""
    job = conn.execute("SELECT * FROM requests WHERE id = ?", (wait["job"],)).fetchone()
    if job is not None and job["kind"] == RUN_KIND:
        gave = ran_of(db.loads(job["result"], None))
        if job["status"] == "done":
            _called(conn, run, row, flow, event, wait, gave=gave)
        elif job["status"] not in ("queued", "running"):
            minutes = (db.loads(job["params"], None) or {}).get("timeout_minutes") or graph.RUN_MINUTES
            _called(conn, run, row, flow, event, wait, gave=gave, why=_script_failed(job, minutes) or _ended(job))
        else:
            _called(conn, run, row, flow, event, wait, why=_late(conn, wait, job))
        return
    if job is not None and job["status"] == "done":
        _called(conn, run, row, flow, event, wait, gave=answer_of(db.loads(job["result"], None)))
    elif job is not None and job["status"] not in ("queued", "running"):
        _called(conn, run, row, flow, event, wait, why=_ended(job))
    else:
        _called(conn, run, row, flow, event, wait, why=_late(conn, wait, job))


def _claimed(conn, run, row, flow, event, wait) -> None:
    """Inside the caller's transaction: parked call `wait`'s extension was down on the machines that have it, which had
    until its claim_by to take its job (FLOW-36). Taken, it waits on for the rest of its minutes; still queued, it's
    cancelled and the call fails, saying what the machine says of the extension now."""
    from . import ext_commands
    from .workflow_runs import RESTARTING

    job = conn.execute("SELECT * FROM requests WHERE id = ?", (wait["job"],)).fetchone()
    if job is not None and job["status"] == "running":
        conn.execute("UPDATE workflow_waits SET claim_by = NULL WHERE id = ?", (wait["id"],))
        _next_due(conn, run["id"])
        return
    if job is None or job["status"] != "queued":
        _took(conn, run, row, flow, event, wait)                    # it ended meanwhile, or it's gone
        return
    if job["kind"] == RUN_KIND:
        # online, yet its node didn't take the job: one from before FLOW-37 doesn't run scripts
        conn.execute("""UPDATE requests SET status = 'cancelled', message = 'no node there took it in time',
                            updated_at = ? WHERE id = ? AND status = 'queued'""", (db.now(), job["id"]))
        why = (f"{job['machine']}'s node didn't take its script (job {job['id']}) in {RESTARTING // 60} min, so it never "
               f"ran: upgrade the node on {job['machine']}, since run steps need a node from FLOW-37 on; cancelled it")
        _called(conn, run, row, flow, event, wait, why=why)
        return
    conn.execute("""UPDATE requests SET status = 'cancelled', message = 'its extension didn''t start in time',
                        updated_at = ? WHERE id = ? AND status = 'queued'""", (db.now(), job["id"]))
    ext, name = next(((i, m.extension.name) for i, m in ext_commands.manifests(None, conn, row["workspace_id"]).items()
                      if any(c.kind == job["kind"] for c in m.commands)), (job["kind"].split(".")[0],) * 2)
    states = ext_commands.states(conn, ext)
    says = states.get(job["machine"]) if job["machine"] else ", ".join(f"{m} {s}" for m, s in sorted(states.items()))
    why = (f"{name} didn't start on {job['machine'] or 'any machine that has it'} in {RESTARTING // 60} min"
           f"{f' (it says {says})' if says else ''}, so {job['kind']} (job {job['id']}) never ran; cancelled it")
    _called(conn, run, row, flow, event, wait, why=why)


def jobs(conn) -> int:
    """Inside the caller's transaction: graph runs whose call waits on a job that has ended: each goes on, out of done
    with its answer, or failed. How many."""
    moved = 0
    for w in conn.execute("""SELECT w.* FROM workflow_waits w JOIN requests r ON r.id = w.job
                             WHERE w.job IS NOT NULL AND r.status NOT IN ('queued', 'running')
                             ORDER BY w.id""").fetchall():
        run = conn.execute("SELECT * FROM workflow_runs WHERE id = ? FOR UPDATE", (w["run_id"],)).fetchone()
        if run is None or run["state"] not in ("queued", "running", "waiting"):
            continue
        row, flow, event = _load(conn, run)
        if row is None or flow is None:
            continue
        _took(conn, run, row, flow, event, w)
        moved += 1
    return moved
