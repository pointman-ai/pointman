"""Core's side of a node's folder publisher (the dailies extension on the Rust node): what it asks of core
as it publishes a synced folder's files, posts what was there before, takes frames off the board once
they're a sequence, and brings notes back into review-notes.md. The scanning, sequences, pages and
media builds are the extension's (tests/test_dailies_extension.py)."""

import io
import time

import pytest
from fastapi.testclient import TestClient

from messageboard.server.app import create_app
from tests.fake_ext_node import publish
from tests.test_server import make_token


@pytest.fixture
def world(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    data = tmp_path / "server"
    client = TestClient(create_app(data))
    root = tmp_path / "youtube"
    root.mkdir()
    return client, make_token(data, "mac", "agent"), make_token(data, "iphone", "viewer"), root


def sync(c, viewer, path, title, **extra):
    """Opt a folder in to auto-publishing, into a new thread in #general."""
    general = next(ch["id"] for ch in c.get("/api/channels", headers=viewer).json() if ch["name"] == "general")
    return c.post("/api/syncs", json={"path": path, "channel_id": general, "title": title, **extra},
                  headers=viewer).json()


def png(shade: int = 0) -> bytes:
    from PIL import Image

    buf = io.BytesIO()
    Image.new("RGB", (16, 9), (shade, 40, 200)).save(buf, "PNG")
    return buf.getvalue()


def put(root, rel, data: bytes):
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)
    return path


def dailies(c, mac, root, rel, kind, files, **post):
    """publisher.py's `publish_build`: the file's project is its top folder, each file goes by its path."""
    return publish(c, mac, {
        "project": {"slug": rel.split("/")[0], "name": rel.split("/")[0]},
        "asset": {"path": rel, "title": rel.rsplit("/", 1)[-1], "kind": kind}, "caption": None,
        "source": {"path": rel, "host": "mac"}, "meta": {}, "by": None, "post": post or None,
        "files": [{"file": str(put(root, p, data)), "role": role, "name": p.rsplit("/", 1)[-1], "mime": mime,
                   **({"path": at} if at else {})} for role, p, data, mime, at in files]})


def test_a_synced_folder_publishes_into_its_thread_and_notes_come_back(world):
    c, mac, viewer, root = world
    jev = sync(c, viewer, "jev", "JEV work")
    scene = sync(c, viewer, "scene", "Scene")
    syncs = {s["path"]: s for s in c.get("/v1/node/syncs", headers=mac).json()}    # what the node watches
    assert set(syncs) == {"jev", "scene"} and syncs["jev"]["id"] == jev["id"]

    video = dailies(c, mac, root, "jev/raw/C0001.MP4", "video", [
        ("video", ".work/C0001.mp4", b"a 360p proxy", "video/mp4", None),
        ("poster", ".work/poster.png", png(), "image/png", None)], sync_id=jev["id"])
    # a page and what it loads: one beside it, one outside its folder, under _up/
    dailies(c, mac, root, "jev/compare/page.html", "page", [
        ("page", "jev/compare/page.html", b'<script>new Audio("a.wav"); fetch("_up/jev/notes.json")</script>',
         "text/html", "page.html"),
        ("page_file", "jev/compare/a.wav", b"RIFF....WAVE", "audio/wav", "a.wav"),
        ("page_file", "jev/notes.json", b"{}", "application/json", "_up/jev/notes.json")], sync_id=jev["id"])
    dailies(c, mac, root, "scene/concept.png", "image", [("image", "scene/concept.png", png(), "image/png", None)],
            sync_id=scene["id"])

    items = {i["asset"]["path"]: i for i in c.get("/api/feed", headers=viewer).json()["items"]}
    assert set(items) == {"jev/raw/C0001.MP4", "jev/compare/page.html", "scene/concept.png"}
    proxy = next(f for f in items["jev/raw/C0001.MP4"]["version"]["files"] if f["role"] == "video")
    assert proxy["mime"] == "video/mp4" and c.get(proxy["url"]).content == b"a 360p proxy"
    page = items["jev/compare/page.html"]["version"]
    base = page["page_url"].rsplit("/", 1)[0]
    assert c.get(f"{base}/a.wav").content == b"RIFF....WAVE"
    assert c.get(f"{base}/_up/jev/notes.json").text == "{}"
    posts = c.get(f"/api/threads/{jev['thread_id']}", headers=viewer).json()["posts"]
    assert {a["asset"]["path"] for m in posts for a in m["attachments"]} == {"jev/raw/C0001.MP4",
                                                                           "jev/compare/page.html"}

    # an unchanged file published again isn't posted again
    again = dailies(c, mac, root, "scene/concept.png", "image",
                    [("image", "scene/concept.png", png(), "image/png", None)], sync_id=scene["id"])
    assert again["deduped"] and not again["message_id"]

    # a note from the phone comes to the node, which writes it out and marks it seen
    since = time.time() - 60
    note = c.post(f"/api/assets/{video['asset_id']}/notes", json={"body": "Punch in here", "timecode": 75.2},
                  headers=viewer).json()
    changed = c.get(f"/v1/node/notes?since={since}&include_deleted=true&limit=5000", headers=mac).json()
    assert [n["id"] for n in changed] == [note["id"]]
    n = changed[0]          # what the dailies write out (dailies.py's sync_notes)
    assert (n["asset"]["path"], n["asset"]["project"]["slug"]) == ("jev/raw/C0001.MP4", "jev")
    assert (n["body"], n["timecode"], n["synced_at"]) == ("Punch in here", 75.2, None) and n["updated_at"] > since
    info = {"notes_file": "jev/review-notes.md"}
    assert c.post(f"/v1/node/notes/{note['id']}/synced", json={"info": info}, headers=mac).status_code == 200
    seen = c.get("/api/notes", headers=viewer).json()[0]
    assert seen["synced_at"] and seen["sync_info"] == info


def test_a_new_sync_can_post_whats_already_there(world):
    """include_existing: the node posts the folder's current files once, then says it's done."""
    c, mac, viewer, root = world
    s = sync(c, viewer, "scene", "Looks", include_existing=True)
    asked = c.get("/v1/node/syncs", headers=mac).json()[0]
    assert asked["include_existing"] and not asked["backfilled_at"]
    for n in range(3):
        rel = f"scene/look-{n}.png"
        dailies(c, mac, root, rel, "image", [("image", rel, png(n * 60), "image/png", None)], sync_id=s["id"])
    assert c.patch(f"/v1/node/syncs/{s['id']}", json={"backfilled": True}, headers=mac).status_code == 200
    posts = c.get(f"/api/threads/{s['thread_id']}", headers=viewer).json()["posts"]
    assert sum(m["attachment_count"] for m in posts) == 3
    assert c.get("/v1/node/syncs", headers=mac).json()[0]["backfilled_at"]     # done once


def test_frames_published_alone_come_off_the_board_once_theyre_a_sequence(world):
    c, mac, viewer, root = world
    frames = [dailies(c, mac, root, f"scene/renders/Anim-{i:04d}.png", "image",
                      [("image", f"scene/renders/Anim-{i:04d}.png", png(i * 50), "image/png", None)])
              for i in (1, 2)]
    dailies(c, mac, root, "scene/renders/Anim-####.png", "video",
            [("video", ".work/Anim.mp4", b"the frames as a video", "video/mp4", None)])
    for f in frames:
        assert c.delete(f"/v1/node/assets/{f['asset_id']}", headers=mac).status_code == 200
    paths = [i["asset"]["path"] for i in c.get("/api/feed", headers=viewer).json()["items"]]
    assert paths == ["scene/renders/Anim-####.png"]
