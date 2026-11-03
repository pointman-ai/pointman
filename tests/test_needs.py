"""Needs you records (needs.py, v1/needs.py, docs/dev/needs-you.md; MB-413): a node reports its whole set, an
agent raises and clears its own, a person reads what waits on them and sees a done one off."""

import itertools
import json

from messageboard.server import db, names
from tests.test_board import call, env  # noqa: F401  (env is a fixture)
from tests.test_server import make_token
from tests.test_typed_mcp import line
from tests.test_v1 import machine_ref

R = "/v1/workspaces/ws_1/needRecords"
E = "/v1/workspaces/ws_1/events"


def sql(env, statement: str, args=()) -> None:
    conn = db.connect(env["data"] / "board.db")
    try:
        conn.execute(statement, args)
    finally:
        conn.close()


def studio(env) -> int:
    """The machine's number, which a terminal's row keeps (TYPES-19)."""
    conn = db.connect(env["data"] / "board.db")
    try:
        return names.machine_number(conn, "studio")
    finally:
        conn.close()


def bind(env, machine="studio"):
    """The Mac's node token speaks for `machine`, as its first report would make it."""
    sql(env, """WITH mc AS (INSERT INTO machines (name, created_at) VALUES (?, 0)
                            ON CONFLICT (name) DO UPDATE SET name = excluded.name RETURNING id)
                INSERT INTO node_machines (token_id, machine_id, bound_at)
                SELECT t.id, mc.id, 0 FROM tokens t, mc WHERE t.name = 'mac' ON CONFLICT DO NOTHING""", (machine,))


REVS = itertools.count(1)


def report(env, *records, who="mac", rev=None, incarnation=1):
    rev = next(REVS) if rev is None else rev
    return env["client"].put("/v1/node/needs", headers=env[who],
                             json={"incarnation": incarnation, "rev": rev, "records": list(records)})


def seen(env, rid, version, who="james"):
    """AcknowledgeNeedRecord: its id is a path, so it goes in the body."""
    return env["client"].post(f"{R}:acknowledge", headers=env[who], json={"record": {"id": rid}, "version": version})


def dismiss(env, rid, version, who="james"):
    return env["client"].post(f"{R}:dismiss", headers=env[who], json={"record": {"id": rid}, "version": version})


def mine(env, who="james") -> list[dict]:
    """ListNeedRecords: the records waiting on `who`, in standard JSON."""
    r = env["client"].get("/v1/workspaces/ws_1/needRecords", headers=env[who])
    assert r.status_code == 200, r.text
    return r.json().get("needRecords", [])


def ids(env, who="james") -> list[str]:
    return [r["id"] for r in mine(env, who)]


def cursor(env) -> str:
    """ListEvents' cursor, as `after` takes it."""
    return env["client"].get(E, headers=env["james"]).json()["next"]["id"]


def changed(env, after) -> list[list[str]]:
    events = env["client"].get(E, params={"after": after, "limit": 500}, headers=env["james"]).json().get("events", [])
    return [[r["id"] for r in e["needsYouChanged"].get("records", [])]
            for e in events if "needsYouChanged" in e]


BUILD = {"id": "studio/checks/build", "state": "blocked", "kind": "permission", "app": "terraform",
         "title": "terraform apply", "msg": "Apply 3 to add?", "for": ["james"],
         "action": {"label": "Open the terminal", "open": "pointman://terminal/term_1"}}
SHELL = {"id": "studio/checks", "state": "working", "app": "cargo", "progress": 40, "for": ["@james"]}


