"""Who a person's post in a channel wakes (James, thread 1018 [2908]): one with no @mention wakes the agent in the
channel the rules pick; one with @mentions wakes only those it names. Until routing decides (MB-189)."""

from tests.fake_waker import on_node, pending as waiting
from tests.test_board import env, num  # noqa: F401  (env is a fixture)

V1 = "/v1/workspaces/ws_1"


def pending(data):
    return {h: [i["body"] for i in items] for h, items in waiting(data).items() if items}


def test_a_mention_wakes_only_who_it_names(env):
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    on_node(env["data"], "scene")
    on_node(env["data"], "editor")
    loft = num(c.post(f"{V1}/channels", json={"name": "Loft"}, headers=james).json()["channel"]["id"])
    c.post(f"/api/channels/{loft}/messages", json={"body": "@scene @editor the loft"}, headers=james)
    last = [c.post(f"/api/channels/{loft}/messages", json={"body": "on it"}, headers=who).json()["id"]
            for who in (scene, editor)][-1]
    for handle in ("scene", "editor"):                     # both have taken what woke them so far
        r = c.patch(f"{V1}/inbox/readState", json={"through": {"id": f"post_{last}"}}, headers=env[handle])
        assert r.status_code == 200, r.text
    c.post(f"/api/channels/{loft}/messages", json={"body": "@editor the cut is late"}, headers=james)
    assert pending(env["data"]) == {"editor": ["@editor the cut is late"]}
    c.post(f"/api/channels/{loft}/messages", json={"body": "anyone free to look at this?"}, headers=james)
    got = pending(env["data"])
    # with no @mention, the rules decide (James, thread 868 [3843]): it carries on James's post to @editor
    assert got.get("scene", []) == []
    assert got["editor"] == ["@editor the cut is late", "anyone free to look at this?"]
