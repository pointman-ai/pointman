"""Pairing a phone or another machine with a local board, no cloud (MB-1012): the machine opens a code signed by its
own key, the new device claims it from the Wi-Fi, and the person at the machine types the number it shows. Only with
MB_LOCAL_BOARD, and the machine's side only from the machine."""

import base64
import json
from types import SimpleNamespace

import pytest
from cryptography.hazmat.primitives.asymmetric.x25519 import X25519PrivateKey
from starlette.testclient import TestClient

from messageboard.server import db, devices
from tests.test_device_network import register, register_machine
from tests.test_server import make_token
from tests.test_terminals import core, device_key, sign  # noqa: F401  (core: a fixture)

WIFI = ("192.168.1.30", 50001)


@pytest.fixture
def local(core, monkeypatch):
    """The core as `pointman up` runs it, MB_LOCAL_BOARD on: (a client on the machine, one on the Wi-Fi)."""
    monkeypatch.setenv("MB_LOCAL_BOARD", "1")
    return TestClient(core["c"].app, client=("127.0.0.1", 50000)), TestClient(core["c"].app, client=WIFI)


def bearer(token):
    return {"Authorization": f"Bearer {token}"}


def open_code(c, node, key, kind="device", **over):
    fields = {"op": "pairing.open", "kind": kind, "ws": "ws_1", "machine": "studio", **over}
    return c.post("/v1/node/pairings", headers=node, json={"signed": sign(key.k, key.fp, **fields)})


def decide(c, node, key, pid, op="allow", **over):
    fields = {"op": f"pairing.{op}", "id": pid, "ws": "ws_1", "machine": "studio", **over}
    return c.post(f"/v1/node/pairings/{pid}/{op}", headers=node, json={"signed": sign(key.k, key.fp, **fields)})


def phone_claim(wifi, code, name="James's iPhone"):
    _, public = device_key()
    return wifi.post("/v1/pair/claim", json={"code": code, "name": name, "device_key": public, "device_kind": "mobile"})


def poll(wifi, claim):
    return wifi.get(f"/v1/pair/claim/{claim['claim']}", headers={"X-Claim-Secret": claim["secret"]})


def opened(core, local, kind="device"):
    here, _ = local
    key = register_machine(core["c"], core["mac"], "studio")      # a new board: nobody to ask, so it's in at once
    r = open_code(here, core["mac"], key, kind)
    assert r.status_code == 201, r.text
    return key, r.json()


def test_a_phone_claims_the_code_and_is_in_once_its_number_is_typed_at_the_machine(core, local):
    here, wifi = local
    key, p = opened(core, local)
    assert (p["kind"], p["state"], p["machine"], p["ws"]) == ("device", "open", "studio", "ws_1") and p["code"]
    r = phone_claim(wifi, p["code"])
    assert r.status_code == 201, r.text
    claim = r.json()
    assert claim["claim"] == p["id"] and len(claim["match"]) == 4 and claim["secret"].startswith("mb_")
    # the machine sees who and from where, never the number: the person types that from the phone
    seen = here.get(f"/v1/node/pairings/{p['id']}", headers=core["mac"]).json()
    assert (seen["state"], seen["name"], seen["address"], seen["device_kind"]) == (
        "pending", "James's iPhone", WIFI[0], "mobile")
    assert "match" not in seen and seen["device"]
    assert poll(wifi, claim).json() == {"state": "pending"}
    assert wifi.get("/v1/me", headers=bearer(claim["secret"])).status_code == 401      # nothing before the Allow
    r = decide(here, core["mac"], key, p["id"], match=claim["match"])
    assert r.status_code == 200 and r.json()["state"] == "allowed", r.text
    got = poll(wifi, claim).json()
    assert got == {"state": "allowed", "token": claim["secret"], "handle": "james"}
    assert wifi.get("/v1/me", headers=bearer(got["token"])).json()["me"]["handle"] == "james"
    # its key is in, let in by the machine's: it can approve for its person from now on
    assert core["c"].get(f"/v1/node/devices/{seen['device']}", headers=core["mac"]).status_code == 200
    cx = db.connect(core["data"] / "board.db")
    row = cx.execute("SELECT approved_by, left_at FROM devices WHERE fingerprint = ?", (seen["device"],)).fetchone()
    assert (row["approved_by"], row["left_at"]) == (key.fp, None)
    assert cx.execute("SELECT 1 FROM audit WHERE action = 'app.paired' AND target = ?", (p["id"],)).fetchone()
    cx.close()
    assert decide(here, core["mac"], key, p["id"], match=claim["match"]).status_code == 409        # once


