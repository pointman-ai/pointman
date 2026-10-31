"""The projects MCP tools (docs/dev/projects.md section 7): agents see their work, add items, change and
move them, and read a whole project as TOML, through the same /v1 routes the apps use. They're the .proto's calls
(TYPES-12): people by their member id, a task by its ref, answers as typed/text.py's `field: value` lines."""

import re

from messageboard.projects import parse_project
from tests.test_board import call, env  # noqa: F401  (env is a fixture)
from tests.test_typed_mcp import line
from tests.test_typed_projects import member, ok

BASE = "/v1/workspaces/ws_1"


def refs(text: str) -> list[str]:
    """The refs of the tasks or epics a list answers, in its order."""
    return re.findall(r"^ref: (.+)$", text, re.M)


def project_file(text: str) -> tuple[str, int]:
    """A project's TOML and revision from get_project_file's or update_project_file's answer: the file's text is
    indented under `text:` (typed/text.py: a value of several lines under its name)."""
    head = re.search(r"^( *)text:$", text, re.M)
    assert head, text
    pad, toml = head.group(1) + "  ", []
    for row in text[head.end() + 1:].split("\n"):
        if row and not row.startswith(pad):
            break
        toml.append(row[len(pad):])
    return "\n".join(toml), int(line(text, "revision"))


def mb(c, env):  # noqa: F811
    """MB, owned by James, through CreateProject."""
    ok(c.post(f"{BASE}/projects", headers=env["james"], json={"project": {"key": "MB", "work": {
        "title": "Message Board", "owner": {"id": member(env, "james")}}}}), 201)


def task(c, who, ref) -> dict:
    return ok(c.get(f"{BASE}/tasks/{ref}", headers=who))["task"]


