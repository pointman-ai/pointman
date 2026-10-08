"""Node health (thread 2255): the parts a node reports (itself, the agent CLIs, its extensions and what
they report under themselves, the MCP servers its agents use) and the fixes it runs when asked."""

import json
import subprocess
import threading
import types
from pathlib import Path

import pytest

from messageboard.agent import health
from messageboard.agent.health import FixError, Health, Registry
from messageboard.extensions.host import ExtensionError, ExtensionHost

from .oauth_upstream import Upstream
from .test_mcp_extension import Vault, make_extension, sign_in

LATEST = {"https://registry.npmjs.org/@google/gemini-cli/latest": {"version": "0.62.0"},
          "https://formulae.brew.sh/api/cask/claude-code@latest.json": {"version": "2.1.289"},
          "https://formulae.brew.sh/api/cask/codex.json": {"version": "0.154.0,abc"},
          "https://registry.npmjs.org/@modelcontextprotocol/server-github/latest": {"version": "0.7.0"},
          "https://pypi.org/pypi/mcp-server-time/json": {"info": {"version": "2.0.1"}}}


def done(argv, out="", code=0):
    return subprocess.CompletedProcess(argv, code, stdout=out, stderr="")


class Machine:
    """A stand-in for the commands the node runs: the CLIs, `claude mcp get`, brew."""

    def __init__(self, tmp: Path):
        self.calls: list[list[str]] = []
        self.versions = {"claude": "2.1.284 (Claude Code)", "codex": "codex-cli 0.154.0"}
        self.status = {"github": "✔ Connected", "notion": "! Needs authentication",
                       "spark": "✗ Failed to connect"}
        self.logged_in = True
        self.codex_mcp: list[dict] = []          # what `codex mcp list --json` says
        self.claude_mcp: list[list[str]] = []    # `claude mcp remove` and `add-json`, in order
        self.add_fails = False
        bin_ = tmp / "opt/homebrew"
        self.claude = self._link(bin_, "Caskroom/claude-code@latest/2.1.284/claude", "claude")
        self.codex = self._link(bin_, "Caskroom/codex/0.154.0/bin/codex", "codex")
        pkg = bin_ / "lib/node_modules/@google/gemini-cli"
        (pkg / "dist").mkdir(parents=True)
        (pkg / "package.json").write_text(json.dumps({"version": "0.3.2"}))
        (pkg / "dist/index.js").write_text("")
        self.gemini = str(bin_ / "bin/gemini")
        Path(self.gemini).symlink_to(pkg / "dist/index.js")

    def _link(self, base: Path, real: str, name: str) -> str:
        (base / real).parent.mkdir(parents=True, exist_ok=True)
        (base / real).write_text("")
        (base / "bin").mkdir(exist_ok=True)
        (base / "bin" / name).symlink_to(base / real)
        return str(base / "bin" / name)

    def __call__(self, argv, *, timeout=30, cwd=None):
        self.calls.append(list(argv))
        name = Path(argv[0]).name
        if argv[1:] == ["--version"]:
            return done(argv, self.versions.get(name, ""))
        if argv[1:3] == ["auth", "status"]:
            return done(argv, json.dumps({"loggedIn": self.logged_in}))
        if argv[1:3] == ["login", "status"]:
            return done(argv, "Logged in", 0)
        if argv[1:3] == ["mcp", "get"]:
            return done(argv, f"{argv[3]}:\n  Scope: User config\n  Status: {self.status[argv[3]]}\n  Type: http\n")
        if name == "claude" and argv[1:] == ["mcp", "list"]:          # the claude.ai connectors (connectors.py)
            return done(argv, "".join(f"{c}: https://x/mcp - {'✓ Connected' if ok else '! Needs authentication'}\n"
                                      for c, ok in getattr(self, "connectors", {}).items()))
        if name == "codex" and argv[1:] == ["mcp", "list", "--json"]:
            return done(argv, json.dumps(self.codex_mcp))
        if name == "claude" and argv[1:3] in (["mcp", "remove"], ["mcp", "add-json"]):
            self.claude_mcp.append([*argv[2:], str(cwd)])
            failed = self.add_fails and argv[2] == "add-json" and "0.7.0" in argv[4]
            return done(argv, "no" if failed else "", 1 if failed else 0)
        if argv[1:3] == ["upgrade", "--cask"]:
            self.versions["claude"] = "2.1.289 (Claude Code)"
            return done(argv)
        if name in ("launchctl", "systemctl") and ("kickstart" in argv or "restart" in argv):   # the Rust node's
            return done(argv)
        raise AssertionError(f"unexpected command {argv}")


class FakeHost:
    def __init__(self, ext_id, *, state="running", error=None, parts=None, kinds=()):
        self.id, self.state, self.error = ext_id, state, error
        self.parts, self.kinds, self.asked = parts, kinds, []
        self.manifest = types.SimpleNamespace(extension=types.SimpleNamespace(version="0.3.0", name=ext_id.title()),
                                              command=lambda k: k in self.kinds)

    def call(self, method, params, **kw):
        self.asked.append((method, params))
        if method == "health.check":
            if self.parts is None:
                raise ExtensionError(f"{self.id}: no method health.check")
            return self.parts
        if method == "health.fix":
            return {"message": f"swapped {params['part']}", "url": "https://example.com/login"}
        raise AssertionError(method)


class Board:
    def __init__(self):
        self.reports, self.finished, self.updates = [], [], []

    def report_health(self, machine, parts):
        self.reports.append((machine, parts))
        return dict(getattr(self, "reply", {}))

    def update_request(self, rid, **fields):
        self.updates.append(fields)

    def finish(self, req, status, message, result=None):
        self.finished.append((status, message, result))


