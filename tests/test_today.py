"""Today as sections of blocks, and your todos (docs/dev/today.md; James, thread 7945): todos by day in your time
zone with carry-over and history, Today's sections in your order with core's built as Today draws them, inputs
back to core, today.updated naming what changed, extensions' sections from their nodes' reports, and the launch."""

import time
from datetime import datetime, timedelta
from zoneinfo import ZoneInfo

import pytest

from messageboard.extensions.manifest import ManifestError, parse
from messageboard.server import db
from tests.fake_waker import channel, open_run
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_extensions import MINIMAL
from tests.test_panes import NODE, core, stream  # noqa: F401  (core is a fixture)
from tests.test_server import make_token
from tests.test_typed_conversations import ok

BASE = "/v1/workspaces/ws_1"
TZ = {"tz": "Europe/London"}
pytestmark = pytest.mark.both_cores


def new_task(c, headers, title: str, project: str = "MB") -> dict:
    body = {"project": {"name": project}, "task": {"work": {"title": title}}}
    return ok(c.post(f"{BASE}/tasks", json=body, headers=headers), 201)["task"]


def say(c, who, ch: int, *words) -> dict:
    """A post in channel `ch`, through CreatePost: the Post."""
    return ok(c.post(f"{BASE}/posts", headers=who, json={
        "channel": {"id": f"ch_{ch}"}, "blocks": [{"text": {"markdown": w}} for w in words]}), 201)["post"]


def add(c, headers, text, link=None, **more):
    todo = {"text": text, **({"link": link} if link else {})}
    return ok(c.post("/v1/me/todos", headers=headers, json={"todo": todo, **more}), 201)["todo"]


def texts(todos) -> list[str]:
    return [t["text"] for t in todos]


def todos(c, headers, **params) -> dict:
    return ok(c.get("/v1/me/todos", headers=headers, params={**TZ, **params}))


def ymd(d) -> dict:
    return {"year": d.year, "month": d.month, "day": d.day}


def today(c, headers, **params):
    return ok(c.get(f"{BASE}/today", headers=headers, params={**TZ, **params}))


def heartbeat(c, *nodes):
    """Each node heard over HTTP too, as a real one is every 30 s: the Rust core counts a node on the stream only while
    its heartbeat is fresh (rust-core.md)."""
    for node in nodes:
        assert c.post("/api/agent/heartbeat", json={"info": {"hostname": NODE["machine"]}}, headers=node).status_code == 200


def blocks(out, sid):
    return next(s for s in out["today"]["sections"] if s["id"] == sid)["blocks"]


def todays_events(c, headers, after) -> list[dict]:
    got = ok(c.get(f"{BASE}/events", headers=headers, params={"after": after}))
    return [e for e in got.get("events", []) if "todayUpdated" in e]


def cursor(c, headers) -> str:
    return ok(c.get(f"{BASE}/events", headers=headers))["next"]["id"]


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
    fresh = add(c, james, "Review the apps' half", link="pointman://channel/7945?post=7958")
    r = c.patch(f"/v1/me/todos/{fresh['id']}", headers=james, json={"done": True})
    assert r.status_code == 200 and r.json()["todo"]["doneAt"], r.text

    got = todos(c, james)
    assert got["day"] == ymd(now.date())
    assert texts(got["open"]) == ["Write the contract"] and texts(got["done"]) == ["Review the apps' half"]
    assert got["done"][0]["link"] == "pointman://channel/7945?post=7958"
    then = todos(c, james, day=yesterday.isoformat())
    assert texts(then["open"]) == ["Write the contract"] and texts(then["done"]) == ["Ship the core half"]
    earlier = todos(c, james, day=before.isoformat())
    assert texts(earlier["open"]) == ["Write the contract", "Ship the core half"] and "done" not in earlier
    days = ok(c.get("/v1/me/todoDays", headers=james, params=TZ))["todoDays"]
    two_ago = (now - timedelta(days=2)).date()
    assert [(d["day"], d.get("done", 0), d.get("open", 0)) for d in days] == [
        (ymd(now.date()), 1, 1), (ymd(yesterday), 1, 1), (ymd(two_ago), 0, 2), (ymd(before), 0, 2)]
    assert ok(c.get("/v1/me/todoDays", headers=james, params={**TZ, "after": yesterday.isoformat(), "limit": 1})
              )["todoDays"] == [days[2]]
    # unticked, it's open again; deleted, it's gone from history too
    c.patch(f"/v1/me/todos/{fresh['id']}", headers=james, json={"done": False})
    assert texts(todos(c, james)["open"]) == ["Write the contract", "Review the apps' half"]
    assert c.delete(f"/v1/me/todos/{done_then['id']}", headers=james).status_code == 200
    assert "done" not in todos(c, james, day=yesterday.isoformat())
    # another person's are theirs alone
    editor = c.get("/v1/me/todos", headers=env["scene"], params=TZ)
    assert editor.status_code == 403                    # an agent's token: todos are a person's


