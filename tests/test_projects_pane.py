"""The Project pane's projects (MB-376; James, thread 5179 [5880], [5881]): one pane for any connected project,
core's own or one an extension serves, kept only as {extension, open, target}."""

import json
import re

import httpx
import pytest

from messageboard.server import db
from tests import both_cores
from tests.test_board import env, new_channel, say  # noqa: F401  (env is a fixture)
from tests.test_server import make_token
from tests.test_typed_events import cursor, since
from tests.test_typed_projects import ok

BASE = "/v1/workspaces/ws_1"
LINEAR = {"extension": {"id": "linear"}, "open": "board", "target": {"team": "ALA"}}


def connect(c, who, key, title=None, source=None):
    """CreateProject: core's own, or an extension's with its source."""
    return c.post(f"{BASE}/projects", headers=who, json={"project": {
        "key": key, **({"work": {"title": title}} if title else {}), **({"source": source} if source else {})}})


def listed(c, who) -> list[tuple]:
    """ListProjects: each project's key, title and source (unset: core's own)."""
    return [(p["key"], p["work"]["title"], p.get("source"))
            for p in ok(c.get(f"{BASE}/projects", headers=who)).get("projects", [])]


def test_projects_are_listed_connected_and_disconnected(env):  # noqa: F811
    c, james = env["client"], env["james"]
    assert listed(c, james) == []
    # a new native project, and a Linear team's board
    assert connect(c, james, "mb", "Message Board").status_code == 400            # (a key is capitals: MB)
    r = connect(c, james, "MB", "Message Board")
    assert r.status_code == 201, r.text
    mb = r.json()["project"]
    assert (mb["key"], mb["work"]["title"], "source" in mb, "archivedAt" in mb) == ("MB", "Message Board", False, False)
    r = connect(c, james, "ALA", "Alai Studios", LINEAR)
    assert r.status_code == 201 and r.json()["project"]["source"] == LINEAR
    assert listed(c, james) == [("ALA", "Alai Studios", LINEAR), ("MB", "Message Board", None)]
    assert c.get(f"{BASE}/projects/ALA", headers=james).status_code == 200
    # refused: a key that's taken, a bad key, a source that isn't one
    r = connect(c, james, "MB", "Again")
    assert r.status_code == 400 and r.json()["error"]["message"] == "MB is taken"
    assert connect(c, james, "ALA", "Again", LINEAR).status_code == 409
    assert connect(c, james, "m", "Short").status_code == 400
    for bad, status in (({"extension": {"id": "Linear!"}}, 422), ({"extension": {"id": "linear"}, "target": "ALA"}, 400),
                        ("github", 400), ({"extension": {"id": "linear"}, "target": {"x": "y" * 3000}}, 400)):
        r = connect(c, james, "XY", "X", bad)
        assert r.status_code == status, (bad, r.text)
    # disconnecting: an extension's goes (its items are the tracker's); core's own is changed through its file
    ok(c.delete(f"{BASE}/projects/ALA", headers=james))
    assert [k for k, _, _ in listed(c, james)] == ["MB"]
    assert c.delete(f"{BASE}/projects/ALA", headers=james).status_code == 404
    conn = db.connect(env["data"] / "board.db")
    assert [r[0] for r in conn.execute("SELECT action FROM audit WHERE action LIKE 'project.%' OR action = 'item.delete'"
                                       " ORDER BY id")] == ["project.connected", "item.delete"]
    # core's own goes for good with DeleteProject, as the typed call says (/v1 refused it: 409)
    ok(c.delete(f"{BASE}/projects/MB", headers=james))
    assert listed(c, james) == [] and c.get(f"{BASE}/projects/MB", headers=james).status_code == 404


def test_each_project_made_or_gone_tells_the_apps(env):  # noqa: F811
    """A project.updated carries the workspace's list as it is now (shipwright to loupe, 5179 [5888])."""
    c, james = env["client"], env["james"]
    def changes(after):
        page = since(c, james, after)
        return [e for e in page.get("events", []) if "projectUpdated" in e], page["next"]

    after = cursor(c, james)
    connect(c, james, "ALA", "Alai Studios", LINEAR)
    [made], after = changes(after)
    assert [(p["key"], p["work"]["title"], p["source"]) for p in made["projectUpdated"]["projects"]] == [
        ("ALA", "Alai Studios", LINEAR)] and "archivedAt" not in made["projectUpdated"]["projects"][0] \
        and "channel" not in made
    c.delete(f"{BASE}/projects/ALA", headers=james)
    [gone], _ = changes(after)
    assert gone["projectUpdated"].get("projects", []) == []


