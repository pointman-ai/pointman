"""EXT-83: an extension posts as its own member, through the node that runs it, and a post carries what else it's
about: tasks and pages outside Pointman (James, thread 6914 [21132]; shipwright [21137], [21151])."""
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_needs import bind
from tests.fake_waker import channel
from tests.test_typed_conversations import NEXT


def running(env, ext: str = "spacesheep", machine: str = "studio") -> None:  # noqa: F811
    """The node on `machine` says `ext` is running there (its heartbeat), as create_job reads it; its token speaks
    for that machine, as its first report makes it."""
    bind(env, machine)
    hb = {"hostname": machine, "extensions": [{"id": ext, "version": "0.7.0", "state": "running"}]}
    assert env["client"].post("/api/agent/heartbeat", json={"info": hb}, headers=env["mac"]).status_code == 200


def test_only_the_node_running_an_extension_posts_for_it(env):  # noqa: F811
    c, james, scene, mac = env["client"], env["james"], env["scene"], env["mac"]
    ch = f"ch_{channel(env['data'], 'Pages', 'james', 'hi')}"

    def post(who, **more):
        return c.post(f"{NEXT}/posts", headers=who,
                      json={"channel": {"id": ch}, "blocks": [{"text": {"markdown": "A comment"}}], **more})

    r = post(mac)                                                 # a node, for no extension
    assert r.status_code == 403 and "as_extension names it" in r.text, r.text
    r = post(mac, asExtension={"id": "spacesheep"})            # a node, for one it doesn't run
    assert r.status_code == 403 and "isn't running spacesheep" in r.text, r.text
    running(env)
    r = post(mac, asExtension={"id": "obs"})                   # ... still not that one
    assert r.status_code == 403 and "isn't running obs" in r.text, r.text
    r = post(scene, asExtension={"id": "spacesheep"})          # an agent, setting the node's own field
    assert r.status_code == 403 and "only nodes set it" in r.text, r.text
    r = post(james, asExtension={"id": "spacesheep"})          # a person too
    assert r.status_code == 403 and "only nodes set it" in r.text, r.text


def test_an_extensions_post_comes_from_its_robot_with_its_tasks_and_links(env):  # noqa: F811
    from tests.test_typed_conversations import ok, project_task

    c, james, mac = env["client"], env["james"], env["mac"]
    task = project_task(c, james)
    ch = f"ch_{channel(env['data'], 'Pages', 'james', 'hi')}"
    running(env)
    page = "https://spacesheep.dev/space/971ae1ce?comment=49a23c7f"
    body = {"channel": {"id": ch}, "blocks": [{"text": {"markdown": "@scene from spacesheep.dev: a comment"}}],
            "asExtension": {"id": "spacesheep"}, "tasks": [{"name": task["ref"]}], "links": [page]}
    post = ok(c.post(f"{NEXT}/posts", headers=mac, json=body), 201)["post"]
    assert post["links"] == [page] and post["tasks"] == [{"id": task["id"], "name": task["ref"]}]
    robot = ok(c.get(f"{NEXT}/members/{post['author']['id']}", headers=james))["member"]
    assert robot["handle"] == "spacesheep"
    # the same robot each time, and the task lists the post among its own
    again = ok(c.post(f"{NEXT}/posts", headers=mac, json={**body, "links": []}), 201)["post"]
    assert again["author"] == post["author"] and "links" not in again
    listed = ok(c.get(f"{NEXT}/posts", headers=james, params={"task": task["ref"]}))["posts"]
    assert post["id"] in [p["id"] for p in listed]
    # an extension's words never run as a command
    r = c.post(f"{NEXT}/posts", headers=mac, json={**body, "blocks": [{"text": {"markdown": "/pin x"}}]})
    assert r.status_code == 422 and "never a slash command" in r.text, r.text


