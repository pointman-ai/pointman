"""A plain decision answered or settled on the Rust core (MB-1080 C1-f): AnswerDecision and SettleDecision made by Rust
on one decision and by Python on its twin give the same answer and leave the same rows (the reply, the decision's
record, the audit row); a decision for one thing, a node's call and every refusal go to Python, which answers or
refuses in its own words."""

import json

import httpx
import pytest

from messageboard.server import db
from tests import both_cores
from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_rust_attention import W, board, ok
from tests.test_rust_post_create import plain, rows

pytestmark = pytest.mark.both_cores

ASK = {"ask": {"choice": {"options": ["SDXL on nixos", "FLUX on this Mac"]}}}


def decision(env, ch: str, subject: dict | None = None) -> str:
    """scene's decision for james in channel `ch` (one at a time: asking again settles the one before)."""
    body = {"channel": {"id": ch}, "blocks": [{"text": {"markdown": "@james Which model?"}}, ASK]}
    mid = ok(env["client"].post(f"{W}/posts", headers=env["scene"], json=body), 201)["post"]["id"]
    if subject:
        conn = db.connect(env["data"] / "board.db")
        meta = json.loads(conn.execute("SELECT meta FROM messages WHERE id = ?", (int(mid[5:]),)).fetchone()[0])
        conn.execute("UPDATE messages SET meta = ? WHERE id = ?", (json.dumps({**meta, **subject}), int(mid[5:])))
        conn.commit()
        conn.close()
    return mid


def left(env, mid: str, reply: str | None) -> dict:
    """What deciding left: the decision's record and audit, and its reply's rows, the two posts' ids put aside."""
    conn = db.connect(env["data"] / "board.db")
    try:
        d = json.loads(conn.execute("SELECT meta FROM messages WHERE id = ?", (int(mid[5:]),)).fetchone()[0])["decision"]
        audit = [tuple(r) for r in conn.execute(
            "SELECT member_id, token_kind, action, detail FROM audit WHERE target = ? AND action LIKE 'decision.%'",
            (mid,))]
    finally:
        conn.close()
    d["answer"] = {k: v for k, v in d["answer"].items() if k not in ("at", "message_id")}
    out = {"decision": d, "audit": audit}
    if reply:
        n, r = int(mid[5:]), rows(env, int(reply[5:]))
        r["post"] = [tuple("D" if v == n else v.replace(f'"to":{n}', '"to":"D"') if isinstance(v, str) else v
                           for v in row) for row in r["post"]]
        out["reply"] = r
    return out


def twin(env, ch: str, verb: str, who: str, body: dict) -> dict:
    """`verb` (answer or settle) by `who` on a decision, made by the test's core (Rust, under rust) and, under rust,
    by Python on a twin decision: the same answer and the same rows. The answer."""
    c = env["client"]
    mid = decision(env, ch)
    r = c.post(f"{W}/decisions/{mid}:{verb}", headers=env[who], json=body)
    got = ok(r)
    if both_cores.CORE != "rust":
        return got
    assert r.headers["x-pointman-core"] == "rust", r.text
    (live,) = both_cores.LIVE.values()
    theirs = decision(env, ch)
    py = ok(httpx.post(f"{live.python.url}{W}/decisions/{theirs}:{verb}", headers=env[who], json=body))
    mine_reply, their_reply = (got.get("reply") or {}).get("id"), (py.get("reply") or {}).get("id")
    same = lambda a, reply, m: plain(plain(a, reply) if reply else a, m)  # noqa: E731
    assert same(got, mine_reply, mid) == same(py, their_reply, theirs), body
    assert left(env, mid, mine_reply) == left(env, theirs, their_reply), body
    return got


def test_answer_on_both_cores(env):  # noqa: F811
    ch = board(env)["channel"]
    got = twin(env, ch, "answer", "james", {"choice": 2})
    assert got["reply"]["blocks"][0]["text"]["markdown"] == "@scene Option 2: FLUX on this Mac"
    assert got["ask"]["state"] == "STATE_ANSWERED"
    got = twin(env, ch, "answer", "james", {"text": "  I'd go   with\n\n\n\nFLUX,  @editor  \n"})
    assert got["reply"]["blocks"][0]["text"]["markdown"] == "@scene I'd go with\n\nFLUX, @editor"


def test_settle_on_both_cores(env):  # noqa: F811
    ch = board(env)["channel"]
    assert twin(env, ch, "settle", "scene", {"choice": 1})["ask"]["answer"]["how"] == "HOW_MARKED"
    assert twin(env, ch, "settle", "james", {"text": "  neither:\n\n\n we wait "})["ask"]["answer"]["text"] == \
        "neither:\n\nwe wait"


def test_what_goes_to_python_on_both_cores(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    ch = board(env)["channel"]
    plain_ = decision(env, ch)
    words = ok(c.post(f"{W}/posts", headers=james, json={"channel": {"id": ch},
                                                         "blocks": [{"text": {"markdown": "not a decision"}}]}), 201)
    for who, path, body in (
        (scene, f"{plain_}:answer", {"choice": 1}),         # the asker isn't who it's for
        (james, f"{plain_}:answer", {"text": "  \n "}),     # no words
        (james, f"{words['post']['id']}:answer", {"choice": 1}),
        (james, f"{words['post']['id']}:settle", {"choice": 1}),
    ):
        r = c.post(f"{W}/decisions/{path}", headers=who, json=body)
        assert r.status_code >= 400, (path, r.text)
        if both_cores.CORE == "rust":
            assert r.headers["x-pointman-core"] == "python", (path, r.text)
            (live,) = both_cores.LIVE.values()
            py = httpx.post(f"{live.python.url}{W}/decisions/{path}", headers=who, json=body)
            assert (py.status_code, py.json()) == (r.status_code, r.json()), path
    ok(c.post(f"{W}/decisions/{plain_}:answer", headers=james, json={"choice": 1}))
    again = c.post(f"{W}/decisions/{plain_}:settle", headers=scene, json={"choice": 2})   # answered already
    assert again.status_code >= 400, again.text
    held = decision(env, ch, {"permission": {"rule": "Bash(ls:*)"}})   # settling it runs Python
    r = c.post(f"{W}/decisions/{held}:answer", headers=james, json={"choice": 2})
    assert ok(r)["ask"]["state"] == "STATE_ANSWERED"
    if both_cores.CORE == "rust":
        assert again.headers["x-pointman-core"] == "python", again.text
        assert r.headers["x-pointman-core"] == "python", r.text
