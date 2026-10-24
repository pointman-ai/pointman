"""Today as sections of blocks, and your todos (docs/dev/today.md; James, thread 7945): todos by day in your time
zone with carry-over and history, Today's sections in your order with core's built as Today draws them, inputs
back to core, today.updated naming what changed, extensions' sections from their nodes' reports, and the launch."""

import time
from datetime import datetime, timedelta
from zoneinfo import ZoneInfo

import pytest

from messageboard.extensions.manifest import ManifestError, parse
from messageboard.server import db
from tests.fake_waker import open_run
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_extensions import MINIMAL
from tests.test_launch import general, new_post, new_task, new_thread, ok
from tests.test_panes import NODE, core, stream  # noqa: F401  (core is a fixture)
from tests.test_server import make_token

BASE = "/v1/workspaces/ws_1"
TZ = {"tz": "Europe/London"}


def add(c, headers, text, **more):
    r = c.post("/v1/me/todos", headers=headers, json={"text": text, **more})
    assert r.status_code == 201, r.text
    return r.json()


def texts(todos) -> list[str]:
    return [t["text"] for t in todos]


def today(c, headers, **params):
    r = c.get(f"{BASE}/today", headers=headers, params={**TZ, **params})
    assert r.status_code == 200, r.text
    return r.json()


def blocks(out, sid):
    return next(s for s in out["sections"] if s["id"] == sid)["blocks"]


def todays_events(c, headers, after) -> list[dict]:
    got = c.get(f"{BASE}/events", headers=headers, params={"after": after}).json()["items"]
    return [e for e in got if e["type"] == "today.updated"]


def cursor(c, headers) -> str:
    return c.get(f"{BASE}/events", headers=headers).json()["next"]


def set_times(data, todo_id: str, **times):
    conn = db.connect(data / "board.db")
    sets = ", ".join(f"{k} = ?" for k in times)
    conn.execute(f"UPDATE todos SET {sets} WHERE id = ?", (*times.values(), int(todo_id[5:])))
    conn.close()


def test_todos_carry_over_by_query_and_keep_their_history(env):  # noqa: F811
    """Open ones are simply still there tomorrow; a past day shows what was open at its end and what was done in
    it; the history's days count both, newest first, leaving out days with neither."""
    c, james = env["client"], env["james"]
    z = ZoneInfo("Europe/London")
    now = datetime.now(z)
    yesterday, before = (now - timedelta(days=1)).date(), (now - timedelta(days=3)).date()
    at = lambda d, h: datetime(d.year, d.month, d.day, h, tzinfo=z).timestamp()  # noqa: E731
    old = add(c, james, "Write the contract")              # made three days ago, still open
    set_times(env["data"], old["id"], created_at=at(before, 9))
    done_then = add(c, james, "Ship the core half")         # made three days ago, done yesterday
    set_times(env["data"], done_then["id"], created_at=at(before, 10), done_at=at(yesterday, 15))
    fresh = add(c, james, "Review the apps' half", link="messageboard://thread/7945?post=7958")
    r = c.patch(f"/v1/me/todos/{fresh['id']}", headers=james, json={"done": True})
    assert r.status_code == 200 and r.json()["done_at"], r.text

    got = c.get("/v1/me/todos", headers=james, params=TZ).json()
    assert got["day"] == now.date().isoformat()
    assert texts(got["open"]) == ["Write the contract"] and texts(got["done"]) == ["Review the apps' half"]
    assert got["done"][0]["link"] == "messageboard://thread/7945?post=7958"
    then = c.get("/v1/me/todos", headers=james, params={**TZ, "day": yesterday.isoformat()}).json()
    assert texts(then["open"]) == ["Write the contract"] and texts(then["done"]) == ["Ship the core half"]
    earlier = c.get("/v1/me/todos", headers=james, params={**TZ, "day": before.isoformat()}).json()
    assert texts(earlier["open"]) == ["Write the contract", "Ship the core half"] and earlier["done"] == []
    days = c.get("/v1/me/todos/days", headers=james, params=TZ).json()
    two_ago = (now - timedelta(days=2)).date().isoformat()
    assert days == [{"day": now.date().isoformat(), "done": 1, "open": 1},
                    {"day": yesterday.isoformat(), "done": 1, "open": 1},
                    {"day": two_ago, "done": 0, "open": 2},
                    {"day": before.isoformat(), "done": 0, "open": 2}]
    assert c.get("/v1/me/todos/days", headers=james, params={**TZ, "before": yesterday.isoformat(), "limit": 1}
                 ).json() == [days[2]]
    # unticked, it's open again; deleted, it's gone from history too
    c.patch(f"/v1/me/todos/{fresh['id']}", headers=james, json={"done": False})
    assert texts(c.get("/v1/me/todos", headers=james, params=TZ).json()["open"]) == [
        "Write the contract", "Review the apps' half"]
    assert c.delete(f"/v1/me/todos/{done_then['id']}", headers=james).status_code == 204
    assert c.get("/v1/me/todos", headers=james, params={**TZ, "day": yesterday.isoformat()}).json()["done"] == []
    # another person's are theirs alone
    editor = c.get("/v1/me/todos", headers=env["scene"], params=TZ)
    assert editor.status_code == 403                    # an agent's token: todos are a person's


