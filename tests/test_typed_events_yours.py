"""Events through the typed routes (TYPES-6, docs/dev/types.md), part two: items, projects, and what's yours alone
(Needs you, Today, your settings, themes and devices). Each test makes the real change and reads its event back
through ListEvents under /next: what changed as step 2's resources, the summaries of what they link beside them,
and a yours-only kind for its own person and nobody else."""

import pytest

from messageboard.server import db
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_device_network import register
from tests.test_needs import bind, report
from tests.test_server import make_token
from tests.test_terminals import device, eventually
from tests.test_themes import MINE, builtins  # noqa: F401  (builtins is a fixture)
from tests.test_typed_events import NEXT, cursor, linked_ids, new_channel, of, ok, since
from tests.test_v1 import machine_ref

pytestmark = pytest.mark.both_cores     # ListEvents: the Rust core answers it too (events.rs)

ON_EXIT = "app.panes.terminal.on_exit"


def member(env, handle) -> str:  # noqa: F811
    conn = db.connect(env["data"] / "board.db")
    try:
        return f"mem_{conn.execute('SELECT id FROM members WHERE handle = ?', (handle,)).fetchone()['id']}"
    finally:
        conn.close()


def project(c, who, key, title="Message Board", **more) -> dict:
    return ok(c.post(f"{NEXT}/projects", headers=who,
                     json={"project": {"key": key, "work": {"title": title}, **more}}), 201)["project"]


def about(events: list[dict], kind: str, level: str, rid: str) -> list[dict]:
    """The `kind` events whose item (at `level`) is `rid`."""
    return [e[kind] for e in events if e[kind].get(level, {}).get("id") == rid]


def listed(c, who) -> list[dict]:
    return ok(c.get(f"{NEXT}/projects", headers=who)).get("projects", [])


