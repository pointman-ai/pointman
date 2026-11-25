"""Workflow graphs (docs/dev/workflow-graph.md, FLOW-8's spec; built in FLOW-9): a workflow's file is nodes joined by
wires, each port typed. This module is the file and its rules:

- `CATALOG`: every kind of node with its ports, as the schema answers it (GetWorkflowSchema's `nodes`).
- `validate`: one function of a graph and the catalog, every problem as {code, at, message, fix, warning}. The API, the
  apps and the CLI all reach it through core (ValidateWorkflow, SaveWorkflow). It is a port of the spec's reference
  checker (validate.mjs), and its 20 fixtures give exactly the same codes (tests/test_workflow_graph.py).
- `read`: a file's text as its name, on switch and graph, with every problem. A step list (`[trigger]`, `[[step]]`:
  what workflow files were before graphs, and what agents may send) is expanded to a graph (`expand`, section 7) and
  kept as one: only graph files are stored.
- `chain`: a graph that is a chain of steps, as `expand` makes them, read back as those steps, so core's v1 runner
  (workflow_runs.py) runs it until the graph runner (FLOW-10). Nothing is written back in the old shape.
- `dump`: a graph as a file (`[[node]]`, `[[edge]]`).
"""

from __future__ import annotations

import json
import math
import re
import tomllib
from dataclasses import dataclass, field

ORDER = "order"                  # a run-order port's type here; the schema's is "" with `order`
TYPES = ("text", "number", "bool", "handle", "post", "time", "record", "list", "any")
MAX_NODES = 50
MAX_BYTES = 64 * 1024
MAX_TEXT = 4000                  # a literal's text, at most (a post, an agent's instructions, a question)
MAX_OPTIONS = 6
MAX_WAIT_MINUTES = 7 * 24 * 60
CALL_MINUTES = 10                # how long a call waits for its job's answer, unless its timeout_minutes says
RUN_MINUTES = 10                 # how long a run step's script may run, unless its timeout_minutes says (FLOW-37)
MAX_RUN_MINUTES = 24 * 60
MAX_SCRIPT = 48 * 1024           # a run step's script, in bytes: real code, inline in the owner-saved file
MAX_SECRETS = 20
SHELLS = ("bash", "python3")
ENV_NAME = re.compile(r"[A-Za-z_][A-Za-z0-9_]{0,63}")       # a run step's secret: an env var of its name
FIXED_ENV = ("PATH", "HOME", "LANG", "TZ")                  # the script's own env, with POINTMAN_*: never a secret's
# nor what changes how bash or python3 starts: a file it reads first, its options, its trace prompt, python3's own and
# the libraries the loader takes (the node refuses them too: node/src/workflow_run.rs's reserved)
STARTUP_ENV = ("BASH_ENV", "ENV", "SHELLOPTS", "BASHOPTS", "PS4")
STARTUP_PREFIXES = ("PYTHON", "LD_", "DYLD_")
COMMAND = re.compile(r"[a-z][a-z0-9_-]*\.[a-z][a-z0-9_]*")   # an extension's command: <extension>.<verb>
ID = re.compile(r"[a-z0-9_]{1,64}")
RUN_AS = re.compile(r"@?[A-Za-z0-9][A-Za-z0-9_-]{0,63}")    # a member's handle (a robot's: FLOW-29)
CHANNEL = re.compile(r"ch_[1-9][0-9]{0,17}|@[A-Za-z0-9][A-Za-z0-9_-]{0,63}")   # a post step's: by id, or a DM
POST_ID = re.compile(r"(?:post_)?[1-9][0-9]{0,17}")                              # a post, written: post_12 or 12
PORT_AT = re.compile(r"([a-z0-9_]+)\.([A-Za-z0-9_]+)")
TEMPLATE = re.compile(r"\{\{\s*([^{}]*?)\s*\}\}")          # any {{ … }} in a literal
REF = re.compile(r"(\w+)\.(\w+)")                           # what's inside one: node.port


def ref_texts(v) -> list[str]:
    """Every string a literal holds, those nested in its records and lists too: where its {{ refs }} can be (FLOW-30:
    a call's `params = { sha = "{{ prepare.sha }}" }`)."""
    if isinstance(v, str):
        return [v]
    if isinstance(v, dict):
        return [t for x in v.values() for t in ref_texts(x)]
    if isinstance(v, list):
        return [t for x in v for t in ref_texts(x)]
    return []


def whole_ref(text: str) -> str | None:
    """`text`'s node.port when it's one {{ ref }} and nothing else: nested in a record or list, its value goes in as it
    is, of its type, rather than as text."""
    m = TEMPLATE.fullmatch(text)
    return m.group(1) if m and REF.fullmatch(m.group(1)) else None
PLACEHOLDER = re.compile(r"(?<!\{)\{(\w+)\}(?!\})")         # a template node's {name}
TESTS = ("is", "is_not", "has", "exists", "above", "below")
VERIFY = ("secret-url", "hmac-sha256", "github", "stripe")
# GitHub's deliveries through the workspace's App (Pointman App), as events too: no webhook or secret of the workflow's
# own (FLOW-55; James, thread 1018 [26903])
GITHUB_EVENTS = ("github.push", "github.pull_request", "github.workflow_run", "github.release")
BOARD_EVENTS = ("post.created", "channel.created", "item.created", "item.updated", "item.moved", "run.updated",
                "job.updated", "node.updated", "needs_you.changed", *GITHUB_EVENTS)
LATER = {"trigger.extension": "an extension's events start workflows in version 2"}
# a manual trigger's inputs (FLOW-22): what StartWorkflow is given, each a text, number or bool output of the trigger
INPUT = re.compile(r"[a-z][a-z0-9_]{0,31}")
INPUT_TYPES = ("text", "number", "bool")
MAX_INPUTS = 20
INPUT_TEXT = 1000                # an input's text, at most
MAX_STARTERS = 50
STARTER = re.compile(r"@?[a-z0-9][a-z0-9_-]{0,63}")
RESERVED = ("fire", "event", "by")      # the manual trigger's own outputs


@dataclass(frozen=True)
class Port:
    name: str
    type: str                    # one of TYPES, or ORDER
    out: bool = False
    required: bool = False
    literal_only: bool = False   # who is woken or asked: never a wire or a {{ }} ref
    by: bool = False             # wait.from: a literal, or a wire from an ask's `by`
    help: str = ""
    verbatim: bool = False       # a run step's script: kept as written, never read for {{ refs }}

    @property
    def order(self) -> bool:
        return self.type == ORDER


def i(name, type, help="", *, req=False, lit=False, by=False, verbatim=False) -> Port:  # noqa: A002 - the spec's
    return Port(name, type, False, req, lit, by, help, verbatim)


def o(name, type, help="") -> Port:                                            # noqa: A002
    return Port(name, type, True, help=help)


IN = i("in", ORDER, "what runs it", req=True)
FAILED = o("failed", ORDER, "after its tries, when it failed; with no wire, the run fails")
WHERE = i("where", "any", "conditions on the event, all of which must hold for a run to start: "
                          "[{field = \"event.…\", is | is_not | has | exists | above | below = …}]", lit=True)


@dataclass(frozen=True)
class Kind:
    ports: tuple[Port, ...]
    help: str
    example: dict                 # its `with` in the schema's example
    trigger: bool = False
    pure: bool = False
    join: bool = False
    answers: bool = False         # a call's: any other output is a top-level field of its answer

    @property
    def ins(self) -> list[Port]:
        return [p for p in self.ports if not p.out]

    @property
    def outs(self) -> list[Port]:
        return [p for p in self.ports if p.out]

    def out(self, name: str) -> Port | None:
        """Its output `name`: one of its ports, or a call's answer's top-level field of that name, an `any`."""
        got = next((p for p in self.outs if p.name == name), None)
        if got is None and self.answers and re.fullmatch(r"[A-Za-z0-9_]+", name):
            return Port(name, "any", True, help="a top-level field of its answer")
        return got


def action(ins, outs, help, example, **more) -> Kind:
    return Kind((IN, *ins, *outs, FAILED), help, example, **more)