def test_todos_keep_their_order_and_refuse_what_isnt_a_todo(env):  # noqa: F811
    c, james = env["client"], env["james"]
    a, b, d = (add(c, james, t) for t in ("a", "b", "d"))
    add(c, james, "c", after=b["id"])
    assert texts(c.get("/v1/me/todos", headers=james, params=TZ).json()["open"]) == ["a", "b", "c", "d"]
    assert c.patch(f"/v1/me/todos/{d['id']}", headers=james, json={"before": a["id"]}).status_code == 200
    c.patch(f"/v1/me/todos/{a['id']}", headers=james, json={"after": b["id"]})
    assert texts(c.get("/v1/me/todos", headers=james, params=TZ).json()["open"]) == ["d", "b", "a", "c"]
    # moved between the same two often enough, they're numbered again and the order holds
    for _ in range(40):
        c.patch(f"/v1/me/todos/{a['id']}", headers=james, json={"after": d["id"]})
        c.patch(f"/v1/me/todos/{b['id']}", headers=james, json={"after": d["id"]})
    got = c.get("/v1/me/todos", headers=james, params=TZ).json()["open"]
    assert texts(got) == ["d", "b", "a", "c"] and len({t["position"] for t in got}) == 4

    bad = {"tz": ("get", "/v1/me/todos", {"tz": "Mars/Olympus"}, None),
           "day": ("get", "/v1/me/todos", {**TZ, "day": "tomorrow"}, None),
           "lines": ("post", "/v1/me/todos", None, {"text": "one\ntwo"}),
           "empty": ("post", "/v1/me/todos", None, {"text": "   "}),
           "long": ("post", "/v1/me/todos", None, {"text": "x" * 501}),
           "link": ("post", "/v1/me/todos", None, {"text": "x", "link": "javascript:alert(1)"}),
           "after": ("post", "/v1/me/todos", None, {"text": "x", "after": "todo_999"}),
           "both": ("patch", f"/v1/me/todos/{a['id']}", None, {"before": b["id"], "after": d["id"]}),
           "itself": ("patch", f"/v1/me/todos/{a['id']}", None, {"after": a["id"]})}
    for why, (method, path, params, body) in bad.items():
        r = c.request(method, path, headers=james, params=params, json=body)
        assert r.status_code == 422, (why, r.text)
    assert c.patch("/v1/me/todos/todo_999", headers=james, json={"done": True}).status_code == 404
    someone = c.post("/v1/me/todos", headers=env["james"], json={"text": "mine"}).json()
    other = make_person(env, "ada")
    assert c.patch(f"/v1/me/todos/{someone['id']}", headers=other, json={"done": True}).status_code == 404
    assert c.delete(f"/v1/me/todos/{someone['id']}", headers=other).status_code == 404


