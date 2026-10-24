"""The dailies extension (extensions/dailies): the Python node's folder publisher as an extension, run
by the SDK's stand-in node, with a stand-in for the node's files.publish and core.call. Needs ffmpeg."""

from __future__ import annotations

import shutil
import subprocess
import sys
import threading
import time
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
EXT = ROOT / "tests" / "fixtures" / "extensions" / "dailies"
SDK = ROOT / "src" / "messageboard" / "extensions" / "sdk"
sys.path.insert(0, str(SDK))

import pointman_extension_types as types  # noqa: E402
from pointman_extension_testing import ExtensionFailed, StandInNode  # noqa: E402

pytestmark = pytest.mark.skipif(not shutil.which("ffmpeg"), reason="ffmpeg isn't installed")


class Core:
    """What the node answers for the extension: files.publish (each `file` must exist and be inside
    the folders it allows) and core.call (syncs, the folder index, notes)."""

    def __init__(self, roots: list[Path], syncs: list[dict] | None = None):
        self.roots = [r.resolve() for r in roots]
        self.syncs = syncs or []
        self.published: list[dict] = []
        self.calls: list[tuple[str, str, object]] = []
        self.lock = threading.Lock()
        self.changed = threading.Condition(self.lock)

    def files_publish(self, p: types.FilesPublishRequest) -> types.FilesPublishResponse:
        body = p.body
        for f in body["files"]:
            assert "sha256" not in f
            path = Path(f["file"]).resolve()
            assert path.is_file(), f"{path} isn't there"
            assert any(path.is_relative_to(r) for r in self.roots), f"{path} is outside the node's roots"
            f["bytes"] = path.read_bytes()       # what the node would upload, before the work folder goes
        with self.changed:
            self.published.append(body)
            n = len(self.published)
            self.changed.notify_all()
        return types.FilesPublishResponse(file=types.FileId(value=f"file_{100 + n}"),
                                          version=types.FileVersionId(value=f"ver_{200 + n}"))

    def core_call(self, p: types.CoreCallRequest) -> types.CoreCallResponse:
        method, path, body = p.method, p.path, p.body
        with self.lock:
            self.calls.append((method, path, body))

        def answer(status: int, body=None) -> types.CoreCallResponse:
            return types.CoreCallResponse(status=status, body=body)
        if (method, path) == ("GET", "/v1/node/syncs"):
            return answer(200, self.syncs)
        if method == "PATCH" and path.startswith("/v1/node/syncs/"):
            return answer(200, {})
        if (method, path) == ("PUT", "/v1/node/agent/index"):
            assert p.gzip is True
            return answer(200, {"ok": True, "files": len(body["files"])})
        if method == "GET" and path.startswith("/v1/node/notes"):
            return answer(200, [])
        if method == "DELETE" and path.startswith("/v1/node/assets/"):
            return answer(200)
        return answer(404, {"detail": f"no {method} {path}"})

    def wait_for(self, count: int, timeout: float = 30) -> list[dict]:
        with self.changed:
            self.changed.wait_for(lambda: len(self.published) >= count, timeout)
            return list(self.published)


def png(path: Path, size: str = "320x200", color: str = "red") -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name("." + path.name)       # ignored (".*") while it's being written
    subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", f"color=c={color}:s={size}",
                    "-frames:v", "1", "-f", "image2", str(tmp)], check=True)
    tmp.rename(path)
    return path


def mp4(path: Path, seconds: int = 2) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", f"testsrc=d={seconds}:s=320x240:r=24",
                    "-f", "lavfi", "-i", f"sine=d={seconds}", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac",
                    "-shortest", str(path)], check=True)
    return path


def pdf(path: Path) -> Path:
    """A one-page PDF, written by hand (nothing here makes PDFs)."""
    objs = [b"<< /Type /Catalog /Pages 2 0 R >>", b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R >>",
            b"<< /Length 35 >>\nstream\n0 0 1 rg 20 20 160 60 re f\nendstream"]
    out, offsets = bytearray(b"%PDF-1.4\n"), []
    for i, o in enumerate(objs, 1):
        offsets.append(len(out))
        out += b"%d 0 obj\n" % i + o + b"\nendobj\n"
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objs) + 1)
    out += b"".join(b"%010d 00000 n \n" % off for off in offsets)
    out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objs) + 1, xref)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(bytes(out))
    return path


def node(tmp_path: Path, core: Core, **settings) -> StandInNode:
    root = tmp_path / "youtube"
    root.mkdir(exist_ok=True)
    return StandInNode(EXT, settings={"root": str(root), "stable_seconds": 1, "keep_awake": "never",
                                      "takeover": str(tmp_path / "no-python-node.db"), "notes_file": "", **settings},
                       methods={"files.publish": core.files_publish, "core.call": core.core_call},
                       state_dir=tmp_path / "node", roots=[root])


def started(n: StandInNode, timeout: float = 15) -> dict:
    deadline = time.time() + timeout
    while time.time() < deadline:
        status = n.events.get("dailies.status")
        if status and status.get("last_scan"):
            return status
        time.sleep(0.1)
    raise AssertionError(f"the dailies didn't start:\n{n.log}")


