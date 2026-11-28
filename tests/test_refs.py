"""References (server/refs.py, docs/dev/references.md; MB-611): what an answer names, as one Ref each, resolved for
the reader in a few queries, with done, missing and no_access told apart."""

from messageboard.server import db, refs
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_text_refs import first, ok, project as new_project, say, start, task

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
    open_["id"], done["id"] = (f"item_{x['id'][5:]}" for x in (open_, done))   # core's item ids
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


def test_channels_posts_and_replies_are_refs_with_the_new_links(env):  # noqa: F811
    """docs/dev/flatter-board.md, "Links and refs": a channel's Ref is its bare name as stored (no `#`) and channel/N,
    a DM's the names of who it's with, as the sidebar has them; a post's opens it in its channel, and a reply's in its
    thread (board_links.py)."""
    c, james = env["client"], env["james"]
    ch = ok(c.post(f"{W}/channels", json={"name": "Planning · board-eng"}, headers=james), 201)["channel"]["id"]
    top = ok(c.post(f"{W}/posts", json={"channel": {"id": ch}, "blocks": [{"text": {"markdown": "the plan"}}]},
                    headers=james), 201)["post"]["id"]
    reply = ok(c.post(f"{W}/posts", json={"inThread": {"id": top}, "blocks": [{"text": {"markdown": "ok"}}]},
                      headers=james), 201)["post"]["id"]
    dm = ok(c.post(f"{W}/dms:open", json={"members": [{"name": "scene"}]}, headers=james))["channel"]["id"]
    said = ok(c.post(f"{W}/posts", json={"channel": {"id": dm}, "blocks": [{"text": {"markdown": "hi"}}]},
                     headers=james), 201)["post"]["id"]
    cid, tid, rid, did, sid = (int(x.split("_")[1]) for x in (ch, top, reply, dm, said))
    [(me, )] = sql(env, "SELECT id FROM members WHERE handle = 'james'")
    conn = db.connect(env["data"] / "board.db")
    try:
        r = refs.Refs(conn, 1, me)
        for x in (cid, did):
            r.want_channel(x)
        for x in (tid, rid, sid):
            r.want_post(x)
        r.resolve()
        assert r.channel(cid) == {"kind": "channel", "id": ch, "label": "Planning · board-eng",
                                  "url": f"pointman://channel/{cid}", "state": "open", "image": None}
        # james reads it: the DM is named by who else is in it
        assert (r.channel(did)["label"], r.channel(did)["url"]) == ("Scene", f"pointman://channel/{did}")
        assert r.post(sid)["label"] == f"[{sid}] in Scene"
        assert (r.post(tid)["label"], r.post(tid)["url"]) == \
            (f"[{tid}] in Planning · board-eng", f"pointman://channel/{cid}?post={tid}")
        assert r.post(rid)["url"] == f"pointman://channel/{cid}?thread={tid}&post={rid}"
        assert r.named("channel", str(cid), "x")["url"] == f"pointman://channel/{cid}"
    finally:
        conn.close()
    assert refs.link(f"pointman://channel/{cid}?post={tid}")["kind"] == "channel"
    assert refs.link("pointman://thread/5")["kind"] == "link"           # no thread/ address: an outside link


def test_an_items_channels_are_its_own_its_childrens_and_where_its_work_is(env):  # noqa: F811
    """EXT-70 (loupe, thread 17979 [19193]): the trace navigator filters by project. ListChannels(item) gives an item's
    whole set: the channels linked to it or to any item under it, and those with a post that carries or names one of
    them, the newest post first, only those the reader can read (shipwright, 2800 [33594])."""
    c, james, editor = env["client"], env["james"], env["editor"]
    new_project(c, james)
    voice = task(c, james, "Voice picker")
    own = ok(c.post(f"{W}/tasks/{voice['ref']}:discuss", json={}, headers=james))["task"]["work"]["channel"]["id"]

    def channel(name, item=None):
        made = {"name": name, "blocks": [{"text": {"markdown": "start"}}], **({"item": {"name": item}} if item else {})}
        return ok(c.post(f"{W}/channels", json=made, headers=james), 201)["channel"]["id"]

    def item_channels(who, item="MB") -> list[str]:
        return [x["id"] for x in ok(c.get(f"{W}/channels", params={"item": item}, headers=who)).get("channels", [])]

    first_, second, other = channel("First", "MB"), channel("Second", "MB"), channel("Elsewhere")
    named, carried = channel(f"About {voice['ref']}"), channel("Carries it")
    say(c, james, named, f"{voice['ref']} is next")
    say(c, james, carried, "on it", task={"name": voice["ref"]})
    say(c, james, first_, "newest now")
    # elsewhere, but a post there carries or names one of its tasks (MB-618; patchbay, [19201])
    assert item_channels(james) == [first_, carried, named, second, own] and other not in item_channels(james)
    # a DM that carries one of its tasks: only its people see it there
    dm = ok(c.post(f"{W}/dms:open", json={"members": [{"name": "scene"}]}, headers=james))["channel"]["id"]
    say(c, james, dm, "salary talk", task={"name": voice["ref"]})
    assert dm in item_channels(james) and dm not in item_channels(editor)
    # a task's set: its own channel and those with a post about it, not its project's
    assert item_channels(james, voice["ref"]) == [dm, carried, named, own]
    # an epic's set: the channels of the tasks under it too
    epic = ok(c.post(f"{W}/epics", headers=james, json={"project": {"name": "MB"}, "epic": {"work": {"title": "Voices"}}}),
              201)["epic"]
    under = ok(c.post(f"{W}/tasks", headers=james, json={"project": {"name": "MB"}, "task": {
        "epic": {"id": epic["id"]}, "work": {"title": "Voice list"}}}), 201)["task"]
    its = ok(c.post(f"{W}/tasks/{under['ref']}:discuss", json={}, headers=james))["task"]["work"]["channel"]["id"]
    assert item_channels(james, epic["ref"]) == [its] and its in item_channels(james)


