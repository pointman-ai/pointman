"""TYPES-19, part 2b: the agents' and work's tables keep a machine by its number. A board from before moves on core's
first start, every row and key kept; a second start moves nothing; the stores read the names back as before; and a
rename changes one row of machines, or merges onto a name a node reported first."""

import time
from datetime import timezone

import pytest

from messageboard.server import admin, board, db, names, pg, sessions, telemetry, usage

# the tables as a board from before had them (pg.SCHEMA at 5cb02787): a machine's name where its number is now
BEFORE = """
ALTER TABLE members DROP COLUMN machine_id, DROP COLUMN spawned_machine_id, DROP COLUMN wake_machine_id,
    ADD COLUMN machine text, ADD COLUMN spawned_machine text, ADD COLUMN wake_machine text;
ALTER TABLE messages DROP COLUMN machine_id, ADD COLUMN machine text;
ALTER TABLE requests DROP COLUMN machine_id, ADD COLUMN machine text;
ALTER TABLE agent_runs DROP COLUMN machine_id, ADD COLUMN machine text;
ALTER TABLE session_lookups DROP COLUMN machine_id, ADD COLUMN machine text;
ALTER TABLE agent_settings DROP COLUMN machine_id CASCADE, ADD COLUMN machine text;
CREATE TRIGGER events_agent_settings_changed AFTER UPDATE ON agent_settings
    FOR EACH ROW WHEN (new.machine IS DISTINCT FROM old.machine) EXECUTE FUNCTION events_agent();
ALTER TABLE panes DROP COLUMN machine_id, ADD COLUMN machine text NOT NULL;
ALTER TABLE calls DROP COLUMN machine_id, ADD COLUMN machine text NOT NULL;
CREATE INDEX calls_open ON calls(machine) WHERE state <> 'ended';
DROP TABLE usage;
CREATE TABLE usage (machine text NOT NULL, session_id text NOT NULL, hour double precision NOT NULL, model text NOT NULL,
                    tool text NOT NULL DEFAULT 'claude', cwd text, input bigint NOT NULL DEFAULT 0,
                    output bigint NOT NULL DEFAULT 0, cache_read bigint NOT NULL DEFAULT 0,
                    cache_write bigint NOT NULL DEFAULT 0, turns bigint NOT NULL DEFAULT 0,
                    active_seconds double precision NOT NULL DEFAULT 0, updated_at double precision NOT NULL,
                    PRIMARY KEY (machine, session_id, hour, model));
CREATE INDEX usage_hour ON usage(hour);
DROP TABLE machine_metrics;
CREATE TABLE machine_metrics (machine text NOT NULL, t double precision NOT NULL, cpu double precision,
                              mem_used double precision, mem_total double precision, gpu double precision,
                              temp double precision, thermal text, load double precision);
CREATE INDEX machine_metrics_t ON machine_metrics(machine, t);
"""

# each table's rows, sorted, with the names a store reads back: what the move must keep
NAMED = "(SELECT name FROM machines WHERE id = {})"
AFTER = {
    "members": f"""SELECT handle, {NAMED.format('machine_id')}, {NAMED.format('spawned_machine_id')},
                          {NAMED.format('wake_machine_id')} FROM members WHERE handle IN ('scene', 'editor')""",
    "messages": f"SELECT body, {NAMED.format('machine_id')} FROM messages",
    "requests": f"SELECT kind, {NAMED.format('machine_id')} FROM requests",
    "agent_runs": f"SELECT status, {NAMED.format('machine_id')} FROM agent_runs",
    "usage": f"SELECT {NAMED.format('machine_id')}, session_id, model, output FROM usage",
    "machine_metrics": f"SELECT {NAMED.format('machine_id')}, t, cpu FROM machine_metrics",
    "session_lookups": f"SELECT tool_use_id, {NAMED.format('machine_id')} FROM session_lookups",
    "agent_settings": f"SELECT folder, {NAMED.format('machine_id')} FROM agent_settings",
    "panes": f"SELECT pane, {NAMED.format('machine_id')} FROM panes",
    "calls": f"SELECT state, {NAMED.format('machine_id')} FROM calls",
}
NUMBERS = {"members": ["machine_id", "spawned_machine_id", "wake_machine_id"], "messages": ["machine_id"],
           "requests": ["machine_id"], "agent_runs": ["machine_id"], "usage": ["machine_id"],
           "machine_metrics": ["machine_id"], "session_lookups": ["machine_id"], "agent_settings": ["machine_id"],
           "panes": ["machine_id"], "calls": ["machine_id"]}


