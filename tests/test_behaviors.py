"""Behaviours (thread 2484): text-only extensions whose SKILL.md the node adds to an agent's wake prompt,
installed by core's package or by the owner with `mb ext add`, and applied only where node-allow.toml
names them."""

import json
import types
from pathlib import Path

import pytest

from messageboard.agent import behaviors, health, wake
from messageboard.agent.extensions import add_local, wanted
from messageboard.extensions.manifest import ManifestError, parse
from tests.test_wake import general, isolated, settle, world  # noqa: F401  (fixtures)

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
SKILL = """---
name: mb-karpathy
description: How to work on the Message Board.
---

# How to work

1. **Read, then ask who knows.**
"""


def package(folder: Path, clients: str = "") -> Path:
    folder.mkdir(parents=True, exist_ok=True)
    (folder / "extension.toml").write_text(MANIFEST.format(clients=clients))
    (folder / "SKILL.md").write_text(SKILL)
    return folder


@pytest.fixture
def node(tmp_path, monkeypatch):
    """A node's extensions folder, its allowlist (none yet) and its state."""
    allow = tmp_path / "node-allow.toml"
    monkeypatch.setenv("MB_NODE_ALLOW", str(allow))
    cfg = types.SimpleNamespace(name="studio", extensions=[], extensions_dir=str(tmp_path / "ext"))
    return types.SimpleNamespace(cfg=cfg, allow=allow, state=tmp_path / "state", tmp=tmp_path)


def test_a_behaviour_is_an_extension_with_guidance_and_no_process():
    m = parse(MANIFEST.format(clients=""))
    assert m.behavior.skill == "SKILL.md" and m.behavior.clients == ["claude", "codex", "gemini"]
    assert not m.service                     # installed on nodes, unlike GitHub, which runs in core
    with pytest.raises(ManifestError, match="guidance only"):
        parse(MANIFEST.format(clients="") + '\n[run]\ncommand = ["python3", "x.py"]\nruntime = "python3.12"\n')
    with pytest.raises(ManifestError, match="skill"):
        parse(MANIFEST.format(clients="").replace('"SKILL.md"', '"../../.ssh/id.md"'))
    with pytest.raises(ManifestError, match="clients"):
        parse(MANIFEST.format(clients='clients = ["cursor"]'))


def test_its_guidance_follows_the_prompt_as_the_bench_measured(node):
    package(Path(node.cfg.extensions_dir) / "karpathy" / "0.1.0")
    node.allow.write_text('extensions = ["karpathy"]\n')
    got, missing, read = behaviors.add("You are @scene.", ["karpathy"], client="claude",
                                       extensions_dir=node.cfg.extensions_dir)
    # bench/agents/harness.py wake_prompt_v5: the prompt, a blank line, the body without its frontmatter
    assert got == "You are @scene.\n\n# How to work\n\n1. **Read, then ask who knows.**\n"
    assert missing == [] and read == []


def test_one_that_brings_files_says_where_they_are(node):
    root = package(Path(node.cfg.extensions_dir) / "youtube" / "0.1.0")
    (root / "extension.toml").write_text(MANIFEST.format(clients='files = ["references"]').replace('"karpathy"', '"youtube"'))
    (root / "references").mkdir()
    node.allow.write_text('extensions = ["youtube"]\n')
    got, missing, read = behaviors.add("p", ["youtube"], client="claude", extensions_dir=node.cfg.extensions_dir)
    assert got == (f"p\n\n(This behaviour's files are in {root}; paths in it are relative to that folder.)\n\n"
                   "# How to work\n\n1. **Read, then ask who knows.**\n")
    assert read == [root] and missing == []
    with pytest.raises(ManifestError, match="inside the package"):
        parse(MANIFEST.format(clients='files = ["../../.ssh"]'))


def test_only_what_the_node_has_and_allows_is_added(node):
    package(Path(node.cfg.extensions_dir) / "karpathy" / "0.1.0")
    add = lambda ids, client="claude": behaviors.add("p", ids, client=client,    # noqa: E731
                                                     extensions_dir=node.cfg.extensions_dir)[:2]
    assert add(["karpathy"]) == ("p", ["karpathy"])            # installed, but no allowlist yet
    node.allow.write_text('extensions = ["karpathy", "thumbs", "../karpathy"]\n')
    got, missing = add(["karpathy", "thumbs", "../karpathy", "karpathy"])
    assert got.count("How to work") == 1 and missing == ["thumbs", "../karpathy"]
    # one written for other clients is left out, and isn't missing
    package(Path(node.cfg.extensions_dir) / "karpathy" / "0.1.0", clients='clients = ["codex"]')
    assert add(["karpathy"], client="gemini") == ("p", [])
    assert "How to work" in add(["karpathy"], client="codex")[0]


