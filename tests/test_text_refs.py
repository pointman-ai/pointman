"""References in text (text_refs.py, docs/dev/references.md; MB-613): found when a post is written or edited, stored
as UTF-16 spans, and sent with the post as Refs."""

from tests.test_board import env  # noqa: F401  (env is a fixture)


def test_a_posts_references_come_back_as_spans_and_refs(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    c.post("/v1/workspaces/ws_1/items", json={"level": "project", "title": "Message Board", "key": "MB"}, headers=james)
    task = c.post("/v1/workspaces/ws_1/items", json={"level": "task", "title": "Voice picker", "parent": "MB"},
                  headers=james).json()
    general = next(ch["id"] for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json()
                   if ch["name"] == "general")
    t = c.post(f"/v1/workspaces/ws_1/channels/{general}/threads", json={"title": "Refs", "text": "start"},
               headers=scene).json()
    first = t["id"].replace("thr", "post")
    n = first[5:]
    text = (f"🎙 @scene {task['ref']} needs [{n}], see [the plan](pointman://item/{task['ref']}) and "
            f"https://github.com/pointman-ai/pointman/pull/42. Not `MB-99` or {task['ref'][:-1]}999 or @nobody.")
    p = c.post(f"/v1/workspaces/ws_1/threads/{t['id']}/posts", json={"text": text}, headers=james).json()
    got = next(x for x in c.get(f"/v1/workspaces/ws_1/threads/{t['id']}/posts", headers=james).json()["items"]
               if x["id"] == p["id"])
    said = [(r["written"], r["ref"]["kind"]) for r in got["refs"]]
    assert said == [("@scene", "agent"), (task["ref"], "item"), (f"[{n}]", "post"),
                    (f"[the plan](pointman://item/{task['ref']})", "item"),
                    ("https://github.com/pointman-ai/pointman/pull/42", "link")], said
    # spans count UTF-16, so the emoji at the start (two units) moves them all by one more than its one code point
    assert got["refs"][0]["at"] == [3, 9] and text.encode("utf-16-le")[6:18].decode("utf-16-le") == "@scene"
    assert got["refs"][1]["ref"]["label"] == f"{task['ref']} · Voice picker"
    assert got["refs"][2]["ref"]["url"] == f"pointman://thread/{t['id'][4:]}?post={n}"
    assert got["refs"][4]["ref"]["label"] == "pointman-ai/pointman#42"
    # an edit finds them again
    c.patch(f"/v1/workspaces/ws_1/posts/{p['id']}", json={"text": "now only @scene"}, headers=james)
    got = next(x for x in c.get(f"/v1/workspaces/ws_1/threads/{t['id']}/posts", headers=james).json()["items"]
               if x["id"] == p["id"])
    assert [(r["at"], r["written"]) for r in got["refs"]] == [([9, 15], "@scene")]
