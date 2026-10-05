"""Node health (node_health.py, v1/health.py; thread 2255): nodes report their parts, core says what
needs doing, and a fix is a job for the node."""

from fastapi.testclient import TestClient

from messageboard.cli import RemoteAdmin, health_items
from messageboard.server import db
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_server import make_token
from tests.test_v1 import app_token

PARTS = [
    {"id": "node", "kind": "node", "version": "0.1.0", "state": "ok"},
    {"id": "client/claude", "kind": "client", "name": "claude", "version": "2.1.2", "latest": "2.1.4", "state": "ok",
     "needs": ["update"], "why": "2.1.2 → 2.1.4"},
    {"id": "extension/blender", "kind": "extension", "version": "0.0.9", "state": "ok"},
    {"id": "mcp/linear", "kind": "mcp", "name": "linear", "state": "failing", "needs": ["auth"], "for": "@Scene",
     "why": "401 from the server"},
    {"id": "mcp/spark@~/spark", "kind": "mcp", "state": "ok"},
    {"id": "extension/swap/work", "kind": "account", "parent": "extension/swap", "state": "ok", "needs": ["auth"],
     "for": "james", "why": "signed out"},
]


def test_nodes_report_and_core_says_what_needs_doing(env):  # noqa: F811
    c, james, mac = env["client"], env["james"], env["mac"]
    r = c.post("/v1/node/health", json={"machine": "studio", "parts": PARTS}, headers=mac)
    assert r.status_code == 200, r.text
    # only a node reports, and only what makes sense
    assert c.post("/v1/node/health", json={"machine": "studio", "parts": PARTS}, headers=james).status_code == 403
    bad = c.post("/v1/node/health", json={"machine": "studio", "parts": [{"id": "x", "kind": "mcp", "needs": ["nuke"]}]},
                 headers=mac)
    assert bad.status_code == 400 and "needs" in bad.json()["error"]["message"]

    nodes = c.get("/v1/workspaces/ws_1/health", headers=james).json()
    assert [n["machine"] for n in nodes] == ["studio"] and not nodes[0]["stale"]
    parts = {p["id"]: p for p in nodes[0]["parts"]}
    # only what needs something (or is failing); core adds blender's latest from its catalogue
    assert set(parts) == {"client/claude", "extension/blender", "mcp/linear", "extension/swap/work"}
    assert parts["extension/blender"]["latest"] == "0.1.0" and parts["extension/blender"]["needs"] == ["update"]
    assert parts["mcp/linear"]["for"] == "scene" and parts["extension/swap/work"]["parent"] == "extension/swap"
    assert nodes[0]["summary"] == ("studio: outdated: claude 2.1.2 → 2.1.4, extension/blender 0.0.9 → 0.1.0 · "
                                   "needs sign-in: linear (@scene), extension/swap/work (@james)")
    everything = c.get("/v1/workspaces/ws_1/health", params={"all": True}, headers=james).json()[0]["parts"]
    assert len(everything) == 6
    # a new report replaces the last
    c.post("/v1/node/health", json={"machine": "studio", "parts": PARTS[:1]}, headers=mac)
    assert c.get("/v1/workspaces/ws_1/health", headers=james).json()[0]["summary"] == "studio: all up to date"


def test_fixes_are_jobs_for_who_may_make_them(env):  # noqa: F811
    c, james, mac, scene = env["client"], env["james"], env["mac"], env["scene"]
    c.post("/v1/node/health", json={"machine": "studio", "parts": PARTS}, headers=mac)
    fix = lambda h, *items: c.post("/v1/workspaces/ws_1/health/fix",  # noqa: E731
                                   json={"items": [dict(zip(("machine", "part", "action"), i)) for i in items]}, headers=h)
    # owners update; a sign-in is its person's; all or nothing
    r = fix(james, ("studio", "client/claude", "update"), ("studio", "extension/swap/work", "auth"))
    assert r.status_code == 201, r.text
    jobs = r.json()
    assert [(j["part"], j["action"]) for j in jobs] == [("client/claude", "update"), ("extension/swap/work", "auth")]
    assert fix(james, ("studio", "mcp/linear", "auth")).status_code == 403          # scene's to do
    assert fix(scene, ("studio", "mcp/linear", "auth")).status_code == 201
    assert fix(scene, ("studio", "client/claude", "update")).status_code == 403     # not an owner
    r = fix(james, ("studio", "client/claude", "restart"))
    assert r.status_code == 400 and "doesn't need 'restart'" in r.json()["error"]["message"]
    assert fix(james, ("laptop", "client/claude", "update")).status_code == 400
    # the node takes them as jobs, with what to fix and for whom
    conn = db.connect(env["data"] / "board.db")
    try:
        rows = conn.execute("SELECT kind, machine, params FROM requests WHERE kind = 'health.fix' ORDER BY id").fetchall()
    finally:
        conn.close()
    params = [db.loads(r["params"]) for r in rows]
    assert [r["machine"] for r in rows] == ["studio"] * 3
    assert params[1]["person"] == "james" and params[2]["person"] == "scene" and params[0]["force"] is False
    # check now: a health.check job per node
    r = c.post("/v1/workspaces/ws_1/health/check", json={}, headers=james)
    assert r.status_code == 201 and [j["machine"] for j in r.json()] == ["studio"]
    # guests read, don't fix
    guest = app_token(env["data"], "scene", "x")
    conn = db.connect(env["data"] / "board.db")
    try:
        conn.execute("UPDATE workspace_members SET role = 'guest' WHERE member_id = "
                     "(SELECT id FROM members WHERE handle = 'scene')")
    finally:
        conn.close()
    assert c.get("/v1/workspaces/ws_1/health", headers=guest).status_code == 200
    assert fix(guest, ("studio", "mcp/linear", "auth")).status_code == 403


