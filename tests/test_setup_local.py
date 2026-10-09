"""`pointman setup-local` asks which folder a machine publishes, rather than assuming James's (MB-169),
and writes agent.toml with the Python `pointman`'s own copy of its template (MB-328 part 3)."""

import io

import pytest

from messageboard import cli, local


@pytest.fixture
def agent_toml(tmp_path, monkeypatch):
    path = tmp_path / "agent.toml"
    monkeypatch.setattr(local, "CONFIG_PATH", path)
    return path


def test_setup_local_asks_before_it_makes_a_token(agent_toml, tmp_path, monkeypatch):
    made = []
    monkeypatch.setattr(cli, "create_token", lambda *a: made.append(a) or "mb_t")
    monkeypatch.setattr("sys.stdin", io.StringIO(""))
    with pytest.raises(SystemExit, match="pass --root"):
        cli.main(["core", "setup-local", "--data", str(tmp_path / "data")])
    assert made == [] and not agent_toml.exists()


def test_setup_local_writes_agent_toml_for_the_local_core(agent_toml, tmp_path, monkeypatch, capsys):
    (tmp_path / "work").mkdir()
    monkeypatch.setattr(cli, "create_token", lambda data, name, role: role == "daemon" and "mb_daemon")
    cli.main(["core", "setup-local", "--data", str(tmp_path / "data"), "--root", str(tmp_path / "work"), "--port", "9876"])
    got = local.load(agent_toml)
    assert (got.server, got.token, got.admin_token) == ("http://localhost:9876", "mb_daemon", "")
    assert f'root = "{tmp_path / "work"}"' in agent_toml.read_text() and "[[rules]]" in agent_toml.read_text()
    assert agent_toml.stat().st_mode & 0o777 == 0o600
    out = capsys.readouterr().out
    assert "pointman launchd install" in out and "install-macos.sh" in out
    with pytest.raises(SystemExit, match="already exists"):
        cli.main(["core", "setup-local", "--data", str(tmp_path / "data"), "--root", str(tmp_path / "work")])
