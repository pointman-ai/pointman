"""A node updating from core (MB-107, James in thread 2255 [2667]): it fetches the package core serves with
its own token, checks the hash, installs it with uv over itself, keeping what it was installed with, then
restarts. Node health's update fix does the same, and a node installed this way knows its commit."""

import contextlib
import hashlib
import os
import subprocess
import types

import pytest

from messageboard.agent import health, node_update
from messageboard.agent.health import FixError
from messageboard.agent.node_update import UpdateError

from .test_health import node  # noqa: F401  (a fixture)

WHEEL = b"PK\x03\x04 a wheel"
COMMIT = "c" * 40


class Response:
    def __init__(self, status=200, content=WHEEL, name="message_board-0.1.0-py3-none-any.whl", sha=None):
        self.status_code, self.content, self.text = status, content, "nope"
        self.headers = {"x-mb-sha256": sha or hashlib.sha256(content).hexdigest(), "x-mb-version": COMMIT,
                        "content-disposition": f'attachment; filename="{name}"'}


def core(response):
    asked = []

    def get(url, timeout=None):
        asked.append(url)
        return response
    return types.SimpleNamespace(http=types.SimpleNamespace(get=get), asked=asked)


def test_the_package_is_checked_before_anything_is_installed(tmp_path):
    with pytest.raises(UpdateError, match="doesn't serve a node package yet"):
        node_update.fetch(core(Response(status=404)), tmp_path)
    with pytest.raises(UpdateError, match="doesn't match its hash"):
        node_update.fetch(core(Response(sha="0" * 64)), tmp_path)
    with pytest.raises(UpdateError, match="isn't a wheel"):
        node_update.fetch(core(Response(name="../../evil.whl")), tmp_path)
    assert not list(tmp_path.iterdir())
    c = core(Response())
    wheel, commit = node_update.fetch(c, tmp_path)
    assert c.asked == ["/v1/node/package"] and wheel.read_bytes() == WHEEL and commit == COMMIT


def test_it_installs_over_itself_keeping_what_it_was_installed_with(tmp_path):
    receipt = tmp_path / "uv-receipt.toml"
    receipt.write_text("""[tool]
requirements = [
    { name = "message-board", directory = "/Users/x/message-board-deploy", extras = ["local"] },
    { name = "boto3" },
]
""")
    ran = []

    def run(argv, **kw):
        ran.append(argv)
        assert argv[-1].startswith("message-board[local] @ file://") and argv[-1].endswith(".whl")
        return subprocess.CompletedProcess(argv, 0, "", "")
    bin_dir = tmp_path / "bin"
    assert node_update.install(core(Response()), run=run, uv="/opt/homebrew/bin/uv", receipt_path=receipt,
                               bin_dir=bin_dir) == COMMIT
    assert not bin_dir.exists()             # what core gave for the binary was a wheel: not installed
    assert ran[0][:5] == ["/opt/homebrew/bin/uv", "tool", "install", "--force", "--python"]
    assert ran[0][6:8] == ["--with", "boto3"]

    def fails(argv, **kw):
        return subprocess.CompletedProcess(argv, 1, "", "no solution")
    with pytest.raises(UpdateError, match="no solution"):
        node_update.install(core(Response()), run=fails, uv="uv", receipt_path=receipt, bin_dir=tmp_path / "bin")