def test_mb_health(env, capsys, monkeypatch):  # noqa: F811
    from messageboard import cli

    c, mac, data = env["client"], env["mac"], env["data"]
    c.post("/v1/node/health", json={"machine": "studio", "parts": PARTS}, headers=mac)
    adm = RemoteAdmin("http://testserver", "", http=TestClient(env["app"], headers=make_token(data, "james", "admin",
                                                                                                "human")))
    nodes = adm.health()
    assert health_items(nodes, action="update") == [
        {"machine": "studio", "part": "client/claude", "action": "update", "force": False},
        {"machine": "studio", "part": "extension/blender", "action": "update", "force": False}]

    class Args:
        action, machine, part, what, force, all = "show", None, None, None, False, False
    monkeypatch.setattr(cli, "admin_backend", lambda args: adm)
    cli.cmd_health(Args())
    assert capsys.readouterr().out.startswith("studio: outdated: claude 2.1.2 → 2.1.4")
    Args.action, Args.what = "fix", "update"
    cli.cmd_health(Args())
    out = capsys.readouterr().out
    assert "studio: update client/claude (job_" in out and "studio: update extension/blender" in out


def test_only_a_newer_version_is_an_update():
    """loupe, thread 2255 [2330]: Blender 0.3.0 installed against the catalogue's 0.1.0 isn't behind."""
    from messageboard.server.node_health import _with_core, newer

    assert newer("0.10.0", "0.9.2") and newer("1.0.0", "1.0.0-rc1") and not newer("0.1.0", "0.3.0")
    assert not newer("1.2", "1.2.0") and newer("abc123", "def456")
    parts = [{"id": "extension/blender", "kind": "extension", "version": "0.3.0", "needs": []},
             {"id": "extension/resolve", "kind": "extension", "version": "0.0.9", "needs": []},
             {"id": "node", "kind": "node", "version": "aaaaaaa", "needs": []}]
    out = {p["id"]: p for p in _with_core(parts, {"blender": "0.1.0", "resolve": "0.1.0", "node": "bbbbbbbbbb"})}
    assert out["extension/blender"]["needs"] == [] and out["extension/blender"]["latest"] == "0.1.0"
    assert out["extension/resolve"]["needs"] == ["update"] and out["node"]["needs"] == ["update"]


def test_the_node_is_behind_only_by_its_commit():
    """patchbay, thread 2255 [2366]: in production core knows its commit, and a node part without a
    version (or with "0.1.0") made GET …/health answer 500 / look outdated."""
    from messageboard.server.node_health import _with_core

    sha = "91cb5c3e0f1a2b3c4d5e6f708192a3b4c5d6e7f8"
    for version, needs in ((None, []), ("0.1.0", []), ("91cb5c3", []), (sha, []), ("0bb8a6b", ["update"])):
        part = {"id": "node", "kind": "node", "needs": [], **({"version": version} if version else {})}
        assert _with_core([part], {"node": sha})[0]["needs"] == needs, version


def test_the_summary_shortens_commits():
    """patchbay, thread 2255 [2369]: 40-character commits ran off a phone."""
    from messageboard.server.node_health import summary

    node = {"machine": "studio", "stale": False, "parts": [
        {"id": "node", "kind": "node", "version": "731eb13e273a0936cb0eeb13a24f93867bddbcf3",
         "latest": "3a784f90102773b4251581d549512d6d5754002f", "needs": ["update"]},
        {"id": "client/claude", "kind": "client", "name": "claude", "version": "2.1.284", "latest": "2.1.289",
         "needs": ["update"]}]}
    assert summary(node) == "studio: outdated: node 731eb13 → 3a784f9, claude 2.1.284 → 2.1.289"
