"""A vault item's value shown in the app that asks (RevealSecret, POST …/secrets/{secret}:reveal; thread 7431
[13773], [13785]): the person's device signs `secret.reveal` with a key of the app's (`to`), core checks it and
sends it, with its own seal, to a machine holding the current version whose node is on the stream; that node
opens it and seals it again to `to`. Core passes the answer on as it came, and logs who, where and which device:
never a value."""

import base64
import json
import os
import threading

import pytest
from cryptography.hazmat.primitives.asymmetric.x25519 import X25519PrivateKey

from messageboard.server import db, names
from messageboard.server.v1 import secrets as v1secrets
from tests.test_device_network import pin
from tests.test_permissions import sql
from tests.test_server import make_token
from tests.test_terminals import core, device_key, next_of, rows, sign, stream  # noqa: F401  (core: a fixture)

NAME = "GRAFANA_KEY"
TO = base64.b64encode(os.urandom(32)).decode()          # the app's own key, for this reveal


def hello(machine):
    return {"t": "hello", "protocol": 2, "node": f"{machine}-rs", "machine": machine, "version": "0.1.0",
            "kinds": ["secret.reveal"]}


def a_machine(core, name):
    """A machine with its own node token, bound to it, and its key approved: its token."""
    c = core["c"]
    names.machine_number(db.connect(core["data"] / "board.db"), name)   # (a node's report makes it, TYPES-19)
    token = core["mac"] if name == "studio" else make_token(core["data"], name, "agent")
    c.post("/api/agent/resident", headers=token, json={"machine": name, "sessions": []})
    public = base64.b64encode(X25519PrivateKey.generate().public_key().public_bytes_raw()).decode()
    assert c.put("/api/agent/machine-key", headers=token,
                 json={"machine": name, "public_key": public}).status_code == 200
    fp = next(m["fingerprint"] for m in c.get("/v1/workspaces/ws_1/machines", headers=core["james"]).json()["machines"]
              if m["name"] == name)
    r = c.post(f"/v1/workspaces/ws_1/machines/{name}:approve", headers=core["james"], json={"fingerprint": fp})
    assert r.status_code == 200, r.text
    return token


@pytest.fixture
def vault(core):
    """studio, laptop and nixos approved; James's GRAFANA_KEY sealed in his app to studio and laptop only; his
    phone's key pinned on studio (in)."""
    c, james = core["c"], core["james"]
    tokens = {m: a_machine(core, m) for m in ("studio", "laptop", "nixos")}
    made = c.post(f"/v1/workspaces/ws_1/secrets/{NAME}/versions", headers=james, json={})
    assert made.status_code == 201, made.text
    version = made.json()["secretVersion"]["id"]
    seals = [{"machine": {"name": m}, "sealed": f"sealed-for-{m}"} for m in ("studio", "laptop")]
    r = c.post(f"/v1/workspaces/ws_1/secrets/{NAME}/versions/{version}:seal", headers=james, json={"seals": seals})
    assert r.status_code == 200, r.text
    k, public = device_key()
    r = c.post("/v1/me/devices", headers=james, json={"device": {"label": "iPhone", "key": public, "kind": "KIND_MOBILE"}})
    assert r.status_code == 201, r.text
    fp = r.json()["device"]["fingerprint"]
    pin(c, core["mac"], fp)
    ids = {m["name"]: m["id"] for m in c.get("/v1/workspaces/ws_1/machines", headers=james).json()["machines"]}
    return {**core, "tokens": tokens, "k": k, "fp": fp, "secret": int(version[4:]), "machines": ids}


def signed(v, **over):
    return sign(v["k"], v["fp"], **{"op": "secret.reveal", "ws": "ws_1", "name": NAME, "to": TO, "machine": None,
                                    **over})


def reveal(v, body, who=None, name=NAME):
    return v["c"].post(f"/v1/workspaces/ws_1/secrets/{name}:reveal", headers=who or v["james"], json={"signed": body})


