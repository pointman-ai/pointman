"""The Blender extension (extensions/blender), with the real Blender headless on a tiny scene.
Skipped where Blender isn't installed."""

import subprocess
import time
from pathlib import Path

import pytest

from messageboard.extensions.host import ExtensionError, ExtensionHost

ROOT = Path(__file__).resolve().parents[1]
BLENDER = "/Applications/Blender.app/Contents/MacOS/Blender"
pytestmark = pytest.mark.skipif(not Path(BLENDER).exists(), reason="Blender isn't installed")

MAKE = """
import bpy, sys
scene = bpy.context.scene
scene.render.engine = "BLENDER_WORKBENCH"
scene.render.resolution_x, scene.render.resolution_y = 64, 36
scene.frame_start, scene.frame_end = 1, int(sys.argv[-3])
scene.render.image_settings.file_format = "PNG"
scene.render.filepath = sys.argv[-2]
bpy.ops.wm.save_as_mainfile(filepath=sys.argv[-1])
"""


def make_blend(folder: Path, frames: int, output: str = "//frames/####") -> Path:
    folder.mkdir(parents=True, exist_ok=True)
    blend = folder / "tiny.blend"
    subprocess.run([BLENDER, "-b", "--factory-startup", "--python-expr", MAKE, "--", str(frames), output, str(blend)],
                   check=True, capture_output=True, timeout=120)
    return blend


@pytest.fixture
def blender(tmp_path):
    host = ExtensionHost(ROOT / "extensions" / "blender", node="studio", machine="studio",
                         state_dir=tmp_path / "state", settings={"blender_path": BLENDER}, roots=[tmp_path / "work"])
    host.start()
    assert host.wait_ready(), host.error
    yield host
    host.stop()


def test_render_keeps_frames_already_there(blender, tmp_path):
    tmp_path = tmp_path / "work"
    blend = make_blend(tmp_path, 4)
    seen = []
    res = blender.run("blender.render", {"file": str(blend)}, timeout=300,
                      progress=lambda f, stage, d: seen.append(d))
    folder = tmp_path / "frames"
    assert sorted(p.name for p in folder.iterdir()) == ["0001.png", "0002.png", "0003.png", "0004.png"]
    assert res.result["rendered"] == 4 and res.result["kept"] == 0 and res.result["missing"] == []
    out = res.main("sequence")
    assert out.path == folder and out.meta["frames"] == [1, 2, 3, 4]
    assert seen and seen[-1]["frames_total"] == 4

    # frame 3 rendered elsewhere meanwhile is kept; a stale empty placeholder counts as claimed
    (folder / "0002.png").unlink()
    (folder / "0004.png").write_bytes(b"")
    again = blender.run("blender.render", {"file": str(blend), "frames": "1-4"}, timeout=300).result
    assert again["rendered"] == 1 and again["kept"] == 2 and again["claimed_elsewhere"] == [4]


def test_render_into_a_folder_and_frames(blender, tmp_path):
    tmp_path = tmp_path / "work"
    blend = make_blend(tmp_path, 10)
    out = tmp_path / "out"
    res = blender.run("blender.render", {"file": str(blend), "frames": "2,5-6", "output": str(out)}, timeout=300)
    assert sorted(p.name for p in out.iterdir()) == ["0002.png", "0005.png", "0006.png"]
    assert res.result["device"] == "BLENDER_WORKBENCH"


def test_cancel_clears_its_placeholder(blender, tmp_path):
    tmp_path = tmp_path / "work"
    blend = make_blend(tmp_path, 5000)
    t0 = time.monotonic()
    with pytest.raises(ExtensionError) as e:
        blender.run("blender.render", {"file": str(blend)}, timeout=300,
                    cancelled=lambda: time.monotonic() - t0 > 5)
    assert e.value.cancelled
    frames = list((tmp_path / "frames").iterdir())
    assert frames and all(p.stat().st_size > 0 for p in frames)      # no empty claim left behind


