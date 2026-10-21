"""A node reads what an agent reads (MB-549; shipwright, thread 2800 [16911]): every /v1 GET behind `actor` takes a
node's token, as its machine's own member, an agent, and writes nothing (no read mark, presence or seen stamp); every
write behind `actor` still refuses it, in the same words. James's Needs you and DMs need his read card
(test_approvals)."""

import json
import re

import pytest
from fastapi.routing import APIRoute

from messageboard.server import pg
from messageboard.server.v1 import conversations
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_launch import BASE, general, seeded
from tests.test_server import make_token
from tests.test_v1 import png, upload

REFUSED = {"code": "forbidden", "message": "nodes don't read or post; an app or an agent does"}
# what a GET may write that isn't a reader's: a project's file kept under its revision (project_files._keep), the
# same whoever reads it, so an If-Match has a revision to name
NOT_A_READERS = re.compile(r"^(INSERT INTO|UPDATE|DELETE FROM) project_files\b")
WRITES = re.compile(r"^\s*(?:WITH\b.*?\b)?(INSERT|UPDATE|DELETE|MERGE|TRUNCATE|CREATE|DROP|ALTER)\b", re.I | re.S)


@pytest.fixture
def written(monkeypatch) -> list[str]:
    """Each statement that writes, run for a /v1 request (pg.DB_TIME is set for one, in its worker threads too).
    Core's own loops (Needs you every 30 s, the mirrors' cursors) write on their own clock, in no request."""
    seen: list[str] = []
    timed = pg._timed

    def spy(call, *args):
        if pg.DB_TIME.get() is not None and args and isinstance(args[0], str) and WRITES.match(args[0]):
            seen.append(" ".join(args[0].split())[:160])
        return timed(call, *args)
    monkeypatch.setattr(pg, "_timed", spy)
    return seen


def actor_routes(app) -> list[tuple[str, str]]:
    """(method, path) of every /v1 route that takes `actor`."""
    v1 = next(r for r in app.routes if getattr(r, "path", None) == "/v1").app

    def flat(routes):
        for r in routes:
            if isinstance(r, APIRoute):
                yield r
            elif hasattr(r, "original_router"):          # an included router (none has a prefix: v1.build)
                yield from flat(r.original_router.routes)

    def takes(dep) -> bool:
        return any(d.call is conversations.actor or takes(d) for d in dep.dependencies)
    return sorted({(m, "/v1" + r.path) for r in flat(v1.routes) if takes(r.dependant) for m in r.methods})


def board(env) -> dict:
    """seeded's thread, decision, run and task, a DM of James's with scene, and a file."""
    c, james = env["client"], env["james"]
    s = seeded(env)
    s["dm"] = c.post(f"{BASE}/dms", json={"with": ["scene"]}, headers=james).json()
    s["private"] = c.post(f"{BASE}/channels/{s['dm']['id']}/threads", json={"title": "Just us", "text": "between us"},
                          headers=james).json()
    up = upload(c, james, png())
    s["file"] = c.post(f"{BASE}/files", json={"name": "loft.png", "renditions": [{"sha256": up["sha256"], "name":
                                                                                   "loft.png"}]}, headers=james).json()
    return s


def steady(answer) -> str:
    """An answer without what moves with the clock (who's in a thread `until` when)."""
    return re.sub(r'"until": "[^"]*"', '"until": …', json.dumps(answer, sort_keys=True))