def test_a_node_reports_its_whole_set(env):  # noqa: F811
    bind(env)
    start = cursor(env)
    assert report(env, BUILD, SHELL).status_code == 200
    got = mine(env)
    # blocked shows; working is kept but isn't waiting on anyone
    assert [r["id"] for r in got] == [BUILD["id"]]
    assert got[0]["kind"] == "KIND_PERMISSION" and got[0]["title"] == "terraform apply"
    assert got[0]["action"] == BUILD["action"]
    assert changed(env, start) == [[BUILD["id"]]]

    # the same set again changes nothing, and is no event
    after = cursor(env)
    assert report(env, BUILD, SHELL).status_code == 200
    assert changed(env, after) == []

    # a record that isn't right is left out, and said why; the rest are kept
    for bad, why in (({**BUILD, "id": "nixos/checks/build"}, "under studio/"),
                     ({**BUILD, "for": ["nobody"]}, "@nobody isn't in this workspace"),
                     ({**BUILD, "state": "done"}, "kind"),
                     ({**BUILD, "title": "two\nlines"}, "no control characters"),
                     ({**BUILD, "id": "studio/../core/x"}, "segments"),
                     ({**BUILD, "action": {"label": "Run", "open": "javascript:alert(1)"}}, "https://"),
                     ({**SHELL}, "each id once")):
        r = report(env, BUILD, SHELL, bad)
        assert r.status_code == 200 and len(r.json()["refused"]) == 1 and why in r.json()["refused"][0]["why"], (bad, r.text)
        assert ids(env) == [BUILD["id"]]
    assert report(env, *[SHELL] * 1025).status_code == 400                   # a set that big is no set
    assert report(env, BUILD, SHELL).json() == {"refused": [], "stale": False}

    # what it leaves out is gone
    after = cursor(env)
    assert report(env, SHELL).status_code == 200
    assert mine(env) == [] and changed(env, after) == [[]]


def test_a_later_nodes_record_keeps_what_core_knows(env):  # noqa: F811
    """types.md's rule 4: a kind or a field from a later node is left out and its record kept; a record whose state
    core doesn't know is left out of the set, and the rest kept."""
    bind(env)
    later = {**BUILD, "kind": "payment", "colour": "red"}
    r = report(env, later, {**SHELL, "state": "paused"})
    assert r.status_code == 200 and [x["id"] for x in r.json()["refused"]] == [SHELL["id"]], r.text
    got = mine(env)
    assert [(x["id"], x["state"], x["title"], x["action"]) for x in got] == \
        [(BUILD["id"], "STATE_BLOCKED", "terraform apply", BUILD["action"])]
    assert "kind" not in got[0] and "colour" not in got[0], got[0]


def test_a_terminals_records_are_for_whoever_opened_it(env):  # noqa: F811
    bind(env)
    ana = make_token(env["data"], "ana", "member", "human")
    sql(env, """INSERT INTO terminals (id, workspace_id, member_id, machine_id, kind, opened_at)
                SELECT 7, 1, id, ?, 'shell', 0 FROM members WHERE handle = 'james'""", (studio(env),))
    sql(env, """INSERT INTO terminals (id, workspace_id, member_id, machine_id, kind, opened_at, closed_at)
                SELECT 8, 1, id, ?, 'shell', 0, 1 FROM members WHERE handle = 'ana'""", (studio(env),))
    # the node says Ana; the terminal is James's. term_8 is closed and term_9 core never opened: gone already
    said = [{**BUILD, "id": f"studio/terminals/{t}/build", "for": ["ana"]} for t in ("term_7", "term_8", "term_9")]
    assert report(env, *said).status_code == 200
    assert ids(env) == ["studio/terminals/term_7/build"]
    assert mine({**env, "ana": ana}, "ana") == []
    # one without `for` is fine for a terminal: core knows whose it is
    assert report(env, {k: v for k, v in said[0].items() if k != "for"}).status_code == 200
    assert ids(env) == ["studio/terminals/term_7/build"]


