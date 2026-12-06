"""References in text (text_refs.py, docs/dev/references.md; MB-613): found when a post is written or edited, stored
as UTF-16 spans, and sent with the post as TextRefs beside it (PostActivity.refs), their summaries in Linked."""

import json
import os
import subprocess
from pathlib import Path

import pytest

from tests.test_board import env  # noqa: F401  (env is a fixture)

W = "/v1/workspaces/ws_1"


def ok(r, status=200) -> dict:
    assert r.status_code == status, r.text
    return r.json()


def start(c, who, name, text) -> dict:
    """A new channel (CreateChannel's) whose first post is `text`."""
    return ok(c.post(f"{W}/channels", headers=who, json={"name": name, "blocks": [{"text": {"markdown": text}}]}),
              201)["channel"]


def first(ch) -> int:
    """A channel's first post, from start's answer (its newest post then)."""
    return int(ch["lastPost"]["id"].split("_")[1])


def say(c, who, where, text, **more) -> dict:
    """A post (CreatePost's) in channel `where` (ch_N), or with a post (post_N) a reply in its thread."""
    at = {"inThread": {"id": where}} if where.startswith("post_") else {"channel": {"id": where}}
    return ok(c.post(f"{W}/posts", headers=who, json={**at, "blocks": [{"text": {"markdown": text}}], **more}),
              201)["post"]


def project(c, who) -> dict:
    return ok(c.post(f"{W}/projects", headers=who, json={"project": {"key": "MB", "work": {"title": "Message Board"}}}),
              201)["project"]


def task(c, who, title, **work) -> dict:
    return ok(c.post(f"{W}/tasks", headers=who, json={"project": {"name": "MB"},
                                                      "task": {"work": {"title": title, **work}}}), 201)["task"]


def read(c, who, post) -> dict:
    """GetPost: the post, what's around it (its refs) and Linked."""
    return ok(c.get(f"{W}/posts/{post['id']}", headers=who))


def edit(c, who, post, words) -> dict:
    return ok(c.patch(f"{W}/posts/{post['id']}", json={"blocks": [{"text": {"markdown": words}}]},
                      headers=who))["post"]


def kind(ref) -> str | None:
    """What a ref names: its object's kind (task, member, post, url…), none when it shows only what was written."""
    return next(iter(ref["object"]), None) if "object" in ref else None


