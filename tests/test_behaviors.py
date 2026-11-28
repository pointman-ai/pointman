"""Behaviours (thread 2484): text-only extensions whose SKILL.md the node adds to an agent's wake prompt. Core
checks their manifests; the Rust node adds every one it has installed and node-allow.toml names to every run there,
whatever core says of the agent (James, thread 6914 [9835]; node/src/behaviors.rs, tested there)."""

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
{harnesses}
"""


def test_a_behaviour_is_an_extension_with_guidance_and_no_process():
    m = parse(MANIFEST.format(harnesses=""))
    assert m.behavior.skill == "SKILL.md" and m.behavior.harnesses == ["claude", "codex", "gemini"]
    assert not m.service and m.guidance_only          # installed on nodes, unlike GitHub, which runs in core
    with pytest.raises(ManifestError, match="guidance only"):
        parse(MANIFEST.format(harnesses="") + '\n[[files]]\nextensions = [".md"]\n')
    with pytest.raises(ManifestError, match="skill"):
        parse(MANIFEST.format(harnesses="").replace('"SKILL.md"', '"../../.ssh/id.md"'))
    with pytest.raises(ManifestError, match="inside the package"):
        parse(MANIFEST.format(harnesses='files = ["../../.ssh"]'))
    assert parse(MANIFEST.format(harnesses='harnesses = ["cursor"]')).behavior.harnesses == ["cursor"]
    with pytest.raises(ManifestError, match="harnesses"):
        parse(MANIFEST.format(harnesses='harnesses = ["bad/harness"]'))


@pytest.mark.parametrize("form", [False, True])
def test_a_behaviour_without_a_process_refuses_commands_even_forms(form):
    command = '''
[[commands]]
kind = "karpathy.add"
title = "Add"
slash = "add"
params = {type = "object"}
'''
    if form:
        command += '''form = "key"
[[credentials]]
id = "key"
title = "API key"
item = "karpathy.key"
[permissions]
secrets = ["karpathy.key"]
'''
    with pytest.raises(ManifestError, match="need a process"):
        parse(MANIFEST.format(harnesses="") + command)


RESOLVE = """[extension]
id = "resolve"
name = "DaVinci Resolve"
version = "0.5.0"
publisher = "aurelio"
summary = "Preview renders and stills of your Resolve timelines."
platforms = ["macos-arm64"]

[run]
command = ["python", "-m", "pointman_resolve"]
runtime = "python3.12"

[behavior]
skill = "SKILLS.md"
files = ["skills"]
"""


def test_a_process_may_carry_a_behaviour_and_stays_a_process():
    """pointman-resolve's editing rules ship with it (James, thread 10399 [14550]): a [behavior] beside [run] is
    guidance its nodes add to every wake, and the extension is still a process. Not beside a client or a profile."""
    from messageboard.cloud import marketplace

    m = parse(RESOLVE)
    assert m.run is not None and m.behavior.skill == "SKILLS.md" and m.behavior.files == ["skills"]
    assert not m.guidance_only and not m.service
    assert marketplace.kind_of(m, "pointman-ai/pointman-resolve")[0] == "process"
    assert marketplace.kind_of(parse(MANIFEST.format(harnesses="")), "jamescalam/pointman-karpathy")[0] == "behavior"
    # with [run], file types too (a behaviour alone may not have them)
    typed = parse(RESOLVE + '\n[[files]]\nextensions = [".drp"]\nopen_with = "DaVinci Resolve"\n')
    assert typed.files[0].extensions == [".drp"]
    with pytest.raises(ManifestError, match="a harness stands alone"):
        parse(RESOLVE + '\n[harness]\nbinaries = ["codex"]\nprotocol = "codex-exec"\n'
                        '[harness.install]\nfrom = "native"\n')
    with pytest.raises(ManifestError, match="a profile is an agent"):
        parse(RESOLVE + '\n[agent]\npersona = "AGENT.md"\nharnesses = ["claude"]\ndescription = "Edits."\n')
    with pytest.raises(ManifestError, match="inside the package"):
        parse(RESOLVE.replace('files = ["skills"]', 'files = ["../skills"]'))


def test_a_behaviours_rules_reach_every_run_and_are_checked_as_a_grant_is():
    """`[permissions] rules` beside `[behavior]` (a CLI's commands, which its guidance says to use): the node adds
    them to every run's --allowedTools, so each is checked as create_permission checks one."""
    m = parse(MANIFEST.format(harnesses="") + '\n[permissions]\nrules = ["Bash(spacesheep:*)", " mcp__linear__get_issue"]\n')
    assert m.permissions.rules == ["Bash(spacesheep:*)", "mcp__linear__get_issue"]
    assert parse(MANIFEST.format(harnesses="")).permissions.rules == []
    for bad, why in [("Bash(*)", "every command"), ("Bash(pointman post:*)", "Pointman's own"), ("Bash", "every command"),
                     ("Cursor(x)", "isn't a tool"), ("Bash(sudo rm:*)", "another user"), ("--yolo", "permission rule")]:
        with pytest.raises(ManifestError, match=why):
            parse(MANIFEST.format(harnesses="") + f'\n[permissions]\nrules = ["{bad}"]\n')


def test_spacesheep_is_a_behaviour_with_its_cli():
    """Spacesheep's CLI rather than its MCP server (James, thread 6914 [9834]): guidance, the rules each run
    on its node is allowed, and its page links for the apps' pills."""
    from pathlib import Path

    from messageboard.extensions.manifest import load

    folder = Path(__file__).resolve().parent / "fixtures" / "extensions" / "spacesheep"
    m = load(folder)
    assert m.behavior.skill == "SKILL.md" and m.run is None and m.mcp is None and not m.service
    assert m.permissions.rules == ["Bash(spacesheep:*)", "Bash(npx -y spacesheep@latest:*)"]
    assert m.links[0].match == "https://spacesheep.dev/@{owner}/{space}"
    skill = (folder / "SKILL.md").read_text()
    assert skill.startswith("---\nname: spacesheep\n") and "open_pane(page=" in skill
    assert "npx -y spacesheep@latest" in skill and "ask_mcp_server" not in skill
    assert sorted(p.name for p in folder.iterdir()) == ["SKILL.md", "extension.toml"]     # no Python left


def test_a_woken_agent_gets_its_behaviours(world):
    """The behaviours switched on for an agent (core's registry) go with each wake; the node adds those it has."""
    http, james, node = world["http"], world["james"], world["node"]
    on_node(world["data"], "scene", "studio", "~/scene-project", behaviors=["youtube", "careful"])
    post(http, james, general(http, james), "@scene a thumbnail please")
    p = node.take("agent.wake")["params"]
    assert "a thumbnail please" in p["prompt"] and p["behaviors"] == ["youtube", "careful"]
    assert "# How to work" not in p["prompt"]           # the guidance is the node's to add, from its own copy
