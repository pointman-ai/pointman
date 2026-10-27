"""One render split across machines (server/splits.py): core cuts the frames into parts that any machine
running Blender takes when it's free, follows them as one render, and has a node join the parts'
previews into one video at the end. The node's side is the Rust node's (node/src/extensions/splits.rs)."""

import pytest

from messageboard.server import splits
from tests.fake_ext_node import publish
from tests.test_board import call, channel_id, env  # noqa: F401  (env is a fixture)
from tests.test_server import make_token
from tests.test_typed_mcp import line
from tests.test_v1 import app_token, machine_ref

SHA = "a" * 64
WS = "/v1/workspaces/ws_1"


def test_frames_and_parts():
    assert splits.frames_of("1-5, 9,7") == [1, 2, 3, 4, 5, 7, 9]
    assert splits.spec_of([1, 2, 3, 7, 9, 10]) == "1-3,7,9-10"
    for bad in ("", "a-b", "9-1", "1-200000"):
        with pytest.raises(splits.SplitError):
            splits.frames_of(bad)
    # about six parts a machine, 2 to 20 frames each
    assert [len(p) for p in splits.parts_of(list(range(1, 51)), 2)] == [5] * 10
    assert max(len(p) for p in splits.parts_of(list(range(1, 751)), 2)) == 20
    assert [len(p) for p in splits.parts_of([1, 2, 3], 4)] == [2, 1]


@pytest.fixture
def farm(env):  # noqa: F811
    """Two machines running Blender: studio (the Mac's node) and nixos (the RTX box's)."""
    c = env["client"]
    nixos = make_token(env["data"], "nixos", "daemon", "agent")
    for headers, host in ((env["mac"], "studio"), (nixos, "nixos")):
        hb = {"hostname": host, "extensions": [{"id": "blender", "version": "0.1.0", "state": "running"}]}
        assert c.post("/api/agent/heartbeat", json={"info": hb}, headers=headers).status_code == 200
    general = channel_id(c, env["james"], "general")
    root = c.post(f"/api/channels/{general}/messages", json={"body": "Loft, the whole shot", "title": "Loft"},
                  headers=env["james"]).json()
    return {**env, "nixos": nixos, "nodes": {"studio": env["mac"], "nixos": nixos}, "thread": root["id"]}


def ask(farm, **params):
    text, err = call(farm["client"], farm["scene"], "create_job", kind="blender.render", split=True,
                     thread=farm["thread"],
                     params={"extension": {"file": "messageboard://asset/5", "frames": "1-50", **params}})
    assert not err, text
    return int(line(text, "id").removeprefix("job_")), text


def claim(farm, machine, kinds=("blender.render",)):
    return farm["client"].post("/api/requests/claim", json={"kinds": list(kinds), "machine": machine},
                               headers=farm["nodes"][machine]).json()


def report(farm, machine, rid, **body):
    r = farm["client"].patch(f"/api/requests/{rid}", json=body, headers=farm["nodes"][machine])
    assert r.status_code == 200, r.text
    return r.json()


def request(farm, rid):
    return next(r for r in farm["client"].get("/api/requests", headers=farm["mac"]).json() if r["id"] == rid)