CATALOG: dict[str, Kind] = {
    "trigger.webhook": Kind((
        i("verify", "text", "secret-url | hmac-sha256 | github | stripe: how a delivery's signed, with the sender's "
                            "own key where a person has given it, else the workflow's secret"),
        i("header", "text", "hmac-sha256: the header the signature comes in"), WHERE,
        o("fire", ORDER, "a delivery came"), o("event", "record", "the request's JSON body")),
        "A POST to the workflow's secret address", {"verify": "github"}, trigger=True),
    "trigger.canary": Kind((
        WHERE, o("fire", ORDER, "a canary token fired"), o("memo", "text", "the token's memo"),
        o("src_ip", "text", "where it was used from"), o("time", "time", "when"),
        o("channel", "text", "how it was used"), o("token_type", "text", "the kind of token"),
        o("manage_url", "text", "its page on canarytokens.org"), o("additional_data", "record", "the rest it said"),
        o("event", "record", "the whole alert")),
        "A Canarytokens alert (a webhook with Canarytokens' fields)", {}, trigger=True),
    "trigger.schedule": Kind((
        i("cron", "text", "five fields: minute hour day month weekday", req=True),
        i("zone", "text", "an IANA time zone (default: the owner's)"), WHERE,
        o("fire", ORDER, "its minute came"), o("at", "time", "the minute it fired")),
        "Core's clock", {"cron": "0 9 * * 1-5", "zone": "Europe/London"}, trigger=True),
    "trigger.event": Kind((
        i("event", "text", "one of the board's events: " + ", ".join(BOARD_EVENTS), req=True), WHERE,
        o("fire", ORDER, "the event happened"), o("event", "record", "the event, as the apps get it")),
        "Something on the board", {"event": "item.moved"}, trigger=True),
    "trigger.manual": Kind((
        i("inputs", "any", "what it's started with: [{name, type = text | number | bool, required, help}], each an "
                           "output of its name", lit=True),
        i("starters", "list", "who may start it (handles), besides the workspace's owners and admins", lit=True),
        o("fire", ORDER, "someone started it"), o("by", "handle", "who started it"),
        o("event", "record", "its inputs, and `by`")),
        "Started by hand (StartWorkflow, /workflows start), by its starters, with its inputs",
        {"inputs": [{"name": "sha", "type": "text", "required": True, "help": "the commit"}],
         "starters": ["james"]}, trigger=True),
    "post": action((
        i("channel", "text", "ch_N, or @handle for the workflow's DM with them"),
        i("thread", "post", "in this post's thread"),
        i("reply_to", "post", "a reply to this post, where it is"), i("text", "text", "the post, Markdown", req=True)),
        (o("done", ORDER), o("post", "post", "the post it made")),
        "Post in a channel, in a post's thread, or as a reply", {"channel": "ch_101",
                                                                "text": "Decoy {{ t.memo }} used"}),
    "wake": action((
        i("agent", "handle", "who: a handle, written in the file", req=True, lit=True),
        i("instructions", "text", "what it's to do; the event goes in as data", req=True),
        i("thread", "post", "in this post's thread, else in the workflow's DM with it")),
        (o("done", ORDER), o("run", "text", "its run"), o("post", "post", "the post that woke it")),
        "Wake an agent with instructions", {"agent": "shipwright", "instructions": "Check the machine it names."}),
    "panel": action((
        i("person", "handle", "whose device: a handle, written in the file", req=True, lit=True),
        i("device", "text", "which of their devices (default: the one open now)"),
        i("thread", "text", "a post's thread, open beside its channel"), i("project", "text", "a project's key"),
        i("page", "text", "an https link"), i("extension", "text", "an extension's pane: its id"),
        i("pane", "text", "which of its panes"), i("instructions", "text", "shown on top of the pane")),
        (o("done", ORDER),),
        "Open a pane on a person's device", {"person": "james", "project": "MB"}),
    "needs_you": action((
        i("person", "handle", "whose Needs you: a handle, written in the file", req=True, lit=True),
        i("title", "text", "what's waiting on them", req=True), i("text", "text", "more")),
        (o("done", ORDER),),
        "Put a card in a person's Needs you", {"person": "james", "title": "Rotate the keys"}),
    "ask": action((
        i("person", "handle", "who decides: a handle, written in the file", req=True, lit=True),
        i("text", "text", "the question", req=True), i("options", "list", "2 to 6 answers", req=True),
        i("thread", "post", "asked in this post's thread, else in the workflow's DM with them"),
        i("minutes", "number", "how long to wait for the answer, then timed_out")),
        (o("answered", ORDER), o("timed_out", ORDER, "no answer within its minutes"),
         o("choice", "number", "the answer's place in options, from 1"), o("answer", "text", "the answer's words"),
         o("by", "handle", "who answered"), o("post", "post", "the decision card")),
        "Ask a person, and wait for the answer", {"person": "james", "text": "Real or a test?",
                                                  "options": ["Real", "A test"]}),
    "wait": action((
        i("for", "text", "reply | time", req=True), i("reply_in", "post", "reply: the post a reply is waited for in"),
        i("from", "handle", "reply: from this handle only, written in the file, or wired from an ask's by", by=True),
        i("minutes", "number", "time: how long; reply: how long at most")),
        (o("done", ORDER), o("timed_out", ORDER, "its minutes passed first"),
         o("post", "post", "the reply")),
        "Wait for a reply or a time", {"for": "time", "minutes": 30}),
    "stop": Kind((IN, i("as", "text", "done | failed"), i("why", "text", "a line")),
                 "End the run", {"as": "done"}),
    "if": Kind((IN, i("a", "any", "what's tested", req=True),
                i("test", "text", "is (the default), is_not, has, exists, above or below"),
                i("b", "any", "what it's tested against"),
                o("true", ORDER, "the test held"), o("false", ORDER, "it didn't")),
               "Go one way or the other", {"test": "is", "b": 1}),
    "join": Kind((i("a", ORDER, "one branch", req=True), i("b", ORDER, "the other", req=True),
                  i("x", "text", "a's value", req=True), i("y", "text", "b's value", req=True),
                  o("done", ORDER, "both came"), o("merged", "text", "x and y together")),
                 "Wait for two branches, then go on once", {}, join=True),
    "foreach": Kind((IN, i("next", ORDER, "the loop's way back, after each item"),
                     i("list", "list", "the items", req=True),
                     o("each", ORDER, "once per item, in order"), o("finished", ORDER, "after the last"),
                     o("item", "text", "this item"), o("index", "number", "its number, from 1")),
                    "Run the nodes after `each` once per item, then `finished`", {}),
    "call": action((
        i("kind", "text", "the command: an extension's, as <extension>.<verb> (cve.scan), written in the file",
          req=True, lit=True),
        i("machine", "text", "where it runs, written in the file (default: any machine running the extension)",
          lit=True),
        i("params", "record", "what the command takes, as its schema says"),
        i("timeout_minutes", "number", f"how long to wait for its answer (default {CALL_MINUTES}), then failed")),
        (o("done", ORDER, "it answered"), o("items", "list", "its answer's list: its items"),
         o("answer", "record", "its whole answer; each top-level field is an output too, by its name (new)"),
         o("why", "text", "failed: why (its error, its machine off, or no answer in time)")),
        "Run an extension's command on a machine, and wait for its answer",
        {"kind": "cve.scan", "params": {"project": "MB"}}, answers=True),
    "run": action((
        i("machine", "text", "where it runs: a machine, written in the file", req=True, lit=True),
        i("shell", "text", "bash (the default) or python3, written in the file", lit=True),
        i("script", "text", f"the script, written in the file as it runs (at most {MAX_SCRIPT // 1024} KB): never "
                            "a ref or a wire", req=True, lit=True, verbatim=True),
        i("secrets", "list", "vault items' names, each given as an env var of its name, only while the workflow's "
                             "robot is granted it: written in the file", lit=True),
        i("input", "record", "given to it as JSON on stdin"),
        i("timeout_minutes", "number", f"how long it may run (default {RUN_MINUTES}), then it's killed and failed",
          lit=True)),
        (o("done", ORDER, "it exited 0"),
         o("answer", "record", "stdout as a JSON object; each top-level field is an output too, by its name"),
         o("text", "text", "stdout, when it isn't a JSON object"), o("code", "number", "its exit code"),
         o("why", "text", "failed: why (its exit code and stderr's end, its timeout, a secret it isn't granted, its "
                          "machine off)")),
        "Run a script on a machine as the workflow's robot, with only the secrets it's granted (a workflow with "
        "run_as only)", {"machine": "nixos", "script": "echo '{\"days\": 30}'", "secrets": ["MIXPANEL_SA_SECRET"]},
        answers=True),
    "field": Kind((i("record", "record", "a JSON object", req=True),
                   i("path", "text", "where in it: a.b.c", req=True),
                   i("as", "text", "the type it gives: text, number, bool, handle, post, time, record or list (a list of "
                                   "text); any when left out. A value that doesn't fit fails the run", lit=True),
                   o("value", "any", "what's there, as `as` says")),
                  "Read one value out of a record, typed by its `as`", {"path": "pull_request.title"}, pure=True),
    "const": Kind((i("value", "any", "the value", req=True, lit=True),
                   i("type", "text", "its type: " + ", ".join(TYPES) + " (default text)", lit=True),
                   o("value", "any", "the value, as its type")),
                  "A fixed value", {"value": 3, "type": "number"}, pure=True),
    "template": Kind((i("text", "text", "text with a {name} for each value it takes, each one an input",
                        req=True, lit=True), o("text", "text", "the text, filled in")),
                     "Text built from values", {"text": "Deploy {version} to {where}"}, pure=True),
}

# where the old step list wrote a post as `steps.<id>.post`, without braces (v1's runner reads them so)
POST_REF_FIELDS = {("post", "reply_to"), ("post", "thread"), ("wake", "thread"), ("ask", "thread"),
                   ("wait", "reply_in"), ("panel", "thread")}
RENAMED = {("wait", "in"): "reply_in"}        # `in` is every node's run-order input
ACTIONS = ("post", "wake", "panel", "needs_you", "ask", "wait", "stop")


def ports_of(node: dict, catalog: dict[str, Kind] = CATALOG) -> Kind | None:
    """A node's kind, its ports as this node has them: a template's inputs are its {names}, a const's output its
    type."""
    k = catalog.get(node.get("kind"))
    if k is None:
        return None
    w = node.get("with") or {}
    if node["kind"] == "template":
        names = dict.fromkeys(PLACEHOLDER.findall(w["text"])) if isinstance(w.get("text"), str) else {}
        extra = tuple(i(n, "text", f"fills {{{n}}}", req=True) for n in names if n != "text")
        return Kind((*k.ins, *extra, *k.outs), k.help, k.example, pure=True)
    if node["kind"] == "const":
        t = w.get("type", "text")
        return Kind((*k.ins, o("value", t if t in TYPES else "any", "the value, as its type")), k.help, k.example,
                    pure=True)
    if node["kind"] == "trigger.manual":
        extra = tuple(o(x["name"], x.get("type", "text"), x.get("help") or "an input") for x in manual_inputs(w))
        return Kind((*k.ins, *k.outs, *extra), k.help, k.example, trigger=True)
    if node["kind"] == "field" and w.get("as") in TYPES:
        return Kind((*k.ins, o("value", w["as"], "what's there, as `as` says")), k.help, k.example, pure=True)
    return k


def manual_inputs(w: dict) -> list[dict]:
    """A manual trigger's well-formed inputs (each a dict with a usable name and type), as StartWorkflow reads them:
    values() says what's wrong with the rest."""
    raw = w.get("inputs")
    if not isinstance(raw, list):
        return []
    out, seen = [], set()
    for x in raw:
        if (isinstance(x, dict) and isinstance(x.get("name"), str) and INPUT.fullmatch(x["name"])
                and x["name"] not in RESERVED and x["name"] not in seen and x.get("type", "text") in INPUT_TYPES):
            seen.add(x["name"])
            out.append(x)
    return out


