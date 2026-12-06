"""ListNeedRecords and ListFollows answer the same on both cores (MB-1071): with MB_TEST_CORE=rust, each read here is
the Rust core's and is checked against Python's for the same request on the same database (the records or follows,
and Linked)."""

import json

import pytest

from tests import both_cores
from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_needs import BUILD, bind, report, sql, studio
from tests.test_rust_attention import W, board, ok, one, post, same
from tests.test_server import make_token
from tests.test_typed_workflows import CI


def record(env, rid: str, source: str, members: list[int], *, state="blocked", version=1,  # noqa: F811
           at=1.0, action=None, **more) -> None:
    """A Needs you record as needs.put_one keeps one, straight into its table."""
    cols = {"workspace_id": 1, "id": rid, "source": source, "state": state, "members": json.dumps(members),
            "action": json.dumps(action) if action else None, "version": version, "updated_at": at, **more}
    sql(env, f"INSERT INTO needs_records ({', '.join(cols)}) VALUES ({', '.join('?' * len(cols))})",
        tuple(cols.values()))


@pytest.mark.both_cores
def test_need_records_on_both_cores(env):  # noqa: F811
    c, james = env["client"], env["james"]
    made = board(env)
    ch, dm = (made[k].split("_")[1] for k in ("channel", "dm"))
    me, scene = (one(env, f"SELECT id FROM members WHERE handle = '{h}'") for h in ("james", "scene"))
    ana = make_token(env["data"], "ana", "member", "human")
    # the node's own: a check, an agent's session, an open terminal's and a closed one's, a command to run
    bind(env)
    sql(env, """INSERT INTO terminals (id, workspace_id, member_id, machine_id, kind, opened_at, closed_at)
                SELECT t, 1, id, ?, 'shell', 0, c FROM members, (VALUES (7, NULL), (8, 1.0)) v(t, c)
                WHERE handle = 'james'""", (studio(env),))
    run = {"label": "Mark it done", "command": "resolve.marker_done", "machine": "studio",
           "params": {"marker": 3, "at": 1.5, "who": ["james"], "deep": {"n": None}}}
    said = [BUILD, {**BUILD, "id": "studio/sessions/scene/permission", "app": "claude-code", "title": "Bash: ls"},
            {**BUILD, "id": "studio/terminals/term_7/build"}, {**BUILD, "id": "studio/terminals/term_8/build"},
            {**BUILD, "id": "studio/checks/marker", "kind": "decision", "action": run}]
    assert report(env, *said).json()["refused"] == []
    # an agent's, opening a reply in a thread; a node's that's offline; a workflow's, and one no workflow has
    ok(c.post(f"{W}/workflows/ci:save", headers=james, json={"text": CI}))
    link = f"pointman://channel/{ch}?thread={made['rich'].split('_')[1]}&post={made['reply'].split('_')[1]}"
    record(env, "agents/scene/ask", "agent:scene", [me], at=5, title="Your pick", kind="question", app="pointman",
           action={"label": "Open", "open": link})
    record(env, "agents/scene/dm", "agent:scene", [me], at=5, title="In a DM", msg="",
           action={"label": "Open", "open": f"messageboard://channel/{dm}/?post=1&post=x&thread={made['rich'][5:]}"})
    record(env, "agents/nobody/x", "agent:nobody", [me, scene], at=4, progress=40,
           action={"label": "Open", "open": "https://example.com/channel/1"})
    record(env, "gone/checks/x", "node:gone", [me], at=6)
    record(env, "workflows/ci/draft", "workflows", [me], at=3, title="Turn it on?")
    record(env, "workflows/missing/run_1", "workflows", [me], at=3, state="error")
    # done ones: seen at this version (gone), seen at an older one (shown); one dismissed at this version (gone)
    for rid, version in (("agents/scene/seen", 4), ("agents/scene/newer", 6), ("agents/scene/dismissed", 2)):
        state = "error" if rid.endswith("dismissed") else "done"
        record(env, rid, "agent:scene", [me], state=state, version=version, at=2)
    for table, rid, version in (("needs_seen", "agents/scene/seen", 4), ("needs_seen", "agents/scene/newer", 5),
                                ("needs_dismissed", "agents/scene/dismissed", 2)):
        sql(env, f"INSERT INTO {table} (member_id, workspace_id, id, version, at) VALUES (?, 1, ?, ?, 0)",
            (me, rid, version))
    got = same(c, james, f"{W}/needRecords")
    # newest first, then by id: the node's (reported now), then these
    assert [r["id"] for r in got["needRecords"]][-6:] == [
        "agents/scene/ask", "agents/scene/dm", "agents/nobody/x", "workflows/ci/draft", "workflows/missing/run_1",
        "agents/scene/newer"], got
    byid = {r["id"]: r for r in got["needRecords"]}
    assert "gone/checks/x" not in byid and "agents/scene/seen" not in byid and "agents/scene/dismissed" not in byid
    assert "studio/terminals/term_8/build" not in byid and "studio/terminals/term_7/build" in byid
    assert byid["agents/scene/ask"]["post"]["id"] == made["reply"] and byid["agents/scene/ask"]["channel"]["id"] == \
        made["channel"]
    assert byid["agents/scene/dm"]["post"]["id"] == made["rich"]
    assert byid["studio/sessions/scene/permission"]["agent"]["id"] == f"mem_{scene}"
    assert "agent" not in byid["agents/nobody/x"] and byid["workflows/ci/draft"]["workflow"]["id"].startswith("flow_")
    assert byid["studio/checks/marker"]["action"]["command"]["params"]["marker"] == 3
    assert {m["name"] for m in got["linked"]["machines"]} == {"studio"}
    # Ana is in none of them; a DM's card only for those in it
    assert same(c, ana, f"{W}/needRecords") == {"linked": {}}
    # an agent can't list records; a node reading as its owner is Python's (its read is kept in the audit)
    r = c.get(f"{W}/needRecords", headers=env["scene"])
    assert r.status_code == 403, r.text
    r = c.get(f"{W}/needRecords", headers={**env["mac"], "Pointman-Reads-As": "owner"})
    assert r.status_code == 200 and [x["id"] for x in r.json()["needRecords"]] == list(byid), r.text
    if both_cores.LIVE:
        assert r.headers["x-pointman-core"] == "python"


