"""ListInbox, ListNeedsYou and ListAsked answer the same on both cores (MB-1048): with MB_TEST_CORE=rust, each read
here is the Rust core's and is checked against Python's for the same request on the same database (its posts, their
blocks and what's around them, the pages, and Linked), for a person and an agent."""

import json
import re

import httpx
import pytest

from messageboard.server import db
from tests import both_cores
from tests.fake_waker import open_run
from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_ext_commands import claim_and_finish, installed, tally  # noqa: F401  (tally is a fixture)
from tests.test_needs import sql
from tests.test_permissions import RULE
from tests.test_terminals import OPTIONS
from tests.test_text_refs import project, task
from tests.test_typed_secrets import machines
from tests.test_typed_workflows import CI
from tests.test_workflows import made_channels

W = "/v1/workspaces/ws_1"


def ok(r, status=200) -> dict:
    assert r.status_code == status, r.text
    return r.json() if r.content else {}


def same(c, who, path: str, cut=lambda a: a) -> dict:
    """GET `path`'s answer; on the Rust core, the same as Python's core gives (both through `cut`)."""
    r = c.get(path, headers=who)
    got = ok(r)
    if both_cores.LIVE:
        (core,) = both_cores.LIVE.values()
        assert r.headers["x-pointman-core"] == "rust", path
        python = httpx.get(core.python.url + path, headers=who)
        assert python.headers["x-pointman-core"] == "python"
        assert cut(ms(got)) == cut(ms(python.json())), path
    return got


def ms(answer: dict) -> dict:
    """An answer with its times cut to milliseconds: Python writes a time it keeps as a float (a linked post's
    createdAt) with its float's nanoseconds, Rust with milliseconds (rust-core.md, "Not the same yet")."""
    def cut(m) -> str:
        frac = (m[2] or ".")[1:].ljust(3, "0")
        return m[1] + ("" if frac == "000" else "." + frac) + 'Z"'

    text = re.sub(r'(T\d\d:\d\d:\d\d)(\.\d{1,3})?\d*Z"', cut, json.dumps(answer))
    return json.loads(text)


def post(c, who, where: str, *blocks, **more) -> str:
    at = {"inThread": {"id": where}} if where.startswith("post_") else {"channel": {"id": where}}
    blocks = [{"text": {"markdown": b}} if isinstance(b, str) else b for b in blocks]
    return ok(c.post(f"{W}/posts", headers=who, json={**at, "blocks": blocks, **more}), 201)["post"]["id"]