def compat(a: str, b: str) -> str:
    """What a value of type `a` does going into an input of type `b`: ok (as it is, or converted by itself), helper
    (a node can convert it) or refuse."""
    if a == b or b == "any":
        return "ok"
    if a == "any":
        return "helper"
    if b == "text" and a in ("number", "bool", "handle", "post", "time"):
        return "ok"
    if a == "text" and b == "list":
        return "ok"
    if (a, b) in (("list", "text"), ("text", "number")) or a == "record":
        return "helper"
    return "refuse"


def lit_type(v) -> str:
    if isinstance(v, bool):
        return "bool"
    if isinstance(v, (int, float)):
        return "number"
    if isinstance(v, str):
        return "text"
    if isinstance(v, list):
        return "list"
    return "record" if isinstance(v, dict) else "any"


def lit_fits(v, t: str) -> bool:
    if t == "any":
        return True
    if t in ("handle", "time", "post"):
        return isinstance(v, str)
    if t == "list":
        return isinstance(v, list) and all(isinstance(x, str) for x in v)
    return lit_type(v) == t


NOTHING = object()


def fitted(value, t: str):
    """`value` as type `t` when it is one, or converts by section 2 (a number, bool, handle, post or time is text; one
    text is a list of one; a list's numbers and bools are text), else NOTHING. Nothing is parsed: "3" isn't a number."""
    if t == "any":
        return value
    if t == "text":
        return value if isinstance(value, str) else str(value).lower() if isinstance(value, bool) else \
            str(value) if isinstance(value, (int, float)) else NOTHING
    if t == "list":
        if isinstance(value, str):
            return [value]
        if isinstance(value, list) and all(isinstance(x, (str, int, float)) for x in value):
            return [fitted(x, "text") for x in value]
        return NOTHING
    if t == "post" and isinstance(value, int) and not isinstance(value, bool):
        return value
    return value if lit_fits(value, t) else NOTHING


def _lev(a: str, b: str) -> int:
    d = list(range(len(b) + 1))
    for n, ca in enumerate(a, 1):
        prev, d[0] = d[0], n
        for m, cb in enumerate(b, 1):
            prev, d[m] = d[m], min(d[m] + 1, d[m - 1] + 1, prev + (ca != cb))
    return d[len(b)]


def nearest(word: str, words) -> str:
    words = list(words)
    return min(words, key=lambda w: _lev(str(word), w)) if words else ""


def problem(code: str, at: str, message: str, fix: str, warning: bool = False) -> dict:
    p = {"code": code, "at": at, "message": message, "fix": fix}
    if warning:
        p["warning"] = True
    return p


# ------------------------------------------------------------------------------------------- validate


def validate(graph: dict, catalog: dict[str, Kind] = CATALOG) -> list[dict]:
    """Every problem with `graph` ({nodes: [{id, kind, with}], edges: [[from, to]]}), as the spec's section 9 has them:
    errors refuse a save, warnings (`warning`) don't. A pure function of the graph and the catalog."""
    out: list[dict] = []
    say = lambda *a, **k: out.append(problem(*a, **k))       # noqa: E731
    listed, edges = graph.get("nodes") or [], graph.get("edges") or []
    nodes: dict[str, dict] = {}
    if len(listed) > MAX_NODES:
        say("E_LIMIT", "", f"{len(listed)} nodes; the limit is {MAX_NODES}.", "Split the workflow in two.")
    for n in listed:
        if n["id"] in nodes:
            say("E_DUP_ID", n["id"], f"Two nodes share the id {n['id']}.", "Rename one.")
        nodes[n["id"]] = n
        if n["kind"] not in catalog:
            why = LATER.get(n["kind"], f"Unknown kind {n['kind']}.")
            say("E_UNKNOWN_KIND", n["id"], why, f"Did you mean {nearest(n['kind'], catalog)}?")
    kinds = {nid: ports_of(n, catalog) for nid, n in nodes.items()}

    def out_port(nid: str, port: str) -> Port | None:
        k = kinds.get(nid)
        return k.out(port) if k else None

    # literals: field names, types, and the who-ports
    # derived wires from {{ node.port }}: (from, to node, to port, whether it's a whole value nested in a record or list)
    refs: list[tuple[str, str, str, bool]] = []
    for n in listed:
        k = ports_of(n, catalog)
        if k is None:
            continue
        data_ins = [p for p in k.ins if not p.order]
        for key, v in (n.get("with") or {}).items():
            port = next((p for p in data_ins if p.name == key), None)
            at = f"{n['id']}.{key}"
            if port is None:
                say("E_FIELD", at, f"{n['kind']} has no field {key}.",
                    f"Did you mean {nearest(key, [p.name for p in data_ins])}?" if data_ins else "Take it out.")
                continue
            texts = [] if port.verbatim else ref_texts(v)
            has_ref = any("{{" in t for t in texts)
            nested = not isinstance(v, str)
            if has_ref and (port.literal_only or port.by):
                say("E_LITERAL_ONLY", at, f"{key} takes a literal, not a {{{{ }}}} ref.",
                    "Write the handle as plain text." if port.type == "handle" else "Write it out in full.")
                continue
            if has_ref:
                for t in texts:
                    whole = nested and whole_ref(t) is not None
                    for m in TEMPLATE.finditer(t):
                        inner = m.group(1)
                        if REF.fullmatch(inner):
                            refs.append((inner, n["id"], key, whole))
                        else:
                            hint = ".".join(inner.split(".")[-2:]) if inner.startswith("steps.") else "id.port"
                            say("E_UNKNOWN_NODE", at, f"{{{{ {inner} }}}} names no node's port: refs are "
                                                      "{{ id.port }}, where id is a node's.",
                                f"Add it or fix the id: {{{{ {hint} }}}}.")
                if nested:
                    if not lit_fits(v, port.type):
                        say("E_LITERAL", at, f"{json.dumps(v, ensure_ascii=False)[:80]} is not a {port.type}.",
                            f"Give {key} a {port.type}.")
                elif compat("text", port.type) != "ok":
                    say("E_TYPE", at, f"A {{{{ }}}} ref writes text, and {key} takes a {port.type}.",
                        f"Wire the output to {at} instead.")
                continue
            if not lit_fits(v, port.type):
                say("E_LITERAL", at, f"{json.dumps(v, ensure_ascii=False)[:80]} is not a {port.type}.",
                    f"Give {key} a {port.type}.")

    wired_in: dict[str, int] = {}
    exec_out: dict[str, list[tuple[str, str, str]]] = {}     # node -> [(its port, to node, to port)]
    exec_edges: list[tuple[str, str, str, str]] = []
    data_edges: list[tuple[str, str]] = []
    for frm, to in edges:
        if "." not in frm or "." not in to:
            say("E_UNKNOWN_PORT", f"{frm} -> {to}", "A wire's ends are node.port.", "Write them as node.port.")
            continue
        fn, fp = frm.split(".", 1)
        tn, tp = to.split(".", 1)
        a, b = nodes.get(fn), nodes.get(tn)
        if a is None or b is None:
            say("E_UNKNOWN_NODE", f"{frm} -> {to}", f"No node {fn if a is None else tn}.", "Add it or fix the id.")
            continue
        pa, pb = kinds[fn], kinds[tn]
        if pa is None or pb is None:
            continue
        op = pa.out(fp)
        ip = next((p for p in pb.ins if p.name == tp), None)
        if op is None:
            names = [p.name for p in pa.outs]
            say("E_UNKNOWN_PORT", frm, f"{a['kind']} has no output {fp}.",
                f"Did you mean {nearest(fp, names)}? Outputs: {', '.join(names) or 'none'}.")
            continue
        if ip is None:
            names = [p.name for p in pb.ins]
            say("E_UNKNOWN_PORT", to, f"{b['kind']} has no input {tp}.",
                f"Did you mean {nearest(tp, names)}? Inputs: {', '.join(names) or 'none'}.")
            continue
        if op.order != ip.order:
            say("E_WIRE_KIND", f"{frm} -> {to}", "A run-order wire cannot join a data port.",
                "Wire like to like: order ports to order ports, data to data.")
            continue
        if op.order:
            exec_out.setdefault(fn, []).append((fp, tn, tp))
            exec_edges.append((fn, fp, tn, tp))
            continue
        wired_in[to] = wired_in.get(to, 0) + 1
        if ip.literal_only or (ip.by and not (a["kind"] == "ask" and fp == "by")):
            say("E_LITERAL_ONLY", f"{frm} -> {to}", f"{tp} takes a literal{' or ask.by' if ip.by else ''}, never a "
                                                    "wire.", "Write the handle as plain text in the node's fields.")
            continue
        c = compat(op.type, ip.type)
        if c == "refuse":
            say("E_TYPE", f"{frm} -> {to}", f"A {op.type} cannot feed a {ip.type}.", "Pick another output.")
        elif c == "helper":
            helper = {"list": "foreach", "record": "a field node"}.get(op.type,
                                                                      "a check node" if op.type == "any" else
                                                                      "a parse number node")
            say("E_TYPE", f"{frm} -> {to}", f"A {op.type} into a {ip.type} needs a helper node.",
                f"Insert the helper: {helper}.")
        if wired_in[to] == 2:
            say("E_FAN_IN", to, f"Input {tp} on {tn} has two data wires.",
                "Keep one, or merge the values in a text field with {{ }}.")
        elif tp in (b.get("with") or {}) and wired_in[to] == 1:
            say("E_FAN_IN", to, f"Input {tp} on {tn} has a literal and a data wire.", "Keep one.")
        data_edges.append((frm, to))
    # refs in literals: the source must exist and render as text
    for frm, tn, tp, whole in refs:
        fn, fp = frm.split(".", 1)
        at = f"{frm} -> {tn}.{tp}"
        if fn not in nodes:
            say("E_UNKNOWN_NODE", at, f"No node {fn}.", "Add it or fix the id.")
            continue
        op = out_port(fn, fp)
        if op is None:
            names = [p.name for p in (kinds[fn].outs if kinds[fn] else []) if not p.order]
            say("E_UNKNOWN_PORT", at, f"{nodes[fn]['kind']} has no output {fp}.",
                f"Did you mean {nearest(fp, names)}? Outputs: {', '.join(names) or 'none'}." if names else
                "It has no data outputs.")
            continue
        if op.order:
            say("E_WIRE_KIND", at, f"{frm} is a run-order exit: it holds no value.",
                "Pick a data output, or wire the exit to what runs then.")
            continue
        if op.type in ("record", "list") and not whole:
            say("E_TYPE", at, f"A {op.type} cannot be written into text.",
                "Insert the helper: a field node." if op.type == "record" else "Insert the helper: foreach.")
        data_edges.append((frm, f"{tn}.{tp}"))

    exec_in = {f"{tn}.{tp}" for _, _, tn, tp in exec_edges}
    ref_in = {(tn, tp) for _, tn, tp, _ in refs}
    for n in listed:
        k = ports_of(n, catalog)
        if k is None:
            continue
        w = n.get("with") or {}
        for p in k.ins:
            if not p.required:
                continue
            key = f"{n['id']}.{p.name}"
            if p.order:
                if key not in exec_in and not k.trigger and (p.name == "in" or k.join):
                    say("E_UNWIRED_ORDER", key, f"Run-order input {p.name} on {n['id']} has no wire.", "Wire it.")
            elif key not in wired_in and p.name not in w and (n["id"], p.name) not in ref_in:
                say("E_MISSING_INPUT", key, f"Required {p.type} input {p.name} on {n['id']} has no value.",
                    "Fill it or wire it.")
    triggers = [n for n in listed if (catalog.get(n["kind"]) or Kind((), "", {})).trigger]
    if len(triggers) != 1:
        say("E_NO_TRIGGER", "", "More than one trigger." if triggers else "No trigger node.",
            "Keep exactly one trigger.")
    seen = {t["id"] for t in triggers}
    queue = list(seen)
    while queue:
        for _, to, _ in exec_out.get(queue.pop(0), []):
            if to not in seen:
                seen.add(to)
                queue.append(to)
    for n in listed:
        k = catalog.get(n["kind"])
        if k is not None and not k.pure and n["id"] not in seen:
            say("E_UNREACHABLE", n["id"], f"{n['id']} is never reached by a run-order wire.",
                "Wire it in or delete it.")

    # cycles: every loop comes back through a foreach's next
    color: dict[str, int] = {}

    def dfs(nid: str, path: list[str]) -> None:
        color[nid] = 1
        for _, to, port in exec_out.get(nid, []):
            if nodes.get(to, {}).get("kind") == "foreach" and port == "next":
                continue
            if color.get(to) == 1:
                loop = [*path[path.index(to):], to]
                say("E_CYCLE", " -> ".join(loop), "Run order loops back without a foreach's next.",
                    "Wire the loop into foreach.next.")
            elif not color.get(to):
                dfs(to, [*path, to])
        color[nid] = 2
    for t in triggers:
        if not color.get(t["id"]):
            dfs(t["id"], [t["id"]])

    # joins: warn when two inputs come down different exits of one if, so only one can ever fire
    def exits_up(nid: str) -> set[str]:
        got, walked = set(), set()

        def walk(x: str) -> None:
            if x in walked:
                return
            walked.add(x)
            for fn, fp, tn, _ in exec_edges:
                if tn == x:
                    if nodes.get(fn, {}).get("kind") == "if":
                        got.add(f"{fn}.{fp}")
                    walk(fn)
        walk(nid)
        return got
    for n in (x for x in listed if x["kind"] == "join"):
        ins = [exits_up(fn) | {f"{fn}.{fp}"} for fn, fp, tn, _ in exec_edges if tn == n["id"]]
        found = None
        for a in range(len(ins)):
            for b in range(a + 1, len(ins)):
                for x in sorted(ins[a]):
                    ifn, p = x.split(".", 1)
                    if found or nodes.get(ifn, {}).get("kind") != "if":
                        continue
                    other = f"{ifn}.{'false' if p == 'true' else 'true'}"
                    if other in ins[b] and x not in ins[b] and other not in ins[a]:
                        found = ifn
        if found:
            say("W_JOIN_EXITS", n["id"], f"Join {n['id']} waits for both exits of {found}; only one ever fires.",
                "Merge the branches: wire both into an ordinary input instead.", warning=True)

    # availability: a wire may only read a node that has run on every path to its reader
    in_edges: dict[str, list[str]] = {}
    for fn, _, tn, _ in exec_edges:
        in_edges.setdefault(tn, []).append(fn)

    def reach(cut: str) -> set[str]:
        r = {t["id"] for t in triggers}
        grew = True
        while grew:
            grew = False
            for n in listed:
                if n["id"] in r or n["id"] == cut:
                    continue
                src = in_edges.get(n["id"], [])
                k = catalog.get(n["kind"])
                ok = (bool(src) and all(x in r for x in src)) if k is not None and k.join else \
                    any(x in r for x in src)
                if ok:
                    r.add(n["id"])
                    grew = True
        return r

    def sources(nid: str, walked: set[str]) -> list[str]:
        n = nodes.get(nid)
        k = catalog.get(n["kind"]) if n else None
        if k is None:
            return []
        if not k.pure:
            return [nid]
        if nid in walked:
            return []
        walked.add(nid)
        return [s for f, t in data_edges if t.split(".", 1)[0] == nid for s in sources(f.split(".", 1)[0], walked)]
    without: dict[str, set[str]] = {}
    for f, t in data_edges:
        fn, tn = f.split(".", 1)[0], t.split(".", 1)[0]
        ka, kb = catalog.get(nodes[fn]["kind"]), catalog.get(nodes[tn]["kind"])
        if ka is None or kb is None or kb.pure:
            continue
        for s in sources(fn, set()):
            if catalog[nodes[s]["kind"]].trigger or s == tn:
                continue
            if s not in without:
                without[s] = reach(s)
            if tn in seen and tn in without[s]:
                say("E_NOT_AVAILABLE", f"{f} -> {t}", f"{s} may not have run before {tn} reads it.",
                    f"Move {tn} after {s} on every path, or read from a node that always runs.")
    out += values(listed, edges, catalog)
    return out


