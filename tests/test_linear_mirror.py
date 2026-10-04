"""Linear leading Spark, the board holding the copy (server/linear_mirror.py, thread 2065): Linear's
issues come in with their identifiers as refs, epics by Spark's marks, states by the map, cycles as
sprints; what Linear changes overwrites the board; what the board changes goes to Linear, and a task
made on the board becomes a Linear issue. Neither side's own write comes back as an edit."""

import json

import httpx
import pytest

from messageboard.server import db, linear_mirror, mirrors, projects
from tests.test_board import env  # noqa: F401  (a fixture)

VIEWER = "user-james"
STATES = [{"id": "s-triage", "name": "Triage", "type": "triage"}, {"id": "s-backlog", "name": "Backlog", "type": "backlog"},
          {"id": "s-todo", "name": "Todo", "type": "unstarted"},
          {"id": "s-progress", "name": "In Progress", "type": "started"},
          {"id": "s-review", "name": "In Review", "type": "started"},
          {"id": "s-done", "name": "Done", "type": "completed"},
          {"id": "s-canceled", "name": "Canceled", "type": "canceled"}]
CYCLE = {"id": "cycle-41", "number": 41, "name": None, "startsAt": "2026-10-01T00:00:00.000Z",
         "endsAt": "2026-10-15T00:00:00.000Z"}
LABELS = [{"id": "l-bug", "name": "Bug"}, {"id": "l-feature", "name": "Feature"}, {"id": "l-epic", "name": "EPIC"},
          {"id": "l-admin", "name": "admin"}]


def issue(id_, ident, title, state, *, labels=(), parent=None, assignee=None, cycle=None, updated="2026-10-04T10:00:00.000Z"):
    st = next(s for s in STATES if s["id"] == state)
    return {"id": id_, "identifier": ident, "title": title, "description": "", "priority": 3, "estimate": None,
            "dueDate": None, "url": f"https://linear.app/acmestudio/issue/{ident}", "updatedAt": updated,
            "state": st, "assignee": {"id": assignee, "name": "James"} if assignee else None,
            "labels": {"nodes": [next(lb for lb in LABELS if lb["name"] == n) for n in labels]},
            "parent": {"id": parent[0], "identifier": parent[1]} if parent else None,
            "project": {"id": "p-spark", "name": "Spark"}, "projectMilestone": None, "cycle": cycle}


class FakeLinear:
    def __init__(self):
        self.issues: dict[str, dict] = {}
        self.writes: list[tuple[str, dict]] = []
        self.next = 2000

    def __call__(self, request: httpx.Request) -> httpx.Response:
        assert request.headers["authorization"] == "lin_test"
        body = json.loads(request.content)
        q, v = body["query"], body["variables"]
        if "teams(" in q:
            return self._ok({"teams": {"nodes": [{"id": "team-ala", "key": "ALA", "states": {"nodes": STATES},
                                                 "labels": {"nodes": LABELS}, "cycles": {"nodes": [CYCLE]}}]},
                             "viewer": {"id": VIEWER, "name": "James"}, "issueLabels": {"nodes": []}})
        if "projects(" in q:
            return self._ok({"projects": {"nodes": [{"id": "p-spark", "name": "Spark"}]}})
        if "issueCreate" in q:
            inp = v["input"]
            self.writes.append(("create", inp))
            self.next += 1
            it = issue(f"i-{self.next}", f"ALA-{self.next}", inp["title"], inp.get("stateId", "s-backlog"),
                       labels=[lb["name"] for lb in LABELS if lb["id"] in inp.get("labelIds", [])])
            self.issues[it["id"]] = it
            return self._ok({"issueCreate": {"success": True, "issue": it}})
        if "issueUpdate" in q:
            self.writes.append(("update", {"id": v["id"], **v["input"]}))
            it = self.issues[v["id"]]
            inp = v["input"]
            if "title" in inp:
                it["title"] = inp["title"]
            if "stateId" in inp:
                it["state"] = next(s for s in STATES if s["id"] == inp["stateId"])
            it["updatedAt"] = "2026-10-04T12:00:00.000Z"
            return self._ok({"issueUpdate": {"success": True, "issue": it}})
        if "issues(" in q:
            since = v["filter"]["updatedAt"]["gt"]
            nodes = [i for i in self.issues.values() if i["updatedAt"] > since]
            return self._ok({"issues": {"nodes": nodes, "pageInfo": {"hasNextPage": False, "endCursor": None}}})
        return httpx.Response(400, json={"errors": [{"message": "unknown query"}]})

    @staticmethod
    def _ok(data):
        return httpx.Response(200, json={"data": data})


