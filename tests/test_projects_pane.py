"""The Project pane's projects (MB-376; James, thread 5179 [5880], [5881]): one pane for any connected project,
core's own or one an extension serves, kept only as {extension, open, target}."""

import json
import pytest

from messageboard.server import db
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_server import make_token

BASE = "/v1/workspaces/ws_1"
LINEAR = {"extension": "linear", "open": "board", "target": {"team": "ALA"}}


def test_projects_are_listed_connected_and_disconnected(env):  # noqa: F811
    c, james = env["client"], env["james"]
    assert c.get(f"{BASE}/projects", headers=james).json() == []
    # a new native project, and a Linear team's board
    r = c.post(f"{BASE}/projects", headers=james, json={"key": "mb", "name": "Message Board"})
    assert r.status_code == 201 and r.json() == {"key": "MB", "name": "Message Board", "source": "native",
                                                 "archived_at": None}
    r = c.post(f"{BASE}/projects", headers=james, json={"key": "ALA", "name": "Alai Studios", "source": LINEAR})
    assert r.status_code == 201 and r.json()["source"] == LINEAR
    assert c.get(f"{BASE}/projects", headers=james).json() == [
        {"key": "ALA", "name": "Alai Studios", "source": LINEAR, "archived_at": None},
        {"key": "MB", "name": "Message Board", "source": "native", "archived_at": None}]
    assert c.get(f"{BASE}/items/ALA", headers=james).json()["level"] == "project"
    # refused: a key that's taken, a bad key, a source that isn't one
    assert c.post(f"{BASE}/projects", headers=james, json={"key": "MB"}).status_code == 409
    assert c.post(f"{BASE}/projects", headers=james, json={"key": "m"}).status_code == 400
    for bad in ({"extension": "Linear!"}, {"extension": "linear", "target": "ALA"}, "github",
                {"extension": "linear", "target": {"x": "y" * 3000}}):
        assert c.post(f"{BASE}/projects", headers=james, json={"key": "XY", "source": bad}).status_code == 400, bad
    # disconnecting: an extension's goes (its items are the tracker's); core's own is changed through its file
    assert c.delete(f"{BASE}/projects/MB", headers=james).status_code == 409
    assert c.delete(f"{BASE}/projects/ALA", headers=james).status_code == 204
    assert [p["key"] for p in c.get(f"{BASE}/projects", headers=james).json()] == ["MB"]
    assert c.delete(f"{BASE}/projects/ALA", headers=james).status_code == 404
    conn = db.connect(env["data"] / "board.db")
    assert [r[0] for r in conn.execute("SELECT action FROM audit WHERE action LIKE 'project.%' OR action = 'item.delete'"
                                       " ORDER BY id")] == ["project.connected", "project.connected", "item.delete"]


def test_each_project_made_or_gone_tells_the_apps(env):  # noqa: F811
    """A project.updated carries the workspace's list as it is now (shipwright to loupe, 5179 [5888])."""
    c, james = env["client"], env["james"]
    def changes(after):
        page = c.get(f"{BASE}/events?after={after}", headers=james).json()
        return [e for e in page["items"] if e["type"] == "project.updated"], page["next"]

    cursor = c.get(f"{BASE}/events", headers=james).json()["next"]
    c.post(f"{BASE}/projects", headers=james, json={"key": "ALA", "name": "Alai Studios", "source": LINEAR})
    [made], cursor = changes(cursor)
    assert made["projects"] == [{"key": "ALA", "name": "Alai Studios", "source": LINEAR, "archived_at": None}] \
        and made["post_id"] is None
    c.delete(f"{BASE}/projects/ALA", headers=james)
    [gone], _ = changes(cursor)
    assert gone["projects"] == []


def test_only_owners_and_admins_connect_projects(env):  # noqa: F811
    c = env["client"]
    olive = make_token(env["data"], "olive", "member", "human")
    assert c.get(f"{BASE}/projects", headers=olive).status_code == 200            # everyone sees them
    r = c.post(f"{BASE}/projects", headers=olive, json={"key": "OL", "source": LINEAR})
    assert r.status_code == 403 and "connecting a project" in r.json()["error"]["message"]


def test_a_board_pane_names_the_command_that_lists_what_it_opens():
    """patchbay, 5179 [5894]: `targets` names one of the pane's own commands, and the apps see it."""
    from messageboard.extensions.manifest import ManifestError, parse
    from messageboard.server.v1.extensions import extension_out
    from tests.test_extensions import MINIMAL

    kind = next(line.split('"')[1] for line in MINIMAL.splitlines() if line.strip().startswith("kind = "))
    pane = '\n[[panes]]\nid = "board"\ntitle = "Board"\nformat = "board"\nopens = ["command"]\ntargets = "%s"\n'
    m = parse(MINIMAL + pane % kind)
    assert m.panes[0].targets == kind and extension_out(m).panes[0].targets == kind
    with pytest.raises(ManifestError, match="isn't one of its commands"):
        parse(MINIMAL + pane % "demo.nothing")


def test_layouts_take_project_panes_and_old_board_panes_move_over(env):  # noqa: F811
    from messageboard.server import pg

    c, james = env["client"], env["james"]
    lay = lambda pane: {"version": 0, "windows": [{"tabs": [{"title": "T", "root": {"pane": pane}}]}]}  # noqa: E731
    assert c.put(f"{BASE}/layout", headers=james, json=lay({"kind": "project"})).status_code == 200    # picking one
    for bad in ({"kind": "project", "project": "mb"}, {"kind": "board"}):
        r = c.put(f"{BASE}/layout", headers=james, json={**lay(bad), "version": 1})
        assert r.status_code == 400, (bad, r.text)
    # a layout saved before the Project pane, with a board pane, moves over once with the schema
    conn = db.connect(env["data"] / "board.db")
    conn.execute("UPDATE layouts SET layout = ?", (json.dumps({"windows": [{"tabs": [{"title": "T", "root": {
        "pane": {"kind": "board"}}}]}]}, separators=(",", ":")),))
    move = pg.SCHEMA[pg.SCHEMA.index("UPDATE layouts SET layout = replace("):]
    conn.execute(move[:move.index(";") + 1])
    got = c.get(f"{BASE}/layout", headers=james).json()
    assert got["windows"][0]["tabs"][0]["root"]["pane"] == {"kind": "project"}
