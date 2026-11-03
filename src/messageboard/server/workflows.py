"""Workflows (docs/dev/workflows.md; MB-599, MB-604): a trigger, then what it runs, kept in core as one TOML file each
and run by core. James chose them as the trigger engine, #security thread 18010 [18205].

This module is the file: what a workflow says, checked as a whole (`parse`), and what the editor reads to build one
(`SCHEMA`). Since FLOW-9 a file is a graph (docs/dev/workflow-graph.md; workflow_graph.py reads and checks it): a step
list is expanded to one, and only graph files are kept. Every problem has its code, where it is (`ask.options`) and
how to fix it, so the apps and the CLI show them all at once, as a project's file does.
"""

from __future__ import annotations

import base64
import hashlib
import hmac
import json
import re
import secrets
import time
import zoneinfo
from dataclasses import dataclass, field

from cryptography.hazmat.primitives.ciphers.aead import AESGCM

from . import db, names
from . import workflow_graph as graph

MAX_BYTES = graph.MAX_BYTES              # a workflow's file
MAX_STEPS = graph.MAX_NODES              # a graph's nodes
MAX_TEXT = graph.MAX_TEXT                # a post's text, an agent's instructions, an ask's question
MAX_OPTIONS = graph.MAX_OPTIONS
MAX_WAIT_MINUTES = graph.MAX_WAIT_MINUTES   # a wait, at most a week
NAME = re.compile(r"[a-z][a-z0-9-]{0,47}")   # a workflow's name: its id in routes (canary, ci-failed)
KEEP_EVENTS = 50                         # what each trigger saw lately, matched or not
EVENT_DAYS = 7
RUNS_PER_MINUTE = 5                      # more than this a minute are counted, and the next run says how many
MAX_EVENT = 64 * 1024                    # a webhook's body
SIGNED_WITHIN = 300                      # a Stripe signature's timestamp, at most this many seconds from now
FIELD = re.compile(r"(event|steps)(\.[A-Za-z0-9_]+){1,8}")
TEMPLATE = re.compile(r"\{\{\s*([^{}]*?)\s*\}\}")
TESTS = graph.TESTS

# what starts a run, and its own fields (a webhook's, canary's or event's payload is `event`)
TRIGGERS: dict[str, dict] = {
    "webhook": {"fields": {"verify": "secret-url | hmac-sha256 | github | stripe: how a delivery's signed: with the "
                                     "sender's own key where a person has given it (PUT …/sender-key: Stripe's "
                                     "whsec_…), else the workflow's secret (POST …/secret shows it once)",
                           "header": "hmac-sha256: the header the signature comes in"},
                "gives": ["event (the request's JSON body)"]},
    "canary": {"fields": {}, "gives": ["event.memo", "event.src_ip", "event.time", "event.channel",
                                       "event.token_type", "event.manage_url", "event.additional_data"]},
    "schedule": {"fields": {"cron": "five fields: minute hour day month weekday", "zone": "an IANA time zone"},
                 "gives": ["event.at"]},
    "event": {"fields": {"event": "one of the board's events"}, "gives": ["event (the event, as the apps get it)"]},
    "manual": {"fields": {"inputs": "what it's started with: [{name, type = text | number | bool, required, help}]",
                          "starters": "who may start it (handles), besides the workspace's owners and admins"},
               "gives": ["by (who started it)", "each input by its name", "event (the inputs, and by)"]},
}
VERIFY = graph.VERIFY
BOARD_EVENTS = graph.BOARD_EVENTS

# each kind of step: its fields (required with a *), and what it gives the steps after it
STEPS: dict[str, dict] = {
    "post": {"fields": {"channel": "ch_N, or @handle for the workflow's DM with them",
                        "thread": "steps.<id>.post: in that post's thread",
                        "reply_to": "steps.<id>.post: a reply to that post", "text*": "the post, Markdown"},
             "gives": ["post"]},
    "wake": {"fields": {"agent*": "a handle", "instructions*": "what it's to do; the event goes in as data",
                        "thread": "steps.<id>.post: in that post's thread, else in the DM with it"},
             "gives": ["run", "post"]},
    "panel": {"fields": {"person*": "a handle", "device": "which of their devices (default: the one open now)",
                         "thread": "steps.<id>.post: its thread", "project": "a project's key",
                         "page": "an https link", "extension": "an extension's pane: its id",
                         "pane": "which of its panes", "instructions": "shown on top of the pane"},
              "gives": ["pane"]},
    "needs_you": {"fields": {"person*": "a handle", "title*": "what's waiting on them", "text": "more"},
                  "gives": []},
    "ask": {"fields": {"person*": "a handle", "text*": "the question", "options*": "2 to 6 answers",
                       "thread": "steps.<id>.post: asked in its thread, else in the DM with them"},
            "gives": ["choice", "answer", "by", "post"]},
    "wait": {"fields": {"for*": "reply | time", "in": "reply: steps.<id>.post", "from": "reply: a handle",
                        "minutes": "time: how long; reply: how long at most"},
             "gives": ["timed_out", "post"]},
    "stop": {"fields": {"as": "done | failed", "why": "a line"}, "gives": []},
}
SCHEMA = {"triggers": TRIGGERS, "steps": STEPS, "tests": list(TESTS), "board_events": list(BOARD_EVENTS)}


