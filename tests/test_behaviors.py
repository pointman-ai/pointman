"""Behaviours (thread 2484): text-only extensions whose SKILL.md the node adds to an agent's wake prompt. Core
checks their manifests and sends each wake the ones switched on for its agent; the Rust node adds those it has
installed and node-allow.toml names (node/src/behaviors.rs, tested there)."""

import pytest

from messageboard.extensions.manifest import ManifestError, parse
from tests.fake_waker import general, on_node, post, world  # noqa: F401  (world is a fixture)

MANIFEST = """[extension]
id = "karpathy"
name = "Karpathy rules"
version = "0.1.0"
publisher = "jamescalam"
summary = "How to work, after Andrej Karpathy's notes on coding agents."

[behavior]
skill = "SKILL.md"
{clients}
"""


def test_a_behaviour_is_an_extension_with_guidance_and_no_process():
    m = parse(MANIFEST.format(clients=""))
    assert m.behavior.skill == "SKILL.md" and m.behavior.clients == ["claude", "codex", "gemini"]
    assert not m.service                     # installed on nodes, unlike GitHub, which runs in core
    with pytest.raises(ManifestError, match="guidance only"):
        parse(MANIFEST.format(clients="") + '\n[run]\ncommand = ["python3", "x.py"]\nruntime = "python3.12"\n')
    with pytest.raises(ManifestError, match="skill"):
        parse(MANIFEST.format(clients="").replace('"SKILL.md"', '"../../.ssh/id.md"'))
    with pytest.raises(ManifestError, match="inside the package"):
        parse(MANIFEST.format(clients='files = ["../../.ssh"]'))
    with pytest.raises(ManifestError, match="clients"):
        parse(MANIFEST.format(clients='clients = ["cursor"]'))


def test_a_woken_agent_gets_its_behaviours(world):
    """The behaviours switched on for an agent (core's registry) go with each wake; the node adds those it has."""
    http, james, node = world["http"], world["james"], world["node"]
    on_node(world["data"], "scene", "studio", "~/scene-project", behaviors=["youtube", "careful"])
    post(http, james, general(http, james), "@scene a thumbnail please")
    p = node.take("agent.wake")["params"]
    assert "a thumbnail please" in p["prompt"] and p["behaviors"] == ["youtube", "careful"]
    assert "# How to work" not in p["prompt"]           # the guidance is the node's to add, from its own copy
