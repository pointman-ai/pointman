"""Vault secrets for an extension on a node (MB-106, thread 2255 [2689]): its manifest names them, or a prefix
(`rota.*`); the node lists only the names that covers (`secret.list`) and opens one with the machine's key
(`secret.get`), from the seal core keeps for this machine. Nothing else in the vault reaches it."""

import textwrap
import types

import pytest

from messageboard.agent import vault
from messageboard.agent.config import AgentConfig
from messageboard.agent.extensions import NodeExtensions
from messageboard.extensions.host import ExtensionError
from messageboard.extensions.manifest import ManifestError, parse

from .test_extensions import MINIMAL

SECRETS = '\n[permissions]\nsecrets = ["accounts.*", "shared-key"]\n'
TOKEN = "sk-ant-oat01-" + "w" * 40


def test_the_manifest_names_secrets_or_a_prefix():
    perms = parse(MINIMAL + SECRETS).permissions
    assert perms.allows_secret("accounts.work") and perms.allows_secret("shared-key")
    assert not perms.allows_secret("accounts") and not perms.allows_secret("accounts.") \
        and not perms.allows_secret("other.work") and not perms.allows_secret("shared-key.x")
    for bad in ("*", "accounts*", "Accounts.*", "a.*.b"):
        with pytest.raises(ManifestError, match="permissions.secrets"):
            parse(MINIMAL + SECRETS.replace('"accounts.*"', f'"{bad}"'))


class Core:
    """What core holds for this machine: a seal of each vault item it was given."""

    def __init__(self, key):
        self.items = {"accounts.work": (11, TOKEN), "accounts.spare": (12, "sk-ant-oat01-" + "s" * 40),
                      "github.token": (13, "ghp_secret")}
        self.public = vault.public_key(key)
        self.opened = []

    def vault_names(self, prefix, machine):
        assert machine == "studio"
        return [n for n in self.items if n.startswith(prefix)]

    def vault_item(self, name, machine):
        assert machine == "studio"
        self.opened.append(name)
        if name not in self.items:
            return None
        sid, value = self.items[name]
        return {"name": name, "secret": sid, "version": 1, "sealed": vault.seal(value.encode(), self.public, sid)}


@pytest.fixture
def node(tmp_path):
    key = vault.load_key(tmp_path / "machine.key")
    pkg = tmp_path / "installed" / "accounts"
    (pkg / "accounts").mkdir(parents=True)
    (pkg / "extension.toml").write_text(MINIMAL.replace("demo", "accounts") + SECRETS)
    (pkg / "accounts" / "__main__.py").write_text(textwrap.dedent("""
        from pointman_extension import Extension
        ext = Extension()

        @ext.command("accounts.go")
        def go(job):
            if job.params.get("name"):
                try:
                    return {"value": ext.secret(job.params["name"])}
                except RuntimeError as e:
                    return {"refused": str(e)}
            names = ext.request("secret.list", {"prefix": job.params.get("prefix", "accounts.")})["names"]
            return {"names": names, "first": ext.secret(names[0]) if names else None}

        ext.run()
        """))
    core = Core(key)
    cfg = AgentConfig(server="http://x", token="t", root=tmp_path, name="studio", extensions=["accounts"],
                      extensions_dir=str(tmp_path / "installed"))
    held = {"key": key}
    jobs = NodeExtensions(cfg, tmp_path / "state", client=core, publisher=None, finish=lambda *a, **k: None,
                          cancelled=lambda rid: False, key=lambda: held["key"])
    jobs.start()
    host = jobs.hosts["accounts"]
    assert host.wait_ready(20), host.error
    yield types.SimpleNamespace(jobs=jobs, host=host, core=core, held=held)
    jobs.stop()


def test_an_extension_lists_and_opens_only_what_its_manifest_covers(node):
    got = node.host.run("accounts.go", {}, timeout=60).result
    # github.token is in the vault for this machine, but not the extension's
    assert got == {"names": ["accounts.spare", "accounts.work"], "first": "sk-ant-oat01-" + "s" * 40}
    assert node.core.opened == ["accounts.spare"]
    refused = node.host.run("accounts.go", {"name": "github.token"}, timeout=60).result
    assert "may not use the secret 'github.token'" in refused["refused"] and "ghp_" not in str(refused)
    assert node.core.opened == ["accounts.spare"]          # refused before core was even asked
    assert node.host.run("accounts.go", {"name": "accounts.work"}, timeout=60).result == {"value": TOKEN}


def test_without_the_machine_key_nothing_opens(node):
    node.held["key"] = None
    with pytest.raises(ExtensionError, match="key for secrets isn't set up yet"):
        node.jobs._open_secret("accounts.work")
    node.held["key"] = vault.load_key(node.jobs.state_dir / "k")
    with pytest.raises(ExtensionError, match="has no seal of accounts.missing"):
        node.jobs._open_secret("accounts.missing")