def settled(n: StandInNode, published: int, timeout: float = 15) -> None:
    """Its own state says so too (core's answer comes a moment before the row is written)."""
    deadline = time.time() + timeout
    while time.time() < deadline:
        if (n.events.get("dailies.status") or {}).get("queue", {}).get("published") == published:
            return
        time.sleep(0.1)
    raise AssertionError(f"not {published} published: {n.events.get('dailies.status')}")


def core_for(tmp_path: Path, syncs: list[dict] | None = None) -> Core:
    return Core([tmp_path / "youtube", tmp_path / "node"], syncs)


SYNC = {"id": 1, "path": "proj", "paused": False, "include_existing": False, "backfilled_at": None}


def test_the_manifest_is_valid():
    from messageboard.extensions.manifest import load

    m = load(EXT / "extension.toml")
    assert m.extension.id == "dailies"
    assert m.run.runtime == "python3.12"
    assert m.permissions.folders == ["~/Documents/youtube"]
    assert {c.kind for c in m.commands} == {"dailies.publish", "dailies.rescan"}
    assert {"root", "ignore"} <= set(m.settings["properties"])


def test_a_new_image_in_a_synced_folder_publishes(tmp_path):
    core = core_for(tmp_path, [SYNC])
    with node(tmp_path, core) as n:
        started(n)
        root = Path(n.settings["root"])
        png(root / "other" / "elsewhere.png")            # no sync covers it
        png(root / "proj" / "concept.png")
        body = core.wait_for(1)[0]
        time.sleep(2)
        assert len(core.published) == 1, "only the synced folder's file"
        assert body["project"] == {"slug": "proj", "name": "proj"}
        assert body["asset"] == {"path": "proj/concept.png", "title": "concept.png", "kind": "image"}
        assert body["post"] == {"sync_id": 1}
        roles = {f["role"]: f for f in body["files"]}
        assert set(roles) == {"image", "thumb"}
        assert Path(roles["image"]["file"]).resolve() == (root / "proj" / "concept.png").resolve()
        assert (roles["image"]["width"], roles["image"]["height"]) == (320, 200)
        assert roles["thumb"]["bytes"][:2] == b"\xff\xd8"          # a JPEG, built in the work folder
        assert roles["thumb"]["path"] is None
        assert body["source"]["host"] == "test-machine"
        index = [b for m, p, b in core.calls if p == "/v1/node/agent/index"]
        assert index and index[0]["root"] == str(root.resolve())


