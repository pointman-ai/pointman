"""One render split across machines (server/splits.py, agent/extensions.py): core cuts the frames into
parts that any machine running Blender takes when it's free, follows them as one render, and has a
node join the parts' previews into one video at the end."""

import io
import json
import zipfile
from pathlib import Path
from types import SimpleNamespace

import httpx
import pytest
from PIL import Image

from messageboard.agent import extensions as node_ext
from messageboard.agent import media, sequences
from messageboard.extensions.host import Output, Result
from messageboard.server import splits
from tests.test_board import call, channel_id, env  # noqa: F401  (env is a fixture)
from tests.test_server import make_token
from tests.test_v1 import app_token

SHA = "a" * 64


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
    text, err = call(farm["client"], farm["scene"], "run_on_machine", command="blender.render", split=True,
                     thread_id=farm["thread"], params={"file": "messageboard://asset/5", "frames": "1-50", **params})
    assert not err, text
    return int(text.split("Request ")[1].split(":")[0]), text


def claim(farm, machine, kinds=("blender.render",)):
    return farm["client"].post("/api/requests/claim", json={"kinds": list(kinds), "machine": machine},
                               headers=farm["nodes"][machine]).json()


def report(farm, machine, rid, **body):
    r = farm["client"].patch(f"/api/requests/{rid}", json=body, headers=farm["nodes"][machine])
    assert r.status_code == 200, r.text
    return r.json()


def request(farm, rid):
    return next(r for r in farm["client"].get("/api/requests", headers=farm["mac"]).json() if r["id"] == rid)


def test_a_render_shared_by_two_machines_and_joined(farm):
    c = farm["client"]
    rid, text = ask(farm)
    assert "split into 10 parts" in text and "nixos, studio" in text
    render = request(farm, rid)
    assert render["status"] == "running" and render["message"] == "split into 10 parts for nixos, studio"

    # an app sees the render, not its parts; a node sees every part
    james = app_token(farm["data"], "james", "iPhone")
    jobs = c.get("/v1/workspaces/ws_1/jobs", headers=james).json()["items"]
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
    report(farm, "studio", join["id"], status="done", progress=100, message="Rendered 50 frames on 2 machines",
           result={"asset_id": 7})

    render = request(farm, rid)
    assert (render["status"], render["progress"], render["result"]) == ("done", 100, {"asset_id": 7})
    text, _ = call(c, farm["scene"], "request_status", request_id=rid)
    assert "published: pointman://asset/7" in text


def test_a_pointman_link_reaches_nodes_in_the_form_they_read(farm):
    """MB-227: core writes pointman://, but nodes on older code only fetch messageboard://asset/ links,
    so a job's file link reaches a node in that form, whichever one the agent gave."""
    rid, _ = ask(farm, file="pointman://asset/5?v=3")
    part = claim(farm, "studio")
    assert part["params"]["file"] == "messageboard://asset/5?v=3"
    james = app_token(farm["data"], "james", "iPhone")
    job = farm["client"].get(f"/v1/workspaces/ws_1/jobs/job_{rid}", headers=james).json()
    assert job["params"]["file"] == "pointman://asset/5?v=3"                     # people see what was asked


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
    r = farm["client"].post(f"/v1/workspaces/ws_1/jobs/job_{rid}/cancel", headers=james)
    assert r.status_code == 200 and r.json()["status"] == "cancelled"
    assert claim(farm, "nixos") is None
    # the machine rendering one hears it at its next look
    assert report(farm, "studio", running["id"], progress=50)["status"] == "cancelled"


def test_what_a_split_needs(farm):
    c, scene = farm["client"], farm["scene"]
    for params, why in (({"file": "/loft/shot.blend", "frames": "1-50"}, "share_file(as_is=True)"),
                        ({"file": "messageboard://asset/5"}, "give the frames"),
                        ({"file": "messageboard://asset/5", "frames": "1-50", "output": "/x"}, "leave out output")):
        text, err = call(c, scene, "run_on_machine", command="blender.render", split=True, params=params)
        assert err and why in text, text
    text, err = call(c, scene, "run_on_machine", command="blender.render", split=True, machine="nixos",
                     params={"file": "messageboard://asset/5", "frames": "1-50"})
    assert err and "leave out machine" in text
    text, err = call(c, scene, "run_on_machine", command="resolve.render", split=True, params={})
    assert err and "can be split" in text


# ---------------------------------------------------------------- the node's side


def frames(folder: Path, numbers, colour=(200, 40, 40)) -> None:
    folder.mkdir(parents=True, exist_ok=True)
    for n in numbers:
        Image.new("RGB", (64, 36), colour).save(folder / f"loft_{n:04d}.png")


def duration(path: Path) -> float:
    return float(media.probe(path)["format"]["duration"])


class FakeClient:
    def __init__(self, files: dict[str, bytes], asset: dict | None = None):
        self.files, self.asset = files, asset
        self.uploaded: list[Path] = []
        self.updates: list[dict] = []
        self.http = httpx.Client(base_url="http://core", transport=httpx.MockTransport(self.serve))

    def serve(self, request):
        body = self.files.get(request.url.path)
        return httpx.Response(200, content=body) if body is not None else httpx.Response(404)

    def _call(self, method, url, **kw):
        assert (method, url) == ("GET", "/v1/node/assets/5")
        return self.asset

    def upload(self, path, mime, *a, **kw):
        self.uploaded.append(path)
        return "f" * 64

    def update_request(self, rid, **fields):
        self.updates.append(fields)


