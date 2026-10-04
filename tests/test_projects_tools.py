"""The projects MCP tools (docs/dev/projects.md section 7): agents see their work, add items, change and
move them, and read a whole project as TOML, through the same /v1 routes the apps use."""

from messageboard.projects import parse_project
from tests.test_board import call, env  # noqa: F401  (env is a fixture)

BASE = "/v1/workspaces/ws_1"


def test_agents_plan_and_track_work_through_the_tools(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    assert c.post(f"{BASE}/items", json={"level": "project", "title": "Message Board", "key": "MB",
                                         "owner": "james"}, headers=james).status_code == 201
    assert c.post(f"{BASE}/milestones", json={"project": "MB", "slug": "v1", "title": "Projects v1",
                                              "target": "2026-10-31"}, headers=james).status_code == 201

    text, err = call(c, scene, "add_item", project="MB", title="Projects in core", level="epic", owner="@scene")
    assert not err and text.startswith("Added MB-1 · ") and "Projects in core" in text and "owner @scene" in text
    text, err = call(c, scene, "add_item", project="MB", title="Syntax spec", owner="@scene",
                     milestone="v1", deadline="2026-10-20", why="sponsor slot")
    assert not err and "MB-2" in text and "deadline 2026-10-20 (sponsor slot)" in text
    text, err = call(c, scene, "add_item", project="MB", title="Core model", kind="bug", parent="MB-1",
                     doers=["@scene"], needs=["MB-2"])
    assert not err and "MB-3" in text and "[bug]" in text and "needs MB-2" in text and "blocked" in text
    text, err = call(c, scene, "add_item", project="MB", title="x", owner="@nobody")
    assert err and "no member @nobody" in text

    text, err = call(c, scene, "my_work")
    assert not err
    ready, waiting = text.split("Waiting, blocked or held:")
    assert "MB-2" in ready and "MB-1" in ready and "MB-3" in waiting

    text, err = call(c, scene, "update_item", ref="MB-2", changes={"priority": "high"}, state="In progress",
                     reason="started the draft")
    assert not err and text.startswith("MB-2 · In progress · Syntax spec") and "moved Backlog → In progress" in text
    item = c.get(f"{BASE}/items/MB-2", headers=james).json()
    assert item["priority"] == "high" and item["state"] == "In progress"
    text, err = call(c, scene, "update_item", ref="MB-2", state="Shipped")
    assert err and "Shipped" in text
    text, err = call(c, scene, "update_item", ref="MB-2", changes={"priority": "whenever"})
    assert err and "priority" in text
    text, err = call(c, scene, "update_item", ref="MB-2")
    assert err and "nothing to change" in text
    text, err = call(c, scene, "update_item", ref="MB-2", state="done", outcome="completed")
    assert not err and "Done" in text
    text, _ = call(c, scene, "my_work")
    assert "- MB-2 ·" not in text and "- MB-3 ·" in text.split("Ready:")[1]   # MB-2 done: MB-3 is unblocked

    toml, err = call(c, scene, "read_project", key="MB")
    assert not err
    pf = parse_project(toml)
    assert pf.project == {"key": "MB", "title": "Message Board", "kind": "project", "state": "Planned",
                          "owner": "@james"}
    assert pf.milestones == {"v1": {"title": "Projects v1", "target": "2026-10-31"}}
    items = {i["ref"]: i for i in pf.items}
    assert items["MB-1"]["level"] == "epic" and items["MB-1"]["owner"] == "@scene"
    assert items["MB-2"]["state"] == "Done" and items["MB-2"]["outcome"] == "completed"
    assert items["MB-2"]["milestone"] == "v1" and items["MB-2"]["deadline"] == "2026-10-20"
    mb3 = items["MB-3"]
    assert mb3["kind"] == "bug" and mb3["parent"] == items["MB-1"]["slug"] and mb3["doers"] == ["@scene"]
    assert mb3["needs"] == [items["MB-2"]["slug"]]
    text, err = call(c, scene, "read_project", key="MB-1")
    assert err and "MB-1 is an epic, not a project" in text