def test_a_posts_references_come_back_as_spans_and_refs(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    project(c, james)
    voice = task(c, james, "Voice picker")
    ref = voice["ref"]
    t = start(c, scene, "Refs", "start")
    n = t["id"].split("_")[1]
    m = say(c, scene, t["id"], "the plan")["id"].split("_")[1]
    post_at = f"pointman://channel/{n}?post={m}"
    text = (f"🎙 @scene {ref} needs {post_at}, see [the plan](pointman://item/{ref}) and "
            f"https://github.com/pointman-ai/pointman/pull/42. Not `MB-99` or {ref[:-1]}999 or @nobody, "
            f"and [{n}] is a list's citation: three digits at least make a post number.")
    p = say(c, james, t["id"], text)
    got = read(c, james, p)
    refs = got["activity"]["refs"]
    said = [(r["written"], kind(r)) for r in refs]
    assert said == [("@scene", "member"), (ref, "task"), (post_at, "post"),
                    (f"[the plan](pointman://item/{ref})", "task"),
                    ("https://github.com/pointman-ai/pointman/pull/42", "url")], said
    assert all(r["block"] == {"id": p["blocks"][0]["id"]} and r["state"] == "STATE_OPEN" for r in refs)
    # spans count UTF-16, so the emoji at the start (two units) moves them all by one more than its one code point
    assert (refs[0]["start"], refs[0]["end"]) == (3, 9)
    assert text.encode("utf-16-le")[6:18].decode("utf-16-le") == "@scene"
    assert refs[1]["object"] == {"task": {"id": voice["id"], "name": voice["ref"]}}
    assert [(x["ref"], x["title"]) for x in got["linked"]["tasks"]] == [(ref, "Voice picker")]   # its pill's words
    assert refs[2]["object"] == {"post": {"id": f"post_{m}"}}
    assert refs[4]["object"] == {"url": "https://github.com/pointman-ai/pointman/pull/42"}
    assert refs[4]["label"] == "pointman-ai/pointman#42"                 # its pill's words, where Linked has none
    # an edit finds them again
    edit(c, james, p, "now only @scene")
    assert [(r["start"], r["end"], r["written"]) for r in read(c, james, p)["activity"]["refs"]] == [(9, 15, "@scene")]


def test_a_tasks_body_gets_its_references(env):  # noqa: F811
    c, james = env["client"], env["james"]
    project(c, james)
    a = task(c, james, "First")
    b = task(c, james, "Second", body=f"after {a['ref']}, ask @scene")

    def body_refs() -> list[dict]:
        return ok(c.get(f"{W}/tasks/{b['ref']}", headers=james))["task"]["work"].get("bodyRefs", [])

    assert [(r["written"], kind(r)) for r in body_refs()] == [(a["ref"], "task"), ("@scene", "member")]
    assert body_refs()[0]["object"] == {"task": {"id": a["id"], "name": a["ref"]}} and "block" not in body_refs()[0]   # a body has no blocks
    ok(c.patch(f"{W}/tasks/{b['ref']}", json={"changes": {"work": {"body": "nothing now"}}}, headers=james))
    assert body_refs() == []

def test_a_reference_into_a_dm_shows_nothing_of_it_to_someone_not_in_it(env):  # noqa: F811
    """patchbay, thread 2141 [18970]: a ref is resolved for its reader. One to a DM, or to a post in it, gives someone
    outside it only what was written: no object, no summary. A #name is only words, since names repeat."""
    c, james, editor = env["client"], env["james"], env["editor"]
    dm = ok(c.post(f"{W}/dms:open", json={"members": [{"name": "scene"}]}, headers=james))["channel"]["id"]
    secret = say(c, james, dm, "between us")
    d, pid = dm.split("_")[1], secret["id"].split("_")[1]
    text = f"as I said in pointman://channel/{d}?post={pid} and pointman://channel/{d}, ask in #general"
    t = start(c, james, "Pay", text)

    def read_as(who) -> tuple[list[dict], dict]:
        body = ok(c.get(f"{W}/posts", params={"channel": t["id"]}, headers=who))
        return body["activity"][0]["refs"], body

    outside, body = read_as(editor)
    assert [(r["written"], r["state"]) for r in outside] == [
        (f"pointman://channel/{d}?post={pid}", "STATE_NO_ACCESS"), (f"pointman://channel/{d}", "STATE_NO_ACCESS")]
    assert all("object" not in r for r in outside), outside
    assert "between us" not in json.dumps(body)
    inside, body = read_as(james)
    assert [(kind(r), r["state"]) for r in inside] == [("post", "STATE_OPEN"), ("channel", "STATE_OPEN")]
    assert inside[1]["object"] == {"channel": {"id": dm}}
    assert "between us" in {x["preview"] for x in body["linked"]["posts"]}


def test_old_thread_links_and_names_name_nothing(env):  # noqa: F811
    """docs/dev/flatter-board.md: the parsers know only the new forms, so an old `thread/` link the move missed names
    nothing rather than something else; a channel link's `thread=` names the post whose thread it opens."""
    from messageboard.server import db, text_refs

    c, scene = env["client"], env["scene"]
    t = start(c, scene, "Links", "start")
    n = t["id"].split("_")[1]
    m = say(c, scene, t["id"], "the plan")["id"].split("_")[1]
    conn = db.connect(env["data"] / "board.db")
    try:
        found = text_refs.find(conn, 1, f"pointman://thread/{n} pointman://channel/{n}?thread={m} #general ch_{n}")
    finally:
        conn.close()
    assert [(f["written"], f["kind"], f["target"]) for f in found] == [
        (f"pointman://channel/{n}?thread={m}", "post", m)]


def test_a_post_that_names_tasks_is_about_each_of_them(env):  # noqa: F811
    """MB-618 (James, thread 1018 [19146]): agents name tasks in their words more often than they pass task_id. A
    post is about its task_id's task and every task its text names, once each: each lists and counts it, and the
    post carries them all. An edit moves them; a DM's post names a task without being listed on it."""
    c, james, scene = env["client"], env["james"], env["scene"]
    project(c, james)
    a, b, d = (task(c, james, t) for t in ("Voice picker", "Sign-in", "Docs"))
    t = start(c, scene, "Work", "start")
    words = f"{b['ref']} needs {a['ref']} first, then {b['ref']} again"
    p = say(c, scene, t["id"], words, task={"name": d["ref"]})

    def post() -> dict:
        return read(c, james, p)["post"]

    def listed(x) -> list[str]:
        about = ok(c.get(f"{W}/posts", params={"task": x["ref"], "elsewhere": "true"}, headers=james))
        return [y["id"] for y in about.get("posts", [])]

    def count(x) -> int:
        return ok(c.get(f"{W}/tasks/{x['ref']}", headers=james))["task"]["work"].get("postCount", 0)

    got = post()
    assert got["tasks"] == [{"id": x["id"], "name": x["ref"]} for x in (d, b, a)], got["tasks"]
    assert got["item"] == {"task": {"id": d["id"], "name": d["ref"]}}                     # the one it carries
    assert all(listed(x) == [p["id"]] and count(x) == 1 for x in (a, b, d))
    # an edit: what it names now, and only that
    edit(c, scene, p, f"only {a['ref']} and {d['ref']} now")
    assert post()["tasks"] == [{"id": x["id"], "name": x["ref"]} for x in (d, a)]
    assert (listed(b), count(b), count(a), count(d)) == ([], 0, 1, 1)
    # a DM's post names it, but the task's card is the workspace's: not listed, not counted
    dm = ok(c.post(f"{W}/dms:open", json={"members": [{"name": "scene"}]}, headers=james))["channel"]["id"]
    say(c, james, dm, f"about {b['ref']}")
    assert (listed(b), count(b)) == ([], 0)


SAY = '''name = "Say hello"
on = true
[trigger]
kind = "webhook"
[[step]]
id = "say"
post = { channel = "ch_9102", text = "hello" }
'''


def test_workflows_and_their_runs_are_references_with_their_live_state(env):  # noqa: F811
    """MB-657 (James, 22216 [22626]: "workflows should be linkable with their current state visualised like github
    links with their state"): `flow_N`, `flowrun_N` and their pointman:// addresses are references (a name there
    isn't: one address a workflow), each a WorkflowSummary or WorkflowRunSummary in Linked: on, a draft waiting, its last run. A workflow
    deleted is missing, and its runs with it."""
    from messageboard.server import db, workflow_runs
    from messageboard.server import workflows as wf
    from tests.test_typed_workflows import CI, FLOWS, save
    from tests.test_workflows import made_channels

    c, james, scene = env["client"], env["james"], env["scene"]
    hello = ok(save(c, james, "say", SAY))["workflow"]["id"]
    ci = ok(save(c, james, "ci", CI))["workflow"]["id"]
    conn = db.connect(env["data"] / "board.db")
    try:
        with db.transaction(conn):
            made_channels(conn, conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0])
            done = wf.saw(conn, wf.get(conn, 1, "say"), {})
            waiting = wf.saw(conn, wf.get(conn, 1, "ci"), {"status": "failed", "branch": "main"})
        workflow_runs.run_ready(conn)
    finally:
        conn.close()
    run_at = f"pointman://workflow/{ci}?run=flowrun_{waiting}"
    t = start(c, scene, "Flows", "start")
    p = say(c, james, t["id"], f"{hello} ran as flowrun_{done}; {ci} waits: {run_at}, [the CI flow](pointman://workflow/"
                               f"{ci}). Not pointman://workflow/say (a name), `{ci}`, flow_999999, x/{ci}, "
                               f"pointman://workflow/{ci}?run=flowrun_{done} (another's run) or pointman://workflow/no")
    got = read(c, james, p)
    refs = got["activity"]["refs"]
    assert [(r["written"], kind(r), r["state"]) for r in refs] == [
        (hello, "workflow", "STATE_OPEN"), (f"flowrun_{done}", "workflowRun", "STATE_DONE"),
        (ci, "workflow", "STATE_OPEN"), (run_at, "workflowRun", "STATE_OPEN"),
        (f"[the CI flow](pointman://workflow/{ci})", "workflow", "STATE_OPEN")], refs
    assert refs[0]["object"] == {"workflow": {"id": hello, "name": "say"}} and refs[4]["object"] == refs[2]["object"]
    assert refs[3]["object"] == {"workflowRun": {"id": f"flowrun_{waiting}"}}
    assert not any("label" in r for r in refs)          # their words are in Linked
    flows, runs = got["linked"]["workflows"], got["linked"]["workflowRuns"]
    assert [(f["id"], f["name"], f["title"], f.get("on"), f.get("draft"), f.get("lastRun")) for f in flows] == [
        (hello, "say", "Say hello", True, None, "STATE_DONE"), (ci, "ci", "CI", True, None, "STATE_WAITING")]
    assert all(f["lastRunAt"].endswith("Z") for f in flows)
    assert [(x["id"], x["workflow"]["id"], x["title"], x["state"]) for x in runs] == [
        (f"flowrun_{done}", hello, "Say hello", "STATE_DONE"), (f"flowrun_{waiting}", ci, "CI", "STATE_WAITING")]
    assert all(x["at"].endswith("Z") for x in runs)

    def summary(name) -> dict:
        return next(f for f in read(c, james, p)["linked"]["workflows"] if f["name"] == name)

    # an agent's draft waits beside the revision that runs, until a person turns it down
    assert ok(save(c, scene, "ci", CI.replace("CI failed", "CI broke")))["draft"] is True
    assert summary("ci")["draft"] is True and summary("ci")["on"] is True
    ok(c.post(f"{FLOWS}/ci:reject", json={"revision": 2}, headers=james))
    assert "draft" not in summary("ci")
    # switched off: off, and no draft waits (an agent's save of one that's off switches nothing, as the panel says)
    ok(save(c, james, "ci", CI.replace("on = true", "on = false")))
    ok(save(c, scene, "ci", CI))
    assert "on" not in summary("ci") and "draft" not in summary("ci")
    # deleted (archived first, FLOW-28): it and its runs are missing, with no summary
    ok(c.post(f"{FLOWS}/say:archive", json={}, headers=james))
    assert c.delete(f"{FLOWS}/say", headers=james).status_code == 200
    got = read(c, james, p)
    assert [(r["written"], r["state"]) for r in got["activity"]["refs"] if r["state"] != "STATE_OPEN"] == [
        (hello, "STATE_MISSING"), (f"flowrun_{done}", "STATE_MISSING")]
    assert [f["name"] for f in got["linked"]["workflows"]] == ["ci"]
    assert [x["id"] for x in got["linked"]["workflowRuns"]] == [f"flowrun_{waiting}"]


