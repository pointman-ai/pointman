"""Every kind a person can open as a reference (refkinds.py, MB-659; loupe's interface, 22629 [22754]): each kind's
bare id and address found when it's this workspace's, its TextRef naming it by the .proto's id, its summary in Linked
with its own state, and resolved for the reader: no_access for what isn't theirs, missing once it's gone."""

import time

from messageboard.server import db, names, needs
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_replies import ok, say, start
from tests.test_text_refs import kind, project, read

W = "/v1/workspaces/ws_1"


def plant(env) -> dict:
    """One of each kind, as their own code leaves them, in the workspace (ids by kind)."""
    now = time.time()
    conn = db.connect(env["data"] / "board.db")
    try:
        [(james, )] = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchall()
        [(scene, )] = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchall()
        [(general, )] = conn.execute("SELECT id FROM channels WHERE name = 'general' AND workspace_id = 1").fetchall()
        [(proj, )] = conn.execute("SELECT id FROM items WHERE ref = 'MB'").fetchall()
        thread = conn.execute("SELECT id FROM messages WHERE channel_id = ? ORDER BY id LIMIT 1", (general,)).fetchone()[0]
        with db.transaction(conn):
            def one(sql, args):
                return conn.execute(sql + " RETURNING id", args).fetchone()[0]
            got = {
                "call": one("""WITH mc AS (INSERT INTO machines (name, created_at) VALUES ('mac-m4', 0) ON CONFLICT (name) DO UPDATE SET name = excluded.name RETURNING id) INSERT INTO calls (workspace_id, thread_id, channel_id, machine_id, state, started_by, started_at,
                                                  updated_at) VALUES (1, ?, ?, (SELECT id FROM mc), 'live', ?, ?, ?)""",
                            (thread, general, james, now, now)),
                "run": one("""INSERT INTO agent_runs (member_id, channel_id, thread_id, status, started_at, activity)
                              VALUES (?, ?, ?, 'running', ?, 'reading')""", (scene, general, thread, now)),
                "job": one("""WITH mc AS (INSERT INTO machines (name, created_at) VALUES ('mac-m4', 0) ON CONFLICT (name) DO UPDATE SET name = excluded.name RETURNING id) INSERT INTO requests (kind, status, progress, machine_id, created_at, updated_at, workspace_id)
                              VALUES ('blender.render', 'running', 0.5, (SELECT id FROM mc), ?, ?, 1)""", (now, now)),
                "approval": one("""INSERT INTO approvals (workspace_id, person_id, machine_id, asked_by, command, summary,
                                                          routes, lim, state, created_at, expires_at)
                                   VALUES (1, ?, ?, 'scene', 'pm', 'read your inbox', '[]', 1, 'pending', ?, ?)""",
                                (james, names.machine_number(conn, "mac-m4"), now, now + 600)),
                "pane": one("""WITH mc AS (INSERT INTO machines (name, created_at) VALUES ('mac-m4', 0) ON CONFLICT (name) DO UPDATE SET name = excluded.name RETURNING id) INSERT INTO panes (workspace_id, member_id, machine_id, extension, pane, target, key, title,
                                                  opened_at) VALUES (1, ?, (SELECT id FROM mc), 'youtube', 'view', '{}', 'k', 'Uploads', ?)""",
                            (james, now)),
                "terminal": one("""INSERT INTO terminals (workspace_id, member_id, machine_id, kind, agent_id,
                                                          opened_at) VALUES (1, ?, ?, 'session', ?, ?)""",
                                (james, names.machine_number(conn, "mac-m4"), scene, now)),
                "milestone": one("""INSERT INTO milestones (workspace_id, project_id, slug, title, target, created_at)
                                    VALUES (1, ?, 'beta', 'Beta', '2026-11-01', ?)""", (proj, now)),
                "sprint": one("""INSERT INTO sprints (workspace_id, team, name, start, finish, created_at)
                                 VALUES (1, 'core', 'Week 44', '2026-10-26', '2026-11-01', ?)""", (now, )),
            }
            conn.execute("""INSERT INTO machine_keys (machine_id, public_key, token_name, updated_at)
                            VALUES (?, 'pk', 'nobody', ?)""", (names.machine_number(conn, "mac-m4"), now))
            got["secret"] = one("""INSERT INTO vault_items (name, created_by, created_at, workspace_id)
                                   VALUES ('GRAFANA_KEY', ?, ?, 1)""", (james, now))
            got["machine"] = names.machine_number(conn, "mac-m4")   # as a node's report makes it (TYPES-19)
            needs.put_one(conn, 1, "agents/scene", {"id": "agents/scene/look", "state": "blocked", "title": "Look",
                                                     "for": ["james"]}, "agent:scene")
        return got
    finally:
        conn.close()


