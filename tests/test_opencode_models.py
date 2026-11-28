"""OpenCode's provider/model ids survive settings, spawn parsing and suggestions."""
import sqlite3

import pytest
import protovalidate

from pointman.v1 import agents_pb2, agents_service_pb2

from messageboard.server import agent_registry, spawning


@pytest.mark.parametrize("model", ["zai-coding-plan/glm-5.3", "zai-coding-plan/glm-5.3#high"])
def test_provider_model_names_reach_the_spawn_and_settings(model):
    assert agent_registry.check({"model": model}) == {"model": model}
    protovalidate.validate(agents_pb2.Agent(model=model))
    protovalidate.validate(agents_service_pb2.RegisterAgentRequest(
        workspace={"id": "ws_1"}, agent={"name": "helper"}, machine={"name": "mac-m4"},
        folder="~/work", model=model))
    assert spawning.parse(f"/spawn helper opencode:{model} mac-m4 ~/work", harnesses=["opencode"]) == (
        "spawn", "helper", f"opencode:{model}", "mac-m4", "~/work", None)


def test_catalogue_clients_offer_only_recent_provider_models(monkeypatch):
    c = sqlite3.connect(":memory:")
    c.executescript("""
        CREATE TABLE usage (tool TEXT, model TEXT, hour REAL);
        INSERT INTO usage VALUES
            ('opencode', 'zai-coding-plan/glm-5.3', 99),
            ('opencode', 'zai-coding-plan/glm-5.3#high', 98),
            ('opencode', 'other/model-v2', 97),
            ('opencode', '<synthetic>', 96),
            ('opencode', '--bad', 95),
            ('opencode', 'bad model', 94),
            ('missingclient', 'hidden/model', 93);
    """)
    monkeypatch.setattr(agent_registry, "harnesses", lambda conn, workspace_id: {"opencode": "OpenCode"})
    monkeypatch.setattr(spawning.db, "now", lambda: 100)
    try:
        assert spawning.type_choices(c) == ["opencode", "opencode:zai-coding-plan/glm-5.3",
                                            "opencode:zai-coding-plan/glm-5.3#high", "opencode:other/model-v2"]
        c.execute("DELETE FROM usage")
        assert spawning.type_choices(c) == ["opencode"], "unused clients have no board-wide model default"
        monkeypatch.setattr(agent_registry, "harnesses", lambda conn, workspace_id: {"codex": "Codex CLI"})
        assert spawning.type_choices(c) == ["codex"], "absent clients contribute no suggestions"
    finally:
        c.close()


@pytest.mark.parametrize("model", ["bad model", "model;rm", "model\0x", "model`x`"])
def test_provider_model_support_does_not_admit_shell_syntax(model):
    with pytest.raises(agent_registry.Invalid, match="model"):
        agent_registry.check({"model": model})
