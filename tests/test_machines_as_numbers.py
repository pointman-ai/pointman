"""Machines kept as their numbers (TYPES-19; James, thread 21109 [21167]: "on the internals we should be storing IDs
as the names can ofcourse change"). A board from before has a machine's name in each table: pg.SCHEMA moves it to
the machine's number as core starts, every row kept with its key (machine_keys) and its CHECK (iroh_endpoints), and
a second start moves nothing. Core's upgrade cards name no one machine: their label stays as it was signed."""

import pytest

from messageboard.server import approvals, db, pg, vault
from tests.test_board import env  # noqa: F401  (env is a fixture)

A, B, C = "a" * 64, "b" * 64, "c" * 64


def before(conn) -> None:
    """machine_keys and iroh_endpoints as they were, with a machine's name, and rows in them."""
    conn.execute("DROP TABLE machine_keys")
    conn.execute("""CREATE TABLE machine_keys (machine text PRIMARY KEY, public_key text NOT NULL, token_name text NOT NULL,
                                               updated_at double precision NOT NULL, approved_key text,
                                               approved_at double precision, approved_by text,
                                               opens text NOT NULL DEFAULT '', approved_token_name text)""")
    conn.execute("""INSERT INTO machine_keys (machine, public_key, token_name, updated_at, approved_key, approved_by,
                                              approved_token_name, opens)
                    VALUES ('mac-m4', 'k1', 'mac', 1, 'k1', 'james', 'mac', 'v1,age'), ('nixos', 'k2', 'nix', 2,
                            NULL, NULL, NULL, '')""")
    conn.execute("DROP TABLE iroh_endpoints")
    conn.execute("""CREATE TABLE iroh_endpoints (endpoint_id text PRIMARY KEY, workspace_id bigint NOT NULL, machine text,
                                                 device_id bigint, seen_at double precision NOT NULL,
                                                 CHECK ((machine IS NULL) <> (device_id IS NULL)))""")
    conn.execute("CREATE INDEX iroh_endpoints_machine ON iroh_endpoints(workspace_id, machine)")
    conn.execute("""INSERT INTO iroh_endpoints (endpoint_id, workspace_id, machine, device_id, seen_at)
                    VALUES (?, 1, 'mac-m4', NULL, 10), (?, 1, NULL, 7, 11), (?, 1, 'laptop', NULL, 12)""", (A, B, C))


def keys(conn) -> list[tuple]:
    return [tuple(r) for r in conn.execute(
        """SELECT mc.name, k.public_key, k.token_name, k.updated_at, k.approved_key, k.approved_by,
                  k.approved_token_name, k.opens
           FROM machine_keys k JOIN machines mc ON mc.id = k.machine_id ORDER BY mc.name""")]


def endpoints(conn) -> list[tuple]:
    return [tuple(r) for r in conn.execute(
        """SELECT e.endpoint_id, e.workspace_id, mc.name, e.device_id, e.seen_at
           FROM iroh_endpoints e LEFT JOIN machines mc ON mc.id = e.machine_id ORDER BY e.endpoint_id""")]


def constraint(conn, table: str, kind: str) -> list[str]:
    return [r[0] for r in conn.execute("""SELECT pg_get_constraintdef(oid) FROM pg_constraint
                                          WHERE conrelid = CAST(? AS regclass) AND contype = ?""", (table, kind))]


