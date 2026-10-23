"""/posts (TYPES-4): posts_service.proto's PostService as slash commands, the twins of `pointman posts`. Each answers as
its route gives it to the caller: create posts in the thread it's run in, list shows the newest first, get one post,
and delete is a person's own post."""

from tests.test_board import env  # noqa: F401  (a fixture)

BASE = "/v1/workspaces/ws_1"


def thread(c, who) -> str:
    chans = {ch["name"]: ch for ch in c.get(f"{BASE}/channels", headers=who).json()}
    r = c.post(f"{BASE}/channels/{chans['general']['id']}/threads", json={"title": "Types", "text": "Step 1"},
               headers=who)
    assert r.status_code == 201, r.text
    return r.json()["id"]


def run(c, who, text, thr=None):
    r = c.post(f"{BASE}/commands/run", headers=who, json={"text": text, **({"thread": thr} if thr else {})})
    return r.status_code, r.json()


def test_posts_create_list_get_delete(env):  # noqa: F811
    c, james = env["client"], env["james"]
    thr = thread(c, james)
    code, out = run(c, james, '/posts create "Release 50 is live."', thr)
    assert code == 200 and out["reply"].startswith("Posted post_") and thr in out["reply"], out
    post = out["reply"].split()[1]
    code, out = run(c, james, "/posts list", thr)
    assert code == 200 and out["reply"].splitlines()[0].startswith(f"- {post} · @james") and "Release 50" in out["reply"]
    code, out = run(c, james, f"/posts list --thread {thr}")
    assert code == 200 and post in out["reply"]
    code, out = run(c, james, f"/posts get {post}")
    assert code == 200 and out["reply"].endswith("Release 50 is live.")
    code, out = run(c, james, f"/posts delete {post}")
    assert code == 200 and out["reply"] == f"Deleted {post}."
    assert post not in run(c, james, "/posts list", thr)[1]["reply"]


def test_posts_refuses_what_it_cant_do(env):  # noqa: F811
    c, james = env["client"], env["james"]
    code, out = run(c, james, "/posts create hello")
    assert code != 200 and "needs a thread" in str(out)
    thr = thread(c, james)
    code, out = run(c, james, "/posts create", thr)
    assert code != 200 and "needs its blocks" in str(out)
    code, out = run(c, james, "/posts frob", thr)
    assert code != 200 and "usage: /posts create" in str(out)
