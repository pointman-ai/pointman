"""The Python `pointman` (MB-328 part 3): core's own commands only. A node's commands and the board's
verbs are the Rust `pointman`'s (node/src/cli/), which hands these on to this one; none of them needs
agent/, which goes with the Python node (MB-283)."""

import ast
import os
import subprocess
import sys
import textwrap
import types
from pathlib import Path

import pytest

from messageboard import cli, local

SRC = Path(cli.__file__).resolve().parents[1]

# every verb that stays, as core's image runs it and the Rust `pointman` passes it on (node/src/cli/)
KEPT = [[], ["serve"], ["token"], ["pair"], ["projects"], ["backup"], ["db"], ["db", "migrate-to-postgres"],
        ["storage"], ["setup-local"], ["launchd"], ["node", "service"], ["node", "service", "install"],
        ["core"], ["core", "serve"], ["core", "token"], ["core", "backup"], ["core", "db"], ["core", "storage"],
        ["core", "setup-local"], ["core", "ext"], ["core", "ext", "add"], ["core", "ext", "list"],
        ["core", "ext", "remove"]]


def test_every_verb_that_stays_runs_without_agent(tmp_path):
    """With messageboard.agent blocked, as once shipwright deletes it: each verb's --help, and `projects
    check` and `node service install` for real (a fresh process: this one has agent/ imported)."""
    ok = tmp_path / "MB.toml"
    ok.write_text('[project]\nkey = "MB"\ntitle = "Message Board"\n')
    script = textwrap.dedent(f"""
        import contextlib, io, sys
        sys.modules["messageboard.agent"] = None
        from messageboard import cli

        def run(argv):
            out = io.StringIO()
            try:
                with contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
                    cli.main(argv)
            except SystemExit as e:
                return e.code, out.getvalue()
            return None, out.getvalue()

        for verb in {KEPT!r}:
            code, out = run([*verb, "--help"])
            assert code == 0 and out.startswith("usage: pointman"), (verb, code, out)
        assert run(["projects", "check", {str(ok)!r}]) == (0, {str(ok) + ": ok" + chr(10)!r})
        code, _ = run(["node", "service", "install"])
        assert "Rust pointman's" in str(code), code
        assert not [m for m in sys.modules if m.startswith("messageboard.agent.")]
        print("ok")
    """)
    env = {**os.environ, "PYTHONPATH": str(SRC)}
    r = subprocess.run([sys.executable, "-c", script], capture_output=True, text=True, env=env, cwd=tmp_path,
                       timeout=120)
    assert r.returncode == 0 and r.stdout.strip() == "ok", r.stderr


def test_nothing_here_imports_agent():
    """Not even inside a function, where a --help never goes."""
    for name in ("cli.py", "local.py", "launchd.py"):
        for node in ast.walk(ast.parse((SRC / "messageboard" / name).read_text())):
            if isinstance(node, ast.ImportFrom):
                module = ("." * node.level) + (node.module or "")
                names = [a.name for a in node.names]
                assert not (module in (".", "messageboard") and "agent" in names), (name, node.lineno)
                assert not module.lstrip(".").split(".")[0] == "agent", (name, node.lineno)
                assert not module.startswith("messageboard.agent"), (name, node.lineno)
            elif isinstance(node, ast.Import):
                assert not any(a.name.startswith("messageboard.agent") for a in node.names), (name, node.lineno)


# the Rust `pointman`'s own verbs (node/src/cli/), and the old names that led to them here
GONE = [["push", "x"], ["post", "#general", "hi"], ["add", "rota"], ["upgrade"], ["remove", "rota"], ["list"],
        ["init"], ["run"], ["agents", "list"], ["wake", "list"], ["spawn", "scene"], ["despawn", "scene"],
        ["secrets", "list"], ["vault", "run", "T"], ["member", "list"], ["machine", "list"], ["nodes"], ["health"],
        ["integrations"], ["mcp"], ["channel"], ["status"], ["restart"], ["tasks", "search", "x"],
        ["sync", "list"], ["allow"], ["devices", "list"], ["permissions", "list"], ["attach"], ["agent", "scene"],
        ["ext", "add", "."], ["node", "add", "rota"], ["node", "run"], ["node", "restart"], ["node", "setup"],
        ["projects", "export", "MB"], ["projects", "apply", "MB.toml"], ["projects", "list"]]


@pytest.mark.parametrize("verb", GONE)
def test_the_rust_pointmans_verbs_are_gone(verb, capsys):
    with pytest.raises(SystemExit) as e:
        cli.main(verb)
    assert e.value.code == 2 and "invalid choice" in capsys.readouterr().err


@pytest.fixture
def calls(monkeypatch):
    got = []
    for name in ("cmd_serve", "cmd_token", "cmd_backup", "cmd_storage"):
        monkeypatch.setattr(cli, name, lambda args, name=name: got.append((name, args)))
    return got