def board(env) -> dict:
    """Posts for james and scene of every reason, block and reference the readers draw."""
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    project(c, james)
    open_task, done_task = task(c, james, "Voice picker"), task(c, james, "Old one")
    ok(c.patch(f"{W}/tasks/{done_task['ref']}", headers=james,
               json={"changes": {"work": {"state": {"name": "Done"}}}}))
    ch = ok(c.post(f"{W}/channels", headers=james, json={"name": "Set", "blocks": [{"text": {"markdown": "Root"}}]}),
            201)["channel"]["id"]
    for who in (scene, editor):
        ok(c.post(f"{W}/channels/{ch}:join", json={}, headers=who))
    secret_dm = ok(c.post(f"{W}/dms:open", headers=james, json={"members": [{"name": "editor"}]}))["channel"]["id"]
    hidden = post(c, james, secret_dm, "just us")
    n = ch.split("_")[1]
    first = post(c, james, ch, "Can you re-light the set? @scene")
    refs = (f"🎙 @scene @editor {open_task['ref']} and {done_task['ref']} need [{first.split('_')[1]}], "
            f"pointman://channel/{n}, pointman://channel/{secret_dm.split('_')[1]}?post={hidden.split('_')[1]}, "
            f"https://github.com/pointman-ai/pointman/pull/42, https://github.com/a/b/commit/0123456789abcdef "
            f"and https://example.com/docs/ — please check")
    rich = post(c, editor, ch, "## Heading", refs,
                {"layout": {"stack": {"children": [{"text": {"markdown": "inside @scene"}},
                                                   {"code": {"source": {"text": "x = 1", "language": "python"}}}]}}},
                {"chart": {"type": "TYPE_TABLE", "title": "T", "data": {"columns": ["a"], "rows": [["1"]],
                                                                        "rowIds": ["r1"]}}},
                tasks=[{"name": open_task["ref"]}], links=["https://example.org/x"])
    asked = post(c, scene, ch, "@james which one?",
                 {"ask": {"choice": {"options": ["Red", "Blue"], "pick": 2}}})
    post(c, scene, ch, "@james could you check the build?")
    post(c, scene, ch, "@james is it done?")
    needs = post(c, scene, ch, "Sign in, please", needs=[{"name": "james"}])
    reply = post(c, editor, first, "on it @james")
    post(c, scene, first, "me too")
    post(c, james, ch, "a reply to scene", replyTo={"id": asked})
    post(c, editor, secret_dm, "hello james")
    machines(env)
    ok(c.post(f"{W}/secrets/GRAFANA_API_KEY:ask", headers=scene, json={"why": "the boards", "channel": {"id": ch}}))
    picked = post(c, scene, ch, "@james pick a light", {"ask": {"choice": {"options": ["Key", "Fill", "Rim"]}}})
    ok(c.post(f"{W}/decisions/{picked}:answer", headers=james, json={"choice": 3}))
    post(c, scene, ch, "@james the tabs: pointman://machine/studio and pointman://machine/gone",
         {"layout": {"stack": {"horizontal": True, "children": [
             {"text": {"markdown": "Part", "heading": {"level": 3}}},
             {"layout": {"stack": {"children": [{"text": {"markdown": "deep @james"}}]}}}]}}})
    for who, emoji in ((james, "👍"), (editor, "👍"), (scene, "🎉")):
        ok(c.post(f"{W}/posts/{rich}/reactions", headers=who, json={"emoji": emoji}), 201)
    ok(c.post(f"{W}/posts/{first}:pin", headers=james, json={"withThread": True}))
    ok(c.post(f"{W}/follows:complete", headers=james, json={"post": {"id": first}}))
    return {"channel": ch, "rich": rich, "asked": asked, "needs": needs, "reply": reply, "dm": secret_dm}


@pytest.mark.both_cores
def test_the_inbox_on_both_cores(env):  # noqa: F811
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    made = board(env)
    for who in (james, scene, editor, env["mac"]):
        got = same(c, who, f"{W}/inbox")
        assert len(got.get("activity", [])) == len(got.get("items", []))
    got = same(c, scene, f"{W}/inbox")
    rich = next(i for i, x in enumerate(got["items"]) if x["post"]["id"] == made["rich"])
    states = {r["written"]: r["state"] for r in got["activity"][rich]["refs"]}
    assert "STATE_NO_ACCESS" in states.values(), states
    # a mention in a DM scene isn't in: its post is in scene's inbox, its channel's card isn't in Linked
    hidden = post(c, james, made["dm"], "@scene see this")
    got = same(c, scene, f"{W}/inbox")
    assert hidden in [i["post"]["id"] for i in got["items"]]
    assert made["dm"] not in [x["id"] for x in got["linked"]["channels"]]
    # a page at a time, and since a time
    first = same(c, james, f"{W}/inbox?limit=2")
    assert len(first["items"]) == 2 and first["page"]["next"]
    same(c, james, f"{W}/inbox?limit=2&after={first['page']['next']}")
    same(c, james, f"{W}/inbox?since=2020-01-01T00:00:00Z")
    assert "items" not in same(c, james, f"{W}/inbox?since=2999-01-01T00:00:00.123456789Z")
    same(c, james, f"{W}/inbox?after=post_1")


def one(env, statement: str):
    """A statement's first column of its first row (an id it made)."""
    conn = db.connect(env["data"] / "board.db")
    try:
        return conn.execute(statement).fetchone()[0]
    finally:
        conn.close()


