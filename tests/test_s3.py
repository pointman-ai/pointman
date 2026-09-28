"""The S3 backend (Hetzner Object Storage in production), against moto's fake S3."""

import boto3
import pytest
from fastapi.testclient import TestClient

moto = pytest.importorskip("moto")

from dailies.server.app import create_app  # noqa: E402
from tests.test_server import make_token, publish, upload  # noqa: E402


@pytest.fixture
def s3_env(tmp_path, monkeypatch):
    monkeypatch.setenv("DAILIES_STORAGE", "s3")
    monkeypatch.setenv("DAILIES_S3_BUCKET", "dailies-test")
    monkeypatch.setenv("DAILIES_S3_REGION", "us-east-1")
    monkeypatch.setenv("DAILIES_S3_ACCESS_KEY", "test")
    monkeypatch.setenv("DAILIES_S3_SECRET_KEY", "test")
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