def test_a_wrong_number_denies_the_claim_and_burns_the_code(core, local):
    here, wifi = local
    key, p = opened(core, local)
    claim = phone_claim(wifi, p["code"]).json()
    wrong = f"{(int(claim['match']) + 1) % 10000:04d}"
    r = decide(here, core["mac"], key, p["id"], match=wrong)
    assert r.status_code == 403, r.text
    assert poll(wifi, claim).json()["state"] == "denied"
    assert decide(here, core["mac"], key, p["id"], match=claim["match"]).status_code == 409
    assert phone_claim(wifi, p["code"]).status_code == 400
    assert wifi.get("/v1/me", headers=bearer(claim["secret"])).status_code == 401


def test_a_403_that_isnt_a_wrong_number_keeps_nothing(core, local, monkeypatch):
    """Only a wrong number's denial is kept: any other refusal of the Allow, a 403 too, rolls back the token it made."""
    here, wifi = local
    key, p = opened(core, local)
    claim = phone_claim(wifi, p["code"]).json()

    def refuses(*a, **k):
        raise devices.Refused("refused after the token was made", 403)

    real = devices.add
    monkeypatch.setattr(devices, "add", refuses)
    r = decide(here, core["mac"], key, p["id"], match=claim["match"])
    assert r.status_code == 403 and "refused after the token" in r.text, r.text
    assert poll(wifi, claim).json() == {"state": "pending"}                 # not denied: still waiting
    cx = db.connect(core["data"] / "board.db")
    assert cx.execute("SELECT count(*) FROM tokens WHERE name = ?", ("James's iPhone",)).fetchone()[0] == 0
    cx.close()
    assert wifi.get("/v1/me", headers=bearer(claim["secret"])).status_code == 401
    monkeypatch.setattr(devices, "add", real)
    assert decide(here, core["mac"], key, p["id"], match=claim["match"]).status_code == 200     # the right number still works


def test_a_name_with_control_characters_is_refused_and_the_code_stays_open(core, local):
    here, wifi = local
    _, p = opened(core, local)
    for name in ("\x1b[2Jyour Mac", "iPhone\rAllow", "iPhone\nType 1234"):
        r = phone_claim(wifi, p["code"], name)
        assert r.status_code == 400 and "control characters" in r.json()["error"]["message"], r.text
    assert here.get(f"/v1/node/pairings/{p['id']}", headers=core["mac"]).json()["state"] == "open"
    assert phone_claim(wifi, p["code"]).status_code == 201


def test_a_second_claim_on_a_code_burns_it(core, local):
    """A copy of the QR used as well: neither gets in, and the first claim says why."""
    here, wifi = local
    key, p = opened(core, local)
    first = phone_claim(wifi, p["code"]).json()
    assert phone_claim(wifi, p["code"], "Not James").status_code == 409
    assert poll(wifi, first).json() == {"state": "denied", "why": "claimed twice: someone else has this code"}
    assert decide(here, core["mac"], key, p["id"], match=first["match"]).status_code == 409


def test_the_machine_says_no(core, local):
    here, wifi = local
    key, p = opened(core, local)
    claim = phone_claim(wifi, p["code"]).json()
    assert decide(here, core["mac"], key, p["id"], "deny").json()["state"] == "denied"
    assert poll(wifi, claim).json()["state"] == "denied"


def test_a_claim_past_its_time_is_expired(core, local):
    here, wifi = local
    key, p = opened(core, local)
    claim = phone_claim(wifi, p["code"]).json()
    cx = db.connect(core["data"] / "board.db")
    cx.execute("UPDATE local_pairings SET expires_at = expires_at - 3600")
    cx.close()
    assert poll(wifi, claim).json() == {"state": "expired"}
    assert decide(here, core["mac"], key, p["id"], match=claim["match"]).status_code == 409