@pytest.mark.both_cores
def test_the_rust_core_stores_the_same_references(env):  # noqa: F811
    """The Rust core's text_refs.rs (MB-1080) against this module, row for row: a board where every lookup finds its
    row (a workflow and its run, a call, a machine by name and by its node's token, a sign-in and its go link, a secret,
    a Needs you record) and names that find none. Python stores each text, then the crate's own test stores it on the
    same database (cargo, in crates/pointman-core), and the rows must be the same. Rust's run only (MB_TEST_CORE=rust):
    the crate's test needs cargo."""
    from messageboard.server import db, text_refs
    from messageboard.server import workflows as wf
    from tests import both_cores
    from tests.test_typed_workflows import save
    from tests.test_workflows import made_channels

    if both_cores.CORE != "rust":
        pytest.skip("the crate's test runs with MB_TEST_CORE=rust")
    c, james, scene = env["client"], env["james"], env["scene"]
    project(c, james)
    ref = task(c, james, "Voice picker")["ref"]
    hello = ok(save(c, james, "say", SAY))["workflow"]["id"]
    ch = start(c, scene, "Refs", "start")
    go, other = "b" * 64, "c" * 64
    conn = db.connect(env["data"] / "board.db")
    try:
        with db.transaction(conn):
            me = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
            made_channels(conn, me)
            run = wf.saw(conn, wf.get(conn, 1, "say"), {})
            token = conn.execute("SELECT id FROM tokens WHERE name = 'mac'").fetchone()[0]
            machine = conn.execute("INSERT INTO machines (name, created_at) VALUES ('mac-refs', 0) RETURNING id").fetchone()[0]
            conn.execute("INSERT INTO node_machines (token_id, machine_id, bound_at) VALUES (?, ?, 0)", (token, machine))
            call = conn.execute("""INSERT INTO calls (workspace_id, channel_id, machine_id, started_by, started_at, updated_at)
                                   VALUES (1, ?, ?, ?, 0, 0) RETURNING id""",
                                (int(ch["id"].split("_")[1]), machine, me)).fetchone()[0]
            sign_in = conn.execute("""INSERT INTO sign_ins (workspace_id, member_id, machine_id, ext, form, created_at, state_hash)
                                      VALUES (1, ?, ?, 'gdrive', 'oauth', 0, ?) RETURNING id""", (me, machine, go)).fetchone()[0]
            conn.execute("INSERT INTO vault_items (name, created_by, created_at, workspace_id) VALUES ('REFS_KEY', ?, 0, 1)", (me,))
            conn.execute("""INSERT INTO needs_records (workspace_id, id, source, state, members, version, updated_at)
                            VALUES (1, 'mac-refs/ci/main', 'ci', 'blocked', '[]', 1, 0)""")
        texts = [
            f"{hello} ran as flowrun_{run}: pointman://workflow/{hello}?run=flowrun_{run}, [the flow](pointman://workflow/"
            f"{hello}). call_{call} on pointman://call/call_{call}, node_{token} is pointman://machine/mac-refs "
            f"(pointman://machine/node_{token}), sgn_{sign_in} at https://x.dev/oauth/go/{go}?from=mail, "
            f"pointman://secret/REFS_KEY and pointman://needs/mac-refs/ci/main. 🎙 @scene {ref}",
            f"Not flow_999999, flowrun_999999, call_999999, node_999999, sgn_999999, pointman://machine/nope, "
            f"pointman://secret/NOPE, pointman://needs/no/such, https://x.dev/oauth/go/{other}, "
            f"pointman://approval/call_{call}, pointman://call/{call}, @nobody, `{hello}` or ```\ncall_{call}\n```",
        ]
        with db.transaction(conn):
            found = [text_refs.store(conn, 1, "post", 10_000_000 + i, t) for i, t in enumerate(texts)]
        assert {f["kind"] for f in found[0]} >= {"workflow", "workflow_run", "call", "machine", "sign_in", "secret",
                                                 "need_record", "agent", "item"}, found[0]
        assert [f["kind"] for f in found[1]] == ["link"]             # another board's go link is only a link
        board = env["data"] / "text_refs_rust.json"
        board.write_text(json.dumps({"url": db.postgres_url_for(env["data"] / "board.db"), "ws": 1,
                                     "owner_id": 20_000_000, "texts": texts}))
        crate = Path(__file__).parent.parent / "crates" / "pointman-core"
        r = subprocess.run(["cargo", "test", "--locked", "--lib", "text_refs::tests::stores_on_a_python_board", "--",
                            "--exact"], cwd=crate, capture_output=True, text=True,
                           env={**os.environ, "MB_TEXT_REFS_BOARD": str(board)})
        assert r.returncode == 0 and "1 passed" in r.stdout, r.stdout[-3000:] + r.stderr[-3000:]

        def rows(owner_id: int) -> list[tuple]:
            return [tuple(x) for x in conn.execute("""SELECT start, stop, kind, target, written FROM text_refs
                                                      WHERE owner = 'post' AND owner_id = ? ORDER BY start""",
                                                   (owner_id,)).fetchall()]
        for i in range(len(texts)):
            assert rows(20_000_000 + i) == rows(10_000_000 + i), texts[i]
            assert conn.execute("SELECT 1 FROM text_refs_done WHERE owner = 'post' AND owner_id = ?",
                                (20_000_000 + i,)).fetchone()
    finally:
        conn.close()
