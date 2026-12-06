"""CreatePost on the Rust core (MB-1080 C1-c): a post of words and files, written by Rust, is the same post Python
writes, row for row (the post, its files and block rows, mentions and the references its words make) and as each core
answers it; what Rust leaves to Python goes there before anything is written; and a Rust-written post wakes agents,
says an unheard mention and changes Needs you as a Python one does, from the tables, after its commit."""

import re
import time

import httpx
import pytest

from messageboard.server import db
from tests import both_cores
from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_core_wakes import command, core, node  # noqa: F401  (core is a fixture)
from tests.test_rust_attention import W, board, ms, ok, post
from tests.test_typed_post_blocks import a_file

pytestmark = pytest.mark.both_cores


def rows(env, mid: int) -> dict:
    """What a post wrote, its own ids and times left out."""
    conn = db.connect(env["data"] / "board.db")
    try:
        q = lambda sql: [tuple(r) for r in conn.execute(sql, (mid,))]  # noqa: E731
        return {
            "post": q("SELECT channel_id, author_id, body, kind, meta, machine_id, reply_to, in_thread, also_in_channel, "
                      "item_id, deleted, traceparent FROM messages WHERE id = ?"),
            "files": q("SELECT position, asset_id, version_id FROM message_attachments WHERE message_id = ? "
                       "ORDER BY position"),
            "blocks": q("SELECT parent_id, slot, position, family, body FROM post_blocks WHERE message_id = ? "
                        "ORDER BY position"),
            "mentions": sorted(q("SELECT member_id FROM mentions WHERE message_id = ?")),
            "refs": q("SELECT field, start, stop, kind, target, written FROM text_refs WHERE owner = 'post' "
                      "AND owner_id = ? ORDER BY field, start"),
        }
    finally:
        conn.close()


def plain(answer: dict, mid: str) -> dict:
    """An answer with the post's own id, its blocks' ids and its times put aside."""
    text = re.sub(rf"\b{mid}\b", "post_X", __import__("json").dumps(ms(answer)))
    text = re.sub(r'"block_\d+"', '"block_N"', text)
    text = re.sub(r'"\d{4}-\d\d-\d\dT[\d:.]+Z"', '"T"', text)
    return __import__("json").loads(re.sub(r'"\d+ ms"', '"T"', text))


def twin(env, who, body: dict) -> dict:
    """The post made by the test's core (Rust's, under rust); under rust the same post made by Python too, and both
    the same: their answers and their rows."""
    c = env["client"]
    r = c.post(f"{W}/posts", headers=who, json=body)
    assert r.status_code == 201, r.text
    got = r.json()
    if both_cores.CORE == "rust":
        assert r.headers["x-pointman-core"] == "rust", r.text
        (live,) = both_cores.LIVE.values()
        py = httpx.post(f"{live.python.url}{W}/posts", headers=who, json=body)
        assert py.status_code == 201, py.text
        mine, theirs = got["post"]["id"], py.json()["post"]["id"]
        assert plain(got, mine) == plain(py.json(), theirs), body
        assert rows(env, int(mine[5:])) == rows(env, int(theirs[5:])), body
    return got


def to_python(env, who, body: dict) -> httpx.Response:
    """A post Rust leaves to Python: Python's answer, and nothing written by Rust."""
    r = env["client"].post(f"{W}/posts", headers=who, json=body)
    if both_cores.CORE == "rust":
        assert r.headers["x-pointman-core"] == "python", (body, r.text)
    return r


def test_words_mentions_and_references_on_both_cores(env):  # noqa: F811
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    made = board(env)
    ch, first = made["channel"], made["reply"]
    words = (f"@scene @editor MB-1 and [{first[5:]}], pointman://channel/{ch[3:]}, "
             "https://github.com/pointman-ai/pointman/pull/42 and https://example.com/docs/ — ok?")
    # a sampled trace header stores none, as Python's with OTel off (it stores its own span's, never the caller's)
    traced = {**james, "traceparent": "00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01"}
    got = twin(env, traced, {"channel": {"id": ch}, "blocks": [{"text": {"markdown": words}}]})
    assert got["post"]["id"].startswith("post_")
    twin(env, scene, {"channel": {"id": ch}, "blocks": [{"text": {"markdown": "  two\n"}},
                                                       {"text": {"markdown": "words ✓ ünïcode"}}]})
    # a reply, answering a post, shown in the channel too; by an agent, about a task by ref and by id
    root = int(db.connect(env["data"] / "board.db").execute(
        f"SELECT in_thread FROM messages WHERE id = {first[5:]}").fetchone()[0])
    twin(env, editor, {"inThread": {"id": first}, "replyTo": {"id": first}, "alsoInChannel": True,
                       "blocks": [{"text": {"markdown": "@james done"}}], "task": {"name": "MB-1"}})
    task_id = ok(c.get(f"{W}/tasks/MB-1", headers=james))["task"]["id"]
    twin(env, james, {"inThread": {"id": f"post_{root}"}, "blocks": [{"text": {"markdown": "by id"}}],
                      "task": {"id": task_id}})