def test_whoever_makes_projects_connects_them(env):  # noqa: F811
    """A member or an agent connects an extension's board as a project, as either makes a native one; a guest only
    reads them. Disconnecting deletes the project, so it stays the owners' and admins' (James, 22216 [22516],
    MB-655)."""
    c = env["client"]
    olive = make_token(env["data"], "olive", "member", "human")
    assert c.get(f"{BASE}/projects", headers=olive).status_code == 200            # everyone sees them
    r = connect(c, olive, "OL", "Olive's", LINEAR)
    assert r.status_code == 201 and r.json()["project"]["source"] == LINEAR, r.text
    r = connect(c, env["scene"], "SGTM", "Spacesheep go to market",
                {"extension": {"id": "linear"}, "open": "board", "target": {"project": "c62cefa7"}})
    assert r.status_code == 201, r.text
    assert c.delete(f"{BASE}/projects/SGTM", headers=env["scene"]).status_code == 403
    assert c.delete(f"{BASE}/projects/OL", headers=olive).status_code == 403
    conn = db.connect(env["data"] / "board.db")
    conn.execute("UPDATE workspace_members SET role = 'guest' WHERE member_id = (SELECT id FROM members "
                 "WHERE handle = 'olive')")
    conn.commit()
    conn.close()
    r = connect(c, olive, "OG", "Olive's second", LINEAR)
    assert r.status_code == 403 and "guests read projects" in r.json()["error"]["message"]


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
    assert c.patch(f"{BASE}/layout", headers=james, json=lay({"kind": "project"})).status_code == 200  # picking one
    for bad in ({"kind": "project", "project": "mb"}, {"kind": "board"}):
        r = c.patch(f"{BASE}/layout", headers=james, json={**lay(bad), "version": 1})
        assert r.status_code == 400, (bad, r.text)
    # a layout saved before the Project pane, with a board pane, moves over once with the schema
    conn = db.connect(env["data"] / "board.db")
    conn.execute("UPDATE layouts SET layout = ?", (json.dumps({"windows": [{"tabs": [{"title": "T", "root": {
        "pane": {"kind": "board"}}}]}]}, separators=(",", ":")),))
    move = pg.SCHEMA[pg.SCHEMA.index("UPDATE layouts SET layout = replace("):]
    conn.execute(move[:move.index(";") + 1])
    got = ok(c.get(f"{BASE}/layout", headers=james))["layout"]
    assert got["windows"][0]["tabs"][0]["root"]["pane"] == {"kind": "project"}


def both(c, who, path: str, handed=False) -> dict:
    """The answer of the core under test; on Rust, Python's own answer to the same request too, which it must equal
    but for a time's digits past the millisecond (Rust's cards write milliseconds, Python's the float's own)."""
    r = c.get(path, headers=who)
    assert r.status_code == 200 and r.headers["x-pointman-core"] == ("python" if handed else both_cores.CORE), r.text
    if both_cores.CORE == "rust":
        (core,) = both_cores.LIVE.values()
        def ms(v): return re.sub(r"(\.\d{3})\d*Z", r"\1Z", json.dumps(v, sort_keys=True))
        assert ms(httpx.get(core.python.url + path, headers=who).json()) == ms(r.json())
    return r.json()