@pytest.fixture
def node(tmp_path, monkeypatch):
    m = Machine(tmp_path)
    monkeypatch.setattr(health, "find_claude", lambda: m.claude)
    monkeypatch.setattr(health, "find_cli", lambda name: {"codex": m.codex, "gemini": m.gemini,
                                                          "brew": "/opt/homebrew/bin/brew"}.get(name, ""))
    monkeypatch.setattr(health, "upkeep_allowed", lambda: ["update", "restart"])
    monkeypatch.setattr(health, "node_commit", lambda: "a" * 40)
    monkeypatch.setattr(health, "wanted", lambda cfg, state_dir: list(cfg.extensions))
    from messageboard.agent import wake
    monkeypatch.setattr(wake, "NODE_SOCKET", tmp_path / "node.sock")      # no Rust node here
    project = tmp_path / "spark"
    project.mkdir()
    (project / ".mcp.json").write_text(json.dumps({"mcpServers": {
        "spark": {"type": "http", "url": "https://spark.example/mcp"},
        "message-board": {"command": "/x/mb", "args": ["mcp"]}}}))
    claude_json = tmp_path / ".claude.json"
    claude_json.write_text(json.dumps({
        "mcpServers": {"github": {"command": "npx", "args": ["-y", "@modelcontextprotocol/server-github@0.6.2"]},
                       "message-board": {"command": "/Users/x/.local/bin/mb", "args": ["mcp"]},
                       "message-board-channel": {"command": "/Users/x/.local/bin/mb", "args": ["channel"]}},
        "projects": {str(project.resolve()): {"mcpServers": {"notion": {"type": "http", "url": "https://n.example"}}}}}))
    board = Board()
    cfg = types.SimpleNamespace(name="studio", extensions=["blender", "swap", "gone"],
                                extensions_dir=str(tmp_path / "extensions"))
    ext_jobs = types.SimpleNamespace(
        hosts={"blender": FakeHost("blender", state="failed", error="exited with code 1", kinds=("blender.render",)),
               "swap": FakeHost("swap", parts=[
                   {"id": "work", "kind": "account", "state": "ok", "needs": ["auth", "rm -rf"],
                    "why": "signed out", "for": "james"},
                   {"id": "../../bad", "state": "ok"}, "nonsense"])},
        running={}, restarted=[], installed=[],
        running_in=lambda ext_id: 0)
    ext_jobs.restart = lambda ext_id: ext_jobs.restarted.append(ext_id)
    ext_jobs.install = lambda ext_id, v: ext_jobs.installed.append(ext_id) or f"{ext_id} 0.4.0 is running on studio"
    integrations = types.SimpleNamespace(hosts={}, people=lambda ext_id: [], signed=[])
    integrations.start_sign_in = lambda ext_id, person, started_by=None: (
        integrations.signed.append((ext_id, person, started_by)) or {"url": "https://sheep.example/authorize?x"})
    h = Health(cfg, board, ext_jobs=ext_jobs, integrations=integrations, state_dir=tmp_path / "state",
               folders=lambda: [project, project, tmp_path / "missing"], busy=lambda: "", restart_node=lambda: None,
               finish=board.finish, run=m, registry=Registry(LATEST.get), claude_json=claude_json,
               codex_config=tmp_path / ".codex/config.toml", gemini_settings=tmp_path / ".gemini/settings.json")
    h.machine_ = m
    h.board = board
    return h


def by_id(parts):
    return {p["id"]: p for p in parts}


def test_helpers():
    assert health.newer("2.1.10", "2.1.9") and not health.newer("2.1.9", "2.1.9") and not health.newer(None, "1")
    assert health.pinned({"command": "npx", "args": ["-y", "@a/b@1.2.0"]}) == ("npm", "@a/b", "1.2.0")
    assert health.pinned({"command": "/usr/bin/uvx", "args": ["--from", "mcp-x==0.3", "mcp-x"]}) == ("pypi", "mcp-x", "0.3")
    assert health.pinned({"command": "npx", "args": ["-y", "@a/b"]}) is None
    assert health.repinned({"command": "npx", "args": ["-y", "@a/b@1.2.0", "--x"]}, "1.3.0")["args"] == [
        "-y", "@a/b@1.3.0", "--x"]
    assert health.repinned({"command": "pipx", "args": ["run", "--from", "mcp-x==0.3", "mcp-x"]}, "0.4")["args"] == [
        "run", "--from", "mcp-x==0.4", "mcp-x"]
    assert health.read_codex("not json") == []
    assert health.read_status("x:\n  Status: ✔ Connected\n") == ("ok", [], None)
    assert health.read_status("  Status: ! Needs authentication") == ("failing", ["auth"], "Needs authentication")
    assert health.read_status("  Status: ⏸ Pending approval")[0] == "unknown"
    assert health.read_status("  Status: ✗ Failed to connect") == ("failing", [], "Failed to connect")
    assert health.ours({"command": "/a/mb", "args": ["mcp", "--server", "spacesheep"]})
    assert not health.ours({"command": "npx", "args": ["mb"]})


