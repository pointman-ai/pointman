"""An extension's vault items follow it to the machines it's on (ext_vault.py; MB-585, James, thread 649 [17709]):
rota's accounts are sealed for a machine as rota is installed there, before its node has the job."""

import json

from messageboard.server import db, ext_scope, ext_vault, names, vault
from tests.fake_waker import world  # noqa: F401  (world is a fixture)
from tests.test_mcp_servers import approve, connect, jobs, store
from tests.test_server import make_token


def holder(world, conn) -> str:
    """laptop: approved, online (a heartbeat just now), and where the items are sealed now. Its token."""
    laptop = make_token(world["data"], "laptop", "daemon", "agent")
    approve(conn, "laptop", "laptop")
    world["client"].post("/api/agent/heartbeat", json={"info": {"hostname": "laptop"}}, headers=laptop)
    return laptop


def reports(conn, machine: str, *extensions: str) -> None:
    """`machine`'s node last reported these extensions installed (node health)."""
    parts = json.dumps([{"id": "node", "kind": "node"}, *({"id": f"extension/{e}", "kind": "extension"}
                                                          for e in extensions)])
    conn.execute("""INSERT INTO node_health (workspace_id, machine_id, parts, reported_at) VALUES (1, ?, ?, ?)
                    ON CONFLICT (workspace_id, machine_id) DO UPDATE SET parts = excluded.parts""",
                 (names.machine_number(conn, machine), parts, db.now()))


def test_an_install_seals_the_extensions_items_for_its_machine_first(world):
    c, conn = world["client"], connect(world)
    laptop = holder(world, conn)
    approve(conn, "air")
    home, work = store(conn, "rota.home", {"laptop": "h"}), store(conn, "rota.work", {"laptop": "w"})
    store(conn, "rotax.key", {"laptop": "x"})          # another extension's, whose id starts the same
    store(conn, "LINEAR_KEY", {"laptop": "l"})         # nobody's extension's
    with db.transaction(conn):
        install = ext_scope.queue(conn, 1, "air", "rota", "extension.install")
    # laptop, which holds them, is asked to seal each of rota's for air, before air's node has the install
    assert jobs(conn, "secret_reseal") == [("laptop", {"secret_id": home, "machines": ["air"]}),
                                           ("laptop", {"secret_id": work, "machines": ["air"]})]
    asked = [r[0] for r in conn.execute("SELECT id FROM requests WHERE kind = 'secret_reseal'")]
    assert max(asked) < install
    # asked once; a removal, and a machine not approved for secrets, ask nothing
    with db.transaction(conn):
        names.machine_number(conn, "kiosk")       # (kiosk: a machine core knows, as its node's report made it)
        ext_scope.queue(conn, 1, "air", "rota", "extension.install")
        ext_scope.queue(conn, 1, "air", "rota", "extension.remove")
        ext_scope.queue(conn, 1, "kiosk", "rota", "extension.install")
    assert len(jobs(conn, "secret_reseal")) == 2
    # laptop seals it: the vault keeps air's seal, and air holds it from then on
    rid = max(asked)
    assert c.patch(f"/api/requests/{rid}", json={"status": "running"}, headers=laptop).status_code == 200
    assert c.put(f"/api/agent/secrets/{work}/seals", json={"seals": {"air": "w-air"}},
                 headers=laptop).status_code == 200
    assert c.patch(f"/api/requests/{rid}", json={"status": "done"}, headers=laptop).status_code == 200
    assert vault.holders(conn, work) == ["air", "laptop"]


def test_the_node_listing_its_items_gets_the_ones_it_lacks_sealed(world):
    c, conn = world["client"], connect(world)
    holder(world, conn)
    approve(conn, "studio")
    reports(conn, "studio", "rota")
    work = store(conn, "rota.work", {"laptop": "w"})
    ask = lambda: c.get("/v1/node/vault", params={"machine": "studio", "prefix": "rota."},  # noqa: E731
                        headers=world["mac"])
    r = ask()
    assert r.status_code == 200 and r.json() == []
    assert jobs(conn, "secret_reseal") == [("laptop", {"secret_id": work, "machines": ["studio"]})]
    assert ask().json() == [] and len(jobs(conn, "secret_reseal")) == 1      # asked once
    # once it's sealed for studio, studio's rota lists it
    conn.execute("INSERT INTO secret_seals (secret_id, machine_id, sealed) VALUES (?, ?, 'w-studio')",
                 (work, names.machine_number(conn, "studio")))
    assert ask().json() == [{"name": "rota.work", "version": 1}]


def test_a_new_version_goes_where_the_extension_runs_and_nowhere_else(world):
    conn = connect(world)
    approve(conn, "studio")
    approve(conn, "kiosk")
    reports(conn, "studio", "rota")
    reports(conn, "kiosk", "obs")
    work = store(conn, "rota.work", {"laptop": "w"})
    assert ext_vault.machines_for_item(conn, "rota.work") == {"studio"}
    assert ext_vault.machines_for_item(conn, "obs.key") == set()          # no such item
    assert ext_vault.machines_for_item(conn, "LINEAR_KEY") == set()       # nobody's extension's
    # a holder's seals are kept for studio, where rota runs, without a reseal asked; not for kiosk, which runs obs
    with db.transaction(conn):
        assert vault.add_seals(conn, work, {"studio": "w-studio", "kiosk": "w-kiosk"}) == ["studio"]
    assert vault.holders(conn, work) == ["laptop", "studio"]