def test_an_agents_session_records_are_for_its_person(env):  # noqa: F811
    bind(env)
    ana = make_token(env["data"], "ana", "member", "human")
    sql(env, "UPDATE members SET spawned_by = (SELECT id FROM members WHERE handle = 'ana') WHERE handle = 'scene'")
    blocked = {"id": "studio/sessions/scene/permission", "state": "blocked", "kind": "permission", "app": "claude-code",
               "title": "Bash: rm -rf build", "for": ["james"]}
    # an agent no one spawned (the editor) is the owners'
    other = {**blocked, "id": "studio/sessions/editor/permission"}
    assert report(env, blocked, other).json()["refused"] == []
    assert ids({**env, "ana": ana}, "ana") == [blocked["id"]]
    assert ids(env) == [other["id"]]


def test_a_nodes_own_checks_are_for_the_machines_person(env):  # noqa: F811
    bind(env)
    ana = make_token(env["data"], "ana", "member", "human")
    check = {"id": "studio/health/fseventsd", "state": "blocked", "kind": "setup", "app": "fseventsd",
             "title": "fseventsd is at 13 GB: apps that watch files (dailies, Xcode, Spotlight) miss changes"}
    # no person approved the machine's key: the workspace's owner's
    assert report(env, check).json()["refused"] == []
    assert ids(env) == [check["id"]]
    assert mine({**env, "ana": ana}, "ana") == []
    # Ana approved it: hers
    sql(env, """INSERT INTO machine_keys (machine_id, public_key, token_name, updated_at, approved_key, approved_by)
                VALUES ((SELECT id FROM machines WHERE name = 'studio'), 'k', 'mac', 0, 'k', 'ana')""")
    assert report(env, check).json()["refused"] == []
    assert ids({**env, "ana": ana}, "ana") == [check["id"]]
    assert mine(env) == []
    # one that names its people keeps them
    assert report(env, {**check, "for": ["james"]}).json()["refused"] == []
    assert ids(env) == [check["id"]]


def test_a_terminal_core_closed_hides_its_records_at_once(env):  # noqa: F811
    bind(env)
    sql(env, """INSERT INTO terminals (id, workspace_id, member_id, machine_id, kind, opened_at)
                SELECT 7, 1, id, ?, 'shell', 0 FROM members WHERE handle = 'james'""", (studio(env),))
    rec = {**BUILD, "id": "studio/terminals/term_7/root"}
    assert report(env, rec).json()["refused"] == [] and ids(env) == [rec["id"]]
    # core closes it; the node hasn't said anything since (it's away, or slow)
    sql(env, "UPDATE terminals SET closed_at = ? WHERE id = 7", (db.now(),))
    assert mine(env) == []


def test_hostile_text_is_refused_record_by_record(env):  # noqa: F811
    bind(env)
    lone = "\ud800"
    bad = [{**BUILD, "id": "studio/checks/a", "title": lone},
           {**BUILD, "id": "studio/checks/b", "msg": "ok" + lone},
           {**BUILD, "id": "studio/checks/c", "for": ["james" + lone]},
           {**BUILD, "id": "studio/checks/d", "action": {"label": "Go" + lone, "open": "https://x.example"}},
           {**BUILD, "id": "studio/checks/e", "action": {"label": "Go", "open": "https://x.example/" + lone}},
           {**BUILD, "id": "studio/checks/f", "action": {"label": "Go", "command": "a.b", "machine": "studio",
                                                         "params": {"k": lone}}},
           {**BUILD, "id": "studio/checks/g", "action": {"label": "Go", "command": "a.b", "machine": "studio",
                                                         "params": {"k": "x" * 5000}}},
           {**BUILD, "id": "studio/checks/" + lone}]
    # json.dumps writes the lone surrogate as the escape \ud800, which a JSON body can carry and Python reads back
    body = json.dumps({"incarnation": 1, "rev": next(REVS), "records": [BUILD, *bad]})
    assert "\\ud800" in body
    r = env["client"].put("/v1/node/needs", headers={**env["mac"], "Content-Type": "application/json"}, content=body)
    assert r.status_code == 200, r.text
    refused = r.json()["refused"]
    assert len(refused) == len(bad), refused
    assert all(x["why"].encode("utf-8") and (x["id"] is None or x["id"].encode("utf-8")) for x in refused)
    assert ids(env) == [BUILD["id"]]


