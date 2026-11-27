"""Pure manifest contracts for isolated turn-at-a-time stream harnesses."""
import pytest

from messageboard.extensions.manifest import Harness, HarnessInstall, HarnessMcp, HarnessInstructions, HarnessRun


def harness(**changes):
    return Harness.model_validate({
        "binaries": ["vendor"], "protocol": "grok-stream", "home_env": "HOME",
        "install": {"from": "release", "repo": "vendor/cli", "asset": "vendor-{platform}.tar.gz"},
        "run": {"args": ["-p", "{prompt}"], "env": {"VENDOR_HOME": "{home}/.vendor"}},
        "mcp": {"via": "config-file", "file": ".vendor/config.json", "key": "mcp.servers", "settings": {"features": {"mcp": True}}},
        "instructions": {"via": "file", "file": ".vendor/AGENTS.md"}, **changes,
    })


def test_stream_harnesses_have_explicit_isolated_paths():
    for protocol in ("grok-stream", "zcode-stream", "opencode-stream", "vibe-stream", "agy-stream"):
        c = harness(protocol=protocol)
        assert c.run.env["VENDOR_HOME"] == "{home}/.vendor"
        assert c.mcp.key == "mcp.servers"


@pytest.mark.parametrize("path", ["/abs/config.json", "../config.json", ".vendor/../config.json", "./config.json", ".vendor//config.json"])
def test_hidden_config_paths_still_cannot_escape_home(path):
    with pytest.raises(ValueError):
        HarnessMcp(via="config-file", file=path, key="servers")
    with pytest.raises(ValueError):
        HarnessInstructions(via="file", file=path)


@pytest.mark.parametrize("env", [{"BAD-NAME": "x"}, {"VENDOR_HOME": "{folder}"}, {"VENDOR_HOME": "a\0b"}])
def test_run_environment_names_and_placeholders_are_checked(env):
    with pytest.raises(ValueError):
        HarnessRun(args=["{prompt}"], env=env)


def test_home_placeholder_needs_an_isolated_home():
    with pytest.raises(ValueError, match="home_env"):
        harness(home_env=None, mcp={"via": "none"}, instructions={"via": "prompt"})


def test_streams_require_an_argv_prompt():
    for protocol in ("grok-stream", "zcode-stream", "opencode-stream", "vibe-stream", "agy-stream"):
        with pytest.raises(ValueError):
            harness(protocol=protocol, run={"args": [], "prompt": "stdin"})


def test_opencode_keeps_machine_sign_in_and_cannot_accept_a_vault_key():
    c = harness(protocol="opencode-stream", home_env="HOME",
               run={"args": ["run", "--standalone", "--format", "json", "{session}", "{model}", "{prompt}"],
                    "new_session": ["--session", "{value}"], "resume": ["--session", "{value}"],
                    "model": ["--model", "{value}"],
                    "env": {"OPENCODE_DISABLE_PROJECT_CONFIG": "1"}})
    assert c.key is None
    assert c.run.new_session == c.run.resume == ["--session", "{value}"]
    with pytest.raises(ValueError, match="isolated HOME"):
        harness(protocol="opencode-stream", home_env="XDG_CONFIG_HOME")
    with pytest.raises(ValueError, match="harness.key"):
        harness(protocol="opencode-stream", key={"secret": "vendor.key", "env": "VENDOR_KEY"})
    with pytest.raises(ValueError, match="live"):
        harness(protocol="opencode-stream", live=True)
    with pytest.raises(ValueError, match="prompt"):
        harness(protocol="opencode-stream", run={"args": ["run"]})


def test_both_release_asset_platform_conventions_work():
    for asset in ("vendor-{platform}.tar.gz", "vendor-{triple}.tar.gz"):
        assert HarnessInstall.model_validate({"from": "release", "repo": "vendor/cli", "asset": asset}).asset == asset


def test_key_delivery_has_one_destination_and_requires_isolation():
    from messageboard.extensions.manifest import HarnessKey
    assert HarnessKey(secret="grok.key", env="XAI_API_KEY").env == "XAI_API_KEY"
    for values in (
        {"secret": "grok.key"},
        {"secret": "grok.key", "env": "bad-name"},
        {"secret": "grok.key", "env": "XAI_API_KEY", "file": "key.json"},
        {"secret": "grok.key", "file": "../key.json", "env_file": "CONFIG", "path": "/key"},
    ):
        with pytest.raises(ValueError):
            HarnessKey.model_validate(values)
    with pytest.raises(ValueError, match="home_env"):
        harness(home_env=None, run={"args": ["{prompt}"]}, mcp={"via": "none"}, instructions={"via": "prompt"},
               key={"secret": "vendor.key", "file": "key.json", "env_file": "CONFIG", "path": "/key"})