@dataclass
class Step:
    id: str
    kind: str
    args: dict
    when: list[dict] = field(default_factory=list)       # `if`: all must hold


@dataclass
class Workflow:
    name: str
    on: bool
    trigger: dict
    where: list[dict]
    steps: list[Step]                                    # what v1's runner runs: the graph's chain of steps
    graph: dict = field(default_factory=lambda: {"nodes": [], "edges": []})
    chain: bool = True                                   # the graph is a chain of steps (workflow_graph.chain)
    warnings: list[dict] = field(default_factory=list)
    text: str = ""                                       # the graph file it's kept as
    run_as: str | None = None                            # the robot its runs act as (FLOW-29), a bare handle


class Problems(Exception):
    """A file that isn't a workflow: every problem, each with its code, where it is, and how to fix it."""

    def __init__(self, problems: list[dict]):
        super().__init__("; ".join(f"{p['at']}: {p['message']}" if p.get("at") else p["message"] for p in problems))
        self.problems = problems


def parse(text: str, *, sent: bool = False) -> Workflow:
    """The workflow `text` says, checked whole: Problems with all of them, warnings too, when any is an error. A kept
    file is a graph; one `sent` to be saved or tried may be a step list too, expanded to one (workflow_graph.read).
    Its steps are the graph's chain, for v1's runner; a graph that isn't one (`chain` false) has none."""
    r = graph.read(text)
    if r.steps and not sent:
        raise Problems([graph.problem("E_PARSE", "", "A kept workflow file is a graph ([[node]]s and [[edge]]s), not "
                                                     "a step list.", "Save it again: a step list sent to be saved is "
                                                                     "kept as the graph it expands to.")])
    if r.errors:
        raise Problems(r.problems)
    trig = next(n for n in r.graph["nodes"] if n["kind"].startswith("trigger."))
    fields = dict(trig.get("with") or {})
    where = fields.pop("where", [])
    c = graph.chain(r.graph)
    return Workflow(name=r.name, on=r.on, trigger={"kind": trig["kind"].removeprefix("trigger."), **fields},
                    where=where, steps=[Step(s["id"], s["kind"], s["args"], s["when"]) for s in c.steps] if c else [],
                    graph=r.graph, chain=c is not None, warnings=r.warnings, text=r.text, run_as=r.run_as)


def _conditions(raw, at: str, say, steps_before: list[Step] | None) -> list[dict]:
    """A list of {field, <test>: value}, all of which must hold: checked, as given."""
    if not isinstance(raw, list) or not all(isinstance(c, dict) for c in raw):
        say(at, "a list of conditions: {field, is | is_not | has | exists | above | below}")
        return []
    for n, c in enumerate(raw, 1):
        tests = [k for k in c if k in TESTS]
        extra = sorted(set(c) - {"field"} - set(TESTS))
        if extra or len(tests) != 1 or not isinstance(c.get("field"), str):
            say(f"{at}[{n}]", "{field, and one test: is, is_not, has, exists, above or below}")
            continue
        test, value = tests[0], c[tests[0]]
        why = _ref_problem(c["field"], steps_before or [], events_only=steps_before is None)
        if why is not None:
            say(f"{at}[{n}].field", why)
        if test == "exists" and not isinstance(value, bool):
            say(f"{at}[{n}].exists", "true or false")
        if test in ("above", "below") and (type(value) not in (int, float)):
            say(f"{at}[{n}].{test}", "a number")
        if test in ("is", "is_not", "has") and not isinstance(value, (str, int, float, bool)):
            say(f"{at}[{n}].{test}", "text, a number or true/false")
    return raw


def _ref_problem(ref: str, before: list[Step], *, want: str | None = None, events_only: bool = False) -> str | None:
    """Why `ref` (`event.memo`, `steps.ask.choice`) can't be read here, or None."""
    if not FIELD.fullmatch(ref):
        return f"{ref!r}: event.<field> or steps.<id>.<field>"
    parts = ref.split(".")
    if parts[0] == "event":
        return None if want is None else f"{ref!r}: steps.<id>.{want}"
    if events_only:
        return f"{ref!r}: a trigger's conditions read the event only"
    if len(parts) != 3:
        return f"{ref!r}: steps.<id>.<field>"
    step = next((b for b in before if b.id == parts[1]), None)
    if step is None:
        return f"{ref!r}: no earlier step {parts[1]!r}"
    gives = STEPS[step.kind]["gives"]
    if parts[2] not in gives or (want is not None and parts[2] != want):
        return f"{ref!r}: a {step.kind} step gives {', '.join(gives) or 'nothing'}"
    return None


def _zone_ok(zone) -> bool:
    if not isinstance(zone, str):
        return False
    try:
        zoneinfo.ZoneInfo(zone)
        return True
    except (zoneinfo.ZoneInfoNotFoundError, ValueError):
        return False


CRON_RANGES = ((0, 59), (0, 23), (1, 31), (1, 12), (0, 7))   # minute hour day month weekday (0 and 7: Sunday)


def cron_problem(cron) -> str | None:
    """Why `cron` isn't five fields of numbers, *, lists, ranges and steps, or None."""
    if not isinstance(cron, str) or len(cron.split()) != 5:
        return "five fields: minute hour day month weekday, like 0 8 * * 1-5"
    for part, (lo, hi), name in zip(cron.split(), CRON_RANGES, ("minute", "hour", "day", "month", "weekday")):
        if cron_values(part, lo, hi) is None:
            return f"{name}: {part!r} isn't {lo}–{hi}, *, a list, a range or a step"
    return None


