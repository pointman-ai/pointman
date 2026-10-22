"""Workflows (docs/dev/workflows.md; MB-599, MB-604): a trigger, then saved steps, kept in core as one TOML file each
and run by core. James chose them as the trigger engine, #security thread 18010 [18205].

This module is the file: what a workflow says, checked as a whole (`parse`), and what the editor reads to build one
(`SCHEMA`). Every problem says where it is (`trigger.cron`, `step 2 (ask).options`), so the apps and the CLI show
them all at once, as a project's file does.
"""

from __future__ import annotations

import base64
import hashlib
import hmac
import json
import re
import secrets
import time
import tomllib
import zoneinfo
from dataclasses import dataclass, field

from cryptography.hazmat.primitives.ciphers.aead import AESGCM

from . import db

MAX_BYTES = 64 * 1024                    # a workflow's file
MAX_STEPS = 50
MAX_TEXT = 4000                          # a post's text, an agent's instructions, an ask's question
MAX_OPTIONS = 6
MAX_WAIT_MINUTES = 7 * 24 * 60           # a wait, at most a week
NAME = re.compile(r"[a-z][a-z0-9-]{0,47}")   # a workflow's name: its id in routes (canary, ci-failed)
KEEP_EVENTS = 50                         # what each trigger saw lately, matched or not
EVENT_DAYS = 7
RUNS_PER_MINUTE = 5                      # more than this a minute are counted, and the next run says how many
MAX_EVENT = 64 * 1024                    # a webhook's body
SIGNED_WITHIN = 300                      # a Stripe signature's timestamp, at most this many seconds from now
ID = re.compile(r"[a-z][a-z0-9_-]{0,31}")
FIELD = re.compile(r"(event|steps)(\.[A-Za-z0-9_]+){1,8}")
TEMPLATE = re.compile(r"\{\{\s*([^{}]*?)\s*\}\}")
TESTS = ("is", "is_not", "has", "exists", "above", "below")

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
}
LATER = {"extension": "an extension's events start workflows in version 2"}
VERIFY = ("secret-url", "hmac-sha256", "github", "stripe")
BOARD_EVENTS = ("post.created", "thread.created", "item.created", "item.updated", "item.moved", "run.updated",
                "job.updated", "node.updated", "needs_you.changed")

# each kind of step: its fields (required with a *), and what it gives the steps after it
STEPS: dict[str, dict] = {
    "post": {"fields": {"channel": "#name", "thread": "a thread's title in it, made if missing",
                        "reply_to": "steps.<id>.post: a reply to that post", "text*": "the post, Markdown"},
             "gives": ["post"]},
    "wake": {"fields": {"agent*": "a handle", "instructions*": "what it's to do; the event goes in as data",
                        "thread": "steps.<id>.post: in that post's thread, else a new one"},
             "gives": ["run", "post"]},
    "panel": {"fields": {"person*": "a handle", "device": "which of their devices (default: the one open now)",
                         "thread": "a thread or steps.<id>.post", "project": "a project's key",
                         "page": "an https link", "extension": "an extension's pane: its id",
                         "pane": "which of its panes", "instructions": "shown on top of the pane"},
              "gives": ["pane"]},
    "needs_you": {"fields": {"person*": "a handle", "title*": "what's waiting on them", "text": "more"},
                  "gives": []},
    "ask": {"fields": {"person*": "a handle", "text*": "the question", "options*": "2 to 6 answers",
                       "thread": "steps.<id>.post: asked there, else in the workflow's thread"},
            "gives": ["choice", "answer", "by", "post"]},
    "wait": {"fields": {"for*": "reply | time", "in": "reply: steps.<id>.post", "from": "reply: a handle",
                        "minutes": "time: how long; reply: how long at most"},
             "gives": ["timed_out", "post"]},
    "stop": {"fields": {"as": "done | failed", "why": "a line"}, "gives": []},
}
LATER_STEPS = {"call": "running an extension's command is version 2"}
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
    steps: list[Step]


class Problems(Exception):
    """A file that isn't a workflow: every problem, each with where it is."""

    def __init__(self, problems: list[dict]):
        super().__init__("; ".join(f"{p['at']}: {p['message']}" if p.get("at") else p["message"] for p in problems))
        self.problems = problems


