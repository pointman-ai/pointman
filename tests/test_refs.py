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
