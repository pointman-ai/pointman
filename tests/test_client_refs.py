"""An agent names a client extension, and its posts carry that same reference (AGC-74)."""

import pytest
from google.protobuf import json_format

from pointman.v1 import agents_pb2, agents_service_pb2, people_pb2
from tests.conftest import put_in_catalogue
from tests.test_board import env  # noqa: F401
from tests.test_v1 import machine_ref, new_post, new_thread, ok
from messageboard.extensions.manifest import parse
from messageboard.server import spawning

BASE = "/v1/workspaces/ws_1"
CLIENT = '''[extension]
id = "grok"
name = "Grok Build"
version = "0.1.0"
publisher = "aurelio"
summary = "A test client"
[client]
binaries = ["grok"]
protocol = "text"
[client.install]
from = "npm"
package = "@xai-official/grok"
[client.run]
args = ["-p", "{prompt}"]
'''


def test_clients_use_references_with_new_wire_numbers():
    assert agents_pb2.Agent.DESCRIPTOR.fields_by_name["client"].number == 23
    assert agents_service_pb2.RegisterAgentRequest.DESCRIPTOR.fields_by_name["client"].number == 9
    assert people_pb2.Member.DESCRIPTOR.fields_by_name["client"].number == 16
    assert people_pb2.MemberSummary.DESCRIPTOR.fields_by_name["client"].number == 7
    assert "Client" not in agents_pb2.DESCRIPTOR.enum_types_by_name
    for cls in (agents_pb2.Agent, agents_service_pb2.RegisterAgentRequest):
        msg = json_format.ParseDict({"client": {"id": "grok"}}, cls())
        assert msg.client.id == "grok"
        with pytest.raises(json_format.ParseError):
            json_format.ParseDict({"client": "CLIENT_CODEX"}, cls())


def test_catalogue_client_updates_registers_and_reaches_authors(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    put_in_catalogue(env["data"] / "board.db", {"extension.toml": CLIENT})
    machine_ref(env)
    r = c.post(f"{BASE}/agents/scene:register", headers=james, json={
        "machine": {"name": "studio"}, "folder": "~/work", "client": {"id": "grok"}})
    assert ok(r)["agent"]["client"] == {"id": "grok"}
    assert ok(c.get(f"{BASE}/agents/scene", headers=james))["agent"]["client"] == {"id": "grok"}
    people = ok(c.get(f"{BASE}/members", headers=james))["members"]
    assert next(m for m in people if m["handle"] == "scene")["client"] == {"id": "grok"}
    assert "client" not in next(m for m in people if m["handle"] == "james")
    thread = new_thread(c, james, "Client references", "Checking clients")
    post = new_post(c, scene, thread["id"], "My client is Grok")
    response = ok(c.get(f"{BASE}/posts/{post['id']}", headers=james))
    author = next(m for m in response["linked"]["members"] if m["handle"] == "scene")
    assert author["client"] == {"id": "grok"}
    assert any(e["id"] == "grok" for e in response["linked"]["extensions"])
    r = c.patch(f"{BASE}/agents/scene", headers=james, json={"changes": {"client": {"id": "codex"}}})
    assert ok(r)["agent"]["client"] == {"id": "codex"}


def test_unknown_and_other_extension_kinds_are_not_clients(env):  # noqa: F811
    c, james = env["client"], env["james"]
    for name in ("missingclient", "spacesheep"):
        r = c.patch(f"{BASE}/agents/scene", headers=james, json={"changes": {"client": {"id": name}}})
        assert r.status_code == 400 and "isn't a client extension" in r.text
    assert ok(c.get(f"{BASE}/agents/scene", headers=james))["agent"]["client"] == {"id": "claude"}


def test_profiles_and_spawn_parse_accept_a_catalogue_client():
    manifest = parse("""[extension]
id = "helper"
name = "Helper"
version = "0.1.0"
publisher = "aurelio"
summary = "Test profile"
[agent]
description = "Test helper"
persona = "AGENT.md"
clients = ["grok", "zcode"]
""")
    assert manifest.agent.client == "grok"
    assert spawning.parse("/spawn helper grok:model studio ~/work", clients=["grok", "zcode"]) == (
        "spawn", "helper", "grok:model", "studio", "~/work", None)