def came(v, machine: str) -> dict:
    """RevealSecret's answer from `machine`'s node, its seal as it sent it."""
    return {"sealed": "sealed-to-the-app", "machine": {"id": v["machines"][machine], "name": machine}}


def in_background(fn):
    out = {}
    t = threading.Thread(target=lambda: out.setdefault("r", fn()))
    t.start()
    return t, out


def answer(node, cmd, body):
    node.send_json({"t": "call", "id": cmd["id"], "method": "PATCH", "path": f"/v1/node/requests/{cmd['id']}",
                    "body": body})
    assert next_of(node, "reply")["status"] == 200


def test_an_online_holder_opens_it_and_seals_it_to_the_app(vault):
    """studio holds it but is off; nixos is on but holds none: laptop gets it, with its own seal and the signature
    unchanged, and its answer comes back as it came. The log says who, where and which device."""
    c, james, v = vault["c"], vault["james"], vault
    with stream(c, v["tokens"]["nixos"], hello("nixos")), stream(c, v["tokens"]["laptop"], hello("laptop")) as laptop:
        body = signed(v)
        t, out = in_background(lambda: reveal(v, body))
        cmd = next_of(laptop, "command")
        assert cmd["kind"] == "secret.reveal" and cmd["machine"] == "laptop"
        assert cmd["params"] == {"name": NAME, "secret": v["secret"], "version": 1, "sealed": "sealed-for-laptop",
                                 "signed": body}
        answer(laptop, cmd, {"status": "done", "result": {"sealed": "sealed-to-the-app"}})
        t.join(15)
        r = out["r"]
        assert r.status_code == 200, r.text
        assert r.json() == came(v, "laptop")
        assert reveal(v, body).status_code == 400                       # the same signature again: its nonce is spent
    got = c.get(f"/v1/workspaces/ws_1/secrets/{NAME}", headers=james).json()
    log, people = got["secret"]["log"], {m["id"]: m["handle"] for m in got["linked"]["members"]}
    assert {k: log[0][k] for k in ("action", "version", "machine", "detail")} == {
        "action": "ACTION_REVEALED", "version": 1, "machine": {"id": v["machines"]["laptop"], "name": "laptop"},
        "detail": v["fp"]}
    assert people[log[0]["by"]["id"]] == "james"
    [a] = rows(v, "SELECT target, detail FROM audit WHERE action = 'secret.reveal'")
    assert a["target"] == NAME and json.loads(a["detail"]) == {"machine": "laptop", "version": 1, "device": v["fp"]}
    # what passed through isn't kept: the job keeps what it was for
    [job] = rows(v, "SELECT status, params, result FROM requests WHERE kind = 'secret.reveal'")
    assert job["status"] == "done" and job["result"] is None
    assert json.loads(job["params"]) == {"name": NAME, "version": 1}
    kept = json.dumps([rows(v, f"SELECT * FROM {t}") for t in ("requests", "audit", "vault_log")], default=str)
    assert "sealed-to-the-app" not in kept and "sealed-for-laptop" not in kept and body["signature"] not in kept


def test_each_holder_gets_its_own_seal(vault):
    c, v = vault["c"], vault
    with stream(c, v["tokens"]["studio"], hello("studio")) as studio:
        t, out = in_background(lambda: reveal(v, signed(v)))
        cmd = next_of(studio, "command")
        assert cmd["machine"] == "studio" and cmd["params"]["sealed"] == "sealed-for-studio"
        answer(studio, cmd, {"status": "done", "result": {"sealed": "from-studio"}})
        t.join(15)
        assert out["r"].json() == {"sealed": "from-studio", "machine": {"id": v["machines"]["studio"], "name": "studio"}}


def test_no_holder_online_is_a_conflict(vault):
    c, v = vault["c"], vault
    r = reveal(v, signed(v))
    assert r.status_code == 409 and "no machine holding GRAFANA_KEY is online" in r.json()["error"]["message"]
    assert "laptop" in r.json()["error"]["message"] and "studio" in r.json()["error"]["message"]
    with stream(c, v["tokens"]["nixos"], hello("nixos")):              # on, but it holds no seal
        assert reveal(v, signed(v)).status_code == 409
    # a node that says it's laptop but whose token is bound to nixos isn't laptop's
    with stream(c, v["tokens"]["nixos"], hello("laptop")):
        assert reveal(v, signed(v)).status_code == 409
    assert rows(v, "SELECT id FROM requests WHERE kind = 'secret.reveal'") == []


