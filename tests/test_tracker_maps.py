"""The trackers' state maps (extensions/*/tracker.toml, thread 2065): every remote state lands on a
board category, every category has a way out, and a round trip through a usual setup comes back
the same. The resolvers here are the rules the files' comments describe, until the syncs exist."""

import re
import tomllib
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
CATEGORIES = {"triage", "backlog", "todo", "active", "review", "done", "dropped"}
OUTCOMES = {"completed", "not_planned", "duplicate"}
OUT = CATEGORIES | {"held"}      # what an export table answers for


def tracker(tool: str) -> dict:
    return tomllib.loads((ROOT / "extensions" / tool / "tracker.toml").read_text())


def check_target(target: dict) -> None:
    assert target["category"] in CATEGORIES
    assert set(target) <= {"category", "outcome", "held", "type", "name"}
    if "outcome" in target:
        assert target["category"] in {"done", "dropped"} and target["outcome"] in OUTCOMES
    if target["category"] in {"done", "dropped"}:
        assert target.get("outcome") in OUTCOMES


def first_match(rules: list[dict], **remote) -> dict:
    for rule in rules:
        if rule.get("type", remote.get("type")) != remote.get("type"):
            continue
        if "name" in rule and not re.search(rule["name"], remote["name"]):
            continue
        return {k: rule[k] for k in ("category", "outcome", "held") if k in rule}
    raise LookupError(remote)


def board(found: dict) -> tuple:
    return found["category"], found.get("held", False)


# Linear ---------------------------------------------------------------------------------------

LINEAR_TEAM = [  # a team as Linear sets one up, with triage on and a review state added
    {"type": "triage", "name": "Triage"}, {"type": "backlog", "name": "Backlog"},
    {"type": "unstarted", "name": "Todo"}, {"type": "started", "name": "In Progress"},
    {"type": "started", "name": "In Review"}, {"type": "started", "name": "On Hold"},
    {"type": "completed", "name": "Done"}, {"type": "canceled", "name": "Canceled"},
    {"type": "duplicate", "name": "Duplicate"},
]


def linear_export(choices: list[dict], team: list[dict]) -> dict | None:
    for choice in choices:
        for state in team:
            if "label" in choice or choice["type"] != state["type"]:
                continue
            if "name" in choice and not re.search(choice["name"], state["name"]):
                continue
            if "not_name" in choice and re.search(choice["not_name"], state["name"]):
                continue
            return state
    return None


def test_linear_rules_are_well_formed():
    t = tracker("linear")
    for rule in t["issue"]["import"]:
        check_target(rule)
        re.compile(rule.get("name", ""))
    for level in ("project", "initiative"):
        for target in t[level]["import"].values():
            check_target(target)
    assert set(t["issue"]["export"]) == OUT
    assert set(t["project"]["export"]) == OUT
    assert set(t["initiative"]["export"]) == CATEGORIES          # initiatives can't be paused


def test_every_linear_state_type_lands():
    rules = tracker("linear")["issue"]["import"]
    for kind in ("triage", "backlog", "unstarted", "started", "completed", "canceled", "duplicate"):
        assert first_match(rules, type=kind, name="Something a team named")["category"] in CATEGORIES
    assert set(tracker("linear")["project"]["import"]) == {
        "backlog", "planned", "started", "paused", "completed", "canceled"}


def test_linear_names_decide_inside_started():
    rules = tracker("linear")["issue"]["import"]
    assert board(first_match(rules, type="started", name="In Review")) == ("review", False)
    assert board(first_match(rules, type="started", name="QA")) == ("review", False)
    assert board(first_match(rules, type="started", name="On Hold")) == ("active", True)
    assert board(first_match(rules, type="started", name="In Progress")) == ("active", False)
    assert first_match(rules, type="canceled", name="Duplicate")["outcome"] == "duplicate"
    assert first_match(rules, type="canceled", name="Won't do")["outcome"] == "not_planned"


def linear_export_item(category: str, held: bool, team: list[dict]) -> tuple[dict, bool]:
    """(category, held) → (Linear state, whether the "On hold" label goes on), as the file says."""
    export = tracker("linear")["issue"]["export"]
    if held and category == "active":
        state = linear_export(export["held"], team)
        if state:
            return state, False
    return linear_export(export[category], team), held


@pytest.mark.parametrize("held", [False, True])
@pytest.mark.parametrize("category", sorted(CATEGORIES))
def test_linear_round_trip(category, held):
    state, label = linear_export_item(category, held, LINEAR_TEAM)
    back = first_match(tracker("linear")["issue"]["import"], **state)
    assert back["category"] == category
    assert back.get("held", False) or label == held               # held comes back as a state or a label