def test_todos_keep_their_order_and_refuse_what_isnt_a_todo(env):  # noqa: F811
    c, james = env["client"], env["james"]
    a, b, d = (add(c, james, t) for t in ("a", "b", "d"))
    add(c, james, "c", after={"id": b["id"]})
    assert texts(todos(c, james)["open"]) == ["a", "b", "c", "d"]
    assert c.patch(f"/v1/me/todos/{d['id']}", headers=james, json={"before": {"id": a["id"]}}).status_code == 200
    c.patch(f"/v1/me/todos/{a['id']}", headers=james, json={"after": {"id": b["id"]}})
    assert texts(todos(c, james)["open"]) == ["d", "b", "a", "c"]
    # moved between the same two often enough, they're numbered again and the order holds
    for _ in range(40):
        c.patch(f"/v1/me/todos/{a['id']}", headers=james, json={"after": {"id": d["id"]}})
        c.patch(f"/v1/me/todos/{b['id']}", headers=james, json={"after": {"id": d["id"]}})
    got = todos(c, james)["open"]
    assert texts(got) == ["d", "b", "a", "c"] and len({t.get("position", 0) for t in got}) == 4

    item = f"/v1/me/todos/{a['id']}"
    bad = {"tz": ("get", "/v1/me/todos", {"tz": "Mars/Olympus"}, None, 422),
           "day": ("get", "/v1/me/todos", {**TZ, "day": "tomorrow"}, None, 400),
           "lines": ("post", "/v1/me/todos", None, {"todo": {"text": "one\ntwo"}}, 422),
           "empty": ("post", "/v1/me/todos", None, {"todo": {"text": "   "}}, 422),
           "long": ("post", "/v1/me/todos", None, {"todo": {"text": "x" * 501}}, 422),
           "link": ("post", "/v1/me/todos", None, {"todo": {"text": "x", "link": "javascript:alert(1)"}}, 422),
           "after": ("post", "/v1/me/todos", None, {"todo": {"text": "x"}, "after": {"id": "todo_999"}}, 422),
           "both": ("patch", item, None, {"before": {"id": b["id"]}, "after": {"id": d["id"]}}, 422),
           "itself": ("patch", item, None, {"after": {"id": a["id"]}}, 422)}
    for why, (method, path, params, body, status) in bad.items():
        r = c.request(method, path, headers=james, params=params, json=body)
        assert r.status_code == status, (why, r.text)
    assert c.patch("/v1/me/todos/todo_999", headers=james, json={"done": True}).status_code == 404
    someone = add(c, env["james"], "mine")["id"]
    other = make_person(env, "ada")
    assert c.patch(f"/v1/me/todos/{someone}", headers=other, json={"done": True}).status_code == 404
    assert c.delete(f"/v1/me/todos/{someone}", headers=other).status_code == 404


def make_person(env, handle):
    from tests.test_server import make_token
    return make_token(env["data"], handle, "member", "human")