def test_it_installs_pointman_for_its_platform(tmp_path, monkeypatch):
    """MB-191: core's Rust `pointman` for this platform, checked, goes in as `pointman-node`."""
    binary = b"\x7fELF pointman"
    bin_dir = tmp_path / "bin"
    bin_dir.mkdir()
    (bin_dir / "pointman").symlink_to(tmp_path / "python-pointman")        # uv's link
    monkeypatch.setattr(node_update, "platform_name", lambda: "aarch64-macos")
    c = core(Response(content=binary, name="pointman"))
    assert node_update.install_binary(c, bin_dir) == "aarch64-macos"
    assert c.asked == ["/v1/node/binary/aarch64-macos"]
    got = bin_dir / "pointman-node"           # beside the Python `pointman`, never over it ([3240])
    assert got.read_bytes() == binary and got.stat().st_mode & 0o777 == 0o755
    assert (bin_dir / "pointman").is_symlink()
    assert sorted(p.name for p in bin_dir.iterdir()) == ["pointman", "pointman-node"]

    assert node_update.install_binary(core(Response(status=404)), bin_dir) is None       # none for it
    with pytest.raises(UpdateError, match="doesn't match its hash"):
        node_update.install_binary(core(Response(content=b"other", name="pointman", sha="0" * 64)), bin_dir)
    with pytest.raises(UpdateError, match="isn't pointman"):
        node_update.install_binary(core(Response(content=b"other", name="../mb")), bin_dir)
    assert got.read_bytes() == binary                                        # left as it was
    monkeypatch.setattr(node_update, "platform_name", lambda: None)
    assert node_update.install_binary(core(Response()), bin_dir) is None


def test_from_a_checkout_it_has_no_stamped_commit():
    assert node_update.deployed_commit() is None          # the repo's file still says $Format:%H$


def test_node_health_updates_the_node_from_core(node, monkeypatch):  # noqa: F811
    monkeypatch.setenv("XPC_SERVICE_NAME", "ai.aurelio.messageboard.agent")
    installed, restarted = [], []
    monkeypatch.setattr(node_update, "install", lambda client: installed.append(client) or COMMIT)
    rust = ["systemctl", "--user", "restart", "pointman-rust-node"]
    monkeypatch.setattr(node_update, "rust_service", lambda: rust)
    node.restart_node = lambda: restarted.append(True)
    node._handle({"id": 5, "kind": "health.fix", "params": {"part": "node", "action": "update"}})
    assert installed and restarted
    assert node.board.finished[-1] == ("done", "studio's node is updated to ccccccc and restarting", None)
    # the Rust node beside it runs the new pointman-node too (rtx-render, thread 2318 [5023])
    assert node.machine_.calls[-1] == rust

    # a restart alone leaves the Rust node be, and with none there's nothing to restart
    node.machine_.calls.clear()
    node._handle({"id": 7, "kind": "health.fix", "params": {"part": "node", "action": "restart"}})
    monkeypatch.setattr(node_update, "rust_service", lambda: None)
    node._handle({"id": 8, "kind": "health.fix", "params": {"part": "node", "action": "update"}})
    assert rust not in node.machine_.calls and len(restarted) == 3

    def broken(client):
        raise UpdateError("core doesn't serve a node package yet (MB-107)")
    monkeypatch.setattr(node_update, "install", broken)
    with pytest.raises(FixError, match="doesn't serve a node package yet"):
        node.fix("node", "update", False, {"id": 6})


def test_a_node_from_cores_package_is_behind_when_core_moves_on(node, monkeypatch):  # noqa: F811
    monkeypatch.setattr(health, "node_commit", lambda: COMMIT)
    monkeypatch.setattr(health, "_FROM_CORE", True)
    node.core_commit = COMMIT
    assert node.node_part()["needs"] == []
    node.core_commit = "d" * 40
    got = node.node_part()
    assert got["needs"] == ["update"] and got["latest"] == "d" * 40


def test_pm_is_a_quiet_shortcut_only_where_the_name_is_free(tmp_path):
    """MB-233 (James, thread 2650 [3273]): `pm` beside `pointman`, unless something on the PATH already has
    that name; then one line says so and it's left alone."""
    from messageboard.agent.node_update import install_pm

    bin_dir = tmp_path / "bin"
    bin_dir.mkdir()
    assert install_pm(bin_dir, which=lambda name: None) is None and not (bin_dir / "pm").exists()   # no pointman
    (bin_dir / "pointman").write_text("#!/bin/sh\n")
    assert install_pm(bin_dir, which=lambda name: None) is None
    assert (bin_dir / "pm").is_symlink() and os.readlink(bin_dir / "pm") == "pointman"
    assert install_pm(bin_dir, which=lambda name: str(bin_dir / "pm")) is None              # ours: nothing to say
    (bin_dir / "pm").unlink()
    said = install_pm(bin_dir, which=lambda name: "/usr/bin/pm")                            # powerman's
    assert said == "`pm` is already /usr/bin/pm here, so it's left as it is: use `pointman`"
    assert not (bin_dir / "pm").exists()