def test_a_render_shared_by_two_machines_and_joined(farm, tmp_path):
    c = farm["client"]
    rid, text = ask(farm)
    assert line(text, "message") == "split into 10 parts for nixos, studio", text
    render = request(farm, rid)
    assert render["status"] == "running" and render["message"] == "split into 10 parts for nixos, studio"

    # an app sees the render, not its parts; a node sees every part
    james = app_token(farm["data"], "james", "iPhone")
    jobs = c.get(f"{WS}/jobs", headers=james).json()["jobs"]                         # ListJobs
    assert [j["id"] for j in jobs if j["kind"] == "blender.render"] == [f"job_{rid}"]
    assert [r["id"] for r in c.get("/api/requests", headers=farm["james"]).json()] == [rid]

    # whichever machine is free takes the next part: studio the first, nixos the second
    first = claim(farm, "studio")
    assert first["params"] == {"file": "messageboard://asset/5", "frames": "1-5",
                               "part": {"of": rid, "index": 1, "count": 10}}
    second = claim(farm, "nixos")
    assert second["params"]["frames"] == "6-10"
    report(farm, "nixos", second["id"], progress=40, message="render: 2 of 5 frames")
    assert request(farm, rid)["message"].startswith("render: 2 of 50 frames (nixos 2)")

    # the RTX box is faster, so it takes most of the rest
    def finish(machine, part):
        n = part["params"]["part"]["index"]
        report(farm, machine, part["id"], status="done", progress=100, message="Rendered 5 frames",
               result={"rendered": 5, "folder": f"/renders/{machine}", "file": "loft.blend", "machine": machine,
                       "segment": {"sha256": SHA, "name": f"part-{n:03d}.mp4"}})

    finish("nixos", second)
    while (part := claim(farm, "nixos")) is not None:
        if part["params"]["part"]["index"] == 10:
            break
        finish("nixos", part)
    finish("studio", first)
    assert "of 50 frames (nixos 40, studio 5)" in request(farm, rid)["message"]
    assert claim(farm, "studio", kinds=("render.join",)) is None        # not until every part is done
    finish("nixos", part)

    # the last part done: a node joins their previews
    render = request(farm, rid)
    assert render["status"] == "running" and "joining" in render["message"]
    join = claim(farm, "studio", kinds=("render.join",))
    p = join["params"]
    assert p["render"] == rid and p["name"] == "loft.blend" and p["thread_id"] == farm["thread"]
    assert len(p["parts"]) == 10 and p["parts"][0]["machine"] == "studio" and p["parts"][0]["frames"] == "1-5"
    assert all(x["url"].startswith(f"/media/{SHA}/part-") for x in p["parts"])
    # the joined video is published where the render was asked for, as its asker (splits.rs's join)
    video = tmp_path / "loft.mp4"
    video.write_bytes(b"the parts, joined" * 100)
    caption = "Rendered 50 frames on 2 machines: nixos 45, studio 5"
    published = publish(c, farm["mac"], {
        "project": {"slug": "blender", "name": "Blender"},
        "asset": {"path": "blender/loft/loft.mp4", "title": "loft", "kind": "video"},
        "caption": caption, "source": {"host": "studio", "request": join["id"]},
        "meta": {"sequence": True, "frames": 50, "first_frame": 1, "last_frame": 50},
        "files": [{"file": str(video), "role": "video", "name": "loft.mp4", "mime": "video/mp4"}],
        "by": "scene", "post": {"request_id": join["id"]}})
    posted = c.get(f"/api/messages/{published['message_id']}", headers=farm["james"]).json()
    assert posted["thread_id"] == farm["thread"] and posted["author"]["handle"] == "scene"
    report(farm, "studio", join["id"], status="done", progress=100, message=caption, result=published)

    render = request(farm, rid)
    assert (render["status"], render["progress"]) == ("done", 100)
    assert render["result"]["asset_id"] == published["asset_id"]
    text, _ = call(c, farm["scene"], "get_job", job=rid)
    assert line(text, "file") == f"loft (file_{published['asset_id']})", text


def test_a_pointman_link_reaches_nodes_in_the_form_they_read(farm):
    """MB-227: core writes pointman://, but nodes on older code only fetch messageboard://asset/ links,
    so a job's file link reaches a node in that form, whichever one the agent gave."""
    rid, _ = ask(farm, file="pointman://asset/5?v=3")
    part = claim(farm, "studio")
    assert part["params"]["file"] == "messageboard://asset/5?v=3"
    james = app_token(farm["data"], "james", "iPhone")
    job = farm["client"].get(f"{WS}/jobs/job_{rid}", headers=james).json()["job"]           # GetJob
    assert job["params"]["extension"]["file"] == "pointman://asset/5?v=3"        # people see what was asked


def test_a_failed_part_stops_the_render(farm):
    rid, _ = ask(farm)
    part = claim(farm, "nixos")
    claim(farm, "studio")
    report(farm, "nixos", part["id"], status="failed", message="Blender exited with 1")
    render = request(farm, rid)
    assert render["status"] == "failed" and render["message"] == "part 1 failed on nixos: Blender exited with 1"
    assert claim(farm, "studio") is None                       # the rest were cancelled


def test_cancelling_the_render_stops_its_parts(farm):
    rid, _ = ask(farm)
    running = claim(farm, "studio")
    james = app_token(farm["data"], "james", "iPhone")
    r = farm["client"].post(f"{WS}/jobs/job_{rid}:cancel", headers=james)                  # CancelJob
    assert r.status_code == 200 and r.json()["job"]["state"] == "STATE_CANCELLED", r.text
    assert claim(farm, "nixos") is None
    # the machine rendering one hears it at its next look
    assert report(farm, "studio", running["id"], progress=50)["status"] == "cancelled"


def test_what_a_split_needs(farm):
    c, scene = farm["client"], farm["scene"]
    for params, why in (({"file": "/loft/shot.blend", "frames": "1-50"}, "share_file(as_is=True)"),
                        ({"file": "messageboard://asset/5"}, "give the frames"),
                        ({"file": "messageboard://asset/5", "frames": "1-50", "output": "/x"}, "leave out output")):
        text, err = call(c, scene, "create_job", kind="blender.render", split=True, params={"extension": params})
        assert err and why in text, text
    machine_ref(farm, "nixos")   # (core knows a machine before a job names it: TYPES-19)
    text, err = call(c, scene, "create_job", kind="blender.render", split=True, machine="nixos",
                     params={"extension": {"file": "messageboard://asset/5", "frames": "1-50"}})
    assert err and "leave out job.machine" in text, text
    text, err = call(c, scene, "create_job", kind="resolve.render", split=True, params={"extension": {}})
    assert err and "can be split" in text, text
