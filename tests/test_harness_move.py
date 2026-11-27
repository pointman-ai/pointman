"""AGC-94: an agent's client became its harness. A board from before keeps the old names in its stored rows; core's
start moves each by its fields (typed/storedrefs.py), never by its text, a second start moves nothing, and a dry run
counts without writing. Nodes are served only the releases their version runs (v1/extensions.py)."""

import json

from messageboard.server import db
from messageboard.typed import storedrefs
from pointman.v1 import blocks_pb2, extensions_pb2
from tests.test_board import channel_id, env  # noqa: F401  (a fixture)
from tests.test_harnesses import FULL
from tests.test_types20_stored import moved

OLD_MANIFEST = FULL.replace("[harness", "[client")


def test_the_walk_renames_old_fields_and_enums_where_the_message_has_the_new_name():
    B = blocks_pb2.Block.DESCRIPTOR
    assert storedrefs.moved(B, {"spawn": {"agent": {"id": "mem_1"}, "client": "codex"}}) == \
        ({"spawn": {"agent": {"id": "mem_1"}, "harness": "codex"}}, True)
    # words that say it, and a field the message never had, are left
    for same in ({"text": {"markdown": '"client": "codex"'}}, {"spawn": {"harness": "codex", "client": "x"}}):
        assert storedrefs.moved(B, same) == (same, False)
    kind = extensions_pb2.Extension.DESCRIPTOR
    assert storedrefs.moved(kind, {"kind": "KIND_CLIENT"}) == ({"kind": "KIND_HARNESS"}, True)


def test_a_manifest_keeps_its_lines_and_only_its_names_move():
    old = '# a client\n[agent]\nclients = ["claude",\n  "codex"]\nclient = "codex"\n[behavior]\nclients = ["claude"]\n'
    assert storedrefs.manifest_moved(old) == \
        '# a client\n[agent]\nharnesses = ["claude",\n  "codex"]\nharness = "codex"\n[behavior]\nharnesses = ["claude"]\n'
    assert storedrefs.manifest_moved(OLD_MANIFEST) == FULL
    assert storedrefs.manifest_moved(FULL) is None                           # nothing old
    assert storedrefs.manifest_moved('[agent.x]\nclient = 1\n[agent]\nclients = ["a"]\n') is None   # unknown: left


def test_an_old_boards_rows_move_once_and_a_dry_run_writes_nothing(env):  # noqa: F811
    c, james = env["client"], env["james"]
    post = c.post(f"/api/channels/{channel_id(c, james, 'general')}/messages", json={"body": "Spawning"},
                  headers=james).json()
    conn = db.connect(env["data"] / "board.db")
    try:
        conn.execute("INSERT INTO post_blocks (message_id, parent_id, slot, position, family, body) "
                     "VALUES (?, NULL, '', 1, 'spawn', ?)", (post["id"], '{"spawn":{"client":"codex"}}'))
        wake, spawn, install = (conn.execute(
            "INSERT INTO requests (kind, params, created_at, updated_at) VALUES (?, ?, 0, 0) RETURNING id",
            (k, json.dumps(p, separators=(",", ":")))).fetchone()["id"]
            for k, p in (("agent.wake", {"handle": "scene", "client": "codex"}),
                         ("spawn", {"handle": "ux2", "type": "codex", "dir": "~"}), ("client.install", {})))
        conn.execute("INSERT INTO audit (at, workspace_id, member_id, action, target, detail) "
                     "VALUES (0, 1, 1, 'secret.store', 'codex.signin', '{\"client\":\"codex\"}')")
        row = conn.execute("SELECT id FROM extension_releases LIMIT 1").fetchone()
        if row:
            conn.execute("UPDATE extension_releases SET manifest = ? WHERE id = ?", (OLD_MANIFEST, row["id"]))

        storedrefs.DRY = True
        try:
            dry = storedrefs.move(conn)
        finally:
            storedrefs.DRY = False
        assert dry["requests.params"]["moved"] == 3 and dry["audit.detail"]["moved"] == 1
        assert conn.execute("SELECT kind FROM requests WHERE id = ?", (install,)).fetchone()["kind"] == "client.install"

        assert moved(conn, "post_blocks.body")[1] == 1
        assert moved(conn, "requests.params") == (0, 0, 0)          # moved by the walk just before
        params = {r["id"]: json.loads(r["params"]) for r in conn.execute("SELECT id, params FROM requests")}
        assert params[wake] == {"handle": "scene", "harness": "codex"}
        assert params[spawn] == {"handle": "ux2", "harness": "codex", "dir": "~"}
        assert conn.execute("SELECT kind FROM requests WHERE id = ?", (install,)).fetchone()["kind"] == \
            "harness.install"
        assert json.loads(conn.execute("SELECT detail FROM audit WHERE action = 'secret.store'").fetchone()["detail"]) \
            == {"harness": "codex"}
        body = conn.execute("SELECT body FROM post_blocks WHERE family = 'spawn'").fetchone()["body"]
        assert json.loads(body) == {"spawn": {"harness": "codex"}}
        if row:
            assert conn.execute("SELECT manifest FROM extension_releases WHERE id = ?", (row["id"],)).fetchone()[0] == FULL
        assert all(v["moved"] == 0 for v in storedrefs.move(conn).values())   # the next start: nothing
    finally:
        conn.close()