def test_only_inside_the_folders_the_node_allows(blender, tmp_path):
    outside = make_blend(tmp_path / "elsewhere", 2)
    with pytest.raises(ExtensionError, match="outside the folders"):
        blender.run("blender.render", {"file": str(outside)})
    with pytest.raises(ExtensionError, match="outside the folders"):
        blender.run("blender.preview", {"file": "/etc/hosts"})
    inside = make_blend(tmp_path / "work", 2)
    with pytest.raises(ExtensionError, match="outside the folders"):
        blender.run("blender.render", {"file": str(inside), "output": str(tmp_path / "elsewhere" / "out")})
    # a .blend whose own output path leads outside them is stopped before it renders a frame
    sneaky = make_blend(tmp_path / "work" / "sneaky", 2, output=str(tmp_path / "elsewhere" / "frames" / "####"))
    with pytest.raises(ExtensionError, match="renders to .* outside the folders"):
        blender.run("blender.render", {"file": str(sneaky)}, timeout=120)
    assert not (tmp_path / "elsewhere" / "frames").exists()


def test_status_and_mistakes(blender, tmp_path):
    deadline = time.monotonic() + 60
    while "blender.status" not in blender.events and time.monotonic() < deadline:
        time.sleep(0.2)
    st = blender.events["blender.status"]
    assert st["installed"] and st["version"] and st["path"] == BLENDER
    with pytest.raises(ExtensionError, match="no file"):
        blender.run("blender.render", {"file": str(tmp_path / "work" / "missing.blend")})


# ---------------------------------------------------------------- the node taking blender.render requests

class FakeClient:
    def __init__(self):
        self.updates, self.published = [], []

    def update_request(self, rid, **fields):
        self.updates.append((rid, fields))
        return {}

    def upload(self, path, mime, progress=lambda f: None, **kw):
        return "sha-" + Path(path).name

    def publish(self, payload):
        self.published.append(payload)
        return {"asset_id": 1, "version_id": 1, "number": 1}


def test_the_node_renders_and_publishes_a_request(tmp_path):
    from messageboard.agent.config import AgentConfig
    from messageboard.agent.extensions import NodeExtensions
    from messageboard.agent.publisher import Publisher
    from messageboard.agent.state import State

    root = tmp_path / "youtube"
    (root / "loft").mkdir(parents=True)
    blend = make_blend(root / "loft", 3)
    cfg = AgentConfig(server="http://x", token="t", root=root, name="studio", extensions=["blender"],
                      extensions_dir=str(ROOT / "extensions"))
    client = FakeClient()
    finished = []
    jobs = NodeExtensions(cfg, tmp_path / "state", client, Publisher(cfg, client, State(tmp_path / "s.db")),
                          finish=lambda req, status, message, result=None: finished.append((status, message, result)),
                          cancelled=lambda rid: False, env={"PATH": "/usr/bin:/bin:/opt/homebrew/bin"})
    jobs.hosts["blender"].settings = {"blender_path": BLENDER}
    jobs.start()
    try:
        assert jobs.hosts["blender"].wait_ready(30)
        assert "blender.render" in jobs.kinds() and jobs.host_for("blender.render") is not None
        jobs.submit({"id": 77, "kind": "blender.render", "params": {"file": str(blend), "thread_id": 868},
                     "created_by": "scene"})
        deadline = time.monotonic() + 240
        while not finished and time.monotonic() < deadline:
            time.sleep(0.2)
    finally:
        jobs.stop()
    status, message, result = finished[0]
    assert status == "done", message
    assert message.startswith("Rendered 3 frames")
    pub = client.published[0]
    assert pub["asset"]["path"] == "loft/frames/####.png" and pub["asset"]["kind"] == "video"
    assert pub["post"] == {"request_id": 77} and pub["by"] == "scene"
    assert pub["project"]["slug"] == "loft" and pub["meta"]["frames"] == 3