def test_the_owner_adds_one_from_a_folder(node):
    clone = package(node.tmp / "mb-karpathy")
    (clone / ".git").mkdir()
    node.allow.write_text('# this machine\nextensions = ["blender"]   # the renders\nupkeep = ["update"]\n')
    out = add_local(clone, node.cfg, node.state)
    dest = Path(node.cfg.extensions_dir) / "karpathy" / "0.1.0"
    assert (dest / "SKILL.md").read_text() == SKILL and not (dest / ".git").exists()
    assert "Karpathy rules 0.1.0 added on studio" in out and "wakes add it" in out
    # on the allowlist, with the owner's comments and other settings kept
    text = node.allow.read_text()
    assert '"blender", "karpathy"' in text and "# the renders" in text and 'upkeep = ["update"]' in text
    assert "karpathy" in wanted(node.cfg, node.state)
    # again, after an edit: replaced in place, listed once
    (clone / "SKILL.md").write_text(SKILL + "2. **Say when it's wrong.**\n")
    out = add_local(clone, node.cfg, node.state)
    assert "now in extensions" not in out and node.allow.read_text().count("karpathy") == 1
    assert "Say when it's wrong" in behaviors.add("p", ["karpathy"], client="claude",
                                                  extensions_dir=node.cfg.extensions_dir)[0]


def test_a_folder_that_doesnt_check_is_refused(node):
    bad = node.tmp / "bad"
    bad.mkdir()
    (bad / "extension.toml").write_text(MANIFEST.format(clients="").replace('id = "karpathy"', 'id = "mb-karpathy"'))
    with pytest.raises(ManifestError, match="id"):
        add_local(bad, node.cfg, node.state)
    assert not node.allow.exists() and not Path(node.cfg.extensions_dir).exists()


def test_node_health_lists_behaviours_and_the_ones_wakes_lack(node):
    package(Path(node.cfg.extensions_dir) / "karpathy" / "0.1.0")
    package(Path(node.cfg.extensions_dir) / "careful" / "0.2.0")
    (Path(node.cfg.extensions_dir) / "careful" / "0.2.0" / "extension.toml").write_text(
        MANIFEST.format(clients="").replace('"karpathy"', '"careful"').replace("0.1.0", "0.2.0"))
    node.allow.write_text('extensions = ["karpathy"]\n')
    h = types.SimpleNamespace(cfg=node.cfg, machine="studio",
                              missing_behaviors=lambda: {"thumbs": ["youtube"], "editor": ["youtube", "careful"]})
    parts = {p["id"]: p for p in health.Health.behavior_parts(h)}
    assert parts["extension/karpathy"]["state"] == "ok" and parts["extension/karpathy"]["version"] == "0.1.0"
    assert {p["kind"] for p in parts.values()} == {"behavior"}         # the apps offer these as switches
    assert parts["extension/careful"]["state"] == "stopped" and "node-allow.toml" in parts["extension/careful"]["why"]
    assert parts["extension/youtube"]["state"] == "failing" and parts["extension/youtube"]["needs"] == ["update"]
    assert parts["extension/youtube"]["why"] == "switched on for @editor, @thumbs, but not installed on studio"



def test_a_woken_agent_gets_its_behaviours(world, monkeypatch):
    http, james, waker, tmp = world["http"], world["james"], world["waker"], world["tmp"]
    ext = tmp / "ext"
    root = package(ext / "youtube" / "0.1.0")
    (root / "extension.toml").write_text(MANIFEST.format(clients='files = ["references"]').replace('"karpathy"', '"youtube"'))
    monkeypatch.setenv("MB_NODE_ALLOW", str(tmp / "node-allow.toml"))
    (tmp / "node-allow.toml").write_text('extensions = ["youtube"]\n')
    waker.extensions_dir = str(ext)
    # wake.toml's list seeds core's agent registry, which sends it back with the run (POST /v1/node/runs)
    wake.save(wake.WakeConfig(claude=str(tmp / "claude"), agents=[
        wake.WakeAgent("scene", tmp / "scene-project", behaviors=["youtube", "careful"])]), world["cfg"])
    assert wake.load(world["cfg"]).agents[0].behaviors == ["youtube", "careful"]
    waker.tick()
    http.post(f"/api/channels/{general(http, james)}/messages", json={"body": "@scene a thumbnail please"},
              headers=james)
    waker.tick()
    settle(waker)
    call = (tmp / "calls.log").read_text().splitlines()[0]
    assert "a thumbnail please" in call and "# How to work" in call and f"--add-dir {root}" in call
    assert waker.missing_behaviors == {"scene": ["careful"]}


def test_gemini_may_read_a_behaviours_files(tmp_path):
    agent = wake.WakeAgent("scene", tmp_path, type="gemini")
    argv = wake.gemini_command("gemini", agent, "p", "s", None, None, [tmp_path / "a", tmp_path / "b"])
    assert argv[argv.index("--include-directories") + 1] == f"{tmp_path / 'a'},{tmp_path / 'b'}"
    assert "--include-directories" not in wake.gemini_command("gemini", agent, "p", "s", None, None)