def cron_values(part: str, lo: int, hi: int) -> set[int] | None:
    """The values one cron field stands for, or None when it isn't one."""
    out: set[int] = set()
    for piece in part.split(","):
        base, _, step = piece.partition("/")
        if step and not (step.isdigit() and int(step) > 0):
            return None
        if base == "*":
            a, b = lo, hi
        elif "-" in base:
            a_s, _, b_s = base.partition("-")
            if not (a_s.isdigit() and b_s.isdigit()):
                return None
            a, b = int(a_s), int(b_s)
        elif base.isdigit():
            a = b = int(base)
            if step:
                b = hi
        else:
            return None
        if not lo <= a <= b <= hi:
            return None
        out.update(range(a, b + 1, int(step) if step else 1))
    return out


# ------------------------------------------------------------------------------------------- the store


class Stale(Exception):
    """A save made from an older revision than the one kept (409)."""

    def __init__(self, revision: int):
        super().__init__(f"the workflow has changed since revision {revision - 1 if revision else 0}: read it again")
        self.revision = revision


def get(conn, workspace_id: int, name: str):
    return conn.execute("SELECT * FROM workflows WHERE workspace_id = ? AND name = ?", (workspace_id, name)).fetchone()


def robot(conn, workspace_id: int, handle: str):
    """The members row of robot @`handle` in this workspace, an extension's own account (EXT-83) or one of the
    workspace's own an owner made (FLOW-37: robots.workspace_robot), neither holding a token; or None: never a person,
    an agent, core's @board or @github, or a machine's node."""
    return conn.execute(f"""SELECT m.*, {names.member_machines('m')} FROM members m JOIN workspace_members w ON w.member_id = m.id
                           WHERE m.handle = ? AND m.kind = 'robot'
                             AND (m.extension IS NOT NULL OR m.robot_by IS NOT NULL)
                             AND w.workspace_id = ?""", (handle.removeprefix("@").lower(), workspace_id)).fetchone()


def owner(conn, workspace_id: int, member_id: int) -> bool:
    """Whether `member_id` is a person who owns this workspace: who may change who a workflow runs as (FLOW-29)."""
    return conn.execute("""SELECT 1 FROM workspace_members w JOIN members m ON m.id = w.member_id
                           WHERE w.workspace_id = ? AND w.member_id = ? AND w.role = 'owner' AND m.kind = 'human'""",
                        (workspace_id, member_id)).fetchone() is not None


def run_as_now(conn, row) -> str | None:
    """Who workflow `row` runs as now (FLOW-29): the robot the revision that runs names (live_text), or (off) the one
    the newest revision an owner saved names, so no one else's draft changes who it would run as (boardsmith, FLOW-37
    [24674]); None for whoever switches it on, or for one no owner has saved."""
    if row is None:
        return None
    if row["enabled"]:
        text = live_text(conn, row)
    else:
        kept = conn.execute("""SELECT r.text FROM workflow_revisions r
                               JOIN workspace_members w ON w.member_id = r.saved_by AND w.workspace_id = ?
                               JOIN members m ON m.id = r.saved_by
                               WHERE r.workflow_id = ? AND w.role = 'owner' AND m.kind = 'human'
                               ORDER BY r.revision DESC LIMIT 1""", (row["workspace_id"], row["id"])).fetchone()
        if kept is None:
            return None
        text = kept[0]
    try:
        return parse(text).run_as
    except Problems:
        return None


def _run_as_change(name: str, was: str | None, now: str | None) -> str:
    said = lambda h: f"as @{h}" if h else "as whoever switches it on"    # noqa: E731
    return (f"only the workspace's owners change who {name} runs as: it runs {said(was)}, and this would run it "
            f"{said(now)}")


def title(row) -> str:
    """What a workflow's file calls it (its `name`), or its own name when the file no longer parses (as /v1's)."""
    try:
        return parse(row["text"]).name
    except Problems:
        return row["name"]


def listed(conn, workspace_id: int, archived: bool = False) -> list:
    """The workspace's workflows by name: those that aren't archived, or (`archived`) those that are."""
    return conn.execute(f"""SELECT * FROM workflows WHERE workspace_id = ? AND archived_at IS {'NOT ' if archived else ''}NULL
                            ORDER BY name""", (workspace_id,)).fetchall()


