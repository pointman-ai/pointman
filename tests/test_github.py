"""GitHub's webhooks into core (server/github.py): signed deliveries from a followed repo post into
the channel following it, a thread per PR and issue."""

import hashlib
import hmac
import json

import pytest

from messageboard.server import github
from tests.test_board import channel_id, env  # noqa: F401  (env is a fixture)
from tests.test_v1 import app_token

SECRET = "hook-secret"
REPO = {"full_name": "jamescalam/message-board", "default_branch": "main"}
PR = {"number": 42, "title": "Extensions run", "html_url": "https://github.com/jamescalam/message-board/pull/42",
      "user": {"login": "jamescalam"}, "body": "Resolve as its own process. cc @shipwright", "draft": False,
      "base": {"ref": "main"}, "merged": False}


@pytest.fixture
def gh(env, monkeypatch):  # noqa: F811
    monkeypatch.setenv("MB_GITHUB_WEBHOOK_SECRET", SECRET)
    c = env["client"]
    james = app_token(env["data"], "james", "iPhone")
    ch = channel_id(c, env["james"], "general")
    r = c.post("/v1/workspaces/ws_1/github/follows", json={"repo": "jamescalam/message-board", "channel": f"ch_{ch}"},
               headers=james)
    assert r.status_code == 201, r.text
    deliveries = iter(range(1, 1000))

    def send(event: str, payload: dict, *, secret: str = SECRET, delivery: str | None = None):
        body = json.dumps({"repository": REPO, "sender": {"login": "jamescalam"}, **payload}).encode()
        sig = "sha256=" + hmac.new(secret.encode(), body, hashlib.sha256).hexdigest()
        return c.post("/v1/hooks/github", content=body, headers={
            "X-GitHub-Event": event, "X-Hub-Signature-256": sig, "Content-Type": "application/json",
            "X-GitHub-Delivery": delivery or f"d-{next(deliveries)}"})

    def threads():
        return c.get(f"/api/channels/{ch}/messages", headers=env["james"]).json()

    return {"send": send, "client": c, "james": james, "channel": ch, "env": env, "threads": threads}


def thread(gh, title_start: str) -> dict:
    c, env = gh["client"], gh["env"]
    msgs = gh["threads"]()
    items = msgs["messages"] if isinstance(msgs, dict) else msgs
    root = next(m for m in items if (m.get("title") or "").startswith(title_start))
    return c.get(f"/api/messages/{root['id']}/thread", headers=env["james"]).json()


def test_a_pr_gets_its_thread_and_its_life_goes_there(gh):
    send = gh["send"]
    assert send("pull_request", {"action": "opened", "pull_request": PR}).json() == {"ok": True, "posted": 1}
    send("pull_request_review", {"action": "submitted", "pull_request": PR, "review": {
        "state": "changes_requested", "body": "Please add tests", "user": {"login": "reviewer"},
        "html_url": PR["html_url"] + "#pullrequestreview-1"}})
    send("workflow_run", {"action": "completed", "workflow_run": {
        "name": "tests", "workflow_id": 7, "conclusion": "failure", "head_branch": "patchbay/x",
        "head_sha": "abcdef1234", "html_url": "https://github.com/jamescalam/message-board/actions/runs/1",
        "pull_requests": [{"number": 42}]}})
    send("workflow_run", {"action": "completed", "workflow_run": {
        "name": "tests", "workflow_id": 7, "conclusion": "success", "head_branch": "patchbay/x",
        "head_sha": "bcdef12345", "html_url": "https://github.com/jamescalam/message-board/actions/runs/2",
        "pull_requests": [{"number": 42}]}})
    send("pull_request", {"action": "synchronize", "pull_request": PR})            # new commits: quiet
    send("pull_request", {"action": "closed", "pull_request": {**PR, "merged": True,
                                                                 "merged_by": {"login": "jamescalam"}}})
    t = thread(gh, "#42 Extensions run")
    root = t["root"]
    assert root["body"].startswith("**PR opened** by jamescalam: https://github.com/jamescalam/message-board/pull/42")
    assert root["author"]["handle"] == "github"
    assert root["mentions"] == []          # "cc @shipwright" in the PR doesn't wake shipwright
    replies = [m["body"].split("\n")[0] for m in t["replies"]]
    assert replies[0].startswith("**Changes requested** by reviewer")
    assert replies[1].startswith("**CI failed:** tests on `abcdef1`")
    assert replies[2].startswith("**CI passing again:** tests on `bcdef12`")
    assert replies[3] == "**Merged** by jamescalam into `main`"
    assert len(replies) == 4