def test_only_a_bound_node_reports_and_never_as_core_or_agents(env):  # noqa: F811
    assert report(env, BUILD).status_code == 403                             # bound to no machine yet
    assert report(env, BUILD, who="james").status_code == 403               # a person's app
    assert report(env, BUILD, who="scene").status_code == 403               # an agent
    bind(env, "agents")
    r = report(env, {**BUILD, "id": "agents/scene/x"})
    assert r.status_code == 403 and "isn't a machine's" in r.text


def test_a_done_record_shows_until_seen_at_its_version(env):  # noqa: F811
    bind(env)
    ana = make_token(env["data"], "ana", "member", "human")
    done = {"id": "studio/checks/render", "state": "done", "app": "cargo", "title": "cargo build", "for": ["james", "ana"]}
    assert report(env, done).status_code == 200
    [shown] = mine(env)
    v1 = int(shown["version"])

    start = cursor(env)
    assert seen(env, done["id"], v1).status_code == 200
    assert mine(env) == [] and changed(env, start) == [[]]
    assert ids({**env, "ana": ana}, "ana") == [done["id"]]     # still Ana's
    # reported again as it was: still seen; changed: back, at a newer version
    assert report(env, done).status_code == 200 and mine(env) == []
    assert report(env, {**done, "msg": "built again"}).status_code == 200
    [shown] = mine(env)
    v2 = int(shown["version"])
    assert shown["msg"] == "built again" and v2 > v1
    # seen at the version the app showed: a late one for the old version doesn't hide the new; one it never had
    # is refused
    assert seen(env, done["id"], v1).status_code == 200 and len(mine(env)) == 1
    assert seen(env, done["id"], v2 + 1).status_code == 409
    assert seen(env, done["id"], v2).status_code == 200 and mine(env) == []
    # cleared and made again: a new version, which a late seen of the old one doesn't hide
    assert report(env).status_code == 200
    assert report(env, done).status_code == 200
    [again] = mine(env)
    assert int(again["version"]) > v2
    assert seen(env, done["id"], v2).status_code == 200 and ids(env) == [done["id"]]

    assert seen(env, "studio/checks/none", 1).status_code == 404
    assert seen(env, done["id"], 1, who="scene").status_code == 403       # agents have no Needs you


def test_a_dismissed_record_is_hidden_until_it_changes(env):  # noqa: F811
    """MB-616: a person takes a record off their Needs you without acting, whatever its state."""
    bind(env)
    ana = make_token(env["data"], "ana", "member", "human")
    stuck = {**BUILD, "for": ["james", "ana"]}
    assert report(env, stuck).status_code == 200
    [shown] = mine(env)
    v1 = int(shown["version"])
    # blocked: seen doesn't hide it, a dismiss does, his alone, and his other apps hear at once
    assert seen(env, stuck["id"], v1).status_code == 200 and len(mine(env)) == 1
    start = cursor(env)
    assert dismiss(env, stuck["id"], v1).status_code == 200
    assert mine(env) == [] and changed(env, start) == [[]]
    assert ids({**env, "ana": ana}, "ana") == [stuck["id"]]
    # reported again as it was: still dismissed; changed: back, at a newer version
    assert report(env, stuck).status_code == 200 and mine(env) == []
    after = cursor(env)
    assert report(env, {**stuck, "msg": "Apply 4 to add?"}).status_code == 200
    [back] = mine(env)
    assert int(back["version"]) > v1 and changed(env, after) == [[stuck["id"]]]
    # a late dismiss of the old version doesn't hide the new; one it never had is refused
    assert dismiss(env, stuck["id"], v1).status_code == 200 and len(mine(env)) == 1
    assert dismiss(env, stuck["id"], int(back["version"]) + 1).status_code == 409
    # failed or done, the same
    for state in ("error", "done"):
        assert report(env, {**stuck, "state": state, "kind": None}).status_code == 200
        [r] = mine(env)
        assert r["state"] == f"STATE_{state.upper()}"
        assert dismiss(env, stuck["id"], int(r["version"])).status_code == 200 and mine(env) == []
    # cleared and made again: a new record, shown
    assert report(env).status_code == 200 and report(env, stuck).status_code == 200
    assert ids(env) == [stuck["id"]]
    # only his own: someone else's, or none, is 404; agents have no Needs you
    assert report(env, stuck, {**BUILD, "id": "studio/checks/anas", "for": ["ana"]}).status_code == 200
    assert dismiss(env, "studio/checks/anas", 1).status_code == 404
    assert dismiss(env, "studio/checks/none", 1).status_code == 404
    assert dismiss(env, stuck["id"], 1, who="scene").status_code == 403
    assert sorted(ids({**env, "ana": ana}, "ana")) == ["studio/checks/anas", stuck["id"]]


