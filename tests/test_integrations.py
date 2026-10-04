"""A workspace's integrations in one list (v1/integrations.py), as Settings › Integrations shows them."""

from tests.test_board import channel_id, env  # noqa: F401  (env is a fixture)
from tests.test_v1 import app_token


def test_the_list(env, monkeypatch):  # noqa: F811
    c, mac = env["client"], env["mac"]
    james = app_token(env["data"], "james", "iPhone")

    def listed():
        r = c.get("/v1/workspaces/ws_1/integrations", headers=james)
        assert r.status_code == 200, r.text
        return {i["id"]: i for i in r.json()}

    first = listed()
    assert {"resolve", "blender", "github", "claude_design", "spacesheep"} <= set(first)
    assert first["blender"]["kind"] == "extension" and first["blender"]["state"] == "available"
    assert {"extensions": [".blend"], "open_with": "Blender", "preview": "blender.preview"} in first["blender"]["files"]
    assert "sequence" in first["blender"]["outputs"]
    assert first["github"]["state"] == "not_connected" and first["claude_design"]["kind"] == "login"
    sheep = first["spacesheep"]
    assert sheep["kind"] == "mcp" and sheep["detail"]["server"] == "https://mcp.spacesheep.dev/mcp"
    assert sheep["detail"]["sign_in"] == "/v1/workspaces/ws_1/integrations/spacesheep/sign-in"

    # a Python node: Blender as an extension, Resolve through its built-in bridge
    info = {"hostname": "studio", "resolve": {"connected": True, "project": "Loft Video"},
            "extensions": [{"id": "blender", "version": "0.1.0", "state": "running",
                            "events": {"blender.status": {"installed": True, "gpu_users": [{"name": "DaVinci Resolve"}]}}}]}
    c.post("/api/agent/heartbeat", json={"info": info}, headers=mac)
    now = listed()
    blender = now["blender"]
    assert blender["state"] == "ready"
    assert blender["nodes"] == [{"machine": "studio", "node": None, "via": "heartbeat", "version": "0.1.0",
                                 "state": "running", "status": {"installed": True,
                                                                "gpu_users": [{"name": "DaVinci Resolve"}]}}]
    assert now["resolve"]["state"] == "ready" and now["resolve"]["nodes"][0]["status"]["project"] == "Loft Video"
    assert now["claude_design"]["state"] == "unknown"

    # the agent registry says scene is resident on studio: it can make designs
    from messageboard.server import db
    conn = db.connect(env["data"] / "board.db")
    scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()["id"]
    conn.execute("""INSERT INTO agent_settings (member_id, workspace_id, machine, client, resident, source, updated_at)
                    VALUES (?, 1, 'studio', 'claude', 1, 'node', 0)""", (scene,))
    conn.close()
    design = listed()["claude_design"]
    assert design["state"] == "ready" and design["detail"]["agents"] == [{"handle": "scene", "machine": "studio"}]

    monkeypatch.setenv("MB_GITHUB_WEBHOOK_SECRET", "s")
    ch = channel_id(c, env["james"], "general")
    c.post("/v1/workspaces/ws_1/github/follows", json={"repo": "jamescalam/message-board", "channel": f"ch_{ch}"},
           headers=james)
    gh = listed()["github"]
    assert gh["state"] == "ready" and gh["detail"]["follows"][0]["repo"] == "jamescalam/message-board"
