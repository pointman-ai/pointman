"""Pure manifest contracts for isolated turn-at-a-time stream clients."""
import pytest

from messageboard.extensions.manifest import Client, ClientInstall, ClientMcp, ClientInstructions, ClientRun


def client(**changes):
    return Client.model_validate({
        "binaries": ["vendor"], "protocol": "grok-stream", "home_env": "HOME",
        "install": {"from": "release", "repo": "vendor/cli", "asset": "vendor-{platform}.tar.gz"},
        "run": {"args": ["-p", "{prompt}"], "env": {"VENDOR_HOME": "{home}/.vendor"}},
        "mcp": {"via": "config-file", "file": ".vendor/config.json", "key": "mcp.servers", "settings": {"features": {"mcp": True}}},
        "instructions": {"via": "file", "file": ".vendor/AGENTS.md"}, **changes,
    })


def test_stream_clients_have_explicit_isolated_paths():
    for protocol in ("grok-stream", "zcode-stream", "opencode-stream"):
        c = client(protocol=protocol)
        assert c.run.env["VENDOR_HOME"] == "{home}/.vendor"
        assert c.mcp.key == "mcp.servers"


@pytest.mark.parametrize("path", ["/abs/config.json", "../config.json", ".vendor/../config.json", "./config.json", ".vendor//config.json"])
def test_hidden_config_paths_still_cannot_escape_home(path):
    with pytest.raises(ValueError):
        ClientMcp(via="config-file", file=path, key="servers")
    with pytest.raises(ValueError):
        ClientInstructions(via="file", file=path)


@pytest.mark.parametrize("env", [{"BAD-NAME": "x"}, {"VENDOR_HOME": "{folder}"}, {"VENDOR_HOME": "a\0b"}])
def test_run_environment_names_and_placeholders_are_checked(env):
    with pytest.raises(ValueError):
        ClientRun(args=["{prompt}"], env=env)


def test_home_placeholder_needs_an_isolated_home():
    with pytest.raises(ValueError, match="home_env"):
        client(home_env=None, mcp={"via": "none"}, instructions={"via": "prompt"})


def test_streams_require_an_argv_prompt():
    for protocol in ("grok-stream", "zcode-stream", "opencode-stream"):
        with pytest.raises(ValueError):
            client(protocol=protocol, run={"args": [], "prompt": "stdin"})


def test_opencode_keeps_machine_sign_in_and_cannot_accept_a_vault_key():
    c = client(protocol="opencode-stream", home_env="HOME",
               run={"args": ["run", "--standalone", "--format", "json", "{session}", "{model}", "{prompt}"],
                    "new_session": ["--session", "{value}"], "resume": ["--session", "{value}"],
                    "model": ["--model", "{value}"],
                    "env": {"OPENCODE_DISABLE_PROJECT_CONFIG": "1"}})
    assert c.key is None
    assert c.run.new_session == c.run.resume == ["--session", "{value}"]
    with pytest.raises(ValueError, match="isolated HOME"):
        client(protocol="opencode-stream", home_env="XDG_CONFIG_HOME")
    with pytest.raises(ValueError, match="client.key"):
        client(protocol="opencode-stream", key={"secret": "vendor.key", "env": "VENDOR_KEY"})
    with pytest.raises(ValueError, match="live"):
        client(protocol="opencode-stream", live=True)
    with pytest.raises(ValueError, match="prompt"):
        client(protocol="opencode-stream", run={"args": ["run"]})


def test_both_release_asset_platform_conventions_work():
    for asset in ("vendor-{platform}.tar.gz", "vendor-{triple}.tar.gz"):
        assert ClientInstall.model_validate({"from": "release", "repo": "vendor/cli", "asset": asset}).asset == asset


def test_key_delivery_has_one_destination_and_requires_isolation():
    from messageboard.extensions.manifest import ClientKey
    assert ClientKey(secret="grok.key", env="XAI_API_KEY").env == "XAI_API_KEY"
    for values in (
        {"secret": "grok.key"},
        {"secret": "grok.key", "env": "bad-name"},
        {"secret": "grok.key", "env": "XAI_API_KEY", "file": "key.json"},
        {"secret": "grok.key", "file": "../key.json", "env_file": "CONFIG", "path": "/key"},
    ):
        with pytest.raises(ValueError):
            ClientKey.model_validate(values)
    with pytest.raises(ValueError, match="home_env"):
        client(home_env=None, run={"args": ["{prompt}"]}, mcp={"via": "none"}, instructions={"via": "prompt"},
               key={"secret": "vendor.key", "file": "key.json", "env_file": "CONFIG", "path": "/key"})


def test_client_forms_need_only_their_own_declared_key():
    from messageboard.extensions.manifest import parse, ManifestError
    source = '''[extension]
id="vendor"
name="Vendor"
version="0.1.0"
publisher="aurelio"
summary="A client"
[client]
binaries=["vendor"]
protocol="text"
[client.install]
from="npm"
package="vendor"
[client.run]
args=["{prompt}"]
[client.key]
secret="vendor.key"
env="VENDOR_KEY"
[permissions]
secrets=["vendor.key"]
[[credentials]]
id="key"
title="Vendor key"
item="vendor.key"
[[commands]]
kind="vendor.add"
title="Add key"
slash="add"
form="key"
params={type="object"}
'''
    assert parse(source).commands[0].form == "key"
    for bad in (source.replace('secret="vendor.key"', 'secret="other.key"'),
                source.replace('secrets=["vendor.key"]', 'secrets=[]'),
                source.replace('[client.key]\nsecret="vendor.key"\nenv="VENDOR_KEY"\n', ''),
                source.replace('form="key"', ''),
                source + '\n[[commands]]\nkind="vendor.run"\ntitle="Run"\nparams={type="object"}\n',
                source.replace('item="vendor.key"', 'item="vendor.key"\nsign_in=true')):
        with pytest.raises(ManifestError):
            parse(bad)
