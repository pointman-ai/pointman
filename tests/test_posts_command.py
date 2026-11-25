"""/posts (TYPES-4, typed since TYPES-8): posts_service.proto's PostService as slash commands, the twins of `pointman
posts`, run as their routes run them (typed/slash.py): create posts in the channel (or the thread) it's run in, list a
channel's, get one post, and delete is a person's own post. Each answers its response's JSON."""

import json

from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_typed_conversations import new_channel

BASE = "/v1/workspaces/ws_1"


def channel(c, who) -> str:
    return new_channel(c, who, "Types", "Step 1")["id"]


def run(c, who, text, ch=None, in_thread=None):
    """RunCommand: /posts and the rest of the line, in channel `ch` (and the thread of post `in_thread`) if given."""
    name, _, args = text.removeprefix("/").partition(" ")
    r = c.post(f"{BASE}/commands/{name}:run", headers=who,
               json={"args": args, **({"channel": {"id": ch}} if ch else {}),
                     **({"in_thread": {"id": in_thread}} if in_thread else {})})
    return r.status_code, r.json()


def answer(out) -> dict:
    return json.loads(out["reply"].removeprefix("```json\n").removesuffix("\n```"))


def test_posts_create_list_get_delete(env):  # noqa: F811
    c, james = env["client"], env["james"]
    ch = channel(c, james)
    code, out = run(c, james, '/posts create "Release 50 is live."', ch)
    assert code == 200, out
    post = answer(out)["post"]
    assert post["channel"]["id"] == ch and post["blocks"][0]["text"]["markdown"] == "Release 50 is live."
    assert "inThread" not in post
    pid = post["id"]
    # run in a post's thread, it posts there
    code, out = run(c, james, '/posts create "In its thread."', ch, in_thread=pid)
    assert code == 200, out
    reply = answer(out)["post"]
    assert reply["channel"]["id"] == ch and reply["inThread"]["id"] == pid
    code, out = run(c, james, "/posts list", ch)
    listed = [q["id"] for q in answer(out)["posts"]]
    assert code == 200 and pid in listed and reply["id"] not in listed
    code, out = run(c, james, f"/posts list --channel {ch}")
    assert code == 200 and pid in out["reply"]
    code, out = run(c, james, f"/posts get {pid}")
    assert code == 200 and answer(out)["post"]["blocks"][0]["text"]["markdown"] == "Release 50 is live."
    code, out = run(c, env["scene"], f"/posts delete {pid}")
    assert code == 403 and out["error"]["message"] == "/posts delete is for people"
    code, out = run(c, james, f"/posts delete {pid}")
    assert code == 200, out
    assert pid not in run(c, james, "/posts list", ch)[1]["reply"]


def test_posts_refuses_what_it_cant_do(env):  # noqa: F811
    c, james = env["client"], env["james"]
    code, out = run(c, james, "/posts create hello")       # run nowhere: a channel or a thread, one of them
    assert code == 422 and out["error"]["violations"], out
    ch = channel(c, james)
    code, out = run(c, james, "/posts create", ch)
    assert code == 400 and out["error"]["message"].startswith("<blocks> is missing: usage: /posts create")
    code, out = run(c, james, "/posts frob", ch)
    assert code == 400 and out["error"]["message"].startswith("usage: /posts create")
