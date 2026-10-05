"""The running node keeps up with `mb ext add` (MB-105, James in thread 2255 [2660]): an extension added
while it runs starts within a tick, a newer version added over it restarts on it, one turned off stops,
and one that isn't a process (a behaviour) isn't tried again every tick."""

import textwrap
from pathlib import Path

import pytest

from messageboard.agent.config import AgentConfig
from messageboard.agent.extensions import NodeExtensions, _turn, add_local

from .test_extensions import MINIMAL


def package(root: Path, version: str) -> Path:
    pkg = root / f"src-{version}"
    (pkg / "accounts").mkdir(parents=True)
    (pkg / "extension.toml").write_text(MINIMAL.replace("demo", "accounts").replace('"0.1.0"', f'"{version}"'))
    (pkg / "accounts" / "__main__.py").write_text(textwrap.dedent("""
        from mb_extension import Extension
        ext = Extension()
        ext.run()
        """))
    return pkg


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

    # a newer version added over it: the node moves to it
    add_local(package(tmp_path, "0.2.0"), cfg, tmp_path / "state")
    old = jobs.hosts["accounts"]
    assert jobs.follow() == ["restarted accounts 0.2.0"]
    assert old.state == "off" and jobs.hosts["accounts"].wait_ready(20)
    assert jobs.hosts["accounts"].manifest.extension.version == "0.2.0"

    # turned off (the apps' remove): it stops
    _turn(tmp_path / "state", "accounts", False)
    assert jobs.follow() == ["stopped accounts"] and "accounts" not in jobs.hosts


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