@pytest.mark.both_cores
def test_a_records_link_past_ascii_is_pythons(env):  # noqa: F811
    c, james = env["client"], env["james"]
    me = one(env, "SELECT id FROM members WHERE handle = 'james'")
    # Python's \d reads ١٢ as digits, and int() as 12
    record(env, "agents/scene/x", "agent:scene", [me], action={"label": "Open", "open": "pointman://channel/1٢"})
    r = c.get(f"{W}/needRecords", headers=james)
    assert r.status_code == 200 and r.json()["needRecords"][0]["channel"] == {"id": "ch_12"}, r.text
    if both_cores.LIVE:
        (core,) = both_cores.LIVE.values()
        assert "pointman.v1.NeedsYouService.ListNeedRecords" in core.calls       # Rust's call, handed to Python
        assert r.headers["x-pointman-core"] == "python"


@pytest.mark.both_cores
def test_follows_on_both_cores(env):  # noqa: F811
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    made = board(env)
    # a thread in the DM scene isn't in, one followed for a reason core doesn't know, one read to its end
    started = post(c, editor, made["dm"], "in the DM @james")
    post(c, james, started, "seen")
    ok(c.post(f"{W}/follows:complete", headers=james, json={"post": {"id": started}}))
    odd = post(c, scene, made["channel"], "an odd one")
    post(c, editor, odd, "a reply")
    sql(env, """INSERT INTO thread_follows (member_id, post_id, followed_at, reason)
                SELECT id, ?, 1796274413.7559998, 'someday' FROM members WHERE handle = 'james'""",
        (int(odd.split("_")[1]),))
    for who in (james, scene, editor, env["mac"]):
        for path in (f"{W}/follows", f"{W}/follows?unread=true"):
            got = same(c, who, path)
            assert {p["id"] for p in got.get("linked", {}).get("posts", [])} >= \
                {f["post"]["id"] for f in got.get("follows", [])}
    got = same(c, james, f"{W}/follows")
    follows = {f["post"]["id"]: f for f in got["follows"]}
    assert "reason" not in follows[odd] and follows[odd]["unread"] == 1 and follows[odd]["latest"]
    order = [int((f.get("latest") or f["post"])["id"].split("_")[1]) for f in got["follows"]]
    assert order == sorted(order, reverse=True), order
    assert follows[started]["done"] and not follows[odd].get("done")
    unread = same(c, james, f"{W}/follows?unread=true")
    assert all(f["unread"] > 0 for f in unread["follows"]) and len(unread["follows"]) < len(got["follows"])
    assert started not in {f["post"]["id"] for f in same(c, scene, f"{W}/follows").get("follows", [])}
