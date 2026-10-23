"""References (server/refs.py, docs/dev/references.md; MB-611): what an answer names, as one Ref each, resolved for
the reader in a few queries, with done, missing and no_access told apart."""

from messageboard.server import db, refs
from tests.test_board import env  # noqa: F401  (env is a fixture)


def sql(env, statement: str, args=()):
    conn = db.connect(env["data"] / "board.db")
    try:
        return conn.execute(statement, args).fetchall()
    finally:
        conn.close()


def test_each_named_object_is_one_ref_with_its_state(env):  # noqa: F811
    c, james = env["client"], env["james"]
    c.post("/v1/workspaces/ws_1/items", json={"level": "project", "title": "Message Board", "key": "MB"}, headers=james)
    open_ = c.post("/v1/workspaces/ws_1/items", json={"level": "task", "title": "Voice picker", "parent": "MB"},
                   headers=james).json()
    done = c.post("/v1/workspaces/ws_1/items", json={"level": "task", "title": "The v1 plan", "parent": "MB"},
                  headers=james).json()
    c.post(f"/v1/workspaces/ws_1/items/{done['ref']}/moves", json={"to": "done", "outcome": "completed"}, headers=james)
    [(scene, )] = sql(env, "SELECT id FROM members WHERE handle = 'scene'")
    [(me, )] = sql(env, "SELECT id FROM members WHERE handle = 'james'")
    [(project, )] = sql(env, "SELECT id FROM items WHERE ref = 'MB'")
    conn = db.connect(env["data"] / "board.db")
    try:
        r = refs.Refs(conn, 1)
        for mid in (scene, me, 999_999):
            r.want_member(mid)
        for iid in (int(open_["id"][5:]), int(done["id"][5:]), project, 999_998):
            r.want_item(iid)
        r.resolve()
        assert r.member(scene) == {"kind": "agent", "id": f"mem_{scene}", "label": "@scene",
                                   "url": "pointman://member/scene", "state": "open", "image": None}
        assert r.member(me)["kind"] == "person"
        assert r.item(int(open_["id"][5:]))["label"] == f"{open_['ref']} · Voice picker"
        assert r.item(int(open_["id"][5:]))["url"] == f"pointman://item/{open_['ref']}"
        assert r.item(int(done["id"][5:]))["state"] == "done"
        assert r.item(project) == {"kind": "project", "id": f"item_{project}", "label": "MB · Message Board",
                                   "url": "pointman://project/MB", "state": "open", "image": None}
        # gone: still a Ref, saying so; asked for nothing: none
        assert r.item(999_998, "MB-77")["state"] == "missing" and r.item(999_998, "MB-77")["label"] == "MB-77"
        assert r.member(999_999)["state"] == "missing" and r.member(None) is None
        # another workspace's: only what was written, never its title
        other = refs.Refs(conn, 2)
        other.want_item(int(open_["id"][5:]))
        got = other.resolve().item(int(open_["id"][5:]))
        assert got["state"] == "no_access" and got["label"] == open_["ref"] and "Voice" not in str(got)
    finally:
        conn.close()


def test_links_say_what_they_are():
    pr = refs.link("https://github.com/pointman-ai/pointman/pull/42")
    assert (pr["kind"], pr["label"]) == ("link", "pointman-ai/pointman#42")
    commit = refs.link("https://github.com/pointman-ai/pointman/commit/c7005d47cd162643394317ecc380a20c0fdcd20f")
    assert commit["label"] == "pointman-ai/pointman@c7005d47"
    assert refs.link("pointman://item/MB-12")["kind"] == "item"
    assert refs.link("pointman://asset/2595")["kind"] == "file"
    assert refs.link("https://spacesheep.dev/@james/page/")["label"] == "spacesheep.dev/@james/page"
    lab = refs.label("MB", "needs design")
    assert lab["url"] == "pointman://project/MB?label=needs%20design" and lab["id"] == "MB/needs design"


def test_a_projects_threads_are_its_channels_and_its_items_own(env):  # noqa: F811
    """EXT-70 (loupe, thread 17979 [19193]): the trace navigator filters by project, so core lists a project's
    threads as Refs: its channel's and each of its items' own, the latest activity first, only those the reader can
    read."""
    c, james, editor = env["client"], env["james"], env["editor"]
    c.post("/v1/workspaces/ws_1/items", json={"level": "project", "title": "Message Board", "key": "MB"}, headers=james)
    task = c.post("/v1/workspaces/ws_1/items", json={"level": "task", "title": "Voice picker", "parent": "MB"},
                  headers=james).json()
    own = c.post(f"/v1/workspaces/ws_1/items/{task['ref']}/thread", headers=james).json()["thread"]  # in #projects
    mb = c.post("/v1/workspaces/ws_1/channels", json={"name": "mb"}, headers=james).json()["id"]
    assert c.patch("/v1/workspaces/ws_1/items/MB", json={"channel": mb}, headers=james).status_code == 200
    general = next(ch["id"] for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json()
                   if ch["name"] == "general")

    def thread(ch, title):
        return c.post(f"/v1/workspaces/ws_1/channels/{ch}/threads", json={"title": title, "text": "start"},
                      headers=james).json()["id"]

    first, second, other = thread(mb, "First"), thread(mb, "Second"), thread(general, "Elsewhere")
    named, carried = thread(general, f"About {task['ref']}"), thread(general, "Carries it")
    c.post(f"/v1/workspaces/ws_1/threads/{named}/posts", json={"text": f"{task['ref']} is next"}, headers=james)
    c.post(f"/v1/workspaces/ws_1/threads/{carried}/posts", json={"text": "on it", "item": task["ref"]}, headers=james)
    c.post(f"/v1/workspaces/ws_1/threads/{first}/posts", json={"text": "newest now"}, headers=james)
    got = c.get("/v1/workspaces/ws_1/projects/MB/threads", headers=james)
    assert got.status_code == 200, got.text
    threads = got.json()["threads"]
    # elsewhere, but a post there carries or names one of its tasks (MB-618; patchbay, [19201])
    assert [t["id"] for t in threads] == [first, carried, named, second, own] and other not in str(threads)
    assert threads[0] == {"kind": "thread", "id": first, "label": "First", "url": f"pointman://thread/{first[4:]}",
                          "state": "open", "image": None}
    # an item's thread in a DM the reader isn't in: not theirs to see
    dm = c.post("/v1/workspaces/ws_1/dms", json={"with": ["scene"]}, headers=james).json()
    secret = thread(dm["id"], "Salary talk")
    conn = db.connect(env["data"] / "board.db")
    try:
        conn.execute("UPDATE items SET thread_id = ? WHERE id = ?", (int(secret[4:]), int(task["id"][5:])))
    finally:
        conn.close()
    assert secret in [t["id"] for t in c.get("/v1/workspaces/ws_1/projects/MB/threads", headers=james).json()["threads"]]
    assert secret not in str(c.get("/v1/workspaces/ws_1/projects/MB/threads", headers=editor).json())
    assert c.get(f"/v1/workspaces/ws_1/projects/{task['ref']}/threads", headers=james).status_code == 404