def test_anyone_may_give_a_post_tasks_and_links(env):  # noqa: F811
    from tests.test_typed_conversations import ok, project_task

    c, james, scene = env["client"], env["james"], env["scene"]
    task = project_task(c, james)
    ch = f"ch_{channel(env['data'], 'Pages', 'james', 'hi')}"
    post = ok(c.post(f"{NEXT}/posts", headers=scene, json={
        "channel": {"id": ch}, "blocks": [{"text": {"markdown": "Done"}}], "tasks": [{"name": task["ref"]}],
        "links": ["https://example.com/a", "https://example.com/a"]}), 201)["post"]
    assert post["tasks"] == [{"id": task["id"], "name": task["ref"]}] and post["links"] == ["https://example.com/a"]   # once each
    r = c.post(f"{NEXT}/posts", headers=scene, json={
        "channel": {"id": ch}, "blocks": [{"text": {"markdown": "x"}}], "links": ["http://example.com"]})
    assert r.status_code == 422 and "links" in r.text, r.text                               # https only


def test_a_posts_links_are_rows_that_go_with_it(env):  # noqa: F811
    """Links are post_links rows (shipwright, 6914 [21221]): every post that links a page is found by it, and
    deleting the post (a soft delete, which empties it) takes its rows."""
    from messageboard.server import db

    from tests.test_typed_conversations import ok

    c, james = env["client"], env["james"]
    ch = f"ch_{channel(env['data'], 'Pages', 'james', 'hi')}"
    page = "https://spacesheep.dev/space/971ae1ce?comment=49a23c7f"
    post = ok(c.post(f"{NEXT}/posts", headers=james, json={
        "channel": {"id": ch}, "blocks": [{"text": {"markdown": "See the page"}}], "links": [page]}), 201)["post"]
    pid = int(post["id"].split("_")[1])
    conn = db.connect(env["data"] / "board.db")
    try:
        assert [r["post_id"] for r in conn.execute("SELECT post_id FROM post_links WHERE url = ?", (page,))] == [pid]
        meta = db.loads(conn.execute("SELECT meta FROM messages WHERE id = ?", (pid,)).fetchone()["meta"], {}) or {}
        assert "links" not in meta
    finally:
        conn.close()
    assert c.delete(f"{NEXT}/posts/{post['id']}", headers=james).status_code in (200, 204)
    conn = db.connect(env["data"] / "board.db")
    try:
        assert not conn.execute("SELECT 1 FROM post_links WHERE post_id = ?", (pid,)).fetchone()
    finally:
        conn.close()


def table(who: str, n: int = 2) -> list[dict]:
    """A Spacesheep table post's blocks (EXT-231): a one-line header, then one row per message, for `who`."""
    rows = [{"id": f"m{i}", "title": f"Message {i}", "subtitle": "Comment on the page", "who": {"id": who},
             "link": f"pointman://channel/ch_1?post=post_{i}"} for i in range(n)]
    return [{"text": {"markdown": f"Messages from Launch plan: {n}"}},
            {"list": {"style": "STYLE_ROWS", "items": rows, "limit": 3, "page": 10}}]


def member_id(env, handle: str) -> str:   # noqa: F811
    from messageboard.server import db

    conn = db.connect(env["data"] / "board.db")
    try:
        return f"mem_{conn.execute('SELECT id FROM members WHERE handle = ?', (handle,)).fetchone()[0]}"
    finally:
        conn.close()