def values(listed: list[dict], edges: list, catalog: dict[str, Kind] = CATALOG) -> list[dict]:
    """What a literal must be beyond its type, kind by kind: v1's rules (a cron's five fields, a channel's id, an ask's
    2 to 6 options), so a file that fits its types but can't run says so before it's saved."""
    from .workflows import _conditions, _zone_ok, cron_problem

    out: list[dict] = []
    wired = {to for _, to in edges}
    for n in listed:
        k = ports_of(n, catalog)
        if k is None:
            continue
        w, nid = n.get("with") or {}, n["id"]
        types = {p.name: p.type for p in k.ins}

        def bad(key: str, why: str, fix: str) -> None:
            out.append(problem("E_LITERAL", f"{nid}.{key}", why, fix))

        def lit(key: str, t: str | None = None):
            """`key`'s literal when it's there, of its type, and no ref: else None."""
            v = w.get(key)
            if v is None or (isinstance(v, str) and "{{" in v) or not lit_fits(v, t or types.get(key, "any")):
                return None
            return v

        def given(key: str) -> bool:
            return key in w or f"{nid}.{key}" in wired

        kind = n["kind"]
        for key, v in w.items():
            if (kind, key) == ("run", "script"):
                if isinstance(v, str) and len(v.encode()) > MAX_SCRIPT:
                    bad(key, f"script is {len(v.encode())} bytes; at most {MAX_SCRIPT}.", "Shorten it.")
            elif isinstance(v, str) and len(v) > MAX_TEXT:
                bad(key, f"{key} is {len(v)} characters; at most {MAX_TEXT}.", "Shorten it.")
        if k.trigger and "where" in w:
            said: list[str] = []
            _conditions(w["where"], f"{nid}.where", lambda at, m: said.append(m), steps_before=None)
            for m in said:
                bad("where", m, "Write each as {field = \"event.…\", is = …}.")
        if kind == "trigger.webhook":
            verify = lit("verify")
            if verify is not None and verify not in VERIFY:
                bad("verify", f"{verify!r} isn't a way to sign.", f"One of {', '.join(VERIFY)}.")
            if verify == "hmac-sha256" and not given("header"):
                out.append(problem("E_MISSING_INPUT", f"{nid}.header", "hmac-sha256 names the header its signature "
                                                                     "comes in.", "Fill header."))
        elif kind == "trigger.manual":
            inputs, names = w.get("inputs", []), set()
            if not isinstance(inputs, list) or len(inputs) > MAX_INPUTS:
                bad("inputs", f"inputs is a list of at most {MAX_INPUTS}.",
                    'Like [{name = "sha", type = "text", required = true}].')
                inputs = []
            for n_, x in enumerate(inputs):
                if not isinstance(x, dict):
                    bad("inputs", f"inputs[{n_}] isn't a table.", 'Like {name = "sha", type = "text"}.')
                    continue
                if extra := set(x) - {"name", "type", "required", "help"}:
                    bad("inputs", f"inputs[{n_}] has no field {sorted(extra)[0]}.", "Its fields: name, type, "
                                                                                    "required, help.")
                name = x.get("name")
                if not (isinstance(name, str) and INPUT.fullmatch(name)):
                    bad("inputs", f"inputs[{n_}]'s name {name!r} isn't one.",
                        "Lowercase letters, digits and _, starting with a letter, up to 32.")
                elif name in RESERVED:
                    bad("inputs", f"{name} is the trigger's own output.", "Call it something else.")
                elif name in names:
                    bad("inputs", f"Two inputs are called {name}.", "Rename one.")
                else:
                    names.add(name)
                if x.get("type", "text") not in INPUT_TYPES:
                    bad("inputs", f"inputs[{n_}]'s type {x.get('type')!r} isn't one.", "text, number or bool.")
                if not isinstance(x.get("required", False), bool):
                    bad("inputs", f"inputs[{n_}]'s required isn't true or false.", "true or false.")
                if not (x.get("help") is None or (isinstance(x["help"], str) and len(x["help"]) <= 200)):
                    bad("inputs", f"inputs[{n_}]'s help isn't a line of text.", "Up to 200 characters.")
            starters = w.get("starters", [])
            if not isinstance(starters, list) or len(starters) > MAX_STARTERS:
                bad("starters", f"starters is a list of at most {MAX_STARTERS} handles.", 'Like ["shipwright"].')
            else:
                for h in starters:
                    if not (isinstance(h, str) and STARTER.fullmatch(h)):
                        bad("starters", f"{h!r} isn't a handle.", "Write it as shipwright or @shipwright.")
        elif kind == "trigger.schedule":
            if (cron := lit("cron")) is not None and (why := cron_problem(cron)) is not None:
                bad("cron", why, "Five fields: minute hour day month weekday, like 0 8 * * 1-5.")
            if (zone := lit("zone")) is not None and not _zone_ok(zone):
                bad("zone", f"{zone!r} isn't an IANA time zone.", "Like Asia/Makassar.")
        elif kind == "trigger.event":
            if (event := lit("event")) is not None and event not in BOARD_EVENTS:
                bad("event", f"{event!r} isn't one of the board's events.", f"One of {', '.join(BOARD_EVENTS)}.")
        elif kind == "post":
            if (channel := lit("channel")) is not None and not CHANNEL.fullmatch(channel):
                bad("channel", f"{channel!r} isn't a channel: one is named by its id, or @handle for a DM.",
                    "Like ch_101, or @james.")
            if (thread := lit("thread")) is not None and not POST_ID.fullmatch(thread):
                bad("thread", f"{thread!r} isn't a post: a thread is named by its first post.",
                    "Like post_33052, or wire a step's post to it.")
        elif kind == "ask":
            options = lit("options")
            if options is not None and not (2 <= len(options) <= MAX_OPTIONS and all(1 <= len(x) <= 80
                                                                                     for x in options)):
                bad("options", f"{len(options)} options.", f"2 to {MAX_OPTIONS} answers, each up to 80 characters.")
        elif kind == "wait":
            what = lit("for")
            if what is not None and what not in ("reply", "time"):
                bad("for", f"{what!r}: a wait is for a reply or a time.", "reply or time.")
            if what == "time" and not given("minutes"):
                out.append(problem("E_MISSING_INPUT", f"{nid}.minutes", "A wait for time says how long.",
                                   "Fill minutes."))
            if what == "reply" and not given("reply_in"):
                out.append(problem("E_MISSING_INPUT", f"{nid}.reply_in", "A wait for a reply says which post it's "
                                                                       "to.", "Wire a post to reply_in."))
        elif kind == "panel":
            targets = [t for t in ("thread", "project", "page", "extension") if given(t)]
            if not targets:
                out.append(problem("E_MISSING_INPUT", nid, "A panel opens one thing: a post's thread, a project, a "
                                                           "page or an extension's pane.", "Fill one of them."))
            elif len(targets) > 1:
                out.append(problem("E_FIELD", nid, f"A panel opens one thing; this has {', '.join(targets)}.",
                                   "Keep one."))
            if (page := lit("page")) is not None and not page.startswith("https://"):
                bad("page", f"{page!r} isn't an https:// link.", "Give an https:// link.")
            if given("extension") and not given("pane"):
                out.append(problem("E_MISSING_INPUT", f"{nid}.pane", "Which of the extension's panes.",
                                   "Fill pane."))
        elif kind == "stop":
            if (how := lit("as")) is not None and how not in ("done", "failed"):
                bad("as", f"{how!r}: a run stops done or failed.", "done or failed.")
        elif kind == "if":
            test = lit("test")
            if test is not None and test not in TESTS:
                bad("test", f"{test!r} isn't a test.", f"One of {', '.join(TESTS)}.")
            b = w.get("b")
            if test in ("above", "below") and "b" in w and lit_type(b) != "number":
                bad("b", f"{test} tests against a number.", "Give b a number.")
            if test == "exists" and "b" in w and not isinstance(b, bool):
                bad("b", "exists tests against true or false.", "Give b true or false.")
        elif kind == "field":
            if "as" in w and w["as"] not in TYPES:
                bad("as", f"{json.dumps(w['as'], ensure_ascii=False)[:80]} is not a type name.",
                    f"Use {', '.join(TYPES[:-1])} or any.")
        elif kind == "const":
            t = w.get("type", "text")
            if t not in TYPES:
                bad("type", f"{t!r} isn't a type.", f"One of {', '.join(TYPES)}.")
            elif "value" in w and not lit_fits(w["value"], t):
                bad("value", f"{json.dumps(w['value'], ensure_ascii=False)[:80]} is not a {t}.",
                    f"Give value a {t}, or say its type.")
        elif kind == "call":
            if (command := lit("kind")) is not None and not COMMAND.fullmatch(command):
                bad("kind", f"{command!r} isn't an extension's command.", "Write it as <extension>.<verb>, like "
                                                                          "cve.scan.")
            if (machine := lit("machine")) is not None and not machine.strip():
                bad("machine", "An empty machine.", "Name the machine, or leave machine out for any.")
        elif kind == "run":
            if (machine := lit("machine")) is not None and not machine.strip():
                bad("machine", "An empty machine.", "Name the machine it runs on, like nixos.")
            if (shell := lit("shell")) is not None and shell not in SHELLS:
                bad("shell", f"{shell!r} isn't a shell it runs.", f"One of {', '.join(SHELLS)}.")
            if (script := lit("script")) is not None and not script.strip():
                bad("script", "An empty script.", "Write the script out in the file.")
            names = lit("secrets")
            for name in names or []:
                if not (isinstance(name, str) and ENV_NAME.fullmatch(name)):
                    bad("secrets", f"{json.dumps(name, ensure_ascii=False)[:80]} can't be an env var's name.",
                        "Name vault items of letters, digits and _, like MIXPANEL_SA_SECRET.")
                elif name in FIXED_ENV or name.startswith("POINTMAN_"):
                    bad("secrets", f"{name} is the script's own: PATH, HOME, LANG, TZ and POINTMAN_* are set for it.",
                        "Store the secret under another name.")
                elif name in STARTUP_ENV or name.startswith(STARTUP_PREFIXES):
                    bad("secrets", f"{name} changes how bash or python3 starts: BASH_ENV, ENV, SHELLOPTS, BASHOPTS, "
                                   "PS4, PYTHON*, LD_* and DYLD_* are never a secret's.",
                        "Store the secret under another name.")
            if names and len(set(map(json.dumps, names))) != len(names):
                bad("secrets", "A secret is named twice.", "Name each once.")
            if names and len(names) > MAX_SECRETS:
                bad("secrets", f"{len(names)} secrets; at most {MAX_SECRETS}.", "Split the step.")
            m = lit("timeout_minutes")
            if m is not None and not (isinstance(m, int) and 1 <= m <= MAX_RUN_MINUTES):
                bad("timeout_minutes", f"{m} minutes.", f"A whole number, 1 to {MAX_RUN_MINUTES} (a day).")
        for key in ("minutes", "timeout_minutes"):
            if (kind, key) in (("ask", "minutes"), ("wait", "minutes"), ("call", "timeout_minutes")) and \
                    (m := lit(key)) is not None and not (isinstance(m, int) and 1 <= m <= MAX_WAIT_MINUTES):
                bad(key, f"{m} minutes.", f"A whole number, 1 to {MAX_WAIT_MINUTES} (a week).")
    return out


