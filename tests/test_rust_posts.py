"""Posts' reads and small writes on both cores (MB-1080 C1-a, C1-b): with MB_TEST_CORE=rust each answer the Rust core
gives is checked against Python's for the same request on the same database, status and JSON, for a person, agents
and a node: a channel's posts and a thread's, both orders and their pages, one post, your pins, the refusals; then
reactions, pins and deleting a post, made once by the Rust core and repeated on both, and agents' tools for each."""

import httpx
import pytest

from messageboard.server import db
from messageboard.typed import rust
from tests import both_cores
from tests.test_board import call, channel_posts, env  # noqa: F401  (a fixture)
from tests.test_rust_forward import placed
from tests.test_rust_attention import W, board, ms, ok, post
from tests.test_rust_work_reads import same

pytestmark = pytest.mark.both_cores


def ids(answer: dict, key: str = "posts") -> list[str]:
    return [p["id"] for p in answer.get(key, [])]


def test_a_channels_posts_and_a_threads_on_both_cores(env):  # noqa: F811
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    made = board(env)
    ch, first = made["channel"], made["reply"]   # a reply: its thread is its first post's
    shown = post(c, scene, first, "shown in the channel too", alsoInChannel=True)
    gone = post(c, james, ch, "deleted soon")
    ok(c.delete(f"{W}/posts/{gone}", headers=james))
    for who in (james, scene, editor, env["mac"]):
        oldest = same(c, who, "posts", channel=ch)
        assert len(oldest["activity"]) == len(oldest["posts"])
        assert shown in ids(oldest) and gone not in ids(oldest)
        newest = same(c, who, "posts", channel=ch, order="ORDER_NEWEST")
        assert ids(newest) == ids(oldest)[::-1]
    # a page at a time, each way, and `post_0` pages from either end
    page = same(c, james, "posts", channel=ch, limit=3)
    assert len(page["posts"]) == 3
    same(c, james, "posts", channel=ch, limit=3, after=page["page"]["next"])
    back = same(c, james, "posts", channel=ch, limit=3, order="ORDER_NEWEST")
    same(c, james, "posts", channel=ch, limit=3, order="ORDER_NEWEST", after=back["page"]["next"])
    for order in ("ORDER_OLDEST", "ORDER_NEWEST"):
        same(c, james, "posts", channel=ch, order=order, after="post_0")
    # a thread: by its first post or by a reply in it, either name of the field
    thread = same(c, scene, "posts", in_thread=first)
    assert first in ids(thread) and shown in ids(thread) and len(ids(thread)) >= 3
    assert same(c, scene, "posts", inThread=shown) == thread
    same(c, scene, "posts", in_thread=first, order="ORDER_NEWEST", limit=1)
    # a DM: its members read it, others get Python's 404s
    dm = made["dm"]
    same(c, editor, "posts", channel=dm)
    for where in ({"channel": dm}, {"in_thread": post(c, james, dm, "x")}):
        assert same(c, scene, "posts", **where)["error"]["code"] == "not_found"
    # the refusals, in Python's words
    for params in ({}, {"channel": ch, "limit": 0}, {"channel": ch, "limit": 201}, {"channel": ch, "elsewhere": "true"},
                   {"channel": "ch_x"}, {"channel": "ch_999"}, {"in_thread": "post_999"}, {"in_thread": gone},
                   {"channel": ch, "after": "pin_3"}, {"channel": ch, "after": "post_x"}):
        assert "error" in same(c, james, "posts", **params), params
    # a task's posts are still Python's
    same(c, james, "posts", core="python", task="MB-1")


def test_one_post_on_both_cores(env):  # noqa: F811
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    made = board(env)
    for p in (made["rich"], made["asked"], made["needs"], made["reply"]):
        for who in (james, scene, editor, env["mac"]):
            got = same(c, who, f"posts/{p}")
            assert got["post"]["id"] == p and "activity" in got and "linked" in got
    hidden = post(c, james, made["dm"], "only us")
    same(c, editor, f"posts/{hidden}")
    assert same(c, scene, f"posts/{hidden}")["error"]["code"] == "not_found"
    ok(c.delete(f"{W}/posts/{hidden}", headers=james))
    for p in (hidden, "post_999", "post_x", "post_0", "ch_1"):
        assert "error" in same(c, editor, f"posts/{p}"), p