@pytest.fixture
def conn(tmp_path):
    path = tmp_path / "board.db"
    db.init(path)
    c = db.connect(path)
    yield c
    c.close()


def rows(conn) -> dict[str, list[tuple]]:
    return {t: sorted((tuple(r) for r in conn.execute(q)), key=repr) for t, q in AFTER.items()}


def key(conn, table: str) -> list[str]:
    """The table's primary key's columns, in order."""
    return [r[0] for r in conn.execute(
        """SELECT a.attname FROM pg_constraint con CROSS JOIN LATERAL unnest(con.conkey) WITH ORDINALITY u(attnum, ord)
           JOIN pg_attribute a ON a.attrelid = con.conrelid AND a.attnum = u.attnum
           WHERE con.conrelid = ?::regclass AND con.contype = 'p' ORDER BY u.ord""", (table,))]


def index(conn, name: str) -> str:
    return conn.execute("SELECT indexdef FROM pg_indexes WHERE indexname = ?", (name,)).fetchone()[0]


def required(conn, table: str, col: str) -> bool:
    return conn.execute("""SELECT is_nullable = 'NO' FROM information_schema.columns WHERE table_schema = current_schema()
                           AND table_name = ? AND column_name = ?""", (table, col)).fetchone()[0]


def test_a_board_from_before_moves_every_machine_to_its_number_once(conn):
    james = db.owner_member(conn)
    scene = db.ensure_member(conn, "scene", "Scene", "agent", None)
    editor = db.ensure_member(conn, "editor", "Editor", "agent", None)
    general = conn.execute("SELECT id FROM channels WHERE name = 'general'").fetchone()[0]
    conn.commit()
    for statement in BEFORE.split(";"):
        if statement.strip():
            conn.execute(statement)
    conn.execute("UPDATE members SET machine = 'mac-m4', spawned_machine = 'mac-m4', wake_machine = 'nixos' "
                 "WHERE id = ?", (scene,))
    post = conn.execute("""INSERT INTO messages (channel_id, author_id, body, created_at, machine)
                           VALUES (?, ?, 'from the PC', 0, 'RTX box') RETURNING id""", (general, scene)).fetchone()[0]
    conn.execute("INSERT INTO messages (channel_id, author_id, body, created_at) VALUES (?, ?, 'from the app', 0)",
                 (general, james))
    conn.executemany("INSERT INTO requests (kind, machine, created_at, updated_at) VALUES (?, ?, 0, 0)",
                     [("agent.wake", "nixos"), ("render", None)])
    conn.execute("INSERT INTO agent_runs (member_id, status, started_at, machine) VALUES (?, 'done', 0, 'mac-m4')",
                 (scene,))
    conn.executemany("""INSERT INTO usage (machine, session_id, hour, model, output, updated_at)
                        VALUES (?, 'S1', 0, 'opus', ?, 0)""", [("mac-m4", 10), ("nixos", 20)])   # one key, two machines
    conn.executemany("INSERT INTO machine_metrics (machine, t, cpu) VALUES (?, ?, ?)",
                     [("mac-m4", 1, 50), ("mac-m4", 2, 60), ("nixos", 1, 5)])
    conn.execute("""INSERT INTO session_lookups (tool_use_id, member_id, created_at, session_id, machine)
                    VALUES ('tu1', ?, 0, 'S1', 'mac-m4')""", (scene,))
    conn.execute("""INSERT INTO agent_settings (member_id, workspace_id, machine, folder, source, updated_at)
                    VALUES (?, 1, 'nixos', '~/scene', 'core', 0)""", (scene,))
    conn.execute("""INSERT INTO panes (workspace_id, member_id, machine, extension, pane, target, key, opened_at)
                    VALUES (1, ?, 'studio', 'trace', 'live', '{}', 'k', 0)""", (james,))
    conn.execute("""INSERT INTO calls (workspace_id, thread_id, channel_id, machine, started_by, started_at, updated_at)
                    VALUES (1, ?, ?, 'studio', ?, 0, 0)""", (post, general, james))
    conn.commit()

    pg.create_schema(conn)
    moved = rows(conn)
    assert moved == {
        "members": [("editor", None, None, None), ("scene", "mac-m4", "mac-m4", "nixos")],
        "messages": [("from the PC", "RTX box"), ("from the app", None)],
        "requests": [("agent.wake", "nixos"), ("render", None)],
        "agent_runs": [("done", "mac-m4")],
        "usage": [("mac-m4", "S1", "opus", 10), ("nixos", "S1", "opus", 20)],
        "machine_metrics": [("mac-m4", 1.0, 50.0), ("mac-m4", 2.0, 60.0), ("nixos", 1.0, 5.0)],
        "session_lookups": [("tu1", "mac-m4")],
        "agent_settings": [("~/scene", "nixos")],
        "panes": [("live", "studio")],
        "calls": [("starting", "studio")],
    }
    # one row a machine, each column its number, its keys, indexes and NOT NULL made again over it
    assert [r[0] for r in conn.execute("SELECT name FROM machines ORDER BY name")] == \
        ["RTX box", "mac-m4", "nixos", "studio"]
    for t, cols in NUMBERS.items():
        assert not {"machine", "spawned_machine", "wake_machine"} & set(pg.columns(conn, t)), t
        assert set(cols) <= set(pg.columns(conn, t)), t
    assert key(conn, "usage") == ["machine_id", "session_id", "hour", "model"]
    assert [required(conn, t, "machine_id") for t in ("usage", "machine_metrics", "panes", "calls", "requests")] == \
        [True, True, True, True, False]
    assert "(machine_id, t)" in index(conn, "machine_metrics_t") and "(machine_id)" in index(conn, "calls_open")
    # the settings' trigger names the number now: a change of machine is an agent.updated
    before = conn.execute("SELECT COUNT(*) FROM events WHERE kind = 'agent.updated'").fetchone()[0]
    conn.execute("UPDATE agent_settings SET machine_id = ? WHERE member_id = ?", (names.machine_number(conn, "studio"), scene))
    assert conn.execute("SELECT COUNT(*) FROM events WHERE kind = 'agent.updated'").fetchone()[0] == before + 1
    # a graph run's `machine` is its runner's state, not a computer: still text
    assert "machine" in pg.columns(conn, "workflow_runs") and "machine_id" not in pg.columns(conn, "workflow_runs")

    # the stores read the names back as before
    m = board.member(conn, scene)
    assert (m["machine"], m["spawned_machine"], m["wake_machine"]) == ("mac-m4", "mac-m4", "nixos")
    assert sessions.looked_up(conn, "tu1")[2] == "mac-m4"
    assert {r["machine"]: r["output"] for r in usage.summary(conn, days=36500)["tokens"]["by_machine"]} == \
        {"mac-m4": 10, "nixos": 20}

    # a second start moves nothing
    conn.execute("UPDATE agent_settings SET machine_id = ? WHERE member_id = ?", (names.machine_number(conn, "nixos"), scene))
    pg.create_schema(conn)
    assert rows(conn) == moved
    for t, cols in NUMBERS.items():
        for col in cols:
            assert conn.execute("SELECT mb_to_machines(?, ?, ?)", (t, col.removesuffix("_id"), col)).fetchone()[0] \
                is None, (t, col)