def test_a_board_from_before_moves_to_machines_numbers_once(env):  # noqa: F811
    env["client"].__exit__(None, None, None)   # core stops first, as before any restart: its reads can deadlock with the script (MB-986)
    conn = db.connect(env["data"] / "board.db")
    try:
        before(conn)
        pg.create_schema(conn)
        # every row, as it was, under its machine's number
        assert "machine" not in pg.columns(conn, "machine_keys") and "machine" not in pg.columns(conn, "iroh_endpoints")
        assert keys(conn) == [("mac-m4", "k1", "mac", 1.0, "k1", "james", "mac", "v1,age"),
                              ("nixos", "k2", "nix", 2.0, None, None, None, "")]
        assert endpoints(conn) == [(A, 1, "mac-m4", None, 10.0), (B, 1, None, 7, 11.0), (C, 1, "laptop", None, 12.0)]
        assert vault.machine_keys(conn, ["mac-m4", "nixos", "laptop"]) == {"mac-m4": "k1"}
        # the key, made again over the number: one row a machine
        assert constraint(conn, "machine_keys", "p") == ["PRIMARY KEY (machine_id)"]
        with pytest.raises(db.IntegrityError):
            conn.execute("""INSERT INTO machine_keys (machine_id, public_key, token_name, updated_at)
                            SELECT id, 'k3', 'mac', 3 FROM machines WHERE name = 'nixos'""")
        # the CHECK, made again over the number: a machine's or a device's, never both or neither
        assert constraint(conn, "iroh_endpoints", "c") == ["CHECK (((machine_id IS NULL) <> (device_id IS NULL)))"]
        for machine, device in ((None, None), ("mac-m4", 7)):
            with pytest.raises(db.IntegrityError):
                conn.execute("""INSERT INTO iroh_endpoints (endpoint_id, workspace_id, machine_id, device_id, seen_at)
                                VALUES (?, 1, (SELECT id FROM machines WHERE name = ?), ?, 13)""", ("d" * 64, machine, device))
        assert "machine_id" in conn.execute("SELECT indexdef FROM pg_indexes WHERE indexname = 'iroh_endpoints_machine'"
                                            ).fetchone()[0]

        # a second start moves nothing
        made, kept = conn.execute("SELECT id, name FROM machines ORDER BY id").fetchall(), (keys(conn), endpoints(conn))
        pg.create_schema(conn)
        assert (keys(conn), endpoints(conn)) == kept
        assert conn.execute("SELECT id, name FROM machines ORDER BY id").fetchall() == made
        assert conn.execute("SELECT mb_to_machines('machine_keys', 'machine', 'machine_id')").fetchone()[0] is None
        assert len(constraint(conn, "iroh_endpoints", "c")) == 1
    finally:
        conn.close()


def test_cards_keep_their_machine_and_signed_hash_through_the_move(env):  # noqa: F811
    """A node's card names its machine; core's upgrade card names the machines that have the profile, or none
    (upgrades.ask), and its device signs that text (approvals.card_sha256): it stays the card's, and no machine is
    made of it."""
    env["client"].__exit__(None, None, None)   # core stops first, as before any restart: its reads can deadlock with the script (MB-986)
    conn = db.connect(env["data"] / "board.db")
    try:
        conn.execute("ALTER TABLE approvals DROP COLUMN machines, DROP COLUMN machine_id, ADD COLUMN machine text NOT NULL")
        cards = {}
        for kind, machine in (("command", "mac-m4"), ("upgrade", "mac-m4, nixos"), ("upgrade", "")):
            aid = conn.execute("""INSERT INTO approvals (workspace_id, person_id, machine, asked_by, command, summary,
                                                         routes, lim, state, created_at, expires_at, kind, upgrade, plan)
                                  VALUES (1, 1, ?, 'mac', 'pm', 'a card', '[]', 1, 'pending', 0, 600, ?, ?, '[]')
                                  RETURNING id""",
                               (machine, kind, '{"profile": "lens"}' if kind == "upgrade" else None)).fetchone()[0]
            row = approvals._row(conn.execute("SELECT * FROM approvals WHERE id = ?", (aid,)).fetchone())
            cards[aid] = (machine, approvals.card_sha256(row))
        pg.create_schema(conn)
        for aid, (machine, sha) in cards.items():
            a = approvals.get(conn, aid)
            assert (a["machine"], approvals.card_sha256(a)) == (machine, sha)
        assert [r[0] for r in conn.execute("SELECT name FROM machines WHERE name IN ('', 'mac-m4, nixos')")] == []
        assert conn.execute("SELECT machines FROM approvals WHERE kind = 'command'").fetchone()[0] is None
        pg.create_schema(conn)                                        # a second start moves nothing
        assert {aid: approvals.get(conn, aid)["machine"] for aid in cards} == {a: m for a, (m, _) in cards.items()}
    finally:
        conn.close()
