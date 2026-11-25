"""The S3 backend (Hetzner Object Storage in production), against moto's fake S3."""

import time

import boto3
import pytest
from fastapi.testclient import TestClient

moto = pytest.importorskip("moto")

from messageboard.server.app import create_app  # noqa: E402
from tests.fake_ext_node import upload as node_upload  # noqa: E402
from tests.test_server import make_token, publish, upload  # noqa: E402


@pytest.fixture
def s3_env(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "s3")
    monkeypatch.setenv("MB_S3_BUCKET", "dailies-test")
    monkeypatch.setenv("MB_S3_REGION", "us-east-1")
    monkeypatch.setenv("MB_S3_ACCESS_KEY", "test")
    monkeypatch.setenv("MB_S3_SECRET_KEY", "test")
    with moto.mock_aws():
        boto3.client("s3", region_name="us-east-1").create_bucket(Bucket="dailies-test")
        app = create_app(tmp_path)
        yield TestClient(app), make_token(tmp_path, "mac", "agent"), make_token(tmp_path, "iphone", "viewer"), app


def test_media_redirects_to_presigned_s3(s3_env):
    client, agent, viewer, app = s3_env
    app.state.blob_cache.max_blob = 1024        # bigger than this: straight from the bucket
    data = b"\x00\x01video bytes" * 1000
    sha = upload(client, agent, data, "video/mp4", chunk=4096)
    assert app.state.storage.has(sha)
    assert not list((app.state.data_dir / "uploads").glob("*.part"))
    publish(client, agent, "jev/cut.mp4", [{"role": "video", "sha256": sha, "name": "cut.mp4", "mime": "video/mp4"}],
            kind="video")
    url = client.get("/api/feed", headers=viewer).json()["items"][0]["version"]["files"][0]["url"]
    r = client.get(url, follow_redirects=False)
    assert r.status_code == 307
    assert "dailies-test" in r.headers["location"] and "X-Amz-Signature" in r.headers["location"]
    assert b"".join(app.state.storage.iter_bytes(sha)) == data


def test_page_html_is_proxied_from_s3(s3_env):
    client, agent, viewer, app = s3_env
    html = b"<p>hello</p>"
    sha = upload(client, agent, html, "text/html")
    publish(client, agent, "jev/p.html", [{"role": "page", "sha256": sha, "name": "p.html", "path": "p.html",
                                           "mime": "text/html"}], kind="page")
    page = client.get("/api/feed", headers=viewer).json()["items"][0]["version"]["page_url"]
    r = client.get(page, follow_redirects=False)
    assert r.status_code == 200 and r.content == html


def test_push_s3_copies_local_blobs_once(tmp_path, monkeypatch, capsys):
    """Moving a local library into the bucket: uploads in parallel, keeps the local files, skips what's there."""
    from messageboard import cli

    client = TestClient(create_app(tmp_path))
    agent = make_token(tmp_path, "mac", "agent")
    shas = [upload(client, agent, f"blob {i}".encode() * 500, "image/png") for i in range(5)]
    for var, value in {"MB_S3_BUCKET": "dailies-test", "MB_S3_REGION": "us-east-1",
                       "MB_S3_ACCESS_KEY": "test", "MB_S3_SECRET_KEY": "test"}.items():
        monkeypatch.setenv(var, value)
    with moto.mock_aws():
        s3 = boto3.client("s3", region_name="us-east-1")
        s3.create_bucket(Bucket="dailies-test")
        cli.main(["core", "storage", "push-s3", "--data", str(tmp_path), "--jobs", "3"])
        keys = {o["Key"] for o in s3.list_objects_v2(Bucket="dailies-test")["Contents"]}
        assert keys == {f"blobs/{s[:2]}/{s}" for s in shas}
        assert all((tmp_path / "blobs" / s[:2] / s).exists() for s in shas)
        cli.main(["core", "storage", "push-s3", "--data", str(tmp_path)])
        assert "5 of 5 blobs already in the bucket; uploading 0" in capsys.readouterr().out


# ---------------------------------------------------------------- direct uploads (real HTTP to a fake S3)