def seeded(env) -> dict:
    """A decision for james, a run going on, a task closed and a ✅ result to him: the channel by its number, the
    rest by their ids (post_34, task_5), the posts with when they were made, the task with its ref (MB-2)."""
    c, james, scene = env["client"], env["james"], env["scene"]
    ch = channel(env["data"], "Relight", "james")
    first = say(c, james, ch, "go @scene")
    asked = say(c, scene, ch, "@james which model?")
    conn = db.connect(env["data"] / "board.db")
    from messageboard.server import decisions
    decisions.attach(conn, int(asked["id"][5:]), ["SDXL", "FLUX"], 2)
    decisions.refresh(conn, None)
    run = open_run(env["data"], "scene", int(first["id"][5:]), "s1")
    ok(c.post(f"{BASE}/projects", json={"project": {"key": "MB", "work": {"title": "Message Board"}}}, headers=james), 201)
    task = new_task(c, james, "Launch")
    conn.execute("""UPDATE items SET category = 'done', closed_at = ?, owner_id = (SELECT id FROM members
                    WHERE handle = 'james') WHERE id = ?""", (time.time(), int(task["id"][5:])))
    result = say(c, scene, ch, "@james ✅ Relit the set\n\nDetails…")
    return {"channel": ch, "asked": {"id": asked["id"], "created_at": asked["createdAt"]}, "run": run,
            "task": {"id": task["id"], "ref": task["ref"]},
            "result": {"id": result["id"], "created_at": result["createdAt"]}, "conn": conn}


def test_todays_own_sections_are_built_as_today_draws_them(env):  # noqa: F811
    c, james = env["client"], env["james"]
    s = seeded(env)
    add(c, james, "Pick the model")
    out = today(c, james)
    assert [x["id"] for x in out["today"]["sections"]] == ["rings", "needs_you", "todos", "done"]
    assert [x.get("title") for x in out["today"]["sections"]] == [None, "Waiting on you", "Todos", "Done today"]
    assert all("pane" not in x for x in out["today"]["sections"])
    members = {m["handle"]: m["id"] for m in out["linked"]["members"]}

    [stack] = blocks(out, "rings")
    assert stack["name"] == "rings" and stack["layout"]["stack"]["horizontal"] is True
    need, asked, working, nodes = stack["layout"]["stack"]["children"]
    ring = {"columns": ["value", "detail"]}, {"y": {"field": "value", "type": "FIELD_TYPE_QUANTITATIVE"},
                                              "label": {"field": "detail", "type": "FIELD_TYPE_NOMINAL"}}
    assert need == {"name": "ring.needs_you", "chart": {
        "type": "TYPE_STAT", "title": "Needs you", "data": {**ring[0], "rows": [[1, "1 decision"]]}, "encoding": ring[1],
        "options": {"ring": True, "fill": pytest.approx(1 / 3)}, "tone": "TONE_BAD", "link": "messageboard://inbox"}}
    # what's been asked of him, beside it in orange (MB-849): nothing yet, as the ✅ result asks nothing
    assert asked == {"name": "ring.asked", "chart": {
        "type": "TYPE_STAT", "title": "Asked", "data": {**ring[0], "rows": [[0, "nothing"]]}, "encoding": ring[1],
        "options": {"ring": True, "fill": 0}, "tone": "TONE_WARN", "link": "messageboard://asked"}}
    assert working == {"name": "ring.working", "chart": {
        "type": "TYPE_STAT", "title": "Agents", "data": {**ring[0], "rows": [[1, "1 busy"]]},
        "encoding": ring[1], "options": {"ring": True, "max": 1}, "tone": "TONE_INFO", "link": "messageboard://working"}}
    assert nodes == {"name": "ring.nodes", "chart": {
        "type": "TYPE_STAT", "title": "Nodes", "data": {**ring[0], "rows": [[0, "0 of 1 online"]]},
        "encoding": ring[1], "options": {"ring": True, "max": 1}, "tone": "TONE_GOOD", "link": "messageboard://machines"}}

    [cards] = blocks(out, "needs_you")
    assert cards["name"] == "needs_you" and cards["list"]["style"] == "STYLE_CARDS"
    ch, post = s["channel"], s["asked"]["id"][5:]
    assert cards["list"]["items"] == [{          # titled with its channel's name, which says where it is
        "id": s["asked"]["id"], "title": "Relight", "subtitle": "@james which model?", "who": {"id": members["scene"], "name": "scene"},
        "at": s["asked"]["created_at"], "icon": "hand.point.up.left.fill", "tone": "TONE_BAD", "badge": "Decision",
        "note": "1. SDXL   2. FLUX", "link": f"pointman://channel/{ch}?post={post}",
        "swipe": [{"id": "done", "title": "Done", "tone": "TONE_GOOD"}]}]

    [checklist] = blocks(out, "todos")
    assert checklist["name"] == "todos" and checklist["input"]["checklist"]["reorder"] is True
    assert checklist["input"]["checklist"]["add"] is True
    assert checklist["input"]["checklist"]["placeholder"] == "Add a todo"
    assert [(i["text"], i.get("done", False)) for i in checklist["input"]["checklist"]["items"]] == \
        [("Pick the model", False)]

    [done] = blocks(out, "done")
    assert done["name"] == "done" and done["list"]["style"] == "STYLE_LINES" and done["list"]["limit"] == 5
    result, task = done["list"]["items"]              # newest first
    assert result == {"id": s["result"]["id"], "title": "@james ✅ Relit the set", "who": {"id": members["scene"], "name": "scene"},
                      "at": s["result"]["created_at"],
                      "link": f"pointman://channel/{ch}?post={s['result']['id'][5:]}"}
    assert task["title"] == f"{s['task']['ref']} · Launch" and task["icon"] == "checkmark.circle.fill"
    assert task["link"] == f"messageboard://item/{s['task']['ref']}" and task["who"] == {"id": members["james"], "name": "james"}