def test_a_check_lists_every_part_and_what_it_needs(node):
    from messageboard.agent import connectors

    connectors.forget()
    node.machine_.connectors = {"claude.ai Google Drive": True, "claude.ai Notion": False}
    parts = node.report()
    connectors.forget()
    assert node.board.reports == [("studio", parts)]
    got = by_id(parts)
    assert set(got) == {"node", "client/claude", "client/codex", "client/gemini", "extension/blender",
                        "extension/swap", "extension/swap/work", "extension/gone", "mcp/github",
                        "mcp/notion@" + health._tilde(node.folders()[0]), "mcp/spark@" + health._tilde(node.folders()[0]),
                        "mcp/claude.ai Google Drive", "mcp/claude.ai Notion"}          # the person's claude.ai connectors
    assert got["mcp/claude.ai Google Drive"]["state"] == "ok"
    assert (got["mcp/claude.ai Notion"]["needs"], got["mcp/claude.ai Notion"]["why"]) == (
        ["auth"], "connect it again on claude.ai: Settings › Connectors")
    assert set(parts[0]) == {"id", "kind", "name", "parent", "version", "latest", "state", "needs", "why", "for"}
    assert got["node"]["version"] == "a" * 40          # its commit: core compares it with its own
    claude = got["client/claude"]
    assert (claude["version"], claude["latest"], claude["needs"]) == ("2.1.284", "2.1.289", ["update"])
    assert got["client/codex"]["needs"] == []                       # a cask's version, without its build suffix
    assert (got["client/gemini"]["version"], got["client/gemini"]["needs"]) == ("0.3.2", ["update"])
    assert not any(c[0] == node.machine_.gemini for c in node.machine_.calls)   # npm's says without starting it
    assert got["extension/blender"]["state"] == "failing" and got["extension/blender"]["needs"] == ["restart"]
    assert got["extension/blender"]["why"] == "exited with code 1"
    assert got["extension/gone"]["needs"] == ["update"]
    work = got["extension/swap/work"]
    assert (work["parent"], work["kind"], work["needs"], work["for"]) == ("extension/swap", "account", ["auth"], "james")
    assert (work["name"], got["extension/blender"]["name"], got["client/claude"]["name"]) == ("Swap work", "Blender",
                                                                                             "claude")
    github = got["mcp/github"]
    assert (github["version"], github["latest"], github["needs"]) == ("0.6.2", "0.7.0", ["update"])
    assert "pinned to @modelcontextprotocol/server-github@0.6.2 in ~/.claude.json" in github["why"]
    notion = next(p for i, p in got.items() if i.startswith("mcp/notion@"))
    assert notion["needs"] == ["auth"] and "run /mcp in Claude Code in" in notion["why"]
    spark = next(p for i, p in got.items() if i.startswith("mcp/spark@"))
    assert (spark["state"], spark["why"]) == ("failing", "Failed to connect")
    # the board's own servers aren't parts: the node is, and its extensions are
    assert not any("message-board" in i for i in got)
    # a project's servers are checked from its folder, once however often it's listed
    gets = [c for c in node.machine_.calls if c[1:3] == ["mcp", "get"]]
    assert sorted(c[3] for c in gets) == ["github", "notion", "spark"]


def test_a_client_signed_out_needs_a_sign_in_on_its_machine(node):
    node.machine_.logged_in = False
    claude = by_id(node.check())["client/claude"]
    assert claude["needs"] == ["update", "auth"] and "run `claude auth login` on studio" in claude["why"]
    msg, result = node.fix("client/claude", "auth", False, {"id": 1})
    assert msg == "Sign in on studio: run `claude auth login` there" and result == {"on_machine": "studio"}


def test_updating_a_client_uses_how_it_was_installed(node):
    msg, result = node.fix("client/claude", "update", False, {"id": 1})
    assert ["/opt/homebrew/bin/brew", "upgrade", "--cask", "claude-code@latest"] in node.machine_.calls
    assert msg == "claude 2.1.284 → 2.1.289 on studio" and result == {"version": "2.1.289"}
    with pytest.raises(FixError, match="nothing running to restart"):
        node.fix("client/claude", "restart", False, {"id": 1})


def test_open_sessions_resume_on_an_updated_claude(node):
    # resident sessions keep the Claude Code they started with: the open ones go, to resume on the new one
    node.renew_sessions = lambda: 2
    msg, _ = node.fix("client/claude", "update", False, {"id": 1})
    assert msg == "claude 2.1.284 → 2.1.289 on studio; 2 open sessions put away, to resume on it"
    assert node.fix("client/claude", "restart", False, {"id": 1})[0] == (
        "2 open sessions put away on studio: the next post resumes each")
    with pytest.raises(FixError, match="nothing running to restart"):
        node.fix("client/codex", "restart", False, {"id": 1})


def test_the_machine_has_the_last_word(node, monkeypatch, tmp_path):
    monkeypatch.setattr(health, "upkeep_allowed", lambda: [])
    for pid, action in (("client/claude", "update"), ("extension/blender", "restart"), ("node", "restart")):
        with pytest.raises(FixError, match=f'add "{action}" to upkeep in'):
            node.fix(pid, action, False, {"id": 1})
    assert not any(c[1:2] == ["upgrade"] for c in node.machine_.calls)
    # a sign-in only makes a link or says where: no entry needed
    assert node.fix("client/claude", "auth", False, {"id": 1})[1] == {"on_machine": "studio"}
    with pytest.raises(FixError, match="no action"):
        node.fix("client/claude", "rm -rf /", False, {"id": 1})


def test_extension_fixes(node):
    assert node.fix("extension/blender", "restart", False, {"id": 1})[0] == "Blender restarted on studio"
    assert node.ext_jobs.restarted == ["blender"]
    assert node.fix("extension/blender", "update", False, {"id": 1})[0] == "blender 0.4.0 is running on studio"
    # an extension's own part goes to its health.fix; only an https link comes back as one
    msg, result = node.fix("extension/swap/work", "auth", False, {"id": 1})
    assert (msg, result) == ("swapped work", {"url": "https://example.com/login"})
    assert node.ext_jobs.hosts["swap"].asked[-1] == ("health.fix", {"part": "work", "action": "auth", "force": False,
                                                                     "person": None})
    with pytest.raises(FixError, match="no part"):
        node.fix("extension/swap/../x", "auth", False, {"id": 1})
    with pytest.raises(FixError, match="per person"):
        node.fix("extension/swap", "auth", False, {"id": 1})