@pytest.fixture
def s3_http(tmp_path, monkeypatch):
    """A moto S3 server on a real port, so presigned part URLs can be PUT to like the real bucket."""
    import socket

    from moto.server import ThreadedMotoServer

    sock = socket.socket()
    sock.bind(("127.0.0.1", 0))
    port = sock.getsockname()[1]
    sock.close()
    server = ThreadedMotoServer(ip_address="127.0.0.1", port=port, verbose=False)
    server.start()
    endpoint = f"http://127.0.0.1:{port}"
    for var, value in {"MB_STORAGE": "s3", "MB_S3_BUCKET": "direct-test", "MB_S3_REGION": "us-east-1",
                       "MB_S3_ENDPOINT": endpoint, "MB_S3_PATH_STYLE": "1",
                       "MB_S3_ACCESS_KEY": "test", "MB_S3_SECRET_KEY": "test"}.items():
        monkeypatch.setenv(var, value)
    s3 = boto3.client("s3", endpoint_url=endpoint, region_name="us-east-1",
                      aws_access_key_id="test", aws_secret_access_key="test")
    s3.create_bucket(Bucket="direct-test")
    app = create_app(tmp_path)
    web = TestClient(app)
    token = make_token(tmp_path, "mac", "agent")
    yield web, token, s3, app
    import httpx

    httpx.post(f"{endpoint}/moto-api/reset")   # moto's state is process-wide
    server.stop()


def test_direct_upload_goes_to_the_bucket_in_parallel_parts(s3_http, tmp_path):
    import hashlib
    import os

    web, token, s3, app = s3_http
    data = os.urandom(23 * 1024 * 1024)            # 5 parts of 5 MiB, the last one short
    f = tmp_path / "big.mov"
    f.write_bytes(data)
    seen = []
    sha = node_upload(web, token, f, "video/quicktime", part_size=5 << 20, progress=seen.append)    # as a node does
    assert sha == hashlib.sha256(data).hexdigest()
    body = s3.get_object(Bucket="direct-test", Key=f"blobs/{sha[:2]}/{sha}")
    assert body["ContentType"] == "video/quicktime" and body["Body"].read() == data
    assert not list((tmp_path / "uploads").glob("*.part"))       # nothing went through the server's disk
    assert seen[-1] == 1.0
    # uploading it again is free
    again = web.post("/v1/node/uploads", json={"sha256": sha, "size": len(data), "direct": True}, headers=token)
    assert again.json() == {"exists": True}


def test_direct_upload_resumes_with_only_the_missing_parts(s3_http, tmp_path):
    import hashlib
    import os

    import httpx

    web, token, s3, app = s3_http
    web.headers.update(token)
    data = os.urandom(12 * 1024 * 1024)
    sha = hashlib.sha256(data).hexdigest()
    f = tmp_path / "clip.mp4"
    f.write_bytes(data)
    ask = {"sha256": sha, "size": len(data), "mime": "video/mp4", "direct": True, "part_size": 5 << 20}
    start = web.post("/api/uploads", json=ask).json()
    assert start["mode"] == "s3" and start["part_count"] == 3 and len(start["parts"]) == 3
    # only part 2 makes it before the laptop sleeps
    assert httpx.put(start["parts"][1]["url"], content=data[5 << 20:10 << 20]).status_code == 200
    again = web.post("/api/uploads", json=ask).json()
    assert again["id"] == start["id"] and again["received"] == 5 << 20
    assert [p["number"] for p in again["parts"]] == [1, 3]
    # finishing early says what's missing
    early = web.post(f"/api/uploads/{start['id']}/complete")
    assert early.status_code == 409 and early.json()["missing"] == [1, 3]
    seen = []
    assert node_upload(web, token, f, "video/mp4", part_size=5 << 20, progress=seen.append) == sha
    assert seen[0] == pytest.approx(5 / 12)
    assert s3.get_object(Bucket="direct-test", Key=f"blobs/{sha[:2]}/{sha}")["Body"].read() == data


