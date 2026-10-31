"""Evidence: which items an outside event names, and the move it causes (spec section 4).

Pure, like the rest of this package: core and the GitHub App's webhooks call it with an event and the
items it names, and get back the moves to make, each with its reason. Nothing here touches the
database.

- `find_refs` finds refs in a branch name, a PR's title or body, a commit message or a post. Refs in a
  branch or a PR title close their item on merge, as Linear's do. In a body or a commit, a ref closes
  only after a closing word ("Fixes MB-14"). "Part of MB-12" links without closing.
- `move_for` applies the default rules every kind gets, plus the item's `done_when`.
"""

from __future__ import annotations

import re
from dataclasses import dataclass
from typing import Iterable

from . import model as m

_REF = re.compile(r"(?<![A-Za-z0-9])([A-Za-z][A-Za-z0-9]{1,9})-([1-9][0-9]{0,8})(?![A-Za-z0-9])")
_CLOSING = re.compile(r"\b(?:clos(?:e|es|ed|ing)|fix(?:es|ed|ing)?|resolv(?:e|es|ed|ing)|complet(?:e|es|ed|ing))"
                      r"\s*:?\s*$", re.I)
_NOT_CLOSING = re.compile(r"\b(?:part of|ref(?:s|erences?)?|related to|relates to|towards|contributes to|see)"
                          r"\s*:?\s*$", re.I)
_LIST_GAP = re.compile(r"^\s*(?:,|&|and)?\s*(?:,|&|and)?\s*$", re.I)

# pr.merged too: a merge that doesn't finish its item yet (a feature waiting for its deploy) has still started it
WORK_STARTED = ("branch.created", "commit.pushed", "pr.opened", "pr.merged", "run.started", "version.added")
OPEN_BEFORE_WORK = ("triage", "backlog", "todo")
CHANGES_REQUESTED = ("pr.changes_requested", "version.changes_requested")
# what code does: it moves tasks only. Epics, projects and initiatives close when their children do.
CODE_EVENTS = ("branch.created", "commit.pushed", "pr.opened", "pr.review_requested", "pr.changes_requested",
               "pr.merged", "pr.closed", "checks.failed", "deploy.succeeded", "release.published")


@dataclass(frozen=True)
class Ref:
    ref: str          # MB-14, in capitals
    closes: bool      # merging the PR (or the event) should close it


def find_refs(text: str, keys: Iterable[str], *, closing_by_default: bool = False) -> list[Ref]:
    """Refs to items of projects `keys` (MB, ALA…) in `text`, in order, once each. With
    `closing_by_default` (a branch name or a PR title) a ref closes unless a word like "part of" comes
    before it; otherwise only after a closing word, which carries over a list ("Fixes MB-1, MB-2")."""
    keys = {k.upper() for k in keys}
    out: dict[str, Ref] = {}
    last_end, last_closes = 0, None
    for found in _REF.finditer(text or ""):
        key, num = found.group(1).upper(), found.group(2)
        if key not in keys:
            continue
        before = text[last_end:found.start()]
        if _NOT_CLOSING.search(before):
            closes = False
        elif _CLOSING.search(before):
            closes = True
        elif last_closes is not None and _LIST_GAP.match(before):
            closes = last_closes                  # "Fixes MB-1, MB-2 and MB-3"
        else:
            closes = closing_by_default
        ref = f"{key}-{num}"
        if ref not in out or (closes and not out[ref].closes):
            out[ref] = Ref(ref, closes)
        last_end, last_closes = found.end(), closes
    return list(out.values())


def _matches(rule: str, event: str, detail: dict) -> bool:
    """Whether the event meets `rule` (`pr.merged`, `link.added host=youtube.com`). A done_when line in plain words,
    as the API takes (MB-726's "A commit made in a run…"), is for people to judge and meets no event: it raised, and
    every move of the item's children failed with it (MB-763)."""
    try:
        name, where = m.parse_rule(rule)
    except ValueError:
        return False
    return name == event and all(str(detail.get(k, "")).lower() == v.lower() for k, v in where.items())