def test_a_claims_secret_and_a_codes_mistakes_get_nothing(core, local):
    here, wifi = local
    key, p = opened(core, local)
    claim = phone_claim(wifi, p["code"]).json()
    assert wifi.get(f"/v1/pair/claim/{claim['claim']}", headers={"X-Claim-Secret": "mb_nope"}).status_code == 404
    assert wifi.get("/v1/pair/claim/pair_x", headers={"X-Claim-Secret": claim["secret"]}).status_code == 404
    assert phone_claim(wifi, "not-a-real-code").status_code == 400
    # a device's claim says what it is: its key and kind
    q = open_code(here, core["mac"], key).json()
    assert wifi.post("/v1/pair/claim", json={"code": q["code"], "name": "x"}).status_code == 400


def test_off_on_any_core_but_a_local_board(core, local, monkeypatch):
    here, wifi = local
    key, p = opened(core, local)
    monkeypatch.delenv("MB_LOCAL_BOARD")
    assert open_code(here, core["mac"], key).status_code == 404
    assert phone_claim(wifi, p["code"]).status_code == 404
    assert wifi.get(f"/v1/pair/claim/{p['id']}", headers={"X-Claim-Secret": "x"}).status_code == 404
    assert decide(here, core["mac"], key, p["id"], match="0000").status_code == 404
    assert here.get(f"/v1/node/pairings/{p['id']}", headers=core["mac"]).status_code == 404


def test_the_machines_side_only_from_the_machine_and_by_its_own_key_that_is_in(core, local):
    here, wifi = local
    c, james, studio = core["c"], core["james"], core["mac"]
    key, p = opened(core, local)
    claim = phone_claim(wifi, p["code"]).json()
    # from the Wi-Fi, with whatever X-Forwarded-For it sends (uvicorn's proxy_headers is off in a TestClient: the
    # door, PR 2, overwrites the header with the real address)
    assert open_code(wifi, studio, key).status_code == 403
    assert decide(wifi, studio, key, p["id"], match=claim["match"]).status_code == 403
    assert wifi.get(f"/v1/node/pairings/{p['id']}", headers=studio).status_code == 403
    # an app's key, a person's token, an agent's token, a key that isn't the machine's
    phone = register(here, james, "James's iPhone")      # paired on the machine
    assert open_code(here, studio, phone).status_code == 403
    assert open_code(here, james, key).status_code == 403
    assert open_code(here, make_token(core["data"], "scene2", "member", "agent"), key).status_code == 403
    stranger = SimpleNamespace(k=device_key()[0], fp=key.fp)
    assert open_code(here, studio, stranger).status_code == 400              # doesn't verify against the key
    # the same signature twice
    fields = {"op": "pairing.allow", "id": p["id"], "ws": "ws_1", "machine": "studio", "match": "0000"}
    signed = {"signed": sign(key.k, key.fp, **fields)}
    here.post(f"/v1/node/pairings/{p['id']}/allow", headers=studio, json=signed)
    assert "nonce" in here.post(f"/v1/node/pairings/{p['id']}/allow", headers=studio, json=signed).text


def test_a_machine_joins_with_its_nodes_token_its_signing_key_and_its_vault_key(core, local):
    here, wifi = local
    key, p = opened(core, local, "node")
    _, signing = device_key()
    vault_key = base64.b64encode(X25519PrivateKey.generate().public_key().public_bytes_raw()).decode()
    r = wifi.post("/v1/pair/claim", json={"code": p["code"], "name": "nixos", "machine_key": signing,
                                          "vault_key": vault_key})
    assert r.status_code == 201, r.text
    claim = r.json()
    seen = here.get(f"/v1/node/pairings/{p['id']}", headers=core["mac"]).json()
    assert seen["machine_key"] and seen["vault_key"] and seen["name"] == "nixos"
    assert decide(here, core["mac"], key, p["id"], match=claim["match"]).status_code == 200
    got = poll(wifi, claim).json()
    assert (got["state"], got["handle"]) == ("allowed", "nixos")
    node = bearer(got["token"])
    keys = core["c"].get("/api/agent/machine-keys", params={"machines": "nixos"}, headers=node).json()
    assert keys == {"nixos": vault_key}                                      # approved: secrets seal to it
    assert core["c"].get(f"/v1/node/devices/{seen['machine_key']}", headers=core["mac"]).status_code == 200
    # a machine's claim is a machine's: a name a node can have, and no device key
    q = open_code(here, core["mac"], key, "node").json()
    assert wifi.post("/v1/pair/claim", json={"code": q["code"], "name": "not a name!"}).status_code == 400