def test_files_and_pasted_file_links_on_both_cores(env):  # noqa: F811
    james = env["james"]
    made = board(env)
    f, g = a_file(env["client"], james), a_file(env["client"], james, (10, 200, 10))
    ver = f["latest"]["id"] if f.get("latest") else None
    files = [{"file": {"id": f["id"]}, **({"version": {"id": ver}} if ver else {}), "alt": "the loft"}]
    twin(env, james, {"channel": {"id": made["channel"]}, "blocks": [{"files": {"files": files}}]})
    twin(env, james, {"channel": {"id": made["channel"]}, "blocks": [
        {"text": {"markdown": f"see pointman://asset/{g['id'][5:]} and this"}}, {"files": {"files": files}}]})


def test_what_goes_to_python_and_the_refusals_on_both_cores(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    made = board(env)
    ch = {"channel": {"id": made["channel"]}}
    words = [{"text": {"markdown": "hello"}}]
    for body in ({**ch, "blocks": words, "requestId": "r-1"},
                 {**ch, "blocks": [{"text": {"markdown": "/spawn thumbs claude"}}]},
                 {**ch, "blocks": [{"text": {"markdown": "A title", "heading": {"level": 2}}}, *words]},
                 {**ch, "blocks": [*words, {"code": {"source": {"text": "x", "language": "python"}}}]},
                 {**ch, "blocks": words, "needs": [{"name": "james"}]},
                 {**ch, "blocks": words, "tasks": [{"name": "MB-1"}]},
                 {**ch, "blocks": words, "links": ["https://example.org/a"]},
                 {**ch, "blocks": [{"name": "w", "text": {"markdown": "named"}}]},
                 {**ch, "blocks": [{"text": {"markdown": "   "}}]},
                 {"channel": {"id": "ch_01"}, "blocks": words}):
        assert to_python(env, james, body).status_code < 500, body
    # refused alike by both: a DM scene isn't in, a post that isn't there, an unknown task, a reply_to elsewhere
    other = post(c, james, made["dm"], "elsewhere")
    for who, body, want in ((scene, {"channel": {"id": made["dm"]}, "blocks": words}, 404),
                            (james, {"inThread": {"id": "post_999999"}, "blocks": words}, 404),
                            (james, {**ch, "blocks": words, "task": {"name": "MB-999"}}, 404),
                            (james, {**ch, "blocks": words, "task": {"id": "task_999999"}}, 400),
                            (james, {**ch, "blocks": words, "replyTo": {"id": other}}, 422)):
        r = c.post(f"{W}/posts", headers=who, json=body)
        assert r.status_code == want, (body, r.text)
        if both_cores.CORE == "rust":
            (live,) = both_cores.LIVE.values()
            py = httpx.post(f"{live.python.url}{W}/posts", headers=who, json=body)
            assert (py.status_code, py.json()) == (r.status_code, r.json()), body
    ok(c.post(f"{W}/channels/{made['channel']}:archive", headers=james, json={}))
    assert to_python(env, james, {**ch, "blocks": words}).status_code == 409


def test_a_reply_settles_a_decision_on_both_cores(env):  # noqa: F811
    """A reply naming an option settles a plain decision in the Rust write, as Python's does; one whose settling runs
    Python (a permission, here) goes to Python, which settles it."""
    c, james, scene = env["client"], env["james"], env["scene"]
    made = board(env)
    ask = {"ask": {"choice": {"options": ["SDXL on nixos", "FLUX on this Mac"]}}}

    def decision(subject: dict | None = None) -> int:
        body = {"channel": {"id": made["channel"]}, "blocks": [{"text": {"markdown": "@james Which model?"}}, ask]}
        mid = int(ok(c.post(f"{W}/posts", headers=scene, json=body), 201)["post"]["id"][5:])
        if subject:
            conn = db.connect(env["data"] / "board.db")
            meta = __import__("json").loads(conn.execute("SELECT meta FROM messages WHERE id = ?", (mid,)).fetchone()[0])
            conn.execute("UPDATE messages SET meta = ? WHERE id = ?", (__import__("json").dumps({**meta, **subject}), mid))
            conn.commit()
            conn.close()
        return mid

    def answer(mid: int) -> dict:
        conn = db.connect(env["data"] / "board.db")
        try:
            got = __import__("json").loads(conn.execute("SELECT meta FROM messages WHERE id = ?", (mid,)).fetchone()[0])
        finally:
            conn.close()
        return {k: v for k, v in got["decision"].get("answer", {}).items() if k not in ("at", "message_id")}

    said = {"channel": {"id": made["channel"]}, "blocks": [{"text": {"markdown": "option 2, it's sharper"}}]}
    plain_ = decision()
    typed(c, james, {"channel": {"id": made["channel"]}}, "option 2, it's sharper")
    assert {k: answer(plain_)[k] for k in ("handle", "choice", "text", "how")} == {
        "handle": "james", "choice": 2, "text": "FLUX on this Mac", "how": "reply"}
    if both_cores.CORE == "rust":   # Python's own settling of the same, for the same answer
        again = decision()
        (live,) = both_cores.LIVE.values()
        assert httpx.post(f"{live.python.url}{W}/posts", headers=james, json=said).status_code == 201
        assert answer(again) == answer(plain_)
    held = decision({"permission": {"rule": "Bash(ls:*)"}})
    assert to_python(env, james, said).status_code == 201
    assert answer(held)["choice"] == 2


# ---------------------------------------------------------------- what a Rust-written post sets off


def typed(c, who, where: dict, text: str) -> dict:
    r = c.post(f"{V1}/posts", headers=who, json={**where, "blocks": [{"text": {"markdown": text}}]})
    assert r.status_code == 201, r.text
    if both_cores.CORE == "rust":
        assert r.headers["x-pointman-core"] == "rust", r.text
    return r.json()["post"]


V1 = "/v1/workspaces/ws_1"


def until(check, secs: float = 5.0):
    deadline = time.time() + secs
    while not (got := check()) and time.time() < deadline:
        time.sleep(0.1)
    return got


def warm(c, james) -> str:
    """A channel, and core's first look done from here (core_wakes counts from its first look)."""
    ch = ok(c.post(f"{V1}/channels", headers=james, json={"name": "Wakes", "blocks": [{"text": {"markdown": "Root"}}]}),
            201)["channel"]["id"]
    time.sleep(0.5)
    return ch


def test_a_rust_written_post_wakes_agents_on_both_cores(core):  # noqa: F811
    """A mention, a DM and a reply in a thread the agent follows each wake it, from the rows Rust wrote."""
    c, mac, james = core["c"], core["mac"], core["james"]
    ch = warm(c, james)
    with node(c, mac) as ws:
        first = typed(c, james, {"channel": {"id": ch}}, "@scene relight the loft")
        assert command(ws)["kind"] == "agent.wake"
    with node(c, mac) as ws:
        dm = ok(c.post(f"{V1}/dms:open", headers=james, json={"members": [{"name": "scene"}]}))["channel"]["id"]
        typed(c, james, {"channel": {"id": dm}}, "a word, just us")
        cmd = command(ws)
        assert cmd["kind"] in ("agent.wake", "agent.prompt"), cmd
    # scene follows the thread it was mentioned in: a reply there that names no one still reaches it
    with node(c, mac) as ws:
        typed(c, james, {"inThread": {"id": first["id"]}}, "and the barn too")
        cmd = command(ws)
        assert cmd["kind"] in ("agent.wake", "agent.prompt"), cmd


def test_an_unheard_mention_and_needs_you_after_a_rust_post_on_both_cores(core):  # noqa: F811
    from tests.test_server import make_token

    c, james = core["c"], core["james"]
    ch = warm(c, james)
    make_token(core["data"], "rtx", "member", "agent")       # nothing runs it
    typed(c, james, {"channel": {"id": ch}}, "@rtx could you embed the video?")

    def said() -> list[str]:
        conn = db.connect(core["data"] / "board.db")
        try:
            return [r[0] for r in conn.execute("""SELECT m.body FROM messages m JOIN members a ON a.id = m.author_id
                                                  WHERE a.handle = 'board' AND m.channel_id = ?""", (int(ch[3:]),))]
        finally:
            conn.close()
    assert until(said), "no unheard notice"
    assert "`@rtx`" in said()[0]
    # James's Needs you (needs_you_status, decisions.refresh's fingerprint) changes within 2 s of an agent's post
    # that mentions him
    def status():
        conn = db.connect(core["data"] / "board.db")
        try:
            return conn.execute("""SELECT s.fingerprint FROM needs_you_status s JOIN members m ON m.id = s.member_id
                                   WHERE m.handle = 'james'""").fetchall()
        finally:
            conn.close()
    before = until(status, 3.0)
    typed(c, core["scene"], {"channel": {"id": ch}}, "@james which take do you want?")
    assert until(lambda: status() != before, 2.0), before
