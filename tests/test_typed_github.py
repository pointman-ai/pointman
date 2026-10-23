"""GitHub's calls from github_service.proto (TYPES-5), under /next until the switch, over today's /v1 routes, with
GitHub itself a stand-in (test_github_app's FakeGitHub): connecting the App, the repos its installations cover, a
channel following one, a link's live state, the App's offer, a repo's rename and a task's issue."""

from tests.test_board import channel_id, env  # noqa: F401  (a fixture)
from tests.test_github_app import fake, made, state_of  # noqa: F401  (fixtures)

NEXT = "/next/v1/workspaces/ws_1"
REPO = "pointman-ai/message-board"


def test_github_connected_through_the_typed_routes(made):  # noqa: F811
    c, james, scene = made["client"], made["james"], made["env"]["scene"]
    r = c.get("/next/v1/github", headers=james)
    assert r.status_code == 200, r.text
    gh = r.json()["github"]
    assert gh["hookUrl"] == "http://testserver/v1/hooks/github" and gh["connected"] and "pull_request" in gh["events"]
    assert gh["app"] == {"slug": "message-board", "owner": "pointman-ai", "url": "https://github.com/apps/message-board"}

    # connect it: the App's install link, then GitHub sends the person back
    r = c.post(f"{NEXT}/github/installations:connect", headers=james)
    assert r.status_code == 200, r.text
    links = r.json()["links"]
    assert links["installUrl"].startswith("https://github.com/apps/message-board/installations/new?state=")
    assert "client_id=Iv1.abc" in links["connectUrl"]
    back = c.get("/v1/github/installed", params={"code": "good-code", "installation_id": 77, "setup_action": "install",
                                                 "state": state_of(links["installUrl"])})
    assert back.status_code == 200, back.text
    (inst,) = c.get(f"{NEXT}/github/installations", headers=james).json()["installations"]
    assert (inst["id"], inst["account"], inst["accountKind"], inst["repos"]) == (
        {"value": "ghi_77"}, "pointman-ai", "ACCOUNT_KIND_ORGANIZATION", "REPOS_SELECTED")

    # the repos it covers, and a channel following one
    general = channel_id(c, made["env"]["james"], "general")
    (repo,) = c.get(f"{NEXT}/github/repos", headers=scene).json()["repos"]
    assert (repo["repo"], repo["private"], repo["account"]) == (REPO, True, "pointman-ai") and "followedIn" not in repo
    r = c.post(f"{NEXT}/github/follows", headers=james, json={"follow": {"repo": REPO, "channel": {"value": f"ch_{general}"}}})
    assert r.status_code == 201, r.text
    follow = r.json()["follow"]
    assert follow["id"]["value"].startswith("ghf_") and follow["repo"] == REPO and follow["createdAt"].endswith("Z")
    assert c.get(f"{NEXT}/github/follows", headers=james).json()["follows"] == [follow]
    assert c.get(f"{NEXT}/github/repos", headers=james).json()["repos"][0]["followedIn"] == [{"value": f"ch_{general}"}]
    r = c.post(f"{NEXT}/github/follows", headers=james, json={"follow": {"repo": "pointman-ai/elsewhere",
                                                                         "channel": {"value": f"ch_{general}"}}})
    assert r.status_code == c.post("/v1/workspaces/ws_1/github/follows", headers=james,
                                   json={"repo": "pointman-ai/elsewhere", "channel": f"ch_{general}"}).status_code != 201
    assert c.delete(f"{NEXT}/github/follows/{follow['id']['value']}", headers=james).status_code == 200
    assert c.get(f"{NEXT}/github/follows", headers=james).json() == {"linked": {}}
    assert c.delete(f"{NEXT}/github/follows/{follow['id']['value']}", headers=james).status_code == 404

    # a link's live state, for its pill
    r = c.get(f"{NEXT}/github/link", headers=scene, params={"url": f"https://github.com/{REPO}/pull/42"})
    assert r.status_code == 200, r.text
    link = r.json()["link"]
    assert (link["kind"], link["state"], link["number"], link["checks"], link["additions"]) == (
        "KIND_PULL", "STATE_OPEN", 42, "CHECKS_FAILING", 120)
    assert link["show"][0].startswith("PART_")
    assert c.get(f"{NEXT}/github/link", headers=scene, params={"url": "https://example.com/x"}).status_code == 422

    # disconnecting is an owner's or admin's
    assert c.delete(f"{NEXT}/github/installations/ghi_77", headers=scene).status_code == 403
    assert c.delete(f"{NEXT}/github/installations/ghi_77", headers=james).status_code == 200
    assert c.get(f"{NEXT}/github/installations", headers=james).json() == {}
    assert c.delete(f"{NEXT}/github/installations/ghi_77", headers=james).status_code == 404


