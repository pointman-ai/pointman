import gzip
import hashlib
import json
import secrets
import time

import pytest
from fastapi.testclient import TestClient

from messageboard.server import db
from messageboard.server.app import create_app, hash_token


def make_token(data_dir, name, role, kind=None):
    """A token for a member called `name` (made if needed): 'agent' tokens are the Mac daemon, whose member is a robot
    (EXT-83), as pg.py's migration makes every node's."""
    token = secrets.token_urlsafe(24)
    conn = db.connect(data_dir / "board.db")
    role = {"agent": "daemon", "viewer": "member"}.get(role, role)
    kind = kind or ("robot" if role == "daemon" else "human")
    member_id = db.ensure_member(conn, name.lower(), name.title(), kind, None)
    conn.execute("INSERT INTO tokens (name, role, token_hash, member_id, created_at) VALUES (?, ?, ?, ?, ?)",
                 (name, role, hash_token(token), member_id, time.time()))
    conn.close()
    return {"Authorization": f"Bearer {token}"}


@pytest.fixture
def env(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    app = create_app(tmp_path)
    client = TestClient(app)
    return client, make_token(tmp_path, "mac", "agent"), make_token(tmp_path, "iphone", "viewer")


def upload(client, headers, data: bytes, mime="application/octet-stream", chunk: int | None = None):
    """The resumable protocol in several chunks (about 8, at least 7 bytes each): enough to cover
    offsets and resuming without a request per few bytes (a 7-byte chunk sent real images in
    ~1,000 requests each, a minute of the suite)."""
    chunk = chunk or max(7, -(-len(data) // 8))
    sha = hashlib.sha256(data).hexdigest()
    r = client.post("/api/uploads", json={"sha256": sha, "size": len(data), "mime": mime}, headers=headers)
    r.raise_for_status()
    if r.json()["exists"]:
        return sha
    uid, offset = r.json()["id"], r.json()["received"]
    while offset < len(data):
        r = client.put(f"/api/uploads/{uid}", params={"offset": offset}, content=data[offset:offset + chunk],
                       headers=headers)
        r.raise_for_status()
        offset = r.json()["received"]
    client.post(f"/api/uploads/{uid}/complete", headers=headers).raise_for_status()
    return sha


def publish(client, headers, path, files, kind="image", **extra):
    body = {"project": {"slug": path.split("/")[0], "name": path.split("/")[0]},
            "asset": {"path": path, "title": path.rsplit("/", 1)[-1], "kind": kind},
            "files": files, **extra}
    r = client.post("/api/publish", json=body, headers=headers)
    r.raise_for_status()
    return r.json()


def test_auth_required(env):
    client, agent, viewer = env
    assert client.get("/api/feed").status_code == 401
    assert client.get("/api/feed", headers={"Authorization": "Bearer nope"}).status_code == 401
    assert client.get("/api/feed", headers=viewer).status_code == 200
    # members can upload attachments, but only the Mac publishes dailies
    r = client.post("/api/uploads", json={"sha256": "0" * 64, "size": 1}, headers=viewer)
    assert r.status_code == 200
    r = client.post("/api/publish", json={"project": {"slug": "x"}, "asset": {"path": "x/y.png"}, "files": []},
                    headers=viewer)
    assert r.status_code == 403


def test_upload_publish_feed_and_media(env):
    client, agent, viewer = env
    data = b"fake png bytes " * 100
    sha = upload(client, agent, data, "image/png")
    # the same blob again is deduped
    assert client.post("/api/uploads", json={"sha256": sha, "size": len(data)}, headers=agent).json()["exists"]

    out = publish(client, agent, "scene/concept/a.png",
                  [{"role": "image", "sha256": sha, "name": "a.png", "mime": "image/png", "size": len(data)},
                   {"role": "thumb", "sha256": sha, "name": "a-thumb.png", "mime": "image/png"}],
                  caption="first pass")
    assert out["number"] == 1 and not out["deduped"]
    # identical files don't make a new version
    again = publish(client, agent, "scene/concept/a.png",
                    [{"role": "image", "sha256": sha, "name": "a.png", "mime": "image/png"},
                     {"role": "thumb", "sha256": sha, "name": "a-thumb.png", "mime": "image/png"}])
    assert again["deduped"] and again["version_id"] == out["version_id"]

    feed = client.get("/api/feed", headers=viewer).json()
    assert len(feed["items"]) == 1
    item = feed["items"][0]
    assert item["asset"]["project"]["slug"] == "scene"
    assert item["version"]["caption"] == "first pass"
    url = next(f["url"] for f in item["version"]["files"] if f["role"] == "image")

    r = client.get(url)
    assert r.status_code == 200 and r.content == data
    assert r.headers["x-content-type-options"] == "nosniff"
    assert r.headers["content-type"] == "image/png"
    # range requests work (AVPlayer needs them)
    r = client.get(url, headers={"Range": "bytes=0-9"})
    assert r.status_code == 206 and r.content == data[:10]
    # tampered signature
    assert client.get(url.replace("s=", "s=0")).status_code == 403

    assert len(client.get("/api/assets", params={"prefix": "scene/concept/"}, headers=viewer).json()) == 1
    assert client.get("/api/assets", params={"prefix": "scene/concep_/"}, headers=viewer).json() == []
    assert len(client.get("/api/assets", params={"parent": "scene/concept"}, headers=viewer).json()) == 1
    assert client.get("/api/assets", params={"parent": "scene"}, headers=viewer).json() == []


    projects = client.get("/api/projects", headers=viewer).json()
    assert projects[0]["slug"] == "scene" and projects[0]["asset_count"] == 1
    assert projects[0]["cover_url"]


def test_versions_and_notes(env):
    client, agent, viewer = env
    v1 = upload(client, agent, b"one")
    v2 = upload(client, agent, b"two")
    a = publish(client, agent, "jev/cut.mp4", [{"role": "video", "sha256": v1, "name": "cut.mp4"}], kind="video")
    b = publish(client, agent, "jev/cut.mp4", [{"role": "video", "sha256": v2, "name": "cut.mp4"}], kind="video")
    assert b["number"] == 2 and b["asset_id"] == a["asset_id"]

    r = client.post(f"/api/assets/{a['asset_id']}/notes", json={"body": "cut this pause", "timecode": 12.5},
                    headers=viewer)
    note = r.json()
    assert note["version_id"] == b["version_id"] and note["author"] == "iphone"

    detail = client.get(f"/api/assets/{a['asset_id']}", headers=viewer).json()
    assert [v["number"] for v in detail["versions"]] == [2, 1]
    assert detail["open_notes"] == 1 and detail["notes"][0]["timecode"] == 12.5

    since = time.time() - 60
    changed = client.get("/api/notes", params={"since": since, "include_deleted": True}, headers=agent).json()
    assert [n["id"] for n in changed] == [note["id"]]
    client.post(f"/api/notes/{note['id']}/synced", json={"info": {"marker_frame": 312}}, headers=agent)
    assert client.get("/api/notes", headers=viewer).json()[0]["sync_info"] == {"marker_frame": 312}

    client.patch(f"/api/notes/{note['id']}", json={"resolved": True}, headers=viewer)
    assert client.get(f"/api/assets/{a['asset_id']}", headers=viewer).json()["open_notes"] == 0
    client.delete(f"/api/notes/{note['id']}", headers=viewer)
    assert client.get("/api/notes", headers=viewer).json() == []


def test_requests_flow(env):
    client, agent, viewer = env
    r = client.post("/api/requests", json={"kind": "resolve_render", "params": {}}, headers=viewer).json()
    assert r["status"] == "queued"
    assert client.post("/api/requests", json={"kind": "rm -rf"}, headers=viewer).status_code == 400
    # agent that can't do Resolve work skips it
    assert client.post("/api/requests/claim", json={"kinds": ["publish"]}, headers=agent).json() is None
    claimed = client.post("/api/requests/claim", json={}, headers=agent).json()
    assert claimed["id"] == r["id"] and claimed["status"] == "running"
    assert client.post("/api/requests/claim", json={}, headers=agent).json() is None
    # the phone can cancel but not finish
    assert client.patch(f"/api/requests/{r['id']}", json={"status": "done"}, headers=viewer).status_code == 403
    client.patch(f"/api/requests/{r['id']}", json={"progress": 50}, headers=agent)
    done = client.patch(f"/api/requests/{r['id']}", json={"status": "done", "result": {"asset_id": 1}},
                        headers=agent).json()
    assert done["status"] == "done" and done["progress"] == 50
    assert client.get("/api/requests", params={"status": "open"}, headers=viewer).json() == []


def test_heartbeat_index_and_browse(env):
    client, agent, viewer = env
    client.post("/api/agent/heartbeat", json={"info": {"hostname": "mac", "resolve": None}}, headers=agent)
    status = client.get("/api/status", headers=viewer).json()
    assert status["agents"][0]["online"] and status["agents"][0]["info"]["hostname"] == "mac"
    # the same heartbeat again within 30 s isn't written (every write wakes every long poll); a changed one is
    seen = status["agents"][0]["last_seen"]
    time.sleep(0.01)
    client.post("/api/agent/heartbeat", json={"info": {"hostname": "mac", "resolve": None}}, headers=agent)
    assert client.get("/api/status", headers=viewer).json()["agents"][0]["last_seen"] == seen
    client.post("/api/agent/heartbeat", json={"info": {"hostname": "mac", "resolve": {"connected": True}}},
                headers=agent)
    after = client.get("/api/status", headers=viewer).json()["agents"][0]
    assert after["last_seen"] > seen and after["info"]["resolve"] == {"connected": True}

    index = {"root": "/Users/x/youtube", "files": [
        {"path": "jev/raw/C0001.MP4", "size": 100, "mtime": 5, "kind": "video"},
        {"path": "jev/raw/C0002.MP4", "size": 50, "mtime": 6, "kind": "video"},
        {"path": "jev/notes.pdf", "size": 1, "mtime": 1, "kind": "document"},
        {"path": "scene/a.png", "size": 1, "mtime": 9, "kind": "image"},
    ]}
    client.put("/api/agent/index", content=gzip.compress(json.dumps(index).encode()), headers=agent)
    top = client.get("/api/files", headers=viewer).json()
    assert [e["name"] for e in top["entries"]] == ["scene", "jev"]
    jev = client.get("/api/files", params={"path": "jev"}, headers=viewer).json()
    assert [e["name"] for e in jev["entries"]] == ["raw", "notes.pdf"]
    assert jev["entries"][0]["count"] == 2 and jev["entries"][0]["size"] == 150


def test_page_bundle_served_under_signed_prefix(env):
    client, agent, viewer = env
    html = b'<audio src="1-raw.wav"></audio>'
    wav = b"RIFF....WAVE"
    h, w = upload(client, agent, html, "text/html"), upload(client, agent, wav, "audio/wav")
    publish(client, agent, "jev/audio-compare/compare.html",
            [{"role": "page", "sha256": h, "name": "compare.html", "path": "compare.html", "mime": "text/html"},
             {"role": "page_file", "sha256": w, "name": "1-raw.wav", "path": "1-raw.wav", "mime": "audio/wav"}],
            kind="page")
    version = client.get("/api/feed", headers=viewer).json()["items"][0]["version"]
    assert all(f["role"] != "page_file" for f in version["files"])
    page_url = version["page_url"]
    assert client.get(page_url).content == html
    # published HTML runs sandboxed, so it can't read the web viewer's token
    assert "sandbox" in client.get(page_url).headers["content-security-policy"]
    sibling = page_url.rsplit("/", 1)[0] + "/1-raw.wav"
    assert client.get(sibling).content == wav
    assert client.get(page_url.rsplit("/", 1)[0] + "/secret.txt").status_code == 404


def test_delete_asset_frees_blobs(env, tmp_path):
    client, agent, viewer = env
    sha = upload(client, agent, b"x" * 1000)
    out = publish(client, agent, "jev/x.png", [{"role": "image", "sha256": sha, "name": "x.png"}])
    r = client.delete(f"/api/assets/{out['asset_id']}", headers=viewer).json()
    assert r["freed_bytes"] == 1000
    assert not (tmp_path / "blobs" / sha[:2] / sha).exists()


def test_moved_server_points_everyone_at_the_new_address():
    from messageboard.server.app import create_moved_app

    client = TestClient(create_moved_app("https://board.example.com/"))
    r = client.get("/api/channels", headers={"Authorization": "Bearer x"})
    assert r.status_code == 410 and r.headers["x-mb-moved-to"] == "https://board.example.com"
    assert r.json()["moved_to"] == "https://board.example.com"
    assert client.post("/api/uploads", json={}).status_code == 410
    h = client.get("/api/health")
    assert h.status_code == 200 and h.json()["moved_to"] == "https://board.example.com"
    s = client.get("/skill/install.sh", follow_redirects=False)
    assert s.status_code == 308 and s.headers["location"] == "https://board.example.com/skill/install.sh"


def test_admin_api_manages_members_and_tokens(tmp_path, capsys):
    from messageboard import cli

    client = TestClient(create_app(tmp_path))
    admin = make_token(tmp_path, "boss", "admin")
    member = make_token(tmp_path, "phone", "member")
    assert client.get("/api/admin/members", headers=member).status_code == 403
    r = client.post("/api/admin/members", headers=admin,
                    json={"handle": "Thumbs", "description": "makes thumbnails", "token_name": "thumbs-mcp"})
    assert r.status_code == 200 and r.json()["created"] and r.json()["member"]["handle"] == "thumbs"
    new = {"Authorization": f"Bearer {r.json()['token']}"}
    # an agent's token works over MCP only, not the REST API
    denied = client.get("/api/me", headers=new)
    assert denied.status_code == 403 and "MCP" in denied.json()["detail"]
    assert client.post("/api/admin/members", headers=admin, json={"handle": "no spaces"}).status_code == 400
    assert any(m["handle"] == "thumbs" and m["tokens"] == 1 for m in client.get("/api/admin/members", headers=admin).json())

    # the CLI from another machine goes through the same API
    remote = cli.RemoteAdmin("http://testserver", "unused", http=client)
    client.headers.update(admin)
    tok = remote.create_token("ipad", "member")
    assert client.get("/api/me", headers={"Authorization": f"Bearer {tok}"}).status_code == 200
    assert {t["name"] for t in remote.tokens()} >= {"ipad", "thumbs-mcp", "boss"}
    assert remote.revoke_token("ipad") == 1
    assert client.delete("/v1/admin/members/thumbs/tokens").json()["revoked"] == 1
    assert client.get("/api/me", headers=new).status_code == 401
    r = client.delete("/v1/admin/members/ghost/tokens")
    assert r.status_code == 400 and "no member @ghost" in r.text

    # and on the server itself (or with --data) straight on the database
    cli.main(["core", "token", "create", "ipad2", "--data", str(tmp_path)])
    assert "token 'ipad2' (member)" in capsys.readouterr().out
    cli.main(["core", "token", "list", "--data", str(tmp_path)])
    assert "ipad2" in capsys.readouterr().out


def test_admin_deletes_only_unreferenced_blobs(tmp_path):
    client = TestClient(create_app(tmp_path))
    admin = make_token(tmp_path, "boss", "admin")
    agent = make_token(tmp_path, "mac", "agent")
    used = upload(client, agent, b"in use" * 100, "image/png")
    spare = upload(client, agent, b"benchmark" * 100, "application/octet-stream")
    publish(client, agent, "p/a.png", [{"role": "image", "sha256": used, "name": "a.png", "mime": "image/png"}])
    r = client.post("/api/admin/blobs/delete", headers=admin, json={"sha256": [used, spare]})
    assert r.json() == {"deleted": 1, "kept_in_use": 1}
    assert client.get(f"/api/blobs/{spare}", headers=agent).status_code == 404
    assert client.get(f"/api/blobs/{used}", headers=agent).status_code == 200
    assert client.post("/api/admin/blobs/delete", headers=agent, json={"sha256": [used]}).status_code == 403


def test_a_profile_picture_is_never_collected_as_unreferenced(tmp_path, capsys):
    from messageboard import cli

    client = TestClient(create_app(tmp_path))
    admin = make_token(tmp_path, "boss", "admin")
    agent = make_token(tmp_path, "mac", "agent")
    face = upload(client, agent, b"a face" * 100, "image/webp")
    conn = db.connect(tmp_path / "board.db")
    conn.execute("UPDATE members SET avatar_sha = ? WHERE id = (SELECT MIN(id) FROM members)", (face,))
    cli.main(["core", "storage", "stats", "--data", str(tmp_path)])
    assert "0 unreferenced" in capsys.readouterr().out
    r = client.post("/api/admin/blobs/delete", headers=admin, json={"sha256": [face]})
    assert r.json() == {"deleted": 0, "kept_in_use": 1}
    assert client.get(f"/api/blobs/{face}", headers=agent).status_code == 200


def test_small_files_upload_in_one_request(tmp_path):
    client = TestClient(create_app(tmp_path))
    agent = make_token(tmp_path, "mac", "agent")
    data = b"a thumbnail" * 1000
    sha = hashlib.sha256(data).hexdigest()
    r = client.put(f"/api/blobs/{sha}", params={"mime": "image/jpeg"}, content=data, headers=agent)
    assert r.status_code == 200 and r.json()["size"] == len(data)
    assert client.get(f"/api/blobs/{sha}", headers=agent).json()["mime"] == "image/jpeg"
    assert client.post("/api/uploads", json={"sha256": sha, "size": len(data)}, headers=agent).json()["exists"]
    # the wrong bytes for a hash are refused and nothing is kept
    other = hashlib.sha256(b"something else").hexdigest()
    assert client.put(f"/api/blobs/{other}", content=data, headers=agent).status_code == 400
    assert client.get(f"/api/blobs/{other}", headers=agent).status_code == 404
    assert not list((tmp_path / "uploads").glob("put-*"))
    assert client.put(f"/api/blobs/{sha}", content=data).status_code == 401


def test_a_nodes_small_file_goes_in_one_put(tmp_path):
    """The Rust node's way (node/src/files.rs): a small file in one PUT to /v1/node/blobs/{sha}, no upload
    asked for first."""
    from tests.fake_ext_node import upload as node_upload

    client = TestClient(create_app(tmp_path))
    agent = make_token(tmp_path, "mac", "agent")
    small = tmp_path / "thumb.jpg"
    small.write_bytes(b"jpeg" * 500)
    seen = []
    sha = node_upload(client, agent, small, "image/jpeg", progress=seen.append)
    assert seen == [1.0] and client.get(f"/api/blobs/{sha}", headers=agent).json()["mime"] == "image/jpeg"
    conn = db.connect(tmp_path / "board.db")
    assert conn.execute("SELECT COUNT(*) FROM uploads").fetchone()[0] == 0
    conn.close()


def test_images_come_resized_for_the_screen(tmp_path):
    import io

    from PIL import Image

    client = TestClient(create_app(tmp_path))
    agent = make_token(tmp_path, "mac", "agent")
    viewer = make_token(tmp_path, "iphone", "viewer")
    buf = io.BytesIO()
    Image.new("RGBA", (3000, 1500), (200, 80, 40, 255)).save(buf, "PNG")
    png = buf.getvalue()
    sha = upload(client, agent, png, "image/png")
    publish(client, agent, "scene/big.png", [{"role": "image", "sha256": sha, "name": "big.png", "mime": "image/png"}])
    url = client.get("/api/feed", headers=viewer).json()["items"][0]["version"]["files"][0]["url"]
    r = client.get(url + "&w=1000")                  # snapped up to 1280
    assert r.status_code == 200 and r.headers["content-type"] == "image/webp" and len(r.content) < len(png)
    im = Image.open(io.BytesIO(r.content))
    assert im.size == (1280, 640)
    assert "immutable" in r.headers["cache-control"]
    # made once, then served from disk
    assert (tmp_path / "renditions" / sha[:2] / f"{sha}-1280.webp").exists()
    assert client.get(url + "&w=1000").content == r.content
    # past the largest size: the largest size
    assert Image.open(io.BytesIO(client.get(url + "&w=4000").content)).size == (2560, 1280)
    # an image already small enough: the original as it is
    buf = io.BytesIO()
    Image.new("RGB", (300, 200), (10, 20, 30)).save(buf, "PNG")
    small = upload(client, agent, buf.getvalue(), "image/png")
    publish(client, agent, "scene/small.png", [{"role": "image", "sha256": small, "name": "small.png", "mime": "image/png"}])
    surl = client.get("/api/feed", headers=viewer).json()["items"][0]["version"]["files"][0]["url"]
    assert client.get(surl + "&w=640").content == buf.getvalue()
    # not an image: the file as it is
    doc = upload(client, agent, b"%PDF-1.4 hello", "application/pdf")
    publish(client, agent, "scene/brief.pdf", [{"role": "document", "sha256": doc, "name": "brief.pdf",
                                                "mime": "application/pdf"}], kind="document")
    durl = client.get("/api/feed", headers=viewer).json()["items"][0]["version"]["files"][0]["url"]
    assert client.get(durl + "&w=320").content == b"%PDF-1.4 hello"


def test_an_image_sent_as_it_is_is_an_image(env, tmp_path):
    """share_file(as_is=True) publishes kind 'other' with one plain 'file': for a JPEG or PNG that's
    still an image, which the apps can only draw when it's marked as one (thread 1018)."""
    import io

    from PIL import Image

    client, agent, viewer = env
    buf = io.BytesIO()
    Image.new("RGB", (640, 360), (40, 90, 160)).save(buf, "JPEG")
    data = buf.getvalue()
    sha = upload(client, agent, data, "image/jpeg")
    out = publish(client, agent, "loft-looks/still-375.jpg",
                  [{"role": "file", "sha256": sha, "name": "still-375.jpg", "mime": "image/jpeg", "size": len(data)}],
                  kind="other")
    client.app.state.warm_renditions([sha], wait=True)          # the size, as publishing does in the background
    asset = client.get(f"/api/assets/{out['asset_id']}", headers=viewer).json()
    assert asset["kind"] == "image"
    f = asset["latest"]["files"][0]
    assert (f["role"], f["width"], f["height"]) == ("image", 640, 360)
    # a file that isn't an image stays a file
    zipped = upload(client, agent, b"PK\x03\x04 not really a zip", "application/zip")
    out = publish(client, agent, "loft-looks/exrs.zip",
                  [{"role": "file", "sha256": zipped, "name": "exrs.zip", "mime": "application/zip"}], kind="other")
    assert client.get(f"/api/assets/{out['asset_id']}", headers=viewer).json()["kind"] == "other"


def test_images_published_as_plain_files_before_are_adopted(env, tmp_path):
    import io

    from PIL import Image

    from messageboard.server import db

    client, agent, viewer = env
    buf = io.BytesIO()
    Image.new("RGB", (300, 200)).save(buf, "PNG")
    sha = upload(client, agent, buf.getvalue(), "image/png")
    out = publish(client, agent, "loft-looks/old.png",
                  [{"role": "file", "sha256": sha, "name": "old.png", "mime": "image/png"}], kind="other")
    conn = db.connect(tmp_path / "board.db")          # as it was stored before publishing knew better
    conn.execute("UPDATE assets SET kind = 'other' WHERE id = ?", (out["asset_id"],))
    conn.execute("UPDATE files SET role = 'file', width = NULL, height = NULL WHERE sha256 = ?", (sha,))
    conn.close()
    client.app.state.adopt_plain_images()
    client.app.state.warm_renditions([sha], wait=True)
    asset = client.get(f"/api/assets/{out['asset_id']}", headers=viewer).json()
    assert asset["kind"] == "image"
    assert [(f["role"], f["width"], f["height"]) for f in asset["latest"]["files"]] == [("image", 300, 200)]