@pytest.mark.both_cores
def test_projects_are_listed_alike_by_either_core(env):  # noqa: F811
    """ListProjects, field for field on either core (MB-1048): attention, progress, who's at work, posts about each,
    what a body names as each reader may see it, sources and archived ones, for a person, an agent and a node."""
    c, james, scene, mac = env["client"], env["james"], env["scene"], env["mac"]
    conn = db.connect(env["data"] / "board.db")
    mem = {h: conn.execute("SELECT id FROM members WHERE handle = ?", (h,)).fetchone()[0] for h in ("james", "scene")}
    connect(c, james, "ALA", "Alai Studios", LINEAR)
    ok(c.post(f"{BASE}/projects", headers=james, json={"project": {
        "key": "MB", "work": {"title": "Message Board"}, "goal": "Typed", "team": "core", "priority": "PRIORITY_HIGH",
        "lead": {"id": f"mem_{mem['james']}"}}}), 201)
    tasks = [ok(c.post(f"{BASE}/tasks", headers=scene, json={"project": {"name": "MB"}, "task": {"work": {
        "title": t}}}), 201)["task"] for t in ("One", "Two")]
    ok(c.post(f"{BASE}/tasks/MB-2:transition", headers=scene, json={"to": "active"}))
    hub = new_channel(c, james, "hub", "first")
    about = say(c, james, hub["id"], "about the board")
    dm = c.post("/api/dms", json={"handle": "editor"}, headers=james).json()
    secret = c.post(f"/api/channels/{dm['id']}/messages", json={"body": "private"}, headers=james).json()["id"]
    body = (f"@scene on MB-1, in [the hub](pointman://channel/{hub['id'][3:]}), "
            f"pointman://channel/{dm['id']}?post={secret}, https://github.com/pointman-ai/pointman/pull/42 "
            "and https://example.com/a/?q=1")
    ok(c.patch(f"{BASE}/projects/MB", headers=scene, json={"changes": {"work": {
        "body": body, "held": "on core", "labels": ["core"], "links": ["https://example.com/doc"],
        "needs": [{"id": tasks[0]["id"]}]}}}))
    channel = ok(c.post(f"{BASE}/projects/MB:discuss", headers=scene))["project"]["work"]["channel"]["id"]
    connect(c, james, "OLD", "Old one")
    ok(c.post(f"{BASE}/projects/OLD:archive", headers=james))
    # the workspace's own project kind, stale after a day; MB active and untouched for three, ALA in review
    states = [{"name": n, "category": k} for n, k in (("Proposed", "triage"), ("Active", "active"), ("Review", "review"))]
    conn.execute("INSERT INTO kinds (workspace_id, name, spec) VALUES (1, 'project', ?)",
                 (json.dumps({"level": "project", "states": states, "stale_after": "1d"}),))
    conn.execute("UPDATE items SET category = 'active', updated_at = updated_at - 3 * 86400 WHERE ref = 'MB'")
    conn.execute("UPDATE items SET category = 'review' WHERE ref = 'ALA'")
    conn.execute("INSERT INTO agent_runs (member_id, channel_id, status, started_at) VALUES (?, ?, 'running', 1)",
                 (mem["scene"], int(channel[3:])))
    conn.execute("UPDATE messages SET item_id = (SELECT id FROM items WHERE ref = 'MB') WHERE id = ?",
                 (int(about["id"][5:]),))
    conn.commit()
    conn.close()
    for who in (james, scene, mac):
        live = both(c, who, f"{BASE}/projects")["projects"]
        assert [p["key"] for p in both(c, who, f"{BASE}/projects?archived=true")["projects"]] == ["OLD"]
        ala, mb = live
        assert ala["work"]["attention"] == ["ATTENTION_WAITING"] and ala["source"] == LINEAR
        assert mb["work"]["attention"] == ["ATTENTION_HELD", "ATTENTION_BLOCKED", "ATTENTION_STALE", "ATTENTION_WORKING"]
        assert (mb["progress"], mb["work"]["postCount"], mb["work"]["working"]) == (
            {"backlog": 1, "active": 1}, 1, [{"id": f"mem_{mem['scene']}", "name": "scene"}])
        refs = [(r["written"][:12], r["state"], r.get("label")) for r in mb["work"]["bodyRefs"]]
        assert refs == [("@scene", "STATE_OPEN", None), ("MB-1", "STATE_OPEN", None),
                        ("[the hub](po", "STATE_OPEN", None),
                        ("pointman://c", "STATE_OPEN" if who == james else "STATE_NO_ACCESS", None),
                        ("https://gith", "STATE_OPEN", "pointman-ai/pointman#42"),
                        ("https://exam", "STATE_OPEN", "example.com/a")], who
    # what Rust can't read as Python does is Python's: a stale_after in other digits (re's \d, float())
    conn = db.connect(env["data"] / "board.db")
    conn.execute("UPDATE kinds SET spec = replace(spec, '1d', '\u0661d')")
    conn.commit()
    conn.close()
    assert "ATTENTION_STALE" in both(c, james, f"{BASE}/projects", handed=True)["projects"][1]["work"]["attention"]