@pytest.mark.both_cores
def test_the_cards_each_post_draws_from_its_record_on_both_cores(tally):  # noqa: F811
    """Each card the renderer draws from its own record (an extension's answer, a sign-in, a secret's form with its
    fields, a permission card, a terminal's question, a /spawn card), and refs to a call, a run, a job, an approval
    and an extension, as both cores draw them in the inbox."""
    env, c, james, scene = tally, tally["client"], tally["james"], tally["scene"]
    ch = board(env)["channel"]
    n = ch.split("_")[1]
    studio = one(env, "SELECT id FROM machines WHERE name = 'studio'")
    # a sign-in to an extension put to james, as mcp_access._extension keeps it
    signin = post(c, scene, ch, "@james Add **Tally** to count the takes?",
                  {"ask": {"choice": {"options": ["Add Tally", "Not now"]}}})
    one(env, f"UPDATE messages SET meta = CAST(CAST(meta AS jsonb) || jsonb_build_object('access', jsonb_build_object("
             f"'agent', author_id, 'server', 'tally', 'extension', true, 'machine', 'studio')) AS text) "
             f"WHERE id = {signin.split('_')[1]} RETURNING id")
    # an extension's answers: one done, one running
    installed(env)
    answers = [post(c, env["iphone"], ch, f"/tally bump {count}") for count in (3, 4)]
    job = claim_and_finish(env, "tally.bump", status="done", result={"text": "Counted 3."})["id"]
    # a form of several values with a title, then stored by james
    ok(c.post(f"{W}/secrets/browser.studio:ask", headers=scene, json={
        "why": "the studio's sign-in", "title": "Studio sign-in", "channel": {"id": ch},
        "fields": [{"name": "URL", "plain": True}, {"name": "PASSWORD", "title": "Password"},
                   {"name": "CODE", "optional": True}]}))
    one(env, "UPDATE messages SET meta = CAST(jsonb_set(jsonb_set(CAST(meta AS jsonb), '{secret_request,status}', "
             "'\"stored\"'), '{secret_request,stored_by}', '\"james\"') AS text) "
             "WHERE CAST(meta AS jsonb) #>> '{secret_request,name}' = 'browser.studio' RETURNING id")
    # a permission card and a terminal's question, both scene's on studio, and a /spawn card
    one(env, f"UPDATE members SET wake_machine_id = {studio} WHERE handle = 'scene' RETURNING id")
    ok(c.post(f"{W}/permissions", headers=scene, json={"rule": RULE, "list": "PERMISSION_LIST_ALLOW",
                                                       "why": "the key stops asking", "channel": {"id": ch}}), 201)
    open_run(env["data"], "scene", int(signin.split("_")[1]))
    for route, session in (("resident", {"handle": "scene", "state": "blocked"}),
                           ("sessions", {"session_id": "S1", "name": "x", "cwd": "/tmp", "status": "idle", "pid": 1})):
        ok(c.post(f"/api/agent/{route}", headers=env["mac"], json={"machine": "studio", "sessions": [session]}))
    ok(c.post("/v1/node/questions", headers=env["mac"], json={
        "handle": "scene", "pane": "w1:p2", "kind": "permission", "options": OPTIONS,
        "text": "Bash command\n  rm -rf build\nDo you want to proceed?"}))
    spawned = post(c, james, ch, "/spawn helper claude studio\nCount the takes, then tell @scene.")
    # ready, its resident pane working: its live state (MB-1152)
    one(env, f"UPDATE messages SET meta = CAST(jsonb_set(CAST(meta AS jsonb), '{{spawn,status}}', '\"ready\"') AS text) "
             f"WHERE id = {spawned.split('_')[1]} RETURNING id")
    one(env, f"INSERT INTO resident_sessions (machine_id, member_id, state, updated_at) SELECT {studio}, id, 'working', 1 "
             f"FROM members WHERE handle = 'helper' RETURNING member_id")
    # refs to records of each kind: open, done or not the reader's (one that isn't there isn't a ref)
    run = one(env, f"INSERT INTO agent_runs (member_id, channel_id, status, started_at) SELECT id, {n}, 'done', 1 "
                   f"FROM members WHERE handle = 'scene' RETURNING id")
    call = one(env, f"INSERT INTO calls (workspace_id, channel_id, machine_id, state, started_by, started_at, "
                    f"updated_at) SELECT 1, {n}, {studio}, 'live', id, 1, 1 FROM members WHERE handle = 'james' "
                    f"RETURNING id")
    approvals = [one(env, f"INSERT INTO approvals (workspace_id, person_id, asked_by, command, summary, routes, lim, "
                          f"state, created_at, expires_at) SELECT 1, id, 'scene', 'x', 'x', '[]', 1, '{state}', 1, "
                          f"{expires} FROM members WHERE handle = '{who}' RETURNING id")
                 for who, state, expires in (("james", "pending", 4e9), ("james", "pending", 2), ("editor", "used", 0))]
    refs = post(c, scene, ch, f"@james job_{job} job_99 run_{run} run_99 call_{call} call_99 "
                              + " ".join(f"apr_{a}" for a in approvals)
                              + " pointman://extension/tally pointman://extension/nope")
    # each card mentions its reader, so it's in their inbox: james's own posts scene, scene's question james
    question = one(env, "SELECT MAX(id) FROM messages WHERE kind = 'question'")
    for post_id, who in [(p, "scene") for p in (*answers, spawned)] + [(f"post_{question}", "james")]:
        one(env, f"INSERT INTO mentions (message_id, member_id) SELECT {post_id.split('_')[1]}, id FROM members "
                 f"WHERE handle = '{who}' RETURNING message_id")
    got, theirs = same(c, james, f"{W}/inbox"), same(c, scene, f"{W}/inbox")
    blocks = [b for x in got["items"] + theirs["items"] for b in x["post"]["blocks"]]
    asks = [b["ask"] for b in blocks if "ask" in b]
    assert {b["extensionAnswer"].get("state") for b in blocks if "extensionAnswer" in b} == {
        "STATE_DONE", "STATE_RUNNING"}
    assert [(b["spawn"]["state"], b["spawn"]["live"]) for b in blocks if "spawn" in b] == [("STATE_READY", "LIVE_WORKING")]
    assert any(a.get("choice", {}).get("signIn") for a in asks)
    assert any(a.get("secret", {}).get("title") == "Studio sign-in" and a.get("answer") for a in asks)
    assert any("permission" in a for a in asks) and any("question" in a for a in asks), asks
    at = next(i for i, x in enumerate(got["items"]) if x["post"]["id"] == refs)
    states = {r["written"]: r["state"] for r in got["activity"][at]["refs"]}
    assert states == {"@james": "STATE_OPEN", f"job_{job}": "STATE_DONE", f"run_{run}": "STATE_DONE",
                      f"call_{call}": "STATE_OPEN", f"apr_{approvals[0]}": "STATE_OPEN",
                      f"apr_{approvals[1]}": "STATE_DONE", f"apr_{approvals[2]}": "STATE_NO_ACCESS",
                      "pointman://extension/tally": "STATE_OPEN"}, states


