"""CreateTask/CreateEpic and UpdateTask/UpdateEpic on both cores (MB-1081), as test_rust_c3_w1.py checks its writes:
two boards built the same way and each write made on both, the Rust core's on the first and Python's on the second
under rust, their answers, events and rows the same. What Python refuses, or takes alone, the Rust core hands on whole:
those say core="python"."""

import pytest

from tests.test_rust_c3_w1 import boards, both, built  # noqa: F401  (boards: a fixture)

pytestmark = pytest.mark.both_cores

FULL = {"work": {"title": "Full", "body": "plain words here", "kind": "bug", "owner": {"name": "scene"},
                 "doers": [{"name": "scene"}, {"name": "editor"}, {"name": "scene"}], "reviewers": [{"name": "james"}],
                 "labels": ["a", "b", "a"], "needs": [{"name": "MB-2"}], "relates": [{"name": "MB-4"}],
                 "links": ["https://x.test/1", "https://x.test/1", "https://x.test/2"], "doneWhen": ["pr.merged"],
                 "start": {"year": 2026, "month": 12, "day": 6}, "target": {"year": 2027, "month": 2, "day": 28},
                 "why": "because", "held": "waiting on it", "appetite": "2w", "hill": "HILL_CREST"},
        "epic": {"name": "MB-1"}, "priority": "PRIORITY_HIGH", "estimate": 3.5}


def task(title: str, **more) -> dict:
    return {"project": {"name": more.pop("project", "MB")}, "task": {"work": {"title": title}, **more}}


def test_create(boards):  # noqa: F811
    for env in boards:
        built(env)
    a = both(boards, "scene", "POST", "tasks", task("New one"))                 # scene's run is at work on it
    assert a["status"] == 201 and {e["kind"] for e in a["events"]} >= {"item.created", "run.updated"}
    full = both(boards, "james", "POST", "tasks", {"project": {"name": "MB"}, "task": FULL})
    assert full["answer"]["task"]["work"]["kind"] == "bug" and len(full["answer"]["task"]["work"]["doers"]) == 2
    both(boards, "james", "POST", "tasks", {**task("Ready"), "state": "todo"})          # todo_at
    both(boards, "james", "POST", "tasks", {**task("Was done"), "state": "Done"})       # closed, completed
    both(boards, "james", "POST", "tasks", task("Spare"))                                # slug spare-2
    both(boards, "james", "POST", "tasks", task("Fresh", work={"title": "Fresh", "slug": "fresh-one"}))
    both(boards, "james", "POST", "tasks", task("Sub", parentTask={"name": "MB-2"}))
    both(boards, "james", "POST", "tasks", task("In OPS", project="OPS"))
    words = "see @scene, @nobody, MB-2 and MB-5 (OPS-1 now), [123], `MB-4` and https://x.test/a. [Docs](https://y.test)"
    named = both(boards, "james", "POST", "tasks", task("Names", work={"title": "Names", "body": words}))
    assert len(named["answer"]["task"]["work"]["bodyRefs"]) >= 5, named["answer"]["task"]["work"]
    both(boards, "editor", "POST", "epics", {"project": {"name": "MB"}, "epic": {
        "work": {"title": "Child epic"}, "parentEpic": {"name": "MB-1"}, "priority": "PRIORITY_LOW"}})
    both(boards, "james", "POST", "epics", {"project": {"name": "OPS"}, "epic": {"work": {"title": "Ops epic"}},
                                            "state": "active"})
    for who, body in (
            ("james", task("Taken", work={"title": "Taken", "slug": "spare"})),        # under the lock: handed over
            ("james", task("Elsewhere", epic={"name": "MB-1"}, project="OPS")),         # a parent in another project
            ("james", task("Digits", work={"title": "Digits", "body": "MB-\u0661 in other digits"})),
            ("james", task("Sprint", sprint={"id": "sprint_1"})),
            ("guest", task("A guest's")),
            ("james", task("")),                                                       # no title
            ("james", task("x" * 301)),
            ("james", task("Wrong kind", work={"title": "Wrong kind", "kind": "epic"})),
            ("james", task("Nowhere", project="NOPE")),
            ("james", {**task("No state"), "state": "nope"}),
            ("james", task("Nobody", work={"title": "Nobody", "doers": [{"name": "nobody"}]})),
            ("james", task("Both", epic={"name": "MB-1"}, parentTask={"name": "MB-2"})),
            ("james", task("Bad day", work={"title": "Bad day", "start": {"year": 2026, "month": 2, "day": 30}}))):
        got = both(boards, who, "POST", "tasks", body, core="python")
        assert got["status"] >= 400 or "slug" in str(body) or "body" in str(body), (body, got["answer"])