def done_rules(item: dict, kinds: dict[str, dict]) -> list[str]:
    """The item's own done_when, else its kind's."""
    own = item.get("done_when")
    if own:
        return list(own)
    return list(kinds.get(item.get("kind") or item.get("level"), {}).get("done_when") or ())


def move_for(item: dict, event: str, *, detail: dict | None = None, seen: Iterable[tuple[str, dict]] = (),
             closes: bool = True, kinds: dict[str, dict] | None = None) -> dict | None:
    """The move `event` causes on `item` (canonical, with its state), as {to, reason[, outcome]}, or None.

    seen: the events already in the item's evidence log, as (event, detail), so a done_when that needs
    two (pr.merged and deploy.succeeded) closes on the second. closes: False when the event's link to
    the item doesn't close it ("Part of MB-12"); it can still start the work.

    Evidence never moves a held or closed item, and only moves forward, except that "changes
    requested" sends an item in review back to work. Code (branches, commits, PRs, deploys) moves
    tasks only: epics, projects and initiatives close through children.closed."""
    kinds = kinds or m.DEFAULT_KINDS
    detail = detail or {}
    kind_name = item.get("kind") or item.get("level")
    kind = kinds.get(kind_name)
    state = item.get("state")
    if kind is None or not state or item.get("held"):
        return None
    cat = m.category(kinds, kind_name, state)
    if cat is None or cat in m.CLOSED_CATEGORIES:
        return None
    if event in CODE_EVENTS and item.get("level", "task") != "task":
        return None
    why = event + (f": {detail['url']}" if detail.get("url") else f": {detail['title']}" if detail.get("title") else "")

    rules = done_rules(item, kinds)
    if closes and rules and any(_matches(r, event, detail) for r in rules):
        history = list(seen) + [(event, detail)]
        if all(any(_matches(r, e, d) for e, d in history) for r in rules):
            to = m.first_state(kinds, kind_name, "done")
            if to and to != state:
                return {"to": to, "outcome": "completed", "reason": why}

    if event in WORK_STARTED and cat in OPEN_BEFORE_WORK:
        if event == "version.added" and item.get("reviewers"):
            to = m.first_state(kinds, kind_name, "review") or m.first_state(kinds, kind_name, "active")
        else:
            to = m.first_state(kinds, kind_name, "active")
        return {"to": to, "reason": why} if to and to != state else None
    if (event == "pr.review_requested" or (event == "version.added" and item.get("reviewers"))) and cat == "active":
        to = m.first_state(kinds, kind_name, "review")
        return {"to": to, "reason": why} if to else None
    if event in CHANGES_REQUESTED and cat == "review":
        to = m.first_state(kinds, kind_name, "active")
        return {"to": to, "reason": why} if to else None
    return None


def push_events(branch: str, default_branch: str, created: bool, commits: list[dict],
                keys: Iterable[str]) -> list[tuple[str, Ref, dict]]:
    """What a push says about items, as (event, ref, detail), for core's apply. commits: [{id, message,
    url}], oldest first, as GitHub's push payload has them.

    - A new branch other than the default: its name's refs, as branch.created.
    - On the default branch (work committed straight to main): a ref after a closing word ("Fixes
      MB-14") counts as pr.merged, the way GitHub closes issues from commits; any other ref as
      commit.pushed.
    - On any other branch: every ref as commit.pushed; closing words wait for the merge.
    """
    out: list[tuple[str, Ref, dict]] = []
    on_default = branch == default_branch
    if created and not on_default:
        for r in find_refs(branch, keys):
            out.append(("branch.created", Ref(r.ref, False), {"branch": branch}))
    for c in commits:
        detail = {"sha": c.get("id"), "url": c.get("url"), "title": (c.get("message") or "").split("\n", 1)[0],
                  "branch": branch}
        for r in find_refs(c.get("message") or "", keys):
            if on_default and r.closes:
                out.append(("pr.merged", r, {**detail, "via": "commit"}))
            else:
                out.append(("commit.pushed", Ref(r.ref, False), detail))
    return out
