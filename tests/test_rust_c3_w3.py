"""TransitionTask/TransitionEpic and UndoMove on both cores (MB-1081), as test_rust_c3_w1.py checks its writes: two
boards built the same way and each write made on both, their answers, events and rows the same. A move that closes an
item, or one in an auto-mode project, is Python's (its after_move may post): the Rust core finds that under the writer
lock and hands it over with nothing written; those say core="python"."""

import pytest

from tests.test_rust_c3_w1 import boards, both, built, sql  # noqa: F401  (boards: a fixture)

pytestmark = pytest.mark.both_cores


def test_transition(boards):  # noqa: F811
    for env in boards:
        built(env)
        sql(env, "UPDATE items SET auto = 1 WHERE ref = 'OPS'")
    a = both(boards, "scene", "POST", "tasks/MB-6:transition",                 # scene's run is at work on it
             {"to": "active", "reason": "starting on MB-2 with @editor", "evidence": "https://x.test/pull/1"})
    assert a["answer"]["move"]["evidence"] == "https://x.test/pull/1" and a["text_refs"], a["answer"]
    assert {e["kind"] for e in a["events"]} >= {"item.moved", "work.updated", "run.updated"}, a["events"]
    both(boards, "james", "POST", "tasks/MB-6:transition", {"to": "IN REVIEW", "evidence": ""})
    both(boards, "james", "POST", "tasks:transition", {"task": {"name": "MB-2"}, "to": "todo", "reason": ""})
    both(boards, "editor", "POST", "epics/MB-7:transition", {"to": "building"})
    both(boards, "james", "POST", "tasks/MB-9:transition", {"to": "done"}, core="python")         # closes: Python's
    reopened = both(boards, "james", "POST", "tasks/MB-9:transition", {"to": "backlog", "reason": "not yet"})
    assert reopened["answer"]["task"]["work"]["state"]["category"] == "CATEGORY_BACKLOG"
    for who, path, body in (
            ("james", "tasks/MB-6:transition", {"to": "done", "outcome": "OUTCOME_COMPLETED"}),
            ("james", "tasks/MB-6:transition", {"to": "dropped", "duplicateOf": {"name": "MB-2"}}),
            ("james", "epics/MB-12:transition", {"to": "Dropped"}),
            ("james", "tasks/OPS-2:transition", {"to": "active"}),                     # an auto-mode project
            ("james", "tasks/MB-4:transition", {"to": "İn review"}),
            ("james", "tasks/MB-4:transition", {"to": "active", "reason": "MB-١"}),
            ("james", "tasks/MB-4:transition", {"to": ""})):
        both(boards, who, "POST", path, body, core="python")
    for who, path, body in (
            ("james", "tasks/MB-4:transition", {"to": "nope"}),
            ("james", "epics/MB-7:transition", {"to": "Building"}),                    # it's there already
            ("james", "tasks/MB-1:transition", {"to": "active"}),                      # an epic as a task
            ("guest", "tasks/MB-4:transition", {"to": "active"})):
        assert both(boards, who, "POST", path, body)["status"] >= 400


def test_undo(boards):  # noqa: F811
    for env in boards:
        built(env)
    moved = both(boards, "scene", "POST", "tasks/MB-6:transition", {"to": "active"})["answer"]["move"]["id"]
    back = both(boards, "scene", "POST", f"moves/{moved}:undo")
    assert back["answer"]["move"]["undoOf"]["id"] == moved and back["answer"]["move"]["reason"] == "undo"
    for who, path in (("james", f"moves/{moved}:undo"),                                # undone already
                      ("james", "moves/move_999999:undo"),
                      ("guest", f"moves/{moved}:undo")):
        assert both(boards, who, "POST", path)["status"] >= 400
    epic = both(boards, "james", "POST", "epics/MB-7:transition", {"to": "planned"})["answer"]["move"]["id"]
    both(boards, "james", "POST", "epics/MB-7:transition", {"to": "building"})
    assert both(boards, "james", "POST", f"moves/{epic}:undo")["status"] == 400        # it's moved on since
    closed = both(boards, "james", "POST", "tasks/MB-9:transition", {"to": "done"}, core="python")
    reopened = both(boards, "james", "POST", "tasks/MB-9:transition", {"to": "todo"})["answer"]["move"]["id"]
    both(boards, "james", "POST", f"moves/{reopened}:undo", core="python")    # back to Done: handed over, under the lock
    both(boards, "james", "POST", f"moves/{closed['answer']['move']['id']}:undo")              # back to Backlog
    project = both(boards, "james", "POST", "projects/MB:transition", {"to": "active"}, core="python")
    both(boards, "james", "POST", f"moves/{project['answer']['move']['id']}:undo", core="python")
    both(boards, "james", "POST", "moves/move_0:undo", core="python")
