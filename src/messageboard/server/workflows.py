"""Workflows (docs/dev/workflows.md; MB-599, MB-604): a trigger, then saved steps, kept in core as one TOML file each
and run by core. James chose them as the trigger engine, #security thread 18010 [18205].

This module is the file: what a workflow says, checked as a whole (`parse`), and what the editor reads to build one
(`SCHEMA`). Every problem says where it is (`trigger.cron`, `step 2 (ask).options`), so the apps and the CLI show
them all at once, as a project's file does.
"""

from __future__ import annotations

import re
import tomllib
import zoneinfo
from dataclasses import dataclass, field

MAX_BYTES = 64 * 1024                    # a workflow's file
MAX_STEPS = 50
MAX_TEXT = 4000                          # a post's text, an agent's instructions, an ask's question
MAX_OPTIONS = 6
MAX_WAIT_MINUTES = 7 * 24 * 60           # a wait, at most a week
ID = re.compile(r"[a-z][a-z0-9_-]{0,31}")
FIELD = re.compile(r"(event|steps)(\.[A-Za-z0-9_]+){1,8}")
TEMPLATE = re.compile(r"\{\{\s*([^{}]*?)\s*\}\}")
TESTS = ("is", "is_not", "has", "exists", "above", "below")

# what starts a run, and its own fields (a webhook's, canary's or event's payload is `event`)
TRIGGERS: dict[str, dict] = {
    "webhook": {"fields": {"verify": "secret-url | hmac-sha256 | github | stripe",
                           "header": "hmac-sha256: the header the signature comes in",
                           "secret": "hmac-sha256: the vault secret it's made with"},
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
        if verify == "hmac-sha256" and not all(isinstance(t.get(k), str) and t[k] for k in ("header", "secret")):
            say("trigger", "hmac-sha256 names the header and the vault secret: header and secret")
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