def test_direct_upload_with_the_wrong_bytes_is_rejected(s3_http, tmp_path):
    import hashlib
    import os

    import httpx

    web, token, s3, app = s3_http
    web.headers.update(token)
    data = os.urandom(6 * 1024 * 1024)
    sha = hashlib.sha256(data).hexdigest()
    start = web.post("/api/uploads", json={"sha256": sha, "size": len(data), "direct": True,
                                            "part_size": 5 << 20}).json()
    for part, chunk in zip(start["parts"], [os.urandom(5 << 20), data[5 << 20:]]):
        assert httpx.put(part["url"], content=chunk).status_code == 200
    r = web.post(f"/api/uploads/{start['id']}/complete")
    assert r.status_code == 400
    assert "Contents" not in s3.list_objects_v2(Bucket="direct-test", Prefix=f"blobs/{sha[:2]}/{sha}")
    assert web.post("/api/uploads", json={"sha256": sha, "size": len(data), "direct": True}).json()["exists"] is False


def test_stale_direct_uploads_are_aborted(s3_http):
    import hashlib

    web, token, s3, app = s3_http
    web.headers.update(token)
    data = b"x" * (6 << 20)
    sha = hashlib.sha256(data).hexdigest()
    web.post("/api/uploads", json={"sha256": sha, "size": len(data), "direct": True})
    assert len(s3.list_multipart_uploads(Bucket="direct-test").get("Uploads", [])) == 1
    from messageboard.server import db
    conn = db.connect(app.state.data_dir / "board.db")
    conn.execute("UPDATE uploads SET created_at = created_at - 8 * 86400")
    conn.close()
    assert app.state.clean_stale_uploads() == 1
    assert not s3.list_multipart_uploads(Bucket="direct-test").get("Uploads")


# ---------------------------------------------------------------- a bucket upload is its starter's (MB-830)


def asked(web, headers, data: bytes) -> dict:
    """POST /api/uploads straight to the bucket, in 5 MiB parts: the upload, with its parts' URLs."""
    import hashlib

    return web.post("/api/uploads", headers=headers, json={"sha256": hashlib.sha256(data).hexdigest(),
                                                           "size": len(data), "direct": True,
                                                           "part_size": 5 << 20}).json()


def sent(up: dict, chunks: list[bytes]) -> None:
    import httpx

    for part, chunk in zip(up["parts"], chunks):
        assert httpx.put(part["url"], content=chunk).status_code == 200


def in_bucket(s3) -> list[str]:
    return sorted(o["Key"] for o in s3.list_objects_v2(Bucket="direct-test").get("Contents", []))


def test_a_bucket_upload_is_its_starters_alone(s3_http):
    """Asking for bytes someone else is sending starts an upload of your own, at a key of its own: theirs isn't
    yours to send to or finish, and it still finishes."""
    import hashlib
    import os

    web, mac, s3, app = s3_http
    linux = make_token(app.state.data_dir, "linux", "agent")
    data = os.urandom(6 << 20)
    sha = hashlib.sha256(data).hexdigest()
    mine = asked(web, mac, data)
    theirs = asked(web, linux, data)
    assert mine["mode"] == theirs["mode"] == "s3" and mine["id"] != theirs["id"]
    assert all(f"/staging/{mine['id']}?" in p["url"] for p in mine["parts"])
    assert web.post(f"/api/uploads/{mine['id']}/complete", headers=linux).status_code == 404
    assert web.put(f"/api/uploads/{mine['id']}", params={"offset": 0}, content=b"x", headers=linux).status_code == 404
    assert asked(web, mac, data)["id"] == mine["id"]                 # asking again resumes your own
    sent(mine, [data[:5 << 20], data[5 << 20:]])
    assert web.post(f"/api/uploads/{mine['id']}/complete", headers=mac).json() == {"sha256": sha}
    assert s3.get_object(Bucket="direct-test", Key=f"blobs/{sha[:2]}/{sha}")["Body"].read() == data
    assert f"staging/{mine['id']}" not in in_bucket(s3)


def test_two_starters_of_the_same_bytes_both_finish_with_one_blob(s3_http):
    import hashlib
    import os

    web, mac, s3, app = s3_http
    linux = make_token(app.state.data_dir, "linux", "agent")
    data = os.urandom(6 << 20)
    sha = hashlib.sha256(data).hexdigest()
    ups = [(asked(web, who, data), who) for who in (mac, linux)]
    for up, who in ups:
        sent(up, [data[:5 << 20], data[5 << 20:]])
    for up, who in ups:
        r = web.post(f"/api/uploads/{up['id']}/complete", headers=who)
        assert r.status_code == 200 and r.json() == {"sha256": sha}, r.text
    assert in_bucket(s3) == [f"blobs/{sha[:2]}/{sha}"]             # one blob, no staged copies left


