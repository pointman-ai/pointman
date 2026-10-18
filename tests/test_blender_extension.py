"""The Blender extension (extensions/blender). What refuses before Blender starts, and its status, run against
a stand-in Blender: a script that answers the extension's probe as Blender does, and renders nothing. What
renders needs the real Blender headless, and runs only when MB_TEST_BLENDER names it: a full run used to launch
it about 23 times, flashing it open on the Mac where people work (bugsweep T4, MB-327; Bug night thread 9175).

    MB_TEST_BLENDER=/Applications/Blender.app/Contents/MacOS/Blender pytest tests/test_blender_extension.py"""

import os
import subprocess
import time
from pathlib import Path

import pytest

from messageboard.extensions.host import ExtensionError, ExtensionHost

ROOT = Path(__file__).resolve().parents[1]
REAL = os.environ.get("MB_TEST_BLENDER", "")
real = pytest.mark.skipif(not (REAL and Path(REAL).is_file()),
                          reason="renders with the real Blender: set MB_TEST_BLENDER to its path")

# what the extension's probe reads from Blender (pointman_blender.__main__.PROBE), and nothing else
STAND_IN = """#!/bin/sh
echo 'MB {"version": "4.2.0 (stand-in)", "devices": []}'
"""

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
    """A tiny scene, saved by the real Blender."""
    folder.mkdir(parents=True, exist_ok=True)
    blend = folder / "tiny.blend"
    subprocess.run([REAL, "-b", "--factory-startup", "--python-expr", MAKE, "--", str(frames), output, str(blend)],
                   check=True, capture_output=True, timeout=120)
    return blend


def fake_blend(folder: Path) -> Path:
    """A file named like a scene, for what's refused before Blender reads it."""
    folder.mkdir(parents=True, exist_ok=True)
    blend = folder / "tiny.blend"
    blend.write_bytes(b"BLENDER-v300")
    return blend


def host(tmp_path: Path, exe: str):
    h = ExtensionHost(ROOT / "tests" / "fixtures" / "extensions" / "blender", node="studio", machine="studio",
                      state_dir=tmp_path / "state", settings={"blender_path": exe}, roots=[tmp_path / "work"])
    h.start()
    assert h.wait_ready(), h.error
    return h


@pytest.fixture
def stand_in(tmp_path):
    exe = tmp_path / "blender"
    exe.write_text(STAND_IN)
    exe.chmod(0o755)
    h = host(tmp_path, str(exe))
    yield h
    h.stop()


@pytest.fixture
def blender(tmp_path):
    h = host(tmp_path, REAL)
    yield h
    h.stop()


@real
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


@real
def test_render_into_a_folder_and_frames(blender, tmp_path):
    tmp_path = tmp_path / "work"
    blend = make_blend(tmp_path, 10)
    out = tmp_path / "out"
    res = blender.run("blender.render", {"file": str(blend), "frames": "2,5-6", "output": str(out)}, timeout=300)
    assert sorted(p.name for p in out.iterdir()) == ["0002.png", "0005.png", "0006.png"]
    assert res.result["device"] == "BLENDER_WORKBENCH"


@real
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


def test_only_inside_the_folders_the_node_allows(stand_in, tmp_path):
    outside = fake_blend(tmp_path / "elsewhere")
    with pytest.raises(ExtensionError, match="outside the folders"):
        stand_in.run("blender.render", {"file": str(outside)})
    with pytest.raises(ExtensionError, match="outside the folders"):
        stand_in.run("blender.preview", {"file": "/etc/hosts"})
    inside = fake_blend(tmp_path / "work")
    with pytest.raises(ExtensionError, match="outside the folders"):
        stand_in.run("blender.render", {"file": str(inside), "output": str(tmp_path / "elsewhere" / "out")})


@real
def test_a_blend_rendering_outside_them_is_stopped_before_a_frame(blender, tmp_path):
    sneaky = make_blend(tmp_path / "work" / "sneaky", 2, output=str(tmp_path / "elsewhere" / "frames" / "####"))
    with pytest.raises(ExtensionError, match="renders to .* outside the folders"):
        blender.run("blender.render", {"file": str(sneaky)}, timeout=120)
    assert not (tmp_path / "elsewhere" / "frames").exists()


def test_status_and_mistakes(stand_in, tmp_path):
    deadline = time.monotonic() + 60
    while "blender.status" not in stand_in.events and time.monotonic() < deadline:
        time.sleep(0.2)
    st = stand_in.events["blender.status"]
    assert st["installed"] and st["version"] == "4.2.0 (stand-in)" and st["path"] == str(tmp_path / "blender")
    with pytest.raises(ExtensionError, match="no file"):
        stand_in.run("blender.render", {"file": str(tmp_path / "work" / "missing.blend")})
