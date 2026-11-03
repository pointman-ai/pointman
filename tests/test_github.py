"""GitHub's webhooks into core (server/github.py): signed deliveries from a followed repo post into
the channel following it, a thread per PR and issue: a post that starts with its title, its life the replies."""

import hashlib
import hmac
import json

import pytest

from messageboard.server import db, github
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
    r = c.post("/v1/workspaces/ws_1/github/follows", headers=james, json={"follow": {   # CreateGithubFollow
        "repo": "jamescalam/message-board", "channel": {"id": f"ch_{ch}"}}})
    assert r.status_code == 201, r.text
    deliveries = iter(range(1, 1000))

    def send(event: str, payload: dict, *, secret: str = SECRET, delivery: str | None = None):
        body = json.dumps({"repository": REPO, "sender": {"login": "jamescalam"}, **payload}).encode()
        sig = "sha256=" + hmac.new(secret.encode(), body, hashlib.sha256).hexdigest()
        return c.post("/v1/hooks/github", content=body, headers={
            "X-GitHub-Event": event, "X-Hub-Signature-256": sig, "Content-Type": "application/json",
            "X-GitHub-Delivery": delivery or f"d-{next(deliveries)}"})

    return {"send": send, "client": c, "james": james, "channel": ch, "env": env}


def thread(gh, title: str) -> dict:
    """The thread in the following channel whose first post's first line is `title`: that post (its words after the
    title) and its replies, each {body, author, mentions}."""
    conn = db.connect(gh["env"]["data"] / "board.db")
    try:
        def post(m) -> dict:
            mentions = [r[0] for r in conn.execute("""SELECT p.handle FROM mentions x JOIN members p ON p.id = x.member_id
                                                      WHERE x.message_id = ?""", (m["id"],))]
            return {"body": m["body"], "author": m["handle"], "mentions": mentions}
        first = next(m for m in conn.execute("""SELECT m.*, a.handle FROM messages m JOIN members a ON a.id = m.author_id
                                                WHERE m.channel_id = ? AND m.in_thread IS NULL ORDER BY m.id""",
                                             (gh["channel"],)) if m["body"].split("\n", 1)[0] == title)
        replies = conn.execute("""SELECT m.*, a.handle FROM messages m JOIN members a ON a.id = m.author_id
                                  WHERE m.in_thread = ? ORDER BY m.id""", (first["id"],)).fetchall()
        root = post(first)
        return {"root": {**root, "body": root["body"].split("\n\n", 1)[1]}, "replies": [post(r) for r in replies]}
    finally:
        conn.close()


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
    assert root["author"] == "github"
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
    big = gh["client"].post("/v1/hooks/github", content=b"x" * (6 << 20), headers={"X-GitHub-Event": "push"})
    assert big.status_code == 413


def test_not_connected_without_a_secret(env, monkeypatch):  # noqa: F811
    monkeypatch.delenv("MB_GITHUB_WEBHOOK_SECRET", raising=False)
    r = env["client"].post("/v1/hooks/github", content=b"{}", headers={"X-GitHub-Event": "push"})
    assert r.status_code == 503 and r.json()["error"]["code"] == "not_connected"
    # core never makes a secret of its own: it comes from its environment, or there's none
    assert not list(env["data"].glob("*github*"))


def test_follows(gh):
    c, james = gh["client"], gh["james"]
    follows = c.get("/v1/workspaces/ws_1/github/follows", headers=james).json()["follows"]       # ListGithubFollows
    channel = {"id": f"ch_{gh['channel']}", "name": "general"}
    assert [(f["repo"], f["channel"]) for f in follows] == [("jamescalam/message-board", channel)]
    bad = c.post("/v1/workspaces/ws_1/github/follows", headers=james, json={"follow": {"repo": "not a repo",
                                                                               "channel": channel}})
    assert bad.status_code == 422 and bad.json()["error"]["violations"][0]["field"] == "follow.repo", bad.text
    status = c.get("/v1/github", headers=james).json()["github"]                                 # GetGithub
    assert status["connected"] and status["hookUrl"].endswith("/v1/hooks/github") and "workflow_run" in status["events"]
    r = c.delete(f"/v1/workspaces/ws_1/github/follows/{follows[0]['id']}", headers=james)
    assert r.status_code == 200, r.text                                                        # DeleteGithubFollow
    assert "follows" not in c.get("/v1/workspaces/ws_1/github/follows", headers=james).json()


def test_quiet():
    assert github.quiet("cc @shipwright and @loupe") == "cc @⁠shipwright and @⁠loupe"
    assert github.verify(SECRET, b"x", "sha256=" + hmac.new(SECRET.encode(), b"x", hashlib.sha256).hexdigest())
    assert not github.verify(SECRET, b"x", "sha1=abc") and not github.verify("", b"x", "sha256=")
