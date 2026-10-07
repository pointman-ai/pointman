"""The board's MCP server is `pointman` on each machine too (MB-115, stage 3): the node moves Claude Code's
and Codex's `message-board` entries to `pointman`, keeping each entry's command, arguments and environment;
the channel's once no shell loads it by its old name; and every saved `mcp__message-board…` permission gets
its `mcp__pointman…` twin. All on files in tmp_path, through a fake `claude mcp`."""

import json
import subprocess

from messageboard.agent import mcp_rename

BOARD = {"type": "stdio", "command": "/u/bin/pointman", "args": ["mcp"], "env": {"MB_BOARD_TOKEN": "t", "MB_BOARD_URL": "u"}}
CHANNEL = {"type": "stdio", "command": "/u/bin/pointman", "args": ["channel"]}


class FakeClaude:
    """`claude mcp add-json|remove`, on the ~/.claude.json it's given."""

    def __init__(self, path):
        self.path, self.calls = path, []

    def __call__(self, argv, timeout=None, cwd=None, **kw):
        self.calls.append(argv[1:3])
        d = json.loads(self.path.read_text())
        scope = argv[argv.index("-s") + 1]
        servers = d.setdefault("mcpServers", {}) if scope == "user" else \
            d["projects"].setdefault(str(cwd), {}).setdefault("mcpServers", {})
        if argv[2] == "add-json":
            servers[argv[3]] = json.loads(argv[4])
        else:
            servers.pop(argv[3])
        self.path.write_text(json.dumps(d))
        return subprocess.CompletedProcess(argv, 0, "", "")


def home_with(tmp_path, zshrc="alias c='claude --dangerously-load-development-channels server:message-board-channel'\n"):
    project = tmp_path / "proj"
    (project / ".claude").mkdir(parents=True)
    (project / ".claude/settings.local.json").write_text(json.dumps({"permissions": {
        "allow": ["mcp__message-board__post_message", "Bash(git status)", "mcp__message-board"],
        "deny": ["mcp__message-board__revoke_secret"]}}))
    (tmp_path / ".claude").mkdir()
    (tmp_path / ".claude/settings.json").write_text(json.dumps({"permissions": {
        "allow": ["mcp__message-board-channel__reply", "mcp__message-boardx__y", "mcp__pointman__whoami",
                  "mcp__message-board__whoami"]}, "model": "opus"}))
    (tmp_path / ".zshrc").write_text(zshrc)
    claude_json = tmp_path / ".claude.json"
    claude_json.write_text(json.dumps({
        "mcpServers": {"message-board": BOARD, "message-board-channel": CHANNEL, "linear": {"type": "http", "url": "x"}},
        "projects": {str(project): {"mcpServers": {"message-board": BOARD}}, "/gone": {"mcpServers": {"message-board": BOARD}}}}))
    (tmp_path / ".codex").mkdir()
    (tmp_path / ".codex/config.toml").write_text('model = "o3"\n\n[mcp_servers.message-board]\ncommand = "/u/bin/pointman"\n'
                                                 'args = ["mcp"]\n\n[mcp_servers.message-board.env]\nMB_BOARD_TOKEN = "t"\n')
    return claude_json, project


def test_entries_and_permissions_move_to_pointman(tmp_path, monkeypatch):
    said = []
    monkeypatch.setattr(mcp_rename.log, "warning", lambda msg, *a: said.append(msg % a))
    claude_json, project = home_with(tmp_path)
    claude = FakeClaude(claude_json)
    done = mcp_rename.migrate(run=claude, claude="/c/claude", home=tmp_path)
    d = json.loads(claude_json.read_text())
    # entries: same command, arguments and environment, under the new name; the old ones gone
    assert d["mcpServers"]["pointman"] == BOARD and "message-board" not in d["mcpServers"]
    assert d["projects"][str(project)]["mcpServers"] == {"pointman": BOARD}
    assert d["projects"]["/gone"]["mcpServers"] == {"message-board": BOARD}          # no such folder: left
    # the channel stays while ~/.zshrc loads it by its old name, and the node says what to change
    assert d["mcpServers"]["message-board-channel"] == CHANNEL and "pointman-channel" not in d["mcpServers"]
    assert any("~/.zshrc still load the channel as server:message-board-channel" in x for x in said)
    # Codex's too, with its environment
    import tomllib

    codex = tomllib.loads((tmp_path / ".codex/config.toml").read_text())
    assert codex["model"] == "o3" and list(codex["mcp_servers"]) == ["pointman"]
    assert codex["mcp_servers"]["pointman"]["env"] == {"MB_BOARD_TOKEN": "t"}
    # permissions: each old rule gets its twin beside it, nothing else changes
    local = json.loads((project / ".claude/settings.local.json").read_text())["permissions"]
    assert local["allow"] == ["mcp__message-board__post_message", "mcp__pointman__post_message", "Bash(git status)",
                              "mcp__message-board", "mcp__pointman"]
    assert local["deny"] == ["mcp__message-board__revoke_secret", "mcp__pointman__revoke_secret"]
    user = json.loads((tmp_path / ".claude/settings.json").read_text())
    assert user["model"] == "opus" and user["permissions"]["allow"] == [
        "mcp__message-board-channel__reply", "mcp__pointman-channel__reply", "mcp__message-boardx__y",
        "mcp__pointman__whoami", "mcp__message-board__whoami"]                  # its twin was there already
    assert len(done) == 5
    # a second start changes nothing
    assert mcp_rename.migrate(run=claude, claude="/c/claude", home=tmp_path) == []


def test_the_channel_moves_once_no_shell_names_it(tmp_path):
    claude_json, _ = home_with(tmp_path, zshrc="alias c='claude --dangerously-load-development-channels "
                                                "server:pointman-channel'\n")
    claude = FakeClaude(claude_json)
    mcp_rename.migrate(run=claude, claude="/c/claude", home=tmp_path)
    servers = json.loads(claude_json.read_text())["mcpServers"]
    assert "message-board-channel" not in servers
    assert servers["pointman-channel"] == {**CHANNEL, "args": ["channel", "--name", "pointman-channel"]}


def test_a_new_name_already_there_is_kept(tmp_path):
    claude_json, _ = home_with(tmp_path)
    d = json.loads(claude_json.read_text())
    d["mcpServers"]["pointman"] = {**BOARD, "env": {"MB_BOARD_TOKEN": "newer"}}
    claude_json.write_text(json.dumps(d))
    claude = FakeClaude(claude_json)
    mcp_rename.migrate(run=claude, claude="/c/claude", home=tmp_path)
    servers = json.loads(claude_json.read_text())["mcpServers"]
    assert servers["pointman"]["env"]["MB_BOARD_TOKEN"] == "newer" and "message-board" not in servers
    assert claude.calls.count(["mcp", "add-json"]) == 1          # only the project's: the user's was there


def test_without_claude_only_codex_and_permissions_move(tmp_path):
    claude_json, _ = home_with(tmp_path)
    before = claude_json.read_text()
    done = mcp_rename.migrate(run=FakeClaude(claude_json), claude=None, home=tmp_path)
    assert claude_json.read_text() == before
    assert any(x.startswith("codex user message-board") for x in done)
