"""claude.ai connectors in agents' runs (James, thread 1018 [4229]): runs no longer use --strict-mcp-config,
which drops every connector. Settings keep a run to its own servers by name, and let in by URL only the
connectors it was granted, denying the rest by name, as tested on the Mac (thread 1018 [4233])."""

import json
import subprocess

from messageboard.agent import connectors, wake

LIST = """Checking MCP server health…

claude.ai Claude Docs: https://docs.example/mcp - ✓ Connected
claude.ai Google Drive: https://drive.example/mcp - ✓ Connected
spacesheep: https://spacesheep.example/mcp (HTTP) - ✓ Connected
pointman: /u/bin/pointman mcp - ✓ Connected
"""


def test_the_account_connectors_come_from_claude_mcp_list():
    assert connectors.read_list(LIST) == ["claude.ai Claude Docs", "claude.ai Google Drive"]
    calls = []

    def run(argv, *, timeout=None, cwd=None):
        calls.append(argv)
        return subprocess.CompletedProcess(argv, 0, LIST, "")
    connectors.forget()
    clock = [1000.0]
    assert connectors.listed("/c/claude", run=run, now=lambda: clock[0]) == ["claude.ai Claude Docs", "claude.ai Google Drive"]
    clock[0] += 60
    connectors.listed("/c/claude", run=run, now=lambda: clock[0])
    assert calls == [["/c/claude", "mcp", "list"]]                       # kept a while: it checks every server
    clock[0] += connectors.REFRESH
    connectors.listed("/c/claude", run=run, now=lambda: clock[0])
    assert len(calls) == 2
    connectors.forget()


def test_a_run_keeps_to_its_servers_and_gets_only_its_granted_connectors():
    own, machine = ["pointman", "figma"], ["pointman", "pointman-channel", "spacesheep", "figma"]
    account = ["claude.ai Claude Docs", "claude.ai Google Drive"]
    # nothing granted: its servers by name, which lets in no connector at all
    assert connectors.run_settings(own, ["figma"], account, machine) == {
        "allowedMcpServers": [{"serverName": "pointman"}, {"serverName": "figma"}]}
    # Drive granted: remote servers by URL (the only way connectors match), the rest denied by name
    got = connectors.run_settings(own, ["figma", "claude.ai Google Drive"], account, machine)
    assert got["allowedMcpServers"][-1] == {"serverUrl": "https://*"}
    assert got["deniedMcpServers"] == [{"serverName": "claude.ai Claude Docs"}, {"serverName": "pointman-channel"},
                                       {"serverName": "spacesheep"}]
    # the run's own remote servers stay in by their URLs, an http://localhost one too
    got = connectors.run_settings(own, ["claude.ai Google Drive"], account, machine,
                                  ["http://localhost:9000/mcp", "https://mcp.linear.app/mcp"])
    assert got["allowedMcpServers"][-2:] == [{"serverUrl": "https://*"}, {"serverUrl": "http://localhost:9000/mcp"}]
    # the account's list unknown: no connector gets in rather than all of them
    assert connectors.run_settings(own, ["claude.ai Google Drive"], None, machine) == {
        "allowedMcpServers": [{"serverName": "pointman"}, {"serverName": "figma"}]}


def test_a_woken_run_has_no_strict_flag_and_settings_instead(tmp_path, monkeypatch):
    folder = tmp_path / "scene"
    folder.mkdir()
    (folder / ".mcp.json").write_text(json.dumps({"mcpServers": {"blender": {"command": "b"}}}))
    claude_json = tmp_path / ".claude.json"
    claude_json.write_text(json.dumps({"mcpServers": {"pointman": {"command": "p"}, "spacesheep": {"url": "https://s"}},
                                       "projects": {str(folder): {"mcpServers": {"figma": {"command": "f"}}}}}))
    monkeypatch.setattr(wake, "_read_claude_json", lambda _=None: json.loads(claude_json.read_text()))
    mcp = tmp_path / "scene.json"
    mcp.write_text(json.dumps({"mcpServers": {"pointman": {}, "blender": {}}}))
    agent = type("A", (), {"dir": folder})()
    monkeypatch.setattr(connectors, "listed", lambda claude, **k: ["claude.ai Google Drive", "claude.ai Claude Docs"])
    flags = wake.run_mcp_flags(agent, mcp, ["claude.ai Google Drive"], "/c/claude")
    assert flags[:2] == ["--mcp-config", str(mcp)] and flags[2] == "--settings"
    settings = json.loads(flags[3])
    assert settings["allowedMcpServers"] == [{"serverName": "pointman"}, {"serverName": "blender"},
                                             {"serverUrl": "https://*"}]
    assert settings["deniedMcpServers"] == [{"serverName": "claude.ai Claude Docs"}, {"serverName": "spacesheep"},
                                            {"serverName": "figma"}]
    # with no connector granted, `claude mcp list` isn't run at all
    monkeypatch.setattr(connectors, "listed", lambda *a, **k: (_ for _ in ()).throw(AssertionError("listed")))
    assert json.loads(wake.run_mcp_flags(agent, mcp, [], "/c/claude")[3]) == {
        "allowedMcpServers": [{"serverName": "pointman"}, {"serverName": "blender"}]}


def test_a_run_on_another_account_hears_why_its_connector_is_missing():
    granted = ["figma", "claude.ai Google Drive"]
    assert connectors.off_note(granted, {}) == ""                                  # this machine's own login
    note = connectors.off_note(granted, {"CLAUDE_CODE_OAUTH_TOKEN": "x"})
    assert "Google Drive isn't in this run" in note and "don't ask anyone to set it up" in note
    assert connectors.off_note(["figma"], {"CLAUDE_CODE_OAUTH_TOKEN": "x"}) == ""   # no connector granted