def test_the_old_code_redeem_only_from_the_machine_on_a_local_board(core, local):
    here, wifi = local
    for client, status in ((wifi, 403), (here, 201)):
        code = core["c"].post("/v1/me/pairings", headers=core["james"],
                              json={"pairing": {"name": "Spare Mac"}}).json()["pairing"]["code"]
        r = client.post("/v1/me/apps", json={"pairingCode": code, "app": {"name": "Spare Mac"}})
        assert r.status_code == status, r.text


def vault_public() -> str:
    return base64.b64encode(X25519PrivateKey.generate().public_key().public_bytes_raw()).decode()


def joined(core, local, key, name="nixos", vault_key=None, **more):
    """A machine claims a node code as `pointman join` does, and the person at the board's machine types its number:
    (the claim's answer, the pairing as the machine saw it, the poll's answer)."""
    here, wifi = local
    p = open_code(here, core["mac"], key, "node").json()
    r = wifi.post("/v1/pair/claim", json={"code": p["code"], "name": name, "vault_key": vault_key or vault_public(),
                                          **more})
    assert r.status_code == 201, r.text
    claim = r.json()
    seen = here.get(f"/v1/node/pairings/{p['id']}", headers=core["mac"]).json()
    assert decide(here, core["mac"], key, p["id"], match=claim["match"]).status_code == 200
    return claim, seen, poll(wifi, claim).json()


def test_a_machine_joins_again_with_the_same_proof_and_its_old_node_is_replaced(core, local):
    """MB-1131: `join --force` from a machine that joined before. The number typed at the board's machine replaces
    its node: the old token stops working, the board's machine was told first, and it's audited."""
    here, wifi = local
    key = register_machine(core["c"], core["mac"], "studio")
    first, _, got = joined(core, local, key)
    old = bearer(got["token"])
    assert core["c"].get("/v1/me", headers=old).status_code == 200
    # without replace, the name is refused at the claim, before any number is shown, saying how
    p = open_code(here, core["mac"], key, "node").json()
    r = wifi.post("/v1/pair/claim", json={"code": p["code"], "name": "nixos", "vault_key": vault_public()})
    assert r.status_code == 409 and "join --force" in r.text and "match" not in r.json(), r.text
    # a wrong number keeps the old node
    p = open_code(here, core["mac"], key, "node").json()
    claim = wifi.post("/v1/pair/claim", json={"code": p["code"], "name": "nixos", "vault_key": vault_public(),
                                              "replace": True}).json()
    assert claim["replaces"] and claim["secrets_stop"]
    wrong = "0000" if claim["match"] != "0000" else "1111"
    assert decide(here, core["mac"], key, p["id"], match=wrong).status_code == 403
    assert core["c"].get("/v1/me", headers=old).status_code == 200
    # the right number: replaced
    claim, seen, got = joined(core, local, key, replace=True)
    assert (seen["name"], seen["address"], seen["replaces"], seen["secrets_stop"]) == ("nixos", WIFI[0], True, True)
    assert (got["state"], got["handle"]) == ("allowed", "nixos")
    assert core["c"].get("/v1/me", headers=old).status_code == 401
    assert core["c"].get("/v1/me", headers=bearer(got["token"])).json()["me"]["handle"] == "nixos"
    cx = db.connect(core["data"] / "board.db")
    try:
        rows = cx.execute("SELECT detail FROM audit WHERE action = 'node.replaced'").fetchall()
    finally:
        cx.close()
    assert len(rows) == 1
    detail = json.loads(rows[0]["detail"])
    assert detail["machine_key"] == key.fp and detail["old"]["vault_key"] and detail["new"]["vault_key"]
    assert detail["old"]["vault_key"] != detail["new"]["vault_key"]
    # the same vault key again (the same machine's): nothing to share again
    same = vault_public()
    joined(core, local, key, vault_key=same, replace=True)
    p = open_code(here, core["mac"], key, "node").json()
    again = wifi.post("/v1/pair/claim", json={"code": p["code"], "name": "nixos", "vault_key": same,
                                              "replace": True}).json()
    assert again["replaces"] and not again["secrets_stop"]


