"""Watching a PR's CI from a channel (server/github_watch.py): GithubWatchService's create (`pointman github-watches
create`, `/github-watches create`) by a person or an agent, or `/github watch <PR>` an agent posts over MCP, the
result posted where it was asked (a reply in that thread, or a post in the channel) with an @mention once every
check has finished. GitHub is the stand-in from test_github_app."""

from messageboard.server import db, github_app, github_watch
from tests.test_board import call, env, num  # noqa: F401  (env is a fixture)
from tests.test_github_app import REPO, connect, fake, made, signed  # noqa: F401  (fixtures)
from tests.test_typed_mcp import line
from tests.test_v1 import text_of

PR_URL = "https://github.com/pointman-ai/message-board/pull/42"
RUNNING = [{"name": "tests", "status": "in_progress", "conclusion": None, "started_at": "2026-10-05T05:00:00Z"}]
PASSED = [{"name": "tests", "status": "completed", "conclusion": "success",
           "started_at": "2026-10-05T05:00:00Z", "completed_at": "2026-10-05T05:06:00Z"}]
FAILED = PASSED + [{"name": "lint", "status": "completed", "conclusion": "failure",
                    "html_url": "https://github.com/pointman-ai/message-board/runs/9"}]


NEXT = "/v1/workspaces/ws_1"


def channel(made):
    """James's channel "CI" (CreateChannel), with his first post: (its id, that post's id)."""
    r = made["client"].post(f"{NEXT}/channels", headers=made["james"], json={
        "name": "CI", "blocks": [{"text": {"markdown": "Is #42 green?"}}]})
    assert r.status_code == 201, r.text
    return r.json()["channel"]["id"], r.json()["channel"]["lastPost"]["id"]


def say(made, ch, text):
    """James posts `text` in the channel (CreatePost)."""
    return made["client"].post(f"{NEXT}/posts", headers=made["james"], json={
        "channel": {"id": ch}, "blocks": [{"text": {"markdown": text}}]})


def watch(made, ch, pr, in_thread=None):
    """James watches the PR from the channel, or from a post's thread there (CreateGithubWatch), its note posted
    there."""
    return made["client"].post(f"{NEXT}/channels/{ch}/github-watches", headers=made["james"],
                               json={"pr": pr, **({"inThread": {"id": in_thread}} if in_thread else {})})


def note(made, r, status=201) -> str:
    """The note a watch's call posted where it was asked: its words (GetPost's text blocks)."""
    assert r.status_code == status, r.text
    return text_of(made["client"].get(f"{NEXT}/posts/{r.json()['post']['id']}", headers=made["james"]).json()["post"])


def refused(r) -> str:
    assert r.status_code == 400, r.text
    return r.json()["error"]["message"]


def didnt_run(made, r) -> str:
    """A refused command stays in the channel, with @board's "Didn't run: …" in its thread (MB-718): the words."""
    assert r.status_code == 201, r.text
    post = r.json()["post"]
    replies = made["client"].get(f"{NEXT}/posts", headers=made["james"],
                                 params={"in_thread": post["id"]}).json()["posts"]
    return replies[-1]["blocks"][0]["text"]["markdown"].removeprefix("Didn't run: ")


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
    ch, first = channel(made)
    fake.checks = RUNNING
    # asked in his first post's thread: the note and the result are replies there
    r = watch(made, ch, PR_URL, in_thread=first)
    assert note(made, r).startswith(f"👀 Watching CI on {PR_URL} at `abc1234` (1 check so far)")
    assert board_rows(made, "SELECT in_thread FROM messages WHERE id = ?", num(r.json()["post"]["id"])) == [
        {"in_thread": num(first)}]
    assert board_rows(made, "SELECT channel_id, in_thread FROM github_watches") == [
        {"channel_id": num(ch), "in_thread": num(first)}]
    # the same person, the same PR, the same channel: once is enough
    assert "already watching" in refused(watch(made, ch, "pointman-ai/message-board#42"))

    assert sync(made) == 0                     # still running: nothing posted, checked again in 30 s
    assert board_rows(made, "SELECT due_at FROM github_watches")[0]["due_at"] > db.now()

    # CI finishes: the webhook makes it due now, though no channel follows the repo
    fake.checks = PASSED
    signed(made["client"], "workflow_run", {"action": "completed", "installation": {"id": 77}, "workflow_run": {
        "name": "CI", "conclusion": "success", "head_sha": "abc1234", "head_branch": "pills", "workflow_id": 1,
        "pull_requests": [{"number": 42}]}})
    sync(made)                                 # (or core's own loop got there first)
    last = board_rows(made, """SELECT m.body, a.handle, m.channel_id, m.in_thread FROM messages m
                               JOIN members a ON a.id = m.author_id ORDER BY m.id DESC LIMIT 1""")[0]
    assert last == {"handle": "github", "body": f"@james ✅ CI passed on {PR_URL} (`abc1234`): 1 check in 6 min.",
                    "channel_id": num(ch), "in_thread": num(first)}
    mentioned = board_rows(made, """SELECT p.handle FROM mentions x JOIN members p ON p.id = x.member_id
                                    WHERE x.message_id = (SELECT MAX(id) FROM messages)""")
    assert mentioned == [{"handle": "james"}]
    assert board_rows(made, "SELECT result FROM github_watches")[0]["result"] == "passed"
    sync(made)
    assert len(board_rows(made, "SELECT id FROM messages WHERE body LIKE '%CI passed%'")) == 1   # never twice


