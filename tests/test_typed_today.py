"""Your todos and Today from today_service.proto (TYPES-5, docs/dev/types.md): the routes core builds from the .proto,
under /next until the switch, answer as today's /v1 does underneath, in protobuf's standard JSON: todos by day, the
history's days paged by day, Today's sections as blocks.proto's families with their names and the members their cards
show, and inputs back. Both are a person's: an agent gets none of them."""

import re
from datetime import datetime, timedelta
from zoneinfo import ZoneInfo

import pytest

from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_panes import NODE, core, stream  # noqa: F401  (core is a fixture)
from tests.test_today import TZ, make_person, seeded, set_times

NEXT = "/v1"
TODAY = f"{NEXT}/workspaces/ws_1/today"


def ymd(d) -> dict:
    return {"year": d.year, "month": d.month, "day": d.day}


def create(c, who, text, link=None, **more):
    todo = {"text": text, **({"link": link} if link else {})}
    r = c.post(f"{NEXT}/me/todos", headers=who, json={"todo": todo, **more})
    assert r.status_code == 201, r.text
    return r.json()["todo"]


def todos(c, who, **params):
    r = c.get(f"{NEXT}/me/todos", headers=who, params={**TZ, **params})
    assert r.status_code == 200, r.text
    return r.json()


def texts(listed) -> list[str]:
    return [t["text"] for t in listed]


def test_your_todos_through_the_typed_routes(env):  # noqa: F811
    c, james = env["client"], env["james"]
    a = create(c, james, "Write the contract")
    assert a["id"].startswith("todo_") and a["createdAt"].endswith("Z") and "doneAt" not in a
    b = create(c, james, "Review the apps' half", link="messageboard://thread/7945?post=7958")
    d = create(c, james, "Tell scene", after={"id": a["id"]})
    assert texts(todos(c, james)["open"]) == ["Write the contract", "Tell scene", "Review the apps' half"]
    # one list, the same ids
    assert [t["id"] for t in todos(c, james)["open"]] == [a["id"], d["id"], b["id"]]
    assert todos(c, james)["day"] == ymd(datetime.now(ZoneInfo("Europe/London")).date())

    path = f"{NEXT}/me/todos/{b['id']}"
    r = c.patch(path, headers=james, json={"done": True})
    assert r.status_code == 200 and r.json()["todo"]["doneAt"].endswith("Z"), r.text
    got = todos(c, james)
    assert texts(got["open"]) == ["Write the contract", "Tell scene"]
    assert texts(got["done"]) == ["Review the apps' half"]
    assert got["done"][0]["link"] == "messageboard://thread/7945?post=7958"
    # the fields given change, the rest stay; a link named in the mask and not given is cleared
    r = c.patch(path, headers=james, json={"changes": {"text": "Review both halves"}})
    assert r.json()["todo"]["text"] == "Review both halves" and r.json()["todo"]["link"].startswith("messageboard:")
    r = c.patch(path, headers=james, json={"updateMask": "link"})
    assert r.status_code == 200 and "link" not in r.json()["todo"], r.text
    r = c.patch(path, headers=james, json={"changes": {"link": "https://example.com/x"}, "done": False,
                                           "before": {"id": a["id"]}})
    assert r.status_code == 200, r.text
    assert texts(todos(c, james)["open"]) == ["Review both halves", "Write the contract", "Tell scene"]
    assert c.delete(f"{NEXT}/me/todos/{d['id']}", headers=james).status_code == 200
    assert texts(todos(c, james)["open"]) == ["Review both halves", "Write the contract"]
    assert c.delete(f"{NEXT}/me/todos/{d['id']}", headers=james).status_code == 404


