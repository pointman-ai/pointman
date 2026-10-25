"""/posts (TYPES-4, typed since TYPES-8): posts_service.proto's PostService as slash commands, the twins of `pointman
posts`, run as their /next routes run them (typed/slash.py): create posts in the thread it's run in, list a thread's,
get one post, and delete is a person's own post. Each answers its response's JSON."""

import json

from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_typed_conversations import new_thread

BASE = "/v1/workspaces/ws_1"


def thread(c, who) -> str:
    return new_thread(c, who, "Types", "Step 1")["id"]["value"]


def run(c, who, text, thr=None):
    """RunCommand: /posts and the rest of the line, in thread `thr` if given."""
    name, _, args = text.removeprefix("/").partition(" ")
    r = c.post(f"{BASE}/commands/{name}:run", headers=who,
               json={"args": args, **({"thread": {"value": thr}} if thr else {})})
    return r.status_code, r.json()


def answer(out) -> dict:
    return json.loads(out["reply"].removeprefix("```json\n").removesuffix("\n```"))


def test_posts_create_list_get_delete(env):  # noqa: F811
    c, james = env["client"], env["james"]
    thr = thread(c, james)
    code, out = run(c, james, '/posts create "Release 50 is live."', thr)
    assert code == 200, out
    post = answer(out)["post"]
    assert post["thread"]["value"] == thr and post["blocks"][0]["text"]["markdown"] == "Release 50 is live."
    pid = post["id"]["value"]
    code, out = run(c, james, "/posts list", thr)
    assert code == 200 and pid in [q["id"]["value"] for q in answer(out)["posts"]]
    code, out = run(c, james, f"/posts list --thread {thr}")
    assert code == 200 and pid in out["reply"]
    code, out = run(c, james, f"/posts get {pid}")
    assert code == 200 and answer(out)["post"]["blocks"][0]["text"]["markdown"] == "Release 50 is live."
    code, out = run(c, env["scene"], f"/posts delete {pid}")
    assert code == 403 and out["error"]["message"] == "/posts delete is for people"
    code, out = run(c, james, f"/posts delete {pid}")
    assert code == 200, out
    assert pid not in run(c, james, "/posts list", thr)[1]["reply"]


def test_posts_refuses_what_it_cant_do(env):  # noqa: F811
    c, james = env["client"], env["james"]
    code, out = run(c, james, "/posts create hello")
    assert code == 400 and out["error"]["message"].startswith("--thread is missing: usage: /posts create")
    thr = thread(c, james)
    code, out = run(c, james, "/posts create", thr)
    assert code == 400 and out["error"]["message"].startswith("<blocks> is missing: usage: /posts create")
    code, out = run(c, james, "/posts frob", thr)
    assert code == 400 and out["error"]["message"].startswith("usage: /posts create")