def test_an_agent_watches_with_a_number_and_hears_what_failed(made):
    c, fake, scene = made["client"], made["fake"], made["env"]["scene"]
    connect(made)
    ch, _ = channel(made)
    # #42 alone: the channel follows one repo, so it's that repo's
    assert c.post("/v1/workspaces/ws_1/github/follows", headers=made["james"], json={"follow": {   # CreateGithubFollow
        "repo": "pointman-ai/message-board", "channel": {"id": ch}}}).status_code == 201
    fake.checks = RUNNING
    text, err = call(c, scene, "create_github_watch", channel=ch, pr="#42")
    assert not err and line(text, "number") == "42" and line(text, "repo") == "pointman-ai/message-board", text
    note = board_rows(made, f"SELECT body FROM messages WHERE id = {int(line(text, 'post').removeprefix('post_'))}")
    assert note[0]["body"].startswith(f"👀 Watching CI on {PR_URL} at `") and "with an @mention" in note[0]["body"]

    fake.checks = FAILED
    board_rows(made, "UPDATE github_watches SET due_at = 0")
    sync(made)
    last = board_rows(made, "SELECT body, in_thread FROM messages ORDER BY id DESC LIMIT 1")[0]
    assert last == {"body": f"@scene ❌ CI failed on {PR_URL} (`abc1234`): "
                            "[lint](https://github.com/pointman-ai/message-board/runs/9) (1 of 2 didn't pass).",
                    "in_thread": None}         # asked in the channel itself: a post there


def test_already_finished_unwatch_watching_and_mistakes(made):
    c, fake = made["client"], made["fake"]
    ch, _ = channel(made)
    # no App installed on the owner: nothing could arrive, so it says so
    assert "isn't installed on pointman-ai" in refused(watch(made, ch, PR_URL))
    connect(made)

    fake.checks = PASSED
    assert "already finished. ✅ CI passed" in note(made, watch(made, ch, PR_URL))
    assert board_rows(made, "SELECT * FROM github_watches") == []

    fake.checks = RUNNING
    w = watch(made, ch, PR_URL).json()["githubWatch"]
    listed = c.get(f"{NEXT}/channels/{ch}/github-watches", headers=made["james"]).json()["githubWatches"]
    assert [(x["repo"], x["number"]) for x in listed] == [("pointman-ai/message-board", 42)]
    r = c.delete(f"{NEXT}/channels/{ch}/github-watches/{w['id']}", headers=made["james"])
    assert note(made, r, 200).startswith("Stopped watching CI on")
    assert board_rows(made, "SELECT result FROM github_watches")[0]["result"] == "unwatched"

    for bad, says in (("nope", "a PR is"), ("https://github.com/torvalds/linux/pull/1", "isn't installed on torvalds")):
        assert says in refused(watch(made, ch, bad)), bad
    # posted, `/github watch` is no command of core's now: refused, and nothing is watched
    for text in (f"/github watch {PR_URL}", "/github unwatch", "/github watching"):
        assert didnt_run(made, say(made, ch, text)) == "/github takes one of: get", text
    r = c.post(f"{NEXT}/channels", headers=made["james"], json={                                 # CreateChannel
        "name": "x", "blocks": [{"text": {"markdown": f"/github watch {PR_URL}"}}]})
    assert r.status_code == 201, r.text           # (kept as written, with @board's why under it: MB-718)
    assert board_rows(made, "SELECT COUNT(*) AS n FROM github_watches WHERE done_at IS NULL") == [{"n": 0}]

    names = [x["name"] for x in c.get("/api/commands", headers=made["env"]["james"]).json()["commands"]]
    assert "github" not in names                        # (run now, as the API's get: an app this old can't)


def test_new_commits_move_the_watch_and_it_gives_up_in_the_end(made, monkeypatch):
    fake = made["fake"]
    connect(made)
    ch, _ = channel(made)
    fake.checks = RUNNING
    assert watch(made, ch, PR_URL).status_code == 201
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
    ch, _ = channel(made)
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
    assert watch(made, ch, PR_URL).status_code == 201                                         # the apps (/next)
    text, err = call_tool(made, ch, "pointman-ai/message-board#42")                            # agents (MCP)
    assert not err, text
    old_api = c.post(f"/api/channels/{num(ch)}/messages", json={"body": "/github watch " + PR_URL},   # the old /api
                     headers=made["env"]["james"])
    assert old_api.status_code == 400 and "already watching" in old_api.text
    assert asked and all(n == 0 for _, n in asked), asked


def call_tool(made, ch, pr):
    return call(made["client"], made["env"]["scene"], "create_github_watch", channel=ch, pr=pr)