def test_only_a_person_on_its_list_through_an_app(vault):
    v = vault
    r = reveal(v, signed(v), who=v["scene"])                            # an agent: RevealSecret is for people (it
    assert r.status_code == 403, r.text                                  # uses use_secret, in its own tools)
    r = reveal(v, signed(v), who=v["editor"])                           # a person not on its list
    assert r.status_code == 403 and "list" in r.json()["error"]["message"]
    assert reveal(v, signed(v), who=v["mac"]).status_code == 403        # a node
    assert reveal(v, signed(v, name="NOPE"), name="NOPE").status_code == 404
    assert v["c"].post(f"/v1/workspaces/ws_1/secrets/{NAME}:revoke", headers=v["james"]).status_code == 200
    assert reveal(v, signed(v)).status_code == 404                      # revoked


@pytest.mark.parametrize("why, over, status", [
    ("another op", {"op": "secret.use"}, 400),
    ("another item", {"name": "OTHER_KEY"}, 400),
    ("another workspace", {"ws": "ws_2"}, 400),
    ("no key to seal to", {"to": None}, 400),
    ("a key that isn't base64", {"to": "not base64!"}, 400),
    ("a key of 31 bytes", {"to": base64.b64encode(os.urandom(31)).decode()}, 400),
    ("an old signature", {"ts": 1}, 400),
])
def test_the_signature_must_say_exactly_this(vault, why, over, status):
    v = vault
    with stream(v["c"], v["tokens"]["laptop"], hello("laptop")):
        r = reveal(v, signed(v, **over))
        assert r.status_code == status, (why, r.text)
    assert rows(v, "SELECT id FROM requests WHERE kind = 'secret.reveal'") == []


def test_a_bad_signature_or_a_device_thats_not_in(vault):
    c, v = vault["c"], vault
    body = signed(v)
    body["signature"] = signed(v, to=base64.b64encode(os.urandom(32)).decode())["signature"]    # over another payload
    r = reveal(v, body)
    assert r.status_code == 400 and "verify" in r.json()["error"]["message"]
    k, public = device_key()                                            # registered (in at once), then taken out
    ipad = {"label": "iPad", "key": public, "kind": "KIND_MOBILE"}
    d = c.post("/v1/me/devices", headers=v["james"], json={"device": ipad}).json()["device"]
    fp = d["fingerprint"]
    out = sign(v["k"], v["fp"], op="device.leave", ws="ws_1", device=fp)
    assert c.post(f"/v1/me/devices/{d['id']}:leave", headers=v["james"], json={"signed": out}).status_code == 200
    r = reveal(v, sign(k, fp, op="secret.reveal", ws="ws_1", name=NAME, to=TO))
    assert r.status_code == 403 and "isn't in" in r.json()["error"]["message"]


def test_a_node_that_fails_is_502_and_one_that_doesnt_answer_504(vault, monkeypatch):
    c, v = vault["c"], vault
    with stream(c, v["tokens"]["laptop"], hello("laptop")) as laptop:
        t, out = in_background(lambda: reveal(v, signed(v)))
        answer(laptop, next_of(laptop, "command"), {"status": "failed", "message": "the seal doesn't open here"})
        t.join(15)
        r = out["r"]
        assert r.status_code == 502 and r.json()["error"]["code"] == "upstream"
        assert "the seal doesn't open here" in r.json()["error"]["message"]

        t, out = in_background(lambda: reveal(v, signed(v)))
        answer(laptop, next_of(laptop, "command"), {"status": "done", "result": {}})
        t.join(15)
        assert out["r"].status_code == 502 and "without a seal" in out["r"].json()["error"]["message"]

        monkeypatch.setattr(v1secrets, "REVEAL_WAIT", 0.5)
        r = reveal(v, signed(v))
        assert r.status_code == 504 and r.json()["error"]["code"] == "timeout"
        next_of(laptop, "command")
    jobs = rows(v, "SELECT status, params, result FROM requests WHERE kind = 'secret.reveal' ORDER BY id")
    assert [j["status"] for j in jobs] == ["failed", "done", "cancelled"]
    assert all(json.loads(j["params"]) == {"name": NAME, "version": 1} and j["result"] is None for j in jobs)
    assert rows(v, "SELECT id FROM vault_log WHERE action = 'revealed'") == []
    assert rows(v, "SELECT id FROM audit WHERE action = 'secret.reveal'") == []