def test_a_video_still_being_written_waits_to_settle(tmp_path):
    core = core_for(tmp_path, [SYNC])
    data = mp4(tmp_path / "made.mp4").read_bytes()
    with node(tmp_path, core, stable_seconds=2) as n:
        started(n)
        dest = Path(n.settings["root"]) / "proj" / "take.mp4"
        dest.parent.mkdir(parents=True, exist_ok=True)
        chunks = [data[i:i + len(data) // 6 + 1] for i in range(0, len(data), len(data) // 6 + 1)]
        with open(dest, "wb") as f:
            for chunk in chunks:                         # a recording growing for ~3 s
                f.write(chunk)
                f.flush()
                time.sleep(0.6)
        last_write = time.time()
        assert core.published == [], "published while it was still being written"
        body = core.wait_for(1, timeout=40)[0]
        assert time.time() - last_write >= 2
        assert body["asset"]["kind"] == "video"
        roles = {f["role"]: f for f in body["files"]}
        assert set(roles) == {"video", "poster", "thumb"}
        assert roles["video"]["bytes"] == data or roles["video"]["mime"] == "video/mp4"
        assert roles["video"]["duration"] == pytest.approx(2, abs=0.2)


def test_publish_one_path_as_asked(tmp_path):
    core = core_for(tmp_path)                    # no syncs: only what's asked for
    with node(tmp_path, core) as n:
        started(n)
        root = Path(n.settings["root"])
        shot = png(root / "proj" / "shot.png", "64x48", "blue")
        done = n.run("dailies.publish", {"path": str(shot), "thread_id": 9, "caption": "look", "by": "james"},
                     cid="req-77")
        assert done.result["asset_id"] == 101
        assert done.result["message"] == "Published shot.png"
        body = core.published[0]
        assert body["post"] == {"request_id": 77}        # core posts it where the request asked, as them
        assert (body["caption"], body["by"]) == ("look", "james")
        assert any(p.stage == "upload" for p in done.progress)

        n.run("dailies.publish", {"path": "proj/shot.png", "request_id": 78, "channel_id": 3})
        assert core.published[1]["post"] == {"request_id": 78}

        with pytest.raises(ExtensionFailed, match="isn't under"):
            n.run("dailies.publish", {"path": str(tmp_path / "outside.png")})
        (root / "proj" / "notes.xyz").write_text("x")
        with pytest.raises(ExtensionFailed, match="as_is"):
            n.run("dailies.publish", {"path": "proj/notes.xyz"})
        done = n.run("dailies.publish", {"path": "proj/notes.xyz", "as_is": True}, cid="req-80")
        assert [f["role"] for f in core.published[2]["files"]] == ["file"]
        assert core.published[2]["post"] is None             # not shared anywhere: just stored

        pdf(root / "proj" / "w9.pdf")                        # a PDF as it is stays a document the apps show
        n.run("dailies.publish", {"path": "proj/w9.pdf", "as_is": True})
        doc = core.published[3]
        assert doc["asset"]["kind"] == "document" and doc["meta"]["as_is"] is True
        roles = [f["role"] for f in doc["files"]]
        assert roles[0] == "document" and set(roles) <= {"document", "thumb"}
        if sys.platform == "darwin":
            assert "thumb" in roles                         # Quick Look's picture of the page

        assert n.run("dailies.rescan").result == {"message": "Rescanning"}


def test_a_restart_doesnt_republish(tmp_path):
    core = core_for(tmp_path, [SYNC])
    with node(tmp_path, core) as n:
        started(n)
        root = Path(n.settings["root"])
        png(root / "proj" / "a.png")
        core.wait_for(1)
        settled(n, 1)
    with node(tmp_path, core) as n:
        started(n)
        time.sleep(4)
        assert len(core.published) == 1, "published again after a restart"
        png(root / "proj" / "a.png", color="green")      # changed: a new version
        assert len(core.wait_for(2)) == 2
        assert core.published[1]["asset"]["path"] == "proj/a.png"


def test_takes_over_the_python_nodes_state(tmp_path, monkeypatch):
    """What the Python node published isn't published again, nor what was there before its baseline;
    what's new since is. Its state.db has the dailies' own tables (pointman_dailies/state.py)."""
    monkeypatch.syspath_prepend(str(EXT))
    from pointman_dailies.state import State as PythonNodeState

    root = tmp_path / "youtube"
    before = png(root / "proj" / "before.png")
    published = png(root / "proj" / "published.png", color="blue")
    old = PythonNodeState(tmp_path / "python-node" / "state.db")
    old.set("baseline", time.time() - 5)
    old.set("wake_last:someone", 5)                      # the waker's: not the dailies'
    st = published.stat()
    old.mark("proj/published.png", st.st_size, st.st_mtime, "published", asset_id=7, version_id=8)
    import os
    os.utime(before, (time.time() - 3600, time.time() - 3600))
    time.sleep(0.1)
    new = png(root / "proj" / "new.png", color="yellow")
    os.utime(published, (st.st_atime, st.st_mtime))     # as the Python node saw it

    core = core_for(tmp_path, [SYNC])
    with node(tmp_path, core, takeover=str(old_path := tmp_path / "python-node" / "state.db")) as n:
        status = started(n)
        assert status["takeover"] == {"from": str(old_path), "files": 1, "found": True}
        body = core.wait_for(1)[0]
        time.sleep(3)
        assert [b["asset"]["path"] for b in core.published] == ["proj/new.png"]
        assert body["asset"]["path"] == "proj/new.png" and new.exists()


def test_a_frame_sequence_publishes_as_one_video(tmp_path):
    core = core_for(tmp_path, [SYNC])
    with node(tmp_path, core) as n:
        started(n)
        root = Path(n.settings["root"])
        for i in range(1, 9):
            png(root / "proj" / "seq" / f"shot-{i:04d}.png", "64x48", ["red", "blue"][i % 2])
        body = core.wait_for(1, timeout=40)[0]
        time.sleep(2)
        assert len(core.published) == 1, [b["asset"]["path"] for b in core.published]
        assert body["asset"]["path"] == "proj/seq/shot-####.png"
        assert body["meta"]["frames"] == 8 and body["meta"]["sequence"] is True
        assert {f["role"] for f in body["files"]} == {"video", "poster", "thumb"}


def test_a_page_publishes_with_the_files_it_loads(tmp_path):
    core = core_for(tmp_path, [SYNC])
    with node(tmp_path, core) as n:
        started(n)
        root = Path(n.settings["root"])
        png(root / "proj" / "art" / "hero.png")
        png(root / "proj" / "shared.png", color="blue")
        page = root / "proj" / "art" / ".review.html"
        page.write_text('<title>Review</title><img src="hero.png"><img src="../shared.png">')
        page.rename(root / "proj" / "art" / "review.html")
        bodies = core.wait_for(2, timeout=30)
        time.sleep(2)
        pages = [b for b in core.published if b["asset"]["kind"] == "page"]
        assert len(pages) == 1
        files = {f["path"]: f for f in pages[0]["files"] if f["role"] in ("page", "page_file")}
        assert set(files) == {"review.html", "hero.png", "_up/proj/shared.png"}   # core's `path`, kept
        assert b'src="_up/proj/shared.png"' in files["review.html"]["bytes"]
        assert pages[0]["meta"]["title"] == "Review"
        # hero.png is the page's, published with it; shared.png isn't in the page's folder, so it's its own
        assert sorted(b["asset"]["path"] for b in bodies + core.published[len(bodies):]
                      if b["asset"]["kind"] != "page") == ["proj/shared.png"]