def test_the_nodes_ring_counts_nodes_not_machines(core):  # noqa: F811
    """The last ring is the workspace's nodes as ListNodes lists them (James, 649 [15908]: "rather than saying
    machines this should say nodes"): two nodes on one machine are two."""
    c, james = core["c"], core["james"]
    second = make_token(core["data"], "mac-two", "agent")          # a second node on the same machine
    with stream(c, core["mac"], NODE), stream(c, second, {**NODE, "node": "studio-two"}):
        heartbeat(c, core["mac"], second)
        nodes = ok(c.get(f"{BASE}/nodes", headers=james))["nodes"]
        ring = blocks(today(c, james), "rings")[0]["layout"]["stack"]["children"][3]
        assert {n["machine"]["name"] for n in nodes if n.get("online")} == {NODE["machine"]}, "both on one machine"
        assert (ring["name"], ring["chart"]["title"], ring["chart"]["data"]["rows"], ring["chart"]["options"]["max"]) == \
            ("ring.nodes", "Nodes", [[2, f"2 of {len(nodes)} online"]], len(nodes))


def test_nothing_waiting_is_one_empty_block(env):  # noqa: F811
    out = today(env["client"], env["james"])
    assert blocks(out, "needs_you") == [{"name": "needs_you", "empty": {"title": "Nothing's waiting on you."}}]
    assert "items" not in blocks(out, "done")[0]["list"] and "items" not in blocks(out, "todos")[0]["input"]["checklist"]
    need = blocks(out, "rings")[0]["layout"]["stack"]["children"][0]["chart"]
    assert need["data"]["rows"] == [[0, "nothing"]] and need["options"]["fill"] == 0


