"""A local board's owner approves on the machine itself (MB-1107): `sudo pointman approve` signs a card with this
node's own machine key that's in, and sends it with the node's token, from the machine (loopback). Only with
MB_LOCAL_BOARD, which a hosted core can't have."""

import json

import pytest
from starlette.testclient import TestClient

from messageboard.server import approvals, db, settings
from tests.test_approvals import ASK, MCP, V1, audit, call, server, signed
from tests.test_device_network import join, leave, register, register_machine, second_machine
from tests.test_server import make_token
from tests.test_terminals import core, sign  # noqa: F401  (core: a fixture)


@pytest.fixture
def local(core, monkeypatch):
    """The core as `pointman up` runs it: MB_LOCAL_BOARD on, and a client on this machine (loopback)."""
    monkeypatch.setenv("MB_LOCAL_BOARD", "1")
    return TestClient(core["c"].app, client=("127.0.0.1", 50000))


def ask(c, node, **over) -> dict:
    r = c.post("/v1/node/approvals", headers=node, json={**ASK, **over})
    assert r.status_code == 201, r.text
    return r.json()


def approve(c, node, a, key, **over):
    return c.post(f"/v1/node/approvals/{a['id']}/approve", headers=node, json=signed(key.k, key.fp, a, **over))


def test_the_machine_key_approves_its_nodes_card_and_its_calls_run_as_the_owner(core, local):
    c, james, studio = core["c"], core["james"], core["mac"]
    key = register_machine(c, studio, "studio")          # a new board: nobody to ask, so it's in at once
    a = ask(c, studio)
    r = approve(local, studio, a, key)
    assert r.status_code == 200, r.text
    assert (r.json()["state"], r.json()["decided_by_device"]) == ("approved", key.fp)
    r = call(c, studio, a, "POST", MCP, server("linear", "https://mcp.linear.app/mcp"))
    assert r.json()["status"] == 201, r.text
    # told apart from a device's: made on the machine, by the node, with the key's fingerprint
    got = next(x for x in audit(c, james) if x["action"] == "approval.approved")
    assert (got["by"], got["byKind"], got["detail"]["device"], got["detail"]["on_machine"]) == (
        "mac", "TOKEN_KIND_NODE", key.fp, True)
    assert approve(local, studio, a, key).status_code == 409             # once


def test_off_anywhere_but_a_local_board_and_only_from_the_machine(core, local, monkeypatch):
    c, studio = core["c"], core["mac"]
    key = register_machine(c, studio, "studio")
    a = ask(c, studio)
    assert approve(c, studio, a, key).status_code == 403                 # not loopback
    monkeypatch.delenv("MB_LOCAL_BOARD")
    assert approve(local, studio, a, key).status_code == 404             # the switch off: no such route
    monkeypatch.setenv("MB_LOCAL_BOARD", "1")
    for name in ("GRANT_ISSUER", "WORKSPACE_SLUG"):                      # core won't start beside either
        monkeypatch.setenv(f"MB_{name}", "https://api.pointman.ai" if name == "GRANT_ISSUER" else "acme")
        with pytest.raises(settings.SettingError, match="MB_LOCAL_BOARD"):
            settings.check()
        monkeypatch.delenv(f"MB_{name}")
    settings.check()


def test_only_this_nodes_machine_key_that_is_in_for_this_machines_owner(core, local):
    c, james, studio = core["c"], core["james"], core["mac"]
    key = register_machine(c, studio, "studio")
    phone = register(local, james, "James's iPhone")      # paired on the machine (MB-1012)
    nixos = second_machine(core)
    there = register_machine(c, nixos, "nixos")          # registered while the phone is in: waiting
    assert join(c, james, there, phone).status_code == 200
    a = ask(c, studio)
    # another node's key, though it's in; an app's key; a person's or an agent's token
    for who, by in ((studio, there), (studio, phone), (james, key), (core["scene"], key)):
        r = approve(local, who, a, by)
        assert r.status_code == 403, (by.name, r.text)
    # a card of another machine, or of another owner
    theirs = ask(c, nixos, machine="nixos")
    assert approve(local, studio, theirs, key).status_code == 404
    ada = make_token(core["data"], "ada", "member", "human")
    cx = db.connect(core["data"] / "board.db")
    try:
        cx.execute("UPDATE workspace_members SET role = 'owner' WHERE member_id = (SELECT id FROM members WHERE handle = 'ada')")
    finally:
        cx.close()
    assert approve(local, studio, ask(c, studio, person="ada"), key).status_code == 404
    assert ada
    # a nonce used once is refused on another card
    b = ask(c, studio)
    first = signed(key.k, key.fp, a)
    nonce = json.loads(first["signed"]["payload"])["nonce"]
    assert local.post(f"/v1/node/approvals/{a['id']}/approve", headers=studio, json=first).status_code == 200
    r = local.post(f"/v1/node/approvals/{b['id']}/approve", headers=studio, json=signed(key.k, key.fp, b, nonce=nonce))
    assert r.status_code == 400 and "nonce" in r.text


def test_a_machine_key_taken_out_approves_nothing_until_a_device_lets_a_key_in(core, local):
    """No next-oldest key: once the machine's key is out, a new one waits for a device's Let in."""
    c, james, studio = core["c"], core["james"], core["mac"]
    key = register_machine(c, studio, "studio")
    phone = register(local, james, "James's iPhone")      # paired on the machine (MB-1012)
    assert leave(c, james, key, phone).status_code == 200
    a = ask(c, studio)
    assert approve(local, studio, a, key).status_code == 403
    new = register_machine(c, studio, "studio")
    assert approve(local, studio, a, new).status_code == 403             # waiting
    assert join(c, james, new, phone).status_code == 200
    assert approve(local, studio, a, new).status_code == 200


def test_a_spawns_setup_card_for_this_machine_runs_its_plan(core, local):
    c, james, studio = core["c"], core["james"], core["mac"]
    key = register_machine(c, studio, "studio")
    plan = [{"method": "POST", "path": MCP, "body": server("linear", "https://mcp.linear.app/mcp")}]
    cx = db.connect(core["data"] / "board.db")
    try:
        with db.transaction(cx):
            row = approvals.ask_setup(cx, workspace_id=1, person_id=cx.execute(
                "SELECT id FROM members WHERE handle = 'james'").fetchone()[0], machine="studio", asked_by="james",
                command="/spawn ux2 studio ~/agents/ux2", summary="Set up @ux2", plan=plan, setup={"profile": "loupe", "version": "0.3.0", "agent": "ux2", "machine": "studio",
                                                                    "rules": [], "capabilities": [], "needs": []})
    finally:
        cx.close()
    a = c.get(f"{V1}/approvals/apr_{row['id']}", headers=james).json()["approval"]
    a = {"id": a["id"], "request_sha256": a["requestSha256"], "machine": "studio"}
    r = approve(local, studio, a, key)
    assert r.status_code == 200, r.text
    assert (r.json()["state"], [x["status"] for x in r.json()["calls"]]) == ("done", [201])
