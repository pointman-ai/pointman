"""Agents asking a machine's extension for work over MCP (docs/dev/extensions.md): create_job
queues a job for a node that has the extension, get_job follows it."""

from tests.test_board import call, channel_id, env, mcp  # noqa: F401  (env is a fixture)
from tests.test_typed_mcp import line
from tests.test_v1 import machine_ref as machine


def test_create_a_job_and_follow_it(env):  # noqa: F811
    c, scene, mac, james = env["client"], env["scene"], env["mac"], env["james"]
    tools = {t["name"]: t for t in mcp(c, scene, "tools/list")["result"]["tools"]}
    assert "blender.render: Render (Blender)" in tools["create_job"]["description"]
    assert "get_job" in tools

    # no machine has Blender yet: it still queues, for any machine
    text, err = call(c, scene, "create_job", kind="blender.render", params={"extension": {"file": "/loft/shot.blend"}})
    assert not err and line(text, "state") == "queued" and "machine:" not in text, text

    # the RTX box's node says Blender is running there; the studio Mac is a machine core knows, without it (TYPES-19)
    nixos, _ = machine(env, "nixos"), machine(env, "studio")
    hb = {"hostname": "nixos", "extensions": [{"id": "blender", "version": "0.1.0", "state": "running"}]}
    assert c.post("/api/agent/heartbeat", json={"info": hb}, headers=mac).status_code == 200

    general = channel_id(c, james, "general")
    root = c.post(f"/api/channels/{general}/messages", json={"body": "Loft renders", "title": "Loft"},
                  headers=james).json()
    text, err = call(c, scene, "create_job", kind="blender.render", machine="nixos", thread=root["id"],
                     params={"extension": {"file": "/loft/shot.blend", "frames": "1-250"}})
    assert not err and line(text, "machine") == f"nixos ({nixos['id']})" \
        and f'"thread_id":{root["id"]}' in line(text, "extension")
    rid = int(line(text, "id").removeprefix("job_"))

    # mistakes say what would work
    text, err = call(c, scene, "create_job", kind="blender.render", machine="studio",
                     params={"extension": {"file": "/x"}})
    assert err and "job.machine: studio isn't running Blender right now. Machines that are: nixos" in text, text
    text, err = call(c, scene, "create_job", kind="blender.render", params={"extension": {}})
    assert err and "job.params: blender.render: 'file' is a required property" in text, text
    text, err = call(c, scene, "create_job", kind="blender.explode")
    assert err and "unknown kind 'blender.explode'. Extensions' commands: " in text and "resolve.render" in text, text

    # the first request named no machine, so any node with Blender may take it; the second is nixos's alone
    first = c.post("/api/requests/claim", json={"kinds": ["blender.render"], "machine": "studio"}, headers=mac).json()
    assert first["id"] == rid - 1
    assert c.post("/api/requests/claim", json={"kinds": ["blender.render"], "machine": "studio"},
                  headers=mac).json() is None
    got = c.post("/api/requests/claim", json={"kinds": ["blender.render"], "machine": "nixos"}, headers=mac).json()
    assert got["id"] == rid and got["params"] == {"file": "/loft/shot.blend", "frames": "1-250", "thread_id": root["id"]}

    c.patch(f"/api/requests/{rid}", json={"progress": 48, "message": "render: 120 of 250 frames, 52 s a frame"},
            headers=mac)
    text, _ = call(c, scene, "get_job", job=rid)
    assert (line(text, "id"), line(text, "kind"), line(text, "state")) == (f"job_{rid}", "blender.render", "running")
    assert line(text, "progress") == "48" and line(text, "message") == "render: 120 of 250 frames, 52 s a frame", text