def save(conn, workspace_id: int, name: str, text: str, *, member_id: int, person: bool,
         revision: int | None = None) -> dict:
    """Inside the caller's transaction: `text` as workflow `name`'s next revision, checked whole (Problems): a graph
    file kept as written, a step list as the graph file it expands to, so only graphs are kept. With
    `revision`, refused (Stale) when it isn't the one kept. Only a person's save switches it on or off, and with `on =
    true` it then runs that revision as them (live_revision, enabled_by). An agent's save is a draft: it switches
    nothing, and a workflow that's on keeps running the revision a person saved, so an agent (one a webhook's text
    talked into it, say) can't change or stop it. The person it runs as is told there's a draft (docs/dev/workflows.md;
    patchbay's review, #security 18010 [18471]). Its `run_as` must name an extension's robot here (Problems), and only
    the workspace's owners save one that puts it live (a person's with `on = true`) changing it from who it runs as
    now, or with it at all (NotOwner; FLOW-29). Anyone else's with a new `run_as` is a draft, or a person's saved
    off: either way switch() needs an owner to put a robot's steps live (boardsmith, FLOW-37 [24674]). `run_as` in
    what's returned is (before, after) when an owner's save changed it, for the audit."""
    w = parse(text, sent=True)
    text = w.text
    row = get(conn, workspace_id, name)
    if row is not None and row["archived_at"] is not None:
        raise Refused(f"{name} is archived: restore it first")
    if revision is not None and (row["revision"] if row else 0) != revision:
        raise Stale(row["revision"] if row else 0)
    if w.run_as and robot(conn, workspace_id, w.run_as) is None:
        raise Problems([graph.problem("E_RUN_AS", "run_as", f"@{w.run_as} isn't a robot in this workspace.",
                                      "Name an extension's robot (its id, like release) or one an owner made for "
                                      "the workspace (pointman members create --kind robot), or take run_as out.")])
    was = run_as_now(conn, row)
    mine = owner(conn, workspace_id, member_id)
    if person and w.on and not mine:            # it would go live as this revision says
        if w.run_as != was:
            raise NotOwner(_run_as_change(name, was, w.run_as))
        if w.run_as:
            # its steps would go live as the robot's: an owner's to save so, as they are to switch on (switch())
            raise NotOwner(f"only the workspace's owners put steps live that run as @{w.run_as}: save it off, or ask "
                           f"an owner to save this revision of {name}")
    now = db.now()
    rev = row["revision"] + 1 if row else 1
    if row is None:
        wid = conn.execute("""INSERT INTO workflows (workspace_id, name, text, revision, enabled, made_by, created_at,
                                                     updated_at) VALUES (?, ?, ?, 1, 0, ?, ?, ?) RETURNING id""",
                           (workspace_id, name, text, member_id, now, now)).fetchone()[0]
    else:
        wid = row["id"]
        conn.execute("UPDATE workflows SET text = ?, revision = ?, updated_at = ? WHERE id = ?", (text, rev, now, wid))
    conn.execute("INSERT INTO workflow_revisions (workflow_id, revision, text, saved_by, saved_at) VALUES (?, ?, ?, ?, ?)",
                 (wid, rev, text, member_id, now))
    if person:
        on = bool(w.on)
        if row is not None:
            from . import needs
            needs.clear(conn, workspace_id, f"workflows/{name}/draft", "workflows")
            if row["enabled"]:
                _tell_switched(conn, row, member_id, f"revision {rev} on" if on else "off", on=on)
        conn.execute("""UPDATE workflows SET enabled = ?, enabled_by = ?, live_revision = ?, failures = 0
                        WHERE id = ?""", (on, member_id if on else None, rev if on else None, wid))
        return {"id": wid, "revision": rev, "on": on, "draft": False, "live": rev if on else None,
                "warnings": w.warnings, "run_as": (was, w.run_as) if mine and w.run_as != was else None}
    on = bool(row and row["enabled"])
    person_row = board_person(conn, row["enabled_by"]) if on else None
    if person_row:
        from . import needs
        needs.put_one(conn, workspace_id, "workflows", {
            "id": f"workflows/{name}/draft", "state": "blocked", "kind": "decision", "app": "workflows",
            "title": f"Workflow {name}: an agent's draft to look at",
            "msg": f"Revision {rev} is a draft; revision {row['live_revision']} still runs. Save the draft to run it.",
            "for": [person_row["handle"]]}, "workflows")
    return {"id": wid, "revision": rev, "on": on, "draft": True, "live": row["live_revision"] if on else None,
            "warnings": w.warnings, "run_as": None}


class Rejected(Exception):
    """A revision that isn't a draft to turn down (409): not the newest, or the one that runs."""


def reject(conn, workspace_id: int, name: str, revision: int, *, member_id: int, why: str | None = None) -> dict:
    """Inside the caller's transaction: a person turns down an agent's draft, the newest revision `revision`. It stays
    a revision but no longer waits (rejected_revision), the Needs you card about it clears, and the agent that saved it
    is told in @board's DM with it. Refused (Rejected) when it's not the newest, or it's the one that runs."""
    from . import board, needs
    from .thread_status import board_member

    row = get(conn, workspace_id, name)
    if row is None or row["revision"] != revision:
        raise Rejected(f"revision {revision} isn't the newest: {row['revision'] if row else 0} is; read it again")
    if row["enabled"] and row["live_revision"] == revision:
        raise Rejected(f"revision {revision} is the one that runs, not a draft")
    saver = conn.execute("""SELECT m.* FROM workflow_revisions r JOIN members m ON m.id = r.saved_by
                            WHERE r.workflow_id = ? AND r.revision = ?""", (row["id"], revision)).fetchone()
    if saver is None or saver["kind"] != "agent":
        raise Rejected(f"revision {revision} is a person's save, not an agent's draft")
    if row["rejected_revision"] == revision:
        return {"revision": revision}            # turned down already
    conn.execute("UPDATE workflows SET rejected_revision = ?, updated_at = ? WHERE id = ?",
                 (revision, db.now(), row["id"]))
    needs.clear(conn, workspace_id, f"workflows/{name}/draft", "workflows")
    quiet = lambda t: str(t).replace("@", "@\u2060")       # noqa: E731 - only the agent is mentioned
    runs = f"revision {row['live_revision']} still runs" if row["enabled"] and row["live_revision"] else "it's off"
    me = board_member(conn)
    board.post(conn, board.open_dm(conn, workspace_id, [me, saver["id"]]), me,
               f"@{saver['handle']} {quiet('@' + board.member(conn, member_id)['handle'])} turned down your draft of "
               f"workflow {name} (revision {revision}); {runs}." + (f" Why: {quiet(why)}" if why else ""),
               meta={"workflow_rejected": {"workflow": row["id"], "revision": revision}})
    return {"revision": revision}


