"""TYPES-19: a board from before stores machines, agents and vault items by name; core's first start on it moves each
column to its number (pg.SCHEMA's mb_to_machines, mb_to_members, mb_to_secrets), keeping every row and its keys, and a
second start moves nothing."""

import pytest

from messageboard.server import audit, db, names, pg


@pytest.fixture
def conn(tmp_path):
    path = tmp_path / "board.db"
    db.init(path)
    c = db.connect(path)
    yield c
    c.close()


def test_a_machines_name_moves_to_its_number_with_its_keys_and_checks(conn):
    conn.execute("""CREATE TABLE t19_keyed (machine text NOT NULL, session text NOT NULL, n integer,
                                            PRIMARY KEY (machine, session))""")
    conn.execute("""CREATE TABLE t19_loose (id integer PRIMARY KEY, machine text, device bigint,
                                            CHECK ((machine IS NULL) <> (device IS NULL)))""")
    conn.execute("CREATE INDEX t19_loose_machine ON t19_loose(machine)")
    conn.executemany("INSERT INTO t19_keyed VALUES (?, ?, ?)",
                     [("mac-m4", "a", 1), ("mac-m4", "b", 2), ("nixos", "a", 3)])
    conn.executemany("INSERT INTO t19_loose VALUES (?, ?, ?)", [(1, "nixos", None), (2, None, 7), (3, "studio", None)])
    known = names.machine_number(conn, "nixos")

    assert conn.execute("SELECT mb_to_machines('t19_keyed', 'machine', 'machine_id')").fetchone()[0] == 3
    assert conn.execute("SELECT mb_to_machines('t19_loose', 'machine', 'machine_id')").fetchone()[0] == 2

    ids = names.machine_ids(conn, ["mac-m4", "nixos", "studio"])
    assert ids["nixos"] == known                                        # one that was there keeps its number
    assert [tuple(r) for r in conn.execute("SELECT machine_id, session, n FROM t19_keyed ORDER BY n")] == \
        [(ids["mac-m4"], "a", 1), (ids["mac-m4"], "b", 2), (ids["nixos"], "a", 3)]
    assert [tuple(r) for r in conn.execute("SELECT id, machine_id, device FROM t19_loose ORDER BY id")] == \
        [(1, ids["nixos"], None), (2, None, 7), (3, ids["studio"], None)]
    assert pg.columns(conn, "t19_keyed") == ["session", "n", "machine_id"]
    # the key is made again over the number, NOT NULL with it; a machine no table names can't be stored
    with pytest.raises(Exception):
        conn.execute("INSERT INTO t19_keyed (machine_id, session) VALUES (?, 'a')", (ids["mac-m4"],))
    conn.rollback()
    with pytest.raises(Exception):
        conn.execute("INSERT INTO t19_keyed (machine_id, session) VALUES (NULL, 'c')")
    conn.rollback()
    with pytest.raises(Exception):
        conn.execute("INSERT INTO t19_loose (id, machine_id) VALUES (9, 999999)")
    conn.rollback()

    # a second start moves nothing
    assert conn.execute("SELECT mb_to_machines('t19_keyed', 'machine', 'machine_id')").fetchone()[0] is None
    assert conn.execute("SELECT COUNT(*) FROM t19_keyed").fetchone()[0] == 3


def test_a_move_fires_no_trigger_and_leaves_them_on(conn):
    """A move isn't a change anyone made: a table's own triggers (an event per approval card, say) don't fire for its
    rows, and fire again afterwards."""
    conn.execute("CREATE TABLE t19_fired (n integer)")
    conn.execute("CREATE TABLE t19_watched (id integer PRIMARY KEY, machine text)")
    conn.execute("""CREATE FUNCTION t19_fire() RETURNS trigger LANGUAGE plpgsql AS $$
                    BEGIN INSERT INTO t19_fired VALUES (1); RETURN NULL; END $$""")
    conn.execute("CREATE TRIGGER t19_fire AFTER UPDATE OR DELETE ON t19_watched FOR EACH ROW EXECUTE FUNCTION t19_fire()")
    conn.executemany("INSERT INTO t19_watched VALUES (?, ?)", [(1, "mac-m4"), (2, "nixos"), (3, None)])

    assert conn.execute("SELECT mb_to_machines('t19_watched', 'machine', 'machine_id')").fetchone()[0] == 2
    assert conn.execute("SELECT COUNT(*) FROM t19_fired").fetchone()[0] == 0
    conn.execute("UPDATE t19_watched SET machine_id = NULL WHERE id = 1")
    assert conn.execute("SELECT COUNT(*) FROM t19_fired").fetchone()[0] == 1


