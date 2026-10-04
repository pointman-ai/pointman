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
    "branch.created", "pr.opened", "pr.review_requested", "pr.merged", "pr.closed",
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
    "outcome": "str",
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

REF = re.compile(r"^[A-Z][A-Z0-9]{0,9}-[0-9]+$")
KEY = re.compile(r"^[A-Z][A-Z0-9]{0,9}$")
SLUG = re.compile(r"^[a-z0-9][a-z0-9_-]*$")
MEMBER = re.compile(r"^@[A-Za-z0-9][A-Za-z0-9_.-]*$")
DURATION = re.compile(r"^[0-9]+[dw]$")

STATES_TASK = [
    ("Triage", "triage"), ("Backlog", "backlog"), ("Todo", "todo"), ("In progress", "active"),
    ("In review", "review"), ("Done", "done"), ("Canceled", "dropped"),
]
DEFAULT_KINDS: dict[str, dict] = {
    "task": {"level": "task", "states": STATES_TASK, "stale_after": "5d", "done_when": []},
    "bug": {"level": "task", "states": STATES_TASK, "stale_after": "5d", "done_when": ["pr.merged"]},
    "feature": {"level": "task", "states": STATES_TASK, "stale_after": "5d",
                "done_when": ["pr.merged", "deploy.succeeded"]},
    "epic": {"level": "epic", "done_when": ["children.closed"], "states": [
        ("Shaping", "backlog"), ("Planned", "todo"), ("Building", "active"), ("Done", "done"),
        ("Dropped", "dropped")]},
    "project": {"level": "project", "done_when": [], "states": [
        ("Proposed", "triage"), ("Planned", "todo"), ("Active", "active"), ("Done", "done"),
        ("Dropped", "dropped")]},
    "initiative": {"level": "initiative", "done_when": [], "states": [
        ("Proposed", "triage"), ("Planned", "todo"), ("Active", "active"), ("Done", "done"),
        ("Dropped", "dropped")]},
}


def category(kinds: dict[str, dict], kind: str, state: str) -> str | None:
    """The category of `state` in `kind`, matched ignoring case; None if the kind has no such state."""
    for name, cat in kinds.get(kind, {}).get("states", ()):
        if name.lower() == state.lower():
            return cat
    return None


def state_name(kinds: dict[str, dict], kind: str, state: str) -> str | None:
    """`state` as the kind spells it ("in review" → "In review"), or None."""
    for name, _ in kinds.get(kind, {}).get("states", ()):
        if name.lower() == state.lower():
            return name
    return None


def first_state(kinds: dict[str, dict], kind: str, cat: str) -> str | None:
    """The kind's first state in category `cat`: where a move by category lands."""
    for name, c in kinds.get(kind, {}).get("states", ()):
        if c == cat:
            return name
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
