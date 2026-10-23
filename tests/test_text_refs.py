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
    post_at = f"pointman://thread/{t['id'][4:]}?post={n}"
    text = (f"🎙 @scene {task['ref']} needs {post_at}, see [the plan](pointman://item/{task['ref']}) and "
            f"https://github.com/pointman-ai/pointman/pull/42. Not `MB-99` or {task['ref'][:-1]}999 or @nobody, "
            f"and [{n}] is a list's citation: three digits at least make a post number.")
    p = c.post(f"/v1/workspaces/ws_1/threads/{t['id']}/posts", json={"text": text}, headers=james).json()
    got = next(x for x in c.get(f"/v1/workspaces/ws_1/threads/{t['id']}/posts", headers=james).json()["items"]
               if x["id"] == p["id"])
    said = [(r["written"], r["ref"]["kind"]) for r in got["refs"]]
    assert said == [("@scene", "agent"), (task["ref"], "item"), (post_at, "post"),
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


def test_a_tasks_body_and_older_posts_get_their_references(env):  # noqa: F811
    from messageboard.server import db, text_refs

    c, james, scene = env["client"], env["james"], env["scene"]
    c.post("/v1/workspaces/ws_1/items", json={"level": "project", "title": "Message Board", "key": "MB"}, headers=james)
    a = c.post("/v1/workspaces/ws_1/items", json={"level": "task", "title": "First", "parent": "MB"}, headers=james).json()
    b = c.post("/v1/workspaces/ws_1/items", json={"level": "task", "title": "Second", "parent": "MB",
                                                   "body": f"after {a['ref']}, ask @scene"}, headers=james).json()
    got = c.get(f"/v1/workspaces/ws_1/items/{b['ref']}", headers=james).json()
    assert [(r["written"], r["ref"]["kind"]) for r in got["body_refs"]] == [(a["ref"], "item"), ("@scene", "agent")]
    c.patch(f"/v1/workspaces/ws_1/items/{b['ref']}", json={"body": "nothing now"}, headers=james)
    assert c.get(f"/v1/workspaces/ws_1/items/{b['ref']}", headers=james).json()["body_refs"] == []
    # a post from before references were found: none until the backfill reaches it, then its own
    general = next(ch["id"] for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json()
                   if ch["name"] == "general")
    t = c.post(f"/v1/workspaces/ws_1/channels/{general}/threads", json={"title": "Old", "text": f"see {a['ref']}"},
               headers=scene).json()
    conn = db.connect(env["data"] / "board.db")
    try:
        pid = int(t["id"][4:])
        conn.execute("DELETE FROM text_refs WHERE owner = 'post' AND owner_id = ?", (pid,))
        conn.execute("DELETE FROM text_refs_done WHERE owner = 'post' AND owner_id = ?", (pid,))
        assert text_refs.backfill(conn) >= 1
        assert [r["written"] for r in text_refs.load(conn, "post", [pid])[pid]] == [a["ref"]]
        while text_refs.backfill(conn):
            pass
        assert text_refs.backfill(conn) == 0
    finally:
        conn.close()


def test_a_reference_into_a_dm_shows_nothing_of_it_to_someone_not_in_it(env):  # noqa: F811
    """patchbay, thread 2141 [18970]: a ref is resolved for its reader. One to a DM's post, thread or a deleted channel
    gives someone outside it only what was written: no title, no address."""
    c, james, editor = env["client"], env["james"], env["editor"]
    dm = c.post("/v1/workspaces/ws_1/dms", json={"with": ["scene"]}, headers=james).json()
    secret = c.post(f"/v1/workspaces/ws_1/channels/{dm['id']}/threads", json={"title": "Salary talk",
                                                                               "text": "between us"},
                    headers=james).json()
    gone = c.post("/v1/workspaces/ws_1/channels", json={"name": "old-room"}, headers=james).json()
    assert c.delete(f"/v1/workspaces/ws_1/channels/{gone['id']}", headers=james).status_code == 204
    general = next(ch["id"] for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json()
                   if ch["name"] == "general")
    tid = secret["id"][4:]
    text = f"as I said in pointman://thread/{tid}?post={tid} and pointman://thread/{tid}, ask in #old-room"
    t = c.post(f"/v1/workspaces/ws_1/channels/{general}/threads", json={"title": "Pay", "text": text},
               headers=james).json()
    read = lambda who: c.get(f"/v1/workspaces/ws_1/threads/{t['id']}/posts", headers=who).json()["items"][0]["refs"]  # noqa: E731
    outside = read(editor)
    assert [(r["ref"]["kind"], r["ref"]["state"]) for r in outside][:2] == [("post", "no_access"), ("thread", "no_access")]
    assert all(r["ref"]["url"] == "" and "Salary" not in r["ref"]["label"] for r in outside[:2]), outside
    assert outside[0]["ref"]["label"] == f"pointman://thread/{tid}?post={tid}"
    inside = read(james)
    assert [(r["ref"]["state"], "Salary" in r["ref"]["label"]) for r in inside[:2]] == [("open", True), ("open", True)]
    # a deleted channel's name still matches its old name only while it's there: a ref to it isn't open
    assert all(r["ref"]["state"] != "open" for r in inside if r["ref"]["kind"] == "channel")


def test_a_post_that_names_tasks_is_about_each_of_them(env):  # noqa: F811
    """MB-618 (James, thread 1018 [19146]): agents name tasks in their words more often than they pass task_id. A
    post is about its task_id's task and every task its text names, once each: each lists and counts it, and the
    post carries them all. An edit moves them; a DM's post names a task without being listed on it."""
    c, james, scene = env["client"], env["james"], env["scene"]
    c.post("/v1/workspaces/ws_1/items", json={"level": "project", "title": "Message Board", "key": "MB"}, headers=james)
    a, b, d = (c.post("/v1/workspaces/ws_1/items", json={"level": "task", "title": t, "parent": "MB"},
                      headers=james).json() for t in ("Voice picker", "Sign-in", "Docs"))
    general = next(ch["id"] for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json()
                   if ch["name"] == "general")
    t = c.post(f"/v1/workspaces/ws_1/channels/{general}/threads", json={"title": "Work", "text": "start"},
               headers=scene).json()
    p = c.post(f"/v1/workspaces/ws_1/threads/{t['id']}/posts", headers=scene,
               json={"text": f"{b['ref']} needs {a['ref']} first, then {b['ref']} again", "item": d["ref"]}).json()

    def post() -> dict:
        return next(x for x in c.get(f"/v1/workspaces/ws_1/threads/{t['id']}/posts", headers=james).json()["items"]
                    if x["id"] == p["id"])

    def listed(task) -> list[str]:
        return [x["post"]["id"] for x in c.get(f"/v1/workspaces/ws_1/items/{task['ref']}/posts?elsewhere=true",
                                               headers=james).json()["items"]]

    def count(task) -> int:
        return c.get(f"/v1/workspaces/ws_1/items/{task['ref']}", headers=james).json()["post_count"]

    got = post()
    assert [i["ref"] for i in got["items"]] == [d["ref"], b["ref"], a["ref"]], got["items"]
    assert got["item"]["ref"] == d["ref"]                     # older apps' one, as before
    assert all(listed(x) == [p["id"]] and count(x) == 1 for x in (a, b, d))
    # an edit: what it names now, and only that
    c.patch(f"/v1/workspaces/ws_1/posts/{p['id']}", json={"text": f"only {a['ref']} and {d['ref']} now"},
            headers=scene)
    assert [i["ref"] for i in post()["items"]] == [d["ref"], a["ref"]]
    assert (listed(b), count(b), count(a), count(d)) == ([], 0, 1, 1)
    # a DM's post names it, but the task's card is the workspace's: not listed, not counted
    dm = c.post("/v1/workspaces/ws_1/dms", json={"with": ["scene"]}, headers=james).json()
    c.post(f"/v1/workspaces/ws_1/channels/{dm['id']}/threads", json={"title": "Aside", "text": f"about {b['ref']}"},
           headers=james)
    assert (listed(b), count(b)) == ([], 0)
