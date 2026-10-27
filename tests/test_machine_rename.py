"""Renaming a machine moves everything that names it (James, thread 2850 [3791]: the Mac becomes
mac-m4): its agents' settings and where despawned ones come back, its node, its key and seals, and its
history; what its node reports is reported again under the new name. New names are letters, digits,
- and _ (thread 2255 [3306])."""

import time

import pytest

from messageboard.server import admin, db, names, sessions
from tests.test_board import env  # noqa: F401  (env is a fixture)

OLD, NEW = "M4 Max MacBook Pro", "mac-m4"


def test_everything_named_by_the_machine_moves(env):  # noqa: F811
    conn = db.connect(env["data"] / "board.db")
    try:
        scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
        t = time.time()
        sessions.create(conn, "S1", scene, "scene-1", "/Users/j/scene", OLD, "idle")
        conn.execute("UPDATE members SET spawned_machine_id = ? WHERE id = ?", (names.machine_number(conn, OLD), scene))
        conn.execute("INSERT INTO agent_settings (member_id, workspace_id, machine_id, source, updated_at) "
                     "VALUES (?, 1, ?, 'core', ?)", (scene, names.machine_number(conn, OLD), t))
        token = conn.execute("SELECT id FROM tokens ORDER BY id LIMIT 1").fetchone()[0]
        old = names.machine_number(conn, OLD)
        conn.execute("INSERT INTO node_machines (token_id, machine_id, bound_at) VALUES (?, ?, ?)", (token, old, t))
        conn.execute("INSERT INTO machine_keys (machine_id, public_key, token_name, updated_at, approved_key) "
                     "VALUES (?, 'k', 'mac', ?, 'k')", (old, t))
        conn.execute("INSERT INTO node_health (workspace_id, machine_id, parts, reported_at) VALUES (1, ?, '[]', ?)",
                     (old, t))
        conn.execute("INSERT INTO resident_sessions (machine_id, member_id, state, updated_at) "
                     "VALUES (?, ?, 'idle', ?)", (names.machine_number(conn, OLD), scene, t))
        # a node that reported under the new name before the rename: its key isn't approved, so it gives way
        conn.execute("INSERT INTO machine_keys (machine_id, public_key, token_name, updated_at) VALUES (?, 'k', 'mac', ?)",
                     (names.machine_number(conn, NEW), t))

        with pytest.raises(admin.AdminError, match="letters, digits"):
            admin.rename_machine(conn, OLD, "Mac M4")
        assert admin.rename_machine(conn, OLD, NEW) == 1

        def one(sql):
            return conn.execute(sql).fetchone()[0]

        assert one(f"SELECT {names.machine_named('machine_id')} FROM members WHERE session_id = 'S1'") == NEW
        assert one(f"SELECT {names.machine_named('spawned_machine_id')} FROM members WHERE id = {scene}") == NEW
        assert one(f"SELECT {names.machine_named('machine_id')} FROM agent_settings WHERE member_id = {scene}") == NEW
        assert one("SELECT mc.name FROM node_machines n JOIN machines mc ON mc.id = n.machine_id") == NEW
        assert conn.execute("""SELECT mc.name, k.approved_key FROM machine_keys k
                               JOIN machines mc ON mc.id = k.machine_id""").fetchall() == [(NEW, "k")]
        assert one("SELECT COUNT(*) FROM node_health") == 0      # its node reports it again
        # an agent's resident session stays the machine's, under its number, and reads the new name
        assert conn.execute("""SELECT mc.name, r.member_id FROM resident_sessions r
                               JOIN machines mc ON mc.id = r.machine_id""").fetchall() == [(NEW, scene)]
        # a name that's taken by a machine with an approved key isn't
        sessions.create(conn, "S2", scene, "scene-2", "/Users/j/scene", "nixos", "idle")
        with pytest.raises(admin.AdminError, match="already a machine called mac-m4"):
            admin.rename_machine(conn, "nixos", NEW)
    finally:
        conn.close()
