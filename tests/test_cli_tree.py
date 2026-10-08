"""The `mb` command tree (MB-113; James, thread 2255 [2789]): `mb node …` for this machine's node,
`mb core …` for the server, the old names still working."""

import types

import httpx
import pytest

from messageboard import cli
from messageboard.agent import config
from tests.test_behaviors import node, package  # noqa: F401  (node is a fixture)


@pytest.fixture
def calls(monkeypatch):
    got = []
    for name in ("cmd_wake", "cmd_serve", "cmd_agent", "cmd_status", "cmd_token"):
        monkeypatch.setattr(cli, name, lambda args, name=name: got.append((name, args)))
    return got


def test_new_homes_run_the_old_commands(calls):
    cli.main(["node", "agents", "grant", "cairn", "spacesheep"])
    cli.main(["core", "serve", "--port", "9999"])
    cli.main(["node", "run", "--once"])
    cli.main(["node", "setup", "--force"])
    cli.main(["node", "status"])
    cli.main(["core", "token", "list"])
    cli.main(["wake", "list"])                                   # the old name still works
    (wake, a), (serve, b), (agent, c), (_, d), (status, _), (token, e), (_, f) = calls
    assert wake == "cmd_wake" and (a.action, a.handle, a.server) == ("grant", "cairn", "spacesheep")
    assert serve == "cmd_serve" and b.port == 9999
    assert agent == "cmd_agent" and c.action == "run" and c.once and d.action == "init" and d.force
    assert status == "cmd_status" and token == "cmd_token" and e.action == "list" and f.action == "list"


def test_node_service_installs_the_nodes_background_service(monkeypatch, capsys):
    # James, thread 2318 [3300]: `pointman launchd install --agent` read badly
    got = []
    monkeypatch.setattr(cli, "cmd_launchd", got.append)
    cli.main(["node", "service", "install"])
    cli.main(["node", "service", "remove"])
    cli.main(["launchd", "install", "--agent"])                  # the old name still works
    assert [(a.action, a.agent, a.server) for a in got] == [
        ("install", True, False), ("uninstall", True, False), ("install", True, False)]
    with pytest.raises(SystemExit, match="install | remove"):
        cli.main(["node", "service", "start"])
    monkeypatch.undo()
    monkeypatch.setattr(cli.sys, "platform", "linux")            # no launchd there: the systemd unit instead
    with pytest.raises(SystemExit, match=r"(?s)systemd user unit.*ExecStart=\S*pointman run --takeover"):
        cli.main(["node", "service", "install"])


class EmptyCore:
    """Core, with nothing in its catalogue."""
    def get(self, url, timeout=None):
        if url == "/v1/extensions":
            return httpx.Response(200, json=[], request=httpx.Request("GET", url))
        return httpx.Response(404, json={"error": "not_found"})

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        return False


def test_node_add_takes_a_name_or_for_development_a_folder_or_owner_repo(node, monkeypatch, capsys):
    """MB-230: a name comes from core's catalogue only (tests/test_extension_install.py), never from a
    clone of pointman-ai/mb-<name>; a folder or owner/repo is for development."""
    monkeypatch.setattr(config, "load", lambda: node.cfg)
    monkeypatch.setattr(config, "STATE_DIR", node.state)
    cloned = []

    def clone(owner, repo):
        cloned.append(f"{owner}/{repo}")
        return package(node.tmp / repo)

    monkeypatch.setattr(cli, "_clone", clone)
    monkeypatch.setattr(cli, "_core", lambda cfg: EmptyCore())
    cli.main(["node", "add", str(package(node.tmp / "mine"))])
    assert "Karpathy rules 0.1.0 added on studio" in capsys.readouterr().out
    cli.main(["node", "add", "jamescalam/mb-karpathy"])
    cli.main(["node", "add", "https://github.com/jamescalam/mb-karpathy.git"])
    with pytest.raises(SystemExit, match="karpathy isn't in core's catalogue"):
        cli.main(["node", "add", "karpathy"])
    assert cloned == ["jamescalam/mb-karpathy", "jamescalam/mb-karpathy"]
    with pytest.raises(SystemExit, match="isn't an extension's name, a folder or an owner/repo"):
        cli.main(["node", "add", "not a thing!"])


