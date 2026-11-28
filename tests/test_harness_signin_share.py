"""A harness's sign-in is shared across nodes (AGC-93; James, thread 73497 [75335]): a node stores the sign-in file it
found changed in its machine's home as the next version of `<harness>.signin`, sealed to every machine the harness is on,
and nothing else. The name is core's, never the node's, and only for a harness installed on the node's own machine."""

from types import SimpleNamespace

import pytest

from messageboard.server import db, ext_commands, extension_releases, vault
from tests.fake_waker import world  # noqa: F401  (world is a fixture)
from tests.test_ext_vault import reports
from tests.test_mcp_servers import approve, connect, store

AGY = SimpleNamespace(manifest=SimpleNamespace(harness=SimpleNamespace(
    sign_in=SimpleNamespace(files=[".gemini/antigravity-cli/antigravity-oauth-token"]))))


@pytest.fixture
def nodes(world, monkeypatch):
    """studio (the fake node's machine) and nixos have the antigravity harness; kiosk is approved but hasn't it;
    rota is an extension, not a harness."""
    catalogue = {"antigravity": AGY, "rota": SimpleNamespace(manifest=SimpleNamespace(harness=None))}
    monkeypatch.setattr(extension_releases, "catalogue", lambda conn, **kw: catalogue)
    conn = connect(world)
    for m in ("studio", "nixos", "kiosk"):
        approve(conn, m)
    for m in ("studio", "nixos"):
        reports(conn, m)
        conn.execute("UPDATE node_health SET parts = ? WHERE machine_id = (SELECT id FROM machines WHERE name = ?)",
                     ('[{"id": "harness/antigravity"}, {"id": "extension/rota"}]', m))
    assert ext_commands.machines_with(conn, 1, "antigravity") == ["nixos", "studio"]
    yield world["client"], conn, world["mac"]
    conn.close()


def share(c, mac, **body):
    return c.post("/v1/node/signins", json={"machine": "studio", "harness": "antigravity", **body}, headers=mac)


def test_a_sign_in_found_on_one_machine_is_sealed_for_every_machine_the_harness_is_on(nodes):
    c, conn, mac = nodes
    r = share(c, mac)
    assert r.status_code == 201, r.text
    made = r.json()
    assert made["item"] == "antigravity.signin" and made["version"] == 1
    assert [t["machine"] for t in made["seal_to"]] == ["nixos", "studio"]       # not kiosk: no antigravity there
    seals = {"seals": [{"machine": t["machine"], "sealed": f"s-{t['machine']}"} for t in made["seal_to"]]}
    r = c.put(f"/v1/node/signins/{made['id']}/seals", json=seals, headers=mac)
    assert r.status_code == 200, r.text
    sid = int(made["id"].split("_")[1])
    assert vault.holders(conn, sid) == ["nixos", "studio"]
    # it holds a file, the harness's, so `use_secret` hands it over as one rather than as a variable
    info = db.loads(conn.execute("SELECT info FROM secrets WHERE id = ?", (sid,)).fetchone()[0])
    assert info == {"kind": "file", "name": "antigravity-oauth-token"}
    assert c.put(f"/v1/node/signins/{made['id']}/seals", json=seals, headers=mac).status_code == 409    # once
    # the machine owner's item, stored by the node, in the audit and the item's log
    it = conn.execute("SELECT i.created_by, m.handle FROM vault_items i JOIN members m ON m.id = i.created_by "
                      "WHERE i.name = 'antigravity.signin'").fetchone()
    assert it["handle"] == "james"
    said = conn.execute("SELECT detail FROM audit WHERE action = 'secret.store' AND target = 'antigravity.signin'"
                        ).fetchone()
    assert db.loads(said[0]) == {"via": "node studio", "harness": "antigravity", "version": 1}
    # every node the harness is on reads it the way it reads any of its harness's items
    got = c.get("/v1/node/vault/antigravity.signin", params={"machine": "studio"}, headers=mac).json()
    assert got["sealed"] == "s-studio" and got["version"] == 1
    # a second sign-in is the next version
    assert share(c, mac).json()["version"] == 2


def test_a_node_stores_no_other_name_no_other_harness_and_for_no_other_machine(nodes):
    c, conn, mac = nodes
    assert share(c, mac, harness="rota").status_code == 403            # an extension, not a harness
    assert share(c, mac, harness="codex").status_code == 403           # a harness this machine hasn't
    assert share(c, mac, file=1).status_code == 403                   # antigravity has one sign-in file
    assert share(c, mac, machine="nixos").status_code == 403          # not this node's machine
    assert share(c, mac, harness="Bad.name").status_code == 422
    # its name is core's: a name in the body is no name at all
    r = share(c, mac, name="OPENAI_API_KEY")
    assert r.status_code == 201 and r.json()["item"] == "antigravity.signin"
    assert conn.execute("SELECT 1 FROM vault_items WHERE name = 'OPENAI_API_KEY'").fetchone() is None
    # nor seals for an item that isn't a harness's sign-in
    other = store(conn, "rota.work", {"studio": "w"})
    with db.transaction(conn):
        conn.execute("UPDATE secrets SET status = 'reading' WHERE id = ?", (other,))
    seals = {"seals": [{"machine": "studio", "sealed": "x"}]}
    assert c.put(f"/v1/node/signins/sec_{other}/seals", json=seals, headers=mac).status_code == 404


def test_one_machines_sign_in_is_sealed_only_by_its_own_node(nodes, world):
    c, conn, mac = nodes
    made = share(c, mac).json()
    other = world["james"]           # a person's token isn't a node's
    seals = {"seals": [{"machine": "studio", "sealed": "x"}]}
    assert c.put(f"/v1/node/signins/{made['id']}/seals", json=seals, headers=other).status_code == 403
    assert c.post("/v1/node/signins", json={"machine": "studio", "harness": "antigravity"},
                  headers=other).status_code == 403


def test_a_sign_in_its_owner_revoked_is_not_stored_again_by_a_node(nodes):
    c, conn, mac = nodes
    assert share(c, mac).status_code == 201
    james = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    with db.transaction(conn):
        vault.revoke(conn, "antigravity.signin", james, "james")
    r = share(c, mac)                           # the machine still has its file: the revoke must hold
    assert r.status_code == 403 and "pointman secrets add antigravity.signin" in r.text
    assert vault.item(conn, "antigravity.signin")["revoked_at"] is not None
    # someone else's revoked item (the stop-gap copy a helper stored) is replaced by the owner's own
    agent = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
    with db.transaction(conn):
        conn.execute("UPDATE vault_items SET created_by = ? WHERE name = 'antigravity.signin'", (agent,))
    assert share(c, mac).status_code == 201