def test_a_sign_in_through_the_node_is_only_its_persons(node):
    node.integrations.hosts["sheep"] = FakeHost("sheep")
    req = {"id": 1, "created_by": "james", "params": {"person": "ana"}}
    with pytest.raises(FixError, match="only @james can sign in as @james"):
        node.fix("extension/sheep/james", "auth", False, req)
    req["params"]["person"] = "james"
    msg, result = node.fix("extension/sheep/james", "auth", False, req)
    assert (msg, result) == ("Open the link to sign in to Sheep as @james", {"url": "https://sheep.example/authorize?x"})
    assert node.integrations.signed == [("sheep", "james", "james")]


def test_mcp_server_fixes_say_what_to_do(node):
    pid = next(p["id"] for p in node.check() if p["id"].startswith("mcp/notion@"))
    msg, result = node.fix(pid, "auth", False, {"id": 1})
    assert msg.startswith("Sign in on studio: run /mcp in Claude Code in ") and result == {"on_machine": "studio"}
    with pytest.raises(FixError, match="each session starts its own"):
        node.fix("mcp/github", "restart", False, {"id": 1})
    with pytest.raises(FixError, match="no MCP server"):
        node.fix("mcp/nope", "auth", False, {"id": 1})
    with pytest.raises(FixError, match="isn't pinned"):
        node.fix(next(p["id"] for p in node.check() if p["id"].startswith("mcp/spark@")), "update", False, {"id": 1})


def test_a_pinned_claude_server_is_moved_on_through_claude_code(node, tmp_path):
    # Claude Code rewrites ~/.claude.json from every session, so the node changes it only through `claude mcp`
    msg, result = node.fix("mcp/github", "update", False, {"id": 1})
    assert msg.startswith("github: @modelcontextprotocol/server-github 0.6.2 → 0.7.0 in ~/.claude.json")
    assert result == {"version": "0.7.0"}
    remove, add = node.machine_.claude_mcp
    assert remove[:4] == ["remove", "github", "-s", "user"]
    assert add[:2] == ["add-json", "github"] and add[3:5] == ["-s", "user"]
    assert json.loads(add[2]) == {"command": "npx", "args": ["-y", "@modelcontextprotocol/server-github@0.7.0"]}

    # Claude Code refuses the new one: the old one goes back, and the job says why
    node.machine_.claude_mcp.clear()
    node.machine_.add_fails = True
    with pytest.raises(FixError, match="add-json` failed"):
        node.fix("mcp/github", "update", False, {"id": 1})
    assert [c[0] for c in node.machine_.claude_mcp] == ["remove", "add-json", "add-json"]
    assert "0.6.2" in node.machine_.claude_mcp[-1][2]


def test_codex_and_gemini_servers_are_parts_too(node, tmp_path):
    node.machine_.codex_mcp = [
        {"name": "time", "enabled": True, "auth_status": "unsupported",
         "transport": {"type": "stdio", "command": "uvx", "args": ["mcp-server-time==1.9.0"]}},
        {"name": "linear", "enabled": True, "auth_status": "not_logged_in",
         "transport": {"type": "streamable_http", "url": "https://mcp.linear.app/mcp"}},
        {"name": "web", "enabled": True, "auth_status": "o_auth",
         "transport": {"type": "streamable_http", "url": "https://web.example/mcp"}},
        {"name": "old", "enabled": False, "disabled_reason": None, "auth_status": "unsupported",
         "transport": {"type": "stdio", "command": "old-mcp", "args": []}},
        {"name": "message-board", "enabled": True, "auth_status": "unsupported",
         "transport": {"type": "stdio", "command": "/x/mb", "args": ["mcp"]}}]
    node.codex_config.parent.mkdir()
    node.codex_config.write_text('model = "o3"\n\n# the time server\n[mcp_servers.time]\ncommand = "uvx"\n'
                                 'args = ["mcp-server-time==1.9.0"]\n')
    node.gemini_settings.parent.mkdir()
    node.gemini_settings.write_text(json.dumps({"theme": "x", "mcpServers": {
        "github": {"command": "npx", "args": ["-y", "@modelcontextprotocol/server-github@0.7.0"]}}}))
    project = node.folders()[0]
    (project / ".gemini").mkdir()
    (project / ".gemini/settings.json").write_text(json.dumps({"mcpServers": {
        "github": {"command": "npx", "args": ["-y", "@modelcontextprotocol/server-github@0.7.0"]},   # the user's
        "spark": {"command": "npx", "args": ["-y", "@modelcontextprotocol/server-github@0.6.2"]}}}))

    got = by_id(node.check())
    here = "@" + health._tilde(project)
    assert {i for i in got if i.startswith(("mcp/codex/", "mcp/gemini/"))} == {
        "mcp/codex/time", "mcp/codex/linear", "mcp/codex/web", "mcp/codex/old", "mcp/gemini/github",
        "mcp/gemini/spark" + here}
    time_ = got["mcp/codex/time"]
    assert (time_["name"], time_["state"], time_["version"], time_["latest"], time_["needs"]) == (
        "time (Codex)", "unknown", "1.9.0", "2.0.1", ["update"])
    assert "pinned to mcp-server-time@1.9.0 in" in time_["why"]
    linear = got["mcp/codex/linear"]
    assert (linear["state"], linear["needs"]) == ("failing", ["auth"]) and "`codex mcp login linear`" in linear["why"]
    assert got["mcp/codex/web"]["state"] == "ok" and got["mcp/codex/old"]["state"] == "stopped"
    assert got["mcp/gemini/github"]["needs"] == [] and got["mcp/gemini/spark" + here]["needs"] == ["update"]

    assert node.fix("mcp/codex/linear", "auth", False, {"id": 1}) == (
        "Sign in on studio: run `codex mcp login linear`", {"on_machine": "studio"})
    assert node.fix("mcp/gemini/spark" + here, "auth", False, {"id": 1})[0].startswith(
        "Sign in on studio: run /mcp auth spark in Gemini CLI in ")

    # an update changes only the version, where the client keeps it
    msg, _ = node.fix("mcp/codex/time", "update", False, {"id": 1})
    assert msg.startswith("time: mcp-server-time 1.9.0 → 2.0.1 in ")
    assert node.codex_config.read_text() == ('model = "o3"\n\n# the time server\n[mcp_servers.time]\n'
                                             'command = "uvx"\nargs = ["mcp-server-time==2.0.1"]\n')
    node.fix("mcp/gemini/spark" + here, "update", False, {"id": 1})
    saved = json.loads((project / ".gemini/settings.json").read_text())["mcpServers"]
    assert saved["spark"]["args"] == ["-y", "@modelcontextprotocol/server-github@0.7.0"] and saved["github"]
    assert node.fix("mcp/gemini/spark" + here, "update", False, {"id": 1})[0].startswith("spark stays at")
    assert not node.machine_.claude_mcp                     # Claude Code's config untouched

    # a server Codex lists from somewhere else isn't edited blind
    node.codex_config.write_text("")
    node.machine_.codex_mcp[0]["transport"]["args"] = ["mcp-server-time==1.9.0"]
    with pytest.raises(FixError, match="change its version by hand"):
        node.fix("mcp/codex/time", "update", False, {"id": 1})


