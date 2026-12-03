"""ListInbox answers the same on both cores (MB-1048): with MB_TEST_CORE=rust, each read here is the Rust core's and
is checked against Python's for the same request on the same database (its posts, their blocks and what's around them,
the pages, and Linked), for a person and an agent."""

import json
import re

import httpx
import pytest

from tests import both_cores
from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_text_refs import project, task
from tests.test_typed_secrets import machines

W = "/v1/workspaces/ws_1"


def ok(r, status=200) -> dict:
    assert r.status_code == status, r.text
    return r.json() if r.content else {}


def same(c, who, path: str) -> dict:
    """GET `path`'s answer; on the Rust core, the same as Python's core gives."""
    r = c.get(path, headers=who)
    got = ok(r)
    if both_cores.LIVE:
        (core,) = both_cores.LIVE.values()
        assert r.headers["x-pointman-core"] == "rust", path
        python = httpx.get(core.python.url + path, headers=who)
        assert python.headers["x-pointman-core"] == "python"
        assert ms(got) == ms(python.json()), path
    return got


def ms(answer: dict) -> dict:
    """An answer with its times cut to milliseconds: Python writes a time it keeps as a float (a linked post's
    createdAt) with its float's nanoseconds, Rust with milliseconds (rust-core.md, "Not the same yet")."""
    def cut(m) -> str:
        frac = (m[2] or ".")[1:].ljust(3, "0")
        return m[1] + ("" if frac == "000" else "." + frac) + 'Z"'

    text = re.sub(r'(T\d\d:\d\d:\d\d)(\.\d{1,3})?\d*Z"', cut, json.dumps(answer))
    return json.loads(text)


def post(c, who, where: str, *blocks, **more) -> str:
    at = {"inThread": {"id": where}} if where.startswith("post_") else {"channel": {"id": where}}
    blocks = [{"text": {"markdown": b}} if isinstance(b, str) else b for b in blocks]
    return ok(c.post(f"{W}/posts", headers=who, json={**at, "blocks": blocks, **more}), 201)["post"]["id"]


def board(env) -> dict:
    """Posts for james and scene of every reason, block and reference the readers draw."""
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    project(c, james)
    open_task, done_task = task(c, james, "Voice picker"), task(c, james, "Old one")
    ok(c.patch(f"{W}/tasks/{done_task['ref']}", headers=james,
               json={"changes": {"work": {"state": {"name": "Done"}}}}))
    ch = ok(c.post(f"{W}/channels", headers=james, json={"name": "Set", "blocks": [{"text": {"markdown": "Root"}}]}),
            201)["channel"]["id"]
    for who in (scene, editor):
        ok(c.post(f"{W}/channels/{ch}:join", json={}, headers=who))
    secret_dm = ok(c.post(f"{W}/dms:open", headers=james, json={"members": [{"name": "editor"}]}))["channel"]["id"]
    hidden = post(c, james, secret_dm, "just us")
    n = ch.split("_")[1]
    first = post(c, james, ch, "Can you re-light the set? @scene")
    refs = (f"🎙 @scene @editor {open_task['ref']} and {done_task['ref']} need [{first.split('_')[1]}], "
            f"pointman://channel/{n}, pointman://channel/{secret_dm.split('_')[1]}?post={hidden.split('_')[1]}, "
            f"https://github.com/pointman-ai/pointman/pull/42, https://github.com/a/b/commit/0123456789abcdef "
            f"and https://example.com/docs/ — please check")
    rich = post(c, editor, ch, "## Heading", refs,
                {"layout": {"stack": {"children": [{"text": {"markdown": "inside @scene"}},
                                                   {"code": {"source": {"text": "x = 1", "language": "python"}}}]}}},
                {"chart": {"type": "TYPE_TABLE", "title": "T", "data": {"columns": ["a"], "rows": [["1"]],
                                                                        "rowIds": ["r1"]}}},
                tasks=[{"name": open_task["ref"]}], links=["https://example.org/x"])
    asked = post(c, scene, ch, "@james which one?",
                 {"ask": {"choice": {"options": ["Red", "Blue"], "pick": 2}}})
    post(c, scene, ch, "@james could you check the build?")
    post(c, scene, ch, "@james is it done?")
    needs = post(c, scene, ch, "Sign in, please", needs=[{"name": "james"}])
    reply = post(c, editor, first, "on it @james")
    post(c, scene, first, "me too")
    post(c, james, ch, "a reply to scene", replyTo={"id": asked})
    post(c, editor, secret_dm, "hello james")
    machines(env)
    ok(c.post(f"{W}/secrets/GRAFANA_API_KEY:ask", headers=scene, json={"why": "the boards", "channel": {"id": ch}}))
    picked = post(c, scene, ch, "@james pick a light", {"ask": {"choice": {"options": ["Key", "Fill", "Rim"]}}})
    ok(c.post(f"{W}/decisions/{picked}:answer", headers=james, json={"choice": 3}))
    post(c, scene, ch, "@james the tabs: pointman://machine/studio and pointman://machine/gone",
         {"layout": {"stack": {"horizontal": True, "children": [
             {"text": {"markdown": "Part", "heading": {"level": 3}}},
             {"layout": {"stack": {"children": [{"text": {"markdown": "deep @james"}}]}}}]}}})
    for who, emoji in ((james, "👍"), (editor, "👍"), (scene, "🎉")):
        ok(c.post(f"{W}/posts/{rich}/reactions", headers=who, json={"emoji": emoji}), 201)
    ok(c.post(f"{W}/posts/{first}:pin", headers=james, json={"withThread": True}))
    ok(c.post(f"{W}/follows:complete", headers=james, json={"post": {"id": first}}))
    return {"channel": ch, "rich": rich, "asked": asked, "needs": needs, "reply": reply, "dm": secret_dm}


@pytest.mark.both_cores
def test_the_inbox_on_both_cores(env):  # noqa: F811
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    made = board(env)
    for who in (james, scene, editor, env["mac"]):
        got = same(c, who, f"{W}/inbox")
        assert len(got.get("activity", [])) == len(got.get("items", []))
    got = same(c, scene, f"{W}/inbox")
    rich = next(i for i, x in enumerate(got["items"]) if x["post"]["id"] == made["rich"])
    states = {r["written"]: r["state"] for r in got["activity"][rich]["refs"]}
    assert "STATE_NO_ACCESS" in states.values(), states
    # a mention in a DM scene isn't in: its post is in scene's inbox, its channel's card isn't in Linked
    hidden = post(c, james, made["dm"], "@scene see this")
    got = same(c, scene, f"{W}/inbox")
    assert hidden in [i["post"]["id"] for i in got["items"]]
    assert made["dm"] not in [x["id"] for x in got["linked"]["channels"]]
    # a page at a time, and since a time
    first = same(c, james, f"{W}/inbox?limit=2")
    assert len(first["items"]) == 2 and first["page"]["next"]
    same(c, james, f"{W}/inbox?limit=2&after={first['page']['next']}")
    same(c, james, f"{W}/inbox?since=2020-01-01T00:00:00Z")
    assert "items" not in same(c, james, f"{W}/inbox?since=2999-01-01T00:00:00.123456789Z")
    same(c, james, f"{W}/inbox?after=post_1")