@pytest.mark.both_cores
def test_needs_you_and_asked_on_both_cores(env):  # noqa: F811
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    made = board(env)
    ch = made["channel"]
    # an ask answered in the channel, one cleared, one a post of scene's own that mentions james with its handle
    old = post(c, scene, ch, "@james would you look at the lights?")
    post(c, james, ch, "done, @scene")
    later = post(c, scene, ch, "@james `please` is in code, and so is ```could you``` here")
    cleared = post(c, scene, ch, "@james please merge it")
    ok(c.post(f"{W}/needsYou:clear", headers=james, json={"post": {"id": cleared}}))
    # runs james's posts woke: one stuck, one whose machine went quiet
    stuck, offline = post(c, james, ch, "@scene go"), post(c, james, ch, "@editor go")
    # asked after james's last post here, so still open
    choice = post(c, scene, ch, "@james which lens?", {"ask": {"choice": {"options": ["35", "50"]}}})
    spend = post(c, scene, ch, "Approve the spend, please", needs=[{"name": "james"}])
    # cards: a secret stored and a permission approved leave Needs you at once, open ones stay (MB-1100)
    for name in ("SLACK_TOKEN", "LINEAR_KEY"):
        ok(c.post(f"{W}/secrets/{name}:ask", headers=scene, json={"why": "the bot", "channel": {"id": ch}}))
    sql(env, "UPDATE members SET wake_machine_id = (SELECT id FROM machines WHERE name = 'studio') "
             "WHERE handle = 'scene'")
    for rule in (RULE, "Bash(make test)"):
        ok(c.post(f"{W}/permissions", headers=scene, json={"rule": rule, "list": "PERMISSION_LIST_ALLOW",
                                                           "why": "it stops asking", "channel": {"id": ch}}), 201)
    card = {name: f"post_{one(env, f'SELECT id FROM messages WHERE {where}')}" for name, where in (
        ("stored", "CAST(meta AS jsonb) #>> '{secret_request,name}' = 'SLACK_TOKEN'"),
        ("secret", "CAST(meta AS jsonb) #>> '{secret_request,name}' = 'LINEAR_KEY'"),
        ("approved", f"id = (SELECT message_id FROM permission_requests WHERE rule = '{RULE}')"),
        ("permission", "id = (SELECT message_id FROM permission_requests WHERE rule = 'Bash(make test)')"))}
    sql(env, "UPDATE messages SET meta = CAST(jsonb_set(CAST(meta AS jsonb), '{secret_request,status}', "
             "'\"stored\"') AS text) WHERE CAST(meta AS jsonb) #>> '{secret_request,name}' = 'SLACK_TOKEN'")
    sql(env, "UPDATE permission_requests SET state = 'approved' WHERE rule = ?", (RULE,))
    sql(env, "INSERT INTO machines (name, created_at) VALUES ('quiet', 0)")
    sql(env, "INSERT INTO agents (name, last_seen) VALUES ('quiet', 1)")
    sql(env, "UPDATE members SET wake_machine_id = (SELECT id FROM machines WHERE name = 'quiet') "
             "WHERE handle = 'editor'")
    for who, at, trigger in (("scene", 1, stuck), ("editor", 2_000_000_000, offline)):
        sql(env, f"INSERT INTO agent_runs (member_id, channel_id, trigger_message_id, status, started_at) "
                 f"SELECT id, {ch.split('_')[1]}, {trigger.split('_')[1]}, 'running', {at} FROM members "
                 f"WHERE handle = '{who}'")
    for who in (james, scene, editor, env["mac"]):
        needs, asked = same(c, who, f"{W}/needsYou"), same(c, who, f"{W}/asked")
        assert len(needs.get("activity", [])) == len(needs.get("items", []))
        assert len(asked.get("activity", [])) == len(asked.get("items", []))
    needs, asked = same(c, james, f"{W}/needsYou"), same(c, james, f"{W}/asked")
    kinds = {i["post"]["id"]: i["kind"] for i in needs["items"]}
    assert kinds[stuck] == "KIND_STUCK" and kinds[offline] == "KIND_OFFLINE" and kinds[choice] == "KIND_DECISION", kinds
    assert kinds[card["secret"]] == kinds[card["permission"]] == "KIND_DECISION", kinds
    assert not {card["stored"], card["approved"]} & set(kinds), kinds
    waiting = [i["post"]["id"] for i in asked["items"]]
    assert spend in waiting and not {old, cleared, later} & set(waiting)
    assert waiting == sorted(waiting, key=lambda p: int(p.split("_")[1]))