# ------------------------------------------------------------------------------------------- the parsed graph


def wires(graph: dict, catalog: dict[str, Kind] = CATALOG) -> list[dict]:
    """The graph's wires as the API answers them: each [[edge]], data or run order by its ports, then a derived wire
    for each {{ ref }} in a literal (core makes them on every read; they're never stored)."""
    nodes = {n["id"]: n for n in graph.get("nodes") or []}
    out = []
    for frm, to in graph.get("edges") or []:
        fn, fp = frm.split(".", 1)
        k = ports_of(nodes[fn], catalog) if fn in nodes else None
        p = k.out(fp) if k else None
        out.append({"from": frm, "to": to, "data": bool(p and not p.order), "derived": False})
    for n in graph.get("nodes") or []:
        k = ports_of(n, catalog)
        verbatim = {p.name for p in k.ins if p.verbatim} if k else set()
        for key, v in (n.get("with") or {}).items():
            for t in [] if key in verbatim else ref_texts(v):           # in records and lists too (FLOW-30)
                for m in TEMPLATE.finditer(t):
                    if REF.fullmatch(m.group(1)):
                        out.append({"from": m.group(1), "to": f"{n['id']}.{key}", "data": True, "derived": True})
    return out


def diff(old: dict, new: dict, catalog: dict[str, Kind] = CATALOG) -> dict:
    """What graph `new` changes against `old` (an agent's draft against the revision that runs), in the graph's own
    shapes: its nodes added, removed and changed (the same id, another kind or other literals; as `new` has them), and
    its wires added and removed ({from, to, data, derived}, {{ }} refs' wires among them), in the files' order."""
    before = {n["id"]: n for n in old.get("nodes") or []}
    after = {n["id"]: n for n in new.get("nodes") or []}
    wires_before, wires_after = wires(old, catalog), wires(new, catalog)
    ends = lambda ws: {(w["from"], w["to"]) for w in ws}            # noqa: E731
    same = lambda a, b: a["kind"] == b["kind"] and (a.get("with") or {}) == (b.get("with") or {})   # noqa: E731
    return {"nodes_added": [n for i, n in after.items() if i not in before],
            "nodes_removed": [n for i, n in before.items() if i not in after],
            "nodes_changed": [n for i, n in after.items() if i in before and not same(before[i], n)],
            "wires_added": [w for w in wires_after if (w["from"], w["to"]) not in ends(wires_before)],
            "wires_removed": [w for w in wires_before if (w["from"], w["to"]) not in ends(wires_after)]}


# ------------------------------------------------------------------------------------------- reading a file


@dataclass
class Read:
    """A file as core reads it: its name, on switch, who it runs as and graph (as far as it reads), every problem, and
    the graph file a save keeps (`text`: as written for a graph, the expansion for a step list; empty when it doesn't
    read)."""
    name: str | None = None
    on: bool = False
    run_as: str | None = None    # a robot's handle, bare and lowercase (FLOW-29): who its runs act as
    graph: dict = field(default_factory=lambda: {"nodes": [], "edges": []})
    problems: list[dict] = field(default_factory=list)
    text: str = ""
    steps: bool = False          # it was a step list

    @property
    def errors(self) -> list[dict]:
        return [p for p in self.problems if not p.get("warning")]

    @property
    def warnings(self) -> list[dict]:
        return [p for p in self.problems if p.get("warning")]