def test_wrong_bytes_finishing_after_the_right_ones_leave_the_stored_blob(s3_http):
    """A wrong upload's check deletes only its own key, never the blob another upload stored."""
    import hashlib
    import os

    web, mac, s3, app = s3_http
    linux = make_token(app.state.data_dir, "linux", "agent")
    data = os.urandom(6 << 20)
    sha = hashlib.sha256(data).hexdigest()
    good, bad = asked(web, mac, data), asked(web, linux, data)
    sent(good, [data[:5 << 20], data[5 << 20:]])
    assert web.post(f"/api/uploads/{good['id']}/complete", headers=mac).status_code == 200
    sent(bad, [os.urandom(5 << 20), data[5 << 20:]])
    assert web.post(f"/api/uploads/{bad['id']}/complete", headers=linux).status_code == 400
    assert s3.get_object(Bucket="direct-test", Key=f"blobs/{sha[:2]}/{sha}")["Body"].read() == data
    assert in_bucket(s3) == [f"blobs/{sha[:2]}/{sha}"]


def test_small_media_is_served_from_the_board_cache(s3_env):
    client, agent, viewer, app = s3_env
    data = b"thumbnail bytes" * 200
    sha = upload(client, agent, data, "image/jpeg")
    publish(client, agent, "jev/t.jpg", [{"role": "image", "sha256": sha, "name": "t.jpg", "mime": "image/jpeg"}])
    url = client.get("/api/feed", headers=viewer).json()["items"][0]["version"]["files"][0]["url"]
    r = client.get(url, follow_redirects=False)
    assert r.status_code == 200 and r.content == data and r.headers["content-type"] == "image/jpeg"
    assert "immutable" in r.headers["cache-control"]
    cached = app.state.data_dir / "cache" / sha[:2] / sha
    assert cached.read_bytes() == data
    # served from disk next time, even if the bucket copy went away
    app.state.storage.client.delete_object(Bucket="dailies-test", Key=f"blobs/{sha[:2]}/{sha}")
    assert client.get(url).content == data


def test_blob_cache_evicts_least_recently_used(tmp_path):
    import hashlib
    import os
    import time

    from messageboard.server.storage import BlobCache

    blobs = {hashlib.sha256(b).hexdigest(): b for b in [os.urandom(1000) for _ in range(5)]}
    cache = BlobCache(tmp_path, max_bytes=3000, max_blob=10_000)
    order = list(blobs)
    for sha in order:
        cache.get(sha, lambda s: iter([blobs[s]]))
        time.sleep(0.01)
    left = {p.name for p in tmp_path.glob("*/*")}
    assert order[-1] in left and order[0] not in left and len(left) <= 3
    bad = hashlib.sha256(b"x").hexdigest()
    with pytest.raises(ValueError):
        cache.get(bad, lambda s: iter([b"not x"]))
    assert not (tmp_path / bad[:2] / bad).exists()


def test_big_files_come_with_a_direct_stream_url(s3_env):
    client, agent, viewer, app = s3_env
    app.state.blob_cache.max_blob = 1024
    data = b"frame" * 2000
    sha = upload(client, agent, data, "video/mp4")
    small = upload(client, agent, b"poster", "image/jpeg")
    publish(client, agent, "jev/v.mp4", [{"role": "video", "sha256": sha, "name": "v.mp4", "mime": "video/mp4",
                                          "size": len(data)},
                                         {"role": "poster", "sha256": small, "name": "p.jpg", "mime": "image/jpeg",
                                          "size": 6}], kind="video")
    files = {f["role"]: f for f in client.get("/api/feed", headers=viewer).json()["items"][0]["version"]["files"]}
    assert "X-Amz-Signature" in files["video"]["stream_url"] and "dailies-test" in files["video"]["stream_url"]
    assert "stream_url" not in files["poster"]          # small: served by the board itself