def test_a_node_reads_what_an_agent_reads(env):
    c, james, mac = env["client"], env["james"], env["mac"]
    agent = make_token(env["data"], "bystander", "member", "agent")      # in no DM, mentioned nowhere
    start = c.get(f"{BASE}/events", headers=james).json()["next"]
    s = board(env)
    thread = s["thread"]["id"]
    for route in ("channels", f"channels/{general(c, james)}/threads", f"threads/{thread}", f"threads/{thread}/posts",
                  f"posts/{s['asked']['id']}", f"runs/run_{s['run']}", f"runs/run_{s['run']}/activity", "runs",
                  "items", f"items/{s['task']['ref']}", "projects", "agents", "files", f"files/{s['file']['id']}",
                  f"events?after={start}"):
        mine, theirs = c.get(f"{BASE}/{route}", headers=mac), c.get(f"{BASE}/{route}", headers=agent)
        assert mine.status_code == theirs.status_code and (mine.status_code == 200 or "files/" in route), \
            (route, mine.text)
        assert steady(mine.json()) == steady(theirs.json()), route
    events = c.get(f"{BASE}/events", params={"after": start}, headers=mac).json()["items"]
    assert any(e.get("post", {}).get("id") == s["asked"]["id"] for e in events)
    # James's Needs you and DMs aren't the node's: its own Needs you is empty, and his DM no such thing to it
    assert [x["post"]["id"] for x in c.get(f"{BASE}/needs-you", headers=james).json()] == [s["asked"]["id"]]
    assert c.get(f"{BASE}/needs-you", headers=mac).json() == []
    assert s["dm"]["id"] not in {ch["id"] for ch in c.get(f"{BASE}/channels", headers=mac).json()}
    for route in (f"channels/{s['dm']['id']}/threads", f"threads/{s['private']['id']}",
                  f"threads/{s['private']['id']}/posts", f"posts/{s['private']['id']}"):
        assert c.get(f"{BASE}/{route}", headers=mac).status_code == 404, route
    assert not [e for e in events if s["private"]["id"] in str(e)]


def test_a_node_writes_nothing_with_any_get(env, written):
    """Every GET behind `actor`, as a node: none writes a row anywhere (read marks, presence, seen stamps, inbox
    cursors). A new GET route fails here until its path's names have a value below, so none is left out."""
    c, mac = env["client"], env["mac"]
    s = board(env)
    ids = {"ws": "ws_1", "handle": "scene", "run": f"run_{s['run']}", "ch": general(c, env["james"]),
           "thr": s["thread"]["id"], "post": s["asked"]["id"], "file": s["file"]["id"], "item": s["task"]["ref"],
           "key": "MB", "name": "OPENAI_API_KEY", "sign_in": "sgn_1"}
    queries = {"/v1/workspaces/{ws}/search": "?q=relight", "/v1/workspaces/{ws}/search/ranked": "?q=relight",
               "/v1/workspaces/{ws}/recall": "?q=relight", "/v1/workspaces/{ws}/events": "?after=evt_0"}
    gets = [path for method, path in actor_routes(env["app"]) if method == "GET"]
    assert len(gets) >= 49
    assert c.get(f"{BASE}/channels", headers=mac).status_code == 200    # its token's last use, stamped now
    written.clear()
    for path in gets:
        url = re.sub(r"\{(\w+)\}", lambda m: ids[m[1]], path) + queries.get(path, "")
        r = c.get(url, headers=mac)
        assert r.status_code < 500 and (r.status_code != 403 or r.json()["error"] != REFUSED), (url, r.text)
        assert [x for x in written if not NOT_A_READERS.match(x)] == [], url
    # (the same GETs as an agent do write: the check sees writes)
    c.post(f"/v1/workspaces/ws_1/threads/{s['thread']['id']}/read", json={}, headers=env["scene"])
    assert written


def test_a_node_still_writes_nothing_on_v1(env, written):
    """Every POST, PUT, PATCH and DELETE behind `actor` refuses a node's token, as before MB-549, before it reads
    the body."""
    c, mac = env["client"], env["mac"]
    s = board(env)
    ids = {"ws": "ws_1", "thr": s["thread"]["id"], "post": s["asked"]["id"], "ch": general(c, env["james"])}
    writes = [(m, p) for m, p in actor_routes(env["app"]) if m != "GET"]
    assert {m for m, _ in writes} >= {"POST", "PUT", "PATCH", "DELETE"} and len(writes) >= 70
    assert c.get(f"{BASE}/channels", headers=mac).status_code == 200    # its token's last use, stamped now
    written.clear()
    for method, path in writes:
        url = re.sub(r"\{(\w+)\}", lambda m: ids.get(m[1], "x_1"), path)
        r = c.request(method, url, headers=mac, json={})
        assert (r.status_code, r.json().get("error")) == (403, REFUSED), (method, url, r.text)
    assert written == []
