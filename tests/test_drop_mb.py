"""Dropping `mb` (James, thread 2318 [3240]): the node moves every MCP entry that runs `mb` (or `dailies`)
to the Python `pointman`, through Claude Code's own `claude mcp`, keeping its name, scope, arguments
and environment; Codex's too. What it writes for others to run says pointman."""

import json
import subprocess

from messageboard.agent import cli_path, drop_mb, mcp_move, wake


def test_entries_that_run_mb_move_to_pointman(tmp_path, monkeypatch):
    project = tmp_path / "proj"
    project.mkdir()
    claude_json = tmp_path / ".claude.json"
    claude_json.write_text(json.dumps({
        "mcpServers": {
            "message-board": {"type": "stdio", "command": "/Users/x/.local/bin/mb", "args": ["mcp"],
                              "env": {"MB_BOARD_TOKEN": "t"}},
            "message-board-channel": {"type": "stdio", "command": "mb", "args": ["channel"]},
            "linear": {"type": "http", "url": "https://mcp.linear.app"}},
        "projects": {str(project): {"mcpServers": {
            "spacesheep": {"type": "stdio", "command": "/opt/x/dailies", "args": ["mcp", "--server", "spacesheep"]}}},
                     "/gone": {"mcpServers": {"old": {"command": "mb", "args": ["mcp"]}}}}}))
    codex = tmp_path / "config.toml"
    codex.write_text('[mcp_servers.message-board]\ncommand = "mb"\nargs = ["mcp"]\n')
    monkeypatch.setattr(cli_path, "pointman", lambda: "/u/tools/message-board/bin/pointman")
    found = drop_mb.old_entries(claude_json, codex)
    assert sorted((e["client"], e["scope"], e["name"]) for e in found) == [
        ("claude", "local", "spacesheep"), ("claude", "user", "message-board"),
        ("claude", "user", "message-board-channel"), ("codex", "user", "message-board")]
    ran = []

    def run(argv, **kw):
        ran.append((argv, str(kw.get("cwd"))))
        return subprocess.CompletedProcess(argv, 0, "", "")
    moved = drop_mb.migrate(run=run, claude="/c/claude", claude_json=claude_json, codex_toml=codex)
    assert len(moved) == 4
    adds = {a[3]: (json.loads(a[4]), a[6], cwd) for a, cwd in ran if a[1:3] == ["mcp", "add-json"]}
    board, scope, _ = adds["message-board"]
    assert board == {"type": "stdio", "command": "/u/tools/message-board/bin/pointman", "args": ["mcp"],
                     "env": {"MB_BOARD_TOKEN": "t"}} and scope == "user"
    sheep, scope, cwd = adds["spacesheep"]
    assert sheep["args"] == ["mcp", "--server", "spacesheep"] and scope == "local" and cwd == str(project)
    assert "/u/tools/message-board/bin/pointman" in codex.read_text() and 'command = "mb"' not in codex.read_text()
    # nothing left to move: a second start does nothing
    claude_json.write_text(json.dumps({"mcpServers": {"message-board": {"command": "/u/pointman", "args": ["mcp"]}}}))
    assert drop_mb.migrate(run=run, claude="/c/claude", claude_json=claude_json, codex_toml=tmp_path / "none") == []


def test_what_the_node_writes_runs_pointman(monkeypatch, tmp_path):
    fake = tmp_path / "bin"
    fake.mkdir()
    (fake / "python").write_text("")
    (fake / "pointman").write_text("")
    monkeypatch.setattr(cli_path.sys, "executable", str(fake / "python"))
    assert cli_path.pointman() == str(fake / "pointman")
    assert wake.mb_command() == str(fake / "pointman") and mcp_move.mb_command() == str(fake / "pointman")
    assert cli_path.is_old("/x/.local/bin/mb") and cli_path.is_old("dailies") and not cli_path.is_old("/x/pointman")
