"""Watching a PR's CI from a thread (server/github_watch.py): `/github watch <PR>` by a person in the
apps or an agent over MCP, the result posted in the thread with an @mention once every check has
finished. GitHub is the stand-in from test_github_app."""

from messageboard.server import db, github_app, github_watch
from tests.test_board import call, channel_id, env  # noqa: F401  (env is a fixture)
from tests.test_github_app import REPO, connect, fake, made, signed  # noqa: F401  (fixtures)

PR_URL = "https://github.com/pointman-ai/message-board/pull/42"
RUNNING = [{"name": "tests", "status": "in_progress", "conclusion": None, "started_at": "2026-10-05T05:00:00Z"}]
PASSED = [{"name": "tests", "status": "completed", "conclusion": "success",
           "started_at": "2026-10-05T05:00:00Z", "completed_at": "2026-10-05T05:06:00Z"}]
FAILED = PASSED + [{"name": "lint", "status": "completed", "conclusion": "failure",
                    "html_url": "https://github.com/pointman-ai/message-board/runs/9"}]


def thread(made):
    c = made["client"]
    ch = channel_id(c, made["env"]["james"], "general")
    r = c.post(f"/v1/workspaces/ws_1/channels/ch_{ch}/threads", json={"title": "CI", "text": "Is #42 green?"},
               headers=made["james"])
    assert r.status_code == 201, r.text
    return r.json()["id"], ch


def say(made, thr, text):
    return made["client"].post(f"/v1/workspaces/ws_1/threads/{thr}/posts", json={"text": text}, headers=made["james"])


def board_rows(made, sql, *args):
    conn = db.connect(made["env"]["data"] / "board.db")
    try:
        with db.transaction(conn):
            return [dict(r) for r in conn.execute(sql, args).fetchall()] if sql.lstrip().startswith("SELECT") \
                else conn.execute(sql, args).rowcount
    finally:
        conn.close()


def sync(made):
    return github_watch.sync_once(made["env"]["data"] / "board.db")


def test_a_person_watches_a_pr_and_hears_when_ci_passes(made):
    fake = made["fake"]
    connect(made)
    thr, _ = thread(made)
    fake.checks = RUNNING
    r = say(made, thr, f"/github watch {PR_URL}")
    assert r.status_code == 201, r.text
    assert r.json()["text"].startswith(f"👀 Watching CI on {PR_URL} at `abc1234` (1 check so far)")
    # the same person, the same PR, the same thread: once is enough
    again = say(made, thr, "/github watch pointman-ai/message-board#42")
    assert again.status_code == 400 and "already watching" in again.json()["error"]["message"]

    assert sync(made) == 0                     # still running: nothing posted, checked again in 30 s
    assert board_rows(made, "SELECT due_at FROM github_watches")[0]["due_at"] > db.now()

    # CI finishes: the webhook makes it due now, though no channel follows the repo
    fake.checks = PASSED
    signed(made["client"], "workflow_run", {"action": "completed", "installation": {"id": 77}, "workflow_run": {
        "name": "CI", "conclusion": "success", "head_sha": "abc1234", "head_branch": "pills", "workflow_id": 1,
        "pull_requests": [{"number": 42}]}})
    sync(made)                                 # (or core's own loop got there first)
    last = board_rows(made, """SELECT m.body, a.handle FROM messages m JOIN members a ON a.id = m.author_id
                               ORDER BY m.id DESC LIMIT 1""")[0]
    assert last == {"handle": "github", "body": f"@james ✅ CI passed on {PR_URL} (`abc1234`): 1 check in 6 min."}
    mentioned = board_rows(made, """SELECT p.handle FROM mentions x JOIN members p ON p.id = x.member_id
                                    WHERE x.message_id = (SELECT MAX(id) FROM messages)""")
    assert mentioned == [{"handle": "james"}]
    assert board_rows(made, "SELECT result FROM github_watches")[0]["result"] == "passed"
    sync(made)
    assert len(board_rows(made, "SELECT id FROM messages WHERE body LIKE '%CI passed%'")) == 1   # never twice


def test_an_agent_watches_with_a_number_and_hears_what_failed(made):
    c, fake, scene = made["client"], made["fake"], made["env"]["scene"]
    connect(made)
    thr, ch = thread(made)
    # #42 alone: the channel follows one repo, so it's that repo's
    assert c.post("/v1/workspaces/ws_1/github/follows", json={"repo": "pointman-ai/message-board", "channel": f"ch_{ch}"},
                  headers=made["james"]).status_code == 201
    fake.checks = RUNNING
    tid = int(thr.removeprefix("thr_"))
    text, err = call(c, scene, "post_message", thread_id=tid, text="/github watch #42")
    assert not err and text.startswith("Watching [") and "wakes you" in text

    fake.checks = FAILED
    board_rows(made, "UPDATE github_watches SET due_at = 0")
    sync(made)
    body = board_rows(made, "SELECT body FROM messages ORDER BY id DESC LIMIT 1")[0]["body"]
    assert body == (f"@scene ❌ CI failed on {PR_URL} (`abc1234`): "
                    "[lint](https://github.com/pointman-ai/message-board/runs/9) (1 of 2 didn't pass).")


