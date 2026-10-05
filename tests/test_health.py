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
          "https://registry.npmjs.org/@modelcontextprotocol/server-github/latest": {"version": "0.7.0"}}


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
        if argv[1:3] == ["upgrade", "--cask"]:
            self.versions["claude"] = "2.1.289 (Claude Code)"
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
        return {}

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
               finish=board.finish, run=m, registry=Registry(LATEST.get), claude_json=claude_json)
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
    assert health.read_status("x:\n  Status: ✔ Connected\n") == ("ok", [], None)
    assert health.read_status("  Status: ! Needs authentication") == ("failing", ["auth"], "Needs authentication")
    assert health.read_status("  Status: ⏸ Pending approval")[0] == "unknown"
    assert health.read_status("  Status: ✗ Failed to connect") == ("failing", [], "Failed to connect")
    assert health.ours({"command": "/a/mb", "args": ["mcp", "--server", "spacesheep"]})
    assert not health.ours({"command": "npx", "args": ["mb"]})


def test_a_check_lists_every_part_and_what_it_needs(node):
    parts = node.report()
    assert node.board.reports == [("studio", parts)]
    got = by_id(parts)
    assert set(got) == {"node", "client/claude", "client/codex", "client/gemini", "extension/blender",
                        "extension/swap", "extension/swap/work", "extension/gone", "mcp/github",
                        "mcp/notion@" + health._tilde(node.folders()[0]), "mcp/spark@" + health._tilde(node.folders()[0])}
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
    with pytest.raises(FixError, match="change @modelcontextprotocol/server-github@0.6.2 to 0.7.0 in ~/.claude.json"):
        node.fix("mcp/github", "update", False, {"id": 1})
    with pytest.raises(FixError, match="no MCP server"):
        node.fix("mcp/nope", "auth", False, {"id": 1})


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