def test_replace_for_a_name_thats_not_a_machine_of_yours_is_refused_at_the_claim(core, local):
    here, wifi = local
    key = register_machine(core["c"], core["mac"], "studio")
    # a member's name, and the board's own machine
    for name in ("editor", "studio"):
        p = open_code(here, core["mac"], key, "node").json()
        r = wifi.post("/v1/pair/claim", json={"code": p["code"], "name": name, "vault_key": vault_public(),
                                              "replace": True})
        assert r.status_code == 409 and "there's a machine called" in r.text, (name, r.text)
        assert "match" not in r.json()
        seen = here.get(f"/v1/node/pairings/{p['id']}", headers=core["mac"]).json()
        assert seen["state"] == "open" and seen["name"] is None             # nothing for the machine to show


def test_a_machine_set_up_again_joins_with_force_whatever_it_remembers(core, local):
    """`join --force` sends replace from a machine wiped since it joined (no agent.toml): a name of yours is replaced;
    a name no machine has joins as a first join, with nothing to replace."""
    key = register_machine(core["c"], core["mac"], "studio")
    _, _, got = joined(core, local, key)
    claim, seen, again = joined(core, local, key, replace=True)                     # nixos, wiped and set up again
    assert claim["replaces"] and seen["replaces"] and again["state"] == "allowed"
    assert core["c"].get("/v1/me", headers=bearer(got["token"])).status_code == 401
    claim, seen, first = joined(core, local, key, name="nobody", replace=True)     # a new machine, with --force
    assert not claim["replaces"] and not claim["secrets_stop"] and not seen["replaces"]
    assert (first["state"], first["handle"]) == ("allowed", "nobody")


def test_an_allow_that_cant_add_the_machine_after_removing_it_puts_it_back(core, local, monkeypatch):
    """The replace and the add are one transaction: a refusal after the old node is removed leaves the old one."""
    from messageboard.server import local_pairing, machines

    here, wifi = local
    key = register_machine(core["c"], core["mac"], "studio")
    _, _, got = joined(core, local, key)
    old = bearer(got["token"])
    p = open_code(here, core["mac"], key, "node").json()
    claim = wifi.post("/v1/pair/claim", json={"code": p["code"], "name": "nixos", "vault_key": vault_public(),
                                              "replace": True}).json()
    removed = []
    real_remove = machines.remove

    def remove(conn, member_id, machine):
        removed.append(machine)
        return real_remove(conn, member_id, machine)

    def refuse(*a, **k):
        raise machines.Refused("machine_limit", "refused after the remove")

    monkeypatch.setattr(local_pairing.machines, "remove", remove)
    monkeypatch.setattr(local_pairing.machines, "add", refuse)
    r = decide(here, core["mac"], key, p["id"], match=claim["match"])
    assert r.status_code == 409 and "refused after the remove" in r.text, r.text
    assert removed == ["nixos"]                                          # it did get that far
    assert core["c"].get("/v1/me", headers=old).json()["me"]["handle"] == "nixos"  # and the old node is still in
    assert here.get(f"/v1/node/pairings/{p['id']}", headers=core["mac"]).json()["state"] == "pending"
    keys = core["c"].get("/api/agent/machine-keys", params={"machines": "nixos"}, headers=old).json()
    assert list(keys) == ["nixos"]                                       # its vault key too