def test_an_expired_version_isnt_revealed(vault):
    v = vault
    sql(v, "UPDATE secrets SET expires_at = 1 WHERE item_id = (SELECT id FROM vault_items WHERE name = ?)", (NAME,))
    with stream(v["c"], v["tokens"]["laptop"], hello("laptop")):
        r = reveal(v, signed(v))
    assert r.status_code == 409 and "no version to reveal" in r.json()["error"]["message"]


def test_a_reveal_is_cores_own_job(vault):
    """Core's own kind (terminals.CORE_KINDS), as a terminal's: nobody asks for one, it's in no listing, it's never
    claimed over HTTP, and only the node that took it answers it (another node can't hand the app a seal of its
    own making)."""
    c, v, james, nixos = vault["c"], vault, vault["james"], vault["tokens"]["nixos"]
    assert c.post("/v1/workspaces/ws_1/jobs", headers=james, json={"job": {"kind": "secret.reveal"}}
                  ).status_code == 400
    assert c.post("/api/requests", headers=james, json={"kind": "secret.reveal", "params": {}}).status_code == 400
    sql(v, """WITH mc AS (INSERT INTO machines (name, created_at) VALUES ('laptop', 0) ON CONFLICT (name) DO UPDATE SET name = excluded.name RETURNING id) INSERT INTO requests (kind, params, created_by, machine_id, workspace_id, created_at, updated_at)
              VALUES ('secret.reveal', '{}', 'james', (SELECT id FROM mc), 1, 0, 0)""")
    assert c.post("/api/requests/claim", headers=v["tokens"]["laptop"],
                  json={"machine": "laptop", "kinds": ["secret.reveal"]}).json() is None
    sql(v, "DELETE FROM requests WHERE kind = 'secret.reveal'")
    with stream(c, v["tokens"]["laptop"], hello("laptop")) as laptop:
        t, out = in_background(lambda: reveal(v, signed(v)))
        cmd = next_of(laptop, "command")
        for who in (james, nixos):
            assert not [r for r in c.get("/api/requests", headers=who).json() if r["kind"] == "secret.reveal"]
        assert all(j["kind"] != "secret.reveal"
                   for j in c.get("/v1/workspaces/ws_1/jobs", headers=james).json().get("jobs", []))
        forged = c.patch(f"/v1/node/requests/{cmd['id']}", headers=nixos,
                         json={"status": "done", "result": {"sealed": "made-up"}})
        assert forged.status_code == 404
        answer(laptop, cmd, {"status": "done", "result": {"sealed": "sealed-to-the-app"}})
        t.join(15)
        assert out["r"].json() == came(v, "laptop")


def test_the_spec_names_what_the_apps_generate_from(core):
    spec = core["c"].get("/v1/openapi.json").json()
    ops = {op["operationId"]: (method, path) for path, item in spec["paths"].items() for method, op in item.items()}
    assert ops["revealSecret"] == ("post", "/v1/workspaces/{workspace.id}/secrets/{secret.id}:reveal")
    schemas = spec["components"]["schemas"]
    asked = schemas["RevealSecretRequest"]
    assert asked["properties"]["signed"]["allOf"][0]["$ref"].endswith("/Signed") and asked["required"] == ["secret", "signed"]
    assert set(schemas["RevealSecretResponse"]["properties"]) == {"sealed", "machine"}
