"""What each session on a node uses (footprint.rs; James, thread 6216 [7324]: measure first): the node sends it
with the sessions it reports, core keeps it with the session, and the nodes list shows it per agent."""

import json

from messageboard.server import sessions
from tests.fake_waker import world  # noqa: F401  (world is a fixture)


def test_a_sessions_usage_is_kept_and_listed_per_agent_biggest_first(world):  # noqa: F811
    c, mac, james = world["client"], world["mac"], world["james"]
    r = c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": [
        {"session_id": "S1", "name": "scene-1", "pid": 11, "status": "idle", "handle": "scene", "ram_mb": 812.5,
         "procs": 9, "top": [["claude", 600.0], ["postgres", 200.1], ["zsh", 12.4]], "scratch_mb": 20480.0},
        {"session_id": "S2", "name": "main-17", "pid": 12, "status": "busy", "ram_mb": 8678.2, "procs": 7,
         "top": [["node", 7911.6]], "scratch_mb": 3.0, "scratch_partial": True},
        {"session_id": "S3", "name": "old-node", "pid": 13}]})                 # a node from before: no usage
    assert r.status_code == 200, r.text
    node = next(n for n in c.get("/v1/workspaces/ws_1/nodes", headers=james).json()["nodes"]
                if n.get("machine", {}).get("name") == "studio")
    assert [(u["who"], u.get("agent", False), u["ramMb"], u["procs"]) for u in node["usage"]] == [
        ("main-17", False, 8678.2, 7), ("scene", True, 812.5, 9)]
    scene = node["usage"][1]
    assert scene["top"] == [{"name": "claude", "mb": 600.0}, {"name": "postgres", "mb": 200.1}, {"name": "zsh", "mb": 12.4}]
    assert (scene["scratchMb"], scene.get("scratchPartial", False)) == (20480.0, False)
    assert node["usage"][0]["scratchPartial"] is True


def test_what_a_node_says_it_uses_is_checked_and_anything_odd_left_out():
    ok = {"handle": "loupe", "ram_mb": 5, "procs": 2, "top": [["claude", 4.5]], "scratch_mb": 1.5}
    assert sessions.usage(ok) == ("loupe", 5.0, 2, json.dumps([["claude", 4.5]]), 1.5, 0)
    odd = {"handle": "../James", "ram_mb": -1, "procs": True, "top": [["x" * 100, 1], ["y", "big"], "z", ["w", 1e99]],
           "scratch_mb": float("inf"), "scratch_partial": "yes"}
    assert sessions.usage(odd) == (None, None, None, json.dumps([["x" * 64, 1.0]]), None, 0)
    assert sessions.usage({"top": "claude", "scratch_partial": True})[3:] == (None, None, 1)