# One `pointman upgrade` (James, thread 4555 [4564]): the extensions, then the node, when core runs another
# build. `node update` was a second command for the node, removed in [4662].

NEWER = "d" * 40


class Streams:
    """Core's answers by path, as `client.http.stream` gives them: a status and headers, no body read."""
    def __init__(self, answers):
        self.answers, self.asked = answers, []

    @contextlib.contextmanager
    def stream(self, method, path, timeout=None):
        self.asked.append((method, path))
        status, headers = self.answers[path]
        yield types.SimpleNamespace(status_code=status, headers=headers)


def test_behind_asks_core_by_headers_only(tmp_path, monkeypatch):
    monkeypatch.setattr(node_update, "platform_name", lambda: "aarch64-macos")
    binary = tmp_path / "pointman-node"
    binary.write_bytes(b"rust")
    mine = hashlib.sha256(b"rust").hexdigest()

    def core(package, built):
        http = Streams({"/v1/node/package": package, "/v1/node/binary/aarch64-macos": built})
        return types.SimpleNamespace(http=http)
    c = core((200, {"x-mb-version": COMMIT}), (200, {"x-mb-sha256": mine, "x-mb-version": NEWER}))
    assert node_update.behind(c, binary) == (COMMIT, None)                   # level: nothing to fetch
    assert c.http.asked == [("GET", "/v1/node/package"), ("GET", "/v1/node/binary/aarch64-macos")]
    other = (200, {"x-mb-sha256": "0" * 64, "x-mb-version": NEWER})
    assert node_update.behind(core((200, {"x-mb-version": NEWER}), other), binary) == (NEWER, NEWER)
    assert node_update.behind(core((200, {"x-mb-version": COMMIT}), other), tmp_path / "none") == (COMMIT, NEWER)
    # core from a checkout: no package, no build; a version that isn't a commit can't be compared
    assert node_update.behind(core((404, {}), (404, {})), binary) == ("", None)
    assert node_update.behind(core((200, {"x-mb-version": "0.1.0"}), (404, {})), binary) == ("", None)
    with pytest.raises(UpdateError, match="didn't say which node it runs: 401"):
        node_update.behind(core((401, {}), (404, {})), binary)
    monkeypatch.setattr(node_update, "platform_name", lambda: None)          # no build for it, ever
    assert node_update.behind(core((200, {"x-mb-version": COMMIT}), None), binary) == (COMMIT, None)


@pytest.fixture
def here(tmp_path, monkeypatch):
    """`pointman upgrade` on studio, a Mac running both nodes; core's answer is `did.core(commit, rust)`."""
    from messageboard import cli
    from messageboard.agent import config
    from messageboard.agent.config import AgentConfig

    cfg = AgentConfig(server="http://x", token="t", root=tmp_path, name="studio",
                      extensions_dir=str(tmp_path / "installed"))
    monkeypatch.setattr(config, "load", lambda: cfg)
    bin_dir = tmp_path / "bin"
    did = types.SimpleNamespace(installed=[], binary=[], restarted=[], asked=[])
    monkeypatch.setattr(node_update, "tool_bin_dir", lambda: bin_dir)
    monkeypatch.setattr(node_update, "deployed_commit", lambda: COMMIT)
    monkeypatch.setattr(node_update, "install", lambda client: did.installed.append(client) or NEWER)
    monkeypatch.setattr(node_update, "install_binary", lambda client, d: did.binary.append(d) or "aarch64-macos")
    monkeypatch.setattr(cli, "_restart_nodes", lambda which, said: did.restarted.append(list(which)))
    did.services = {"python": (["launchctl", "kickstart", "-k", "gui/501/ai.aurelio.messageboard.agent"], None),
                    "rust": (["launchctl", "kickstart", "-k", "gui/501/ai.aurelio.messageboard.node"],
                             bin_dir / "pointman-node")}
    monkeypatch.setattr(cli, "_node_services", lambda: did.services)

    def core(commit, rust=None):
        def behind(client, binary):
            did.asked.append(binary)
            return commit, rust
        monkeypatch.setattr(node_update, "behind", behind)
    did.core, did.bin_dir, did.cli, did.cfg = core, bin_dir, cli, cfg
    return did