def test_every_kind_is_a_reference_with_its_state(env):  # noqa: F811
    c, james, editor = env["client"], env["james"], env["editor"]
    project(c, james)
    t = start(c, james, "Kinds", "start")
    ids = plant(env)
    text = (f"call_{ids['call']} run_{ids['run']} job_{ids['job']} apr_{ids['approval']} pane_{ids['pane']} "
            f"term_{ids['terminal']} pointman://machine/mac-m4 pointman://extension/github "
            f"pointman://secret/GRAFANA_KEY pointman://needs/agents/scene/look "
            f"pointman://project/MB?milestone={ids['milestone']} sprint_{ids['sprint']} pointman://project/MB "
            f"pointman://project/MB?label=design. Not call/{ids['call']}, call_999999, GRAFANA_KEY, "
            f"pointman://node/mac-m4, pointman://machine/elsewhere or pointman://extension/nothing-here")
    p = say(c, james, t["id"], text)
    got = read(c, james, p)
    refs = got["activity"]["refs"]
    assert [(kind(r), r["state"]) for r in refs] == [
        ("call", "STATE_OPEN"), ("run", "STATE_OPEN"), ("job", "STATE_OPEN"), ("approval", "STATE_OPEN"),
        ("pane", "STATE_OPEN"), ("terminal", "STATE_OPEN"), ("machine", "STATE_OPEN"), ("extension", "STATE_OPEN"),
        ("secret", "STATE_OPEN"), ("needRecord", "STATE_OPEN"), ("milestone", "STATE_OPEN"),
        ("sprint", "STATE_OPEN"), ("project", "STATE_OPEN"), (None, "STATE_OPEN")], refs
    objects = [r.get("object") for r in refs]
    assert objects[0] == {"call": {"id": f"call_{ids['call']}"}}
    assert objects[3] == {"approval": {"id": f"apr_{ids['approval']}"}}
    assert objects[6] == {"machine": {"id": f"machine_{ids['machine']}", "name": "mac-m4"}}
    assert objects[7] == {"extension": {"id": "github"}}
    assert objects[8] == {"secret": {"id": f"secret_{ids['secret']}", "name": "GRAFANA_KEY"}}
    assert objects[9] == {"needRecord": {"id": "agents/scene/look"}}
    assert objects[10] == {"milestone": {"id": f"ms_{ids['milestone']}"}}
    assert refs[13]["label"] == "design"                         # a label: its words, no id type
    linked = got["linked"]
    assert [(x["id"], x["state"], x.get("members")) for x in linked["calls"]] == [
        (f"call_{ids['call']}", "STATE_LIVE", None)]
    assert [(x["state"], x["activity"]) for x in linked["runs"]] == [("STATE_RUNNING", "reading")]
    assert [(x["kind"], x["state"], x["progress"]) for x in linked["jobs"]] == [("blender.render", "STATE_RUNNING", 0.5)]
    assert [(x["summary"], x["state"]) for x in linked["approvals"]] == [("read your inbox", "STATE_PENDING")]
    assert [(x["title"], x["extension"], x["state"]) for x in linked["panes"]] == [
        ("Uploads", {"id": "youtube"}, "STATE_OPEN")]
    assert [(x["live"], x["kind"]) for x in linked["terminals"]] == [(True, "KIND_SESSION")]
    assert [(x["id"], x["name"], x["state"]) for x in linked["machines"]] == [
        (f"machine_{ids['machine']}", "mac-m4", "STATE_PENDING")]
    assert [(x["id"], x["name"]) for x in linked["secrets"]] == [(f"secret_{ids['secret']}", "GRAFANA_KEY")]
    assert linked["secrets"][0]["shared"]
    assert [(x["title"], x["state"]) for x in linked["needRecords"]] == [("Look", "STATE_BLOCKED")]
    assert [(x["title"], x["target"]) for x in linked["milestones"]] == [("Beta", {"year": 2026, "month": 11, "day": 1})]
    assert [x["name"] for x in linked["sprints"]] == ["Week 44"]
    assert [x["id"] for x in linked["extensions"]] == ["github"]
    # someone else: what's only James's (his approval, pane, terminal, Needs you record) shows only what was written
    other = read(c, editor, p)
    hidden = [r for r in other["activity"]["refs"] if r["state"] == "STATE_NO_ACCESS"]
    assert [r["written"] for r in hidden] == [f"apr_{ids['approval']}", f"pane_{ids['pane']}",
                                              f"term_{ids['terminal']}", "pointman://needs/agents/scene/look"]
    assert all("object" not in r for r in hidden)
    for k in ("approvals", "panes", "terminals", "needRecords"):
        assert not other["linked"].get(k), k
    # gone: missing; ended: done
    conn = db.connect(env["data"] / "board.db")
    try:
        conn.execute("UPDATE calls SET state = 'ended', end_reason = 'ended', ended_at = ? WHERE id = ?",
                     (time.time(), ids["call"]))
        conn.execute("DELETE FROM requests WHERE id = ?", (ids["job"], ))
    finally:
        conn.close()
    refs = read(c, james, p)["activity"]["refs"]
    assert (refs[0]["state"], refs[2]["state"]) == ("STATE_DONE", "STATE_MISSING")