def test_v1_uploads_to_the_bucket_are_staged_and_checked(s3_http):
    """API v1 (CreateUpload, CompleteUpload): parts go to the upload's own key, and become the blob only once they
    match the sha256, so a wrong upload of stored bytes (another workspace's) can't overwrite or delete them."""
    import hashlib
    import os

    import httpx

    web, _, s3, app = s3_http

    def start(ask) -> dict:
        r = web.post("/v1/workspaces/ws_1/uploads", json=ask, headers=james)
        assert r.status_code == 201, r.text
        return r.json()["upload"]

    def complete(up):
        return web.post(f"/v1/workspaces/ws_1/uploads/{up['id']}:complete", json={}, headers=james)

    james = make_token(app.state.data_dir, "james", "member", "human")
    data = os.urandom(18 * 1024 * 1024)
    sha = hashlib.sha256(data).hexdigest()
    blob = f"blobs/{sha[:2]}/{sha}"
    s3.put_object(Bucket="direct-test", Key=blob, Body=data)        # stored already, for another workspace
    ask = {"sha256": sha, "size": len(data), "mime": "video/mp4"}
    up = start(ask)
    assert up["via"] == "VIA_BUCKET" and [int(p["size"]) for p in up["parts"]] == [8 << 20, 8 << 20, 2 << 20]
    for p in up["parts"]:
        assert httpx.put(p["url"], content=os.urandom(int(p["size"]))).status_code == 200
    r = complete(up)
    assert r.status_code == 400, r.text
    assert s3.get_object(Bucket="direct-test", Key=blob)["Body"].read() == data
    assert not s3.list_objects_v2(Bucket="direct-test", Prefix="staging/").get("Contents")
    up = start(ask)
    at = 0
    for p in up["parts"]:
        assert httpx.put(p["url"], content=data[at:at + int(p["size"])]).status_code == 200
        at += int(p["size"])
    assert complete(up).json()["upload"]["done"] is True
    assert s3.get_object(Bucket="direct-test", Key=blob)["Body"].read() == data
    assert not s3.list_objects_v2(Bucket="direct-test", Prefix="staging/").get("Contents")
    # a new blob: copied out of staging with its type
    data2 = os.urandom(17 * 1024 * 1024)
    sha2 = hashlib.sha256(data2).hexdigest()
    up = start({"sha256": sha2, "size": len(data2), "mime": "video/mp4"})
    at = 0
    for p in up["parts"]:
        httpx.put(p["url"], content=data2[at:at + int(p["size"])])
        at += int(p["size"])
    assert complete(up).json()["upload"]["done"] is True
    got = s3.get_object(Bucket="direct-test", Key=f"blobs/{sha2[:2]}/{sha2}")
    assert got["Body"].read() == data2 and got["ContentType"] == "video/mp4"


def test_backup_copies_cores_dumps_off_the_server(s3_env, tmp_path, capsys):
    """gtm, thread 2850 [3523]: on Postgres the dumps stayed on the box. `backup` copies each one the
    bucket hasn't got, keeps the newest --keep there, and fails when there's nothing to copy."""
    from messageboard import cli

    client, agent, viewer, app = s3_env
    data, dumps = app.state.data_dir, tmp_path / "backups"
    dumps.mkdir()
    s3 = boto3.client("s3", region_name="us-east-1")
    with pytest.raises(SystemExit, match="no dumps"):
        cli.main(["core", "backup", "--data", str(data), "--dumps", str(dumps)])
    for hour in ("03", "09", "15"):
        (dumps / f"mb-2026-10-06T{hour}.dump").write_bytes(b"PGDMP" + hour.encode())
    (dumps / ".mb-2026-10-06T21.dump.part").write_bytes(b"PGDMP half")          # still being written
    cli.main(["core", "backup", "--data", str(data), "--dumps", str(dumps), "--keep", "2"])
    # the newest two: the oldest would only be pruned again
    assert capsys.readouterr().out.startswith("copied 2 dump(s) to the bucket (newest mb-2026-10-06T15.dump")
    keys = sorted(o["Key"] for o in s3.list_objects_v2(Bucket="dailies-test", Prefix="backups/")["Contents"])
    assert [k for k in keys if k.startswith("backups/mb-")] == ["backups/mb-2026-10-06T09.dump",
                                                               "backups/mb-2026-10-06T15.dump"]
    assert s3.get_object(Bucket="dailies-test", Key="backups/mb-2026-10-06T15.dump")["Body"].read() == b"PGDMP15"
    cli.main(["core", "backup", "--data", str(data), "--dumps", str(dumps), "--keep", "2"])        # nothing new
    assert capsys.readouterr().out.startswith("copied 0 dump(s)")