def convert_stored(conn) -> int:
    """Once, in the release that brings graphs (docs/dev/workflow-graph.md, section 7; FLOW-9): every kept file still
    written as a step list, the newest and each revision, rewritten in place as the graph file it expands to, its
    full-line comments kept at the top. Only the text changes: revision numbers, who saved each, who switched it on
    and which revision runs stay as they were. From then on core reads graph files only (a step list is an input,
    expanded before it's kept). Each should read back as the very same steps, so v1's runner runs it as before (a run
    in flight reads its revision again at each step); one that doesn't is still rewritten and logged, and one that
    isn't TOML at all is left and logged. Runs at every start, and finds nothing after the first. How many it
    rewrote."""
    import logging

    say = logging.getLogger(__name__).warning
    done = 0
    for table, key in (("workflows", ("id",)), ("workflow_revisions", ("workflow_id", "revision"))):
        rows = conn.execute(f"SELECT {', '.join(key)}, text FROM {table} WHERE text NOT LIKE '%[[node]]%'").fetchall()
        for row in rows:
            which = [row[k] for k in key]
            new = graph.converted(row["text"])
            if new is None:
                r = graph.read(row["text"])
                if not (r.steps and r.text):
                    say("workflow file %s %s isn't a step list core can read: left as it is", table, which)
                    continue
                say("workflow file %s %s doesn't read back as the same steps; kept as its graph: %s", table, which,
                    "; ".join(f"{p['at']}: {p['message']}" for p in r.errors) or "a different chain")
                new = r.text
            conn.execute(f"UPDATE {table} SET text = ? WHERE {' AND '.join(f'{k} = ?' for k in key)}", (new, *which))
            done += 1
    return done


def live_text(conn, row) -> str:
    """The text that runs: the revision a person switched on, else (off) the newest, as the editor shows it."""
    if row["enabled"] and row["live_revision"]:
        got = conn.execute("SELECT text FROM workflow_revisions WHERE workflow_id = ? AND revision = ?",
                           (row["id"], row["live_revision"])).fetchone()
        if got:
            return got[0]
    return row["text"]


def remove(conn, workspace_id: int, name: str) -> bool:
    return conn.execute("DELETE FROM workflows WHERE workspace_id = ? AND name = ?", (workspace_id, name)).rowcount > 0


def secret_of(row, derive) -> str | None:
    """Its webhook's secret: derived from core's own key (`derive`, ctx.derive) and its salt, never stored, so core can
    check a signature made with it; None until one's been made."""
    if not row["secret_salt"]:
        return None
    raw = derive(f"workflow:{row['id']}:{row['secret_salt']}")
    return base64.urlsafe_b64encode(raw).decode().rstrip("=")[:32]


def new_secret(conn, row, derive, *, first: bool = False) -> str | None:
    """A new secret for its webhook: the old one stops working. Shown once. `first`: only if it has none yet (an
    agent's), first come; None if another got there first."""
    salt = secrets.token_hex(8)
    done = conn.execute(f"""UPDATE workflows SET secret_salt = ?, updated_at = ? WHERE id = ?
                            {'AND secret_salt IS NULL' if first else ''}""", (salt, db.now(), row["id"])).rowcount
    return secret_of({"id": row["id"], "secret_salt": salt}, derive) if done else None


def secret_ok(row, secret: str, derive) -> bool:
    want = secret_of(row, derive)
    return want is not None and hmac.compare_digest(want, secret)


def _sender_cipher(row, derive) -> AESGCM:
    return AESGCM(derive(f"workflow-sender-key:{row['id']}"))


def set_sender_key(conn, row, key: str | None, derive) -> None:
    """The sender's own signing key for its webhook (Stripe makes each endpoint's `whsec_…`, so it can't be ours),
    kept encrypted with a key of core's own; None takes it away. A person's to set; never shown again."""
    sealed = None
    if key:
        nonce = secrets.token_bytes(12)
        sealed = base64.b64encode(nonce + _sender_cipher(row, derive).encrypt(nonce, key.encode(), None)).decode()
    conn.execute("UPDATE workflows SET sender_key = ?, updated_at = ? WHERE id = ?", (sealed, db.now(), row["id"]))


def sender_key(row, derive) -> str | None:
    if not row["sender_key"]:
        return None
    raw = base64.b64decode(row["sender_key"])
    return _sender_cipher(row, derive).decrypt(raw[:12], raw[12:], None).decode()


