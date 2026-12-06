"""GetPost, ListPosts and ListPostPins on both cores (MB-1080 C1-a): with MB_TEST_CORE=rust each answer the Rust core
gives is checked against Python's for the same request on the same database, status and JSON, for a person, agents
and a node: a channel's posts and a thread's, both orders and their pages, one post, your pins, and the refusals."""

from pathlib import Path

import pytest

from messageboard.typed import rust
from tests import both_cores
from tests.test_board import call, channel_posts, env  # noqa: F401  (a fixture)
from tests.test_rust_forward import placed
from tests.test_rust_attention import W, board, ok, post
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


def forwarded(env, tmp_path, monkeypatch) -> list:
    """With the Rust core, agents' tool calls go to it as rust-calls' post, pin and reaction lines say (typed/rust.py):
    what each `send` gave back, None for one it didn't answer."""
    sent: list = []
    if both_cores.CORE != "rust":
        return sent
    env["client"].get(f"{W}/pins", headers=env["james"])     # (starts the Rust core)
    (core,) = both_cores.LIVE.values()
    lines = (Path(__file__).parents[1] / "deploy/caddy/rust-calls").read_text().splitlines(True)
    calls = tmp_path / "rust-calls"
    calls.write_text("".join(x for x in lines if any(k in x for k in ("/posts", "/pins", "/reactions"))))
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
