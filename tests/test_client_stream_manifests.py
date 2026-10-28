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
    for protocol in ("grok-stream", "zcode-stream"):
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
    for protocol in ("grok-stream", "zcode-stream"):
        with pytest.raises(ValueError):
            client(protocol=protocol, run={"args": [], "prompt": "stdin"})


def test_both_release_asset_platform_conventions_work():
    for asset in ("vendor-{platform}.tar.gz", "vendor-{triple}.tar.gz"):
        assert ClientInstall.model_validate({"from": "release", "repo": "vendor/cli", "asset": asset}).asset == asset