def test_linear_without_triage_or_hold_states():
    t = tracker("linear")
    team = [s for s in LINEAR_TEAM if s["type"] != "triage" and "Hold" not in s["name"]]
    assert linear_export(t["issue"]["export"]["triage"], team)["type"] == "backlog"
    assert linear_export(t["issue"]["export"]["held"], team) is None
    assert {"label": "On hold"} in t["issue"]["export"]["held"]
    state, label = linear_export_item("active", True, team)
    assert (state["name"], label) == ("In Progress", True)


def test_linear_projects_round_trip():
    p = tracker("linear")["project"]
    for out, status in p["export"].items():
        back = p["import"][status]
        if out == "held":
            assert board(back) == ("active", True)
        elif out not in {"triage", "review"}:                     # Linear projects have neither
            assert board(back) == (out, False)


# GitHub ---------------------------------------------------------------------------------------

KANBAN = ["Backlog", "Ready", "In progress", "In review", "Done"]   # GitHub's Kanban template
BASIC = ["Todo", "In Progress", "Done"]                             # its basic board


def github_status(rules: list[dict], option: str) -> tuple | None:
    try:
        return board(first_match(rules, name=option))
    except LookupError:
        return None


def test_github_rules_are_well_formed():
    t = tracker("github")
    for rule in t["status"]["import"]:
        check_target(rule)
        re.compile(rule["name"])
    for target in t["issue"]["import"].values():
        check_target(target)
    assert set(t["status"]["export"]) == OUT
    assert set(t["issue"]["import"]) == {"open", "completed", "not_planned", "duplicate", "closed"}


@pytest.mark.parametrize("options", [KANBAN, BASIC])
def test_github_template_options_all_land(options):
    rules = tracker("github")["status"]["import"]
    assert all(github_status(rules, o) for o in options)


@pytest.mark.parametrize("options", [KANBAN, BASIC])
def test_github_round_trip(options):
    t = tracker("github")
    for out in ("backlog", "todo", "active", "review", "done"):
        option = next((o for want in t["status"]["export"][out] for o in options
                       if o.lower() == want.lower()), None)
        assert option, (out, options)
        got = github_status(t["status"]["import"], option)
        if out == "review" and "In review" not in options:
            assert got == ("active", False)                       # no review column: In Progress
        elif out == "backlog" and "Backlog" not in options:
            assert got == ("todo", False)
        else:
            assert got == (out, False)


# Words, sprints and who's in charge (James 2065 [2093], pm [2095]) ----------------------------

WORDS = {"team", "initiative", "project", "epic", "task", "subtask", "milestone", "sprint", "label",
         "estimate"}


@pytest.mark.parametrize("tool", ["linear", "github"])
def test_every_tool_names_the_same_words(tool):
    t = tracker(tool)
    assert set(t["terms"]) == WORDS
    assert set(t["kinds"]) == {"task", "bug", "feature"}
    assert t["sprint"]["match"] == "dates"                       # Linear numbers its cycles itself
    assert t["led_by"]["default"] in {"board", tool}
    assert set(t["led_by"]["board"]) >= {"state", "sprint", "rank", "parent", "owner", "title",
                                         "comments"}
    assert "rank" in t["fields"]                                  # both keep a manual order


def test_sprint_is_cycle_and_iteration():
    assert tracker("linear")["terms"]["sprint"] == "Cycle"
    assert tracker("github")["terms"]["sprint"] == "Iteration"


def test_who_leads_by_default():
    assert tracker("linear")["led_by"]["default"] == "linear"      # Linear stays in charge for Spark
    assert tracker("github")["led_by"]["default"] == "board"       # ours and open source: the board
    assert tracker("github")["led_by"]["board"]["opened_outside"] == "triage"


def is_linear_epic(issue: dict) -> bool:
    epic = tracker("linear")["epic"]
    labels = {label.lower() for label in issue.get("labels", [])}
    return bool(labels & {label.lower() for label in epic["labels"]}) or any(
        re.search(title, issue["title"]) for title in epic["titles"])


def test_spark_epics_are_found():
    # every way Spark marks one (spark-triage, 2065 [2100])
    assert is_linear_epic({"title": "[EPIC] Settings Page Redo", "labels": ["EPIC"]})   # ALA-1886
    assert is_linear_epic({"title": "Studio & Search", "labels": ["EPIC"]})            # ALA-1661
    assert is_linear_epic({"title": "[EPIC] Import v2"})                                # no label
    assert is_linear_epic({"title": "EPIC: Exports"})                                   # ALA-935
    assert is_linear_epic({"title": "Epic 3 — Reporting"})                              # an older project
    assert not is_linear_epic({"title": "Store why a document failed and show it"})
    assert not is_linear_epic({"title": "Epic Games login fails", "labels": ["Bug"]})
    new = tracker("linear")["epic"]["new"]
    assert is_linear_epic({"title": new["title_prefix"] + "Projects", "labels": [new["label"]]})
