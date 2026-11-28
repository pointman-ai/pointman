"""AP2 (MB-400): what `pointman agents export` writes, and the agent template repo, are profiles core takes.

Both come from the Rust CLI (node/src/cli/profile.rs), whose tests keep these copies to what it writes now:
sdk/agent-template (what pointman-ai/pointman-agent-template publishes) and node/tests/fixtures/profile-export (a
live agent's export, with a face, dependencies and permission rules). Here they go through core's own manifest,
which is stricter than the node's."""

from pathlib import Path

import pytest

from messageboard.extensions import manifest

ROOT = Path(__file__).resolve().parents[1]
TEMPLATE = ROOT / "sdk" / "agent-template"
EXPORT = ROOT / "node" / "tests" / "fixtures" / "profile-export"


@pytest.mark.parametrize("repo", [TEMPLATE, EXPORT], ids=["template", "export"])
def test_an_exported_profile_is_one_core_takes(repo):
    m = manifest.load(repo)
    assert m.agent is not None and not m.service and m.run is None
    assert (repo / m.agent.persona).is_file()
    assert m.agent.avatar is None or (repo / m.agent.avatar).is_file()
    assert m.agent.harness in m.agent.harnesses and m.agent.folder == "~/agents/{name}"
    assert (repo / "LICENSE").read_text().startswith("MIT License")
    for dep in m.dependencies:
        assert dep != m.extension.id


def test_the_export_carries_its_agents_settings():
    m = manifest.load(EXPORT)
    assert (m.extension.id, m.extension.publisher, m.agent.model, m.agent.resident) == ("loupe", "pointman-ai", "opus",
                                                                                        True)
    assert set(m.dependencies) == {"karpathy", "linear"} and not any(d.optional for d in m.dependencies.values())
    assert m.permissions.rules == ["Bash(xcodebuild:*)", "Bash(spacesheep:*)"]


def test_the_template_names_nobody():
    m = manifest.load(TEMPLATE)
    assert (m.extension.id, m.extension.publisher) == ("your_agent", "your-github-account")
    assert not m.dependencies and not m.permissions.rules and m.agent.avatar is None