def test_workflows_and_runs_resolve_for_the_reader(env):  # noqa: F811
    """MB-657: a workflow is its title at pointman://workflow/flow_N, a run its workflow's title at its log's address,
    done once it's over; another workspace's are only what was written, and gone ones missing."""
    from messageboard.server import workflow_runs
    from messageboard.server import workflows as wf
    from tests.test_text_refs import SAY
    from tests.test_typed_workflows import save
    from tests.test_workflows import made_channels

    c, james = env["client"], env["james"]
    flow = int(ok(save(c, james, "say", SAY))["workflow"]["id"][5:])
    conn = db.connect(env["data"] / "board.db")
    try:
        with db.transaction(conn):
            made_channels(conn, conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0])
            run = wf.saw(conn, wf.get(conn, 1, "say"), {})
        r = refs.Refs(conn, 1)
        r.want("workflow", str(flow))
        r.want("workflow", "nothing")                   # a name no workflow had when they were converted
        r.want("workflow_run", str(run))
        r.want("workflow_run", "999999")
        r.resolve()
        assert r.named("workflow", str(flow), f"flow_{flow}") == {
            "kind": "workflow", "id": f"flow_{flow}", "label": "Say hello", "url": f"pointman://workflow/flow_{flow}",
            "state": "open", "image": None}
        nothing = r.named("workflow", "nothing", "pointman://workflow/nothing")    # no id to give it
        assert (nothing["id"], nothing["state"], nothing["label"]) == ("", "missing", "pointman://workflow/nothing")
        queued = r.named("workflow_run", str(run), f"flowrun_{run}")
        assert queued == {"kind": "workflow_run", "id": f"flowrun_{run}", "label": f"Say hello · run {run}",
                          "url": f"pointman://workflow/flow_{flow}?run=flowrun_{run}", "state": "open", "image": None}
        assert r.named("workflow_run", "999999", "flowrun_999999") == {
            "kind": "workflow_run", "id": "flowrun_999999", "label": "flowrun_999999", "url": "", "state": "missing",
            "image": None}
        workflow_runs.run_ready(conn)
        done = refs.Refs(conn, 1)
        done.want_workflow_run(run)
        assert done.resolve().workflow_run(run)["state"] == "done"
        # another workspace's: only what was written, no title, no address
        other = refs.Refs(conn, 2)
        other.want("workflow", str(flow))
        other.want("workflow_run", str(run))
        other.resolve()
        assert other.named("workflow", str(flow), f"flow_{flow}") == {
            "kind": "workflow", "id": f"flow_{flow}", "label": f"flow_{flow}", "url": "", "state": "no_access",
            "image": None}
        assert other.named("workflow_run", str(run), f"flowrun_{run}")["state"] == "no_access"
        assert "Say" not in str(other.workflows) + str(other.runs)
    finally:
        conn.close()


def test_workflow_refs_stored_by_name_become_their_ids_once(env):  # noqa: F811
    """MB-657 (shipwright, 22629 [23006]): a workflow's one address is pointman://workflow/flow_N. What text named
    before, as written (flow_12) or by an older link's name, becomes its number once, by name within the text's own
    workspace; a name no workflow has stays, and reads as missing."""
    from messageboard.server import pg
    from tests.test_text_refs import SAY
    from tests.test_typed_workflows import save

    c, james = env["client"], env["james"]
    flow = int(ok(save(c, james, "say", SAY))["workflow"]["id"][5:])
    pid = first(start(c, james, "Old links", "see the workflows"))
    c.__exit__(None, None, None)   # core stops first, as before any restart: its reads can deadlock with the script (MB-986)
    conn = db.connect(env["data"] / "board.db")
    try:
        for at, target in enumerate(("say", f"flow_{flow}", "nothing")):
            conn.execute("""INSERT INTO text_refs (owner, owner_id, field, start, stop, kind, target, written)
                            VALUES ('post', ?, 'body', ?, ?, 'workflow', ?, ?)""",
                         (pid, at * 10, at * 10 + 5, target, f"pointman://workflow/{target}"))
        pg.create_schema(conn)                          # the next start's
        stored = [r[0] for r in conn.execute("SELECT target FROM text_refs WHERE owner = 'post' AND owner_id = ? "
                                             "AND kind = 'workflow' ORDER BY start", (pid,))]
        assert stored == [str(flow), str(flow), "nothing"]
        pg.create_schema(conn)                          # once: again changes nothing
        assert [r[0] for r in conn.execute("SELECT target FROM text_refs WHERE owner = 'post' AND owner_id = ? "
                                           "AND kind = 'workflow' ORDER BY start", (pid,))] == stored
        r = refs.Refs(conn, 1)
        for target in stored:
            r.want("workflow", target)
        r.resolve()
        assert [r.named("workflow", t, "w")["state"] for t in stored] == ["open", "open", "missing"]
    finally:
        conn.close()
