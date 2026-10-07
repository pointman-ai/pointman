"""The agent end to end against an in-process server: scan a folder of generated
media, publish it, and sync notes back into review-notes.md."""

import shutil
import subprocess
import time

import pytest
from fastapi.testclient import TestClient

from messageboard.agent import config as agent_config
from messageboard.agent import pages
from messageboard.agent.config import AgentConfig, Rule, VideoProfile
from messageboard.server.app import create_app
from tests.test_server import make_token

needs_ffmpeg = pytest.mark.skipif(shutil.which("ffmpeg") is None, reason="needs ffmpeg")


def ffmpeg(*args):
    subprocess.run(["ffmpeg", "-v", "error", "-y", *args], check=True)


@pytest.fixture
def world(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setattr(agent_config, "CACHE_DIR", tmp_path / "cache")
    from messageboard.agent import daemon, publisher

    monkeypatch.setattr(publisher, "CACHE_DIR", tmp_path / "cache")
    monkeypatch.setattr(daemon, "CACHE_DIR", tmp_path / "cache")
    monkeypatch.setattr(daemon, "STATE_DIR", tmp_path / "state")
    app = create_app(tmp_path / "server")
    agent_headers = make_token(tmp_path / "server", "mac", "agent")
    viewer_headers = make_token(tmp_path / "server", "iphone", "viewer")
    root = tmp_path / "youtube"
    (root / "jev" / "raw").mkdir(parents=True)
    (root / "jev" / "compare").mkdir()
    (root / "scene").mkdir()
    cfg = AgentConfig(server="http://test", token=agent_headers["Authorization"].split()[1], root=root,
                      name="mac", stable_seconds=0, resolve=False, min_free_gb=0,
                      rules=[Rule(match="*/raw/*", video=VideoProfile(height=360, bitrate="800k"))])
    return app, cfg, root, viewer_headers


def sync(app, viewer, path, title):
    """Opt a folder in to auto-publishing, into a new thread in #general."""
    client = TestClient(app)
    general = next(c["id"] for c in client.get("/api/channels", headers=viewer).json() if c["name"] == "general")
    return client.post("/api/syncs", json={"path": path, "channel_id": general, "title": title},
                       headers=viewer).json()


def make_agent(app, cfg, since=3600):
    from messageboard.agent.daemon import Agent

    agent = Agent(cfg, since=since)
    test_client = TestClient(app)
    test_client.headers.update(agent.client.http.headers)
    agent.client.http = test_client
    return agent


@needs_ffmpeg
def test_scan_publish_and_notes(world):
    app, cfg, root, viewer = world
    ffmpeg("-f", "lavfi", "-i", "testsrc2=size=1920x1080:rate=25:duration=2", "-f", "lavfi", "-i",
           "sine=duration=2", "-c:v", "libx264", "-b:v", "20M", "-pix_fmt", "yuv420p", "-c:a", "aac",
           str(root / "jev" / "raw" / "C0001.MP4"))
    ffmpeg("-f", "lavfi", "-i", "sine=frequency=300:duration=1", str(root / "jev" / "compare" / "a.wav"))
    (root / "jev" / "compare" / "page.html").write_text(
        '<title>A/B</title><script>new Audio("a.wav"); fetch("../notes.json")</script>')
    (root / "jev" / "notes.json").write_text("{}")
    from PIL import Image

    Image.new("RGBA", (800, 600), (120, 80, 255, 128)).save(root / "scene" / "concept.png")
    (root / "scene" / "readme.md").write_text("# not published automatically")
    (root / "other").mkdir()
    Image.new("RGB", (64, 64)).save(root / "other" / "not-synced.png")

    # only synced folders publish by themselves, each into its thread
    jev = sync(app, viewer, "jev", "JEV work")
    sync(app, viewer, "scene", "Scene")
    agent = make_agent(app, cfg)
    agent.client_name = "mac"
    agent.refresh_syncs()
    agent.full_scan()
    agent.settle()
    for q in (agent.light, agent.heavy):
        while not q.empty():
            agent.run_file_job("test", q.get())

    client = TestClient(app)
    items = client.get("/api/feed", headers=viewer).json()["items"]
    by_path = {i["asset"]["path"]: i for i in items}
    assert set(by_path) == {"jev/raw/C0001.MP4", "jev/compare/page.html", "scene/concept.png"}

    video = by_path["jev/raw/C0001.MP4"]["version"]
    proxy = next(f for f in video["files"] if f["role"] == "video")
    assert proxy["height"] == 360 and proxy["mime"] == "video/mp4"
    assert video["meta"]["width"] == 1920

    page = by_path["jev/compare/page.html"]["version"]
    html = client.get(page["page_url"]).text
    assert '"_up/jev/notes.json"' in html          # outside the page's folder: rewritten
    base = page["page_url"].rsplit("/", 1)[0]
    assert client.get(f"{base}/a.wav").status_code == 200
    assert client.get(f"{base}/_up/jev/notes.json").text == "{}"
    assert agent.state.file("jev/compare/a.wav")["status"] == "skipped"
    assert agent.state.file("scene/readme.md")["status"] == "skipped"
    assert agent.state.file("other/not-synced.png")["status"] == "skipped"
    posts = client.get(f"/api/threads/{jev['thread_id']}", headers=viewer).json()["posts"]
    assert {a["asset"]["path"] for m in posts for a in m["attachments"]} == {"jev/raw/C0001.MP4",
                                                                           "jev/compare/page.html"}

    # unchanged files aren't republished on the next scan
    agent.full_scan()
    agent.settle()
    assert agent.light.empty() and agent.heavy.empty()

    # a note from the phone lands in jev/review-notes.md and is marked as seen by the Mac
    asset_id = by_path["jev/raw/C0001.MP4"]["asset"]["id"]
    client.post(f"/api/assets/{asset_id}/notes", json={"body": "Punch in here", "timecode": 75.2}, headers=viewer)
    agent.sync_notes()
    text = (root / "jev" / "review-notes.md").read_text()
    assert "Punch in here" in text and "[1:15]" in text
    note = client.get("/api/notes", headers=viewer).json()[0]
    assert note["synced_at"] and note["sync_info"]["notes_file"] == "jev/review-notes.md"


@needs_ffmpeg
def test_frame_sequence_published_as_one_video(world):
    app, cfg, root, viewer = world
    from PIL import Image

    seq = root / "scene" / "renders"
    seq.mkdir()
    for i in range(1, 11):
        Image.new("RGBA", (320, 180), (i * 20, 40, 200, 255)).save(seq / f"Set-{i:04d}.png")
    Image.new("RGB", (64, 64)).save(seq / "notes-001.png")   # a lone numbered file isn't a sequence
    sync(app, viewer, "scene/renders", "Renders")
    agent = make_agent(app, cfg)
    agent.client_name = "mac"
    agent.refresh_syncs()
    agent.full_scan()
    agent.settle()
    jobs = []
    for q in (agent.light, agent.heavy):
        while not q.empty():
            jobs.append(q.get())
    assert sorted((j.kind, j.rel) for j in jobs) == [("file", "scene/renders/notes-001.png"),
                                                     ("sequence", "scene/renders/Set-####.png")]
    for j in jobs:
        agent.run_file_job("test", j)
    # a second frame settling later doesn't republish an unchanged sequence
    assert agent.publisher.publish_sequence("scene/renders/Set-####.png") is None

    # frames of a render that were published alone before the sequence formed are folded in
    for i in range(1, 3):
        Image.new("RGB", (320, 180), (200, 40, i * 50)).save(seq / f"Anim-{i:04d}.png")
    agent.full_scan()
    agent.settle()
    while not agent.light.empty():
        agent.run_file_job("test", agent.light.get())
    for i in range(3, 12):
        Image.new("RGB", (320, 180), (200, 40, i * 20)).save(seq / f"Anim-{i:04d}.png")
    assert agent.publisher.publish_sequence("scene/renders/Anim-####.png")
    paths = [i["asset"]["path"] for i in TestClient(app).get("/api/feed", headers=viewer).json()["items"]]
    assert "scene/renders/Anim-####.png" in paths and "scene/renders/Anim-0001.png" not in paths

    items = TestClient(app).get("/api/feed", headers=viewer).json()["items"]
    seq_item = next(i for i in items if i["asset"]["path"] == "scene/renders/Set-####.png")
    assert seq_item["asset"]["kind"] == "video"
    assert seq_item["version"]["meta"]["frames"] == 10
    assert agent.state.file("scene/renders/Set-0003.png")["status"] == "skipped"


@needs_ffmpeg
@pytest.mark.skipif(shutil.which("sips") is None, reason="needs macOS's sips for EXR")
def test_exr_sequence_published_as_one_video(world):
    """Blender's EXR passes form a sequence like PNGs do, and a lone EXR is an image."""
    app, cfg, root, viewer = world
    seq = root / "scene" / "passes"
    seq.mkdir()
    ffmpeg("-f", "lavfi", "-i", "testsrc=size=320x180:rate=24", "-frames:v", "10", "-c:v", "exr",
           "-start_number", "1", str(seq / "Normal-%04d.exr"))
    ffmpeg("-f", "lavfi", "-i", "testsrc=size=64x64", "-frames:v", "1", "-c:v", "exr", str(seq / "plate.exr"))
    sync(app, viewer, "scene/passes", "Passes")
    agent = make_agent(app, cfg)
    agent.refresh_syncs()
    agent.full_scan()
    agent.settle()
    jobs = []
    for q in (agent.light, agent.heavy):
        while not q.empty():
            jobs.append(q.get())
    assert sorted((j.kind, j.rel) for j in jobs) == [("file", "scene/passes/plate.exr"),
                                                     ("sequence", "scene/passes/Normal-####.exr")]
    for j in jobs:
        agent.run_file_job("test", j)
    items = {i["asset"]["path"]: i for i in TestClient(app).get("/api/feed", headers=viewer).json()["items"]}
    assert items["scene/passes/Normal-####.exr"]["asset"]["kind"] == "video"
    assert items["scene/passes/Normal-####.exr"]["version"]["meta"]["frames"] == 10
    assert items["scene/passes/plate.exr"]["asset"]["kind"] == "image"


def test_baseline_skips_old_files(world):
    app, cfg, root, viewer = world
    old = root / "scene" / "old.png"
    from PIL import Image

    Image.new("RGB", (10, 10)).save(old)
    past = time.time() - 86400
    import os

    os.utime(old, (past, past))
    agent = make_agent(app, cfg, since=3600)
    agent.full_scan()
    assert agent.state.file("scene/old.png")["status"] == "seen"
    assert not agent.candidates


def test_page_references():
    html = """<img src="a.png"> <script>const v=[{file:"1-raw.wav"},{file:'2-current (broadcast).wav'}];
              fetch(`data/cuts.json`); x = "https://cdn/x.js"; y = "../audio/clean.wav" + ".wav"</script>
              <style>.h { background: url(img/bg.jpg) } .g { background: url('grain.png') }</style>"""
    assert pages.references(html) == ["a.png", "1-raw.wav", "2-current (broadcast).wav", "data/cuts.json",
                                      "../audio/clean.wav", "img/bg.jpg", "grain.png"]


def test_page_rewrite_is_exact_and_bundles_dont_collide(tmp_path):
    from messageboard.agent.pages import _rewrite, build_page

    html = '<script>a = "mix.wav"; b = "old-mix.wav"; c = "../x/mix.wav"</script>'
    assert _rewrite(html, {"mix.wav": "mix.m4a"}) == '<script>a = "mix.m4a"; b = "old-mix.wav"; c = "../x/mix.wav"</script>'

    root = tmp_path / "root"
    (root / "p" / "a").mkdir(parents=True)
    (root / "p" / "b").mkdir(parents=True)
    import wave

    for i, folder in enumerate(("a", "b")):
        with wave.open(str(root / "p" / folder / "mix.wav"), "wb") as w:
            w.setnchannels(1)
            w.setsampwidth(2)
            w.setframerate(8000)
            w.writeframes(bytes([i + 1]) * 16000)
    page = root / "p" / "page.html"
    page.write_text('<script>new Audio("a/mix.wav"); new Audio("b/mix.wav")</script>', encoding="utf-8")
    import messageboard.agent.pages as pages_mod

    old = pages_mod.HEAVY_AUDIO
    pages_mod.HEAVY_AUDIO = 1000   # force the AAC path for both
    try:
        work = tmp_path / "work"
        work.mkdir()
        build = build_page(page, root, work, lambda *a: None)
    finally:
        pages_mod.HEAVY_AUDIO = old
    bundled = {f.rel: f.path for f in build.files if f.role == "page_file"}
    assert set(bundled) == {"a/mix.m4a", "b/mix.m4a"}
    assert bundled["a/mix.m4a"] != bundled["b/mix.m4a"]
    assert '"a/mix.m4a"' in (work / "page.html").read_text(encoding="utf-8")


def test_quiet_window_adapts_to_slow_renders():
    from messageboard.agent.sequences import quiet_window

    assert quiet_window([0, 1, 2, 3], 60) == 60                  # fast render: the minimum
    assert quiet_window([0, 90, 180, 270, 360], 60) == 270       # 90 s per frame: wait 3 frames


def test_rules():
    cfg = AgentConfig(server="", token="", root=agent_config.Path("/r"),
                      rules=[Rule(match="assets/*", skip=True),
                             Rule(match="*/raw/*", video=VideoProfile(height=720, bitrate="2M"))])
    assert cfg.publishable("jev/cut.mp4")
    assert not cfg.publishable("assets/broll/x.mp4")
    assert not cfg.publishable("jev/.cache/x.mp4")
    assert not cfg.publishable("jev/notes.md")
    assert cfg.publishable("jev/brief.pdf")
    assert not cfg.publishable("jev/project.cmproj/media/x.mp4")
    assert cfg.video_profile("jev/raw/C0001.MP4").height == 720
    assert cfg.video_profile("jev/cut.mp4").height == 1080


def test_new_sync_can_post_whats_already_there(world):
    """include_existing: the folder's current files are posted once, then only changes."""
    app, cfg, root, viewer = world
    from PIL import Image

    for n in range(3):
        Image.new("RGB", (64, 64), (n * 60, 0, 0)).save(root / "scene" / f"look-{n}.png")
    agent = make_agent(app, cfg, since=0)      # these files are older than the agent's first run
    agent.client_name = "mac"
    client = TestClient(app)
    general = next(c["id"] for c in client.get("/api/channels", headers=viewer).json() if c["name"] == "general")
    s = client.post("/api/syncs", json={"path": "scene", "channel_id": general, "title": "Looks",
                                        "include_existing": True}, headers=viewer).json()
    agent.refresh_syncs()
    agent.settle()
    while not agent.light.empty():
        agent.run_file_job("test", agent.light.get())
    posts = client.get(f"/api/threads/{s['thread_id']}", headers=viewer).json()["posts"]
    assert sum(m["attachment_count"] for m in posts) == 3
    assert client.get("/api/syncs", headers=viewer).json()[0]["backfilled_at"]
    agent.refresh_syncs()
    agent.settle()
    assert agent.light.empty()                  # done once


def test_a_file_shared_as_is_goes_up_untouched(tmp_path):
    """share_file as_is: the original bytes, whatever the type, with no proxy."""
    from messageboard.agent import media
    src = tmp_path / "C0001.MP4"
    src.write_bytes(b"not really a video" * 1000)
    build = media.build_file(src, lambda *a: None)
    assert build.kind == "other" and [(f.role, f.path, f.name) for f in build.files] == [("file", src, "C0001.MP4")]
    assert build.meta == {"bytes": 18000, "format": "mp4"}


def test_a_pdf_shared_as_is_is_still_a_document_the_apps_preview(tmp_path, monkeypatch):
    """James, thread 649 [4352]: a W-9 shared as_is came out as "other", with no preview. A document's file
    is the original anyway, so as_is keeps it a document (the original, untouched, plus a thumb when one renders)."""
    from messageboard.agent import media

    def no_render(src, work):
        raise RuntimeError("no page rendered here")      # QuickLook isn't asked: a thumb is optional
    monkeypatch.setattr(media, "rasterize", no_render)
    src = tmp_path / "w9.pdf"
    src.write_bytes(b"%PDF-1.4 not really a pdf" * 10)
    work = tmp_path / "work"
    work.mkdir()
    build = media.build_file(src, lambda *a: None, work)
    assert build.kind == "document" and build.meta["as_is"] and build.files[0].path == src
    assert build.files[0].role == "document"
    assert media.build_file(src, lambda *a: None).kind == "other"           # no work folder: the file alone, as before


@needs_ffmpeg
def test_a_video_shared_as_is_also_gets_what_the_phone_plays(tmp_path):
    """share_file as_is of a video: the original, untouched, plus a proxy, poster and thumb, so the
    apps can play a ProRes render (thread 1018: .mov files the iPhone couldn't show)."""
    from messageboard.agent import media
    src = tmp_path / "CrtPush.mov"
    ffmpeg("-f", "lavfi", "-i", "testsrc2=size=640x360:rate=25:duration=1", "-c:v", "prores_ks", str(src))
    work = tmp_path / "work"
    work.mkdir()
    build = media.build_file(src, lambda *a: None, work)
    assert build.kind == "video" and build.meta["as_is"] and build.meta["codec"] == "prores"
    roles = {f.role: f for f in build.files}
    assert set(roles) == {"video", "poster", "thumb", "file"}
    assert roles["file"].path == src and roles["file"].mime == "video/quicktime"
    assert roles["video"].mime == "video/mp4" and roles["video"].path.exists()
    # not really a video: the original alone, as before
    fake = tmp_path / "C0002.MP4"
    fake.write_bytes(b"not really a video" * 1000)
    assert [f.role for f in media.build_file(fake, lambda *a: None, work).files] == ["file"]


def test_a_stalled_lookup_doesnt_stop_the_mac_answering(monkeypatch):
    """A look that stalls (a transcript slow to read) is answered "not found" within the budget,
    the next calls are still answered at once, and the stalled one is answered late when it ends."""
    import threading
    import time as _time
    from types import SimpleNamespace

    from messageboard.agent import daemon

    posts = []
    gets = iter([{"etag": "a", "lookups": ["toolu_slow"]}, {"etag": "b", "lookups": ["toolu_fast"]}])

    class FakeClient:
        def _call(self, method, url, **kw):
            if method == "GET":
                try:
                    return next(gets)
                except StopIteration:
                    agent.stop.wait(5)
                    return {"etag": "b", "lookups": []}
            posts.append((_time.monotonic(), kw["json"]["results"]))

    def slow_resolve(ids, waits=()):
        if ids == ["toolu_slow"]:
            _time.sleep(3)                       # a transcript that's slow to read
        return {t: "S1" for t in ids}

    from concurrent.futures import ThreadPoolExecutor
    monkeypatch.setattr(daemon.agent_sessions, "resolve", slow_resolve)
    monkeypatch.setattr(daemon, "LOOKUP_EXECUTOR", ThreadPoolExecutor)      # threads, so the fake applies
    monkeypatch.setattr(daemon, "LOOKUP_BUDGET", 0.5)
    agent = daemon.Agent.__new__(daemon.Agent)
    agent.cfg, agent.client, agent.stop = SimpleNamespace(name="studio"), FakeClient(), threading.Event()
    start = _time.monotonic()
    threading.Thread(target=agent.lookups_loop, daemon=True).start()
    deadline = _time.monotonic() + 8
    while len(posts) < 3 and _time.monotonic() < deadline:
        _time.sleep(0.05)
    agent.stop.set()
    assert [r for _, r in posts] == [[{"tool_use_id": "toolu_slow", "session_id": None}],     # within the budget
                                     [{"tool_use_id": "toolu_fast", "session_id": "S1"}],     # not stuck behind it
                                     [{"tool_use_id": "toolu_slow", "session_id": "S1"}]]     # and late, when found
    assert posts[1][0] - start < 2


@needs_ffmpeg
def test_a_requested_resolve_render_posts_in_the_resolve_previews_thread(world, tmp_path):
    app, cfg, root, viewer = world
    clip = tmp_path / "render.mp4"
    ffmpeg("-f", "lavfi", "-i", "testsrc2=size=640x360:rate=25:duration=1", "-pix_fmt", "yuv420p", str(clip))

    class Bridge:      # Resolve, rendering the open timeline
        def render(self, work, **_):
            return clip, {"project": "jev", "name": "Cut 3"}

    client = TestClient(app)
    req = client.post("/api/requests", json={"kind": "resolve_render", "params": {}}, headers=viewer).json()
    agent = make_agent(app, cfg)
    agent.bridge = Bridge()
    claimed = agent.client.claim(["resolve_render"], machine="mac")
    from messageboard.agent.daemon import Job

    agent.run_resolve_job(Job("resolve_render", request=claimed, params=claimed["params"] or {}))
    assert client.get("/api/requests", params={"status": "open"}, headers=viewer).json() == []
    channels = client.get("/api/channels", headers=viewer).json()
    jev = next(c for c in channels if c["name"] == "jev")
    threads = client.get(f"/api/channels/{jev['id']}/threads", headers=viewer).json()["threads"]
    assert [t["title"] for t in threads] == ["Resolve previews"], (req, threads)