def test_restarting_the_node_waits_until_its_idle(node, monkeypatch):
    monkeypatch.delenv("INVOCATION_ID", raising=False)
    monkeypatch.setenv("XPC_SERVICE_NAME", "0")
    with pytest.raises(FixError, match="isn't run by launchd or systemd"):
        node.fix("node", "restart", False, {"id": 1})
    monkeypatch.setenv("XPC_SERVICE_NAME", "ai.aurelio.messageboard.agent")
    busy = ["2 agent runs", ""]
    node.busy = lambda: busy.pop(0)
    restarted = threading.Event()
    node.restart_node = restarted.set
    monkeypatch.setattr(health.time, "sleep", lambda s: None)
    node._handle({"id": 7, "kind": "health.fix", "params": {"part": "node", "action": "restart"}})
    assert node.board.updates == [{"message": "waiting for 2 agent runs to finish"}]
    assert node.board.finished == [("done", "studio's node is restarting", None)] and restarted.is_set()
    assert not node.now.is_set()                 # no report from a node on its way out


def test_a_fix_job_reports_after(node):
    node._handle({"id": 8, "kind": "health.fix", "params": {"part": "client/claude", "action": "nope"}})
    assert node.board.finished[-1][0] == "failed" and node.now.is_set()
    node._handle({"id": 9, "kind": "health.check", "params": {}})
    status, message, result = node.board.finished[-1]
    assert status == "done" and message.endswith("parts on studio need something") and result["parts"]


def test_an_mcp_extension_says_whose_sign_in_has_lapsed(tmp_path):
    with Upstream() as upstream:
        vault = Vault()
        host = ExtensionHost(make_extension(tmp_path, upstream.url), node="studio", machine="studio",
                             state_dir=tmp_path / "state", env={"MB_MCP_RELOAD_SECONDS": "0"},
                             methods={"oauth.load": vault.load, "oauth.save": vault.save})
        host.start()
        try:
            assert host.wait_ready()
            sign_in(host, "james")
            sign_in(host, "ana")
            got = {p["id"]: p for p in host.call("health.check", {"people": ["james", "ana", "lee"]}, timeout=120)}
            assert (got["james"]["state"], got["james"]["needs"], got["james"]["for"]) == ("ok", [], "james")
            assert got["lee"]["needs"] == ["auth"]                  # never signed in here, or taken out
            # ana's tokens can't be refreshed any more: she needs to sign in again
            upstream.expire_all()
            upstream.refresh.clear()
            vault.items["ana"]["expires_at"] = 1.0
            got = {p["id"]: p for p in host.call("health.check", {"people": ["ana"]}, timeout=120)}
            assert got["ana"]["needs"] == ["auth"] and got["ana"]["state"] == "failing", got
        finally:
            host.stop()


def test_the_node_remembers_whose_sign_ins_it_used(tmp_path):
    from messageboard.agent.integrations import McpIntegrations
    cfg = types.SimpleNamespace(name="studio", extensions=[], extensions_dir=str(tmp_path), docs_repo=None)
    tokens = {"james": None}
    client = types.SimpleNamespace(server="https://board.example", oauth_tokens=lambda e, p, m: tokens.get(p))
    mi = McpIntegrations(cfg, tmp_path, client, key=lambda: object())
    assert mi._load("sheep", {"person": "james"}) == {"data": None} and mi.people("sheep") == []
    mi._seen("sheep", "james")
    mi._seen("sheep", "ana")
    mi._seen("sheep", "james")
    assert mi.people("sheep") == ["ana", "james"] and mi.people("other") == []


