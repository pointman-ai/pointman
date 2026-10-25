"""A thread's watches of PRs' CI through the typed routes (TYPES-5): GithubWatchService's calls, over
github_watch.py (what /github watch, watching and unwatch were), posting its notes. GitHub is the stand-in from
test_github_app."""

from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_github_app import connect, fake, made  # noqa: F401  (fixtures)
from tests.test_github_watch import PASSED, PR_URL, RUNNING, thread

NEXT = "/v1/workspaces/ws_1"


def test_a_thread_watches_a_pr_through_the_typed_routes(made):  # noqa: F811
    c, james, scene, fake = made["client"], made["james"], made["env"]["scene"], made["fake"]
    thr, _ = thread(made)
    watches = f"{NEXT}/threads/{thr}/github-watches"
    # no App on the owner: nothing could be checked, so it says so (/v1's words), and watches nothing
    r = c.post(watches, headers=james, json={"pr": PR_URL})
    assert r.status_code == 400 and "isn't installed on pointman-ai" in r.text
    connect(made)
    fake.checks = RUNNING
    r = c.post(watches, headers=james, json={"pr": PR_URL})
    assert r.status_code == 201, r.text
    w = r.json()["githubWatch"]
    assert w["id"]["value"].startswith("ghw_") and w["thread"] == {"value": thr}
    assert (w["repo"], w["number"], w["sha"]) == ("pointman-ai/message-board", 42, "abc1234")
    assert w["askedBy"]["value"] in {m["id"]["value"] for m in r.json()["linked"]["members"]}
    note = c.get(f"{NEXT}/posts/{r.json()['post']['value']}", headers=james).json()["post"]
    assert note["blocks"][0]["text"]["markdown"].startswith(f"👀 Watching CI on {PR_URL} at `abc1234`")
    # an agent watches the same PR from here too; the same person twice is once (/v1's words)
    r = c.post(watches, headers=scene, json={"pr": "pointman-ai/message-board#42"})
    assert r.status_code == 201, r.text
    again = c.post(watches, headers=james, json={"pr": PR_URL})
    assert again.status_code == 400 and "already watching" in again.text
    listed = c.get(watches, headers=james).json()
    assert [x["askedBy"] for x in listed["githubWatches"]] == [w["askedBy"], r.json()["githubWatch"]["askedBy"]]
    assert {m["handle"] for m in listed["linked"]["members"]} == {"james", "scene"}
    # stopping one stops the thread's watch of that PR, for everyone, as /github unwatch does
    r = c.delete(f"{watches}/{w['id']['value']}", headers=scene)
    assert r.status_code == 200 and r.json()["post"]["value"].startswith("post_"), r.text
    assert c.get(watches, headers=james).json().get("githubWatches") is None
    assert c.delete(f"{watches}/{w['id']['value']}", headers=james).status_code == 404
    # CI already finished: the note says how, and nothing is watched
    fake.checks = PASSED
    r = c.post(watches, headers=james, json={"pr": PR_URL})
    assert r.status_code == 201 and "githubWatch" not in r.json() and r.json()["post"]["value"].startswith("post_")
    assert c.get(watches, headers=james).json().get("githubWatches") is None


def test_what_the_watch_routes_refuse(made):  # noqa: F811
    c, james = made["client"], made["james"]
    thr, _ = thread(made)
    watches = f"{NEXT}/threads/{thr}/github-watches"
    for bad in ({}, {"pr": ""}, {"pr": "two words"}):
        r = c.post(watches, headers=james, json=bad)
        assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == "pr", r.text
    assert c.post(watches, headers=james, json={"pr": "#42", "repo": "x"}).status_code == 400   # unknown field
    assert c.post(watches, headers=james, json={"pr": "not a pr"}).status_code == 422
    assert c.post(watches, headers=james, json={"pr": "nope"}).status_code == 400              # /v1: not a PR
    assert c.get(f"{NEXT}/threads/thr_999999/github-watches", headers=james).status_code == 404
    assert c.delete(f"{watches}/ghw_x", headers=james).status_code == 422
    # a node watches nothing, and doesn't list a thread's watches either (no /v1 route lets it)
    node = made["env"]["mac"]
    assert c.post(watches, headers=node, json={"pr": PR_URL}).status_code == 403
    assert c.get(watches, headers=node).status_code == 403