def test_your_order_and_the_sections_asked_for(env):  # noqa: F811
    c, james = env["client"], env["james"]
    r = c.patch("/v1/me/config", headers=james, json={"version": 0, "values": {
        "app.today.sections": ["todos", "done", "todos", "ext:nobody/nothing", "weather"]}})
    assert r.status_code == 200, r.text
    out = today(c, james)
    assert [x["id"] for x in out["today"]["sections"]] == ["todos", "done"]       # each once, only those there are
    assert [x["id"] for x in today(c, james, sections=["done", "rings"])["today"]["sections"]] == ["done"]
    assert "available" not in out
    avail = today(c, james, available="true")["available"]
    assert [(a["id"], a.get("extension")) for a in avail] == [("rings", None), ("needs_you", None), ("todos", None),
                                                             ("done", None), ("pinned", None)]
    c.patch("/v1/me/config", headers=james, json={"version": 1, "values": {"app.today.sections": "todos"}})
    assert [x["id"] for x in today(c, james)["today"]["sections"]] == ["rings", "needs_you", "todos", "done"]
    assert c.get(f"{BASE}/today", headers=james, params={"tz": "Nowhere/Else"}).status_code == 422
    assert c.get(f"{BASE}/today", headers=env["scene"], params=TZ).status_code == 403


def test_each_device_shows_the_sections_its_settings_say(env):  # noqa: F811
    """config.md's layers: the iPhone reads app.mobile.toml on top of app.toml, the Mac app.toml alone."""
    from tests.test_config_layers import devices, put
    c, james = env["client"], env["james"]
    d = devices(env)
    assert put(c, james, {"app.today.sections": ["todos", "done"]}).status_code == 200
    assert put(c, james, {"app.today.sections": ["needs_you", "todos"]}, on="mobile").status_code == 200
    assert [x["id"] for x in today(c, d["phone"])["today"]["sections"]] == ["needs_you", "todos"]
    assert [x["id"] for x in today(c, d["mac"])["today"]["sections"]] == ["todos", "done"]


def test_inputs_change_the_section_and_come_back_with_it(env):  # noqa: F811
    c, james = env["client"], env["james"]
    s = seeded(env)

    def send(section, kind, **event):
        return c.post(f"{BASE}/today/sections/{section}:input", headers=james,
                      json={"tz": TZ["tz"], "block": section, "input": {kind: event}})

    def rows(r):
        assert r.status_code == 200, r.text
        return r.json()["todaySection"]["blocks"][0]["input"]["checklist"]["items"]

    r = send("todos", "add", text="Pick the model")
    assert r.status_code == 200, r.text
    first = rows(r)[0]
    assert r.json()["todaySection"]["id"] == "todos" and first["text"] == "Pick the model" and "done" not in first
    second = rows(send("todos", "add", text="Tell scene", after=first["id"]))[1]
    assert rows(send("todos", "check", item=first["id"])) == [
        {"id": second["id"], "text": "Tell scene"},
        {"id": first["id"], "text": "Pick the model", "done": True}]          # done ones after the open
    send("todos", "uncheck", item=first["id"])
    send("todos", "edit", item=second["id"], text="Tell @scene")
    got = rows(send("todos", "move", item=second["id"], before=first["id"]))
    assert [i["text"] for i in got] == ["Tell @scene", "Pick the model"]
    assert rows(send("todos", "delete", item=second["id"])) == [{"id": first["id"], "text": "Pick the model"}]

    r = send("needs_you", "swipe", item=s["asked"]["id"], action="done")
    assert r.status_code == 200, r.text
    assert r.json()["todaySection"]["blocks"] == [{"name": "needs_you", "empty": {"title": "Nothing's waiting on you."}}]
    assert "items" not in ok(c.get(f"{BASE}/needsYou", headers=james))

    for section, kind, event in (("todos", "check", {"item": second["id"]}),       # gone
                                 ("todos", "add", {"text": "two\nlines"}),
                                 ("todos", "swipe", {"item": first["id"], "action": "done"}),
                                 ("needs_you", "swipe", {"item": "post_999999", "action": "done"}),
                                 ("needs_you", "check", {"item": s["asked"]["id"]}),
                                 ("rings", "check", {"item": "ring.working"})):
        r = send(section, kind, **event)
        assert r.status_code == 422, (section, event, r.text)
        err = r.json()["error"]
        assert err["code"] == "refused" and err["refused"]["reason"] == err["message"], err
    assert send("todos", "check").status_code == 422                                # no item: the schema's no