def test_a_late_set_is_ignored_and_an_offline_nodes_records_hidden(env):  # noqa: F811
    bind(env)
    assert report(env, BUILD, rev=100).json()["stale"] is False
    # an older set that came late can't bring back what a newer one cleared
    assert report(env, rev=101).status_code == 200
    r = report(env, BUILD, rev=100)
    assert r.status_code == 200 and r.json()["stale"] is True and mine(env) == []
    assert r.json()["newer"] == {"incarnation": 1, "rev": 101}
    assert report(env, BUILD, rev=102).json()["stale"] is False and len(mine(env)) == 1
    # the node restarts: its new process counts from 1 again, and a set the old one sent late is ignored
    assert report(env, incarnation=2, rev=1).json()["stale"] is False and mine(env) == []
    assert report(env, BUILD, incarnation=1, rev=103).json()["stale"] is True and mine(env) == []
    assert report(env, BUILD, incarnation=2, rev=2).json()["stale"] is False and len(mine(env)) == 1
    # the node goes quiet: hidden, not gone. Its presence is its token's ("mac", bound to studio), not a row
    # named after the machine; its last report counts too
    sql(env, "UPDATE needs_sources SET updated_at = ?", (db.now() - 600,))
    sql(env, "INSERT INTO agents (name, last_seen) VALUES ('studio', ?)", (db.now(),))     # not its token: no matter
    sql(env, "INSERT INTO agents (name, last_seen) VALUES ('mac', ?)", (db.now() - 600,))
    assert mine(env) == []
    sql(env, "UPDATE agents SET last_seen = ? WHERE name = 'mac'", (db.now(),))
    assert len(mine(env)) == 1                                                          # a heartbeat: back
    sql(env, "UPDATE agents SET last_seen = ? WHERE name = 'mac'", (db.now() - 600,))
    assert mine(env) == []
    assert report(env, BUILD, incarnation=2, rev=3).json()["stale"] is False and len(mine(env)) == 1   # a report: back


def test_a_full_size_program_id_fits_under_a_terminal(env):  # noqa: F811
    bind(env)
    sql(env, """INSERT INTO terminals (id, workspace_id, member_id, machine_id, kind, opened_at)
                SELECT 7, 1, id, ?, 'shell', 0 FROM members WHERE handle = 'james'""", (studio(env),))
    program = "/".join(["a" * 15] * 8)                                       # OSC 7501's most: 8 levels, 127 bytes
    full = {**BUILD, "id": f"studio/terminals/term_7/id/{program}"}
    r = report(env, full)
    assert r.json()["refused"] == [] and ids(env) == [full["id"]]
    assert seen(env, full["id"], 1).status_code == 200                        # and its id works
    deeper = {**BUILD, "id": f"studio/terminals/term_7/id/{program}/b/c"}
    assert "segments" in report(env, deeper).json()["refused"][0]["why"]