RESTARTING = "  The node is restarting: it's back in about 10 s, and woken runs carry on.\n"


def test_upgrade_leaves_a_level_node_alone(here, capsys):
    here.core(COMMIT)
    assert here.cli._upgrade_node(here.cfg) is False
    assert capsys.readouterr().out == "node ccccccc: up to date\n"
    assert here.asked == [here.bin_dir / "pointman-node"]          # what the Rust node's service runs
    assert not (here.installed or here.binary or here.restarted)


def test_upgrade_installs_cores_node_and_restarts_what_changed(here, capsys):
    here.core(NEWER)                                    # Python's behind; the Rust build is the same
    assert here.cli._upgrade_node(here.cfg) is False
    assert capsys.readouterr().out == "node ccccccc → ddddddd\n" + RESTARTING
    assert len(here.installed) == 1 and here.restarted == [["python"]]

    here.core(NEWER, NEWER)                             # both: both restart (shipwright, thread 4555 [4567])
    here.cli._upgrade_node(here.cfg)
    assert here.restarted[-1] == ["python", "rust"]

    here.core(COMMIT, NEWER)                            # only the Rust build moved on
    here.installed.clear()
    here.cli._upgrade_node(here.cfg)
    assert capsys.readouterr().out.endswith("node ccccccc: up to date, and its Rust build → ddddddd\n" + RESTARTING)
    assert not here.installed and here.binary == [here.bin_dir] and here.restarted[-1] == ["rust"]


def test_upgrade_says_when_the_rust_service_runs_its_old_name(here, capsys):
    """Before MB-286 the Rust node's job ran ~/.local/bin/mb-node: a pointman-node beside it isn't what
    runs, so that service isn't restarted for nothing, and a line says how it moves over (James's Mac on
    2026-10-08: level everywhere but there)."""
    old, binary = here.bin_dir / "mb-node", here.bin_dir / "pointman-node"
    here.bin_dir.mkdir()
    old.write_bytes(b"rust from 08:03")
    binary.write_bytes(b"rust from 10:12")
    here.services["rust"] = (here.services["rust"][0], old)
    note = (f"  the Rust node's service runs {old}, an older build than {binary}: "
            "node/packaging/install-macos.sh (or -linux.sh) moves it over (MB-286)\n")
    here.core(COMMIT)
    here.cli._upgrade_node(here.cfg)
    assert capsys.readouterr().out == "node ccccccc: up to date\n" + note
    assert here.asked == [binary] and here.restarted == []

    here.core(NEWER, NEWER)                             # both move on: only the Python one restarts
    here.cli._upgrade_node(here.cfg)
    assert capsys.readouterr().out == "node ccccccc → ddddddd\n" + note + RESTARTING
    assert here.restarted == [["python"]]

    old.write_bytes(binary.read_bytes())                # the same build under the old name: nothing to say
    here.core(COMMIT)
    here.cli._upgrade_node(here.cfg)
    assert capsys.readouterr().out == "node ccccccc: up to date\n"


def test_upgrade_leaves_a_node_from_a_checkout_and_says_what_went_wrong(here, monkeypatch, capsys):
    monkeypatch.setattr(node_update, "deployed_commit", lambda: None)
    here.core(NEWER, NEWER)
    assert here.cli._upgrade_node(here.cfg) is False
    assert "installed from a checkout, so left as it is" in capsys.readouterr().out
    assert not (here.asked or here.installed or here.restarted)

    monkeypatch.setattr(node_update, "deployed_commit", lambda: COMMIT)
    here.core("")
    assert here.cli._upgrade_node(here.cfg) is False
    assert capsys.readouterr().out == "node ccccccc: core runs from a checkout, so it has no node to give\n"

    def unreachable(client, binary):
        raise UpdateError("core didn't say which node it runs: 502")
    monkeypatch.setattr(node_update, "behind", unreachable)
    assert here.cli._upgrade_node(here.cfg) is True
    assert "couldn't ask core which build it runs: core didn't say which node it runs: 502" in capsys.readouterr().out

    here.core(NEWER)

    def broken(client):
        raise UpdateError("uv couldn't install it: no solution")
    monkeypatch.setattr(node_update, "install", broken)
    assert here.cli._upgrade_node(here.cfg) is True
    assert capsys.readouterr().out == "node ccccccc → ddddddd: uv couldn't install it: no solution\n"
    assert not here.restarted


