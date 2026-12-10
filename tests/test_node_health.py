"""Node health (node_health.py, v1/health.py; thread 2255): nodes report their parts, core says what
needs doing, and a fix is a job for the node."""

import pytest

from messageboard.server import db, names
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_v1 import app_token, machine_ref as machine

pytestmark = pytest.mark.both_cores     # the Rust core's first calls (tests/both_cores.py)

WS = "/v1/workspaces/ws_1"
PARTS = [
    {"id": "node", "kind": "node", "version": "0.1.0", "state": "ok"},
    {"id": "harness/claude", "kind": "harness", "name": "claude", "version": "2.1.2", "latest": "2.1.4", "state": "ok",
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
    studio = machine(env, "studio")
    r = c.post("/v1/node/health", json={"machine": "studio", "parts": PARTS}, headers=mac)
    assert r.status_code == 200, r.text
    # only a node reports, and only what makes sense
    assert c.post("/v1/node/health", json={"machine": "studio", "parts": PARTS}, headers=james).status_code == 403
    bad = c.post("/v1/node/health", json={"machine": "studio", "parts": [{"id": "x", "kind": "mcp", "needs": "auth"}]},
                 headers=mac)
    assert bad.status_code == 400 and "needs" in bad.json()["error"]["message"]

    got = c.get(f"{WS}/health", headers=james).json()
    nodes = got["health"]
    assert [n["machine"] for n in nodes] == [studio] and not nodes[0].get("stale")
    parts = {p["id"]: p for p in nodes[0]["parts"]}
    # only what needs something (or is failing); core adds blender's latest from its catalogue
    assert set(parts) == {"harness/claude", "extension/blender", "mcp/linear", "extension/swap/work"}
    assert parts["extension/blender"]["latest"] == "0.1.1" and parts["extension/blender"]["needs"] == ["ACTION_UPDATE"]
    handles = {m["id"]: m["handle"] for m in got["linked"]["members"]}
    assert handles[parts["mcp/linear"]["person"]["id"]] == "scene" and parts["mcp/linear"]["person"]["name"] == "scene"
    assert parts["extension/swap/work"]["parent"] == "extension/swap"
    assert nodes[0]["summary"] == ("studio: outdated: claude 2.1.2 → 2.1.4, extension/blender 0.0.9 → 0.1.1 · "
                                   "needs sign-in: linear (@scene), extension/swap/work (@james)")
    everything = c.get(f"{WS}/health", params={"all": True}, headers=james).json()["health"][0]["parts"]
    assert len(everything) == 6
    # a new report replaces the last
    c.post("/v1/node/health", json={"machine": "studio", "parts": PARTS[:1]}, headers=mac)
    assert c.get(f"{WS}/health", headers=james).json()["health"][0]["summary"] == "studio: all up to date"


def test_a_later_nodes_report_keeps_what_core_knows(env):  # noqa: F811
    """types.md's rule 4: an action or a field from a later node is left out, and the rest of its part kept."""
    c, james, mac = env["client"], env["james"], env["mac"]
    later = {"id": "mcp/linear", "kind": "mcp", "name": "linear", "state": "degraded", "needs": ["reinstall", "auth"],
             "for": "scene", "why": "401 from the server", "colour": "red"}
    r = c.post("/v1/node/health", json={"machine": "studio", "parts": [PARTS[0], later], "uptime": 9}, headers=mac)
    assert r.status_code == 200, r.text
    got = c.get(f"{WS}/health", params={"all": True}, headers=james).json()["health"][0]["parts"]
    parts = {p["id"]: p for p in got}
    assert set(parts) == {"node", "mcp/linear"}
    part = parts["mcp/linear"]
    assert (part["needs"], part["name"], part["why"]) == (["ACTION_AUTH"], "linear", "401 from the server"), part
    assert "state" not in part and "colour" not in part, part         # a state it doesn't know reads as unset


def test_fixes_are_jobs_for_who_may_make_them(env):  # noqa: F811
    c, james, mac, scene = env["client"], env["james"], env["mac"], env["scene"]
    studio, _ = machine(env, "studio"), machine(env, "laptop")
    c.post("/v1/node/health", json={"machine": "studio", "parts": PARTS}, headers=mac)
    fix = lambda h, *items: c.post(f"{WS}/health:fix", headers=h, json={"fixes": [  # noqa: E731
        {"machine": {"name": m}, "part": part, "action": f"ACTION_{action.upper()}"} for m, part, action in items]})
    # owners update; a sign-in is its person's; all or nothing
    r = fix(james, ("studio", "harness/claude", "update"), ("studio", "extension/swap/work", "auth"))
    assert r.status_code == 200, r.text
    jobs = r.json()["jobs"]
    assert [(j["part"], j["action"]) for j in jobs] == [("harness/claude", "ACTION_UPDATE"),
                                                        ("extension/swap/work", "ACTION_AUTH")]
    assert fix(james, ("studio", "mcp/linear", "auth")).status_code == 403          # scene's to do
    assert fix(scene, ("studio", "mcp/linear", "auth")).status_code == 200
    assert fix(scene, ("studio", "harness/claude", "update")).status_code == 403     # not an owner
    r = fix(james, ("studio", "harness/claude", "restart"))
    assert r.status_code == 400 and "doesn't need 'restart'" in r.json()["error"]["message"]
    assert fix(james, ("laptop", "harness/claude", "update")).status_code == 400
    # the node takes them as jobs, with what to fix and for whom
    conn = db.connect(env["data"] / "board.db")
    try:
        rows = conn.execute(f"SELECT kind, {names.machine_named('machine_id')}, params FROM requests WHERE kind = 'health.fix' ORDER BY id").fetchall()
    finally:
        conn.close()
    params = [db.loads(r["params"]) for r in rows]
    assert [r["machine"] for r in rows] == ["studio"] * 3
    assert params[1]["person"] == "james" and params[2]["person"] == "scene" and params[0]["force"] is False
    # check now: a health.check job per node
    r = c.post(f"{WS}/health:check", json={}, headers=james)
    assert r.status_code == 200 and [j["machine"] for j in r.json()["jobs"]] == [studio], r.text
    # guests read, don't fix
    guest = app_token(env["data"], "scene", "x")
    conn = db.connect(env["data"] / "board.db")
    try:
        conn.execute("UPDATE workspace_members SET role = 'guest' WHERE member_id = "
                     "(SELECT id FROM members WHERE handle = 'scene')")
    finally:
        conn.close()
    assert c.get(f"{WS}/health", headers=guest).status_code == 200
    assert fix(guest, ("studio", "mcp/linear", "auth")).status_code == 403


def test_only_a_newer_version_is_an_update():
    """loupe, thread 2255 [2330]: Blender 0.3.0 installed against the catalogue's 0.1.0 isn't behind."""
    from messageboard.server.node_health import _with_core, newer

    assert newer("0.10.0", "0.9.2") and newer("1.0.0", "1.0.0-rc1") and not newer("0.1.0", "0.3.0")
    assert not newer("1.2", "1.2.0") and newer("abc123", "def456")
    parts = [{"id": "extension/blender", "kind": "extension", "version": "0.3.0", "needs": []},
             {"id": "extension/resolve", "kind": "extension", "version": "0.0.9", "needs": []},
             {"id": "node", "kind": "node", "version": "aaaaaaa", "needs": []}]
    out = {p["id"]: p for p in _with_core(parts, {"blender": "0.1.0", "resolve": "0.1.0"})}
    assert out["extension/blender"]["needs"] == [] and out["extension/blender"]["latest"] == "0.1.0"
    assert out["extension/resolve"]["needs"] == ["update"] and out["node"]["needs"] == []


def test_the_node_says_itself_whether_its_commit_is_behind(env, monkeypatch):  # noqa: F811
    """Core can't order two commits, so a node ahead of core read as outdated (thread 2484 [2616]). Core
    sends its commit in the reply, and the node's part (its own latest and needs) is left as it says."""
    from messageboard.server import github_evidence
    from messageboard.server.node_health import _with_core

    behind = {"id": "node", "kind": "node", "version": "0bb8a6b", "latest": "91cb5c3", "needs": ["update"]}
    ahead = {"id": "node", "kind": "node", "version": "5a9d4d9", "needs": []}
    assert _with_core([behind, ahead], {})[0]["needs"] == ["update"] and _with_core([ahead], {})[0]["needs"] == []
    sha = "91cb5c3e0f1a2b3c4d5e6f708192a3b4c5d6e7f8"
    monkeypatch.setattr(github_evidence, "deployed_commit", lambda *a: sha)
    r = env["client"].post("/v1/node/health", json={"machine": "studio", "parts": PARTS}, headers=env["mac"])
    assert r.status_code == 200 and r.json()["commit"] == sha


def test_the_summary_shortens_commits():
    """patchbay, thread 2255 [2369]: 40-character commits ran off a phone."""
    from messageboard.server.node_health import summary

    node = {"machine": "studio", "stale": False, "parts": [
        {"id": "node", "kind": "node", "version": "731eb13e273a0936cb0eeb13a24f93867bddbcf3",
         "latest": "3a784f90102773b4251581d549512d6d5754002f", "needs": ["update"]},
        {"id": "harness/claude", "kind": "harness", "name": "claude", "version": "2.1.284", "latest": "2.1.289",
         "needs": ["update"]}]}
    assert summary(node) == "studio: outdated: node 731eb13 → 3a784f9, claude 2.1.284 → 2.1.289"


def test_core_serves_pointman_for_each_platform(env, tmp_path, monkeypatch):  # noqa: F811
    """MB-191 (James, thread 2255 [2919]): core serves the Rust `pointman` per platform, the image's
    Linux build and the Mac's that the deploy sent (that one wins, with its own commit), to nodes only."""
    import hashlib

    from messageboard.server import github_evidence
    from messageboard.server.v1 import health

    c, james, mac = env["client"], env["james"], env["mac"]
    image, sent = tmp_path / "node-dist", tmp_path / "node-bin"
    monkeypatch.setattr(health, "BINARIES", [image, sent])
    monkeypatch.setattr(github_evidence, "deployed_commit", lambda *a: "a" * 40)
    r = c.get("/v1/node/binary/x86_64-linux", headers=mac)
    assert r.status_code == 404 and "it has: none" in r.text
    image.mkdir()
    sent.mkdir()
    (image / "pointman-x86_64-linux").write_bytes(b"ELF linux")
    (image / "pointman-aarch64-macos").write_bytes(b"old mac")
    (sent / "pointman-aarch64-macos").write_bytes(b"Mach-O mac")
    (sent / "pointman-aarch64-macos.commit").write_text("b" * 40 + "\n")
    (sent / "pointman-riscv64-linux").write_bytes(b"not a platform core serves")
    r = c.get("/v1/node/binary/x86_64-linux", headers=mac)
    assert r.status_code == 200 and r.content == b"ELF linux"
    assert r.headers["X-MB-SHA256"] == hashlib.sha256(b"ELF linux").hexdigest()
    assert r.headers["X-MB-Version"] == "a" * 40 and 'filename="pointman"' in r.headers["content-disposition"]
    r = c.get("/v1/node/binary/aarch64-macos", headers=mac)
    assert r.content == b"Mach-O mac" and r.headers["X-MB-Version"] == "b" * 40
    r = c.get("/v1/node/binary/riscv64-linux", headers=mac)
    assert r.status_code == 404 and "it has: aarch64-macos, x86_64-linux" in r.text
    assert c.get("/v1/node/binary/..%2F..%2Fetc%2Fpasswd", headers=mac).status_code == 404
    assert c.get("/v1/node/binary/x86_64-linux", headers=james).status_code == 403   # nodes only
    # a health report's answer names them too, so a Rust node knows whether it runs core's (MB-350)
    r = c.post("/v1/node/health", headers=mac, json={"machine": "studio", "parts": []})
    assert r.status_code == 200, r.text
    assert r.json()["binaries"] == {
        "aarch64-macos": {"sha256": hashlib.sha256(b"Mach-O mac").hexdigest(), "version": "b" * 40},
        "x86_64-linux": {"sha256": hashlib.sha256(b"ELF linux").hexdigest(), "version": "a" * 40}}


def test_an_extension_kept_to_a_range_is_behind_only_within_it():
    """`pointman add rota==0.6.0` (thread 2255 [3342]): the node reports the range as `want`, and core's
    latest for it is the newest version in that range, so a pinned extension isn't outdated forever."""
    from messageboard.server.node_health import _with_core

    every = {"rota": ["0.7.0", "0.6.0", "0.5.0"]}
    parts = [{"id": "extension/rota", "kind": "extension", "version": "0.5.0", "needs": [], "want": "<0.7"},
             {"id": "extension/kept", "kind": "extension", "version": "0.6.0", "needs": [], "want": "==0.6.0"},
             {"id": "extension/none", "kind": "extension", "version": "0.6.0", "needs": [], "want": ">=0.9"}]
    cat = {"rota": "0.7.0", "kept": "0.7.0", "none": "0.7.0"}
    out = {p["id"]: p for p in _with_core(parts, cat, {**every, "kept": every["rota"], "none": every["rota"]})}
    assert (out["extension/rota"]["latest"], out["extension/rota"]["needs"]) == ("0.6.0", ["update"])
    assert out["extension/rota"]["why"] == "0.5.0 → 0.6.0"
    assert (out["extension/kept"]["latest"], out["extension/kept"]["needs"]) == ("0.6.0", [])
    assert (out["extension/none"]["latest"], out["extension/none"]["needs"]) == (None, [])
    # without a range, the catalogue's newest, as before
    free = _with_core([{**parts[0], "want": None}], cat, every)[0]
    assert (free["latest"], free["needs"]) == ("0.7.0", ["update"])