def test_already_finished_unwatch_watching_and_mistakes(made):
    c, fake = made["client"], made["fake"]
    thr, _ = thread(made)
    # no App installed on the owner: nothing could arrive, so it says so
    r = say(made, thr, f"/github watch {PR_URL}")
    assert r.status_code == 400 and "isn't installed on pointman-ai" in r.json()["error"]["message"]
    connect(made)

    fake.checks = PASSED
    r = say(made, thr, f"/github watch {PR_URL}")
    assert r.status_code == 201 and "already finished. ✅ CI passed" in r.json()["text"]
    assert board_rows(made, "SELECT * FROM github_watches") == []

    fake.checks = RUNNING
    assert say(made, thr, f"/github watch {PR_URL}").status_code == 201
    listed = say(made, thr, "/github watching").json()["text"]
    assert PR_URL in listed and "@⁠james" in listed          # named, not mentioned
    assert say(made, thr, "/github unwatch #42").status_code == 400     # #42 alone: which repo?
    assert "Stopped watching CI on" in say(made, thr, "/github unwatch").json()["text"]
    assert board_rows(made, "SELECT result FROM github_watches")[0]["result"] == "unwatched"

    for bad, says in (("/github", "usage"), ("/github watch", "which PR"), ("/github watch nope", "a PR is"),
                      ("/github watch https://github.com/torvalds/linux/pull/1", "isn't installed on torvalds")):
        r = say(made, thr, bad)
        assert r.status_code == 400 and says in r.json()["error"]["message"], (bad, r.text)
    # a new thread can't hold a watch's result before it exists
    ch = channel_id(c, made["env"]["james"], "general")
    r = c.post(f"/v1/workspaces/ws_1/channels/ch_{ch}/threads", json={"title": "x", "text": f"/github watch {PR_URL}"},
               headers=made["james"])
    assert r.status_code == 400

    names = [x["name"] for x in c.get("/api/commands", headers=made["env"]["james"]).json()["commands"]]
    assert "github" in names


def test_new_commits_move_the_watch_and_it_gives_up_in_the_end(made, monkeypatch):
    fake = made["fake"]
    connect(made)
    thr, _ = thread(made)
    fake.checks = RUNNING
    say(made, thr, f"/github watch {PR_URL}")
    real = github_app.call

    def moved(method, path, **kw):            # the PR got a new commit
        r = real(method, path.replace("/commits/def5678/", "/commits/abc1234/"), **kw)
        if path.endswith("/pulls/42"):
            r.json()["head"]["sha"] = "def5678"
            import httpx
            return httpx.Response(200, json={**r.json(), "head": {"sha": "def5678"}})
        return r
    monkeypatch.setattr(github_app, "call", moved)
    board_rows(made, "UPDATE github_watches SET due_at = 0")
    assert sync(made) == 0
    assert board_rows(made, "SELECT sha FROM github_watches")[0]["sha"] == "def5678"

    board_rows(made, "UPDATE github_watches SET due_at = 0, created_at = created_at - 7 * 3600")
    sync(made)
    body = board_rows(made, "SELECT body FROM messages ORDER BY id DESC LIMIT 1")[0]["body"]
    assert body.startswith("@james ⏱ Stopped watching CI on") and "6 hours" in body


def test_parse():
    assert github_watch.parse("/github watch #12\nsome notes") == ("watch", "#12")
    assert github_watch.parse("/GitHub watching") == ("watching", None)
    assert github_watch.parse("/githubber") is None and github_watch.parse("hi /github") is None
    assert REPO["full_name"] == "pointman-ai/message-board"


def test_github_is_asked_outside_the_posting_transaction(made, monkeypatch):
    """On Postgres every write holds the board's one writer lock: a slow GitHub mustn't hold up every
    post (shipwright, 649 [2494]). Each path asks GitHub before its transaction opens."""
    import contextlib
    import threading

    c, fake = made["client"], made["fake"]
    connect(made)
    thr, _ = thread(made)
    inside = threading.local()
    real_tx, real_call = db.transaction, github_app.call

    @contextlib.contextmanager
    def tracked(conn):
        inside.n = getattr(inside, "n", 0) + 1
        try:
            with real_tx(conn) as x:
                yield x
        finally:
            inside.n -= 1

    asked = []

    def call(method, path, **kw):
        asked.append((path, getattr(inside, "n", 0)))
        return real_call(method, path, **kw)

    monkeypatch.setattr(db, "transaction", tracked)
    monkeypatch.setattr(github_app, "call", call)
    fake.checks = RUNNING
    assert say(made, thr, f"/github watch {PR_URL}").status_code == 201                       # the apps (/v1)
    text, err = call_tool(made, thr, "/github watch pointman-ai/message-board#42")             # agents (MCP)
    assert not err, text
    tid = int(thr.removeprefix("thr_"))
    old_api = c.post(f"/api/threads/{tid}/posts", json={"body": "/github watch " + PR_URL},     # the old /api
                     headers=made["env"]["james"])
    assert old_api.status_code == 400 and "already watching" in old_api.text
    assert asked and all(n == 0 for _, n in asked), asked


def call_tool(made, thr, text):
    return call(made["client"], made["env"]["scene"], "post_message", thread_id=int(thr.removeprefix("thr_")), text=text)
