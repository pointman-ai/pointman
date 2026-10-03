"""Agents asking a machine's extension for work over MCP (docs/dev/extensions.md): run_on_machine
queues a request for a node that has the extension, request_status follows it."""

from tests.test_board import call, channel_id, env, mcp  # noqa: F401  (env is a fixture)


def test_run_on_machine_and_follow_it(env):  # noqa: F811
    c, scene, mac, james = env["client"], env["scene"], env["mac"], env["james"]
    tools = {t["name"]: t for t in mcp(c, scene, "tools/list")["result"]["tools"]}
    assert "blender.render: Render (Blender)" in tools["run_on_machine"]["description"]
    assert "request_status" in tools

    # no machine has Blender yet: it still queues, and says it waits
    text, err = call(c, scene, "run_on_machine", command="blender.render", params={"file": "/loft/shot.blend"})
    assert not err and "once a machine running Blender is online" in text

    # the RTX box's node says Blender is running there
    hb = {"hostname": "nixos", "extensions": [{"id": "blender", "version": "0.1.0", "state": "running"}]}
    assert c.post("/api/agent/heartbeat", json={"info": hb}, headers=mac).status_code == 200

    general = channel_id(c, james, "general")
    root = c.post(f"/api/channels/{general}/messages", json={"body": "Loft renders", "title": "Loft"},
                  headers=james).json()
    text, err = call(c, scene, "run_on_machine", command="blender.render", machine="nixos", thread_id=root["id"],
                     params={"file": "/loft/shot.blend", "frames": "1-250"})
    assert not err and "to run on nixos" in text and f"posted in thread {root['id']}" in text
    rid = int(text.split("Request ")[1].split(":")[0])

    # mistakes say what would work
    text, err = call(c, scene, "run_on_machine", command="blender.render", machine="studio", params={"file": "/x"})
    assert err and "Machines that are: nixos" in text
    text, err = call(c, scene, "run_on_machine", command="blender.render", params={})
    assert err and "'file' is a required property" in text
    text, err = call(c, scene, "run_on_machine", command="blender.explode")
    assert err and "- resolve.render" in text

    # the first request named no machine, so any node with Blender may take it; the second is nixos's alone
    first = c.post("/api/requests/claim", json={"kinds": ["blender.render"], "machine": "studio"}, headers=mac).json()
    assert first["id"] == rid - 1
    assert c.post("/api/requests/claim", json={"kinds": ["blender.render"], "machine": "studio"},
                  headers=mac).json() is None
    got = c.post("/api/requests/claim", json={"kinds": ["blender.render"], "machine": "nixos"}, headers=mac).json()
    assert got["id"] == rid and got["params"] == {"file": "/loft/shot.blend", "frames": "1-250", "thread_id": root["id"]}

    c.patch(f"/api/requests/{rid}", json={"progress": 48, "message": "render: 120 of 250 frames, 52 s a frame"},
            headers=mac)
    text, _ = call(c, scene, "request_status", request_id=rid)
    assert text.startswith(f"Request {rid} · blender.render · running · 48%")
    assert "120 of 250 frames" in text