def signed_ok(trigger: dict, key: str, body: bytes, headers, *, now: float | None = None) -> bool:
    """Whether a webhook's body is signed as its trigger's `verify` says, with `key`: the sender's own where a person
    gave it (sender_key), else the workflow's secret. The secret address itself is checked first, for every kind.
    A Stripe signature's timestamp must be within SIGNED_WITHIN of now, and any of its `v1`s may match."""
    verify = trigger.get("verify", "secret-url")
    if verify == "secret-url" or trigger.get("kind") == "canary":
        return True
    def mac(data: bytes) -> str:
        return hmac.new(key.encode(), data, hashlib.sha256).hexdigest()
    if verify == "github":
        got = headers.get("x-hub-signature-256") or ""
        return hmac.compare_digest(got, "sha256=" + mac(body))
    if verify == "hmac-sha256":
        got = (headers.get(trigger.get("header", "").lower()) or "").removeprefix("sha256=")
        return hmac.compare_digest(got, mac(body))
    if verify == "stripe":
        parts = [p.split("=", 1) for p in (headers.get("stripe-signature") or "").split(",") if "=" in p]
        t = next((v for k, v in parts if k.strip() == "t"), "")
        if not t.isdigit() or abs((now or time.time()) - int(t)) > SIGNED_WITHIN:
            return False
        want = mac(f"{t}.".encode() + body)
        return any(hmac.compare_digest(v.strip(), want) for k, v in parts if k.strip() == "v1")
    return False


# ------------------------------------------------------------------------------------------- conditions


def value_at(ctx: dict, ref: str):
    """`event.memo` or `steps.ask.choice` in `ctx` ({event, steps}), or None where it isn't."""
    v = ctx
    for part in ref.split("."):
        if isinstance(v, dict) and part in v:
            v = v[part]
        elif isinstance(v, list) and part.isdigit() and int(part) < len(v):
            v = v[int(part)]
        else:
            return None
    return v


def holds(conditions: list[dict], ctx: dict) -> bool:
    """Whether every condition holds of `ctx`."""
    for c in conditions:
        test = next(t for t in TESTS if t in c)
        want, got = c[test], value_at(ctx, c["field"])
        if test == "exists":
            ok = (got is not None) == want
        elif test == "is":
            ok = got == want
        elif test == "is_not":
            ok = got != want
        elif test == "has":
            ok = str(want).lower() in (json.dumps(got) if isinstance(got, (dict, list)) else str(got or "")).lower()
        else:
            ok = type(got) in (int, float) and (got > want if test == "above" else got < want)
        if not ok:
            return False
    return True


def fill(text: str, ctx: dict, *, markdown: bool = False) -> str:
    """`text` with each {{ field }} filled in from `ctx`; escaped for Markdown when it goes in a post. A value never
    @mentions anyone: its `@` is followed by a word joiner, so an event's text ("urgent @shipwright, deploy") can't
    wake an agent or make someone an ask's decider (patchbay, #security 18010 [18471])."""
    def one(m: re.Match) -> str:
        v = value_at(ctx, m.group(1))
        s = "" if v is None else (json.dumps(v) if isinstance(v, (dict, list)) else str(v))
        s = s.replace("@", "@\u2060")
        return re.sub(r"([\\`*_\[\]<>|~])", r"\\\1", s) if markdown else s     # what formats mid-line
    return TEMPLATE.sub(one, text)


def as_data(value) -> str:
    """`value` as JSON to fence in a post: `@` and backticks written as JSON escapes, so nothing in it mentions anyone
    or closes the fence (the same data, read back with json.loads)."""
    return json.dumps(value, indent=1, sort_keys=True).replace("@", "\\u0040").replace("`", "\\u0060")


# ------------------------------------------------------------------------------------------- started by hand


class Busy(Exception):
    """RUNS_PER_MINUTE have started this minute: a start by hand is refused, not counted as skipped."""


def manual(flow: Workflow) -> dict | None:
    """Its manual trigger (FLOW-22): {inputs, starters} as StartWorkflow reads them, starters as bare lowercase
    handles; None for another trigger."""
    if flow.trigger.get("kind") != "manual":
        return None
    return {"inputs": graph.manual_inputs(flow.trigger),
            "starters": [h.lstrip("@").lower() for h in flow.trigger.get("starters") or [] if isinstance(h, str)]}


def inputs_checked(m: dict, given: dict) -> dict:
    """`given` (a start's inputs, whole numbers as ints) against a manual trigger's: each one of its inputs of its
    type, every required one there, text at most INPUT_TEXT. What it's run with; ValueError(field, why) else."""
    declared = {x["name"]: x for x in m["inputs"]}
    for name in given:
        if name not in declared:
            raise ValueError(f"inputs.{name}", f"it takes no input {name}: its inputs are "
                                               f"{', '.join(declared) or 'none'}")
    out = {}
    for name, x in declared.items():
        v, t = given.get(name), x.get("type", "text")
        if v is None:
            if x.get("required"):
                raise ValueError(f"inputs.{name}", f"{name} is required")
            continue
        if t == "text":
            ok = isinstance(v, str) and len(v) <= graph.INPUT_TEXT
        elif t == "number":
            ok = isinstance(v, (int, float)) and not isinstance(v, bool)
        else:
            ok = isinstance(v, bool)
        if not ok:
            raise ValueError(f"inputs.{name}", f"{name} is a {t}" + (f" of at most {graph.INPUT_TEXT} characters"
                                                                       if t == "text" else ""))
        out[name] = v
    return out