def test_agents_raise_and_clear_their_own(env):  # noqa: F811
    c, scene, editor = env["client"], env["scene"], env["editor"]
    text, err = call(c, scene, "raise_need_record", id="deploy/creds", title="AWS keys for the deploy", kind="auth",
                     link="pointman://thread/1", label="Open the thread")
    assert not err and line(text, "id") == "agents/scene/deploy/creds" and "@james" in line(text, "people"), text
    got = mine(env)
    assert [(r["id"], r["state"], r["kind"], r["app"]) for r in got] == \
        [("agents/scene/deploy/creds", "STATE_BLOCKED", "KIND_AUTH", "pointman")]
    assert got[0]["action"] == {"label": "Open the thread", "open": "pointman://thread/1"}

    for args, why in (({"state": "done", "kind": "auth"}, "kind"), ({"people": ["nobody"]}, "no member nobody"),
                      ({"link": "file:///etc/passwd"}, "https://"), ({"label": "Go"}, "label goes with link")):
        text, err = call(c, scene, "raise_need_record", id="deploy", title="x", **args)
        assert err and why in text, (args, text)

    # another agent can't clear it: its ids are its own
    text, err = call(c, editor, "clear_need_record", id="deploy")
    assert not err and text == "record: agents/editor/deploy", text      # nothing there: cleared is false
    assert len(mine(env)) == 1
    # a clear takes everything under the id
    text, err = call(c, scene, "clear_need_record", id="deploy")
    assert not err and line(text, "cleared") == "true", text
    assert mine(env) == []

    text, err = call(c, env["james"], "raise_need_record", id="x", title="x")
    assert err and "for agents" in text, text


def test_a_record_says_the_agent_node_and_post_it_is_about(env):  # noqa: F811
    """MB-611 (refposts, thread 2141 [18755]): the apps open what a record is about without parsing its id. A record
    names a node, not a machine (loupe, [18785])."""
    machine_ref(env)   # core has heard of it (TYPES-19)
    from messageboard.server.v1.needs import about

    bind(env)
    blocked = {"id": "studio/sessions/scene/permission", "state": "blocked", "kind": "permission", "app": "claude-code",
               "title": "Bash: rm -rf build", "for": ["james"],
               "action": {"label": "Open", "open": "pointman://channel/40?thread=1100&post=1170"}}
    assert report(env, blocked).json()["refused"] == []
    got = mine(env)[0]
    conn = db.connect(env["data"] / "board.db")
    try:
        scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
    finally:
        conn.close()
    assert (got["agent"], got["node"], got["channel"], got["post"]) == \
        ({"id": f"mem_{scene}", "name": "scene"}, machine_ref(env), {"id": "ch_40"}, {"id": "post_1170"})
    none = {"agent": None, "node": None, "channel": None, "post": None}
    assert about({"id": "studio/health/fseventsd", "source": "node:studio"}, None) == {**none, "node": "studio"}
    mine_ = about({"id": "agents/refposts/review", "source": "agent:refposts"}, {"open": "pointman://channel/7"})
    assert mine_ == {**none, "agent": "refposts", "channel": "ch_7"}
    # a post's thread opens at that post; an old thread link names nothing
    assert about({"id": "agents/refposts/review", "source": "agent:refposts"},
                 {"open": "pointman://channel/7?thread=9"}) == {**none, "agent": "refposts", "channel": "ch_7",
                                                                 "post": "post_9"}
    assert about({"id": "agents/refposts/review", "source": "agent:refposts"},
                 {"open": "pointman://thread/7"}) == {**none, "agent": "refposts"}
    # a family of records core doesn't know yet names no node (loupe, thread 2141 [18771])
    assert about({"id": "ext/trace/stuck", "source": "core"}, None) == none
    assert about({"id": "core/relays/bytes", "source": "core"}, {"open": "https://example.com/thread/4"}) == none