BOARD = {"mcpServers": {"message-board": {"type": "http", "url": "https://b/mcp",
                                          "headers": {"Authorization": "Bearer scene-token"}}}}


def test_an_agent_opened_by_hand_goes_through_the_node(node, tmp_path, monkeypatch):
    """MB-94 (James, thread 2484 [2903]): `pointman node open <agent>` starts Claude Code in the agent's
    folder, as it on the board, with its behaviours in the system prompt. Nothing goes in the folder."""
    package(Path(node.cfg.extensions_dir) / "karpathy" / "0.1.0")
    node.allow.write_text('extensions = ["karpathy"]\n')
    monkeypatch.setattr(wake, "MCP_DIR", tmp_path / "mcp")
    monkeypatch.setattr(wake, "_read_claude_json", lambda path=None: BOARD)
    folder = tmp_path / "scene-project"
    folder.mkdir()
    cfg = tmp_path / "wake.toml"
    wake.save(wake.WakeConfig(claude="/opt/homebrew/bin/claude", agents=[
        wake.WakeAgent("scene", folder, behaviors=["karpathy", "careful"], model="opus")]), cfg)

    argv, where, missing = wake.open_command("scene", machine="studio", extensions_dir=node.cfg.extensions_dir,
                                             path=cfg)
    assert where == folder and missing == ["careful"]
    assert argv[:3] == ["/opt/homebrew/bin/claude", "--name", "@scene"]
    tools = argv[argv.index("--allowedTools") + 1:]
    assert tools[:3] == ["mcp__message-board", "mcp__pointman", "Bash(pointman post:*)"]   # the board, the CLI ([3138])
    session = argv[argv.index("--session-id") + 1]
    guidance = argv[argv.index("--append-system-prompt") + 1]
    assert guidance.startswith("# How to work") and "mb-karpathy" not in guidance        # no frontmatter
    assert argv[-2:] == ["--model", "opus"]
    # the board as @scene, bound to this session, in a config of its own (a woken run rewrites the shared one)
    mcp = Path(argv[argv.index("--mcp-config") + 1])
    assert "--strict-mcp-config" not in argv and mcp.name == f"scene-open-{session[:8]}.json"
    settings = json.loads(argv[argv.index("--settings") + 1])                  # only its own servers (connectors.py)
    assert {"serverName": "pointman"} in settings["allowedMcpServers"] and "deniedMcpServers" not in settings
    assert oct(mcp.stat().st_mode & 0o777) == "0o600" and "scene-token" in mcp.read_text()
    assert not any(folder.iterdir())                                       # nothing written in the folder

    # core's list wins: switched off in the apps, nothing is added
    argv, _, _ = wake.open_command("scene", machine="studio", extensions_dir=node.cfg.extensions_dir, path=cfg,
                                   wanted=[])
    assert "--append-system-prompt" not in argv
    with pytest.raises(ValueError, match="no agent @nobody"):
        wake.open_command("nobody", machine="studio", extensions_dir=node.cfg.extensions_dir, path=cfg)


def test_a_resident_session_keeps_its_behaviours_in_its_system_prompt(world, monkeypatch):
    """MB-94: a new resident session gets its behaviours with --append-system-prompt, where compaction
    keeps them; its first message is the wake prompt alone."""
    from tests.test_wake import FakeNode

    http, james, waker, tmp = world["http"], world["james"], world["waker"], world["tmp"]
    node = FakeNode()
    monkeypatch.setattr(wake, "NODE_SOCKET", node.path)
    monkeypatch.setattr(wake, "node_command", lambda: "/usr/local/bin/pointman-node")
    monkeypatch.setattr(wake, "MCP_DIR", tmp / "mcp")
    monkeypatch.setattr(wake, "_read_claude_json", lambda path=None: BOARD)
    ext = tmp / "ext"
    package(ext / "karpathy" / "0.1.0")
    monkeypatch.setenv("MB_NODE_ALLOW", str(tmp / "node-allow.toml"))
    (tmp / "node-allow.toml").write_text('extensions = ["karpathy"]\n')
    waker.extensions_dir = str(ext)
    cfg = wake.load(world["cfg"])
    cfg.agents[0].resident = True
    cfg.agents[0].behaviors = ["karpathy"]
    wake.save(cfg, world["cfg"])
    root = http.post(f"/api/channels/{general(http, james)}/messages", json={"body": "@scene relight the loft"},
                     headers=james).json()["id"]
    waker.tick()
    argv = node.sessions[("scene", root)]["argv"]
    assert "relight the loft" in argv[1] and "# How to work" not in argv[1]
    assert argv[argv.index("--append-system-prompt") + 1].startswith("# How to work")
    node.close()