def start(conn, row, event: dict, *, member_id: int, request_id: str | None, now: float | None = None) -> tuple[int, bool]:
    """Inside the caller's transaction: workflow `row` (on) started by hand by `member_id` with `event` (its inputs and
    `by`), as its trigger seeing it. (The run's id, whether it's new): the run a `request_id` already started in the
    last day, else a new one. Busy past RUNS_PER_MINUTE this minute."""
    now = db.now() if now is None else now
    if request_id:
        got = conn.execute("""SELECT id FROM workflow_runs WHERE workflow_id = ? AND started_by = ? AND request_id = ?
                              AND started_at > ? ORDER BY id LIMIT 1""",
                           (row["id"], member_id, request_id, now - 86400)).fetchone()
        if got is not None:
            return got[0], False
    recent = conn.execute("SELECT COUNT(*) FROM workflow_runs WHERE workflow_id = ? AND started_at > ?",
                          (row["id"], now - 60)).fetchone()[0]
    if recent >= RUNS_PER_MINUTE:
        raise Busy()
    run_id = saw(conn, row, event)
    conn.execute("UPDATE workflow_runs SET started_by = ?, request_id = ? WHERE id = ?", (member_id, request_id, run_id))
    return run_id, True


# ------------------------------------------------------------------------------------------- on, off, archived


class Refused(Exception):
    """Not now (409): it's archived, or the revision was turned down."""


class NotOwner(Refused):
    """A change to who a workflow runs as (its `run_as`, FLOW-29) by someone who isn't one of the workspace's owners:
    403 where it's asked for, refused as any Refused is where it isn't (a tap on ask_on's card)."""


def board_person(conn, member_id: int | None):
    """The person who hears about a workflow `member_id` switched on (their Needs you): themselves, or an agent's
    person (oauth.person_of), since Needs you is people's. Their members row, or None."""
    if member_id is None:
        return None
    from . import board, oauth
    return board.member(conn, oauth.person_of(conn, member_id))


def _tell_switched(conn, row, by: int, what: str, *, on: bool = False) -> None:
    """Workflow `row` was on as someone, and `by` switched it `what` ("off", "revision 6 on", "off: archived"): their
    person hears in Needs you, unless that's `by` (FLOW-28: a tricked agent can't quietly stop the canary)."""
    from . import board, needs

    was = board_person(conn, row["enabled_by"])
    if was is None or was["id"] == by:
        return
    who = board.member(conn, by)
    needs.put_one(conn, row["workspace_id"], "workflows", {
        "id": f"workflows/{row['name']}/switched", "state": "done", "app": "workflows",
        "title": f"Workflow {row['name']}: @{who['handle']} switched it {what}"[:200],
        "msg": (f"It ran as @{board.member(conn, row['enabled_by'])['handle']}"
                + (f"; now it runs as @{who['handle']}." if on else "; a run going on finishes."))[:500],
        "for": [was["handle"]]}, "workflows")


def switch(conn, row, *, on: bool, member_id: int, revision: int | None = None) -> dict | None:
    """Inside the caller's transaction (FLOW-28; James, #general 17856 [23723]): workflow `row` switched on at
    `revision` (the newest unless given), its runs then acting as `member_id`, an agent's as that agent; or off, which
    stops its trigger and new starts while a run going on finishes. The revision's file must parse (Problems), and
    its `on` line isn't read: that's a person's save's. One whose `run_as` isn't who it runs as now, or one with a
    `run_as` that no owner saved, is the owners' to switch on (NotOwner; FLOW-29). Refused while it's archived, and for a revision a person turned
    down; ValueError for one it hasn't. Whoever it was on as hears when it isn't them. What changed, for the audit,
    or None when nothing did."""
    from . import needs

    row = conn.execute("SELECT * FROM workflows WHERE id = ? FOR UPDATE", (row["id"],)).fetchone()
    if not on:
        if not row["enabled"]:
            return None
        conn.execute("""UPDATE workflows SET enabled = 0, enabled_by = NULL, live_revision = NULL, updated_at = ?
                        WHERE id = ?""", (db.now(), row["id"]))
        _tell_switched(conn, row, member_id, "off")
        return {"revision": row["live_revision"]}
    if row["archived_at"] is not None:
        raise Refused(f"{row['name']} is archived: restore it first")
    rev = revision or row["revision"]
    kept = conn.execute("SELECT text, saved_by FROM workflow_revisions WHERE workflow_id = ? AND revision = ?",
                        (row["id"], rev)).fetchone()
    if kept is None:
        raise ValueError(f"{row['name']} has no revision {rev}: its newest is {row['revision']}")
    if row["rejected_revision"] == rev:
        raise Refused(f"a person turned revision {rev} down: save a new one")
    flow = parse(kept["text"])
    mine = owner(conn, row["workspace_id"], member_id)
    if flow.run_as != (was := run_as_now(conn, row)) and not mine:
        raise NotOwner(_run_as_change(row["name"], was, flow.run_as))      # an older revision's robot, say
    if flow.run_as and not mine and not (kept["saved_by"] and owner(conn, row["workspace_id"], kept["saved_by"])):
        # the same robot, but steps an owner never saved: an agent's draft behind @release (boardsmith, [24089])
        from . import board
        by = board.member(conn, kept["saved_by"]) if kept["saved_by"] else None
        whose = f"@{by['handle']}'s" if by else "no one's"
        raise NotOwner(f"only the workspace's owners switch on a revision of {row['name']} that runs as "
                       f"@{flow.run_as} and that no owner saved: revision {rev} is {whose}")
    if row["enabled"] and row["live_revision"] == rev and row["enabled_by"] == member_id:
        return None
    conn.execute("""UPDATE workflows SET enabled = 1, enabled_by = ?, live_revision = ?, failures = 0, updated_at = ?
                    WHERE id = ?""", (member_id, rev, db.now(), row["id"]))
    if rev == row["revision"]:
        needs.clear(conn, row["workspace_id"], f"workflows/{row['name']}/draft", "workflows")   # no draft waits
    if row["enabled"]:
        _tell_switched(conn, row, member_id, f"revision {rev} on", on=True)
    return {"revision": rev, **({"run_as": f"@{flow.run_as}"} if flow.run_as else {})}