def test_only_the_node_can_tell_its_behind_core(tmp_path):
    """MB-98: core knows only its own commit, so it read a newer node as outdated. The node asks its checkout."""
    import subprocess

    def git(*args):
        return subprocess.run(["git", "-C", str(tmp_path), *args], check=True, capture_output=True,
                              text=True).stdout.strip()
    git("init", "-q")
    shas = []
    for n in range(3):
        git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", f"c{n}")
        shas.append(git("rev-parse", "HEAD"))
    old, mine, newer = shas
    git("checkout", "-q", "--detach", mine)
    assert health.behind(old, mine, str(tmp_path)) is False          # core is older: the node is ahead
    assert health.behind(mine, mine, str(tmp_path)) is False         # level
    assert health.behind(newer, mine, str(tmp_path)) is True         # core has moved on
    assert health.behind("f" * 40, mine, str(tmp_path)) is True      # a commit this checkout has never seen
    assert health.behind(newer, mine, None) is None and health.behind("--help", mine, str(tmp_path)) is None


def test_core_says_its_commit_and_the_node_judges_itself_at_once(node, monkeypatch):
    core = "b" * 40
    node.board.report_health = lambda machine, parts: node.board.reports.append(parts) or {"commit": core}
    monkeypatch.setattr(health, "behind", lambda core, mine, checkout: True)
    node.report()
    # the first report knew nothing of core's commit; the answer told it, so it reported again straight away
    first, again = (by_id(r)["node"] for r in node.board.reports)
    assert first["needs"] == [] and first["latest"] is None
    assert again["latest"] == core and again["needs"] == ["update"] and "doesn't have" in again["why"]
    node.report()                                  # the same commit: one report, already judged
    assert len(node.board.reports) == 3 and by_id(node.board.reports[2])["node"]["needs"] == ["update"]
    monkeypatch.setattr(health, "behind", lambda core, mine, checkout: False)
    node.report()
    assert by_id(node.board.reports[3])["node"]["needs"] == [] and by_id(node.board.reports[3])["node"]["latest"] is None


def test_an_oauth_server_moves_behind_the_node_to_sign_in_from_the_apps(node, tmp_path, monkeypatch):
    """MB-49: Claude Code signs its own servers in on the machine (the browser comes back to localhost),
    so a phone can't. Moved behind the node, the server is an `mcp` extension of its own and the
    client's entry says `mb mcp --server`; the person signs in from the link, and it can be put back."""
    from messageboard.agent import extensions, mcp_move
    from messageboard.extensions.host import find
    from messageboard.extensions.manifest import load

    allow = tmp_path / "node-allow.toml"
    monkeypatch.setenv("MB_NODE_ALLOW", str(allow))
    monkeypatch.setattr(mcp_move, "mb_command", lambda: "/Users/x/.local/bin/mb")
    restarted = []
    node.integrations.restart = restarted.append
    project = node.folders()[0]
    notion = next(p["id"] for p in node.check() if p["id"].startswith("mcp/notion@"))
    req = {"id": 1, "created_by": "james", "params": {"person": "james"}}

    # the machine hasn't said so: sign in there, as before
    assert node.fix(notion, "auth", False, req)[1] == {"on_machine": "studio"}
    assert not node.machine_.claude_mcp
    allow.write_text("extensions = []\nmcp_through_node = true\n")

    msg, result = node.fix(notion, "auth", False, req)
    assert result == {"url": "https://sheep.example/authorize?x"}
    assert msg.startswith("notion runs through studio's node now") and "`pointman node remove mcp_notion`" in msg
    assert restarted == ["mcp_notion"] and node.integrations.signed == [("mcp_notion", "james", "james")]
    m = load(find(tmp_path / "extensions", "mcp_notion"))        # a manifest with only the URL
    assert (m.extension.id, m.mcp.url, m.run.command) == ("mcp_notion", "https://n.example",
                                                          ["python", "-m", "pointman_moved_mcp"])
    assert "mcp_notion" in extensions.allowed() and "mcp_notion" in extensions.wanted(node.cfg, node.state_dir)
    remove, add = node.machine_.claude_mcp                       # through Claude Code, in the folder's scope
    assert remove == ["remove", "notion", "-s", "local", str(project)]
    assert add[:2] == ["add-json", "notion"] and add[3:] == ["-s", "local", str(project)]
    assert json.loads(add[2]) == {"command": "/Users/x/.local/bin/mb", "args": ["mcp", "--server", "mcp_notion"]}

    # put back as it was, and off
    node.machine_.claude_mcp.clear()
    back = mcp_move.put_back("mcp_notion", state_dir=node.state_dir, run=node.machine_, claude=node.machine_.claude)
    assert back == "notion is back in ~/.claude.json as it was"
    assert json.loads(node.machine_.claude_mcp[1][2]) == {"type": "http", "url": "https://n.example"}
    assert "mcp_notion" not in extensions.wanted(node.cfg, node.state_dir)
    assert mcp_move.put_back("mcp_notion", state_dir=node.state_dir, run=node.machine_, claude="claude") is None

    # only Streamable HTTP: the node's client doesn't speak the older SSE
    assert mcp_move.movable({"type": "http", "url": "https://n.example"}) and mcp_move.movable({"httpUrl": "https://x"})
    assert not mcp_move.movable({"type": "sse", "url": "https://n.example"}) and not mcp_move.movable({"command": "x"})

    # a folder's own .mcp.json is shared (often in git): left alone
    spark = next(p["id"] for p in node.check() if p["id"].startswith("mcp/spark@"))
    node.machine_.status["spark"] = "! Needs authentication"
    assert node.fix(spark, "auth", False, req)[1] == {"on_machine": "studio"}


