"""What an extension needs from a person (MB-154, James in thread 2255 [2737]): its manifest has a form
([[credentials]]), the node says how many this machine holds and raises a health part while it's short, and
the apps draw the form from what the node reports. Rota's Claude accounts are the first."""

import re
import types

import pytest

from messageboard.agent import health
from messageboard.agent.config import AgentConfig
from messageboard.agent.extensions import NodeExtensions
from messageboard.agent.client import ServerError
from messageboard.extensions.manifest import ManifestError, parse

from .test_extensions import MINIMAL
from .test_health import node  # noqa: F401  (a fixture)

FORM = '''
[permissions]
secrets = ["accounts.*"]

[[credentials]]
id = "account"
title = "Claude account"
help = "Run `claude setup-token` signed in as the account, and paste the token it prints."
item = "accounts.{label}"
value = "sk-ant-oat\\\\d+-[A-Za-z0-9_-]{20,}"
placeholder = "sk-ant-oat01-…"
'''


def manifest(extra=FORM):
    return parse(MINIMAL.replace("demo", "accounts") + extra)


def test_the_form_is_data_the_manifest_checks():
    c = manifest().credentials[0]
    assert (c.id, c.labelled, c.needed) == ("account", True, 1)
    assert c.matches("accounts.work") and not c.matches("accounts.") and not c.matches("other.work")
    for old, new, why in (('item = "accounts.{label}"', 'item = "other.{label}"', "must be accounts."),
                          ('secrets = ["accounts.*"]', 'secrets = ["accounts.key"]', "must cover accounts.{label}"),
                          ('value = "sk-ant', 'value = "(sk-ant', "isn't a regular expression")):
        with pytest.raises(ManifestError, match=re.escape(why)):
            manifest(FORM.replace(old, new))
    with pytest.raises(ManifestError, match="appears twice"):
        manifest(FORM + FORM.split("\n\n", 1)[1])            # the same [[credentials]] block again


class Core:
    def __init__(self, names):
        self.names, self.fail = names, False

    def vault_names(self, prefix, machine):
        if self.fail:
            raise ServerError("GET /v1/node/vault -> 403: accounts isn't installed on studio")
        assert machine == "studio"
        return [n for n in self.names if n.startswith(prefix)]


@pytest.fixture
def jobs(tmp_path):
    pkg = tmp_path / "installed" / "accounts"
    (pkg / "accounts").mkdir(parents=True)
    (pkg / "extension.toml").write_text(MINIMAL.replace("demo", "accounts") + FORM)
    (pkg / "accounts" / "__main__.py").write_text("from pointman_extension import Extension\nExtension().run()\n")
    core = Core([])
    cfg = AgentConfig(server="http://x", token="t", root=tmp_path, name="studio", extensions=["accounts"],
                      extensions_dir=str(tmp_path / "installed"))
    j = NodeExtensions(cfg, tmp_path / "state", client=core, publisher=None, finish=lambda *a, **k: None,
                       cancelled=lambda rid: False)
    j.start()
    assert j.hosts["accounts"].wait_ready(20), j.hosts["accounts"].error
    yield types.SimpleNamespace(jobs=j, core=core)
    j.stop()


def test_the_node_counts_them_and_reports_the_form(jobs):
    j, core = jobs.jobs, jobs.core
    # before core will say (no health report has it installed yet): not known, not "none"
    core.fail = True
    assert j.refresh_credentials() is False and j.status()[0]["credentials"][0]["have"] is None
    core.fail = False
    assert j.refresh_credentials() is True
    form = j.status()[0]["credentials"][0]
    assert (form["id"], form["item"], form["have"], form["needed"]) == ("account", "accounts.{label}", 0, 1)
    assert form["title"] == "Claude account" and form["placeholder"] == "sk-ant-oat01-…"
    core.names += ["accounts.work", "accounts.spare", "other.thing"]
    assert j.refresh_credentials() is True and j.status()[0]["credentials"][0]["have"] == 2
    assert j.refresh_credentials() is False                      # nothing new: nothing changed


def test_health_asks_until_there_is_one(node):  # noqa: F811
    host = node.ext_jobs.hosts["swap"]
    host.manifest.credentials = manifest().credentials
    node.ext_jobs.have = {}
    assert "extension/swap/account" not in {p["id"] for p in node.check()}     # not counted yet: no alert
    node.ext_jobs.have = {"swap": {"account": 0}}
    got = {p["id"]: p for p in node.check()}["extension/swap/account"]
    # named with its extension, which it stands without in Needs you
    assert (got["kind"], got["parent"], got["needs"], got["name"]) == ("credential", "extension/swap", ["auth"],
                                                                        "Swap: Claude account")
    assert got["why"] == "No Claude account yet: /swap add in any thread"
    # fixed from the CLI or Machines: the form is in the apps
    msg, result = node.fix("extension/swap/account", "auth", False, {"id": 1})
    assert result == {"form": "swap/account"} and "/swap add" in msg
    node.ext_jobs.have = {"swap": {"account": 1}}
    assert "extension/swap/account" not in {p["id"] for p in node.check()}


def test_pointman_node_add_says_what_it_needs(tmp_path, monkeypatch, capsys):
    from messageboard import cli
    pkg = tmp_path / "accounts"
    pkg.mkdir()
    (pkg / "extension.toml").write_text(MINIMAL.replace("demo", "accounts") + FORM)
    monkeypatch.setattr("messageboard.agent.extensions.add_local", lambda folder, cfg, state: "Demo 0.1.0 added")
    monkeypatch.setattr("messageboard.agent.config.load", lambda: None)
    cli.cmd_node_add(types.SimpleNamespace(source=str(pkg)))
    out = capsys.readouterr().out
    assert "It needs a Claude account: in the apps, /accounts add in any thread" in out
    assert "claude setup-token" in out