def test_harness_forms_need_only_their_own_declared_key():
    from messageboard.extensions.manifest import parse, ManifestError
    source = '''[extension]
id="vendor"
name="Vendor"
version="0.1.0"
publisher="aurelio"
summary="A harness"
[harness]
binaries=["vendor"]
protocol="text"
[harness.install]
from="npm"
package="vendor"
[harness.run]
args=["{prompt}"]
[harness.key]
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
                source.replace('[harness.key]\nsecret="vendor.key"\nenv="VENDOR_KEY"\n', ''),
                source.replace('form="key"', ''),
                source + '\n[[commands]]\nkind="vendor.run"\ntitle="Run"\nparams={type="object"}\n',
                source.replace('item="vendor.key"', 'item="vendor.key"\nsign_in=true')):
        with pytest.raises(ManifestError):
            parse(bad)


def test_vibe_installs_from_pypi_and_takes_its_key_by_env():
    c = harness(protocol="vibe-stream", install={"from": "pypi", "package": "mistral-vibe"},
               key={"secret": "vibe.key", "env": "MISTRAL_API_KEY"},
               run={"args": ["-p", "{prompt}", "--output-dir", "{home}/.vibe/run", "{session}"],
                    "resume": ["--resume", "{value}"], "env": {"VIBE_HOME": "{home}/.vibe"}},
               mcp={"via": "config-file", "file": ".vibe/config.toml", "key": "mcp_servers",
                    "settings": {"enable_auto_update": False}})
    assert c.install.from_ == "pypi" and c.install.package == "mistral-vibe"
    assert c.key.env == "MISTRAL_API_KEY"
    with pytest.raises(ValueError, match="live"):
        harness(protocol="vibe-stream", live=True)


@pytest.mark.parametrize("package, ok", [("mistral-vibe", True), ("Mistral_Vibe.cli", True), ("@mistral/vibe", False),
                                         ("mistral-vibe==3.1.0", False), ("-vibe", False)])
def test_pypi_package_names_are_pypis_not_npms(package, ok):
    if ok:
        assert HarnessInstall.model_validate({"from": "pypi", "package": package}).package == package
    else:
        with pytest.raises(ValueError, match="PyPI package"):
            HarnessInstall.model_validate({"from": "pypi", "package": package})
    with pytest.raises(ValueError, match="needs package"):
        HarnessInstall.model_validate({"from": "pypi"})


def test_npm_package_names_are_still_checked():
    with pytest.raises(ValueError, match="npm package"):
        HarnessInstall.model_validate({"from": "npm", "package": "Not An Npm Name"})


UPDATER = "https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests/{goplatform}.json"


def test_antigravity_installs_from_its_update_manifest():
    c = harness(protocol="agy-stream", install={"from": "updater", "url": UPDATER, "asset": "antigravity"},
               run={"args": ["-p", "{prompt}", "--output-format", "stream-json", "{session}"],
                    "resume": ["--conversation", "{value}"]},
               mcp={"via": "config-file", "file": ".gemini/config/mcp_config.json", "key": "mcpServers"},
               sign_in={"how": "agy", "files": [".gemini/antigravity-cli/antigravity-oauth-token"],
                        "key": "token.refresh_token"})
    assert (c.install.from_, c.install.url, c.install.asset) == ("updater", UPDATER, "antigravity")
    assert c.sign_in.files == [".gemini/antigravity-cli/antigravity-oauth-token"]
    assert c.sign_in.key == "token.refresh_token"
    with pytest.raises(ValueError, match="sign_in.files"):
        harness(sign_in={"how": "agy", "files": ["../.ssh/id_ed25519"]})
    with pytest.raises(ValueError, match="key"):
        harness(sign_in={"how": "agy", "files": ["t"], "key": "token[0]"})


@pytest.mark.parametrize("install, error", [
    ({"from": "updater", "url": UPDATER}, "needs asset"),
    ({"from": "updater", "asset": "antigravity"}, "needs url"),
    ({"from": "updater", "url": UPDATER.replace("{goplatform}", "{platform}"), "asset": "a"}, "{goplatform}"),
    ({"from": "updater", "url": UPDATER, "asset": "bin/antigravity"}, "asset"),
    ({"from": "updater", "url": UPDATER, "asset": "a", "sha256": {"darwin-arm64": "0" * 64}}, "sha256 is only"),
])
def test_an_update_manifest_names_its_link_and_program(install, error):
    with pytest.raises(ValueError, match=error):
        HarnessInstall.model_validate(install)