def test_a_handle_moves_to_its_member_through_a_rename_and_one_key_keeps_todays_row(conn):
    scene = db.ensure_member(conn, "scene", "Scene", "agent", None)
    editor = db.ensure_member(conn, "editor", "Editor", "agent", None)
    audit.record(conn, editor, "member.rename", "@editor", {"old": "cutter"}, workspace_id=1)
    conn.execute("CREATE TABLE t19_wakes (handle text PRIMARY KEY, last_id bigint NOT NULL)")
    conn.execute("CREATE TABLE t19_notes (id integer PRIMARY KEY, author text)")
    conn.executemany("INSERT INTO t19_wakes VALUES (?, ?)",
                     [("scene", 10), ("editor", 8), ("cutter", 5), ("ghost", 1)])     # (today's row first: older)
    conn.executemany("INSERT INTO t19_notes VALUES (?, ?)", [(1, "Scene"), (2, "cutter"), (3, "ghost"), (4, None)])

    # cutter is editor's old handle and shares its key with editor's own row: today's stays. ghost was nobody's
    assert conn.execute("SELECT mb_to_members('t19_wakes', 'handle', 'member_id')").fetchone()[0] == 2
    assert [tuple(r) for r in conn.execute("SELECT member_id, last_id FROM t19_wakes ORDER BY member_id")] == \
        [(scene, 10), (editor, 8)]
    # a column outside any key keeps every row, a name nobody had without its number
    assert conn.execute("SELECT mb_to_members('t19_notes', 'author', 'author_id')").fetchone()[0] == 2
    assert [tuple(r) for r in conn.execute("SELECT id, author_id FROM t19_notes ORDER BY id")] == \
        [(1, scene), (2, editor), (3, None), (4, None)]
    assert conn.execute("SELECT mb_to_members('t19_wakes', 'handle', 'member_id')").fetchone()[0] is None


def test_vault_items_from_before_get_their_own_numbers_and_keep_their_names(conn):
    james = db.owner_member(conn)
    conn.execute("DROP TABLE vault_items CASCADE")
    conn.execute("""CREATE TABLE vault_items (name text PRIMARY KEY, created_by bigint NOT NULL REFERENCES members(id),
                    created_at double precision NOT NULL, note text, revoked_at double precision, revoked_by text,
                    workspace_id bigint NOT NULL DEFAULT 1)""")
    conn.executemany("INSERT INTO vault_items (name, created_by, created_at) VALUES (?, ?, 0)",
                     [("OPENAI_API_KEY", james), ("oauth.github.james", james)])
    conn.commit()
    pg.create_schema(conn)
    rows = {r["name"]: r["id"] for r in conn.execute("SELECT id, name FROM vault_items")}
    assert sorted(rows) == ["OPENAI_API_KEY", "oauth.github.james"] and len(set(rows.values())) == 2
    assert names.secret(conn, 1, name="OPENAI_API_KEY") == rows["OPENAI_API_KEY"]
    assert names.secret_names(conn, 1, rows.values()) == {v: k for k, v in rows.items()}
    with pytest.raises(Exception):                                     # names stay unique
        conn.execute("INSERT INTO vault_items (name, created_by, created_at) VALUES ('OPENAI_API_KEY', ?, 0)", (james,))
    conn.rollback()
    pg.create_schema(conn)                                              # and a second start changes nothing
    assert {r["name"]: r["id"] for r in conn.execute("SELECT id, name FROM vault_items")} == rows


def test_names_resolve_an_id_a_name_or_a_pair_that_agrees(conn):
    scene = db.ensure_member(conn, "scene", "Scene", "agent", None)
    m4 = names.machine_number(conn, "mac-m4")
    assert names.member(conn, name="@Scene") == names.member(conn, id=f"mem_{scene}") == scene
    assert names.member(conn, id=f"mem_{scene}", name="scene") == scene
    assert names.machine(conn, id=names.ident("machine", m4), name="mac-m4") == m4
    with pytest.raises(names.Disagree) as e:
        names.machine(conn, id=f"machine_{m4}", name="nixos")
    assert str(e.value) == f"machine_{m4} is mac-m4, not nixos"
    for bad in ({}, {"id": "mem_1"}, {"id": "machine_x"}, {"id": "machine_01"}, {"name": "nixos"}):
        with pytest.raises(names.NotFound):
            names.machine(conn, **bad)
    with pytest.raises(names.NotFound) as e:
        names.machine_ids(conn, ["mac-m4", "nixos"])
    assert e.value.given == "nixos"
    assert names.machine_number(conn, "nixos", make=False) is None
    assert names.machine_number(conn, "mac-m4") == m4                    # made once, found after
    assert names.machine_names(conn, [m4, 999999]) == {m4: "mac-m4"}
    assert [names.id_shaped(n) for n in ("mem_5", "machine_4", "mac-m4", "scene", "sec_", "Mem_5")] == \
        [True, True, False, False, False, False]


def test_no_new_name_is_shaped_like_an_id(conn):
    """James asked whether names can conflict (thread 21109 [21175]): a handle like mem_5 would only be reachable
    as @mem_5, since an id is read first. So no new handle, channel or vault item is shaped like one."""
    from messageboard.server import admin, board, sessions, spawning, vault

    scene = db.ensure_member(conn, "scene", "Scene", "agent", None)
    james = db.owner_member(conn)
    with pytest.raises(board.BoardError, match="@mem_5 looks like an id"):
        board.rename(conn, scene, "mem_5")
    with pytest.raises(admin.AdminError, match="looks like an id"):
        admin.upsert_member(conn, "thr_42")
    with pytest.raises(spawning.SpawnError, match="looks like an id"):
        spawning.spawn(conn, james, "task_412", None, channel_id=1)
    with pytest.raises(board.BoardError, match="#general_2 looks like an id"):
        board.create_channel(conn, "general_2", None, james)
    with pytest.raises(board.BoardError, match="looks like an id"):
        vault.store(conn, name="secret_9", member_id=james, machine="mac-m4", grant=[], hours=None, note="",
                    channel_id=None, thread_id=None, title=None, text="")
    assert sessions.handle_for(conn, "mem_5", "abcdef") == "mem-5"          # a session's own name is made safe
    # names that only look a little like ids are fine
    assert board.rename(conn, scene, "scene_v2") == ("scene", "scene_v2")
    assert board.create_channel(conn, "pm_voice", None, james) > 0
    assert names.member(conn, name="scene_v2") == scene
