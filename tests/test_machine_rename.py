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
        conn.execute("INSERT INTO node_machines (token_id, machine, bound_at) VALUES (?, ?, ?)", (token, OLD, t))
        conn.execute("INSERT INTO machine_keys (machine, public_key, token_name, updated_at, approved_key) "
                     "VALUES (?, 'k', 'mac', ?, 'k')", (OLD, t))
        conn.execute("INSERT INTO node_health (workspace_id, machine, parts, reported_at) VALUES (1, ?, '[]', ?)",
                     (OLD, t))
        conn.execute("INSERT INTO resident_sessions (machine, handle, state, updated_at) "
                     "VALUES (?, 'scene', 'idle', ?)", (OLD, t))
        # a node that reported under the new name before the rename: its key isn't approved, so it gives way
        conn.execute("INSERT INTO machine_keys (machine, public_key, token_name, updated_at) VALUES (?, 'k', 'mac', ?)",
                     (NEW, t))

        with pytest.raises(admin.AdminError, match="letters, digits"):
            admin.rename_machine(conn, OLD, "Mac M4")
        assert admin.rename_machine(conn, OLD, NEW) == 1

        def one(sql):
            return conn.execute(sql).fetchone()[0]

        assert one(f"SELECT {names.machine_named('machine_id')} FROM members WHERE session_id = 'S1'") == NEW
        assert one(f"SELECT {names.machine_named('spawned_machine_id')} FROM members WHERE id = {scene}") == NEW
        assert one(f"SELECT {names.machine_named('machine_id')} FROM agent_settings WHERE member_id = {scene}") == NEW
        assert one("SELECT machine FROM node_machines") == NEW
        assert conn.execute("SELECT machine, approved_key FROM machine_keys").fetchall() == [(NEW, "k")]
        assert one("SELECT COUNT(*) FROM node_health") == 0 and one("SELECT COUNT(*) FROM resident_sessions") == 0
        # a name that's taken by a machine with an approved key isn't
        sessions.create(conn, "S2", scene, "scene-2", "/Users/j/scene", "nixos", "idle")
        with pytest.raises(admin.AdminError, match="already a machine called mac-m4"):
            admin.rename_machine(conn, "nixos", NEW)
    finally:
        conn.close()