def test_a_past_day_and_the_historys_days_paged(env):  # noqa: F811
    c, james = env["client"], env["james"]
    z = ZoneInfo("Europe/London")
    now = datetime.now(z)
    yesterday, before = (now - timedelta(days=1)).date(), (now - timedelta(days=3)).date()
    at = lambda d, h: datetime(d.year, d.month, d.day, h, tzinfo=z).timestamp()  # noqa: E731
    old = create(c, james, "Write the contract")
    set_times(env["data"], old["id"], created_at=at(before, 9))
    done_then = create(c, james, "Ship the core half")
    set_times(env["data"], done_then["id"], created_at=at(before, 10), done_at=at(yesterday, 15))
    then = todos(c, james, day=yesterday.isoformat())
    assert then["day"] == ymd(yesterday)
    assert texts(then["open"]) == ["Write the contract"] and texts(then["done"]) == ["Ship the core half"]

    # the history's days count both, newest first, leaving out days with neither
    two_ago = (now - timedelta(days=2)).date()
    r = c.get(f"{NEXT}/me/todoDays", headers=james, params={**TZ, "limit": 2})
    assert r.status_code == 200, r.text
    page = r.json()
    assert [(d["day"], d.get("done", 0), d.get("open", 0)) for d in page["todoDays"]] == \
        [(ymd(now.date()), 0, 1), (ymd(yesterday), 1, 1)]
    assert page["page"]["next"] == yesterday.isoformat()
    rest = c.get(f"{NEXT}/me/todoDays", headers=james, params={**TZ, "after": page["page"]["next"]}).json()
    assert [(d["day"], d.get("done", 0), d.get("open", 0)) for d in rest["todoDays"]] == \
        [(ymd(two_ago), 0, 2), (ymd(before), 0, 2)]
    assert "next" not in rest.get("page", {})                   # the last page
    assert c.get(f"{NEXT}/me/todoDays", headers=james, params={**TZ, "limit": 367}).status_code == 422