def parse(text: str) -> Workflow:
    """The workflow `text` says, checked whole: Problems with all that's wrong."""
    if len(text.encode()) > MAX_BYTES:
        raise Problems([{"message": f"a workflow is at most {MAX_BYTES // 1024} KB"}])
    try:
        data = tomllib.loads(text)
    except tomllib.TOMLDecodeError as e:
        raise Problems([{"message": str(e)}]) from None
    out: list[dict] = []
    say = lambda at, message: out.append({"at": at, "message": message})    # noqa: E731
    for k in sorted(set(data) - {"name", "on", "trigger", "step"}):
        say(k, "not a workflow's field: name, on, trigger and step are")
    name = data.get("name")
    if not isinstance(name, str) or not 1 <= len(name.strip()) <= 80:
        say("name", "a name, up to 80 characters")
    on = data.get("on", False)
    if not isinstance(on, bool):
        say("on", "true or false")
    trigger = data.get("trigger")
    where: list[dict] = []
    if not isinstance(trigger, dict):
        say("trigger", "a [trigger] table, with its kind")
        trigger = {}
    else:
        where = _trigger(trigger, say)
    raw = data.get("step", [])
    if not isinstance(raw, list) or not all(isinstance(s, dict) for s in raw):
        say("step", "[[step]] tables")
        raw = []
    if not raw:
        say("step", "at least one [[step]]")
    if len(raw) > MAX_STEPS:
        say("step", f"at most {MAX_STEPS} steps")
    steps: list[Step] = []
    for n, s in enumerate(raw[:MAX_STEPS], 1):
        step = _step(n, s, steps, say)
        if step is not None:
            steps.append(step)
    if out:
        raise Problems(out)
    return Workflow(name=name.strip(), on=on, trigger={k: v for k, v in trigger.items() if k != "where"},
                    where=where, steps=steps)


def _trigger(t: dict, say) -> list[dict]:
    kind = t.get("kind")
    if kind in LATER:
        say("trigger.kind", LATER[kind])
        return []
    if kind not in TRIGGERS:
        say("trigger.kind", f"one of {', '.join(TRIGGERS)}")
        return []
    known = set(TRIGGERS[kind]["fields"]) | {"kind", "where"}
    for k in sorted(set(t) - known):
        say(f"trigger.{k}", f"not a {kind} trigger's field")
    if kind == "webhook":
        verify = t.get("verify", "secret-url")
        if verify not in VERIFY:
            say("trigger.verify", f"one of {', '.join(VERIFY)}")
        if verify == "hmac-sha256" and not (isinstance(t.get("header"), str) and t["header"]):
            say("trigger.header", "hmac-sha256 names the header its signature comes in")
    if kind == "schedule":
        if (why := cron_problem(t.get("cron"))) is not None:
            say("trigger.cron", why)
        zone = t.get("zone")
        if zone is not None and not _zone_ok(zone):
            say("trigger.zone", "an IANA time zone, like Asia/Makassar")
    if kind == "event" and t.get("event") not in BOARD_EVENTS:
        say("trigger.event", f"one of {', '.join(BOARD_EVENTS)}")
    return _conditions(t.get("where", []), "trigger.where", say, steps_before=None)


def _step(n: int, s: dict, before: list[Step], say) -> Step | None:
    at = f"step {n}"
    sid = s.get("id", f"step{n}")
    if not isinstance(sid, str) or not ID.fullmatch(sid):
        say(f"{at}.id", "a short id: lowercase letters, digits, - and _")
        return None
    if any(b.id == sid for b in before):
        say(f"{at}.id", f"{sid!r} is an earlier step's id too")
        return None
    at = f"step {n} ({sid})"
    kinds = [k for k in s if k in STEPS or k in LATER_STEPS]
    unknown = sorted(set(s) - {"id", "if"} - set(kinds))
    for k in unknown:
        say(f"{at}.{k}", f"not a step's field: a step is one of {', '.join(STEPS)}, with an id and an if")
    if len(kinds) != 1:
        say(at, f"one kind of step: {', '.join(STEPS)}")
        return None
    kind = kinds[0]
    if kind in LATER_STEPS:
        say(f"{at}.{kind}", LATER_STEPS[kind])
        return None
    args = s[kind]
    if not isinstance(args, dict):
        say(f"{at}.{kind}", "a table of its fields")
        return None
    spec = STEPS[kind]["fields"]
    names = {k.rstrip("*") for k in spec}
    for k in sorted(set(args) - names):
        say(f"{at}.{kind}.{k}", f"not a {kind} step's field: {', '.join(sorted(names))}")
    for k in (k.rstrip("*") for k in spec if k.endswith("*")):
        if args.get(k) in (None, "", []):
            say(f"{at}.{kind}.{k}", "required")
    for k, v in args.items():
        if isinstance(v, str):
            if len(v) > MAX_TEXT:
                say(f"{at}.{kind}.{k}", f"at most {MAX_TEXT} characters")
            for ref in TEMPLATE.findall(v):
                if (why := _ref_problem(ref, before)) is not None:
                    say(f"{at}.{kind}.{k}", why)
    _kind_checks(kind, args, f"{at}.{kind}", before, say)
    when = _conditions(s.get("if", []), f"{at}.if", say, steps_before=before)
    return Step(id=sid, kind=kind, args=args, when=when)