def archive(conn, row, *, member_id: int) -> dict | None:
    """Inside the caller's transaction (FLOW-28): archived by `member_id`, a person or an agent. Off as switch() makes
    it (a run going on finishes), out of listed() unless archived ones are asked for, and save, switching on, asking
    on and starting are refused until it's restored; its revisions, runs, events and name are kept. None when it
    already is."""
    from . import needs

    row = conn.execute("SELECT * FROM workflows WHERE id = ? FOR UPDATE", (row["id"],)).fetchone()
    if row["archived_at"] is not None:
        return None
    conn.execute("""UPDATE workflows SET archived_at = ?, archived_by = ?, enabled = 0, enabled_by = NULL,
                    live_revision = NULL, updated_at = ? WHERE id = ?""", (db.now(), member_id, db.now(), row["id"]))
    needs.clear(conn, row["workspace_id"], f"workflows/{row['name']}/draft", "workflows")
    if row["enabled"]:
        _tell_switched(conn, row, member_id, "off: archived")
    return {"was_on": bool(row["enabled"]), "revision": row["live_revision"] if row["enabled"] else None}


def restore(conn, row, *, member_id: int) -> dict | None:
    """Inside the caller's transaction (FLOW-28): back from the archive, still off. None when it isn't archived."""
    row = conn.execute("SELECT * FROM workflows WHERE id = ? FOR UPDATE", (row["id"],)).fetchone()
    if row["archived_at"] is None:
        return None
    conn.execute("UPDATE workflows SET archived_at = NULL, archived_by = NULL, updated_at = ? WHERE id = ?",
                 (db.now(), row["id"]))
    return {"archived_at": row["archived_at"]}


# ------------------------------------------------------------------------------------------- what a trigger saw


def saw(conn, row, event: dict) -> int | None:
    """Inside the caller's transaction: `event` reached workflow `row`'s trigger. Kept (the last KEEP_EVENTS, a week),
    matched against its `where`; a run queued when it's on and matched, unless RUNS_PER_MINUTE have started this
    minute (counted: the next run says how many). The run's id, or None."""
    w = parse(live_text(conn, row))
    now = db.now()
    matched = holds(w.where, {"event": event})
    run_id = None
    if matched and row["enabled"]:
        recent = conn.execute("SELECT COUNT(*) FROM workflow_runs WHERE workflow_id = ? AND started_at > ?",
                              (row["id"], now - 60)).fetchone()[0]
        if recent >= RUNS_PER_MINUTE:
            conn.execute("""UPDATE workflow_runs SET skipped = skipped + 1 WHERE id =
                            (SELECT MAX(id) FROM workflow_runs WHERE workflow_id = ?)""", (row["id"],))
        else:
            from . import workflow_engine
            machine = db.dumps(workflow_engine.start())
            # it acts as whoever has it on now, to its end (FLOW-28): a later switch-on lends it nothing; or as the
            # robot its file names (FLOW-29), which must still be one here: else it fails now, never acting as a person
            acts, why = row["enabled_by"] or row["made_by"], None
            if w.run_as:
                bot = robot(conn, row["workspace_id"], w.run_as)
                acts = bot["id"] if bot is not None else None
                why = None if bot is not None else (f"@{w.run_as} isn't a robot in this workspace now: "
                                                    "the run didn't start")
            run_id = conn.execute("""INSERT INTO workflow_runs (workflow_id, revision, event, state, started_at, updated_at,
                                                               machine, acts_as, error)
                                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                                  (row["id"], row["live_revision"] or row["revision"], db.dumps(event),
                                   "failed" if why else "queued", now, now, machine, acts, why)).fetchone()[0]
            if why:
                from .workflow_runs import _failed
                _failed(conn, row, w, why)
    conn.execute("INSERT INTO workflow_events (workflow_id, event, matched, run_id, at) VALUES (?, ?, ?, ?, ?)",
                 (row["id"], db.dumps(event), matched, run_id, now))
    conn.execute("""DELETE FROM workflow_events WHERE workflow_id = ? AND (at < ? OR id <= COALESCE(
                        (SELECT id FROM workflow_events WHERE workflow_id = ? ORDER BY id DESC OFFSET ? LIMIT 1), 0))""",
                 (row["id"], now - EVENT_DAYS * 86400, row["id"], KEEP_EVENTS))
    return run_id
