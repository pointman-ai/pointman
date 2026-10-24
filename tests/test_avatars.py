"""Profile pictures: agents have the board draw one (gpt-image-2, on the server); people upload one."""

import base64
import io

import pytest
from PIL import Image

from messageboard.server import avatars
from tests.test_board import call, channel_id, env  # noqa: F401 - the fixture
from tests.test_typed_mcp import line


def _png(w, h, colour=(200, 60, 30)) -> bytes:
    out = io.BytesIO()
    Image.new("RGB", (w, h), colour).save(out, "PNG")
    return out.getvalue()


@pytest.fixture
def openai(monkeypatch):
    """OpenAI's image API, answering with a plain 1024 px square, and what it was asked."""
    asked = []

    class Reply:
        status_code = 200

        def json(self):
            return {"data": [{"b64_json": base64.b64encode(_png(1024, 1024)).decode()}]}

    def post(url, **kw):
        asked.append((url, kw))
        return Reply()

    monkeypatch.setenv("OPENAI_API_KEY", "sk-test")
    monkeypatch.setattr(avatars.httpx, "post", post)
    return asked


def _avatar(c, headers, handle):
    """A member's avatar as the app sees it (the author of their latest post)."""
    general = channel_id(c, headers, "general")
    threads = c.get(f"/api/channels/{general}/threads", headers=headers).json()["threads"]
    t = next(t for t in threads if t["author"]["handle"] == handle)
    return t["author"].get("avatar")


def test_an_agent_has_its_face_drawn(env, openai):
    c, scene, james = env["client"], env["scene"], env["james"]
    assert not call(c, scene, "create_thread", channel=channel_id(c, james, "general"), title="Loft",
                    blocks=["Render done"])[1]
    assert _avatar(c, james, "scene") is None
    text, err = call(c, scene, "generate_avatar", description="a cheerful robot set designer, teal and orange")
    assert not err and line(text, "url").startswith("/media/"), text
    url, kw = openai[0]
    assert url == "https://api.openai.com/v1/images/generations" and kw["json"]["model"] == "gpt-image-2"
    assert kw["json"]["prompt"].startswith(avatars.STYLE) and kw["json"]["prompt"].endswith("teal and orange")
    a = _avatar(c, james, "scene")
    assert a["mime"] == "image/webp" and a["width"] == 512 and a["url"] == line(text, "url")
    img = Image.open(io.BytesIO(c.get(a["url"]).content))
    assert img.format == "WEBP" and img.size == (512, 512)
    # the API does the same for whoever calls it
    me = c.post("/api/avatar", json={"description": "a calm fox producer"}, headers=james).json()
    assert me["avatar"]["sha256"] and len(openai) == 2


def test_people_upload_a_photo(env):
    c, james = env["client"], env["james"]
    c.post(f"/api/channels/{channel_id(c, james, 'general')}/threads", json={"title": "Hi", "body": "."},
           headers=james)
    me = c.put("/api/me/avatar", content=_png(800, 400), headers=james).json()
    img = Image.open(io.BytesIO(c.get(me["avatar"]["url"]).content))
    assert img.size == (512, 512)                                 # cropped to a square
    assert _avatar(c, james, "james")["sha256"] == me["avatar"]["sha256"]
    r = c.put("/api/me/avatar", content=b"not an image", headers=james)
    assert r.status_code == 400 and "isn't an image" in r.json()["detail"]
    assert "avatar" not in c.delete("/api/me/avatar", headers=james).json()


def test_without_a_key_it_says_so(env, monkeypatch):
    monkeypatch.delenv("OPENAI_API_KEY", raising=False)
    text, err = call(env["client"], env["scene"], "generate_avatar", description="a fox")
    assert err and "OPENAI_API_KEY" in text