def test_your_pins_on_both_cores(env):  # noqa: F811
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    made = board(env)
    ch = made["channel"]
    in_dm, gone = post(c, james, made["dm"], "pin me"), post(c, james, ch, "pinned, then deleted")
    for p, thread in ((made["rich"], False), (made["reply"], False), (in_dm, True), (gone, False)):
        ok(c.post(f"{W}/posts/{p}:pin", headers=james, json={"withThread": thread}))
    ok(c.post(f"{W}/posts/{made['asked']}:pin", headers=scene, json={}))
    ok(c.delete(f"{W}/posts/{gone}", headers=james))
    post(c, scene, made["reply"], "more")      # unread in the thread james pinned with it (board())
    for who in (james, scene, editor, env["mac"]):
        same(c, who, "pins")
    pins = same(c, james, "pins")
    assert [p["post"]["id"] for p in pins["postPins"]][0] == gone
    assert pins["postPins"][0].get("missing") and not pins["postPins"][0].get("excerpt")
    page = same(c, james, "pins", limit=2)
    assert len(page["postPins"]) == 2
    same(c, james, "pins", limit=2, after=page["page"]["next"])
    for params in ({"limit": 0}, {"limit": 201}, {"after": "post_1"}, {"after": "pin_x"}):
        assert "error" in same(c, james, "pins", **params), params


# rust-calls' post, pin and reaction lines, as the hosted edge routes them (the edge's own tests check it has each)
POSTS_CALLS = """\
"~^GET /v1/workspaces/[^/]+/posts(/[^/:]+)?$" yes
"~^GET /v1/workspaces/[^/]+/pins$" yes
"~^POST /v1/workspaces/[^/]+/posts/[^/]+/reactions$" yes
"~^DELETE /v1/workspaces/[^/]+/posts/[^/]+/reactions/[^/]+$" yes
"~^POST /v1/workspaces/[^/]+/posts/[^/:]+:(pin|unpin|link|unlink)$" yes
"~^DELETE /v1/workspaces/[^/]+/posts/[^/:]+$" yes
"~^POST /v1/workspaces/[^/]+/posts$" yes
"~^PATCH /v1/workspaces/[^/]+/posts/[^/:]+$" yes
"~^POST /v1/workspaces/[^/]+/posts/[^/:]+/blocks(/[^/:]+:move)?$" yes
"~^PATCH /v1/workspaces/[^/]+/posts/[^/:]+/blocks/[^/:]+$" yes
"~^DELETE /v1/workspaces/[^/]+/posts/[^/:]+/blocks/[^/:]+$" yes
"""


def forwarded(env, tmp_path, monkeypatch) -> list:
    """With the Rust core, agents' tool calls go to it as rust-calls' post, pin and reaction lines say (typed/rust.py):
    what each `send` gave back, None for one it didn't answer."""
    sent: list = []
    if both_cores.CORE != "rust":
        return sent
    env["client"].get(f"{W}/pins", headers=env["james"])     # (starts the Rust core)
    (core,) = both_cores.LIVE.values()
    calls = tmp_path / "rust-calls"
    calls.write_text(POSTS_CALLS)
    monkeypatch.setenv("MB_RUST_URL", core.base)
    monkeypatch.setenv("MB_RUST_CALLS", str(calls))
    monkeypatch.setattr(rust, "_client", None)
    send = rust.send

    async def spied(*a, **k):
        sent.append(out := await send(*a, **k))
        return out
    monkeypatch.setattr(rust, "send", spied)
    return sent


def test_an_agents_post_reads_through_its_tools_on_both_cores(env, tmp_path, monkeypatch):  # noqa: F811
    c, run = env["client"], placed(env)
    ch = next(x for x in ok(c.get(f"{W}/channels", headers=env["james"]))["channels"] if x.get("name") == "Cut")["id"]
    first = channel_posts(c, env["james"], ch)[0]["id"]
    sent = forwarded(env, tmp_path, monkeypatch)
    text, err = call(c, run, "list_posts", channel=ch)
    assert not err and "cut it" in text, text
    text, err = call(c, run, "get_post", post=first)
    assert not err and first in text, text
    text, err = call(c, run, "list_post_pins")
    assert not err, text
    if both_cores.CORE == "rust":
        assert len(sent) == 3 and None not in sent, sent      # each one Rust's


# ---------------------------------------------------------------- C1-b: reactions, pins and deleting a post


def again(c, who, method: str, path: str, body: dict | None = None, core: str = "rust") -> tuple[int, dict]:
    """A request that changes nothing the second time (or is refused): its status and answer from the test's core,
    which is `core` under rust, and the same as Python's for the same request then."""
    r = c.request(method, f"{W}/{path}", headers=who, json=body)
    got = (r.status_code, r.json() if r.content else {})
    if both_cores.CORE == "rust":
        (live,) = both_cores.LIVE.values()
        assert r.headers["x-pointman-core"] == core, (method, path, got)
        py = httpx.request(method, f"{live.python.url}{W}/{path}", headers=who, json=body)
        assert (py.status_code, ms(py.json() if py.content else {})) == (got[0], ms(got[1])), (method, path)
    return got


