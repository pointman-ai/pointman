"""Nodes', machines' and health's calls from nodes_service.proto (TYPES-5), under /next until the switch, over today's
/v1 routes: the nodes that run a workspace's agents, the machines whose keys secrets are sealed to (a person's to
decide), and what each node says needs doing."""

import pytest

from tests import sealing
from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_server import make_token
from tests.test_v1 import machine_ref as machine

pytestmark = pytest.mark.both_cores     # the Rust core's first calls (tests/both_cores.py)

NEXT = "/v1/workspaces/ws_1"
PARTS = [{"id": "node", "kind": "node", "version": "0.1.0", "state": "ok"},
         {"id": "harness/claude", "kind": "harness", "name": "claude", "version": "2.1.2", "latest": "2.1.4",
          "state": "ok", "needs": ["update"], "why": "2.1.2 → 2.1.4"}]


def test_the_nodes(env):  # noqa: F811
    c, james, mac = env["client"], env["james"], env["mac"]
    studio = machine(env, "studio")
    c.put("/api/agent/machine-key", headers=mac, json={"machine": "studio", "public_key": sealing.public_key(sealing.new_key())})
    r = c.get(f"{NEXT}/nodes", headers=james)
    assert r.status_code == 200, r.text
    (node,) = [n for n in r.json()["nodes"] if n.get("machine") == studio]
    assert node["id"].startswith("node_") and node["via"] == "VIA_HTTP" and node["name"] == "studio"
    for who in (env["scene"], mac):                                               # agents and nodes read it too
        assert c.get(f"{NEXT}/nodes", headers=who).json()["nodes"] == r.json()["nodes"]


def test_machines_approved_by_their_fingerprint(env):  # noqa: F811
    c, james, mac = env["client"], env["james"], env["mac"]
    studio, laptop_ = machine(env, "studio"), machine(env, "laptop")
    c.put("/api/agent/machine-key", headers=mac, json={"machine": "studio", "public_key": sealing.public_key(sealing.new_key())})
    r = c.get(f"{NEXT}/machines", headers=james)
    assert r.status_code == 200, r.text
    (m,) = [k for k in r.json()["machines"] if k["name"] == "studio"]
    assert m["id"] == studio["id"]                                                # its own id, as core keeps it
    assert m["state"] == "STATE_PENDING" and m["fingerprint"] and m["sentAt"].endswith("Z")
    # only the key whose fingerprint the person compared
    bad = c.post(f"{NEXT}/machines/studio:approve", headers=james, json={"fingerprint": "AAAA-BBBB"})
    assert bad.status_code == 400 and "don't approve" in bad.text
    assert c.post(f"{NEXT}/machines/studio:approve", headers=james, json={}).status_code == 422
    ok = c.post(f"{NEXT}/machines/studio:approve", headers=james, json={"fingerprint": m["fingerprint"]})
    assert ok.status_code == 200, ok.text
    got = ok.json()["machine"]
    assert got["state"] == "STATE_APPROVED" and got["approvedBy"]["id"].startswith("mem_") and got["key"]
    # a person's, through an app: not an agent or a node; and an owner or admin among people
    for who in (env["scene"], mac):
        assert c.get(f"{NEXT}/machines", headers=who).status_code == 403
        r = c.post(f"{NEXT}/machines/studio:reject", headers=who)
        assert r.status_code == 403 and "people" in r.text
    olive = make_token(env["data"], "olive", "member", "human")
    assert c.post(f"{NEXT}/machines/studio:reject", headers=olive).status_code == 403
    # a machine that sent no key, and one core has never heard of (TYPES-20: a name nothing has)
    assert c.post(f"{NEXT}/machines/laptop:reject", headers=james).status_code == 400
    assert c.post(f"{NEXT}/machines/elsewhere:reject", headers=james).status_code == 404
    # a key never approved is forgotten when it's turned down; an approved machine keeps its approved key
    laptop = make_token(env["data"], "laptop", "agent")
    c.put("/api/agent/machine-key", headers=laptop, json={"machine": "laptop", "public_key": sealing.public_key(sealing.new_key())})
    assert laptop_ in [{"id": k.get("id"), "name": k["name"]} for k in c.get(f"{NEXT}/machines", headers=james).json()["machines"]]
    assert c.post(f"{NEXT}/machines/laptop:reject", headers=james).status_code == 200
    assert c.post(f"{NEXT}/machines/studio:reject", headers=james).status_code == 200
    states = {k["name"]: k["state"] for k in c.get(f"{NEXT}/machines", headers=james).json()["machines"]}
    assert states == {"studio": "STATE_APPROVED"}


def test_health_listed_checked_and_fixed(env):  # noqa: F811
    c, james, mac = env["client"], env["james"], env["mac"]
    studio = machine(env, "studio")
    assert c.post("/v1/node/health", json={"machine": "studio", "parts": PARTS}, headers=mac).status_code == 200
    r = c.get(f"{NEXT}/health", headers=james)
    assert r.status_code == 200, r.text
    (h,) = r.json()["health"]
    assert h["machine"] == studio and h["reportedAt"].endswith("Z") and h["summary"]
    assert [(p["id"], p["needs"], p["state"]) for p in h["parts"]] == [("harness/claude", ["ACTION_UPDATE"], "STATE_OK")]
    every = c.get(f"{NEXT}/health", headers=mac, params={"machine": "studio", "all": "true"})   # a node reads it too
    assert every.status_code == 200 and [p["id"] for p in every.json()["health"][0]["parts"]] == ["node", "harness/claude"]
    machine(env, "elsewhere")
    assert c.get(f"{NEXT}/health", headers=james, params={"machine": "elsewhere"}).json() == {"linked": {}}
    assert c.get(f"{NEXT}/health", headers=james, params={"machine": "nowhere"}).status_code == 404     # no machine

    r = c.post(f"{NEXT}/health:check", headers=james, json={"machine": {"name": "studio"}})
    assert r.status_code == 200, r.text
    (check,) = r.json()["jobs"]
    assert check["job"]["id"].startswith("job_") and check["action"] == "ACTION_CHECK"
    fix = {"fixes": [{"machine": {"name": "studio"}, "part": "harness/claude", "action": "ACTION_UPDATE"}]}
    r = c.post(f"{NEXT}/health:fix", headers=james, json=fix)
    assert r.status_code == 200, r.text
    (job,) = r.json()["jobs"]
    assert (job["machine"], job["part"], job["action"]) == (studio, "harness/claude", "ACTION_UPDATE")
    assert c.get(f"{NEXT}/jobs/{job['job']['id']}", headers=james).json()["job"]["kind"] == "health.fix"
    # what a fix refuses: none, a check as a fix, and a part that needs nothing of the kind
    assert c.post(f"{NEXT}/health:fix", headers=james, json={"fixes": []}).status_code == 422
    r = c.post(f"{NEXT}/health:fix", headers=james, json={"fixes": [{**fix["fixes"][0], "action": "ACTION_CHECK"}]})
    assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == "fixes.action"
    r = c.post(f"{NEXT}/health:fix", headers=james, json={"fixes": [{**fix["fixes"][0], "action": "ACTION_RESTART"}]})
    assert r.status_code == 400, r.text