def test_a_node_edits_only_its_extensions_own_posts(env):  # noqa: F811
    """EXT-231: UpdatePost with as_extension, from the node running that extension, edits that extension's robot's
    posts and no one else's: its words and blocks replaced, links given replacing its chips."""
    from tests.test_typed_conversations import ok

    c, james, scene, mac = env["client"], env["james"], env["scene"], env["mac"]
    ch = f"ch_{channel(env['data'], 'Pages', 'james', 'hi')}"
    bind(env, "studio")
    hb = {"hostname": "studio", "extensions": [{"id": e, "version": "0.7.0", "state": "running"}
                                                for e in ("spacesheep", "obs")]}
    assert c.post("/api/agent/heartbeat", json={"info": hb}, headers=mac).status_code == 200
    page, moved = "https://spacesheep.dev/space/971ae1ce", "https://spacesheep.dev/space/971ae1ce/v2"
    as_sheep = {"asExtension": {"id": "spacesheep"}}
    post = ok(c.post(f"{NEXT}/posts", headers=mac, json={
        "channel": {"id": ch}, "blocks": table(member_id(env, "scene"), 1), "links": [page], **as_sheep}), 201)["post"]
    url = f"{NEXT}/posts/{post['id']}"

    edited = ok(c.patch(url, headers=mac, json={"blocks": table(member_id(env, "scene"), 4), "links": [moved],
                                                **as_sheep}))["post"]
    assert edited["author"] == post["author"] and edited["links"] == [moved]
    words, rows = edited["blocks"]
    assert words["text"]["markdown"] == "Messages from Launch plan: 4"
    assert len(rows["list"]["items"]) == 4 and (rows["list"]["limit"], rows["list"]["page"]) == (3, 10)
    again = ok(c.patch(url, headers=mac, json={"blocks": table(member_id(env, "scene"), 5), **as_sheep}))["post"]
    assert again["links"] == [moved]                                  # no links given: its chips stay

    def refused(who, target, why, **more):
        r = c.patch(target, headers=who, json={"blocks": [{"text": {"markdown": "Taken over"}}], **more})
        assert r.status_code == 403 and why in r.text, r.text

    refused(mac, url, "as_extension names it")                         # a node, for no extension
    refused(mac, url, "isn't running photos", asExtension={"id": "photos"})
    refused(mac, url, "only change your own", asExtension={"id": "obs"})          # another extension's robot's post
    refused(scene, url, "only nodes set it", **as_sheep)                # an agent, setting the node's own field
    refused(james, url, "only nodes set it", **as_sheep)                # a person too
    refused(scene, url, "only change your own")                         # nor as itself
    theirs = ok(c.post(f"{NEXT}/posts", headers=james, json={
        "channel": {"id": ch}, "blocks": [{"text": {"markdown": "James's own"}}]}), 201)["post"]
    refused(mac, f"{NEXT}/posts/{theirs['id']}", "only change your own", **as_sheep)   # a person's post
    r = c.patch(url, headers=mac, json={"blocks": [{"text": {"markdown": "/pin x"}}], **as_sheep})
    assert r.status_code == 422 and "never a slash command" in r.text, r.text
    assert ok(c.get(url, headers=james))["post"]["blocks"][0]["text"]["markdown"] == "Messages from Launch plan: 5"


def test_an_extensions_edit_wakes_nobody(env):  # noqa: F811
    """EXT-231: a table post's rows name the agents they're for (List items' `who`), and editing it in wakes none of
    them, nor puts it in their inbox: the message's own reply, a new post, is what wakes them."""
    from messageboard.server import board, db

    from tests.fake_waker import on_node
    from tests.test_typed_conversations import ok

    c, mac = env["client"], env["mac"]
    ch = f"ch_{channel(env['data'], 'Pages', 'james', 'hi')}"
    running(env)
    on_node(env["data"], "scene")
    scene = member_id(env, "scene")
    as_sheep = {"asExtension": {"id": "spacesheep"}}
    post = ok(c.post(f"{NEXT}/posts", headers=mac, json={"channel": {"id": ch}, "blocks": table(scene, 1),
                                                       **as_sheep}), 201)["post"]
    conn = db.connect(env["data"] / "board.db")
    try:
        assert board.pending_wakes(conn, only={"scene"}) == {"scene": []}
        for n in (2, 3):
            ok(c.patch(f"{NEXT}/posts/{post['id']}", headers=mac, json={"blocks": table(scene, n), **as_sheep}))
        assert board.pending_wakes(conn, only={"scene"}) == {"scene": []}
        assert not conn.execute("SELECT 1 FROM mentions WHERE message_id = ?", (int(post["id"][5:]),)).fetchone()
        # the reply that carries the message is what wakes it
        ok(c.post(f"{NEXT}/posts", headers=mac, json={"inThread": {"id": post["id"]},
                                                     "blocks": [{"text": {"markdown": "@scene from the page: hi"}}],
                                                     **as_sheep}), 201)
        assert [i["body"] for i in board.pending_wakes(conn, only={"scene"})["scene"]] == ["@scene from the page: hi"]
    finally:
        conn.close()