def test_node_list_and_remove(node, monkeypatch, capsys):
    monkeypatch.setattr(config, "load", lambda: node.cfg)
    monkeypatch.setattr(config, "STATE_DIR", node.state)
    monkeypatch.setattr(cli, "_core", lambda cfg: EmptyCore())
    cli.main(["node", "add", str(package(node.tmp / "mine"))])
    capsys.readouterr()
    cli.main(["node", "list"])
    out = capsys.readouterr().out
    assert "karpathy" in out and "behavior" in out and " on" in out and "not in core's catalogue" in out
    cli.main(["node", "remove", "karpathy"])
    assert "off and no longer allowed" in capsys.readouterr().out and "karpathy" not in node.allow.read_text()
    cli.main(["node", "list"])
    assert "not allowed" in capsys.readouterr().out
    cli.main(["node", "remove", "karpathy"])
    assert "isn't on studio's node" in capsys.readouterr().out


def test_node_remove_puts_a_moved_server_back(node, monkeypatch, capsys):
    """MB-49: a client's server the node moved behind itself goes back into the client's config."""
    import json

    from messageboard.agent import mcp_move
    monkeypatch.setattr(config, "load", lambda: node.cfg)
    monkeypatch.setattr(config, "STATE_DIR", node.state)
    monkeypatch.setattr(mcp_move, "mb_command", lambda: "mb")
    settings = node.tmp / "settings.json"
    settings.write_text(json.dumps({"mcpServers": {"linear": {"command": "mb", "args": ["mcp", "--server", "mcp_linear"]}}}))
    node.state.mkdir(parents=True, exist_ok=True)
    mcp_move.moved_file(node.state).write_text(json.dumps({"mcp_linear": {
        "id": "mcp/gemini/linear", "name": "linear", "client": "gemini", "cwd": str(node.tmp),
        "file": "~/.gemini/settings.json", "path": str(settings), "server": {"httpUrl": "https://mcp.linear.app/mcp"}}}))
    cli.main(["node", "remove", "mcp_linear"])
    assert "linear is back in ~/.gemini/settings.json as it was" in capsys.readouterr().out
    assert json.loads(settings.read_text())["mcpServers"]["linear"] == {"httpUrl": "https://mcp.linear.app/mcp"}


def test_core_ext_goes_to_cores_catalogue(monkeypatch, capsys):
    """`pointman core ext add|list|remove` (MB-37) as you (agent.toml's admin token here; MB-270: the
    Keychain's on a Mac); the calls themselves are in tests/test_extension_releases.py."""
    asked = []
    monkeypatch.setattr(config, "load", lambda: type("C", (), {"server": "https://core", "admin_token": "t"})())
    monkeypatch.setattr(cli, "core_ext", lambda admin, args: asked.append(
        (args.ext_action, getattr(args, "repo", None), getattr(args, "tag", None))) or "ok")
    cli.main(["core", "ext", "add", "pointman-ai/mb-rota", "v0.6.0"])
    cli.main(["core", "ext", "list"])
    assert asked == [("add", "pointman-ai/mb-rota", "v0.6.0"), ("list", None, None)]
    monkeypatch.setattr(config, "load", lambda: type("C", (), {"server": "https://core", "admin_token": None})())
    with pytest.raises(SystemExit, match="pointman core ext acts as you"):
        cli.main(["core", "ext", "list"])


def test_integrations_lists_the_workspaces_extensions():
    # MB-237: integrations are extensions; each says where it runs, and a behaviour the agents it's on for
    items = [{"name": "Spacesheep", "runs_in": "node", "state": "needs_sign_in"},
             {"name": "blender", "runs_in": "node", "state": "ready", "could_add": ["nixos"],
              "nodes": [{"machine": "studio", "state": "on", "version": "0.3.0", "via": "python"}, {"node": "x"}]},
             {"name": "Resolve", "runs_in": "node", "state": "ready", "nodes": []},
             {"name": "karpathy", "runs_in": "node", "state": "ready", "agents": ["cairn", "loupe"]},
             {"name": "GitHub", "runs_in": "core", "state": "ready"}]
    assert cli.integration_lines(items) == [   # as the Rust `pointman integrations` prints them (node/src/cli/admin.rs)
        f"{'blender':<20} {'node':<10} ready", f"{'':<20} on studio: on (0.3.0), via python", f"{'':<20} on x: ?",
        f"{'':<20} could add on nixos", f"{'GitHub':<20} {'core':<10} ready", f"{'karpathy':<20} {'node':<10} ready",
        f"{'':<20} on for @cairn, @loupe", f"{'Resolve':<20} {'node':<10} ready",
        f"{'Spacesheep':<20} {'node':<10} needs_sign_in"]


