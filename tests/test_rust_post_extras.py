"""CreatePost's extras on the Rust core (MB-1080 C1-d, post_extras.rs): a post's decision, needs, expect, waiting_on,
tasks and links, written by Rust, are what Python writes (messages.meta byte for byte, post_tasks, post_links, the
answer); asking again settles the author's earlier decision as Python's does; Python's refusals are the same from
either core; and a Rust-written decision raises Needs you for whom it's for."""

import json
import re

import httpx
import pytest

from messageboard.server import db
from tests import both_cores
from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_core_wakes import core  # noqa: F401  (a fixture)
from tests.test_rust_attention import W, ok
from tests.test_rust_post_create import plain, rows, until, warm
from tests.test_text_refs import project, task

pytestmark = pytest.mark.both_cores


def extras(data, mid: int) -> dict:
    """What a post wrote, with its extras: its meta as stored (expect_by checked against its own time, then put
    aside), its tasks and its links."""
    conn = db.connect(data / "board.db")
    try:
        meta, at = conn.execute("SELECT meta, created_at FROM messages WHERE id = ?", (mid,)).fetchone()
        if meta and '"expect_by"' in meta:
            secs = json.loads(meta)["expect_by"] - at
            assert f'"expect_by":{at + round(secs)!r}' in meta, meta    # Python's float, as Python writes it
            meta = re.sub(r'"expect_by":[^,}]+', '"expect_by":"T"', meta)
        return {"meta": meta,
                "tasks": [tuple(r) for r in conn.execute("SELECT item_id, at FROM post_tasks WHERE post_id = ? "
                                                         "ORDER BY at", (mid,))],
                "links": [tuple(r) for r in conn.execute("SELECT url, at FROM post_links WHERE post_id = ? "
                                                         "ORDER BY at", (mid,))]}
    finally:
        conn.close()


def twin(env, who, body: dict) -> dict:
    """The post made by the test's core (Rust's, under rust), its rows read at once; under rust the same post made
    by Python too, and both the same: their answers, their rows and their extras."""
    r = env["client"].post(f"{W}/posts", headers=who, json=body)
    assert r.status_code == 201, r.text
    got, mid = r.json(), int(r.json()["post"]["id"][5:])
    mine = {**rows(env, mid), **extras(env["data"], mid)}
    if both_cores.CORE == "rust":
        assert r.headers["x-pointman-core"] == "rust", r.text
        (live,) = both_cores.LIVE.values()
        py = httpx.post(f"{live.python.url}{W}/posts", headers=who, json=body)
        assert py.status_code == 201, py.text
        theirs = int(py.json()["post"]["id"][5:])
        assert plain(got, f"post_{mid}") == plain(py.json(), f"post_{theirs}"), body
        mine.pop("post"), mine.pop("refs")       # (the post row's meta is in extras; refs name the post itself)
        assert mine == {k: v for k, v in {**rows(env, theirs), **extras(env["data"], theirs)}.items()
                        if k not in ("post", "refs")}, body
    return got


def same_refusal(env, who, body: dict, status: int, core: str = "rust") -> dict:
    """A refusal, `status`, the same from both cores; under rust, answered by `core`."""
    r = env["client"].post(f"{W}/posts", headers=who, json=body)
    assert r.status_code == status, (body, r.text)
    if both_cores.CORE == "rust":
        assert r.headers["x-pointman-core"] == core, (body, r.text)
        (live,) = both_cores.LIVE.values()
        py = httpx.post(f"{live.python.url}{W}/posts", headers=who, json=body)
        assert (py.status_code, py.json()) == (r.status_code, r.json()), body
    return r.json()


def channel(env) -> dict:
    c, james = env["client"], env["james"]
    ch = ok(c.post(f"{W}/channels", headers=james, json={"name": "Extras", "blocks": [{"text": {"markdown": "Root"}}]}),
            201)["channel"]["id"]
    for who in (env["scene"], env["editor"]):
        ok(c.post(f"{W}/channels/{ch}:join", json={}, headers=who))
    return {"channel": {"id": ch}}


def words(text: str, *more) -> list:
    return [{"text": {"markdown": text}}, *more]


def ask(*options, pick=None) -> dict:
    return {"ask": {"choice": {"options": list(options), **({"pick": pick} if pick else {})}}}