def _kind_checks(kind: str, args: dict, at: str, before: list[Step], say) -> None:
    def step_ref(k: str) -> None:
        v = args.get(k)
        if v is not None and (not isinstance(v, str) or _ref_problem(v, before, want="post") is not None):
            say(f"{at}.{k}", "steps.<an earlier step's id>.post")

    if kind == "post":
        channel = args.get("channel")
        if channel is not None and (not isinstance(channel, str) or not channel.startswith("#")):
            say(f"{at}.channel", "a channel, like #security")
        if channel is None and args.get("reply_to") is None:
            say(at, "where: a channel (and a thread's title), or reply_to")
        step_ref("reply_to")
    elif kind in ("wake", "ask"):
        step_ref("thread")
    if kind == "ask":
        options = args.get("options")
        if not isinstance(options, list) or not 2 <= len(options) <= MAX_OPTIONS \
                or not all(isinstance(o, str) and 1 <= len(o) <= 80 for o in options):
            say(f"{at}.options", f"2 to {MAX_OPTIONS} answers, each up to 80 characters")
    if kind == "wait":
        what, minutes = args.get("for"), args.get("minutes")
        if what not in ("reply", "time"):
            say(f"{at}.for", "reply or time")
        if what == "time" and minutes is None:
            say(f"{at}.minutes", "a wait for time says how long")
        if minutes is not None and (type(minutes) is not int or not 1 <= minutes <= MAX_WAIT_MINUTES):
            say(f"{at}.minutes", f"1 to {MAX_WAIT_MINUTES} (a week)")
        if what == "reply":
            if args.get("in") is None:
                say(f"{at}.in", "steps.<id>.post: the post a reply is waited for in")
            step_ref("in")
    if kind == "panel":
        targets = [k for k in ("thread", "project", "page", "extension") if args.get(k) is not None]
        if len(targets) != 1:
            say(at, "one of thread, project, page or extension (with its pane)")
        page = args.get("page")
        if page is not None and (not isinstance(page, str) or not page.startswith("https://")):
            say(f"{at}.page", "an https:// link")
        if args.get("extension") is not None and not isinstance(args.get("pane"), str):
            say(f"{at}.pane", "which of the extension's panes")
    if kind == "stop" and args.get("as", "done") not in ("done", "failed"):
        say(f"{at}.as", "done or failed")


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


def listed(conn, workspace_id: int) -> list:
    return conn.execute("SELECT * FROM workflows WHERE workspace_id = ? ORDER BY name", (workspace_id,)).fetchall()


def save(conn, workspace_id: int, name: str, text: str, *, member_id: int, person: bool,
         revision: int | None = None) -> dict:
    """Inside the caller's transaction: `text` as workflow `name`'s next revision, checked whole (Problems). With
    `revision`, refused (Stale) when it isn't the one kept. Only a person's save switches it on or off, and with `on =
    true` it then runs that revision as them (live_revision, enabled_by). An agent's save is a draft: it switches
    nothing, and a workflow that's on keeps running the revision a person saved, so an agent (one a webhook's text
    talked into it, say) can't change or stop it. The person it runs as is told there's a draft (docs/dev/workflows.md;
    patchbay's review, #security 18010 [18471])."""
    w = parse(text)
    row = get(conn, workspace_id, name)
    if revision is not None and (row["revision"] if row else 0) != revision:
        raise Stale(row["revision"] if row else 0)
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
        conn.execute("""UPDATE workflows SET enabled = ?, enabled_by = ?, live_revision = ?, failures = 0
                        WHERE id = ?""", (on, member_id if on else None, rev if on else None, wid))
        return {"id": wid, "revision": rev, "on": on, "draft": False, "live": rev if on else None}
    on = bool(row and row["enabled"])
    person_row = conn.execute("SELECT handle FROM members WHERE id = ?", (row["enabled_by"],)).fetchone() if on else None
    if person_row:
        from . import needs
        needs.put_one(conn, workspace_id, "workflows", {
            "id": f"workflows/{name}/draft", "state": "blocked", "kind": "decision", "app": "workflows",
            "title": f"Workflow {name}: an agent's draft to look at",
            "msg": f"Revision {rev} is a draft; revision {row['live_revision']} still runs. Save the draft to run it.",
            "for": [person_row["handle"]]}, "workflows")
    return {"id": wid, "revision": rev, "on": on, "draft": True, "live": row["live_revision"] if on else None}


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
            run_id = conn.execute("""INSERT INTO workflow_runs (workflow_id, revision, event, state, started_at, updated_at)
                                     VALUES (?, ?, ?, 'queued', ?, ?) RETURNING id""",
                                  (row["id"], row["live_revision"] or row["revision"], db.dumps(event), now,
                                   now)).fetchone()[0]
    conn.execute("INSERT INTO workflow_events (workflow_id, event, matched, run_id, at) VALUES (?, ?, ?, ?, ?)",
                 (row["id"], db.dumps(event), matched, run_id, now))
    conn.execute("""DELETE FROM workflow_events WHERE workflow_id = ? AND (at < ? OR id <= COALESCE(
                        (SELECT id FROM workflow_events WHERE workflow_id = ? ORDER BY id DESC OFFSET ? LIMIT 1), 0))""",
                 (row["id"], now - EVENT_DAYS * 86400, row["id"], KEEP_EVENTS))
    return run_id
