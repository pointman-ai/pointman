"""The running node keeps up with `pointman node add|upgrade` (MB-105, James in thread 2255 [2660];
MB-230): an extension added while it runs starts within a tick, a newer version added beside it starts
before the old one stops, one that doesn't start is given up and the old one goes on, one turned off
stops, and one that isn't a process (a behaviour) isn't tried again every tick."""

import textwrap
import time
from pathlib import Path

import pytest

from messageboard.agent.config import AgentConfig
from messageboard.agent import extensions
from messageboard.agent.extensions import NodeExtensions, _turn, add_local, failed_versions

from .test_extensions import MINIMAL


GOOD = """
    from pointman_extension import Extension
    ext = Extension()
    ext.run()
    """
CRASHES = """
    import sys
    sys.exit("can't find its config")
    """
HANGS = """
    import time
    time.sleep(600)
    """


def package(root: Path, version: str, main: str = GOOD) -> Path:
    pkg = root / f"src-{version}"
    (pkg / "accounts").mkdir(parents=True, exist_ok=True)
    (pkg / "extension.toml").write_text(MINIMAL.replace("demo", "accounts").replace('"0.1.0"', f'"{version}"'))
    (pkg / "accounts" / "__main__.py").write_text(textwrap.dedent(main))
    return pkg


def wait(cond, timeout=20.0):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if cond():
            return True
        time.sleep(0.05)
    return False


@pytest.fixture
def node(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_NODE_ALLOW", str(tmp_path / "node-allow.toml"))
    cfg = AgentConfig(server="http://x", token="t", root=tmp_path, name="studio",
                      extensions_dir=str(tmp_path / "installed"))
    jobs = NodeExtensions(cfg, tmp_path / "state", client=None, publisher=None, finish=lambda *a, **k: None,
                          cancelled=lambda rid: False)
    jobs.start()
    yield cfg, jobs
    jobs.stop()


def test_mb_ext_add_while_the_node_runs(node, tmp_path):
    cfg, jobs = node
    assert jobs.follow() == [] and not jobs.hosts
    said = add_local(package(tmp_path, "0.1.0"), cfg, tmp_path / "state")
    assert "the node starts it within 10 s" in said
    assert jobs.follow() == ["started accounts 0.1.0"]
    assert jobs.hosts["accounts"].wait_ready(20), jobs.hosts["accounts"].error
    assert jobs.follow() == []                         # nothing new: nothing done

    # a newer version added beside it: the node starts it, then stops the old one
    add_local(package(tmp_path, "0.2.0"), cfg, tmp_path / "state")
    old = jobs.hosts["accounts"]
    assert jobs.follow() == ["accounts 0.1.0 → 0.2.0"]
    assert jobs.hosts["accounts"].state == "running" and wait(lambda: old.state == "off")
    assert jobs.hosts["accounts"].manifest.extension.version == "0.2.0"
    assert (tmp_path / "installed" / "accounts" / "0.1.0").is_dir()        # beside it, not over it

    # turned off (the apps' remove): it stops
    _turn(tmp_path / "state", "accounts", False)
    assert jobs.follow() == ["stopped accounts"] and "accounts" not in jobs.hosts
    _turn(tmp_path / "state", "accounts", True)       # and on again: it starts again, no restart
    assert jobs.follow() == ["started accounts 0.2.0"]


def test_a_behaviour_is_tried_once(node, tmp_path):
    cfg, jobs = node
    pkg = tmp_path / "karpathy"
    pkg.mkdir()
    (pkg / "extension.toml").write_text(textwrap.dedent("""
        [extension]
        id = "karpathy"
        name = "Karpathy"
        version = "0.1.0"
        publisher = "aurelio"
        summary = "For tests."

        [behavior]
        """))
    (pkg / "SKILL.md").write_text("---\nname: karpathy\ndescription: test\n---\nRead first.\n")
    add_local(pkg, cfg, tmp_path / "state")
    assert jobs.follow() == [] and not jobs.hosts
    assert jobs._tried["karpathy"].name == "0.1.0"


def test_a_new_version_that_doesnt_start_leaves_the_old_one_running(node, tmp_path):
    """MB-230: the old version runs until the new one has started; a new one that exits at once is
    stopped, the old one goes on untouched, and that version isn't tried again, even after a restart,
    until it's installed again."""
    cfg, jobs = node
    add_local(package(tmp_path, "0.1.0"), cfg, tmp_path / "state")
    jobs.follow()
    old = jobs.hosts["accounts"]
    assert old.wait_ready(20), old.error

    add_local(package(tmp_path, "0.2.0", CRASHES), cfg, tmp_path / "state")
    done = jobs.follow()
    assert len(done) == 1 and done[0].startswith("kept accounts 0.1.0: 0.2.0 didn't start ("), done
    assert jobs.hosts["accounts"] is old and old.state == "running"
    assert old._proc.poll() is None                                          # the same process
    assert list(failed_versions(tmp_path / "state")["accounts"]) == ["0.2.0"]
    assert jobs.follow() == []                                               # not tried again

    # the node restarting: it runs 0.1.0, not the version that didn't start
    again = NodeExtensions(cfg, tmp_path / "state", client=None, publisher=None, finish=lambda *a, **k: None,
                           cancelled=lambda rid: False)
    assert again.hosts["accounts"].manifest.extension.version == "0.1.0"

    # a fixed 0.2.0 installed again is tried, and moved to
    add_local(package(tmp_path, "0.2.0"), cfg, tmp_path / "state")
    assert failed_versions(tmp_path / "state") == {}
    assert jobs.follow() == ["accounts 0.1.0 → 0.2.0"]
    assert wait(lambda: old.state == "off")


def test_a_new_version_that_never_answers_is_given_up(node, tmp_path, monkeypatch):
    cfg, jobs = node
    monkeypatch.setattr(extensions, "START_WAIT", 1.0)
    add_local(package(tmp_path, "0.1.0"), cfg, tmp_path / "state")
    jobs.follow()
    old = jobs.hosts["accounts"]
    assert old.wait_ready(20), old.error
    add_local(package(tmp_path, "0.3.0", HANGS), cfg, tmp_path / "state")
    assert jobs.follow() == ["kept accounts 0.1.0: 0.3.0 didn't start (no answer in 1 s)"]
    assert jobs.hosts["accounts"] is old and old.state == "running"
    assert failed_versions(tmp_path / "state") == {"accounts": {"0.3.0": "no answer in 1 s"}}
