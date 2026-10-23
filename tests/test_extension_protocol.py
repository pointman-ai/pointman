"""The node ⇄ extension protocol in .proto (TYPES-9; proto/pointman/extension/v1/protocol.proto): every method has its
messages and a fixture of its JSON, which the node's and the SDKs' tests read too, and none of it is a web call."""

import json
from pathlib import Path

import pytest

from messageboard.extensions.protocol import METHODS, method_name, read, write
from messageboard.typed import doors

ROOT = Path(__file__).resolve().parents[1]
FIXTURES = ROOT / "proto/fixtures/extension"


def test_the_58_methods_by_who_answers_and_whether_they_are():
    def count(answers, notes):
        return sum(m.answers == answers and (m.result is None) == notes for m in METHODS.values())
    assert (count("extension", False), count("extension", True), count("node", True), count("node", False)) == \
        (20, 8, 14, 16)
    assert "settings.changed" not in METHODS and "pane.patch" not in METHODS


@pytest.mark.parametrize("rpc,name", [("PaneOpen", "pane.open"), ("CredentialsSignIn", "credentials.sign_in"),
                                      ("Initialize", "initialize"), ("McpListTools", "mcp.list_tools")])
def test_a_methods_name_is_its_rpcs(rpc, name):
    assert method_name(rpc) == name and METHODS[name].rpc == rpc


def test_every_method_has_a_fixture_and_every_fixture_a_method():
    assert {p.stem for p in FIXTURES.glob("*.json")} == set(METHODS)


@pytest.mark.parametrize("name", sorted(METHODS))
def test_each_fixture_is_its_messages_standard_json_exactly(name):
    m, doc = METHODS[name], json.loads((FIXTURES / f"{name}.json").read_text())
    assert doc["method"] == name
    assert write(read(m.params, doc["params"])) == doc["params"]
    if m.result is None:
        assert "result" not in doc
    else:
        assert write(read(m.result, doc["result"])) == doc["result"]


def test_unknown_fields_are_skipped_not_refused():
    got = read(METHODS["pane.title"].params, {"pane": {"value": "pane_1"}, "title": "x", "later": 1})
    assert got.title == "x"


def test_the_protocol_has_no_doors():
    served = {s["file"] for s in doors.doors(doors.descriptors())["services"]}
    assert served and not any(f.startswith("pointman/extension/") for f in served)
