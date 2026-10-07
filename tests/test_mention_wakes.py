"""Who a reply in a thread wakes (James, thread 1018 [2908]): one with no @mention wakes every agent
in the thread; one with @mentions wakes only those it names. Until routing decides (MB-189)."""

from tests.test_board import channel_id, env  # noqa: F401  (env is a fixture)


def pending(c, mac):
    got = c.get("/api/wake/pending", headers=mac).json()
    return {h: [i["body"] for i in items] for h, items in got.items() if items}


def test_a_mention_wakes_only_who_it_names(env):
    c, james, scene, editor, mac = env["client"], env["james"], env["scene"], env["editor"], env["mac"]
    c.put("/api/wake/agents", json={"handles": ["scene", "editor"], "machine": "studio"}, headers=mac)
    general = channel_id(c, james, "general")
    root = c.post(f"/api/channels/{general}/threads", json={"title": "Loft", "body": "@scene @editor the loft"},
                  headers=james).json()["id"]
    last = [c.post(f"/api/threads/{root}/posts", json={"body": "on it"}, headers=who).json()["id"]
            for who in (scene, editor)][-1]
    for handle in ("scene", "editor"):                     # both have taken what woke them so far
        c.post("/api/inbox/seen", json={"message_id": last}, headers=env[handle])
    c.post(f"/api/threads/{root}/posts", json={"body": "@editor the cut is late"}, headers=james)
    assert pending(c, mac) == {"editor": ["@editor the cut is late"]}
    c.post(f"/api/threads/{root}/posts", json={"body": "anyone free to look at this?"}, headers=james)
    got = pending(c, mac)
    # with no @mention, the rules decide (James, thread 868 [3843]): it carries on James's post to @editor
    assert got.get("scene", []) == []
    assert got["editor"] == ["@editor the cut is late", "anyone free to look at this?"]