def test_one_upgrade_does_extensions_then_the_node(here, monkeypatch, capsys):
    cli = here.cli
    here.core(NEWER)
    cli.main(["upgrade"])                                     # nothing added here yet: the node all the same
    assert capsys.readouterr().out == ("No extensions here yet: pointman add <name>\n"
                                       "node ccccccc → ddddddd\n" + RESTARTING)

    order = []
    monkeypatch.setattr(cli, "_upgrade_extensions", lambda cfg, asked: order.append(("extensions", asked)) or True)
    monkeypatch.setattr(cli, "_upgrade_node", lambda cfg: order.append("node") or False)
    with pytest.raises(SystemExit) as e:                    # an extension that went wrong: the node still goes
        cli.main(["upgrade"])
    assert e.value.code == 1 and order == [("extensions", []), "node"]
    order.clear()
    with pytest.raises(SystemExit):
        cli.main(["upgrade", "rota"])                       # names: those extensions only
    assert order == [("extensions", ["rota"])]
    order.clear()
    with pytest.raises(SystemExit):
        cli.main(["node", "upgrade"])                       # the old name is the same command
    assert order == [("extensions", []), "node"]


def test_node_restart_restarts_both_nodes(monkeypatch, capsys):
    from messageboard import cli

    services = {"python": (["launchctl", "kickstart", "-k", "gui/501/ai.aurelio.messageboard.agent"], None),
                "rust": (["launchctl", "kickstart", "-k", "gui/501/ai.aurelio.messageboard.node"], None)}
    monkeypatch.setattr(cli, "_node_services", lambda: services)
    ran = []

    def run(argv, **kw):
        ran.append(argv[-1])
        return subprocess.CompletedProcess(argv, 0 if len(ran) < 3 else 113, "", "Could not find service")
    monkeypatch.setattr(subprocess, "run", run)
    cli.main(["node", "restart"])
    assert ran == ["gui/501/ai.aurelio.messageboard.agent", "gui/501/ai.aurelio.messageboard.node"]
    assert capsys.readouterr().out == "The node is restarting: it's back in about 10 s, and woken runs carry on.\n"
    with pytest.raises(SystemExit, match="pointman restart: Could not find service"):
        cli.main(["node", "restart"])


def test_node_update_is_gone(capsys):
    """James, thread 4555 [4662]: `pointman upgrade` is the one way to update the node."""
    from messageboard import cli

    with pytest.raises(SystemExit) as e:
        cli.main(["node", "update"])
    assert e.value.code == 2 and "invalid choice: 'update'" in capsys.readouterr().err


def test_the_rust_nodes_service_from_launchd_and_systemd(tmp_path, monkeypatch):
    import sys

    monkeypatch.setattr(node_update.Path, "home", lambda: tmp_path)
    monkeypatch.setattr(sys, "platform", "darwin")
    assert node_update.rust_service() is None
    (tmp_path / "Library/LaunchAgents").mkdir(parents=True)
    (tmp_path / "Library/LaunchAgents/ai.aurelio.messageboard.node.plist").write_bytes(b"")
    assert node_update.rust_service() == ["launchctl", "kickstart", "-k",
                                          f"gui/{os.getuid()}/ai.aurelio.messageboard.node"]
    monkeypatch.setattr(sys, "platform", "linux")
    assert node_update.rust_service() is None
    (tmp_path / ".config/systemd/user").mkdir(parents=True)
    (tmp_path / ".config/systemd/user/pointman-rust-node.service").write_text("[Service]\n")
    assert node_update.rust_service() == ["systemctl", "--user", "restart", "pointman-rust-node"]