def test_update(boards):  # noqa: F811
    for env in boards:
        built(env)
    both(boards, "scene", "PATCH", "tasks/MB-2", {"changes": {"work": {"title": "Renamed", "body": "new words",
                                                                     "kind": "feature"}, "priority": "PRIORITY_URGENT",
                                                            "estimate": 2}})
    both(boards, "james", "PATCH", "tasks/MB-2", {"changes": {"work": {"owner": {"name": "editor"},
                                                                     "doers": [{"name": "scene"}],
                                                                     "labels": ["x", "y"], "links": ["https://a.test"],
                                                                     "needs": [{"name": "MB-6"}]}}})
    both(boards, "james", "PATCH", "tasks/MB-2", {"doersAdd": [{"name": "editor"}], "doersRemove": [{"name": "scene"}],
                                                  "labelsAdd": ["z", "x"], "labelsRemove": ["y"],
                                                  "linksAdd": ["https://b.test", "https://a.test"],
                                                  "needsAdd": [{"name": "MB-4"}], "needsRemove": [{"name": "MB-6"}],
                                                  "relatesAdd": [{"name": "MB-11"}]})
    both(boards, "james", "PATCH", "tasks/MB-2", {"changes": {}, "updateMask": "work.owner,start,work.body,epic"})
    both(boards, "james", "PATCH", "tasks/MB-11", {"changes": {"epic": {"name": "MB-3"}, "work": {"slug": "gone-2"}},
                                                   "revision": 1})
    both(boards, "james", "PATCH", "tasks:update", {"task": {"name": "MB-11"}, "changes": {"work": {"kind": "task"}}})
    both(boards, "james", "PATCH", "epics/MB-3", {"changes": {"work": {"title": "Sub epic, renamed"},
                                                              "priority": "PRIORITY_LOW"}})
    moved = both(boards, "james", "PATCH", "tasks/MB-11", {"changes": {"parentTask": {"name": "OPS-2"}}})  # to OPS
    assert moved["answer"]["task"]["ref"].startswith("OPS-") and moved["audit"][-1]["action"] == "item.transfer"
    both(boards, "james", "PATCH", "tasks/MB-6", {"changes": {}})                 # nothing: touched only
    both(boards, "james", "PATCH", "tasks/MB-6", {"changes": {"work": {"body": "now names MB-2 and @editor"}}})
    for who, path, body in (
            ("james", "tasks/MB-6", {"changes": {"work": {"slug": "under"}}}),          # MB-8's: handed over
            ("james", "tasks/MB-8", {"changes": {"parentTask": {"name": "MB-10"}}}),     # under itself: handed over
            ("james", "tasks/MB-6", {"changes": {"work": {"title": "Stale"}}, "revision": 0}),
            ("james", "tasks/MB-6", {"changes": {"work": {"body": "MB-\u0662"}}}),
            ("james", "tasks/MB-6", {"changes": {"work": {"labels": ["a"]}}, "labelsAdd": ["b"]}),
            ("james", "tasks/MB-6", {"changes": {}, "updateMask": "work.title"}),         # a title cleared
            ("james", "tasks/MB-6", {"changes": {"work": {"kind": "epic"}}}),
            ("james", "tasks/MB-6", {"changes": {"sprint": {"id": "sprint_1"}}}),
            ("james", "tasks/MB-6", {"changes": {"work": {"needs": [{"name": "MB-6"}]}}}),
            ("guest", "tasks/MB-6", {"changes": {"work": {"title": "A guest's"}}}),
            ("james", "tasks/mb-6", {"changes": {"work": {"title": "Lowercase"}}})):
        both(boards, who, "PATCH", path, body, core="python")
    for path in ("tasks/MB-1", "tasks/NOPE-1", "epics/MB-2"):                       # Rust's own 404s
        assert both(boards, "james", "PATCH", path, {"changes": {"work": {"title": "x"}}})["status"] == 404