def test_agents_plan_and_track_work_through_the_tools(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    mb(c, env)
    ok(c.post(f"{BASE}/milestones", json={"project": {"name": "MB"}, "milestone": {
        "slug": "v1", "title": "Projects v1", "target": {"year": 2026, "month": 10, "day": 31}}}, headers=james), 201)
    me = member(env, "scene")
    v1 = line(call(c, scene, "list_milestones", project="MB")[0], "id")

    text, err = call(c, scene, "create_epic", project="MB", title="Projects in core", owner_id=me)
    assert not err and line(text, "ref") == "MB-1" and line(text, "title") == "Projects in core", text
    assert line(text, "owner") == f"@scene ({me})"
    epic = line(text, "id")
    text, err = call(c, scene, "create_task", project="MB", title="Syntax spec", owner_id=me,
                     milestone=v1, start="2026-10-14", deadline="2026-10-20", why="sponsor slot")
    assert not err and line(text, "ref") == "MB-2", text
    assert (line(text, "start"), line(text, "deadline"), line(text, "why")) == ("2026-10-14", "2026-10-20",
                                                                                 "sponsor slot")
    spec = line(text, "id")
    text, err = call(c, scene, "create_task", project="MB", title="Core model", kind="bug", epic_id=epic,
                     doers_ids=[me], needs_ids=[spec])
    assert not err and line(text, "ref") == "MB-3" and line(text, "kind") == "bug", text
    assert line(text, "needs").startswith("MB-2 “Syntax spec”") and line(text, "attention") == "blocked"
    text, err = call(c, scene, "create_task", project="MB", title="x", owner_id="mem_999")
    assert err and "no member mem_999" in text

    # its work: what's ready, and what waits (MB-3 needs MB-2)
    text, err = call(c, scene, "list_tasks", member="scene", ready=True)
    assert not err and refs(text) == ["MB-2"], text
    assert refs(call(c, scene, "list_tasks", member="scene")[0]) == ["MB-2", "MB-3"]
    text, err = call(c, scene, "list_epics", member="scene")
    assert not err and refs(text) == ["MB-1"] and line(text, "ready") == "true", text

    text, err = call(c, scene, "update_task", task="MB-2", priority="high")
    assert not err and line(text, "priority") == "high", text
    text, err = call(c, scene, "transition_task", task="MB-2", to="In progress", reason="started the draft")
    assert not err and line(text, "name") == "In progress" and line(text, "title") == "Syntax spec", text
    move = text.split("\nmove:\n", 1)[1]
    assert re.findall(r"^ +name: (.*)$", move, re.M) == ["Backlog", "In progress"]
    assert line(move, "reason") == "started the draft"
    item = task(c, james, "MB-2")
    assert item["priority"] == "PRIORITY_HIGH" and item["work"]["state"]["name"] == "In progress"
    text, err = call(c, scene, "transition_task", task="MB-2", to="Shipped")
    assert err and "Shipped" in text
    text, err = call(c, scene, "update_task", task="MB-2", priority="whenever")
    assert err and "priority" in text
    revision = line(call(c, scene, "get_task", task="MB-2")[0], "revision")
    text, err = call(c, scene, "update_task", task="MB-2")                  # nothing given: nothing changes
    assert not err and line(text, "revision") == revision, text
    text, err = call(c, scene, "transition_task", task="MB-2", to="done", outcome="completed")
    assert not err and line(text, "name") == "Done", text
    text, _ = call(c, scene, "list_tasks", member="scene", ready=True)
    assert refs(text) == ["MB-3"]                                   # MB-2 done: MB-3 is unblocked

    text, err = call(c, scene, "get_project_file", project="MB")
    assert not err and line(text, "key") == "MB", text
    toml, revision = project_file(text)
    pf = parse_project(toml)
    assert pf.project["key"] == "MB" and pf.project["owner"] == "@james"
    assert pf.milestones["v1"]["target"] == "2026-10-31"
    items = {i["ref"]: i for i in pf.items}
    assert items["MB-1"]["level"] == "epic" and items["MB-1"]["owner"] == "@scene"
    mb3 = items["MB-3"]
    assert mb3["kind"] == "bug" and mb3["parent"] == items["MB-1"]["slug"] and mb3["doers"] == ["@scene"]
    text, err = call(c, scene, "get_project_file", project="MB-1")
    assert err

    # an agent plans in the file: a new task, and a move, in one edit
    edited = toml + '\n[task.parser]\ntitle = "TOML parser"\nparent = "%s"\nowner = "@scene"\n' % items["MB-1"]["slug"]
    edited = edited.replace('title = "Core model"', 'title = "Core model and routes"')
    text, err = call(c, scene, "update_project_file", project="MB", text=edited, revision=revision)
    assert not err and line(text, "saved") == "true" and '"parser":"MB-4"' in line(text, "created"), text
    assert task(c, james, "MB-3")["work"]["title"] == "Core model and routes"
    assert task(c, james, "MB-4")["work"]["owner"] == {"id": member(env, "scene"), "name": "scene"}

    # mistakes come back with their line; a stale edit that crosses someone else's is a conflict
    text, err = call(c, scene, "update_project_file", project="MB", text=toml + "\n[task.bad]\nownr = 3\n",
                     revision=revision)
    assert err and "line " in text and "ownr" in text
    ok(c.patch(f"{BASE}/tasks/MB-3", json={"changes": {"work": {"title": "Core model (James)"}}}, headers=james))
    text, err = call(c, scene, "update_project_file", project="MB",
                     text=edited.replace("Core model and routes", "Core"), revision=revision)
    assert err and "- MB-3 title: you wrote 'Core'" in text and "Read it again (revision " in text, text



def test_a_project_file_makes_a_new_project_without_a_revision(env):
    c, scene = env["client"], env["scene"]
    text, err = call(c, scene, "update_project_file", project="SR",
                     text='[project]\nkey = "SR"\ntitle = "semantic-router"\n'
                          '[task.docs]\ntitle = "Docs refresh"\nowner = "@scene"\n')
    assert not err and line(text, "saved") == "true" and '"docs":"SR-1"' in line(text, "created"), text
    assert task(c, env["james"], "SR-1")["work"]["owner"] == {"id": member(env, "scene"), "name": "scene"}



def test_a_project_file_read_and_sent_back_is_the_file(env):
    """get_project_file's answer has the file alone under `text:`, so an agent's read, edited and sent back, comes
    back as it sent it: nothing added to it, the change applied."""
    c, scene = env["client"], env["scene"]
    text, err = call(c, scene, "update_project_file", project="SR",
                     text='[project]\nkey = "SR"\ntitle = "semantic-router"\n')
    assert not err
    read, revision = project_file(call(c, scene, "get_project_file", project="SR")[0])
    edited = read.replace('title = "semantic-router"', 'title = "Semantic Router"')
    text, err = call(c, scene, "update_project_file", project="SR", revision=revision, text=edited)
    assert not err, text
    again, _ = project_file(call(c, scene, "get_project_file", project="SR")[0])
    assert again == edited and again.count("title =") == 1 and 'title = "Semantic Router"' in again


def test_links_add_and_remove_change_some_of_an_items_links(env):
    """thread 6914 [16484]: links_add adds to the links an item has (one it has already skipped), links_remove
    takes some off, in one go, so agents adding their pages to a task never drop each other's; links replaces
    them all, and the two together are refused."""
    c, james, scene = env["client"], env["james"], env["scene"]
    mb(c, env)
    text, err = call(c, scene, "create_task", project="MB", title="Pages", owner_id=member(env, "scene"))
    assert not err and line(text, "ref") == "MB-1"
    links = lambda: task(c, james, "MB-1")["work"]["links"]  # noqa: E731
    patch = lambda body: c.patch(f"{BASE}/tasks/MB-1", json=body, headers=james)  # noqa: E731
    a, b, d = "https://github.com/pointman-ai/pointman/pull/1", "https://spacesheep.dev/@james/b", "https://x.dev/d"
    assert patch({"changes": {"work": {"links": [a]}}}).status_code == 200
    r = patch({"linksAdd": [b, a]})
    assert r.status_code == 200 and r.json()["task"]["work"]["links"] == [a, b], r.text
    text, err = call(c, scene, "update_task", task="MB-1", links_add=[d])
    assert not err, text
    assert links() == [a, b, d]
    assert ok(patch({"linksRemove": [a]}))["task"]["work"]["links"] == [b, d]
    r = patch({"changes": {"work": {"links": [a]}}, "linksAdd": [b]})
    assert r.status_code == 400 and "one or the other" in r.json()["error"]["message"]
    assert links() == [b, d], "nothing changed"


def test_a_duplicate_names_its_original_as_it_closes(env):
    """MB-576 (James, thread 2141 [17201]): close a task as a duplicate of another, or as not needed. A duplicate
    closed through /v1 or the tool names its original, linked in the same step; a mirror or a file closes as its
    tracker says."""
    c, james, scene = env["client"], env["james"], env["scene"]
    mb(c, env)
    for title in ("Archive boards", "Hide boards", "Old idea"):
        assert not call(c, scene, "create_task", project="MB", title=title, owner_id=member(env, "scene"))[1]
    item = lambda ref: task(c, james, ref)  # noqa: E731
    close = lambda ref, **body: c.post(f"{BASE}/tasks/{ref}:transition", json=body, headers=james)  # noqa: E731
    # a duplicate with no original is refused, and nothing moves
    r = close("MB-2", to="dropped", outcome="OUTCOME_DUPLICATE")
    assert r.status_code == 400 and "names its original" in r.json()["error"]["message"]
    assert item("MB-2")["work"]["state"]["category"] != "CATEGORY_DROPPED"
    # named: closed and linked in one step
    text, err = call(c, scene, "transition_task", task="MB-2", to="dropped", outcome="duplicate",
                     duplicate_of="MB-1")
    assert not err, text
    it = item("MB-2")
    assert (it["work"]["state"]["category"], it["work"]["outcome"], it["duplicateOf"]) == (
        "CATEGORY_DROPPED", "OUTCOME_DUPLICATE", {"id": item("MB-1")["id"], "name": "MB-1"}), it
    # not needed: no original
    r = close("MB-3", to="dropped", outcome="OUTCOME_NOT_PLANNED")
    assert r.status_code == 200 and item("MB-3")["work"]["outcome"] == "OUTCOME_NOT_PLANNED"
    # duplicate_of only with a duplicate, never itself, and only a real item
    r = close("MB-1", to="done", duplicateOf={"name": "MB-2"})
    assert r.status_code == 400 and "outcome duplicate" in r.json()["error"]["message"], r.text
    r = close("MB-3", to="Todo")
    assert r.status_code == 200, r.text
    r = close("MB-3", to="dropped", outcome="OUTCOME_DUPLICATE", duplicateOf={"name": "MB-3"})
    assert r.status_code == 400 and "itself" in r.json()["error"]["message"], r.text
    r = close("MB-3", to="dropped", outcome="OUTCOME_DUPLICATE", duplicateOf={"name": "MB-99"})
    assert r.status_code == 404, r.text