def test_codex_servers_move_behind_the_node_too(node, tmp_path, monkeypatch):
    from messageboard.agent import mcp_move

    allow = tmp_path / "node-allow.toml"
    allow.write_text("mcp_through_node = true\n")
    monkeypatch.setenv("MB_NODE_ALLOW", str(allow))
    monkeypatch.setattr(mcp_move, "mb_command", lambda: "/Users/x/.local/bin/mb")
    node.integrations.restart = lambda ext_id: None
    node.machine_.codex_mcp = [{"name": "Linear App", "enabled": True, "auth_status": "not_logged_in",
                                "transport": {"type": "streamable_http", "url": "https://mcp.linear.app/mcp"}}]
    node.codex_config.parent.mkdir()
    written = ('model = "o3"\n\n[mcp_servers."Linear App"]\nurl = "https://mcp.linear.app/mcp"\n'
               'startup_timeout_sec = 20\n')
    node.codex_config.write_text(written)
    msg, result = node.fix("mcp/codex/Linear App", "auth", False, {"id": 1, "params": {"person": "ana"}})
    assert result["url"].startswith("https://") and "Codex's sessions" in msg
    import tomllib
    assert tomllib.loads(node.codex_config.read_text())["mcp_servers"]["Linear App"] == {
        "command": "/Users/x/.local/bin/mb", "args": ["mcp", "--server", "mcp_linear_app"]}
    mcp_move.put_back("mcp_linear_app", state_dir=node.state_dir, run=node.machine_, claude="claude")
    assert tomllib.loads(node.codex_config.read_text()) == tomllib.loads(written)    # every key as it was


def test_the_extension_made_for_a_moved_server_signs_in_and_calls(tmp_path):
    """The extension the node makes (a manifest with only the URL) runs as Spacesheep's does: a person
    signs in once through it, against a stand-in OAuth MCP server, and its tools answer."""
    from messageboard.agent import mcp_move

    with Upstream() as upstream:
        vault = Vault()
        root = mcp_move.make_extension(tmp_path / "extensions", "mcp_linear", "linear", upstream.url)
        host = ExtensionHost(root, node="studio", machine="studio", state_dir=tmp_path / "state",
                             methods={"oauth.load": vault.load, "oauth.save": vault.save})
        host.start()
        try:
            assert host.wait_ready(), host.error
            assert sign_in(host, "james")["signed_in"]
            tools = host.call("mcp.list_tools", {"person": "james"}, timeout=60)
            assert tools["signed_in"] and tools["tools"]
        finally:
            host.stop()


def test_a_node_kept_up_to_date_updates_on_its_own_when_idle(node, monkeypatch):
    """MB-52: every node keeps up to date (James, 2255 [2902]) unless core turns it off for one; with
    updates allowed on the machine, what's behind is updated without anyone asking, while nothing is
    going on."""
    restarted = []
    node.restart_node = lambda: restarted.append(True)
    monkeypatch.setenv("XPC_SERVICE_NAME", "ai.aurelio.messageboard.agent")
    monkeypatch.setattr(health.node_update, "install", lambda client: "c" * 40)
    monkeypatch.setattr(health, "_FROM_CORE", True)          # installed from core's package
    node.board.reply = {"keep_up_to_date": False}
    parts = node.report()
    assert not node.keep_up_to_date and node.keep_current(parts) == []     # core turned it off for this one
    node.board.reply = {"commit": "b" * 40}                  # on, as for every node, unless core says
    node.report()
    assert node.keep_up_to_date and node.core_commit == "b" * 40
    parts = node.check()                                     # the node is behind core now too

    busy = ["a run"]
    node.busy = lambda: busy[0]
    assert node.keep_current(parts) == []                    # never while something's going on
    monkeypatch.setattr(health, "upkeep_allowed", lambda: ["restart"])
    busy[0] = ""
    assert node.keep_current(parts) == []                    # nor unless the machine allows updates
    monkeypatch.setattr(health, "upkeep_allowed", lambda: ["update", "restart"])

    done = node.keep_current(parts)
    assert done[0] == "claude 2.1.284 → 2.1.289 on studio"
    assert "gone 0.4.0 is running on studio" in done and any(d.startswith("github: ") for d in done)
    assert restarted == [True]                               # the node itself last: it restarts onto it
    # one that couldn't be updated (gemini, installed by hand) is left for a day; the rest are clear
    assert "client/gemini" in node._tried_update and "client/claude" not in node._tried_update