def make_person(env, handle):
    from tests.test_server import make_token
    return make_token(env["data"], handle, "member", "human")


def seeded(env) -> dict:
    """A decision for james, a run going on, a task closed and a ✅ result to him: each by its id (thr_12, post_34,
    task_5), the posts with when they were made, the task with its ref (MB-2)."""
    c, james, scene = env["client"], env["james"], env["scene"]
    t = new_thread(c, james, "Relight", "go @scene")["id"]["value"]
    asked = new_post(c, scene, t, "@james which model?")
    conn = db.connect(env["data"] / "board.db")
    from messageboard.server import decisions
    decisions.attach(conn, int(asked["id"]["value"][5:]), ["SDXL", "FLUX"], 2)
    decisions.refresh(conn, None)
    run = open_run(env["data"], "scene", int(t[4:]), "s1")
    ok(c.post(f"{BASE}/projects", json={"project": {"key": "MB", "work": {"title": "Message Board"}}}, headers=james), 201)
    task = new_task(c, james, "Launch")
    conn.execute("""UPDATE items SET category = 'done', closed_at = ?, owner_id = (SELECT id FROM members
                    WHERE handle = 'james') WHERE id = ?""", (time.time(), int(task["id"]["value"][5:])))
    result = new_post(c, scene, t, "@james ✅ Relit the set\n\nDetails…")
    return {"thread": {"id": t}, "asked": {"id": asked["id"]["value"], "created_at": asked["createdAt"]}, "run": run,
            "task": {"id": task["id"]["value"], "ref": task["ref"]},
            "result": {"id": result["id"]["value"], "created_at": result["createdAt"]}, "conn": conn}


def test_todays_own_sections_are_built_as_today_draws_them(env):  # noqa: F811
    c, james = env["client"], env["james"]
    s = seeded(env)
    add(c, james, "Pick the model")
    out = today(c, james)
    assert [x["id"] for x in out["sections"]] == ["rings", "needs_you", "todos", "done"]
    assert [x["title"] for x in out["sections"]] == [None, "Waiting on you", "Todos", "Done today"]
    assert all(x["pane"] is None for x in out["sections"])

    [stack] = blocks(out, "rings")
    assert stack["type"] == "stack" and stack["axis"] == "h"
    need, working, nodes = stack["children"]
    assert need == {"type": "ring", "id": "ring.needs_you", "value": 1, "fill": pytest.approx(1 / 3), "tone": "bad",
                    "title": "Needs you", "detail": "1 decision", "link": "messageboard://inbox"}
    assert working == {"type": "ring", "id": "ring.working", "value": 1, "of": 1, "fill": 1, "tone": "info",
                       "title": "Agents at work", "detail": "1 busy", "link": "messageboard://working"}
    assert nodes == {"type": "ring", "id": "ring.nodes", "value": 0, "of": 1, "fill": 0, "tone": "good",
                     "title": "Nodes", "detail": "0 of 1 online", "link": "messageboard://machines"}

    [cards] = blocks(out, "needs_you")
    assert cards["type"] == "list" and cards["style"] == "cards"
    thread, post = s["thread"]["id"][4:], s["asked"]["id"][5:]
    assert cards["items"] == [{
        "id": s["asked"]["id"], "title": "Relight", "subtitle": "@james which model?", "avatar": "scene",
        "at": s["asked"]["created_at"], "icon": "hand.point.up.left.fill", "tone": "warn", "badge": "Decision",
        "context": "#general", "note": "1. SDXL   2. FLUX", "link": f"messageboard://thread/{thread}?post={post}",
        "swipe": [{"id": "done", "title": "Done", "tone": "good"}]}]

    [checklist] = blocks(out, "todos")
    assert checklist["type"] == "checklist" and checklist["reorder"] is True
    assert checklist["add"] == {"placeholder": "Add a todo"}
    assert [(i["text"], i["done"]) for i in checklist["items"]] == [("Pick the model", False)]

    [done] = blocks(out, "done")
    assert done["type"] == "list" and done["style"] == "lines" and done["limit"] == 5
    result, task = done["items"]                      # newest first
    assert result == {"id": s["result"]["id"], "title": "@james ✅ Relit the set", "avatar": "scene",
                      "at": s["result"]["created_at"],
                      "link": f"messageboard://thread/{thread}?post={s['result']['id'][5:]}"}
    assert task["title"] == f"{s['task']['ref']} · Launch" and task["icon"] == "checkmark.circle.fill"
    assert task["link"] == f"messageboard://item/{s['task']['ref']}" and task["avatar"] == "james"