def test_needs_expect_waiting_tasks_and_links_on_both_cores(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    project(c, james)
    one, two = task(c, james, "Voice picker"), task(c, james, "Loft light")
    ch = channel(env)

    def mem(handle: str) -> str:
        conn = db.connect(env["data"] / "board.db")
        try:
            return f"mem_{conn.execute('SELECT id FROM members WHERE handle = ?', (handle,)).fetchone()[0]}"
        finally:
            conn.close()
    twin(env, scene, {**ch, "blocks": words("Sign in, please"), "needs": [{"name": "james"}]})
    twin(env, scene, {**ch, "blocks": words("Sign in"), "needs": [{"id": mem("james")}, {"name": "James"}]})
    twin(env, scene, {**ch, "blocks": words("Back in 90"), "expect": "5400s"})
    twin(env, scene, {**ch, "blocks": words("Back soon"), "expect": "119.5s", "waiting_on": [{"name": "editor"}]})
    twin(env, scene, {**ch, "blocks": words("Waiting"), "waitingOn": [{"name": "editor"}, {"id": mem("james")}]})
    twin(env, scene, {**ch, "blocks": words("About these"),
                      "tasks": [{"name": two["ref"]}, {"id": one["id"]}, {"name": two["ref"]}],
                      "links": ["https://example.org/a", "https://example.org/b", "https://example.org/a"]})
    # its own task isn't one of its others
    twin(env, scene, {**ch, "blocks": words("Mine"), "task": {"name": one["ref"]},
                      "tasks": [{"name": one["ref"]}, {"name": two["ref"]}]})
    got = twin(env, scene, {**ch, "blocks": words("@james all of it", ask("Red", "Blue", pick=2)),
                            "needs": [{"name": "james"}], "expect": "3600s", "waitingOn": [{"name": "james"}],
                            "tasks": [{"name": one["ref"]}], "links": ["https://example.org/c"]})
    meta = extras(env["data"], int(got["post"]["id"][5:]))["meta"]
    assert list(json.loads(meta)) == ["decision", "needs", "expect", "expect_by", "waiting_on"], meta


def test_decisions_and_asking_again_on_both_cores(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    ch = channel(env)
    twin(env, scene, {**ch, "blocks": words("@james which light?", ask("  Key   light ", "Fill", "Rim"))})
    twin(env, scene, {**ch, "blocks": words("which one?", ask("Red", "Blue", pick=1))})     # for those who posted
    twin(env, james, {**ch, "blocks": words("@scene @editor pick", ask("A", "B", pick=2))})   # agents don't decide

    def asked_again(base: str) -> dict:
        """scene asks, then asks again in the same channel: the first is settled "Asked again below"."""
        first = ok(c.post(f"{base}{W}/posts", headers=scene, json={**ch, "blocks": words("@james one?", ask("X", "Y"))}),
                   201)["post"]["id"]
        second = ok(c.post(f"{base}{W}/posts", headers=scene,
                           json={**ch, "blocks": words("@james or this?", ask("P", "Q"))}), 201)["post"]["id"]
        conn = db.connect(env["data"] / "board.db")
        try:
            d = json.loads(conn.execute("SELECT meta FROM messages WHERE id = ?", (int(first[5:]),)).fetchone()[0])
        finally:
            conn.close()
        assert d["decision"]["answer"]["message_id"] == int(second[5:])
        assert isinstance(d["decision"]["answer"].pop("at"), float)
        d["decision"]["answer"].pop("message_id")
        return d

    rust = asked_again("")
    assert rust["decision"]["status"] == "settled"
    assert rust["decision"]["answer"] == {"member_id": rust["decision"]["answer"]["member_id"], "handle": "scene",
                                          "choice": None, "text": "Asked again below", "how": "asked_again"}
    if both_cores.CORE == "rust":
        (live,) = both_cores.LIVE.values()
        assert asked_again(live.python.url) == rust


def test_refusals_on_both_cores(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    project(c, james)
    ch = channel(env)
    said = same_refusal(env, scene, {**ch, "blocks": words("hi"), "needs": [{"name": "editor"}]}, 422)
    assert said["error"]["message"] == "needs is people (@handles or ids), and @editor isn't one here", said
    same_refusal(env, scene, {**ch, "blocks": words("hi"), "needs": [{"id": "mem_999999"}]}, 422)
    same_refusal(env, scene, {**ch, "blocks": words("hi"), "tasks": [{"id": "task_999999"}]}, 400)
    said = same_refusal(env, scene, {**ch, "blocks": words("one?", ask("Only"))}, 422)
    assert said["error"]["message"].startswith("blocks[1].ask.choice: a decision has 2 to 4 options"), said
    same_refusal(env, scene, {**ch, "blocks": words("same?", ask("Go", "go"))}, 422)
    same_refusal(env, scene, {**ch, "blocks": words("pick?", ask("A", "B", pick=3))}, 422)
    # Python's to say: a promise it refuses after its write, a name refs.resolve refuses, a rule protovalidate breaks
    same_refusal(env, scene, {**ch, "blocks": words("hi"), "waitingOn": [{"name": "scene"}]}, 422, "python")
    same_refusal(env, scene, {**ch, "blocks": words("hi"), "needs": [{"name": "nobody"}]}, 404, "python")
    same_refusal(env, scene, {**ch, "blocks": words("hi"), "tasks": [{"name": "MB-999"}]}, 404, "python")
    same_refusal(env, scene, {**ch, "blocks": words("hi"), "links": ["http://example.org"]}, 422, "python")
    same_refusal(env, scene, {**ch, "blocks": words("hi"), "expect": "30s"}, 422, "python")
    # nothing was written by any of them
    conn = db.connect(env["data"] / "board.db")
    try:
        assert conn.execute("SELECT COUNT(*) FROM messages WHERE channel_id = ? AND body = 'hi'",
                            (int(ch["channel"]["id"][3:]),)).fetchone()[0] == 0
    finally:
        conn.close()


def test_a_rust_written_decision_raises_needs_you_on_both_cores(core):  # noqa: F811
    """James's Needs you (needs_you_status) changes within 2 s of a decision for him an agent asks, as Rust writes it."""
    c, james = core["c"], core["james"]
    ch = warm(c, james)

    def status():
        conn = db.connect(core["data"] / "board.db")
        try:
            return conn.execute("""SELECT s.fingerprint FROM needs_you_status s JOIN members m ON m.id = s.member_id
                                   WHERE m.handle = 'james'""").fetchall()
        finally:
            conn.close()
    before = until(status, 3.0)
    r = c.post(f"{W}/posts", headers=core["scene"],
               json={"channel": {"id": ch}, "blocks": words("which take?", ask("First", "Second", pick=1))})
    assert r.status_code == 201, r.text
    if both_cores.CORE == "rust":
        assert r.headers["x-pointman-core"] == "rust", r.text
    assert until(lambda: status() != before, 2.0), before
    d = json.loads(extras(core["data"], int(r.json()["post"]["id"][5:]))["meta"])["decision"]
    assert d["status"] == "open" and d["asker"] == "scene"