@pytest.fixture
def spark(env, monkeypatch):  # noqa: F811
    fake = FakeLinear()
    monkeypatch.setenv("MB_LINEAR_API_KEY", "lin_test")
    monkeypatch.setattr(linear_mirror, "http", lambda: httpx.Client(transport=httpx.MockTransport(fake), timeout=5))
    dbfile = env["app"].state.ctx.db_path
    conn = db.connect(dbfile)
    try:
        with db.transaction(conn):
            conn.execute("INSERT INTO teams (workspace_id, slug, spec) VALUES (1, 'spark', ?)",
                         (db.dumps({"title": "Spark", "led_by": "linear", "mirrors": {"linear": {"team": "ALA"}}}),))
            pid = projects.create(conn, 1, None, level="project", title="Spark", key="ALA", team="spark")
            conn.execute("INSERT INTO project_mirrors (project_id, tool, spec) VALUES (?, 'linear', ?)",
                         (pid, db.dumps({"mode": "lead", "project": "Spark"})))
    finally:
        conn.close()
    fake.issues["i-1886"] = issue("i-1886", "ALA-1886", "[EPIC] Settings Page Cleanup", "s-progress", labels=["EPIC"])
    fake.issues["i-1893"] = issue("i-1893", "ALA-1893", "/v1/content/filter ignores title", "s-review",
                                  labels=["Bug", "admin"], parent=("i-1886", "ALA-1886"), assignee=VIEWER, cycle=CYCLE)
    return {"env": env, "db": dbfile, "fake": fake, "project": pid}


def item(s, ref):
    conn = db.connect(s["db"])
    try:
        return projects.item(conn, 1, ref)
    finally:
        conn.close()


def again(s):
    """The next pass may pull now (one pull a minute otherwise)."""
    conn = db.connect(s["db"])
    try:
        with db.transaction(conn):
            conn.execute("UPDATE mirror_polls SET at = 0")
    finally:
        conn.close()
    return linear_mirror.sync_once(s["db"])


def test_sparks_issues_come_in_with_their_refs_epics_states_and_cycles(spark):
    assert linear_mirror.sync_once(spark["db"]) == 2
    epic, bug = item(spark, "ALA-1886"), item(spark, "ALA-1893")
    assert (epic["level"], epic["category"], epic["title"]) == ("epic", "active", "[EPIC] Settings Page Cleanup")
    assert (bug["level"], bug["kind"], bug["category"], bug["state"]) == ("task", "bug", "review", "In review")
    assert bug["parent_id"] == epic["id"] and json.loads(bug["labels"]) == ["admin"]
    conn = db.connect(spark["db"])
    try:
        owner = conn.execute("SELECT handle FROM members WHERE id = ?", (bug["owner_id"],)).fetchone()["handle"]
        sprint = conn.execute("SELECT team, name, start FROM sprints WHERE id = ?", (bug["sprint_id"],)).fetchone()
    finally:
        conn.close()
    assert owner == "james"                                         # the key's owner is Linear's viewer
    assert dict(sprint) == {"team": "spark", "name": "Cycle 41", "start": "2026-10-01"}
    assert json.loads(bug["extra"])["linear"]["state"] == "In Review"


