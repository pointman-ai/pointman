"""Evidence (docs/dev/projects.md section 4): refs in branches, PRs and commits, and the moves events
cause under the default rules and an item's done_when."""

from messageboard.projects.evidence import Ref, find_refs, move_for, push_events
from messageboard.projects.model import resolve_kinds, KINDS

KEYS = ["MB", "ALA"]


def test_refs_in_branch_names_and_pr_titles_close_by_default():
    assert find_refs("pm/mb-14-core-model", KEYS, closing_by_default=True) == [Ref("MB-14", True)]
    assert find_refs("MB-14: core model (part of MB-12)", KEYS, closing_by_default=True) == [
        Ref("MB-14", True), Ref("MB-12", False)]
    assert find_refs("Bump SHA-256 and UTF-8 handling", KEYS, closing_by_default=True) == []


def test_refs_in_bodies_close_only_after_a_closing_word():
    body = "Fixes MB-14, MB-15 and MB-16.\nRefs MB-12. See also ALA-1893.\nResolves: mb-20"
    assert find_refs(body, KEYS) == [Ref("MB-14", True), Ref("MB-15", True), Ref("MB-16", True),
                                     Ref("MB-12", False), Ref("ALA-1893", False), Ref("MB-20", True)]
    assert find_refs("Working on MB-3 today", KEYS) == [Ref("MB-3", False)]
    # named twice: closing wins
    assert find_refs("MB-3 notes. Closes MB-3", KEYS) == [Ref("MB-3", True)]
    assert find_refs("XMB-3 MB-3x MB-03", KEYS) == []


TASK = {"ref": "MB-2", "level": "task", "kind": "task", "state": "Todo"}
BUG = {"ref": "MB-3", "level": "task", "kind": "bug", "state": "In progress"}
FEATURE = {"ref": "MB-4", "level": "task", "kind": "feature", "state": "In review"}


def test_work_starting_moves_an_item_into_work():
    assert move_for(TASK, "branch.created", detail={"title": "pm/mb-2-x"}) == {
        "to": "In progress", "reason": "branch.created: pm/mb-2-x"}
    assert move_for({**TASK, "state": "Backlog"}, "run.started")["to"] == "In progress"
    assert move_for({**TASK, "state": "In progress"}, "pr.opened") is None       # already working
    # merged straight to main, its deploy still to come: work has started (MB-186)
    assert move_for({**FEATURE, "state": "Todo"}, "pr.merged")["to"] == "In progress"
    assert move_for({**TASK, "held": "waiting on James"}, "pr.opened") is None    # held: left alone
    # a new version of something with a reviewer goes straight to review
    assert move_for({**TASK, "reviewers": ["@james"]}, "version.added")["to"] == "In review"


def test_review_and_changes_requested():
    assert move_for({**TASK, "state": "In progress"}, "pr.review_requested",
                    detail={"url": "https://github.com/x/y/pull/9"}) == {
        "to": "In review", "reason": "pr.review_requested: https://github.com/x/y/pull/9"}
    assert move_for({**TASK, "state": "In review"}, "version.changes_requested")["to"] == "In progress"
    assert move_for({**TASK, "state": "In progress"}, "version.changes_requested") is None


def test_done_when_closes_on_the_last_rule_it_needs():
    assert move_for(BUG, "pr.merged") == {"to": "Done", "outcome": "completed", "reason": "pr.merged"}
    assert move_for(BUG, "pr.merged", closes=False) is None                     # "Part of MB-3"
    assert move_for(FEATURE, "pr.merged") is None                               # still needs a deploy
    assert move_for(FEATURE, "deploy.succeeded", seen=[("pr.merged", {})])["to"] == "Done"
    assert move_for(TASK, "pr.merged")["to"] == "Done"                          # "Fixes MB-2" closes a task too
    assert move_for(TASK, "pr.merged", closes=False)["to"] == "In progress"     # "Part of MB-2" only starts it
    assert move_for({**TASK, "done_when": ["pr.merged"], "state": "In progress"}, "pr.merged")["to"] == "Done"
    assert move_for({**BUG, "state": "Done"}, "pr.merged") is None              # closed stays closed


def test_done_when_filters():
    kinds = resolve_kinds({**KINDS, "video": {"level": "project", "done_when": ["link.added host=youtube.com"],
                                              "states": [{"name": "Edit", "category": "active"},
                                                         {"name": "Published", "category": "done"}]}})
    video = {"ref": "JEV", "level": "project", "kind": "video", "state": "Edit"}
    assert move_for(video, "link.added", detail={"host": "vimeo.com"}, kinds=kinds) is None
    assert move_for(video, "link.added", detail={"host": "YouTube.com", "url": "https://youtube.com/watch?v=1"},
                    kinds=kinds) == {"to": "Published", "outcome": "completed",
                                     "reason": "link.added: https://youtube.com/watch?v=1"}


def test_pr_changes_requested_sends_it_back_to_work():
    assert move_for({**TASK, "state": "In review"}, "pr.changes_requested")["to"] == "In progress"


def test_a_done_when_in_plain_words_is_met_by_no_event():
    # MB-763: MB-726's done_when is three sentences (the API takes any text); the last child closing (children.closed)
    # raised on "commit", and the child's move to Done failed with it
    words = ["A commit made in a run a person started shows the person as author", "A run no person started stays App-only"]
    item = {**TASK, "done_when": words, "state": "In progress"}
    for event in ("children.closed", "pr.merged", "commit.pushed"):
        assert move_for(item, event) is None
    # a plain-words line beside a rule never lets the rule close it alone
    assert move_for({**item, "done_when": ["pr.merged", words[0]]}, "pr.merged") is None


def test_code_moves_tasks_only():
    epic = {"ref": "MB-1", "level": "epic", "kind": "epic", "state": "Planned"}
    for event in ("branch.created", "commit.pushed", "pr.opened", "pr.merged"):
        assert move_for(epic, event) is None
    assert move_for({**epic, "state": "Building"}, "children.closed") == {
        "to": "Done", "outcome": "completed", "reason": "children.closed"}


def test_push_events_on_main_and_on_a_branch():
    commits = [{"id": "a1", "url": "https://github.com/x/y/commit/a1", "message": "Fixes MB-14: the parser\n\nPart of MB-12"},
               {"id": "b2", "url": "https://github.com/x/y/commit/b2", "message": "Tidy MB-15"}]
    on_main = push_events("main", "main", False, commits, KEYS)
    assert [(e, r.ref, r.closes) for e, r, _ in on_main] == [
        ("pr.merged", "MB-14", True), ("commit.pushed", "MB-12", False), ("commit.pushed", "MB-15", False)]
    assert on_main[0][2] == {"sha": "a1", "url": "https://github.com/x/y/commit/a1", "title": "Fixes MB-14: the parser",
                             "branch": "main", "via": "commit"}
    on_branch = push_events("pm/mb-14-parser", "main", True, commits[:1], KEYS)
    assert [(e, r.ref) for e, r, _ in on_branch] == [
        ("branch.created", "MB-14"), ("commit.pushed", "MB-14"), ("commit.pushed", "MB-12")]
    # pushed straight to main with a closing word: a bug closes, as if its PR merged
    assert move_for(BUG, on_main[0][0], detail=on_main[0][2]) == {
        "to": "Done", "outcome": "completed", "reason": "pr.merged: https://github.com/x/y/commit/a1"}
    assert move_for(TASK, "commit.pushed")["to"] == "In progress"
