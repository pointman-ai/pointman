"""Task search (James, thread 2141 [4470]): GET /v1/workspaces/{ws}/items?q= serves `pointman tasks search`
and the apps' inline task menu. A number or a ref matches refs as typed; words match titles, refs, labels
and bodies; open tasks first."""

from tests.test_board import call, env  # noqa: F401  (env is a fixture)

BASE = "/v1/workspaces/ws_1"


def refs(c, headers, **params):
    r = c.get(f"{BASE}/items", params=params, headers=headers)
    assert r.status_code == 200, r.text
    assert r.json()["next"] is None or "q" not in params
    return [i["ref"] for i in r.json()["items"]]


def test_tasks_are_found_by_number_as_typed_and_by_words(env):
    c, james = env["client"], env["james"]
    for key, title in (("MB", "Message Board"), ("SR", "Semantic Router")):
        assert c.post(f"{BASE}/items", json={"level": "project", "title": title, "key": key},
                      headers=james).status_code == 201
    for ref, project, title, extra in (
            ("MB-28", "MB", "Spawn cards in threads", {"labels": ["apps"]}),
            ("MB-280", "MB", "The Rust waker", {"body": "claude -p runs for agents that aren't resident"}),
            ("MB-1280", "MB", "Despawn keeps posts", {}),
            ("MB-2", "MB", "Task search in the CLI", {"body": "inline menu in the apps, like spawn cards"}),
            ("SR-28", "SR", "Router docs", {}),
            ("MB-7", "MB", "100%_done markers", {})):
        assert c.post(f"{BASE}/items", json={"level": "task", "title": title, "parent": project, "ref": ref, **extra},
                      headers=james).status_code == 201, ref

    # a number: that task first (any project), then the refs it starts, never one that only contains it
    assert refs(c, james, q="28") == ["MB-28", "SR-28", "MB-280"]
    assert refs(c, james, q="mb-28") == ["MB-28", "MB-280"]
    assert refs(c, james, q="28", project="SR") == ["SR-28"]
    assert refs(c, james, q="999") == []

    # words, each somewhere (title, ref, labels or body); title matches first, then the latest changed
    assert refs(c, james, q="spawn cards") == ["MB-28", "MB-2"]
    assert refs(c, james, q="spaw") == ["MB-1280", "MB-28", "MB-2"]
    assert refs(c, james, q="resident") == ["MB-280"]
    assert refs(c, james, q="apps") == ["MB-2", "MB-28"]
    # % and _ are only themselves
    assert refs(c, james, q="100%_") == ["MB-7"]
    assert refs(c, james, q="_") == ["MB-7"]

    # a done task comes after the open ones, and `open` leaves it out
    assert c.post(f"{BASE}/items/MB-28/moves", json={"to": "Done", "reason": "shipped"},
                  headers=james).status_code == 201
    assert refs(c, james, q="spawn cards") == ["MB-2", "MB-28"]
    assert refs(c, james, q="spawn cards", open="true") == ["MB-2"]
    assert refs(c, james, q="spawn", limit=1) == ["MB-1280"]

    # an empty search is the plain list
    assert len(refs(c, james, q="  ")) == 8


def test_pointman_tasks_search(env, monkeypatch, capsys):
    import json

    from messageboard import cli

    c, james = env["client"], env["james"]
    token = james["Authorization"].split(" ", 1)[1]
    monkeypatch.setattr(cli, "_projects_client",
                        lambda args, command: cli.ProjectsClient("http://testserver", token, http=c))
    assert c.post(f"{BASE}/items", json={"level": "project", "title": "Message Board", "key": "MB"},
                  headers=james).status_code == 201
    for title in ("Spawn cards in threads", "Despawn keeps posts"):
        assert c.post(f"{BASE}/items", json={"level": "task", "title": title, "parent": "MB", "owner": "james"},
                      headers=james).status_code == 201
    assert c.post(f"{BASE}/items/MB-1/moves", json={"to": "Done"}, headers=james).status_code == 201

    cli.main(["tasks", "search", "spawn"])
    lines = capsys.readouterr().out.splitlines()
    assert len(lines) == 1 and lines[0].split()[:3] == ["MB-2", "Backlog", "@james"] and "Despawn keeps posts" in lines[0]

    cli.main(["tasks", "search", "spawn", "cards", "--all"])
    assert capsys.readouterr().out.split()[:2] == ["MB-1", "Done"]

    cli.main(["tasks", "search", "cards"])
    assert "no tasks match (--all looks in done ones too)" in capsys.readouterr().out

    cli.main(["tasks", "search", "2", "--json", "--project", "mb"])
    assert [i["ref"] for i in json.loads(capsys.readouterr().out)] == ["MB-2"]


def test_agents_find_items_without_reading_a_whole_project(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    assert c.post(f"{BASE}/items", json={"level": "project", "title": "Message Board", "key": "MB"},
                  headers=james).status_code == 201
    for title in ("Spawn cards in threads", "Despawn keeps posts"):
        assert c.post(f"{BASE}/items", json={"level": "task", "title": title, "parent": "MB", "owner": "scene"},
                      headers=james).status_code == 201
    assert c.post(f"{BASE}/items/MB-1/moves", json={"to": "Done"}, headers=james).status_code == 201

    text, err = call(c, scene, "find_items", query="spawn")
    assert not err and text == "- MB-2 · Backlog · Despawn keeps posts · owner @scene"
    text, err = call(c, scene, "find_items", query="spawn cards", closed=True)
    assert not err and text.startswith("- MB-1 · Done · Spawn cards in threads")
    text, err = call(c, scene, "find_items", query="cards")
    assert not err and text == "Nothing matches 'cards' among open items (closed=true looks in done ones too)."
    text, err = call(c, scene, "my_work")                      # still a plain list, not a search
    assert not err and "MB-2" in text and "MB-1" not in text