def test_pushes_to_main_and_releases(gh):
    send = gh["send"]
    commits = [{"message": f"Commit {i}\n\nbody", "url": f"https://github.com/jamescalam/message-board/commit/{i:07x}"}
               for i in range(10)]
    send("push", {"ref": "refs/heads/main", "commits": commits, "pusher": {"name": "james"},
                  "compare": "https://github.com/jamescalam/message-board/compare/a...b"})
    send("push", {"ref": "refs/heads/feature", "commits": commits[:1], "pusher": {"name": "james"}})   # not main
    t = thread(gh, "message-board: main")
    body = t["replies"][0]["body"]
    assert body.startswith("**10 commits** to `main` by james:")
    assert "- Commit 0 https://github.com/jamescalam/message-board/commit/0000000" in body
    assert "…and 2 more" in body
    send("release", {"action": "published", "release": {"tag_name": "v1.0", "name": "First",
                                                        "html_url": "https://github.com/x/y/releases/v1.0", "body": ""}})
    assert thread(gh, "message-board releases")["replies"][0]["body"].startswith("**Released v1.0**: First")


def test_issues_and_comments(gh):
    send = gh["send"]
    issue = {"number": 7, "title": "Crash on start", "html_url": "https://github.com/jamescalam/message-board/issues/7",
             "user": {"login": "someone"}, "body": "It crashes"}
    send("issues", {"action": "opened", "issue": issue})
    send("issue_comment", {"action": "created", "issue": issue, "comment": {
        "user": {"login": "jamescalam", "type": "User"}, "body": "Looking", "html_url": issue["html_url"] + "#c1"}})
    send("issue_comment", {"action": "created", "issue": issue, "comment": {
        "user": {"login": "dependabot", "type": "Bot"}, "body": "beep", "html_url": issue["html_url"] + "#c2"}})
    send("issues", {"action": "closed", "issue": {**issue, "state_reason": "not_planned"}})
    t = thread(gh, "#7 Crash on start")
    assert t["root"]["body"].startswith("**Issue opened** by someone")
    assert [m["body"].split(":")[0] for m in t["replies"]] == ["**jamescalam** commented", "**Closed** by jamescalam (not planned)"]


def test_signatures_retries_and_unfollowed_repos(gh):
    send = gh["send"]
    r = send("pull_request", {"action": "opened", "pull_request": PR}, secret="wrong")
    assert r.status_code == 401 and r.json()["error"]["code"] == "unauthenticated"
    r = gh["client"].post("/v1/hooks/github", content=b"{}", headers={"X-GitHub-Event": "push"})
    assert r.status_code == 401
    assert send("pull_request", {"action": "opened", "pull_request": PR}, delivery="same").json()["posted"] == 1
    assert send("pull_request", {"action": "opened", "pull_request": PR}, delivery="same").json()["posted"] == 0
    other = {"repository": {"full_name": "someone/else", "default_branch": "main"}}
    assert send("pull_request", {"action": "opened", "pull_request": PR, **other}).json()["posted"] == 0
    assert send("ping", {"zen": "Keep it logically awesome."}).json() == {"ok": True, "posted": 0}


def test_core_makes_its_own_secret(env, monkeypatch):  # noqa: F811
    monkeypatch.delenv("MB_GITHUB_WEBHOOK_SECRET", raising=False)
    c = env["client"]
    r = c.post("/v1/hooks/github", content=b"{}", headers={"X-GitHub-Event": "ping"})
    assert r.status_code == 401
    path = env["data"] / "github-webhook-secret"
    assert path.stat().st_mode & 0o777 == 0o600
    secret = path.read_text().strip()
    sig = "sha256=" + hmac.new(secret.encode(), b"{}", hashlib.sha256).hexdigest()
    r = c.post("/v1/hooks/github", content=b"{}", headers={"X-GitHub-Event": "ping", "X-Hub-Signature-256": sig})
    assert r.status_code == 202 and r.json() == {"ok": True, "posted": 0}


def test_follows(gh):
    c, james = gh["client"], gh["james"]
    follows = c.get("/v1/workspaces/ws_1/github/follows", headers=james).json()
    assert [(f["repo"], f["channel"]) for f in follows] == [("jamescalam/message-board", f"ch_{gh['channel']}")]
    bad = c.post("/v1/workspaces/ws_1/github/follows", json={"repo": "not a repo", "channel": f"ch_{gh['channel']}"},
                 headers=james)
    assert bad.status_code == 400
    status = c.get("/v1/github", headers=james).json()
    assert status["connected"] and status["hook_url"].endswith("/v1/hooks/github") and "workflow_run" in status["events"]
    assert c.delete(f"/v1/workspaces/ws_1/github/follows/{follows[0]['id']}", headers=james).status_code == 204
    assert c.get("/v1/workspaces/ws_1/github/follows", headers=james).json() == []


def test_quiet():
    assert github.quiet("cc @shipwright and @loupe") == "cc @⁠shipwright and @⁠loupe"
    assert github.verify(SECRET, b"x", "sha256=" + hmac.new(SECRET.encode(), b"x", hashlib.sha256).hexdigest())
    assert not github.verify(SECRET, b"x", "sha1=abc") and not github.verify("", b"x", "sha256=")
