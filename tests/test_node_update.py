"""A node updating from core (MB-107, James in thread 2255 [2667]): it fetches the package core serves with
its own token, checks the hash, installs it with uv over itself, keeping what it was installed with, then
restarts. Node health's update fix does the same, and a node installed this way knows its commit."""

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
    node.restart_node = lambda: restarted.append(True)
    node._handle({"id": 5, "kind": "health.fix", "params": {"part": "node", "action": "update"}})
    assert installed and restarted
    assert node.board.finished[-1] == ("done", "studio's node is updated to ccccccc and restarting", None)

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