def test_the_rust_nodes_parts_go_in_this_nodes_report(node, tmp_path, monkeypatch):
    """MB-50: the Rust node runs beside this one with the machine's one token, and core keeps one report
    per machine, so its parts (itself, herdr) come over its socket and go in this node's report; fixes
    for them go back the same way."""
    from messageboard.agent import wake
    asked = []

    def node_op(op, timeout=30, **params):
        asked.append((op, params))
        if op == "node.health":
            return {"ok": True, "parts": [
                {"id": "node/pointman-node", "kind": "node", "parent": "node", "name": "pointman-node", "version": "0.1.0",
                 "state": "ok", "needs": [], "why": None},
                {"id": "herdr", "kind": "client", "name": "herdr", "version": "0.6.2", "state": "ok",
                 "needs": ["restart", "rm -rf"], "why": "2 resident session(s) open"},
                {"id": "client/claude", "kind": "client", "state": "failing"}]}      # not the Rust node's to say
        if params["part"] == "herdr":
            raise wake.NodeError("herdr keeps the resident sessions on studio: restart it by hand")
        return {"ok": True, "message": "studio's pointman-node is restarting"}

    monkeypatch.setattr(wake, "node_op", node_op)
    assert "herdr" not in by_id(node.check())                  # no Rust node: nothing asked
    (tmp_path / "node.sock").touch()
    got = by_id(node.check())
    assert (got["node/pointman-node"]["parent"], got["node/pointman-node"]["version"]) == ("node", "0.1.0")
    assert got["herdr"]["needs"] == ["restart"] and got["herdr"]["why"] == "2 resident session(s) open"
    assert got["client/claude"]["state"] != "failing"          # this node's own, not overwritten
    assert node.fix("node/pointman-node", "restart", False, {"id": 1}) == ("studio's pointman-node is restarting", None)
    assert asked[-1] == ("node.fix", {"part": "node/pointman-node", "action": "restart"})
    with pytest.raises(FixError, match="herdr keeps the resident sessions"):
        node.fix("herdr", "restart", False, {"id": 1})
    monkeypatch.setattr(health, "upkeep_allowed", lambda: [])
    with pytest.raises(FixError, match="add \"restart\" to upkeep"):     # the machine still has the last word
        node.fix("node/pointman-node", "restart", False, {"id": 1})


def test_a_server_the_node_already_serves_signs_in_through_it(node, tmp_path, monkeypatch):
    """James, thread 1018 [3579]: Sign in on Claude Code's own Spacesheep entry only said "run /mcp on
    the Mac", though the node already runs Spacesheep and he's signed in there. Now the entry is pointed
    at the node's extension, with nothing made, no mcp_through_node needed, and it can be put back."""
    from messageboard.agent import extensions, mcp_move

    allow = tmp_path / "node-allow.toml"
    allow.write_text('extensions = ["sheep"]\n')
    monkeypatch.setenv("MB_NODE_ALLOW", str(allow))
    monkeypatch.setattr(mcp_move, "mb_command", lambda: "/Users/x/.local/bin/pointman")
    mcp_move.make_extension(tmp_path / "extensions", "sheep", "Sheep", "https://n.example/")   # notion's URL
    node.integrations.hosts["sheep"] = FakeHost("sheep")
    notion = next(p for p in node.check() if p["id"].startswith("mcp/notion@"))
    assert notion["needs"] == ["auth"] and "points it at the node's sheep" in notion["why"]

    req = {"id": 1, "created_by": "james", "params": {"person": "james"}}
    msg, result = node.fix(notion["id"], "auth", False, req)
    assert msg.startswith("notion in Claude Code goes through studio's sheep extension now")
    assert result == {"url": "https://sheep.example/authorize?x"}
    assert node.integrations.signed == [("sheep", "james", "james")]
    remove, add = node.machine_.claude_mcp
    assert remove[:2] == ["remove", "notion"]
    assert json.loads(add[2]) == {"command": "/Users/x/.local/bin/pointman", "args": ["mcp", "--server", "sheep"]}
    assert not (tmp_path / "extensions" / "mcp_notion").exists()          # nothing made for it
    assert "mcp_through_node" not in allow.read_text()

    node.machine_.claude_mcp.clear()
    back = mcp_move.put_back("sheep", state_dir=node.state_dir, run=node.machine_, claude=node.machine_.claude)
    assert back == "notion is back in ~/.claude.json as it was"
    assert json.loads(node.machine_.claude_mcp[1][2]) == {"type": "http", "url": "https://n.example"}

    # a URL nothing here serves, and no mcp_through_node: sign in on the machine, as before
    allow.write_text("extensions = []\n")
    assert node.fix(notion["id"], "auth", False, req)[1] == {"on_machine": "studio"}
    assert extensions.allowed() == []


def test_a_moved_extensions_parts_come_from_the_rust_node(node, tmp_path, monkeypatch):
    """MB-191: rota runs on the Rust node (agent.toml `moved`), so its parts (extension/rota, its
    accounts, its credentials form) come over the socket into this node's report, which core reads
    to open rota's vault items; another extension's parts from there are left out. Fixes go back."""
    from messageboard.agent import wake
    asked = []

    def node_op(op, timeout=30, **params):
        asked.append((op, params))
        if op == "node.health":
            return {"ok": True, "parts": [
                {"id": "extension/rota", "kind": "extension", "name": "Rota", "version": "0.9.1", "state": "ok",
                 "needs": [], "why": None, "want": ">=0.9"},
                {"id": "extension/rota/work", "kind": "account", "parent": "extension/rota", "name": "work",
                 "state": "ok", "needs": [], "why": "5h 32%", "for": "james"},
                {"id": "extension/opendesign", "kind": "extension", "state": "failing"}]}   # not moved: not its to say
        return {"ok": True, "message": "rota is starting again on studio"}

    monkeypatch.setattr(wake, "node_op", node_op)
    node.cfg.moved = ["rota"]
    (tmp_path / "node.sock").touch()
    got = by_id(node.check())
    assert (got["extension/rota"]["version"], got["extension/rota"]["want"]) == ("0.9.1", ">=0.9")
    work = got["extension/rota/work"]
    assert (work["parent"], work["kind"], work["for"], work["why"]) == ("extension/rota", "account", "james", "5h 32%")
    assert got.get("extension/opendesign", {}).get("state") != "failing"
    monkeypatch.setattr(health, "upkeep_allowed", lambda: ["restart"])
    assert node.fix("extension/rota", "restart", False, {"id": 1}) == ("rota is starting again on studio", None)
    assert asked[-1] == ("node.fix", {"part": "extension/rota", "action": "restart"})