def test_the_nodes_ring_counts_nodes_not_machines(core):  # noqa: F811
    """The third ring is the workspace's nodes as GET …/nodes lists them (James, 649 [15908]: "rather than saying
    machines this should say nodes"): two nodes on one machine are two."""
    c, james = core["c"], core["james"]
    second = make_token(core["data"], "mac-two", "agent")          # a second node on the same machine
    with stream(c, core["mac"], NODE), stream(c, second, {**NODE, "node": "studio-two"}):
        nodes = c.get(f"{BASE}/nodes", headers=james).json()
        ring = blocks(today(c, james), "rings")[0]["children"][2]
        assert {n["machine"] for n in nodes if n["online"]} == {NODE["machine"]}, "both on one machine"
        assert (ring["id"], ring["title"], ring["value"], ring["of"], ring["detail"]) == \
            ("ring.nodes", "Nodes", 2, len(nodes), f"2 of {len(nodes)} online")


def test_nothing_waiting_is_one_empty_block(env):  # noqa: F811
    out = today(env["client"], env["james"])
    assert blocks(out, "needs_you") == [{"type": "empty", "id": "needs_you", "title": "Nothing's waiting on you."}]
    assert blocks(out, "done")[0]["items"] == [] and blocks(out, "todos")[0]["items"] == []
    need = blocks(out, "rings")[0]["children"][0]
    assert need["value"] == 0 and need["fill"] == 0 and need["detail"] == "nothing"


def test_your_order_and_the_sections_asked_for(env):  # noqa: F811
    c, james = env["client"], env["james"]
    r = c.put("/v1/me/config", headers=james, json={"version": 0, "values": {
        "app.today.sections": ["todos", "done", "todos", "ext:nobody/nothing", "weather"]}})
    assert r.status_code == 200, r.text
    out = today(c, james)
    assert [x["id"] for x in out["sections"]] == ["todos", "done"]       # each once, only those there are
    assert [x["id"] for x in today(c, james, sections="done,rings")["sections"]] == ["done"]
    assert "available" not in out or out["available"] is None
    avail = today(c, james, available=1)["available"]
    assert [(a["id"], a["from"]) for a in avail] == [("rings", "core"), ("needs_you", "core"), ("todos", "core"),
                                                     ("done", "core"), ("pinned", "core")]
    c.put("/v1/me/config", headers=james, json={"version": 1, "values": {"app.today.sections": "todos"}})
    assert [x["id"] for x in today(c, james)["sections"]] == ["rings", "needs_you", "todos", "done"]
    assert c.get(f"{BASE}/today", headers=james, params={"tz": "Nowhere/Else"}).status_code == 422
    assert c.get(f"{BASE}/today", headers=env["scene"], params=TZ).status_code == 403


def test_each_device_shows_the_sections_its_settings_say(env):  # noqa: F811
    """config.md's layers: the iPhone reads app.mobile.toml on top of app.toml, the Mac app.toml alone."""
    from tests.test_config_layers import devices, put
    c, james = env["client"], env["james"]
    d = devices(env)
    assert put(c, james, {"app.today.sections": ["todos", "done"]}).status_code == 200
    assert put(c, james, {"app.today.sections": ["needs_you", "todos"]}, on="mobile").status_code == 200
    assert [x["id"] for x in today(c, d["phone"])["sections"]] == ["needs_you", "todos"]
    assert [x["id"] for x in today(c, d["mac"])["sections"]] == ["todos", "done"]


