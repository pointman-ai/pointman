"""`pointman secrets add | list | remove` (James, thread 2255 [3329]–[3333]): the vault as you from the
command line, the same as `/secrets add` in the apps. The value is sealed on this machine, to each
approved machine's key, so core only ever holds sealed copies, which that machine's node opens."""

import io
import types

import pytest
from fastapi.testclient import TestClient

from messageboard import cli
from messageboard.agent import config
from messageboard.agent import vault as node_vault
from messageboard.server import db
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_server import make_token

REAL = cli.RemoteAdmin


@pytest.fixture
def vault_cli(env, monkeypatch, tmp_path):  # noqa: F811
    """A board with studio's key approved, and `pointman` acting with James's admin token."""
    c, mac = env["client"], env["mac"]
    key = node_vault.load_key(tmp_path / "studio.key")
    c.put("/api/agent/machine-key", headers=mac, json={"machine": "studio", "public_key": node_vault.public_key(key)})
    fp = node_vault.fingerprint(node_vault.public_key(key))
    assert c.post("/v1/workspaces/ws_1/commands/run", json={"text": f"/machine approve studio {fp}"},
                  headers=env["james"]).status_code == 200
    admin = make_token(env["data"], "james", "admin", "human")
    monkeypatch.setattr(config, "load", lambda *a, **k: types.SimpleNamespace(server="http://testserver", admin_token="t"))
    monkeypatch.setattr(cli, "RemoteAdmin", lambda server, token: REAL(server, "", http=TestClient(env["app"], headers=admin)))
    return {**env, "key": key, "db": db.connect(env["data"] / "board.db")}


def opened(v, name):
    """What studio's node would get for `name`'s current version: its sealed copy, opened with studio's key."""
    sid, sealed = v["db"].execute("""SELECT s.id, x.sealed FROM secrets s JOIN secret_seals x ON x.secret_id = s.id
                                     WHERE s.item = ? AND x.machine = 'studio' ORDER BY s.id DESC LIMIT 1""",
                                  (name,)).fetchone()
    return node_vault.environment(node_vault.unseal(sealed, v["key"], sid))


def test_add_seals_it_here_and_core_never_has_the_value(vault_cli, capsys):
    cli.main(["secrets", "add", "GRAFANA_API_KEY", "glc_not_for_core", "--access", "@scene"])
    assert capsys.readouterr().out.strip() == ("Stored GRAFANA_API_KEY (version 1), sealed to studio. "
                                               "Core never had the value.")
    assert opened(vault_cli, "GRAFANA_API_KEY") == {"GRAFANA_API_KEY": "glc_not_for_core"}
    for table in ("secrets", "secret_seals", "vault_items", "audit"):
        assert "glc_not_for_core" not in repr([tuple(r) for r in vault_cli["db"].execute(f"SELECT * FROM {table}")])
    cli.main(["secrets", "list"])
    assert capsys.readouterr().out.split() == ["GRAFANA_API_KEY", "v1", "for", "@james,", "@scene", "on", "studio"]
    # scene may use it: the item is for it
    item = vault_cli["client"].get("/v1/workspaces/ws_1/secrets/GRAFANA_API_KEY", headers=vault_cli["scene"]).json()
    assert item["access"] == ["james", "scene"] and item["version"] == 1


def test_a_value_piped_in_or_asked_for(vault_cli, monkeypatch, capsys):
    monkeypatch.setattr("sys.stdin", io.StringIO("from-a-pipe\n"))
    cli.main(["secrets", "add", "PIPED"])
    assert opened(vault_cli, "PIPED") == {"PIPED": "from-a-pipe"}          # less the newline echo adds
    tty = io.StringIO()
    tty.isatty = lambda: True
    monkeypatch.setattr("sys.stdin", tty)
    monkeypatch.setattr("getpass.getpass", lambda prompt: "typed-hidden")
    cli.main(["secrets", "add", "ASKED"])
    assert opened(vault_cli, "ASKED") == {"ASKED": "typed-hidden"}
    monkeypatch.setattr("getpass.getpass", lambda prompt: "")
    with pytest.raises(SystemExit, match="no value"):
        cli.main(["secrets", "add", "EMPTY"])


def test_remove_and_the_old_name(vault_cli, monkeypatch, capsys):
    cli.main(["secrets", "add", "OLD_KEY", "x"])
    cli.main(["secrets", "remove", "OLD_KEY"])
    assert "Removed OLD_KEY: nothing can use it any more." in capsys.readouterr().out
    cli.main(["secrets", "list"])
    assert capsys.readouterr().out.strip() == "no secrets yet"
    ran = []
    monkeypatch.setattr(cli, "cmd_vault", ran.append)
    cli.main(["vault", "run", "tkt_abc", "--", "env"])                   # agents' `vault run` keeps working
    cli.main(["secrets", "run", "tkt_abc", "--", "env"])
    assert [(a.ticket, a.command) for a in ran] == [("tkt_abc", ["env"])] * 2


def test_an_agents_token_cant(vault_cli, monkeypatch):
    monkeypatch.setattr(cli, "RemoteAdmin",
                        lambda server, token: REAL(server, "", http=TestClient(vault_cli["app"], headers=vault_cli["scene"])))
    with pytest.raises(SystemExit, match="server: "):
        cli.main(["secrets", "add", "SNEAKY", "x"])


def test_allow_and_disallow_someone_on_a_stored_secret(vault_cli, capsys):
    """MB-243 (James, thread 649 [3401]): who may use a secret that's stored already, from the terminal."""
    cli.main(["secrets", "add", "DEER_API_KEY", "x"])
    capsys.readouterr()
    cli.main(["secrets", "allow", "DEER_API_KEY", "@scene", "editor"])
    out = capsys.readouterr().out
    assert out.startswith("@scene, @editor may use DEER_API_KEY. It's for @james, @scene, @editor now.")
    cli.main(["secrets", "disallow", "DEER_API_KEY", "@editor"])
    assert "@editor can no longer use DEER_API_KEY. It's for @james, @scene now." in capsys.readouterr().out
    with pytest.raises(SystemExit, match="server: "):
        cli.main(["secrets", "allow", "DEER_API_KEY", "@nobody-here"])