def node(client, tmp_path, **kw) -> node_ext.NodeExtensions:
    n = node_ext.NodeExtensions.__new__(node_ext.NodeExtensions)
    n.client, n.cfg, n.running = client, SimpleNamespace(name="studio"), {}
    for k, v in kw.items():
        setattr(n, k, v)
    return n


def test_a_board_file_is_fetched_once_and_a_zip_gives_its_blend(tmp_path):
    import hashlib

    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as z:
        z.writestr("loft/loft.blend", b"BLENDER")
        z.writestr("loft/textures/wood.png", b"PNG")
    data = buf.getvalue()
    sha = hashlib.sha256(data).hexdigest()
    asset = {"versions": [{"id": 34, "number": 2, "files": [{"role": "file", "name": "loft.zip", "sha256": sha,
                                                             "url": f"/media/{sha}/loft.zip"}]},
                          {"id": 30, "number": 1, "files": [{"role": "usdz", "name": "x.usdz", "sha256": SHA,
                                                             "url": "/x"}]}]}
    client = FakeClient({f"/media/{sha}/loft.zip": data}, asset)
    host = SimpleNamespace(state_dir=tmp_path / "blender")
    n = node(client, tmp_path)
    got = n.fetch("messageboard://asset/5?v=34&t=0", host)
    assert got.name == "loft.blend" and got.read_bytes() == b"BLENDER"
    assert (got.parent / "textures" / "wood.png").exists()
    client.files.clear()                                     # fetched once: the second needs nothing
    assert n.fetch("messageboard://asset/5", host) == got
    with pytest.raises(RuntimeError, match="as_is=True"):
        n.fetch("messageboard://asset/5?v=1", host)


def test_a_bad_download_is_never_used(tmp_path):
    asset = {"versions": [{"id": 1, "number": 1, "files": [{"role": "file", "name": "loft.blend", "sha256": SHA,
                                                            "url": "/media/x/loft.blend"}]}]}
    n = node(FakeClient({"/media/x/loft.blend": b"not what the hash says"}, asset), tmp_path)
    with pytest.raises(RuntimeError, match="hash"):
        n.fetch("messageboard://asset/5", SimpleNamespace(state_dir=tmp_path / "blender"))
    assert not list((tmp_path / "blender" / "files" / SHA).iterdir())


def test_a_part_uploads_only_its_frames_and_the_join_publishes_one_video(tmp_path):
    out = tmp_path / "renders" / "k"
    frames(out, range(1, 11))
    client = FakeClient({})
    n = node(client, tmp_path)
    res = Result([Output(out, "sequence", meta={"first_file": "loft_0001.png"})],
                 {"rendered": 4, "kept": 0, "folder": str(out)})
    work = tmp_path / "work"
    work.mkdir()
    got = n.part_result(res, {"file": "/x/loft.blend", "frames": "3-6"}, {"index": 2, "of": 9, "count": 3}, work)
    assert got["segment"] == {"sha256": "f" * 64, "name": "part-002.mp4"} and got["folder"] == str(out)
    assert got["file"] == "loft.blend" and got["machine"] == "studio"
    assert abs(duration(client.uploaded[0]) - 4 / 24) < 0.05

    # the join: two machines' parts, one video, published where the render was asked for
    a, b = tmp_path / "a", tmp_path / "b"
    frames(a, range(1, 6))
    frames(b, range(6, 9), colour=(40, 40, 200))
    seg_a = sequences.encode_frames(sequences.frames(a, "loft_####.png"), tmp_path / "a.mp4", lambda *x: None)
    seg_b = sequences.encode_frames(sequences.frames(b, "loft_####.png"), tmp_path / "b.mp4", lambda *x: None)
    client = FakeClient({"/media/a": seg_a.read_bytes(), "/media/b": seg_b.read_bytes()})
    published, finished = {}, []

    class Publisher:
        def workdir(self):
            d = tmp_path / "join-work"
            d.mkdir(exist_ok=True)
            return d

        def upload_and_publish(self, build, **kw):
            published.update(kw, build=build, duration=duration(build.files[0].path))
            return {"asset_id": 7}

    n = node(client, tmp_path, publisher=Publisher(), _finish=lambda req, status, msg, result=None:
             finished.append((status, msg, result)))
    req = {"id": 99, "kind": "render.join", "created_by": "scene", "params": {
        "render": 98, "name": "loft.blend", "thread_id": 5,
        "parts": [{"frames": "1-5", "machine": "studio", "folder": "/r/s", "url": "/media/a"},
                  {"frames": "6-8", "machine": "nixos", "folder": "/r/n", "url": "/media/b"}]}}
    n._join(req)
    assert finished == [("done", "Rendered 8 frames on 2 machines: studio 5, nixos 3", {"asset_id": 7})]
    assert abs(published["duration"] - 8 / 24) < 0.1
    assert published["asset_path"] == "blender/loft/loft.mp4" and published["post"] == {"request_id": 99}
    meta = published["build"].meta
    assert (meta["frames"], meta["first_frame"], meta["last_frame"]) == (8, 1, 8)
    assert meta["frames_on"][1] == {"machine": "nixos", "frames": "6-8", "folder": "/r/n"}
    assert json.dumps(meta)                       # all of it goes to core as JSON


def test_a_node_with_blender_also_joins():
    n = node_ext.NodeExtensions.__new__(node_ext.NodeExtensions)
    blender = SimpleNamespace(state="running", manifest=SimpleNamespace(commands=[
        SimpleNamespace(kind="blender.preview"), SimpleNamespace(kind="blender.render")]))
    n.hosts = {"blender": blender}
    assert n.kinds() == ["blender.preview", "blender.render", "render.join"]
    blender.state = "failed"
    assert n.kinds() == []