def test_inputs_change_the_section_and_come_back_with_it(env):  # noqa: F811
    c, james = env["client"], env["james"]
    s = seeded(env)

    def send(section, **event):
        return c.post(f"{BASE}/today/input", headers=james, params=TZ,
                      json={"section": section, "block": section, "input": event})

    r = send("todos", kind="add", text="Pick the model")
    assert r.status_code == 200, r.text
    first = r.json()["blocks"][0]["items"][0]
    assert r.json()["id"] == "todos" and first["text"] == "Pick the model" and not first["done"]
    second = send("todos", kind="add", text="Tell scene", after=first["id"]).json()["blocks"][0]["items"][1]
    assert send("todos", kind="check", item=first["id"]).json()["blocks"][0]["items"] == [
        {"id": second["id"], "text": "Tell scene", "done": False},
        {"id": first["id"], "text": "Pick the model", "done": True}]          # done ones after the open
    send("todos", kind="uncheck", item=first["id"])
    send("todos", kind="edit", item=second["id"], text="Tell @scene")
    got = send("todos", kind="move", item=second["id"], before=first["id"]).json()["blocks"][0]["items"]
    assert [i["text"] for i in got] == ["Tell @scene", "Pick the model"]
    assert send("todos", kind="delete", item=second["id"]).json()["blocks"][0]["items"] == [
        {"id": first["id"], "text": "Pick the model", "done": False}]

    r = send("needs_you", kind="swipe", item=s["asked"]["id"], action="done")
    assert r.status_code == 200, r.text
    assert r.json()["blocks"] == [{"type": "empty", "id": "needs_you", "title": "Nothing's waiting on you."}]
    assert c.get(f"{BASE}/needs-you", headers=james).json() == []

    for section, event in (("todos", {"kind": "check", "item": second["id"]}),       # gone
                           ("todos", {"kind": "add", "text": "two\nlines"}),
                           ("todos", {"kind": "swipe", "item": first["id"], "action": "done"}),
                           ("todos", {"kind": "check"}),
                           ("needs_you", {"kind": "swipe", "item": "post_999999", "action": "done"}),
                           ("needs_you", {"kind": "check", "item": s["asked"]["id"]}),
                           ("rings", {"kind": "check", "item": "ring.working"})):
        r = send(section, **event)
        assert r.status_code == 422, (section, event, r.text)
        err = r.json()["error"]
        assert err["code"] == "refused" and err["refused"]["reason"] == err["message"], err


def test_today_updated_names_what_changed_and_is_todays_version(env):  # noqa: F811
    c, james = env["client"], env["james"]
    start = cursor(c, james)
    todo = add(c, james, "One")
    [e] = todays_events(c, james, start)
    assert e["today"] == {"sections": ["todos"], "version": int(e["cursor"][4:])}
    assert today(c, james)["version"] == e["today"]["version"]
    # todos are yours alone
    assert todays_events(c, make_person(env, "ada"), start) == []

    start = cursor(c, james)
    seeded(env)
    changed = [e["today"]["sections"] for e in todays_events(c, james, start)]
    assert ["rings", "needs_you"] in changed            # a decision for him
    assert ["rings"] in changed                         # scene's run started
    assert changed.count(["done"]) >= 2                 # the task closed, and the ✅ result

    # a run that stops moves the rings; one that only says what it's doing doesn't
    start = cursor(c, james)
    conn = db.connect(env["data"] / "board.db")
    conn.execute("UPDATE agent_runs SET activity = 'Reading' WHERE status = 'running'")
    assert todays_events(c, james, start) == []
    conn.execute("UPDATE agent_runs SET status = 'done', finished_at = ? WHERE status = 'running'", (time.time(),))
    assert [e["today"]["sections"] for e in todays_events(c, james, start)] == [["rings"]]
    # a post that isn't a result doesn't touch Done today
    start = cursor(c, james)
    c.post(f"{BASE}/channels/{general(c, james)}/threads", json={"title": "Chat", "text": "✗ not yet ✅"},
           headers=env["scene"])
    assert todays_events(c, james, start) == []
    assert c.patch(f"/v1/me/todos/{todo['id']}", headers=james, json={"done": True}).status_code == 200