def read(text: str, catalog: dict[str, Kind] = CATALOG) -> Read:
    """`text` as a workflow: a graph file, or a step list expanded to one. Never raises: what's wrong is in
    `problems`."""
    if len(text.encode()) > MAX_BYTES:
        return Read(problems=[problem("E_PARSE", "", f"A workflow is at most {MAX_BYTES // 1024} KB.",
                                      "Split the workflow in two.")])
    try:
        data = tomllib.loads(text)
    except tomllib.TOMLDecodeError as e:
        return Read(problems=[problem("E_PARSE", "", f"Not TOML: {e}.", "Fix the file's syntax at that line.")])
    if "node" in data or "edge" in data or not ("step" in data or "trigger" in data):
        got = _from_graph(data, catalog)
        got.text = text
    else:
        got = Read(steps=True)
        got = _from_steps(_steps_of_file(data, got.problems), catalog, got)
        notes = [line.strip() for line in text.splitlines() if line.strip().startswith("#")]
        if got.text and notes:     # a step list's own comments, kept at the top of the graph file it becomes
            head, rest = got.text.split("\n\n", 1)
            got.text = "\n".join([head, "", *notes, "", rest])
    return _checked(got, catalog)


def read_steps(steps: dict, catalog: dict[str, Kind] = CATALOG) -> Read:
    """A step list sent as data (ValidateWorkflow's `steps`: {name, on, trigger: {id, kind, with}, steps: [{id, kind,
    with, conditions, after}]}), expanded to a graph."""
    r = Read(steps=True)
    _meta({k: v for k, v in steps.items() if k in ("name", "on")}, {"name", "on"}, r.problems.append)  # (no run_as)
    sl = {"name": steps.get("name"), "on": steps.get("on", False), "trigger": steps.get("trigger") or {},
          "steps": [{**s, "if": s.get("conditions") or []} for s in steps.get("steps") or []]}
    return _checked(_from_steps(sl, catalog, r), catalog)


def _checked(got: Read, catalog: dict[str, Kind]) -> Read:
    got.problems += validate(got.graph, catalog)
    if not got.run_as:
        for n in got.graph.get("nodes") or []:
            if n.get("kind") == "run":
                got.problems.append(problem(
                    "E_RUN_AS", n["id"], "A run step runs only in a workflow that runs as a robot.",
                    "Add run_as = \"<a robot's handle>\" at the top, or take the step out."))
    return got


def _meta(data: dict, known: set[str], say) -> tuple[str | None, bool, str | None]:
    """The file's top-level fields: its name, on, and run_as (FLOW-29: a robot's handle, checked against the workspace
    when it's saved)."""
    known = known | {"run_as"}
    for k in sorted(set(data) - known):
        say(problem("E_FIELD", k, f"{k} isn't a workflow's field.", f"A file has {', '.join(sorted(known))}."))
    name = data.get("name")
    if name is None:
        say(problem("E_MISSING_INPUT", "name", "A workflow needs a name.", "Fill name: up to 80 characters."))
    elif not isinstance(name, str) or not 1 <= len(name.strip()) <= 80:
        say(problem("E_LITERAL", "name", "A name is text, up to 80 characters.", "Give it a name of 1 to 80 "
                                                                               "characters."))
    on = data.get("on", False)
    if not isinstance(on, bool):
        say(problem("E_LITERAL", "on", "on is true or false.", "Give on true or false."))
    run_as = data.get("run_as")
    if run_as is not None and not (isinstance(run_as, str) and RUN_AS.fullmatch(run_as)):
        say(problem("E_LITERAL", "run_as", "run_as is a robot's handle, like \"release\".",
                    "Name the robot it runs as, or take run_as out to run as whoever switches it on."))
        run_as = None
    return ((name.strip() if isinstance(name, str) else None), on is True,
            run_as.removeprefix("@").lower() if run_as else None)


def _from_graph(data: dict, catalog: dict[str, Kind]) -> Read:
    r = Read()
    say = r.problems.append
    r.name, r.on, r.run_as = _meta(data, {"name", "on", "node", "edge"}, say)
    raw_nodes, raw_edges = data.get("node", []), data.get("edge", [])
    if not isinstance(raw_nodes, list) or not all(isinstance(n, dict) for n in raw_nodes):
        say(problem("E_PARSE", "node", "Nodes are [[node]] tables.", "Write each node as a [[node]] table."))
        raw_nodes = []
    if not isinstance(raw_edges, list) or not all(isinstance(e, dict) for e in raw_edges):
        say(problem("E_PARSE", "edge", "Edges are [[edge]] tables.", "Write each wire as an [[edge]] table."))
        raw_edges = []
    for n, raw in enumerate(raw_nodes, 1):
        nid, kind, w = raw.get("id"), raw.get("kind"), raw.get("with", {})
        at = nid if isinstance(nid, str) and nid else f"node {n}"
        for k in sorted(set(raw) - {"id", "kind", "with"}):
            say(problem("E_FIELD", f"{at}.{k}", f"A node has id, kind and with, not {k}.",
                        f"Move {k} into [node.with]." if k in {p.name for p in _ins(kind, catalog)} else
                        "Take it out."))
        if not isinstance(nid, str) or not ID.fullmatch(nid):
            say(problem("E_LITERAL", at, "A node's id is lowercase letters, digits and _." if nid is not None else
                        "A node needs an id.", "Give it an id like say or ask_2."))
            continue
        if not isinstance(kind, str):
            say(problem("E_UNKNOWN_KIND", nid, "A node needs a kind.", f"One of {', '.join(catalog)}."))
            continue
        if not isinstance(w, dict):
            say(problem("E_FIELD", f"{nid}.with", "A node's with is a table of its fields.",
                        "Write its fields under [node.with]."))
            w = {}
        r.graph["nodes"].append({"id": nid, "kind": kind, "with": w})
    for n, raw in enumerate(raw_edges, 1):
        frm, to = raw.get("from"), raw.get("to")
        for k in sorted(set(raw) - {"from", "to"}):
            say(problem("E_FIELD", f"edge {n}.{k}", f"An edge has from and to, not {k}.", "Take it out."))
        bad = [k for k, v in (("from", frm), ("to", to)) if not (isinstance(v, str) and PORT_AT.fullmatch(v))]
        if bad:
            say(problem("E_UNKNOWN_PORT", f"edge {n}", f"An edge's {' and '.join(bad)} is node.port.",
                        "Write it as node.port, like ask.choice."))
            continue
        r.graph["edges"].append([frm, to])
    return r


def _ins(kind, catalog) -> list[Port]:
    k = catalog.get(kind) if isinstance(kind, str) else None
    return k.ins if k else []


def _steps_of_file(data: dict, problems: list[dict]) -> dict:
    """A step list as the old file writes it ([trigger] with its kind, [[step]] with an id and one kind's table, `if`)
    as data for `expand`; what doesn't read so goes in `problems`."""
    say = problems.append
    name, on, run_as = _meta(data, {"name", "on", "trigger", "step"}, say)
    trig = data.get("trigger")
    if not isinstance(trig, dict):
        say(problem("E_NO_TRIGGER", "trigger", "A step list starts with a [trigger] table.",
                    "Add [trigger] with its kind."))
        trig = {}
    sl = {"name": name, "on": on, "run_as": run_as, "steps": [],
          "trigger": {"id": "t", "kind": trig.get("kind"), "with": {k: v for k, v in trig.items() if k != "kind"}}}
    raw = data.get("step", [])
    if not isinstance(raw, list) or not all(isinstance(s, dict) for s in raw):
        say(problem("E_PARSE", "step", "Steps are [[step]] tables.", "Write each step as a [[step]] table."))
        raw = []
    if not raw:
        say(problem("E_MISSING_INPUT", "step", "A step list has at least one [[step]].", "Add a [[step]]."))
    for n, s in enumerate(raw, 1):
        sid = s.get("id", f"step{n}")
        kinds = [k for k in s if k not in ("id", "if", "after")]
        if not isinstance(sid, str) or not ID.fullmatch(sid.replace("-", "_")):     # v1's ids could have a -
            say(problem("E_LITERAL", f"step {n}.id", "A step's id is lowercase letters, digits and _.",
                        "Give it an id like say or ask_2."))
            continue
        if len(kinds) != 1 or not isinstance(s[kinds[0]], dict):
            say(problem("E_UNKNOWN_KIND", f"step {n}", "A step is one kind, as a table of its fields: "
                                                       f"{', '.join(kinds) or 'none'} here.",
                        f"One of {', '.join(ACTIONS)}, like post = {{ text = \"…\" }}."))
            continue
        sl["steps"].append({"id": sid, "kind": kinds[0], "with": s[kinds[0]], "if": s.get("if", []),
                            "after": s.get("after")})
    return sl


def _from_steps(sl: dict, catalog: dict[str, Kind], r: Read) -> Read:
    r.name = sl["name"].strip() if isinstance(sl.get("name"), str) and sl["name"].strip() else None
    r.on = sl.get("on") is True
    r.run_as = sl.get("run_as")
    r.graph = expand(sl, catalog, r.problems)
    r.text = dump(r.name or "", r.on, r.graph, r.run_as) if r.name else ""
    return r


# ------------------------------------------------------------------------------------------- step lists


def _node_id(raw: str) -> str:
    return re.sub(r"[^a-z0-9_]", "_", raw.lower())[:64] or "step"