def test_node_services_from_launchd_and_systemd(tmp_path, monkeypatch):
    import plistlib
    import sys

    from messageboard import cli

    monkeypatch.setattr(cli.Path, "home", lambda: tmp_path)
    monkeypatch.setattr(sys, "platform", "darwin")
    uid = os.getuid()
    agents = tmp_path / "Library/LaunchAgents"
    agents.mkdir(parents=True)
    python = f"gui/{uid}/ai.aurelio.messageboard.agent"
    assert cli._node_services() == {"python": (["launchctl", "kickstart", "-k", python], None)}   # as before
    (agents / "ai.aurelio.messageboard.agent.plist").write_bytes(plistlib.dumps(
        {"ProgramArguments": ["/Apps/Dailies Agent.app/Contents/MacOS/DailiesAgent", "/bin/pointman", "node", "run"]}))
    (agents / "ai.aurelio.messageboard.node.plist").write_bytes(plistlib.dumps(
        {"ProgramArguments": [str(tmp_path / ".local/bin/mb-node"), "run", "--name", "studio-rust"]}))
    assert cli._node_services() == {
        "python": (["launchctl", "kickstart", "-k", python], None),
        "rust": (["launchctl", "kickstart", "-k", f"gui/{uid}/ai.aurelio.messageboard.node"],
                 tmp_path / ".local/bin/mb-node")}

    monkeypatch.setattr(sys, "platform", "linux")
    units = tmp_path / ".config/systemd/user"
    units.mkdir(parents=True)
    assert cli._node_services() == {"python": (["systemctl", "--user", "restart", "mb-agent"], None)}
    (units / "pointman-node.service").write_text("[Service]\nExecStart=%h/.local/bin/pointman node run\n")
    (units / "pointman-rust-node.service").write_text(
        "[Unit]\nDescription=x\n\n[Service]\nExecStart=%h/.local/bin/pointman-node run --name nixos-rust\n")
    assert cli._node_services() == {
        "python": (["systemctl", "--user", "restart", "pointman-node"], None),
        "rust": (["systemctl", "--user", "restart", "pointman-rust-node"], tmp_path / ".local/bin/pointman-node")}


def test_upgrading_another_node_updates_its_node_last(capsys):
    from messageboard import cli

    class Owner:
        def __init__(self, health):
            self.reported, self.calls = health, []

        def extensions(self):
            return [{"id": "rota", "nodes": [{"machine": "studio"}]}, {"id": "blender", "nodes": []}]

        def install_extension(self, name, node, want=None):
            self.calls.append(("install", name))
            return {"job": "job_1"}

        def health(self, machine=None, everything=False):
            return self.reported

        def health_fix(self, items):
            self.calls.append(("fix", items))
            return [{"job": "job_2", "machine": "studio", "part": "node", "action": "update"}]

    behind = Owner([{"machine": "studio", "parts": [{"id": "node", "needs": ["update"], "version": COMMIT,
                                                     "latest": NEWER}]}])
    cli._upgrade_there(behind, "studio", [])
    assert behind.calls == [("install", "rota"), ("fix", [{"machine": "studio", "part": "node",
                                                           "action": "update", "force": False}])]
    out = capsys.readouterr().out
    assert out.endswith("studio's node ccccccc → ddddddd: updating (job_2), if its node-allow.toml has "
                        "upkeep = [\"update\"]\n")
    level = Owner([{"machine": "studio", "parts": []}])
    cli._upgrade_there(level, "studio", [])
    assert capsys.readouterr().out.endswith("studio's node: up to date when it last reported\n")
    assert [c[0] for c in level.calls] == ["install"]
    cli._upgrade_there(Owner([]), "studio", [])
    assert "studio's node hasn't reported its health" in capsys.readouterr().out
    named = Owner([])
    cli._upgrade_there(named, "studio", ["blender"])           # names: those only
    assert named.calls == [("install", "blender")]