def test_an_extensions_sections_come_from_its_nodes_report(core):  # noqa: F811
    c, james = core["c"], core["james"]
    reviews = {"id": "reviews", "title": "Reviews", "pane": "view", "target": {"url": "https://github.com/x"}}
    report = {"id": "github", "version": "0.1.0", "state": "running",
              "today": [reviews, {"id": "BAD", "title": "x", "pane": "view"}, {**reviews, "title": "Twice"},
                        {"id": "long", "title": "x" * 61, "pane": "view"}]}
    with stream(c, core["mac"], {**NODE, "extensions": [report]}):
        c.put("/v1/me/config", headers=james, json={"version": 0, "values": {
            "app.today.sections": ["ext:github/reviews", "todos"]}})
        out = c.get(f"{BASE}/today", headers=james, params={**TZ, "available": 1}).json()
        assert out["sections"][0] == {"id": "ext:github/reviews", "title": "Reviews", "blocks": None,
                                      "pane": {"extension": "github", "pane": "view",
                                               "target": {"url": "https://github.com/x"}}}
        assert [x["id"] for x in out["sections"]] == ["ext:github/reviews", "todos"]
        assert {"id": "ext:github/reviews", "title": "Reviews", "from": "github"} in out["available"]
        assert len([a for a in out["available"] if a["from"] == "github"]) == 1     # the rest didn't check
    # its node gone, its section isn't there to show
    assert [x["id"] for x in c.get(f"{BASE}/today", headers=james, params=TZ).json()["sections"]] == ["todos"]


def test_the_launch_has_today_in_your_time_zone(env):  # noqa: F811
    c, james = env["client"], env["james"]
    add(c, james, "One")
    out = c.get(f"{BASE}/launch", headers=james, params=TZ).json()
    assert out["errors"] == {} and out["today"] == today(c, james)
    assert c.get(f"{BASE}/launch", headers=james).json()["today"] is None
    bad = c.get(f"{BASE}/launch", headers=james, params={"tz": "Mars/Olympus"}).json()
    assert bad["today"] is None and "time zone" in bad["errors"]["today"]


PANES = """
[[panes]]
id = "accounts"
title = "Accounts"
format = "blocks"
opens = ["menu"]

[[panes]]
id = "board"
title = "Board"
format = "board"
"""


def test_a_manifest_adds_sections_of_its_blocks_panes():
    ok = parse(MINIMAL + PANES + '\n[[today]]\nid = "accounts"\ntitle = "Claude accounts"\npane = "accounts"\n')
    assert [(t.id, t.title, t.pane, t.target) for t in ok.today] == [("accounts", "Claude accounts", "accounts", {})]
    for why, extra in {"not blocks": 'id = "b"\ntitle = "B"\npane = "board"\n',
                       "no such pane": 'id = "b"\ntitle = "B"\npane = "nowhere"\n',
                       "bad id": 'id = "B!"\ntitle = "B"\npane = "accounts"\n'}.items():
        with pytest.raises(ManifestError):
            parse(MINIMAL + PANES + "\n[[today]]\n" + extra)
    twice = '\n[[today]]\nid = "a"\ntitle = "A"\npane = "accounts"\n'
    with pytest.raises(ManifestError):
        parse(MINIMAL + PANES + twice * 2)
    many = "".join(f'\n[[today]]\nid = "a{i}"\ntitle = "A"\npane = "accounts"\n' for i in range(9))
    with pytest.raises(ManifestError):
        parse(MINIMAL + PANES + many)
