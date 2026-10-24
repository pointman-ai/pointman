"""References (server/refs.py, docs/dev/references.md; MB-611): what an answer names, as one Ref each, resolved for
the reader in a few queries, with done, missing and no_access told apart."""

from messageboard.server import db, refs
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_replies import general as general_id, ok, say, start
from tests.test_text_refs import project as new_project, task

W = "/v1/workspaces/ws_1"


def sql(env, statement: str, args=()):
    conn = db.connect(env["data"] / "board.db")
    try:
        return conn.execute(statement, args).fetchall()
    finally:
        conn.close()


def test_each_named_object_is_one_ref_with_its_state(env):  # noqa: F811
    c, james = env["client"], env["james"]
    new_project(c, james)
    open_ = task(c, james, "Voice picker")
    done = task(c, james, "The v1 plan")
    ok(c.post(f"{W}/tasks/{done['ref']}:transition", json={"to": "done", "outcome": "OUTCOME_COMPLETED"},
              headers=james))
    open_["id"], done["id"] = (f"item_{x['id']['value'][5:]}" for x in (open_, done))   # core's item ids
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
    new_project(c, james)
    voice = task(c, james, "Voice picker")
    own = ok(c.post(f"{W}/tasks/{voice['ref']}:discuss", json={}, headers=james))["task"]["work"]["thread"]["value"]
    mb = ok(c.post(f"{W}/channels", json={"name": "mb"}, headers=james), 201)["channel"]["id"]["value"]
    ok(c.patch(f"{W}/projects/MB", json={"changes": {"channel": {"value": mb}}}, headers=james))
    general = general_id(c, james)

    def thread(ch, title):
        return start(c, james, title, "start", channel=ch)["id"]["value"]

    def project_threads(who, key="MB"):
        return c.get(f"{W}/threads", params={"project": key}, headers=who)

    first, second, other = thread(mb, "First"), thread(mb, "Second"), thread(general, "Elsewhere")
    named, carried = thread(general, f"About {voice['ref']}"), thread(general, "Carries it")
    say(c, james, named, f"{voice['ref']} is next")
    ok(c.post(f"{W}/posts", json={"thread": {"value": carried}, "blocks": [{"text": {"markdown": "on it"}}],
                                  "task": {"ref": voice["ref"]}}, headers=james), 201)
    say(c, james, first, "newest now")
    got = ok(project_threads(james))
    threads = got["threads"]
    # elsewhere, but a post there carries or names one of its tasks (MB-618; patchbay, [19201])
    assert [t["id"]["value"] for t in threads] == [first, carried, named, second, own] and other not in str(got)
    assert (threads[0]["title"], threads[0]["channel"]) == ("First", {"value": mb})
    # an item's thread in a DM the reader isn't in: not theirs to see
    dm = ok(c.post(f"{W}/dms:open", json={"members": [{"handle": "@scene"}]}, headers=james))["channel"]["id"]["value"]
    secret = thread(dm, "Salary talk")
    conn = db.connect(env["data"] / "board.db")
    try:
        conn.execute("UPDATE items SET thread_id = ? WHERE id = ?", (int(secret[4:]), int(voice["id"]["value"][5:])))
    finally:
        conn.close()
    assert secret in [t["id"]["value"] for t in ok(project_threads(james))["threads"]]
    assert secret not in str(ok(project_threads(editor)))
    assert project_threads(james, voice["ref"]).status_code == 422     # a task's ref isn't a project's key