def expand(sl: dict, catalog: dict[str, Kind] = CATALOG, problems: list[dict] | None = None) -> dict:
    """A step list ({trigger: {id, kind, with}, steps: [{id, kind, with, if, after}]}) as a graph, by the spec's section
    7: the trigger a node, each step a node of its kind, joined in order from each one's main exit (done, answered;
    a wait's timed_out too, as v1 went on either way); `{{ steps.ask.choice }}` reads `{{ ask.choice }}` and
    `{{ event.memo }}` the trigger's port (`{{ t.memo }}`) or a field node on its event; a whole-value ref into a
    field that isn't text is a data wire, as the old `steps.<id>.post` in reply_to, thread and in are; and a step's
    `if` is an if node before it per condition, `true` on to the step and `false` to the step after it."""
    problems = problems if problems is not None else []
    trig = sl.get("trigger") or {}
    tid = _node_id(str(trig.get("id") or "t"))
    tkind = str(trig.get("kind") or "")
    tkind = tkind if tkind.startswith("trigger.") else f"trigger.{tkind}"
    nodes: list[dict] = [{"id": tid, "kind": tkind, "with": dict(trig.get("with") or {})}]
    fields: list[dict] = []                     # field nodes on the trigger's event, after it
    edges: list[list[str]] = []
    taken = {tid} | {_node_id(str(s.get("id") or f"step{n}")) for n, s in enumerate(sl.get("steps") or [], 1)}
    tports = {p.name: p.type for p in (catalog[tkind].outs if tkind in catalog else []) if not p.order}

    def fresh(base: str) -> str:
        nid, n = base, 2
        while nid in taken:
            nid, n = f"{base}_{n}", n + 1
        taken.add(nid)
        return nid

    def event_source(path: str) -> str:
        """`event.<path>` as an output: the trigger's own port, else a field node reading its event."""
        if path in tports and tports[path] not in ("record", "list"):
            return f"{tid}.{path}"
        got = next((f for f in fields if f["with"]["path"] == path), None)
        if got is None:
            got = {"id": fresh(_node_id(f"event_{path}")), "kind": "field", "with": {"path": path}}
            fields.append(got)
            edges.append([f"{tid}.event", f"{got['id']}.record"])
        return f"{got['id']}.value"

    def source(ref: str) -> str | None:
        """An old ref (steps.ask.choice, event.memo) or a node's (ask.choice) as the output it reads."""
        parts = ref.split(".")
        if parts[0] == "steps" and len(parts) == 3:
            return f"{_node_id(parts[1])}.{parts[2]}"
        if parts[0] == "event" and len(parts) >= 2:
            return event_source(".".join(parts[1:]))
        if len(parts) == 2 and parts[0] not in ("steps", "event"):
            return ref
        return None

    def rewrite(text: str) -> str:
        def one(m: re.Match) -> str:
            got = source(m.group(1))
            return "{{ " + got + " }}" if got else m.group(0)
        return TEMPLATE.sub(one, text)

    pending = [f"{tid}.fire"]
    steps = sl.get("steps") or []
    for n, s in enumerate(steps, 1):
        sid = _node_id(str(s.get("id") or f"step{n}"))
        kind = str(s.get("kind") or "")
        k = catalog.get(kind)
        types = {p.name: p.type for p in k.ins} if k else {}
        w: dict = {}
        data: list[list[str]] = []
        verbatim = {p.name for p in k.ins if p.verbatim} if k else set()
        for key, v in (s.get("with") or {}).items():
            key = RENAMED.get((kind, key), key)
            if key in verbatim:         # a run step's script, as written
                w[key] = v
                continue
            whole = TEMPLATE.fullmatch(v.strip()) if isinstance(v, str) else None
            bare = isinstance(v, str) and (kind, key) in POST_REF_FIELDS and re.fullmatch(r"steps\.\w+\.\w+", v)
            src = source(whole.group(1)) if whole else (source(v) if bare else None)
            if src and (bare or types.get(key, "text") != "text"):
                data.append([src, f"{sid}.{key}"])
            else:
                w[key] = rewrite(v) if isinstance(v, str) else v
        conds = s.get("if") or []
        if not isinstance(conds, list):
            conds = [conds]
        ifs, tested = [], []
        for c in conds:
            tests = [t for t in TESTS if t in c] if isinstance(c, dict) else []
            if len(tests) != 1 or set(c) - {"field", *TESTS} or not isinstance(c.get("field"), str):
                problems.append(problem("E_LITERAL", f"{sid}.if", "A condition is {field, and one test: is, is_not, "
                                                                  "has, exists, above or below}.",
                                        "Write it as { field = \"steps.ask.choice\", is = 1 }."))
                continue
            src = source(c["field"])
            if src is None:
                problems.append(problem("E_UNKNOWN_NODE", f"{sid}.if", f"{c['field']!r} names nothing to test: "
                                                                       "steps.<id>.<field> or event.<field>.",
                                        "Add it or fix the id."))
                continue
            nid = fresh(f"if_{sid}")
            ifs.append(nid)
            nodes.append({"id": nid, "kind": "if", "with": {"test": tests[0], "b": c[tests[0]]}})
            tested.append([src, f"{nid}.a"])
        nodes.append({"id": sid, "kind": kind, "with": w})
        first = f"{ifs[0] if ifs else sid}.in"
        after = s.get("after")
        if after and not PORT_AT.fullmatch(_after(after)):
            problems.append(problem("E_UNKNOWN_PORT", f"{sid}.after", f"after is an exit, node.port: not {after!r}.",
                                    "Write it as node.port, like real.true."))
            after = None
        for p in ([_after(after)] if after else pending):
            edges.append([p, first])
        for a, b in zip(ifs, [*ifs[1:], sid]):
            edges.append([f"{a}.true", f"{b}.in"])
        edges += tested + data
        pending = [f"{sid}.{x}" for x in _main_exits(kind, w, catalog)] + [f"{x}.false" for x in ifs]
    return {"nodes": [nodes[0], *fields, *nodes[1:]], "edges": edges}


def _after(after) -> str:
    return re.sub(r"^steps\.", "", str(after))


def _main_exits(kind: str, w: dict, catalog: dict[str, Kind]) -> list[str]:
    """Where a step list goes on from a step: its first run-order output but failed; a wait's timed_out too, and an
    ask's when it has minutes."""
    k = catalog.get(kind)
    if k is None:
        return ["done"]
    exits = [p.name for p in k.outs if p.order and p.name != "failed"]
    if kind == "wait" or (kind == "ask" and "minutes" in w):
        return exits[:2]
    return exits[:1]


# ------------------------------------------------------------------------------------------- chains, for v1's runner


@dataclass
class Chain:
    trigger: dict          # {kind: canary, …its fields}
    where: list[dict]
    steps: list[dict]      # {id, kind, args, when}, as v1's runner reads them


def chain(graph: dict, catalog: dict[str, Kind] = CATALOG) -> Chain | None:
    """The steps `graph` is when it's a chain of them, as `expand` makes one: one trigger; actions one after another,
    each from all of the one before's main exits (and an if's false); an action's conditions as if nodes before it;
    data only from the trigger, a field node on its event, or an earlier action. v1's runner (workflow_runs.py) runs
    those steps. None for anything else (a branch, a join, a loop): that's the graph runner's (FLOW-10)."""
    listed = graph.get("nodes") or []
    nodes = {n["id"]: n for n in listed}
    triggers = [n for n in listed if n["kind"].startswith("trigger.")]
    if len(nodes) != len(listed) or len(triggers) != 1 or any(n["kind"] not in catalog for n in listed):
        return None
    t = triggers[0]
    order_in: dict[str, set[str]] = {}
    data_in: dict[str, str] = {}
    for frm, to in graph.get("edges") or []:
        fn, fp = frm.split(".", 1)
        tn, tp = to.split(".", 1)
        if fn not in nodes or tn not in nodes:
            return None
        op = next((p for p in ports_of(nodes[fn], catalog).outs if p.name == fp), None)
        ip = next((p for p in ports_of(nodes[tn], catalog).ins if p.name == tp), None)
        if op is None or ip is None or op.order != ip.order:
            return None
        if op.order:
            if tp != "in":
                return None
            order_in.setdefault(tn, set()).add(frm)
        elif to in data_in:
            return None
        else:
            data_in[to] = frm
    fields = {}
    for n in listed:
        if n["kind"] == "field":
            w = n.get("with") or {}
            if set(w) != {"path"} or not isinstance(w["path"], str) or data_in.get(f"{n['id']}.record") != \
                    f"{t['id']}.event":
                return None
            fields[n["id"]] = w["path"]
        elif n["kind"] not in ACTIONS and n["kind"] != "if" and n is not t:
            return None
    done: list[str] = []

    def old(frm: str) -> str | None:
        """An output as v1 writes a ref to it."""
        fn, fp = frm.split(".", 1)
        if fn == t["id"]:
            p = next((x for x in catalog[t["kind"]].outs if x.name == fp), None)
            return f"event.{fp}" if p and p.type not in ("record", "list") and not p.order else None
        if fn in fields and fp == "value":
            return f"event.{fields[fn]}"
        return f"steps.{fn}.{fp}" if fn in done else None

    def back(text: str) -> str | None:
        bad = []

        def one(m: re.Match) -> str:
            got = old(m.group(1)) if REF.fullmatch(m.group(1)) else None
            if got is None:
                bad.append(m.group(1))
                return m.group(0)
            return "{{ " + got + " }}"
        out = TEMPLATE.sub(one, text)
        return None if bad else out

    used_data = {f"{f}.record" for f in fields}
    exits = {f"{t['id']}.fire"}
    steps = []
    while exits:
        nxt = [nid for nid in nodes if nid not in done and order_in.get(nid) == exits]
        if len(nxt) != 1:
            if not nxt:
                break
            return None
        x, when, falses = nodes[nxt[0]], [], []
        while x["kind"] == "if":
            w = x.get("with") or {}
            test, a = w.get("test", "is"), data_in.get(f"{x['id']}.a")
            ref = old(a) if a else None
            if set(w) - {"test", "b"} or "b" not in w or test not in TESTS or ref is None or \
                    f"{x['id']}.b" in data_in or f"{x['id']}.test" in data_in:
                return None
            used_data.add(f"{x['id']}.a")
            when.append({"field": ref, test: w["b"]})
            falses.append(f"{x['id']}.false")
            done.append(x["id"])
            after = [nid for nid in nodes if nid not in done and order_in.get(nid) == {f"{x['id']}.true"}]
            if len(after) != 1:
                return None
            x = nodes[after[0]]
        if x["kind"] not in ACTIONS:
            return None
        k, w = catalog[x["kind"]], x.get("with") or {}
        if x["kind"] == "ask" and ("minutes" in w or f"{x['id']}.minutes" in data_in):
            return None             # v1's asks don't time out
        args = {}
        for key, v in w.items():
            v = back(v) if isinstance(v, str) else v
            if v is None:
                return None
            args[key] = v
        for p in k.ins:
            to = f"{x['id']}.{p.name}"
            if to not in data_in:
                continue
            ref = old(data_in[to])
            if ref is None or p.name in w:
                return None
            if (x["kind"], p.name) in POST_REF_FIELDS:
                if not ref.startswith("steps."):
                    return None
                args[p.name] = ref
            elif p.type == "text":
                args[p.name] = "{{ " + ref + " }}"
            else:
                return None
            used_data.add(to)
        for (kind, was), now in RENAMED.items():
            if x["kind"] == kind and now in args:
                args[was] = args.pop(now)
        steps.append({"id": x["id"], "kind": x["kind"], "args": args, "when": when})
        done.append(x["id"])
        exits = {f"{x['id']}.{e}" for e in _main_exits(x["kind"], w, catalog)} | set(falses)
    if set(done) | set(fields) | {t["id"]} != set(nodes) or used_data != set(data_in):
        return None
    tw = dict(t.get("with") or {})
    where = tw.pop("where", [])
    return Chain(trigger={"kind": t["kind"].removeprefix("trigger."), **tw}, where=where, steps=steps)


