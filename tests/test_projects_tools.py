"""The projects MCP tools (docs/dev/projects.md section 7): agents see their work, add items, change and
move them, and read a whole project as TOML, through the same /v1 routes the apps use."""

from messageboard.projects import parse_project
from tests.test_board import call, env  # noqa: F401  (env is a fixture)

BASE = "/v1/workspaces/ws_1"


def test_agents_plan_and_track_work_through_the_tools(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    assert c.post(f"{BASE}/items", json={"level": "project", "title": "Message Board", "key": "MB",
                                         "owner": "james"}, headers=james).status_code == 201
    assert c.post(f"{BASE}/milestones", json={"project": "MB", "slug": "v1", "title": "Projects v1",
                                              "target": "2026-10-31"}, headers=james).status_code == 201

    text, err = call(c, scene, "add_item", project="MB", title="Projects in core", level="epic", owner="@scene")
    assert not err and text.startswith("Added MB-1 · ") and "Projects in core" in text and "owner @scene" in text
    text, err = call(c, scene, "add_item", project="MB", title="Syntax spec", owner="@scene",
                     milestone="v1", start="2026-10-14", deadline="2026-10-20", why="sponsor slot")
    assert not err and "MB-2" in text and "start 2026-10-14 · deadline 2026-10-20 (sponsor slot)" in text
    text, err = call(c, scene, "add_item", project="MB", title="Core model", kind="bug", parent="MB-1",
                     doers=["@scene"], needs=["MB-2"])
    assert not err and "MB-3" in text and "[bug]" in text and "needs MB-2" in text and "blocked" in text
    text, err = call(c, scene, "add_item", project="MB", title="x", owner="@nobody")
    assert err and "no member @nobody" in text

    text, err = call(c, scene, "my_work")
    assert not err
    ready, waiting = text.split("Waiting, blocked or held:")
    assert "MB-2" in ready and "MB-1" in ready and "MB-3" in waiting

    text, err = call(c, scene, "update_item", ref="MB-2", changes={"priority": "high"}, state="In progress",
                     reason="started the draft")
    assert not err and text.startswith("MB-2 · In progress · Syntax spec") and "moved Backlog → In progress" in text
    item = c.get(f"{BASE}/items/MB-2", headers=james).json()
    assert item["priority"] == "high" and item["state"] == "In progress"
    text, err = call(c, scene, "update_item", ref="MB-2", state="Shipped")
    assert err and "Shipped" in text
    text, err = call(c, scene, "update_item", ref="MB-2", changes={"priority": "whenever"})
    assert err and "priority" in text
    text, err = call(c, scene, "update_item", ref="MB-2")
    assert err and "nothing to change" in text
    text, err = call(c, scene, "update_item", ref="MB-2", state="done", outcome="completed")
    assert not err and "Done" in text
    text, _ = call(c, scene, "my_work")
    assert "- MB-2 ·" not in text and "- MB-3 ·" in text.split("Ready:")[1]   # MB-2 done: MB-3 is unblocked

    text, err = call(c, scene, "read_project", key="MB")
    assert not err
    head, toml = text.split("\n", 1)
    assert head.startswith("# MB · revision ")
    revision = int(head.rsplit(" ", 1)[1])
    pf = parse_project(toml)
    assert pf.project["key"] == "MB" and pf.project["owner"] == "@james"
    assert pf.milestones["v1"]["target"] == "2026-10-31"
    items = {i["ref"]: i for i in pf.items}
    assert items["MB-1"]["level"] == "epic" and items["MB-1"]["owner"] == "@scene"
    mb3 = items["MB-3"]
    assert mb3["kind"] == "bug" and mb3["parent"] == items["MB-1"]["slug"] and mb3["doers"] == ["@scene"]
    text, err = call(c, scene, "read_project", key="MB-1")
    assert err

    # an agent plans in the file: a new task, and a move, in one edit
    edited = toml + '\n[task.parser]\ntitle = "TOML parser"\nparent = "%s"\nowner = "@scene"\n' % items["MB-1"]["slug"]
    edited = edited.replace('title = "Core model"', 'title = "Core model and routes"')
    text, err = call(c, scene, "edit_project", key="MB", text=edited, revision=revision)
    assert not err and text.startswith("Applied to MB: ") and "new: MB-4 (parser)" in text
    assert c.get(f"{BASE}/items/MB-3", headers=james).json()["title"] == "Core model and routes"
    assert c.get(f"{BASE}/items/MB-4", headers=james).json()["owner"] == "scene"

    # mistakes come back with their line; a stale edit that crosses someone else's is a conflict
    text, err = call(c, scene, "edit_project", key="MB", text=toml + "\n[task.bad]\nownr = 3\n", revision=revision)
    assert err and "line " in text and "ownr" in text
    c.patch(f"{BASE}/items/MB-3", json={"title": "Core model (James)"}, headers=james)
    text, err = call(c, scene, "edit_project", key="MB", text=edited.replace("Core model and routes", "Core"),
                     revision=revision)
    assert err and "MB-3 title" in text and "Read the project again" in text



def test_edit_project_makes_a_new_project_without_a_revision(env):
    c, scene = env["client"], env["scene"]
    text, err = call(c, scene, "edit_project", key="SR", text='[project]\nkey = "SR"\ntitle = "semantic-router"\n'
                                                              '[task.docs]\ntitle = "Docs refresh"\nowner = "@scene"\n')
    assert not err and text.startswith("Applied to SR: ") and "new: SR-1 (docs)" in text
    assert c.get(f"{BASE}/items/SR-1", headers=env["james"]).json()["owner"] == "scene"



def test_edit_project_drops_read_projects_header(env):
    """read_project's '# MB · revision N' line isn't part of the file: sending it back mustn't keep it."""
    c, scene = env["client"], env["scene"]
    text, err = call(c, scene, "edit_project", key="SR", text='[project]\nkey = "SR"\ntitle = "semantic-router"\n')
    assert not err
    read, _ = call(c, scene, "read_project", key="SR")
    revision = int(read.split("\n", 1)[0].rsplit(" ", 1)[1])
    text, err = call(c, scene, "edit_project", key="SR", revision=revision,
                     text="# SR · revision 1\n" + read.replace('title = "semantic-router"', 'title = "Semantic Router"'))
    assert not err
    again, _ = call(c, scene, "read_project", key="SR")
    assert again.count("· revision") == 1 and 'title = "Semantic Router"' in again


def test_links_add_and_remove_change_some_of_an_items_links(env):
    """thread 6914 [16484]: links_add adds to the links an item has (one it has already skipped), links_remove
    takes some off, in one go, so agents adding their pages to a task never drop each other's; links replaces
    them all, and the two together are refused."""
    c, james, scene = env["client"], env["james"], env["scene"]
    assert c.post(f"{BASE}/items", json={"level": "project", "title": "Message Board", "key": "MB",
                                         "owner": "james"}, headers=james).status_code == 201
    text, err = call(c, scene, "add_item", project="MB", title="Pages", owner="@scene")
    assert not err and "MB-1" in text
    links = lambda: c.get(f"{BASE}/items/MB-1", headers=james).json()["links"]  # noqa: E731
    a, b, d = "https://github.com/pointman-ai/pointman/pull/1", "https://spacesheep.dev/@james/b", "https://x.dev/d"
    assert c.patch(f"{BASE}/items/MB-1", json={"links": [a]}, headers=james).status_code == 200
    r = c.patch(f"{BASE}/items/MB-1", json={"links_add": [b, a]}, headers=james)
    assert r.status_code == 200 and r.json()["links"] == [a, b], r.text
    text, err = call(c, scene, "update_item", ref="MB-1", changes={"links_add": [d]})
    assert not err, text
    assert links() == [a, b, d]
    assert c.patch(f"{BASE}/items/MB-1", json={"links_remove": [a]}, headers=james).json()["links"] == [b, d]
    r = c.patch(f"{BASE}/items/MB-1", json={"links": [a], "links_add": [b]}, headers=james)
    assert r.status_code == 400 and "one or the other" in r.json()["error"]["message"]
    assert links() == [b, d], "nothing changed"


def test_a_duplicate_names_its_original_as_it_closes(env):
    """MB-576 (James, thread 2141 [17201]): close a task as a duplicate of another, or as not needed. A duplicate
    closed through /v1 or the tool names its original, linked in the same step; a mirror or a file closes as its
    tracker says."""
    c, james, scene = env["client"], env["james"], env["scene"]
    assert c.post(f"{BASE}/items", json={"level": "project", "title": "Message Board", "key": "MB",
                                         "owner": "james"}, headers=james).status_code == 201
    for title in ("Archive boards", "Hide boards", "Old idea"):
        assert not call(c, scene, "add_item", project="MB", title=title, owner="@scene")[1]
    item = lambda ref: c.get(f"{BASE}/items/{ref}", headers=james).json()  # noqa: E731
    # a duplicate with no original is refused, and nothing moves
    r = c.post(f"{BASE}/items/MB-2/moves", json={"to": "dropped", "outcome": "duplicate"}, headers=james)
    assert r.status_code == 400 and "names its original" in r.json()["error"]["message"]
    assert item("MB-2")["category"] != "dropped"
    # named: closed and linked in one step
    text, err = call(c, scene, "update_item", ref="MB-2", state="dropped", outcome="duplicate", duplicate_of="MB-1")
    assert not err, text
    it = item("MB-2")
    assert (it["category"], it["outcome"], it["duplicates"]) == ("dropped", "duplicate", ["MB-1"]), it
    # not needed: no original
    r = c.post(f"{BASE}/items/MB-3/moves", json={"to": "dropped", "outcome": "not_planned"}, headers=james)
    assert r.status_code == 201 and item("MB-3")["outcome"] == "not_planned"
    # duplicate_of only with a duplicate, never itself, and only a real item
    r = c.post(f"{BASE}/items/MB-1/moves", json={"to": "done", "duplicate_of": "MB-2"}, headers=james)
    assert r.status_code == 400 and "outcome duplicate" in r.json()["error"]["message"], r.text
    r = c.post(f"{BASE}/items/MB-3/moves", json={"to": "Todo"}, headers=james)
    assert r.status_code == 201, r.text
    r = c.post(f"{BASE}/items/MB-3/moves", json={"to": "dropped", "outcome": "duplicate", "duplicate_of": "MB-3"},
               headers=james)
    assert r.status_code == 400 and "itself" in r.json()["error"]["message"], r.text
    r = c.post(f"{BASE}/items/MB-3/moves", json={"to": "dropped", "outcome": "duplicate", "duplicate_of": "MB-99"},
               headers=james)
    assert r.status_code == 404, r.text