def test_the_node_commands_are_at_the_top(calls, monkeypatch, tmp_path, capsys):
    """James's comments on the CLI page (thread 2255 [3372]): no `node` group, since a machine generally
    has one node: `init`, `run`, `status`, `restart`, `list`, `agents`, and `--node` names another."""
    from messageboard import launchd

    monkeypatch.setattr(config, "CONFIG_PATH", tmp_path / "agent.toml")
    installed = []
    monkeypatch.setattr(launchd, "install", lambda **k: installed.append(k))
    monkeypatch.setattr(cli.sys, "platform", "darwin")
    cli.main(["init", "--node", "render-2", "--server", "https://core.example", "--token", "t", "--root", str(tmp_path)])
    assert calls[-1][0] == "cmd_agent" and calls[-1][1].action == "init"          # agent.toml, as before
    assert installed and installed[0]["agent"] and not installed[0]["server"]       # and its background service
    with pytest.raises(SystemExit, match="letters, digits, - and _"):
        cli.main(["init", "--node", "M4 Max", "--no-service"])
    cli.main(["run", "--once", "--takeover"])
    assert calls[-1][0] == "cmd_agent" and calls[-1][1].action == "run" and calls[-1][1].once
    cli.main(["agents", "list"])
    assert calls[-1][0] == "cmd_wake" and calls[-1][1].action == "list"
    cli.main(["status", "--node", "nixos"])
    assert calls[-1][0] == "cmd_status" and calls[-1][1].node == "nixos"
    # the old names still work, and `node setup` still only writes agent.toml
    installed.clear()
    cli.main(["node", "setup", "--force"])
    cli.main(["agent", "init", "--force"])
    assert [c[1].action for c in calls[-2:]] == ["init", "init"] and not installed
    cli.main(["node", "run", "--once"])
    assert calls[-1][1].action == "run" and calls[-1][1].once


def test_run_and_restart_refuse_another_node_for_now(monkeypatch):
    monkeypatch.setattr(config, "load", lambda *a, **k: types.SimpleNamespace(name="mac"))
    for argv in (["run", "--node", "nixos"], ["restart", "--node", "nixos"]):
        with pytest.raises(SystemExit, match="this machine's node is mac"):
            cli.main(argv)


def test_folders_are_watched_with_push_so_sync_can_match_core(monkeypatch):
    """James, thread 2255 [3395]: `pointman sync add|list|remove` became `push --watch`, `--watching` and
    `--unwatch`, so `sync` can mean "make this node match core". The old names keep working."""
    got = []
    monkeypatch.setattr(cli, "cmd_sync", got.append)
    cli.main(["push", "renders", "--watch", "--channel", "#scene", "--title", "Renders", "--existing"])
    cli.main(["push", "--watching"])
    cli.main(["push", "--unwatch", "3"])
    cli.main(["sync", "add", "renders", "--thread", "5"])
    cli.main(["sync", "list"])
    cli.main(["sync", "remove", "3"])
    a = got[0]
    assert (a.action, a.target, a.channel, a.title, a.existing) == ("add", "renders", "#scene", "Renders", True)
    assert [g.action for g in got[1:]] == ["list", "remove", "add", "list", "remove"]
    assert got[2].target == "3" and (got[3].target, got[3].thread) == ("renders", 5) and got[5].target == "3"
    with pytest.raises(SystemExit, match="one at a time"):
        cli.main(["push", "a", "b", "--watch"])
    with pytest.raises(SystemExit, match="being built"):
        cli.main(["sync"])


def test_allow_is_the_rust_nodes_own(tmp_path, monkeypatch):
    """James, thread 4555 [4708]: `pointman allow …` runs the Rust node's `allow` (devices, terminals,
    questions, folders) under its own name, so nobody types `pointman-node`; an agent's run asks first."""
    import os
    import shutil

    from messageboard import cli
    from messageboard.agent import node_update, wake

    monkeypatch.setattr(node_update, "tool_bin_dir", lambda: tmp_path)
    monkeypatch.setattr(shutil, "which", lambda name: None)
    ran = []
    monkeypatch.setattr(os, "execv", lambda path, argv: ran.append((path, argv)))
    with pytest.raises(SystemExit, match="the node isn't installed here yet: pointman upgrade installs it"):
        cli.main(["allow", "--device", "293E-AAAA-BBBB-CCCC"])
    (tmp_path / "pointman-node").write_text("#!/bin/sh\n")
    cli.main(["allow", "--device", "293E-AAAA-BBBB-CCCC"])
    cli.main(["allow", "--help"])                        # its help is the Rust node's, as `pointman allow`
    assert ran == [(str(tmp_path / "pointman-node"), ["pointman", "allow", "--device", "293E-AAAA-BBBB-CCCC"]),
                   (str(tmp_path / "pointman-node"), ["pointman", "allow", "--help"])]
    assert not any(t.startswith(("Bash(pointman allow", "Bash(pointman-node")) for t in wake.session_tools([]))
