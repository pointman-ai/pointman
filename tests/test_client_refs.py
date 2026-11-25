"""An agent names a client extension, and its posts carry that same reference (AGC-74)."""

import pytest
from google.protobuf import json_format, descriptor_pb2, descriptor_pool, message_factory

from pointman.v1 import agents_pb2, agents_service_pb2, people_pb2
from tests.conftest import put_in_catalogue
from tests.test_board import env  # noqa: F401
from tests.test_typed_conversations import new_channel, new_post
from tests.test_v1 import machine_ref, ok
from messageboard.extensions.manifest import parse
from messageboard.server import spawning
from messageboard.typed.routes import without_reserved_fields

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
    assert agents_pb2.Agent.DESCRIPTOR.fields_by_name["client_extension"].number == 23
    assert agents_service_pb2.RegisterAgentRequest.DESCRIPTOR.fields_by_name["client_extension"].number == 9
    assert people_pb2.Member.DESCRIPTOR.fields_by_name["client_extension"].number == 16
    assert people_pb2.MemberSummary.DESCRIPTOR.fields_by_name["client_extension"].number == 7
    assert "Client" not in agents_pb2.DESCRIPTOR.enum_types_by_name
    for cls in (agents_pb2.Agent, agents_service_pb2.RegisterAgentRequest):
        msg = json_format.ParseDict({"clientExtension": {"id": "grok"}}, cls())
        assert msg.client_extension.id == "grok"
        with pytest.raises(json_format.ParseError):
            json_format.ParseDict({"clientExtension": "CLIENT_CODEX"}, cls())


def test_catalogue_client_updates_registers_and_reaches_authors(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    put_in_catalogue(env["data"] / "board.db", {"extension.toml": CLIENT})
    machine_ref(env)
    r = c.post(f"{BASE}/agents/scene:register", headers=james, json={
        "machine": {"name": "studio"}, "folder": "~/work", "clientExtension": {"id": "grok"}})
    assert ok(r)["agent"]["clientExtension"] == {"id": "grok"}
    assert ok(c.get(f"{BASE}/agents/scene", headers=james))["agent"]["clientExtension"] == {"id": "grok"}
    people = ok(c.get(f"{BASE}/members", headers=james))["members"]
    assert next(m for m in people if m["handle"] == "scene")["clientExtension"] == {"id": "grok"}
    assert "clientExtension" not in next(m for m in people if m["handle"] == "james")
    ch = new_channel(c, james, "Client references", "Checking clients")
    post = new_post(c, scene, ch["id"], "My client is Grok")
    response = ok(c.get(f"{BASE}/posts/{post['id']}", headers=james))
    author = next(m for m in response["linked"]["members"] if m["handle"] == "scene")
    assert author["clientExtension"] == {"id": "grok"}
    assert any(e["id"] == "grok" for e in response["linked"]["extensions"])
    r = c.patch(f"{BASE}/agents/scene", headers=james, json={"changes": {"clientExtension": {"id": "codex"}}})
    assert ok(r)["agent"]["clientExtension"] == {"id": "codex"}
    # An older node's retired field is ignored, without changing the agent's current client.
    r = c.post(f"{BASE}/agents/scene:register", headers=james, json={
        "machine": {"name": "studio"}, "folder": "~/work", "client": "CLIENT_CLAUDE"})
    assert ok(r)["agent"]["clientExtension"] == {"id": "codex"}


def test_unknown_and_other_extension_kinds_are_not_clients(env):  # noqa: F811
    c, james = env["client"], env["james"]
    for name in ("missingclient", "spacesheep"):
        r = c.patch(f"{BASE}/agents/scene", headers=james, json={"changes": {"clientExtension": {"id": name}}})
        assert r.status_code == 400 and "isn't a client extension" in r.text
    assert ok(c.get(f"{BASE}/agents/scene", headers=james))["agent"]["clientExtension"] == {"id": "claude"}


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


def test_retired_fields_are_skipped_while_other_typos_still_fail():
    cls = agents_service_pb2.RegisterAgentRequest
    old = {"client": "CLIENT_CODEX", "folder": "~/work"}
    req = json_format.ParseDict(without_reserved_fields(old, cls.DESCRIPTOR), cls())
    assert req.folder == "~/work" and not req.HasField("client_extension")
    assert old["client"] == "CLIENT_CODEX"  # cleaning leaves the caller's input alone
    nested = {"changes": {"client": "CLIENT_CLAUDE", "notes": "Keep this"}}
    cls = agents_service_pb2.UpdateAgentRequest
    req = json_format.ParseDict(without_reserved_fields(nested, cls.DESCRIPTOR), cls())
    assert req.changes.notes == "Keep this" and not req.changes.HasField("client_extension")
    with pytest.raises(json_format.ParseError):
        json_format.ParseDict(without_reserved_fields({"changes": {"clinet": "oops"}}, cls.DESCRIPTOR), cls())


def test_old_readers_skip_the_new_json_name_and_new_readers_skip_old_wire_tags():
    # A separate descriptor pool models the former Agent enum field without loading two API versions globally.
    file = descriptor_pb2.FileDescriptorProto(name="legacy-client.proto", package="legacy", syntax="proto3")
    enum = file.enum_type.add(name="Client")
    for name, number in [("CLIENT_UNSPECIFIED", 0), ("CLIENT_CLAUDE", 1), ("CLIENT_CODEX", 2)]:
        enum.value.add(name=name, number=number)
    message = file.message_type.add(name="Agent")
    message.field.add(name="id", number=1, type=descriptor_pb2.FieldDescriptorProto.TYPE_STRING)
    message.field.add(name="client", number=7, type=descriptor_pb2.FieldDescriptorProto.TYPE_ENUM, type_name=".legacy.Client")
    pool = descriptor_pool.DescriptorPool()
    pool.Add(file)
    OldAgent = message_factory.GetMessageClass(pool.FindMessageTypeByName("legacy.Agent"))
    current = agents_pb2.Agent(id="mem_9", client_extension={"id": "grok"})
    old = json_format.ParseDict(json_format.MessageToDict(current), OldAgent(), ignore_unknown_fields=True)
    assert old.id == "mem_9" and old.client == 0
    current = agents_pb2.Agent.FromString(OldAgent(id="mem_9", client=2).SerializeToString())
    assert current.id == "mem_9" and not current.HasField("client_extension")
    for cls, retired in [(agents_pb2.Agent, 7), (agents_service_pb2.RegisterAgentRequest, 5)]:
        schema = descriptor_pb2.DescriptorProto()
        cls.DESCRIPTOR.CopyToProto(schema)
        assert "client" in schema.reserved_name
        assert any(r.start <= retired < r.end for r in schema.reserved_range)
