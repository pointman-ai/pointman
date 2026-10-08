"""`mb agent init` and `mb setup-local` ask which folder a machine publishes, rather than assuming
James's (MB-169)."""

import io

import pytest

from messageboard import cli
from messageboard.agent import config


@pytest.fixture
def agent_toml(tmp_path, monkeypatch):
    path = tmp_path / "agent.toml"
    monkeypatch.setattr(config, "CONFIG_PATH", path)
    monkeypatch.setattr(cli, "_trust_devices", lambda named, ask: None)    # its own tests: test_cli_tree
    return path


def init(*extra):
    cli.main(["agent", "init", "--server", "https://core.example", "--token", "mb_x", *extra])


def test_init_writes_the_root_it_is_given(agent_toml, tmp_path):
    (tmp_path / "work").mkdir()
    init("--root", str(tmp_path / "work"))
    assert config.load(agent_toml).root == tmp_path / "work"


def test_init_with_nobody_at_the_terminal_needs_a_root(agent_toml, monkeypatch):
    monkeypatch.setattr("sys.stdin", io.StringIO(""))
    with pytest.raises(SystemExit, match="pass --root"):
        init()
    assert not agent_toml.exists()


def test_init_asks_for_the_root(agent_toml, tmp_path, monkeypatch):
    (tmp_path / "work").mkdir()
    stdin = io.StringIO(f"{tmp_path / 'work'}\n")
    stdin.isatty = lambda: True
    monkeypatch.setattr("sys.stdin", stdin)
    init()
    assert config.load(agent_toml).root == tmp_path / "work"


def test_init_refuses_a_folder_that_is_not_there(agent_toml, tmp_path):
    with pytest.raises(SystemExit, match="no folder at"):
        init("--root", str(tmp_path / "missing"))
    assert not agent_toml.exists()


def test_setup_local_asks_before_it_makes_a_token(agent_toml, tmp_path, monkeypatch):
    made = []
    monkeypatch.setattr(cli, "create_token", lambda *a: made.append(a) or "mb_t")
    monkeypatch.setattr("sys.stdin", io.StringIO(""))
    with pytest.raises(SystemExit, match="pass --root"):
        cli.main(["setup-local", "--data", str(tmp_path / "data")])
    assert made == [] and not agent_toml.exists()


def test_init_node_name_is_the_files_own(agent_toml, tmp_path):
    """`init --node render-2`: the name goes before agent.toml's first table. Appended after the
    template's `[[rules]]` it was that rule's key, and the node kept the hostname (thread 4740 [4785])."""
    cli.main(["init", "--node", "render-2", "--server", "https://core.example", "--token", "mb_x",
              "--root", str(tmp_path), "--no-service"])
    assert config.load(agent_toml).name == "render-2"
    assert "[[rules]]" in agent_toml.read_text()
    cli.main(["init", "--node", "render-3", "--server", "https://core.example", "--token", "mb_x",
              "--root", str(tmp_path), "--no-service", "--force"])
    assert config.load(agent_toml).name == "render-3" and agent_toml.read_text().count("name =") == 1


def test_init_needs_a_server_and_token(agent_toml, tmp_path):
    with pytest.raises(SystemExit, match="needs --server"):
        cli.main(["init", "--root", str(tmp_path), "--no-service"])
    assert not agent_toml.exists()