@pytest.mark.both_cores
def test_workflow_and_run_cards_on_both_cores(env):  # noqa: F811
    """A post naming workflows and their runs: Rust makes their cards as Python does (MB-1063), titles from files that
    parse and from those that don't (the workflow's own name), an agent's draft waiting, the last run."""
    c, james, scene = env["client"], env["james"], env["scene"]
    ch = board(env)["channel"]
    conn = db.connect(env["data"] / "board.db")
    try:
        with db.transaction(conn):
            made_channels(conn, conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0])
        ok(c.post(f"{W}/workflows/ci:save", headers=james, json={"text": CI}))
        ci, graph = conn.execute("SELECT id, text FROM workflows WHERE name = 'ci'").fetchone()
        flows, runs = [ci], []
        with db.transaction(conn):
            for name, text, on, rev, live, rejected in (
                    ("draft", graph.replace('name = "CI"', 'name = "  CI draft "'), 1, 3, 1, None),
                    ("turned-down", graph, 1, 2, 1, 2), ("not-toml", "name = [", 0, 1, None, None),
                    ("steps", CI, 1, 1, 1, None), ("extra", "foo = 1\n" + graph, 0, 1, None, None)):
                flows.append(conn.execute(
                    "INSERT INTO workflows (workspace_id, name, text, enabled, revision, live_revision, rejected_revision, "
                    "created_at, updated_at) VALUES (1, ?, ?, ?, ?, ?, ?, 1, 1) RETURNING id",
                    (name, text, on, rev, live, rejected)).fetchone()[0])
            for flow, state in ((ci, "done"), (ci, "running"), (flows[1], "nope")):
                runs.append(conn.execute(
                    "INSERT INTO workflow_runs (workflow_id, revision, event, state, started_at, updated_at) "
                    "VALUES (?, 1, '{}', ?, 1796274413.909, 1796274413.7559998) RETURNING id", (flow, state)).fetchone()[0])
    finally:
        conn.close()
    post(c, scene, ch, "@james " + " ".join(f"flow_{f}" for f in flows) + " flow_99 "
                       + " ".join(f"flowrun_{r}" for r in runs) + " flowrun_99")
    got = same(c, james, f"{W}/inbox")
    assert {f["id"] for f in got["linked"]["workflows"]} == {f"flow_{f}" for f in flows}
    assert sorted(f["title"] for f in got["linked"]["workflows"]) == ["CI", "CI", "CI draft", "extra", "not-toml", "steps"]
    assert [f["id"] for f in got["linked"]["workflows"] if f.get("draft")] == [f"flow_{flows[1]}"]
    assert len(got["linked"]["workflowRuns"]) == len(runs)