def test_core_homes_run_the_old_commands(calls):
    cli.main(["core", "serve", "--port", "9999"])
    cli.main(["core", "token", "list"])
    cli.main(["token", "create", "ipad"])                         # the old names still work
    cli.main(["core", "backup", "--keep", "3"])
    cli.main(["storage", "stats"])
    assert [(n, getattr(a, "port", None) or getattr(a, "action", None) or a.keep) for n, a in calls] == [
        ("cmd_serve", 9999), ("cmd_token", "list"), ("cmd_token", "create"), ("cmd_backup", 3),
        ("cmd_storage", "stats")]


def test_node_service_with_the_servers_options_is_launchd(monkeypatch):
    """The Rust `pointman` does `node service install|remove` itself, and passes it on with launchd's
    other options (node/src/cli/setup.rs's argv): those are the server's job now."""
    got = []
    monkeypatch.setattr(cli, "cmd_launchd", got.append)
    cli.main(["node", "service", "install", "--server"])
    cli.main(["node", "service", "remove", "--port", "8788"])
    cli.main(["node", "service", "install", "--moved-to", "https://core.example"])
    cli.main(["launchd", "install"])
    cli.main(["launchd", "uninstall", "--server"])                # the old flag still works
    assert [(a.action, a.port, a.moved_to) for a in got] == [
        ("install", 8787, None), ("uninstall", 8788, None), ("install", 8787, "https://core.example"),
        ("install", 8787, None), ("uninstall", 8787, None)]
    with pytest.raises(SystemExit, match="node service is the Rust pointman's"):
        cli.main(["node", "service", "install"])
    with pytest.raises(SystemExit, match="install | remove"):
        cli.main(["node", "service", "start", "--server"])
    with pytest.raises(SystemExit) as e:                          # the node's job isn't this one's to make
        cli.main(["launchd", "install", "--agent"])
    assert e.value.code == 2


def test_launchd_is_the_servers_job_on_a_mac(monkeypatch):
    from messageboard import launchd

    got = []
    monkeypatch.setattr(launchd, "install", lambda **k: got.append(("install", k)))
    monkeypatch.setattr(launchd, "uninstall", lambda **k: got.append(("uninstall", k)))
    monkeypatch.setattr(cli.sys, "platform", "darwin")
    cli.main(["launchd", "install", "--port", "9000"])
    cli.main(["node", "service", "remove", "--server"])
    assert got == [("install", {"port": 9000, "moved_to": None}), ("uninstall", {})]
    monkeypatch.setattr(cli.sys, "platform", "linux")
    with pytest.raises(SystemExit, match="launchd is the Mac's: elsewhere core runs in Docker"):
        cli.main(["launchd", "install"])


def test_core_ext_goes_to_cores_catalogue(monkeypatch, capsys):
    """`pointman core ext add|list|remove` (MB-37) as you (agent.toml's admin token here; MB-270: the
    Keychain's on a Mac); the calls themselves are in tests/test_extension_releases.py."""
    asked = []
    monkeypatch.setattr(local, "load", lambda: types.SimpleNamespace(server="https://core", admin_token="t"))
    monkeypatch.setattr(cli, "core_ext", lambda admin, args: asked.append(
        (args.ext_action, getattr(args, "repo", None), getattr(args, "tag", None))) or "ok")
    cli.main(["core", "ext", "add", "pointman-ai/mb-rota", "v0.6.0"])
    cli.main(["core", "ext", "list"])
    assert asked == [("add", "pointman-ai/mb-rota", "v0.6.0"), ("list", None, None)]
    monkeypatch.setattr(local, "load", lambda: types.SimpleNamespace(server="https://core", admin_token=""))
    with pytest.raises(SystemExit, match="pointman core ext acts as you"):
        cli.main(["core", "ext", "list"])


def test_admin_commands_use_this_machines_agent_toml(tmp_path, monkeypatch):
    """Where core is comes from agent.toml (the copy of agent/config.py's reading in local.py): a core on
    this Mac is its database, any other its API as you."""
    toml = tmp_path / "agent.toml"
    monkeypatch.setattr(local, "CONFIG_PATH", toml)
    made = []
    monkeypatch.setattr(cli, "LocalAdmin", lambda data: made.append(data) or "local")
    assert cli.admin_backend(types.SimpleNamespace(data=None)) == "local"            # no agent.toml: core's host
    assert cli.board_url(types.SimpleNamespace(url=None)) == f"http://localhost:{cli.DEFAULT_PORT}"
    toml.write_text('server = "http://studio.local:8787/"\ntoken = "pointman_node"\nroot = "~"\n')
    assert cli.admin_backend(types.SimpleNamespace(data=None)) == "local"
    assert cli.board_url(types.SimpleNamespace(url=None)) == "http://studio.local:8787"
    toml.write_text('server = "https://core.example"\ntoken = "pointman_node"\nadmin_token = "mb_me"\n')
    adm = cli.admin_backend(types.SimpleNamespace(data=None))
    assert isinstance(adm, cli.RemoteAdmin) and adm.http.headers["Authorization"] == "Bearer mb_me"
    assert len(made) == 2