def test_what_the_todo_routes_refuse(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    a, b = create(c, james, "a"), create(c, james, "b")
    item = f"{NEXT}/me/todos/{a['id']}"
    # todos are a person's: an agent gets none of the calls
    for method, path, body in (("get", f"{NEXT}/me/todos", None), ("post", f"{NEXT}/me/todos", {"todo": {"text": "x"}}),
                               ("patch", item, {"done": True}), ("delete", item, None),
                               ("get", f"{NEXT}/me/todoDays", None)):
        r = c.request(method, path, headers=scene, params=TZ, json=body)
        assert r.status_code == 403 and "people" in r.text, (method, path, r.text)
    bad = {"no tz": ("get", f"{NEXT}/me/todos", {}, None, 422),
           "a zone that isn't one": ("get", f"{NEXT}/me/todos", {"tz": "Mars/Olympus"}, None, 422),
           "a day that isn't one": ("get", f"{NEXT}/me/todos", {**TZ, "day": "tomorrow"}, None, 400),
           "two lines": ("post", f"{NEXT}/me/todos", None, {"todo": {"text": "one\ntwo"}}, 422),
           "no text": ("post", f"{NEXT}/me/todos", None, {"todo": {"text": "   "}}, 422),
           "too long": ("post", f"{NEXT}/me/todos", None, {"todo": {"text": "x" * 501}}, 422),
           "not a link": ("post", f"{NEXT}/me/todos", None, {"todo": {"text": "x", "link": "javascript:x"}}, 422),
           "no todo": ("post", f"{NEXT}/me/todos", None, {}, 422),
           "the old field": ("post", f"{NEXT}/me/todos", None, {"text": "x"}, 400),
           "after none of yours": ("post", f"{NEXT}/me/todos", None,
                                   {"todo": {"text": "x"}, "after": {"id": "todo_999"}}, 422),
           "not a todo's id": ("patch", f"{NEXT}/me/todos/868", None, {"done": True}, 422),
           "core's field": ("patch", item, None, {"updateMask": "position"}, 422),
           "both": ("patch", item, None, {"before": {"id": b["id"]}, "after": {"id": b["id"]}}, 422),
           "itself": ("patch", item, None, {"after": {"id": a["id"]}}, 422)}
    for why, (method, path, params, body, status) in bad.items():
        r = c.request(method, path, headers=james, params=params, json=body)
        assert r.status_code == status, (why, r.text)
    assert c.patch(f"{NEXT}/me/todos/todo_999", headers=james, json={"done": True}).status_code == 404
    other = make_person(env, "ada")   # another person's are theirs alone
    assert c.patch(item, headers=other, json={"done": True}).status_code == 404
    assert c.delete(item, headers=other).status_code == 404


def by_name(blocks) -> dict:
    return {b["name"]: b for b in blocks}


def test_today_through_the_typed_routes(env):  # noqa: F811
    """Each of core's sections as blocks.proto's families, named as Today names them."""
    c, james = env["client"], env["james"]
    s = seeded(env)
    create(c, james, "Pick the model")
    r = c.get(TODAY, headers=james, params=TZ)
    assert r.status_code == 200, r.text
    out = r.json()
    today = out["today"]
    assert [x["id"] for x in today["sections"]] == ["rings", "needs_you", "todos", "done"]
    assert [x.get("title") for x in today["sections"]] == [None, "Waiting on you", "Todos", "Done today"]
    assert re.fullmatch(r"evt_\d+", today["version"]["id"])   # the newest event it's made from
    assert today["day"] == ymd(datetime.now(ZoneInfo(TZ["tz"])).date())
    members = {m["handle"]: m for m in out["linked"]["members"]}
    scene, james_id = members["scene"], members["james"]
    assert scene["kind"] == "KIND_AGENT" and scene["id"].startswith("mem_")
    assert james_id["kind"] == "KIND_PERSON"
    sections = {x["id"]: x["blocks"] for x in today["sections"]}

    [rings] = sections["rings"]
    assert rings["name"] == "rings" and rings["layout"]["stack"]["horizontal"] is True
    need, asked, working, nodes = rings["layout"]["stack"]["children"]
    assert asked["name"] == "ring.asked" and asked["chart"]["tone"] == "TONE_WARN"          # MB-849, in orange
    assert asked["chart"]["link"] == "messageboard://asked" and asked["chart"]["title"] == "Asked"
    assert need == {"name": "ring.needs_you", "chart": {
        "type": "TYPE_STAT", "title": "Needs you",
        "data": {"columns": ["value", "detail"], "rows": [[1, "1 decision"]]},
        "encoding": {"y": {"field": "value", "type": "FIELD_TYPE_QUANTITATIVE"},
                     "label": {"field": "detail", "type": "FIELD_TYPE_NOMINAL"}},
        "options": {"ring": True, "fill": pytest.approx(1 / 3)}, "tone": "TONE_BAD", "link": "messageboard://inbox"}}
    assert working["name"] == "ring.working" and working["chart"]["options"] == {"ring": True, "max": 1}
    assert working["chart"]["tone"] == "TONE_INFO" and working["chart"]["data"]["rows"] == [[1, "1 busy"]]
    assert nodes["chart"]["options"] == {"ring": True, "max": 1}
    assert nodes["chart"]["data"]["rows"] == [[0, "0 of 1 online"]]
    assert nodes["chart"]["link"] == "messageboard://machines"

    [cards] = sections["needs_you"]
    thread, post = s["thread"]["id"][4:], s["asked"]["id"][5:]
    assert cards == {"name": "needs_you", "list": {"style": "STYLE_CARDS", "items": [{
        "id": s["asked"]["id"], "title": "Relight", "subtitle": "@james which model?", "who": {"id": scene["id"], "name": "scene"},
        "at": s["asked"]["created_at"].replace("+00:00", "Z"), "icon": "hand.point.up.left.fill", "tone": "TONE_BAD",
        "badge": "Decision", "context": "#general", "note": "1. SDXL   2. FLUX",
        "link": f"messageboard://thread/{thread}?post={post}",
        "swipe": [{"id": "done", "title": "Done", "tone": "TONE_GOOD"}]}]}}

    [checklist] = sections["todos"]
    assert checklist["name"] == "todos" and checklist["input"]["checklist"]["placeholder"] == "Add a todo"
    assert checklist["input"]["checklist"]["add"] is True and checklist["input"]["checklist"]["reorder"] is True
    assert checklist["input"]["checklist"]["items"] == [{"id": checklist["input"]["checklist"]["items"][0]["id"],
                                                         "text": "Pick the model"}]

    [done] = sections["done"]
    assert done["name"] == "done" and done["list"]["style"] == "STYLE_LINES" and done["list"]["limit"] == 5
    result, task = done["list"]["items"]
    assert result["title"] == "@james ✅ Relit the set" and result["who"] == {"id": scene["id"], "name": "scene"}
    assert task["title"] == f"{s['task']['ref']} · Launch" and task["tone"] == "TONE_GOOD"
    assert task["who"] == {"id": james_id["id"], "name": "james"} and task["link"] == f"messageboard://item/{s['task']['ref']}"


def test_linked_names_only_who_the_reader_may_see(env):  # noqa: F811
    """A card's member is summarized when they're the workspace's, or wrote a post here the reader can see: someone
    taken out of it keeps their avatar on their post's card. Anyone else a card names gets no summary (shipwright,
    5918 [19789], [19805])."""
    from messageboard.server import db
    c, james = env["client"], env["james"]
    s = seeded(env)
    conn = s["conn"]
    outsider = db.ensure_member(conn, "outsider", "Outsider", "human", None)
    scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()["id"]
    conn.execute("DELETE FROM workspace_members WHERE member_id IN (?, ?)", (outsider, scene))   # (both joined it)
    conn.execute("UPDATE items SET owner_id = ? WHERE id = ?", (outsider, int(s["task"]["id"][5:])))
    r = c.get(TODAY, headers=james, params=TZ)
    assert r.status_code == 200, r.text
    out = r.json()
    sections = {x["id"]: x["blocks"] for x in out["today"]["sections"]}
    card, task = sections["needs_you"][0]["list"]["items"][0], sections["done"][0]["list"]["items"][1]
    linked = {m["id"]: m["handle"] for m in out["linked"]["members"]}
    assert linked[card["who"]["id"]] == "scene"            # out of the workspace, but wrote the post the card is
    assert task["who"] == {"id": f"mem_{outsider}"} and f"mem_{outsider}" not in linked
    assert "outsider" not in linked.values()
    conn.close()


def test_your_order_the_sections_asked_for_and_those_you_could_add(env):  # noqa: F811
    c, james = env["client"], env["james"]
    r = c.patch("/v1/me/config", headers=james, json={"version": 0, "values": {
        "app.today.sections": ["todos", "done", "pinned"]}})
    assert r.status_code == 200, r.text
    got = c.get(TODAY, headers=james, params={**TZ, "sections": ["done", "rings", "pinned"]})
    assert got.status_code == 200, got.text
    assert [x["id"] for x in got.json()["today"]["sections"]] == ["done", "pinned"]   # in your order, only yours
    pinned = got.json()["today"]["sections"][1]["blocks"]
    assert pinned == [{"name": "pinned", "empty": {"title": "Nothing pinned yet.",
                                                    "note": "Pin a post from its menu to keep it here."}}]
    assert "available" not in got.json()
    avail = c.get(TODAY, headers=james, params={**TZ, "available": "true"}).json()["available"]
    assert [a["id"] for a in avail] == ["rings", "needs_you", "todos", "done", "pinned"]
    assert all("extension" not in a for a in avail) and avail[0]["title"] == "Rings"
    assert c.get(TODAY, headers=james, params={**TZ, "sections": "weather"}).status_code == 422
    assert c.get(TODAY, headers=james, params={"tz": "Nowhere/Else"}).status_code == 422
    assert c.get(TODAY, headers=env["scene"], params=TZ).status_code == 403


def test_inputs_change_the_section_and_come_back_with_it(env):  # noqa: F811
    c, james = env["client"], env["james"]
    s = seeded(env)

    def send(section, who=james, **event):
        return c.post(f"{TODAY}/sections/{section}:input", headers=who, json={"tz": TZ["tz"], "block": section,
                                                                                "input": event})

    def rows(r):
        assert r.status_code == 200, r.text
        return r.json()["todaySection"]["blocks"][0]["input"]["checklist"]["items"]

    first = rows(send("todos", add={"text": "Pick the model"}))[0]
    assert first["text"] == "Pick the model" and "done" not in first
    second = rows(send("todos", add={"text": "Tell scene", "after": first["id"]}))[1]
    assert rows(send("todos", check={"item": first["id"]})) == [
        {"id": second["id"], "text": "Tell scene"}, {"id": first["id"], "text": "Pick the model", "done": True}]
    send("todos", uncheck={"item": first["id"]})
    send("todos", edit={"item": second["id"], "text": "Tell @scene"})
    assert [i["text"] for i in rows(send("todos", move={"item": second["id"], "before": first["id"]}))] == \
        ["Tell @scene", "Pick the model"]
    assert rows(send("todos", delete={"item": second["id"]})) == [{"id": first["id"], "text": "Pick the model"}]

    r = send("needs_you", swipe={"item": s["asked"]["id"], "action": "done"})
    assert r.status_code == 200, r.text
    assert r.json()["todaySection"] == {"id": "needs_you", "title": "Waiting on you", "blocks": [
        {"name": "needs_you", "empty": {"title": "Nothing's waiting on you."}}]}

    # core says no: 422 `refused`, with why
    for section, event in (("todos", {"check": {"item": second["id"]}}),         # gone
                           ("todos", {"add": {"text": "two\nlines"}}),
                           ("todos", {"swipe": {"item": first["id"], "action": "done"}}),
                           ("needs_you", {"swipe": {"item": "post_999999", "action": "done"}}),
                           ("needs_you", {"check": {"item": s["asked"]["id"]}}),
                           ("rings", {"check": {"item": "ring.working"}})):
        r = send(section, **event)
        assert r.status_code == 422, (section, event, r.text)
        err = r.json()["error"]
        assert err["code"] == "refused" and err["refused"]["reason"] == err["message"], err
    # the schema says no first: no input, a row with no id, two at once, a section that isn't one; and an agent
    assert send("todos").status_code == 422
    assert send("todos", check={}).status_code == 422
    assert send("todos", check={"item": first["id"]}, uncheck={"item": first["id"]}).status_code == 400
    assert send("weather", check={"item": first["id"]}).status_code == 422
    assert send("todos", who=env["scene"], check={"item": first["id"]}).status_code == 403


def test_an_extensions_section_is_the_pane_it_opens(core):  # noqa: F811
    c, james = core["c"], core["james"]
    reviews = {"id": "reviews", "title": "Reviews", "pane": "view", "target": {"url": "https://github.com/x"}}
    report = {"id": "github", "version": "0.1.0", "state": "running", "today": [reviews]}
    with stream(c, core["mac"], {**NODE, "extensions": [report]}):
        r = c.patch("/v1/me/config", headers=james, json={"version": 0, "values": {
            "app.today.sections": ["ext:github/reviews", "todos"]}})
        assert r.status_code == 200, r.text
        r = c.get(TODAY, headers=james, params={**TZ, "available": "1"})
        assert r.status_code == 200, r.text
        out = r.json()
        assert out["today"]["sections"][0] == {"id": "ext:github/reviews", "title": "Reviews", "pane": {
            "extension": {"id": "github"}, "pane": "view", "target": {"url": "https://github.com/x"}}}
        assert {"id": "ext:github/reviews", "title": "Reviews", "extension": {"id": "github"}} in out["available"]


def test_the_typed_today_doors(env):  # noqa: F811
    """Each call's path and method, as /v1/openapi.json gives them from the doors."""
    d = env["client"].get("/v1/openapi.json").json()["paths"]
    assert set(d["/v1/me/todos"]) == {"get", "post"} and set(d["/v1/me/todos/{todo.id}"]) == {"patch", "delete"}
    assert set(d["/v1/me/todoDays"]) == {"get"} and set(d["/v1/workspaces/{workspace.id}/today"]) == {"get"}
    assert set(d["/v1/workspaces/{workspace.id}/today/sections/{today_section}:input"]) == {"post"}
