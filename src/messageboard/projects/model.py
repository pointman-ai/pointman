"""The projects model's fixed words: levels, categories, outcomes, fields and the default kinds.

Spec: docs/dev/projects.md. Core's tables, /v1 and the tool maps (extensions/<tool>/tracker.toml)
use these names, so a field means the same thing everywhere.
"""

from __future__ import annotations

import re

LEVELS = ("initiative", "project", "epic", "task")
# what an item's parent may be, by level. A task or epic with no parent sits on the project itself.
PARENT_LEVELS = {"epic": ("epic",), "task": ("epic", "task")}

CATEGORIES = ("triage", "backlog", "todo", "active", "review", "done", "dropped")
OPEN_CATEGORIES = CATEGORIES[:5]
CLOSED_CATEGORIES = ("done", "dropped")
OUTCOMES = ("completed", "not_planned", "duplicate")
PRIORITIES = ("urgent", "high", "normal", "low")
HILL = ("uphill", "crest", "downhill")

# Events a done_when rule can name (spec section 4). `link.added host=youtube.com` adds a filter.
EVENTS = (
    "branch.created", "commit.pushed", "pr.opened", "pr.review_requested", "pr.changes_requested", "pr.merged",
    "pr.closed",
    "checks.failed", "deploy.succeeded", "release.published",
    "run.started", "run.waiting", "run.finished",
    "decision.answered",
    "version.added", "version.approved", "version.changes_requested",
    "link.added", "children.closed", "mirror.moved",
)

# An item's fields in a project file, in the order the board writes them, with their types:
# str, member (an @handle), members, refs (slugs or refs), strs, date, number, duration, table.
ITEM_FIELDS: dict[str, str] = {
    "title": "str",
    "kind": "str",
    "state": "str",
    "outcome": "str",
    "held": "str",
    "owner": "member",
    "doers": "members",
    "reviewers": "members",
    "parent": "ref",
    "sprint": "str",
    "milestone": "str",
    "needs": "refs",
    "relates": "refs",
    "duplicates": "refs",
    "start": "date",                   # when work is planned to begin: a Gantt bar's left end
    "target": "date",
    "deadline": "date",
    "why": "str",
    "appetite": "duration",
    "hill": "str",
    "priority": "str",
    "estimate": "number",
    "labels": "strs",
    "links": "strs",
    "done_when": "strs",
    "body": "str",
    "ref": "str",
    "x": "table",
}
PROJECT_FIELDS: dict[str, str] = {
    "key": "str",
    "title": "str",
    "kind": "str",
    "state": "str",
    "owner": "member",
    "lead": "member",
    "team": "str",
    "initiative": "str",
    "goal": "str",                     # what the project is for; `outcome` is only how something closed
    "outcome": "str",
    "start": "date",
    "target": "date",
    "deadline": "date",
    "why": "str",
    "appetite": "duration",
    "links": "strs",
    "body": "str",
    "x": "table",
}
# [project.<tool>] tables: how the project is mirrored. Their keys belong to the tool maps.
MIRROR_TOOLS = ("github", "linear", "jira")
MILESTONE_FIELDS: dict[str, str] = {
    "title": "str", "target": "date", "deadline": "date", "why": "str", "body": "str", "ref": "str",
    "x": "table",
}

REF = re.compile(r"^[A-Z][A-Z0-9]{0,9}-[1-9][0-9]{0,8}$")
KEY = re.compile(r"^[A-Z][A-Z0-9]{1,9}$")
SLUG = re.compile(r"^[a-z0-9][a-z0-9_-]*$")
MEMBER = re.compile(r"^@[A-Za-z0-9][A-Za-z0-9_.-]*$")
DURATION = re.compile(r"^[0-9]+[dw]$")

def _states(*pairs: tuple[str, str]) -> list[dict]:
    return [{"name": n, "category": c} for n, c in pairs]


# The built-in kinds, in the shape core keeps them: `like` starts from another kind (resolve_kinds).
STATES_TASK = _states(("Triage", "triage"), ("Backlog", "backlog"), ("Todo", "todo"),
                      ("In progress", "active"), ("In review", "review"), ("Done", "done"),
                      ("Canceled", "dropped"))
KINDS: dict[str, dict] = {
    "task": {"level": "task", "states": STATES_TASK, "stale_after": "5d", "done_when": ["pr.merged"]},
    "bug": {"like": "task", "done_when": ["pr.merged"]},
    "feature": {"like": "task", "done_when": ["pr.merged", "deploy.succeeded"]},
    "epic": {"level": "epic", "done_when": ["children.closed"],
             "states": _states(("Shaping", "backlog"), ("Planned", "todo"), ("Building", "active"),
                               ("Done", "done"), ("Dropped", "dropped"))},
    "project": {"level": "project",
                "states": _states(("Proposed", "triage"), ("Planned", "todo"), ("Active", "active"),
                                  ("Done", "done"), ("Dropped", "dropped"))},
    # Planned is Linear's planned initiatives (extensions/linear/tracker.toml)
    "initiative": {"level": "initiative",
                   "states": _states(("Proposed", "triage"), ("Planned", "todo"), ("Active", "active"),
                                     ("Done", "done"), ("Dropped", "dropped"))},
}


def resolve_kinds(kinds: dict[str, dict]) -> dict[str, dict]:
    """Kinds with `like` worked out: each gets its base's fields, then its own."""
    out: dict[str, dict] = {}

    def get(name: str, seen: tuple[str, ...] = ()) -> dict:
        if name in out:
            return out[name]
        spec = dict(kinds[name])
        base = spec.pop("like", None)
        if base is not None:
            if base in seen or base not in kinds:
                raise ValueError(f"kind {name!r} can't start from {base!r}")
            spec = {**get(base, seen + (name,)), **spec}
        out[name] = spec
        return spec

    for name in kinds:
        get(name)
    return out


DEFAULT_KINDS = resolve_kinds(KINDS)


def category(kinds: dict[str, dict], kind: str, state: str) -> str | None:
    """The category of `state` in `kind`, matched ignoring case; None if the kind has no such state."""
    for s in kinds.get(kind, {}).get("states", ()):
        if s["name"].lower() == state.lower():
            return s["category"]
    return None


def state_name(kinds: dict[str, dict], kind: str, state: str) -> str | None:
    """`state` as the kind spells it ("in review" → "In review"), or None."""
    for s in kinds.get(kind, {}).get("states", ()):
        if s["name"].lower() == state.lower():
            return s["name"]
    return None


def first_state(kinds: dict[str, dict], kind: str, cat: str) -> str | None:
    """The kind's first state in category `cat`: where a move by category lands."""
    for s in kinds.get(kind, {}).get("states", ()):
        if s["category"] == cat:
            return s["name"]
    return None


def parse_rule(rule: str) -> tuple[str, dict[str, str]]:
    """'link.added host=youtube.com' → ('link.added', {'host': 'youtube.com'})."""
    event, *filters = rule.split()
    where = {}
    for f in filters:
        k, sep, v = f.partition("=")
        if not sep or not k or not v:
            raise ValueError(f"filter {f!r} should be key=value")
        where[k] = v
    if event not in EVENTS:
        raise ValueError(f"unknown event {event!r}")
    return event, where


def slugify(title: str, taken: set[str]) -> str:
    """A slug for an item that came from the API or a mirror rather than a file."""
    base = re.sub(r"[^a-z0-9]+", "-", title.lower()).strip("-")[:40].strip("-") or "item"
    slug, n = base, 2
    while slug in taken:
        slug, n = f"{base}-{n}", n + 1
    return slug