def once(c, who, method: str, path: str, body: dict | None = None) -> int:
    """A change made once, by the test's core (the Rust core's, under rust): its status."""
    r = c.request(method, f"{W}/{path}", headers=who, json=body)
    if both_cores.CORE == "rust":
        assert r.headers["x-pointman-core"] == "rust", (method, path, r.text)
    return r.status_code


def sql(env, statement: str, args=()) -> list:
    conn = db.connect(env["data"] / "board.db")
    try:
        cur = conn.execute(statement, args)
        return cur.fetchall() if cur.description else []
    finally:
        conn.close()


def test_reactions_on_both_cores(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    made = board(env)
    rich = made["rich"]
    status, got = again(c, james, "POST", f"posts/{rich}/reactions", {"emoji": "🚀"})
    assert status == 201 and got["reaction"]["emoji"] == "🚀" and len(got["reaction"]["by"]) == 1
    again(c, scene, "POST", f"posts/{rich}/reactions", {"emoji": " 🚀 "})            # stripped: the same reaction
    status, got = again(c, james, "POST", f"posts/{rich}/reactions", {"emoji": "🚀"})  # again: nothing changes
    assert len(got["reaction"]["by"]) == 2
    assert once(c, james, "DELETE", f"posts/{rich}/reactions/%F0%9F%9A%80") == 200
    again(c, james, "DELETE", f"posts/{rich}/reactions/%F0%9F%9A%80")                 # not there: nothing changes
    assert [r[0] for r in sql(env, "SELECT emoji FROM reactions r JOIN members m ON m.id = r.member_id "
                                   "WHERE m.handle = 'scene' AND emoji = '🚀'")] == ["🚀"]
    hidden = post(c, james, made["dm"], "only us")
    for who, path, body in ((scene, f"posts/{hidden}/reactions", {"emoji": "👍"}),       # a DM scene isn't in
                            (james, f"posts/{rich}/reactions", {"emoji": ""}),
                            (james, f"posts/{rich}/reactions", {"emoji": "x" * 17}),
                            (james, "posts/post_999/reactions", {"emoji": "👍"})):
        assert again(c, who, "POST", path, body)[0] >= 400, path
    assert again(c, james, "POST", f"posts/{rich}/reactions", {"emoji": "  "}, core="python")[0] == 400
    # an archived channel: no new reaction (409), though one there already is no change
    ok(c.post(f"{W}/channels/{made['channel']}:archive", headers=james, json={}))
    assert again(c, james, "POST", f"posts/{rich}/reactions", {"emoji": "🎬"})[0] == 409
    assert again(c, james, "POST", f"posts/{rich}/reactions", {"emoji": "👍"})[0] == 201


def test_pinning_on_both_cores(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    made = board(env)
    rich, reply = made["rich"], made["reply"]
    status, got = again(c, james, "POST", f"posts/{rich}:pin", {})
    assert status == 200 and got["pin"]["post"]["id"] == rich and not got["pin"].get("withThread")
    at = got["pin"]["pinnedAt"]
    ok(c.post(f"{W}/posts/{rich}:pin", headers=james, json={"withThread": True}))      # only with_thread changes
    status, got = again(c, james, "POST", f"posts/{rich}:pin", {"withThread": True})
    assert got["pin"]["withThread"] and got["pin"]["pinnedAt"] == at
    again(c, scene, "POST", f"posts/{reply}:pin", {})
    assert once(c, james, "POST", f"posts/{rich}:unpin", {}) == 200
    for who, path in ((james, f"posts/{rich}:unpin"), (scene, f"posts/{rich}:unpin"),
                      (scene, f"posts/{post(c, james, made['dm'], 'x')}:pin"), (james, "posts/post_999:pin")):
        assert again(c, who, "POST", path, {})[0] == 404, path
    for path in ("posts/ch_1:pin", "posts/post_x:unpin"):
        assert again(c, james, "POST", path, {})[0] == 422, path


def test_deleting_a_post_on_both_cores(env):  # noqa: F811
    from tests.test_server import make_token

    c, james, scene = env["client"], env["james"], env["scene"]
    anna = make_token(env["data"], "anna", "member", "human")
    made = board(env)
    ch, first = made["channel"], made["reply"]
    root = int(sql(env, f"SELECT in_thread FROM messages WHERE id = {first[5:]}")[0][0])
    mine = post(c, james, f"post_{root}", "@scene a reply of mine", tasks=[{"name": "MB-1"}])
    count = sql(env, f"SELECT reply_count, post_count FROM messages m JOIN channels c ON c.id = m.channel_id "
                     f"WHERE m.id = {root}")[0]
    sql(env, "INSERT INTO audit (at, workspace_id, member_id, action, target, detail) "
             "VALUES (1, 1, 1, 'post.edit', ?, ?)",
        (mine, '{"was": "old words", "by": 1}'))
    sql(env, "INSERT INTO agent_runs (member_id, channel_id, trigger_message_id, status, started_at) "
             f"SELECT id, {ch[3:]}, {mine[5:]}, 'done', 1 FROM members WHERE handle = 'scene'")
    run = sql(env, f"SELECT id FROM agent_runs WHERE trigger_message_id = {mine[5:]}")[0][0]
    sql(env, "INSERT INTO run_events (run_id, seq, at, kind) VALUES (?, 1, 1, 'text')", (run,))
    sql(env, "INSERT INTO run_summaries (run_id, last_seq, summary) VALUES (?, 1, 'did it')", (run,))
    # someone else's post, by a member who isn't an owner or admin; a node never deletes
    assert again(c, anna, "DELETE", f"posts/{mine}")[0] == 400
    assert again(c, env["mac"], "DELETE", f"posts/{mine}")[0] == 403
    assert once(c, james, "DELETE", f"posts/{mine}") == 200
    after = sql(env, f"SELECT m.deleted, m.body, r.reply_count, c.post_count FROM messages m, messages r, channels c "
                     f"WHERE m.id = {mine[5:]} AND r.id = {root} AND c.id = {ch[3:]}")[0]
    assert tuple(after) == (1, "", count[0] - 1, count[1])          # a reply: its thread's count, not the channel's
    for table, column in (("mentions", "message_id"), ("post_tasks", "post_id"), ("post_blocks", "message_id")):
        assert sql(env, f"SELECT COUNT(*) FROM {table} WHERE {column} = {mine[5:]}")[0][0] == 0, table
    assert sql(env, f"SELECT COUNT(*) FROM run_events WHERE run_id = {run}")[0][0] == 0
    assert sql(env, f"SELECT COUNT(*) FROM run_summaries WHERE run_id = {run}")[0][0] == 0
    # who deleted whose post, with no token (audit.record), and its edit's row without its words
    author = sql(env, "SELECT id FROM members WHERE handle = 'james'")[0][0]
    audit = sql(env, f"SELECT action, detail, token_id, workspace_id FROM audit WHERE target = '{mine}' ORDER BY id")
    assert [tuple(a) for a in audit] == [("post.edit", '{"by": 1}', None, 1),
                                         ("post.delete", f'{{"author":{author}}}', None, 1)], audit
    assert again(c, james, "DELETE", f"posts/{mine}")[0] == 404                     # gone: 404 on both
    # an owner deletes scene's post in the channel: the channel's count
    theirs = made["asked"]
    before = sql(env, f"SELECT post_count FROM channels WHERE id = {ch[3:]}")[0][0]
    assert once(c, james, "DELETE", f"posts/{theirs}") == 200
    assert sql(env, f"SELECT post_count FROM channels WHERE id = {ch[3:]}")[0][0] == before - 1
    # a post whose run kept a log: Python's, which drops the log's bytes at once; no row names them after
    logged = post(c, james, ch, "@scene look")
    sql(env, "INSERT INTO agent_runs (member_id, channel_id, trigger_message_id, status, started_at) "
             f"SELECT id, {ch[3:]}, {logged[5:]}, 'done', 1 FROM members WHERE handle = 'scene'")
    run = sql(env, f"SELECT id FROM agent_runs WHERE trigger_message_id = {logged[5:]}")[0][0]
    sql(env, "INSERT INTO run_logs (run_id, blob, bytes, attached_at) VALUES (?, ?, 3, 1)", (run, "ab" * 32))
    r = c.delete(f"{W}/posts/{logged}", headers=james)
    assert r.status_code == 200 and (both_cores.CORE != "rust" or r.headers["x-pointman-core"] == "python"), r.text
    assert sql(env, f"SELECT COUNT(*) FROM run_logs WHERE run_id = {run}")[0][0] == 0
    assert sql(env, "SELECT COUNT(*) FROM run_logs_gone")[0][0] == 0                 # dropped, not queued
    # an archived channel: nothing deleted (409)
    ok(c.post(f"{W}/channels/{ch}:archive", headers=james, json={}))
    assert again(c, james, "DELETE", f"posts/{made['needs']}")[0] == 409


def test_an_agents_post_writes_through_its_tools_on_both_cores(env, tmp_path, monkeypatch):  # noqa: F811
    c, run = env["client"], placed(env)
    ch = next(x for x in ok(c.get(f"{W}/channels", headers=env["james"]))["channels"] if x.get("name") == "Cut")["id"]
    first = channel_posts(c, env["james"], ch)[0]["id"]
    sent = forwarded(env, tmp_path, monkeypatch)
    for tool, args in (("create_reaction", {"emoji": "👍"}), ("delete_reaction", {"emoji": "👍"}),
                       ("pin_post", {"with_thread": True}), ("unpin_post", {})):
        text, err = call(c, run, tool, post=first, **args)
        assert not err, (tool, text)
    assert not sql(env, f"SELECT 1 FROM reactions WHERE message_id = {first[5:]}")
    assert not sql(env, f"SELECT 1 FROM post_pins WHERE post_id = {first[5:]}")
    if both_cores.CORE == "rust":
        assert len(sent) == 4 and None not in sent, sent      # each one Rust's, the DELETE too


# ---------------------------------------------------------------- C1-b2: a post's tasks after it's written


def test_linking_a_post_to_tasks_on_both_cores(env, tmp_path, monkeypatch):  # noqa: F811
    """test_post_tasks.py runs every link and unlink on the Rust core; here each answer that changes nothing, and each
    refusal, is the same as Python's, and an agent's link_post and unlink_post tools are Rust's too."""
    c, james, scene = env["client"], env["james"], env["scene"]
    made = board(env)
    a, b = (ok(c.post(f"{W}/tasks", headers=james, json={"project": {"name": "MB"}, "task": {"work": {"title": t}}}),
               201)["task"] for t in ("Link one", "Link two"))
    plain = post(c, james, made["channel"], "nothing named")
    assert once(c, scene, "POST", f"posts/{plain}:link", {"task": {"name": a["ref"]}}) == 200
    assert once(c, james, "POST", f"posts/{plain}:link", {"task": {"id": b["id"]}}) == 200
    status, got = again(c, james, "POST", f"posts/{plain}:link", {"task": {"name": a["ref"]}})   # has it: no change
    assert status == 200 and {t["ref"] for t in got["linked"]["tasks"]} >= {a["ref"], b["ref"]}
    again(c, james, "POST", f"posts/{plain}:unlink", {"task": {"name": "MB-1"}})                 # hasn't it
    rich, hidden = made["rich"], post(c, james, made["dm"], "only us")
    named = sql(env, f"SELECT i.ref FROM text_refs t JOIN items i ON CAST(i.id AS text) = t.target "
                     f"WHERE t.owner = 'post' AND t.owner_id = {rich[5:]} AND t.kind = 'item' LIMIT 1")[0][0]
    for who, path, body, want in (
            (james, f"posts/{rich}:unlink", {"task": {"name": named}}, 409),          # its words name it
            (james, f"posts/{plain}:link", {"task": {"name": "MB-999"}}, 404),
            (james, f"posts/{plain}:link", {"task": {"name": "MB"}}, 422),            # not a task's ref
            (james, f"posts/{plain}:link", {"task": {"id": "task_999999"}}, 404),
            (james, f"posts/{plain}:link", {"task": {"name": a["ref"], "id": b["id"]}}, 422),
            (james, f"posts/{plain}:link", {}, 422),
            (scene, f"posts/{hidden}:link", {"task": {"name": a["ref"]}}, 404),       # a DM scene isn't in
            (james, "posts/post_999999:unlink", {"task": {"name": a["ref"]}}, 404)):
        assert again(c, who, "POST", path, body)[0] == want, (path, body)
    sql(env, f"UPDATE messages SET meta = '{{\"ready\": {{\"for\": [1]}}}}' WHERE id = {made['asked'][5:]}")
    assert again(c, james, "POST", f"posts/{made['asked']}:link", {"task": {"name": a["ref"]}})[0] == 409
    # an agent's tools, through the signed forward
    run = placed(env)
    sent = forwarded(env, tmp_path, monkeypatch)
    for tool in ("link_post", "unlink_post"):
        text, err = call(c, run, tool, post=plain, task=b["ref"])
        assert not err, (tool, text)
    if both_cores.CORE == "rust":
        assert len(sent) == 2 and None not in sent, sent
    ok(c.post(f"{W}/channels/{made['channel']}:archive", headers=james, json={}))
    assert again(c, james, "POST", f"posts/{plain}:link", {"task": {"name": b["ref"]}, "own": True})[0] == 409