def test_the_app_offered_once_and_a_repo_renamed(env, fake):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    assert "app" not in c.get("/next/v1/github", headers=james).json()["github"]
    r = c.post(f"{NEXT}/github/apps:offer", headers=james, json={"org": "pointman-ai"})
    assert r.status_code == 200, r.text
    thread = r.json()["thread"]["value"]
    assert r.json()["sentTo"]["value"].startswith("mem_") and thread.startswith("thr_")
    assert c.get(f"/v1/workspaces/ws_1/threads/{thread}", headers=james).json()["title"] == "Create the GitHub App"
    assert c.post(f"{NEXT}/github/apps:offer", headers=james, json={"org": "pointman-ai"}).status_code == 409
    assert c.post(f"{NEXT}/github/apps:offer", headers=james, json={"org": "../x"}).status_code == 422

    # a repo's rename is an owner's or admin's, through an app
    old, new = {"fromRepo": "jamescalam/message-board", "toRepo": REPO}, {}
    r = c.post(f"{NEXT}/github/repos:rename", headers=scene, json=old)
    assert r.status_code == 403 and "people" in r.text
    r = c.post(f"{NEXT}/github/repos:rename", headers=james, json={**old, "toRepo": "not a repo"})
    assert r.status_code == 422 and "to_repo" in r.text
    r = c.post(f"{NEXT}/github/repos:rename", headers=james, json=old)
    assert r.status_code == 200 and r.json() == new, r.text          # nothing kept under the old name yet

    # without the App's installation there's nothing to connect a link or an issue to: as /v1 says
    r = c.get(f"{NEXT}/github/link", headers=james, params={"url": f"https://github.com/{REPO}/pull/42"})
    assert r.status_code == c.get("/v1/workspaces/ws_1/github/link", headers=james,
                                  params={"url": f"https://github.com/{REPO}/pull/42"}).status_code >= 400
    assert c.get(f"{NEXT}/github/repos", headers=james).status_code == \
        c.get("/v1/workspaces/ws_1/github/repos", headers=james).status_code


def test_a_tasks_issue(env):  # noqa: F811
    c, james = env["client"], env["james"]
    c.post("/v1/workspaces/ws_1/items", json={"level": "project", "title": "Message Board", "key": "MB"}, headers=james)
    c.post("/v1/workspaces/ws_1/items", json={"level": "task", "title": "Typed", "parent": "MB"}, headers=james)
    r = c.post(f"{NEXT}/tasks/MB-1/github-issues", headers=james, json={"repo": REPO})
    v1 = c.post("/v1/workspaces/ws_1/items/MB-1/github-issue", headers=james, json={"repo": REPO})
    assert r.status_code == v1.status_code == 409 and "installed" in r.text, r.text   # no App on the repo's owner
    assert c.post(f"{NEXT}/tasks/MB-99/github-issues", headers=james, json={}).status_code == 404
    assert c.post(f"{NEXT}/tasks/MB-1/github-issues", headers=james, json={"repo": "nope"}).status_code == 422
    assert c.post(f"{NEXT}/tasks/MB-1/github-issues", headers=env["mac"], json={}).status_code == 403   # a node