def test_a_rename_changes_one_row_and_everything_reads_the_new_name(conn):
    scene = db.ensure_member(conn, "scene", "Scene", "agent", None)
    general = conn.execute("SELECT id FROM channels WHERE name = 'general'").fetchone()[0]
    session = sessions.create(conn, "S1", scene, "scene-1", "~/scene", "box-a", "idle")    # a session's member
    board.post(conn, general, scene, "from box-a", machine="box-a")
    usage.record(conn, "box-a", [{"session_id": "S1", "hour": time.time() // 3600 * 3600, "model": "opus", "output": 7}])
    telemetry.record(conn, "box-a", [{"t": time.time(), "cpu": 40}])
    conn.execute("UPDATE members SET wake_machine_id = ? WHERE id = ?", (names.machine_number(conn, "box-a"), scene))
    numbers = {t: sorted(r[0] for r in conn.execute(f"SELECT machine_id FROM {t}")) for t in ("usage", "machine_metrics")}
    machines = conn.execute("SELECT id, name, created_at FROM machines ORDER BY id").fetchall()
    box = names.machine(conn, name="box-a")

    with pytest.raises(admin.AdminError, match="look like an id"):
        admin.rename_machine(conn, "box-a", "machine_4")
    assert admin.rename_machine(conn, "box-a", "box-b") == 1

    # one row changed: its name; every table still holds the same number
    after = conn.execute("SELECT id, name, created_at FROM machines ORDER BY id").fetchall()
    assert [tuple(r) for r in after] == [(i, "box-b" if i == box else n, t) for i, n, t in machines]
    assert {t: sorted(r[0] for r in conn.execute(f"SELECT machine_id FROM {t}")) for t in numbers} == numbers
    # and everything reads the new name
    m = board.member(conn, session)
    assert m["machine"] == "box-b" and m["description"].endswith(" on box-b")
    assert board.member(conn, scene)["wake_machine"] == "box-b"
    assert [r["name"] for r in admin.list_machines(conn)] == ["box-b"]
    post = conn.execute("SELECT machine_id FROM messages WHERE body = 'from box-a'").fetchone()[0]
    assert names.machine_names(conn, [post]) == {box: "box-b"}
    assert [r["machine"] for r in usage.summary(conn)["tokens"]["by_machine"]] == ["box-b"]
    assert telemetry._machine_panels(conn, 0, 7, timezone.utc)["machines"]["data"]["rows"][0][0] == "box-b"
    with pytest.raises(admin.AdminError):
        admin.rename_machine(conn, "box-a", "box-c")              # nothing's called that any more


def test_a_rename_onto_a_name_a_node_reported_first_merges_it(conn):
    """The node reports under the new name before the rename (its agent.toml changed first): what it reported
    becomes the renamed machine's, the others moving (metrics'). A usage bucket under both names is one bucket reported
    twice (totals, not increments): the later report stays, never the two summed."""
    scene = db.ensure_member(conn, "scene", "Scene", "agent", None)
    now = time.time()
    hour = now // 3600 * 3600
    session = sessions.create(conn, "S1", scene, "scene-1", "~/scene", "old-mac", "idle")
    usage.record(conn, "old-mac", [{"session_id": "S1", "hour": hour, "model": "opus", "output": 7}])
    telemetry.record(conn, "old-mac", [{"t": now - 3, "cpu": 10}])
    usage.record(conn, "mac-m4", [{"session_id": "S1", "hour": hour, "model": "opus", "output": 9},     # same key
                                  {"session_id": "S2", "hour": hour, "model": "opus", "output": 3}])
    telemetry.record(conn, "mac-m4", [{"t": now - 2, "cpu": 20}, {"t": now - 1, "cpu": 30}])
    usage.record(conn, "mac-m4", [{"session_id": "S3", "hour": hour, "model": "opus", "output": 4}])
    usage.record(conn, "old-mac", [{"session_id": "S3", "hour": hour, "model": "opus", "output": 6}])    # later
    old, new = names.machine(conn, name="old-mac"), names.machine(conn, name="mac-m4")

    assert admin.rename_machine(conn, "old-mac", "mac-m4") == 1
    assert [tuple(r) for r in conn.execute("SELECT id, name FROM machines")] == [(old, "mac-m4")]
    assert sorted(tuple(r) for r in conn.execute("SELECT machine_id, session_id, output FROM usage")) == \
        [(old, "S1", 9), (old, "S2", 3), (old, "S3", 6)]       # each bucket's later total stays, under either name
    assert sorted(tuple(r) for r in conn.execute("SELECT machine_id, cpu FROM machine_metrics")) == \
        [(old, 10.0), (old, 20.0), (old, 30.0)]
    assert board.member(conn, session)["machine"] == "mac-m4"
    assert names.machine_number(conn, "old-mac", make=False) is None and new != old