@pytest.fixture
def bucket(tmp_path, monkeypatch):
    """test_board's env with the board's files in a bucket (moto's), and a blob cache that keeps files up to 1048
    bytes (CACHE_MAX_BLOB_MB 0.001): bigger videos, audio, documents and files get a bucket stream link."""
    moto = pytest.importorskip("moto")
    import boto3
    from fastapi.testclient import TestClient

    from messageboard.server.app import create_app
    from tests.test_server import make_token

    for name, value in {"STORAGE": "s3", "S3_BUCKET": "dailies-test", "S3_REGION": "us-east-1",
                        "S3_ACCESS_KEY": "test", "S3_SECRET_KEY": "test", "CACHE_MAX_BLOB_MB": "0.001",
                        "AGENT_REST": "1"}.items():
        monkeypatch.setenv(f"MB_{name}", value)
    with moto.mock_aws():
        boto3.client("s3", region_name="us-east-1").create_bucket(Bucket="dailies-test")
        app = create_app(tmp_path)
        with TestClient(app) as client:
            yield {"client": client, "app": app, "data": tmp_path,
                   "mac": make_token(tmp_path, "mac", "daemon", "agent"),
                   "james": make_token(tmp_path, "james", "member", "human"),
                   "scene": make_token(tmp_path, "scene", "member", "agent")}


@pytest.mark.both_cores
def test_files_the_core_keeps_itself_and_the_bucket_streams_on_rust(bucket):
    """A posted video up to the cache's limit has no stream link; one a byte over has the bucket's own signed link,
    which the Rust core signs as boto3 does (bucket.rs's tests check its signatures against boto3's)."""
    from tests.test_server import publish, upload

    c, mac, james, scene = bucket["client"], bucket["mac"], bucket["james"], bucket["scene"]
    assert bucket["app"].state.blob_cache.max_blob == 1048
    ch = ok(c.post(f"{W}/channels", headers=james, json={"name": "Cuts", "blocks": [{"text": {"markdown": "Root"}}]}),
            201)["channel"]["id"]
    ok(c.post(f"{W}/channels/{ch}:join", json={}, headers=scene))

    def posted(name: str, size: int) -> str:
        data = name.encode().ljust(size, b".")
        sha = upload(c, mac, data, "video/mp4")
        made = publish(c, mac, f"cuts/{name}", [{"role": "video", "sha256": sha, "name": name, "mime": "video/mp4",
                                                 "size": size}], kind="video")
        return post(c, james, ch, f"@scene {name}", {"files": {"files": [{"file": {"id": f"file_{made['asset_id']}"}}]}})

    posted("one.mp4", 1)
    posted("limit.mp4", 1048)
    got = same(c, scene, f"{W}/inbox")
    assert {f["name"] for f in got["linked"]["files"]} == {"one.mp4", "limit.mp4"}
    assert not [r for f in got["linked"]["files"] for r in f["renditions"] if "streamUrl" in r]
    posted("over.mp4", 1049)
    got = unsigned(same(c, scene, f"{W}/inbox", unsigned))
    over = next(f for f in got["linked"]["files"] if f["name"] == "over.mp4")
    link = over["renditions"][0]["streamUrl"]
    assert link.startswith("https://dailies-test.s3.amazonaws.com/blobs/") and "response-content-type=video%2Fmp4" in link
    assert "X-Amz-Expires=43200&" in link and "X-Amz-Signature=" in link


def unsigned(answer: dict) -> dict:
    """An answer with its bucket links' times and signatures cut: each core signs at its own second."""
    return json.loads(re.sub(r"X-Amz-Date=\d{8}T\d{6}Z", "X-Amz-Date=…",
                             re.sub(r"X-Amz-Signature=[0-9a-f]{64}", "X-Amz-Signature=…", json.dumps(answer))))