def test_today_updated_names_what_changed_and_is_todays_version(env):  # noqa: F811
    c, james = env["client"], env["james"]
    start = cursor(c, james)
    todo = add(c, james, "One")
    [e] = todays_events(c, james, start)
    assert e["todayUpdated"] == {"sections": ["todos"]}
    assert today(c, james)["today"]["version"] == {"id": e["id"]}
    # todos are yours alone
    assert todays_events(c, make_person(env, "ada"), start) == []

    start = cursor(c, james)
    seeded(env)
    changed = [e["todayUpdated"]["sections"] for e in todays_events(c, james, start)]
    assert ["rings", "needs_you"] in changed            # a decision for him
    assert ["rings"] in changed                         # scene's run started
    assert changed.count(["done"]) >= 2                 # the task closed, and the ✅ result

    # a run that stops moves the rings; one that only says what it's doing doesn't
    start = cursor(c, james)
    conn = db.connect(env["data"] / "board.db")
    conn.execute("UPDATE agent_runs SET activity = 'Reading' WHERE status = 'running'")
    assert todays_events(c, james, start) == []
    conn.execute("UPDATE agent_runs SET status = 'done', finished_at = ? WHERE status = 'running'", (time.time(),))
    assert [e["todayUpdated"]["sections"] for e in todays_events(c, james, start)] == [["rings"]]
    # a post that isn't a result doesn't touch Done today
    start = cursor(c, james)
    channel(env["data"], "Chat", "scene", "✗ not yet ✅")
    assert todays_events(c, james, start) == []
    assert c.patch(f"/v1/me/todos/{todo['id']}", headers=james, json={"done": True}).status_code == 200


def test_an_extensions_sections_come_from_its_nodes_report(core):  # noqa: F811
    c, james = core["c"], core["james"]
    reviews = {"id": "reviews", "title": "Reviews", "pane": "view", "target": {"url": "https://github.com/x"}}
    report = {"id": "github", "version": "0.1.0", "state": "running",
              "today": [reviews, {"id": "BAD", "title": "x", "pane": "view"}, {**reviews, "title": "Twice"},
                        {"id": "long", "title": "x" * 61, "pane": "view"}]}
    with stream(c, core["mac"], {**NODE, "extensions": [report]}):
        heartbeat(c, core["mac"])
        c.patch("/v1/me/config", headers=james, json={"version": 0, "values": {
            "app.today.sections": ["ext:github/reviews", "todos"]}})
        out = today(c, james, available="true")
        assert out["today"]["sections"][0] == {"id": "ext:github/reviews", "title": "Reviews",
                                               "pane": {"extension": {"id": "github"}, "pane": "view",
                                                        "target": {"url": "https://github.com/x"}}}
        assert [x["id"] for x in out["today"]["sections"]] == ["ext:github/reviews", "todos"]
        assert {"id": "ext:github/reviews", "title": "Reviews", "extension": {"id": "github"}} in out["available"]
        assert len([a for a in out["available"] if "extension" in a]) == 1     # the rest didn't check
    # its node gone, its section isn't there to show
    assert [x["id"] for x in today(c, james)["today"]["sections"]] == ["todos"]


def test_the_launch_has_today_in_your_time_zone(env):  # noqa: F811
    c, james = env["client"], env["james"]
    add(c, james, "One")
    out = ok(c.get(f"{BASE}/launch", headers=james, params=TZ))["launch"]
    assert "errors" not in out and out["today"] == today(c, james)
    assert "today" not in ok(c.get(f"{BASE}/launch", headers=james))["launch"]
    bad = ok(c.get(f"{BASE}/launch", headers=james, params={"tz": "Mars/Olympus"}))["launch"]
    assert "today" not in bad
    assert [e["part"] for e in bad["errors"]] == ["PART_TODAY"] and "time zone" in bad["errors"][0]["message"]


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