def test_linear_leads_and_the_board_writes_through(spark):
    fake = spark["fake"]
    linear_mirror.sync_once(spark["db"])
    assert fake.writes == []                                        # pulling wrote nothing back

    fake.issues["i-1893"].update(state=STATES[5], updatedAt="2026-10-04T11:00:00.000Z")   # done in Linear
    again(spark)
    bug = item(spark, "ALA-1893")
    assert (bug["category"], bug["outcome"]) == ("done", "completed")
    conn = db.connect(spark["db"])
    try:
        reason = conn.execute("SELECT reason FROM item_moves WHERE item_id = ? ORDER BY id DESC", (bug["id"],)).fetchone()
        with db.transaction(conn):                                  # the board renames it and reopens it
            it = projects.item(conn, 1, "ALA-1893")
            projects.update(conn, it, None, {"title": "Filter ignores title, doc_id and status"})
            projects.move(conn, projects.item(conn, 1, "ALA-1893"), "active", None)
    finally:
        conn.close()
    assert reason["reason"] == "Moved to Done in Linear"
    linear_mirror.sync_once(spark["db"])
    assert fake.writes == [("update", {"id": "i-1893", "title": "Filter ignores title, doc_id and status",
                                       "stateId": "s-progress"})]
    assert fake.issues["i-1893"]["state"]["name"] == "In Progress"
    again(spark)                                                    # Linear confirms: nothing more to write
    assert len(fake.writes) == 1


def test_a_task_made_on_the_board_becomes_a_linear_issue_and_takes_its_ref(spark):
    fake = spark["fake"]
    linear_mirror.sync_once(spark["db"])
    conn = db.connect(spark["db"])
    try:
        with db.transaction(conn):
            epic = projects.item(conn, 1, "ALA-1886")
            iid = projects.create(conn, 1, None, level="task", title="Retry failed uploads", kind_name="feature",
                                  parent_id=epic["id"])
    finally:
        conn.close()
    linear_mirror.sync_once(spark["db"])
    made = [w for w in fake.writes if w[0] == "create"]
    assert len(made) == 1
    inp = made[0][1]
    assert (inp["title"], inp["teamId"], inp["projectId"], inp["parentId"], inp["labelIds"]) == (
        "Retry failed uploads", "team-ala", "p-spark", "i-1886", ["l-feature"])
    conn = db.connect(spark["db"])
    try:
        it = projects.item(conn, 1, iid)
        link = mirrors.link_of(conn, iid, "linear")
    finally:
        conn.close()
    assert it["ref"] == "ALA-2001" and link["remote_key"] == "ALA-2001"


def test_no_key_no_calls(spark, monkeypatch):
    monkeypatch.delenv("MB_LINEAR_API_KEY")
    assert linear_mirror.sync_once(spark["db"]) == 0
    assert item(spark, "ALA") and spark["fake"].writes == []


def test_the_map_decides_states_and_epics():
    assert linear_mirror.import_state("started", "In Review") == {"category": "review", "held": False, "outcome": None}
    assert linear_mirror.import_state("started", "On Hold")["held"] is True
    assert linear_mirror.export_state(STATES, "review", False)["id"] == "s-review"
    assert linear_mirror.export_state(STATES, "active", True) is None        # no hold state: the label path
    info = {"states": STATES, "labels": {"on hold": "l-hold"}, "cycles": []}
    want = {"title": "t", "body": "", "priority": None, "estimate": None, "target": None, "labels": [],
            "assignee": None, "parent": None, "cycle": None, "category": "active", "held": True, "level": "task",
            "kind": "task"}
    sent = {**want, "held": False, "state": "In Progress"}
    assert linear_mirror._input(want, sent, info, new=False) == {"labelIds": ["l-hold"]}
    assert linear_mirror.is_epic({"title": "Epic 3 — Reporting", "labels": {"nodes": []}})
    assert not linear_mirror.is_epic({"title": "Fix it", "labels": {"nodes": [{"name": "Bug"}]}})
