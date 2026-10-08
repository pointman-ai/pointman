"""The person's token in the Keychain (MB-270; James, thread 2800 [3968]): agents run as the person, so a
token in agent.toml is one any of them can read. In the Keychain with no app trusted, macOS asks the person
each time something reads it. These never reach the real Keychain (conftest): `run` is a fake."""

import subprocess
import types

import pytest

from messageboard import cli
from messageboard.agent import config, keychain


class FakeSecurity:
    """`security`, holding items in a dict; records each call and what went in on stdin."""

    def __init__(self):
        self.items, self.calls = {}, []

    def __call__(self, argv, input=None, **kw):
        self.calls.append((argv, input))
        done = lambda code, out="": subprocess.CompletedProcess(argv, code, out, "")  # noqa: E731
        if argv[:2] == ["security", "-i"]:
            words = input.split()
            self.items[(words[2], words[4])] = (words[8], words[6])
            return done(0)
        key = (argv[argv.index("-s") + 1], argv[argv.index("-a") + 1])
        if argv[1] == "delete-generic-password":
            return done(0 if self.items.pop(key, None) else 44)
        if key not in self.items:
            return done(44)
        return done(0, self.items[key][0] + "\n" if "-w" in argv else "attributes")


@pytest.fixture
def security(monkeypatch):
    fake = FakeSecurity()
    monkeypatch.setattr(keychain, "available", lambda: True)
    for name in ("has", "save", "read", "forget"):
        monkeypatch.setattr(getattr(keychain, name), "__defaults__", (fake,))
    return fake


def test_the_token_goes_in_on_stdin_trusting_no_app(security):
    keychain.save("https://core.example", "mb_secret-1")
    assert all("mb_secret-1" not in " ".join(argv) for argv, _ in security.calls)      # never in arguments
    (_, stdin), = [c for c in security.calls if c[0] == ["security", "-i"]]
    assert '-T ""' in stdin and "-s ai.pointman.person -a https://core.example" in stdin
    assert security.items[("ai.pointman.person", "https://core.example")] == ("mb_secret-1", '""')
    with pytest.raises(ValueError):
        keychain.save("https://core.example", "mb_x\n-T /usr/bin/security")


def test_reading_asks_only_when_theres_a_token(security, capsys):
    assert keychain.read("https://core.example") is None
    assert not any("-w" in argv for argv, _ in security.calls)                         # no prompt for nothing
    keychain.save("https://core.example", "mb_secret-1")
    assert keychain.read("https://core.example") == "mb_secret-1"
    assert "click Allow if you ran this (never Always Allow)" in capsys.readouterr().err
    assert keychain.forget("https://core.example") and not keychain.has("https://core.example")


def cfg(**kw):
    return types.SimpleNamespace(server="https://core.example", admin_token="", **kw)


def test_commands_that_act_as_you_take_the_keychains_token(security, capsys):
    with pytest.raises(SystemExit, match="pointman token keep"):
        cli.person_token(cfg(), "pointman secrets")
    keychain.save("https://core.example", "mb_secret-1")
    assert cli.person_token(cfg(), "pointman secrets") == "mb_secret-1"
    assert cli.has_person_token(cfg())
    # agent.toml's still works, with a word on why it shouldn't be there
    assert cli.person_token(types.SimpleNamespace(server="https://core.example", admin_token="mb_old"), "x") == "mb_old"
    assert "can be read by any agent here" in capsys.readouterr().err


def test_off_a_mac_its_asked_for_and_never_kept(monkeypatch):
    monkeypatch.setattr("sys.stdin.isatty", lambda: False)
    with pytest.raises(SystemExit, match="give your token when asked"):
        cli.person_token(cfg(), "pointman secrets")
    monkeypatch.setattr("sys.stdin.isatty", lambda: True)
    monkeypatch.setattr("getpass.getpass", lambda prompt: "mb_typed")
    assert cli.person_token(cfg(), "pointman secrets") == "mb_typed"
    assert not cli.has_person_token(cfg())


def test_token_keep_moves_agent_tomls_admin_token_into_the_keychain(security, tmp_path, monkeypatch, capsys):
    toml = tmp_path / "agent.toml"
    toml.write_text('server = "https://core.example"\ntoken = "pointman_node"\nroot = "~/x"\n'
                    'admin_token = "mb_secret-1"\nprojects_token = "mbp_apply"\n')
    monkeypatch.setattr(config, "CONFIG_PATH", toml)
    cli.main(["token", "keep"])
    assert security.items[("ai.pointman.person", "https://core.example")][0] == "mb_secret-1"
    assert toml.read_text() == 'server = "https://core.example"\ntoken = "pointman_node"\nroot = "~/x"\nprojects_token = "mbp_apply"\n'
    assert "never Always Allow" in capsys.readouterr().out
    # with none in agent.toml it asks; forget takes it out
    monkeypatch.setattr("getpass.getpass", lambda prompt: "mb_secret-2")
    cli.main(["token", "keep"])
    assert security.items[("ai.pointman.person", "https://core.example")][0] == "mb_secret-2"
    cli.main(["token", "forget"])
    assert not security.items


def test_pointman_projects_applies_with_agent_tomls_projects_token(tmp_path, monkeypatch):
    toml = tmp_path / "agent.toml"
    toml.write_text('server = "https://core.example"\ntoken = "pointman_node"\nroot = "~/x"\nprojects_token = "mbp_apply"\n')
    monkeypatch.setattr(config, "CONFIG_PATH", toml)
    monkeypatch.delenv("POINTMAN_TOKEN", raising=False)
    monkeypatch.delenv("MB_TOKEN", raising=False)
    assert cli._projects_token() == "mbp_apply"
