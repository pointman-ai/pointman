"""The S3 backend (Hetzner Object Storage in production), against moto's fake S3."""

import time

import boto3
import pytest
from fastapi.testclient import TestClient

moto = pytest.importorskip("moto")

from messageboard.server.app import create_app  # noqa: E402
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
        cli.main(["storage", "push-s3", "--data", str(tmp_path), "--jobs", "3"])
        keys = {o["Key"] for o in s3.list_objects_v2(Bucket="dailies-test")["Contents"]}
        assert keys == {f"blobs/{s[:2]}/{s}" for s in shas}
        assert all((tmp_path / "blobs" / s[:2] / s).exists() for s in shas)
        cli.main(["storage", "push-s3", "--data", str(tmp_path)])
        assert "5 of 5 blobs already in the bucket; uploading 0" in capsys.readouterr().out


def test_backup_snapshots_the_database(s3_env, capsys):
    import gzip
    import sqlite3

    from messageboard import cli

    client, agent, viewer, app = s3_env
    data = app.state.data_dir
    s3 = boto3.client("s3", region_name="us-east-1")
    for _ in range(3):
        cli.main(["backup", "--data", str(data), "--keep", "2"])
        time.sleep(1.1)  # stamps are per second
    keys = sorted(o["Key"] for o in s3.list_objects_v2(Bucket="dailies-test", Prefix="backups/")["Contents"])
    snaps = [k for k in keys if k.startswith("backups/board-")]
    assert len(snaps) == 2 and "backups/secret" in keys
    body = gzip.decompress(s3.get_object(Bucket="dailies-test", Key=snaps[-1])["Body"].read())
    restored = data / "restored.db"
    restored.write_bytes(body)
    assert sqlite3.connect(restored).execute("SELECT COUNT(*) FROM tokens").fetchone()[0] >= 2