def test_items_made_changed_and_moved(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    james_id, scene_id = member(env, "james"), member(env, "scene")
    start = cursor(c, james)
    init = ok(c.post(f"{NEXT}/initiatives", headers=james, json={"initiative": {"work": {"title": "Typed"}}}),
              201)["initiative"]
    mb = project(c, james, "MB", initiative={"id": init["id"]})
    epic = ok(c.post(f"{NEXT}/epics", headers=scene, json={"project": {"name": "MB"},
                                                            "epic": {"work": {"title": "Events"}}}), 201)["epic"]
    task = ok(c.post(f"{NEXT}/tasks", headers=scene, json={"project": {"name": "MB"}, "task": {
        "epic": {"id": epic["id"], "name": epic["ref"]}, "priority": "PRIORITY_HIGH", "work": {"title": "Type events", "owner": {"id": james_id},
                                              "doers": [{"id": scene_id}], "labels": ["types"]}}}), 201)["task"]
    tid = task["id"]
    ok(c.patch(f"{NEXT}/tasks/{tid}", headers=scene, json={"changes": {"work": {"title": "Type every event"}}}))
    tr = ok(c.post(f"{NEXT}/tasks/{tid}:transition", headers=scene, json={"to": "active", "reason": "starting"}))
    page = since(c, james, start)
    # made: the initiative, the project, its epic and the task, each as step 2 has it, under its level
    created = of(page, "itemCreated")
    assert [next(iter(e["itemCreated"])) for e in created] == ["initiative", "project", "epic", "task"]
    [made_init] = about(created, "itemCreated", "initiative", init["id"])
    assert made_init["initiative"]["work"]["title"] == "Typed"
    [made_project] = about(created, "itemCreated", "project", mb["id"])
    assert made_project["project"]["key"] == "MB" and made_project["project"]["initiative"] == {"id": init["id"], "name": "typed"}
    [made_epic] = about(created, "itemCreated", "epic", epic["id"])
    assert made_epic["epic"]["ref"] == "MB-1" and made_epic["epic"]["project"] == {"id": mb["id"], "name": "MB"}
    [made] = about(created, "itemCreated", "task", tid)
    t = made["task"]
    assert t["ref"] == "MB-2" and t["project"] == {"id": mb["id"], "name": "MB"} and t["epic"] == {"id": epic["id"], "name": "MB-1"}
    assert t["priority"] == "PRIORITY_HIGH" and t["work"]["state"]["category"] == "CATEGORY_ACTIVE"  # (as it is now)
    assert t["work"]["title"] == "Type every event"
    assert t["work"]["owner"] == {"id": james_id, "name": "james"} and t["work"]["doers"] == [{"id": scene_id, "name": "scene"}]
    assert t["work"]["labels"] == ["types"] and t["work"]["createdAt"].endswith("Z")
    event = next(e for e in of(page, "itemCreated") if "task" in e["itemCreated"])
    assert event["workspace"]["id"] == "ws_1" and "channel" not in event and "inThread" not in event
    # changed: as it is now, once (the move is its own event, not an itemUpdated as well)
    [changed] = about(of(page, "itemUpdated"), "itemUpdated", "task", tid)
    assert changed["task"]["work"]["title"] == "Type every event"
    # moved: the move, and the task as it is now (as the item's own state, it's In progress)
    [moved] = of(page, "itemMoved")
    move, now = moved["itemMoved"]["move"], moved["itemMoved"]["task"]
    assert move["id"] == tr["move"]["id"] and move["item"] == {"id": task["id"], "name": task["ref"]} and move["by"] == {"id": scene_id, "name": "scene"}
    assert move["fromState"] == {"kind": "task", "name": "Backlog", "category": "CATEGORY_BACKLOG"}
    assert move["toState"]["category"] == "CATEGORY_ACTIVE" and move["reason"] == "starting"
    assert now["id"] == task["id"] and now["work"]["state"]["category"] == "CATEGORY_ACTIVE"
    # what they name, once each: the task and its project, its people
    assert tid in linked_ids(page, "tasks") and mb["id"] in linked_ids(page, "projects")
    assert next(s for s in page["linked"]["tasks"] if s["id"] == tid)["ref"] == "MB-2"
    assert epic["id"] in linked_ids(page, "epics")
    assert {"james", "scene"} <= {m["handle"] for m in page["linked"]["members"]}
    # the workspace's, so everyone in it hears
    assert [e["itemMoved"]["move"]["id"] for e in of(since(c, env["editor"], start), "itemMoved")] == [move["id"]]


def test_projects_made_archived_restored_and_gone(env):  # noqa: F811
    c, james = env["client"], env["james"]
    start = cursor(c, james)
    mb, pfe = project(c, james, "MB"), project(c, james, "PFE", "Pointman for everyone")
    page = since(c, james, start)
    # each made: the workspace's projects now, as ListProjects lists them
    made = of(page, "projectUpdated")
    assert len(made) == 2 and all(e["projectUpdated"]["projects"] == listed(c, james) for e in made)
    assert [p["key"] for p in made[0]["projectUpdated"]["projects"]] == ["MB", "PFE"]
    # the projects are in the event itself; an own id isn't a reference, so Linked leaves them out (TYPES-20)
    assert {p["id"] for p in made[-1]["projectUpdated"]["projects"]} == {mb["id"], pfe["id"]}

    after = page["next"]
    ok(c.post(f"{NEXT}/projects/MB:archive", headers=james))
    gone = since(c, james, after)
    [archived] = of(gone, "projectArchived")
    assert archived["projectArchived"]["project"]["id"] == mb["id"]
    assert archived["projectArchived"]["project"]["archivedAt"].endswith("Z")
    assert [p["key"] for p in archived["projectArchived"]["projects"]] == ["PFE"]       # the live ones
    assert not of(gone, "projectUpdated")

    ok(c.post(f"{NEXT}/projects/{mb['id']}:restore", headers=james))
    back = since(c, james, gone["next"])
    [restored] = of(back, "projectRestored")
    assert restored["projectRestored"]["project"]["key"] == "MB"
    assert "archivedAt" not in restored["projectRestored"]["project"]
    assert restored["projectRestored"]["projects"] == listed(c, james)
    assert [p["key"] for p in restored["projectRestored"]["projects"]] == ["MB", "PFE"]

    # one connected (Linear serves it): in the list with its source
    project(c, james, "ALA", "Alai Studios", source={"extension": {"id": "linear"}, "target": {"team": "ALA"}})
    linear = since(c, james, back["next"])
    [connected] = of(linear, "projectUpdated")
    assert connected["projectUpdated"]["projects"] == listed(c, james)
    ala = next(p for p in connected["projectUpdated"]["projects"] if p["key"] == "ALA")
    assert ala["source"]["extension"] == {"id": "linear"} and ala["work"]["title"] == "Alai Studios"
    # one deleted: the list without it
    ok(c.delete(f"{NEXT}/projects/PFE", headers=james))
    [deleted] = of(since(c, james, linear["next"]), "projectUpdated")
    assert sorted(p["key"] for p in deleted["projectUpdated"]["projects"]) == ["ALA", "MB"]


def test_what_needs_you_is_yours_alone(env):  # noqa: F811
    machine_ref(env)   # core has heard of it (TYPES-19)
    c, james, scene = env["client"], env["james"], env["scene"]
    olive = make_token(env["data"], "olive", "member", "human")
    start, theirs = cursor(c, james), cursor(c, olive)
    ch = new_channel(c, scene, "Grade", "@james which grade do you want, warm or cool?")
    root = ch["lastPost"]["id"]

    def lists(after) -> list[list[dict]]:
        """Each needs_you.changed's Asked of you (MB-849): a question isn't Needs you's."""
        return [e["needsYouChanged"].get("asked", []) for e in of(since(c, james, after), "needsYouChanged")]

    # an agent's question for him: the post, whole, asked of him and not in Needs you
    eventually(lambda: lists(start) and [i["post"]["id"] for i in lists(start)[-1]] == [root])
    [item] = lists(start)[-1]
    assert item["kind"] == "KIND_QUESTION" and item["post"]["blocks"][0]["text"]["markdown"].startswith("@james which")
    assert "items" not in of(since(c, james, start), "needsYouChanged")[-1]["needsYouChanged"]
    page = since(c, james, start)
    assert "scene" in {m["handle"] for m in page["linked"]["members"]}
    # the channel comes whole in its channel.created, so it isn't summarised again, and the post is whole too
    assert of(page, "channelCreated")[-1]["channelCreated"]["channel"]["id"] == ch["id"]
    assert ch["id"] not in linked_ids(page, "channels") and root not in linked_ids(page, "posts")

    # a node's record for him, with what its button opens
    bind(env)
    after = cursor(c, james)
    n, at = int(ch["id"].removeprefix("ch_")), int(root.removeprefix("post_"))
    build = {"id": "studio/checks/build", "state": "blocked", "kind": "permission", "app": "terraform",
             "title": "terraform apply", "msg": "Apply 3 to add?", "for": ["james"],
             "action": {"label": "Open it", "open": f"pointman://channel/{n}?post={at}"}}
    assert report(env, build).status_code == 200
    got = of(since(c, james, after), "needsYouChanged")
    [record] = got[-1]["needsYouChanged"]["records"]
    assert record["id"] == "studio/checks/build" and record["state"] == "STATE_BLOCKED"
    assert record["kind"] == "KIND_PERMISSION" and record["alert"] is True and record["node"] == machine_ref(env)
    assert record["channel"] == {"id": ch["id"]} and record["post"] == {"id": root}
    assert record["action"] == {"label": "Open it", "open": f"pointman://channel/{n}?post={at}"}
    assert record["title"] == "terraform apply" and record["updatedAt"].endswith("Z") and int(record["version"]) >= 1
    assert [i["post"]["id"] for i in got[-1]["needsYouChanged"]["asked"]] == [root]   # (and the ask still)
    assert "channel" not in got[-1] and "inThread" not in got[-1]

    # done on one of his apps: the list without it
    after = cursor(c, james)
    assert ok(c.post(f"{NEXT}/needsYou:clear", headers=james, json={"post": {"id": root}})) == {}
    [done] = of(since(c, james, after), "needsYouChanged")
    assert "items" not in done["needsYouChanged"] and "asked" not in done["needsYouChanged"]
    assert [r["id"] for r in done["needsYouChanged"]["records"]] == ["studio/checks/build"]   # (it waits)
    # his alone
    assert not of(since(c, olive, theirs), "needsYouChanged")


def test_today_updated_names_its_sections_and_is_todays_version(env):  # noqa: F811
    c, james = env["client"], env["james"]
    olive = make_token(env["data"], "olive", "member", "human")
    start, theirs = cursor(c, james), cursor(c, olive)
    ok(c.post("/v1/me/todos", headers=james, json={"todo": {"text": "One"}}), 201)
    [e] = of(since(c, james, start), "todayUpdated")
    assert e["todayUpdated"] == {"sections": ["todos"]} and "channel" not in e
    today = ok(c.get(f"{NEXT}/today", headers=james, params={"tz": "Europe/London"}))["today"]
    assert today["version"] == {"id": e["id"]}
    # todos are yours alone
    assert not of(since(c, olive, theirs), "todayUpdated")


def test_settings_changed_are_yours_alone(env):  # noqa: F811
    c, james = env["client"], env["james"]
    olive = make_token(env["data"], "olive", "member", "human")
    start, theirs = cursor(c, james), cursor(c, olive)
    ok(c.patch("/v1/me/config", headers=james, json={"version": 0, "values": {ON_EXIT: "retry"}}))
    page = since(c, james, start)
    [e] = of(page, "configUpdated")
    config = e["configUpdated"]["config"]
    assert config["version"] == 1 and config["values"] == {ON_EXIT: "retry"}
    assert config["sources"] == {ON_EXIT: "app.toml"}
    assert config["updatedBy"] == {"id": member(env, "james"), "name": "james"} and config["updatedAt"].endswith("Z")
    assert "channel" not in e and "james" in {m["handle"] for m in page["linked"]["members"]}
    # back to its default: the values without it
    ok(c.patch("/v1/me/config", headers=james, json={"version": 1, "values": {ON_EXIT: None}}))
    [again] = of(since(c, james, page["next"]), "configUpdated")
    assert again["configUpdated"]["config"]["version"] == 2 and "values" not in again["configUpdated"]["config"]
    assert not of(since(c, olive, theirs), "configUpdated")


def test_themes_changed_are_yours_alone(env, builtins):  # noqa: F811
    c, james = env["client"], env["james"]
    olive = make_token(env["data"], "olive", "member", "human")
    start, theirs = cursor(c, james), cursor(c, olive)
    ok(c.patch("/v1/me/themes/mine", headers=james, json={"version": 0, "toml": MINE}))
    assert c.delete("/v1/me/themes/mine", headers=james, params={"version": 1}).status_code == 200
    got = of(since(c, james, start), "themesUpdated")
    assert [e["themesUpdated"] for e in got] == [{"version": 1}, {"version": 2}]
    assert all("channel" not in e and e["workspace"] == {"id": "ws_1", "name": "james"} for e in got)
    assert not of(since(c, olive, theirs), "themesUpdated")


def test_a_device_registered_is_its_persons_alone(env):  # noqa: F811
    c, james, editor = env["client"], env["james"], env["editor"]
    device(env["data"], "james")                       # his phone: a device, which pairs more
    start, theirs = cursor(c, james), cursor(c, editor)
    mac, phone = register(c, james, "Mac", "desktop"), register(c, james, "iPhone")
    got = of(since(c, james, start), "deviceUpdated")
    assert [e["deviceUpdated"] for e in got] == [{"device": {"id": mac.id, "name": "mac"}}, {"device": {"id": phone.id, "name": "iphone"}}]
    assert all("channel" not in e for e in got)
    assert not of(since(c, editor, theirs), "deviceUpdated")