def converted(text: str, catalog: dict[str, Kind] = CATALOG) -> str | None:
    """A step list's file as the graph file it expands to, when that graph has no errors and reads back as the very
    same trigger and steps (workflows.convert_stored's check); None for a graph file, or one that doesn't."""
    r = read(text, catalog)
    c = chain(r.graph, catalog) if r.steps and not r.errors else None
    if c is None:
        return None
    sl = _steps_of_file(tomllib.loads(text), [])

    def spaced(args: dict) -> dict:        # {{event.memo}} and {{ event.memo }} are the same ref
        return {k: TEMPLATE.sub(lambda m: "{{ " + m.group(1) + " }}", v) if isinstance(v, str) else v
                for k, v in args.items()}
    want = [{"id": st["id"], "kind": st["kind"], "args": spaced(st["with"]), "when": st["if"] or []}
            for st in sl["steps"]]
    fields = {k: v for k, v in sl["trigger"]["with"].items() if k != "where"}
    if [{**st, "args": spaced(st["args"])} for st in c.steps] != want or \
            c.trigger != {"kind": sl["trigger"]["kind"], **fields} or c.where != sl["trigger"]["with"].get("where", []):
        return None
    return r.text


# ------------------------------------------------------------------------------------------- writing a file


def _toml(v) -> str:
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, int):
        return str(v)
    if isinstance(v, float):
        if math.isnan(v):
            return "nan"
        if math.isinf(v):
            return "inf" if v > 0 else "-inf"
        return repr(v)
    if isinstance(v, str):
        return json.dumps(v, ensure_ascii=False).replace("\x7f", "\\u007f")
    if isinstance(v, list):
        return "[" + ", ".join(_toml(x) for x in v if x is not None) + "]"
    if isinstance(v, dict):
        inner = ", ".join(f"{_key(k)} = {_toml(x)}" for k, x in v.items() if x is not None)
        return "{ " + inner + " }" if inner else "{}"
    raise ValueError(f"{type(v).__name__} isn't a TOML value")


def _key(k: str) -> str:
    return k if re.fullmatch(r"[A-Za-z0-9_-]+", k) else json.dumps(k, ensure_ascii=False)


def dump(name: str, on: bool, graph: dict, run_as: str | None = None) -> str:
    """`graph` as a graph file (section 8): name, on and run_as (when it has one), each [[node]] with its [node.with],
    each [[edge]]."""
    lines = [f"name = {_toml(name)}", f"on = {_toml(on)}", *([f"run_as = {_toml(run_as)}"] if run_as else []), ""]
    for n in graph.get("nodes") or []:
        lines += ["[[node]]", f"id = {_toml(n['id'])}", f"kind = {_toml(n['kind'])}"]
        w = {k: v for k, v in (n.get("with") or {}).items() if v is not None}
        if w:
            lines.append("[node.with]")
            lines += [f"{_key(k)} = {_toml(v)}" for k, v in w.items()]
        lines.append("")
    for frm, to in graph.get("edges") or []:
        lines += ["[[edge]]", f"from = {_toml(frm)}", f"to = {_toml(to)}"]
    return "\n".join(lines).rstrip("\n") + "\n"


def _example(kind: str, catalog: dict[str, Kind]) -> dict:
    """A small graph that uses `kind` (its node's literals are the catalog's example): what the schema shows."""
    w = catalog[kind].example
    canary, say = ("t", "trigger.canary", {}), ("say", "post", {"channel": "ch_101", "text": "Decoy {{ t.memo }}"})
    hook, sev = ("t", "trigger.webhook", {}), ("sev", "field", {"path": "severity"})
    schedule = ("t", "trigger.schedule", {"cron": "0 9 * * 1-5"})

    def g(nodes, edges) -> dict:
        return {"nodes": [{"id": i, "kind": k, "with": dict(x)} for i, k, x in nodes], "edges": edges}
    if kind.startswith("trigger."):
        if kind == "trigger.canary":
            return g([("t", kind, w), say], [["t.fire", "say.in"]])
        if kind == "trigger.schedule":
            return g([("t", kind, w), ("say", "post", {"channel": "ch_102", "text": "Morning: {{ t.at }}"})],
                     [["t.fire", "say.in"]])
        if kind == "trigger.manual":
            return g([("t", kind, w), ("say", "post", {"channel": "ch_102", "text": "{{ t.by }} started it: {{ t.sha }}"})],
                     [["t.fire", "say.in"]])
        return g([("t", kind, w), ("title", "field", {"path": "title"}),
                  ("say", "post", {"channel": "ch_102", "text": "Came: {{ title.value }}"})],
                 [["t.fire", "say.in"], ["t.event", "title.record"]])
    if kind in ("post", "wake", "panel", "needs_you"):
        return g([canary, (kind, kind, w)], [["t.fire", f"{kind}.in"]])
    if kind == "ask":
        return g([canary, ("ask", kind, w), ("real", "if", {"test": "is", "b": 1}),
                  ("rotate", "needs_you", {"person": "james", "title": "Rotate the keys"}),
                  ("nobody", "post", {"channel": "ch_101", "text": "No answer about {{ t.memo }}"})],
                 [["t.fire", "ask.in"], ["ask.answered", "real.in"], ["ask.choice", "real.a"],
                  ["real.true", "rotate.in"], ["ask.timed_out", "nobody.in"]])
    if kind == "wait":
        return g([canary, ("wait", kind, w), ("again", "post", {"channel": "ch_101", "text": "Still {{ t.memo }}"})],
                 [["t.fire", "wait.in"], ["wait.done", "again.in"]])
    if kind in ("if", "stop"):
        return g([hook, sev, ("high", "if", {"test": "is", "b": "high"}),
                  ("stop", "stop", catalog["stop"].example | {"why": "not high"}),
                  ("page", "wake", {"agent": "oncall", "instructions": "Handle it."})],
                 [["t.fire", "high.in"], ["t.event", "sev.record"], ["sev.value", "high.a"], ["high.true", "page.in"],
                  ["high.false", "stop.in"]])
    if kind == "join":
        return g([hook, ("x", "wake", {"agent": "reviewer", "instructions": "Review it."}),
                  ("y", "wake", {"agent": "security", "instructions": "Check it."}), ("join", kind, w),
                  ("say", "post", {"channel": "ch_102"})],
                 [["t.fire", "x.in"], ["t.fire", "y.in"], ["x.done", "join.a"], ["y.done", "join.b"],
                  ["x.post", "join.x"], ["y.post", "join.y"], ["join.done", "say.in"], ["join.merged", "say.text"]])
    if kind in ("foreach", "const"):
        return g([schedule, ("tasks", "const", {"value": ["MB-1", "MB-2"], "type": "list"}), ("foreach", "foreach", {}),
                  ("nudge", "post", {"channel": "ch_103", "text": "{{ foreach.index }}: {{ foreach.item }}"}),
                  ("done", "post", {"channel": "ch_103", "text": "Nudged them all."})],
                 [["t.fire", "foreach.in"], ["tasks.value", "foreach.list"], ["foreach.each", "nudge.in"],
                  ["nudge.done", "foreach.next"], ["foreach.finished", "done.in"]])
    if kind == "call":
        return g([schedule, ("call", kind, w), ("foreach", "foreach", {}),
                  ("nudge", "post", {"channel": "ch_101", "text": "New: {{ foreach.item }}"})],
                 [["t.fire", "call.in"], ["call.done", "foreach.in"], ["call.items", "foreach.list"],
                  ["foreach.each", "nudge.in"], ["nudge.done", "foreach.next"]])
    if kind == "run":
        return g([schedule, ("refresh", kind, w), ("say", "post", {"channel": "ch_104", "text": "{{ refresh.days }} days"}),
                  ("oops", "post", {"channel": "ch_104", "text": "The refresh failed: {{ refresh.why }}"})],
                 [["t.fire", "refresh.in"], ["refresh.done", "say.in"], ["refresh.failed", "oops.in"]])
    if kind == "field":
        return g([hook, ("field", kind, w), ("say", "post", {"channel": "ch_102", "text": "PR: {{ field.value }}"})],
                 [["t.fire", "say.in"], ["t.event", "field.record"]])
    return g([canary, ("template", kind, {"text": "Decoy {memo}, from {ip}"}),
              ("say", "post", {"channel": "ch_101"})],
             [["t.fire", "say.in"], ["t.memo", "template.memo"], ["t.src_ip", "template.ip"],
              ["template.text", "say.text"]])


def example(kind: str, catalog: dict[str, Kind] = CATALOG) -> str:
    """The schema's example for `kind`: a small graph file that uses it, which validates and dry-runs (a run step's
    as a robot's, release's: FLOW-37)."""
    return dump(f"Example: {kind}", False, _example(kind, catalog), "release" if kind == "run" else None)
