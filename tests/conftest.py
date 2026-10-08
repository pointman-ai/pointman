"""The suite runs on Postgres, as core does (docs/dev/postgres.md; SQLite went in thread 1808): each
board a database of its own, made from a template with the schema, and dropped after its test.

Postgres comes from pgserver (a pip package that bundles Postgres 16: nothing to install), in a
cluster under the temp directory (MB_TEST_PGDATA moves it), or from a server you name with
MB_TEST_DATABASE_URL (a URL whose user may create databases)."""

import hashlib
import os
import tempfile
from pathlib import Path

import pytest

ON_POSTGRES = False


def pytest_addoption(parser):
    # core runs on Postgres only (thread 1808): the suite always does; --postgres is kept so older
    # commands still work
    parser.addoption("--postgres", action="store_true", help="(always on: core runs on Postgres only)")


def pytest_configure(config):
    global ON_POSTGRES
    ON_POSTGRES = True
    _Postgres.start()


def pytest_report_header(config):
    return f"database: {'postgres (' + _Postgres.admin + ')' if ON_POSTGRES else 'sqlite'}"


@pytest.fixture(autouse=True)
def _no_real_services(monkeypatch):
    """No test installs, removes or restarts this machine's real background jobs: on 2026-10-06 a test
    of `pointman init` ran launchd.install for real and moved the Mac's running node onto a worktree.
    A test that wants one patches it with its own fake."""
    from messageboard import launchd

    def refuse(*a, **k):
        raise AssertionError("a test tried to change this machine's launchd jobs: patch launchd in the test")

    monkeypatch.setattr(launchd, "install", refuse)
    monkeypatch.setattr(launchd, "uninstall", refuse)
    # nor restarts its node (`pointman upgrade`, `node restart`): launchctl and systemctl may only look
    import subprocess

    run = subprocess.run

    def looks_only(argv, *a, **k):
        if isinstance(argv, (list, tuple)) and len(argv) > 1 and (
                (Path(str(argv[0])).name == "launchctl" and argv[1] in ("kickstart", "bootstrap", "bootout", "load",
                                                                        "unload", "kill", "stop", "start"))
                or (Path(str(argv[0])).name == "systemctl" and any(
                    w in argv for w in ("restart", "start", "stop", "enable", "disable", "daemon-reload")))):
            raise AssertionError(f"a test tried to change this machine's services ({' '.join(map(str, argv[:3]))}): "
                                 "fake subprocess.run in the test")
        return run(argv, *a, **k)
    monkeypatch.setattr(subprocess, "run", looks_only)
    # nor this Mac's Keychain (MB-270): reading the person's token puts a prompt on their screen
    # nor this machine's agent.toml where code reads it by its path at call time (its projects_token, MB-270)
    from messageboard.agent import config

    monkeypatch.setattr(config, "CONFIG_PATH", Path(tempfile.gettempdir()) / "no-such-agent.toml")
    # load()'s default is the path as it was at import: without this a bare config.load() read the real
    # agent.toml, and a `pointman init` test asked production core with its token (2026-10-08)
    monkeypatch.setattr(config.load, "__defaults__", (Path(tempfile.gettempdir()) / "no-such-agent.toml",))
    # (a test of the Keychain passes keychain's functions a fake `run`)
    from messageboard.agent import keychain

    monkeypatch.setattr(keychain, "available", lambda: False)
    # the same for the Python `pointman`'s own copy of both (MB-328 part 3: cli.py reads no agent/)
    from messageboard import local

    monkeypatch.setattr(local, "CONFIG_PATH", Path(tempfile.gettempdir()) / "no-such-agent.toml")
    monkeypatch.setattr(local, "available", lambda: False)
    from messageboard.agent import connectors

    connectors.forget()                 # the claude.ai connectors' list is kept a while: never across tests
    # nor this machine's Claude Code and Codex config (MB-232, MB-115): a test passes its own files
    from messageboard.agent import drop_mb, mcp_rename

    for module, own in ((drop_mb, "claude_json"), (mcp_rename, "home")):
        real = module.migrate

        def guarded(*a, _real=real, _own=own, **k):
            if k.get(_own) is None:
                raise AssertionError("a test reached this machine's own MCP config: pass it files in tmp_path")
            return _real(*a, **k)
        monkeypatch.setattr(module, "migrate", guarded)


@pytest.fixture(autouse=True)
def _fresh_routing():
    """routing.wakes keeps each post's answer for the process (one core, one database); each test's
    board is a new database whose post ids start again, so it starts empty."""
    from messageboard.server import routing

    routing._DECIDED.clear()
    yield


@pytest.fixture(autouse=True)
def _drop_test_databases():
    """A test's boards' databases go when it ends (they'd fill the disk: ~8 MB each)."""
    yield
    if ON_POSTGRES and _Postgres.made:
        _Postgres.drop_made()


class _Postgres:
    admin = ""
    made: set[str] = set()

    @classmethod
    def start(cls) -> None:
        import psycopg

        from messageboard.server import db

        cls.psycopg = psycopg
        cls.admin = os.environ.get("MB_TEST_DATABASE_URL") or cls._pgserver()
        with cls._connect() as a:
            # the board's databases sort text as SQLite does (bytewise); characters stay Unicode
            for (name,) in a.execute("SELECT datname FROM pg_database WHERE datname LIKE 'mbt\\_%'").fetchall():
                a.execute(f'DROP DATABASE "{name}" WITH (FORCE)')       # left by an interrupted run
            a.execute("DROP DATABASE IF EXISTS mbt_template WITH (FORCE)")
            a.execute("CREATE DATABASE mbt_template TEMPLATE template0 ENCODING 'UTF8' LC_COLLATE 'C'")
        db.postgres_url_for = lambda path: cls._url(cls._template_path)
        db.init(cls._template_path)            # the schema, and what a new board starts with
        from messageboard.server import pg

        pg.close_pools()
        cls.made.clear()
        db.postgres_url_for = lambda path: cls._url(cls._database_for(path))

    _template_path = Path("/mbt_template")

    @classmethod
    def _pgserver(cls) -> str:
        import pgserver

        data = Path(os.environ.get("MB_TEST_PGDATA") or Path(tempfile.gettempdir()) / "mb-pgtest")
        cls.server = pgserver.get_server(str(data), cleanup_mode="stop")
        return cls.server.get_uri()

    @classmethod
    def _connect(cls):
        return cls.psycopg.connect(cls.admin, autocommit=True)

    @classmethod
    def _url(cls, name: str | Path) -> str:
        name = "mbt_template" if name == cls._template_path else name
        return cls.psycopg.conninfo.make_conninfo(cls.admin, dbname=str(name))

    @classmethod
    def _database_for(cls, path: Path) -> str:
        name = "mbt_" + hashlib.md5(str(Path(path).resolve()).encode()).hexdigest()[:16]
        if name not in cls.made:
            with cls._connect() as a:
                if not a.execute("SELECT 1 FROM pg_database WHERE datname = %s", (name,)).fetchone():
                    a.execute(f'CREATE DATABASE "{name}" TEMPLATE mbt_template')
            cls.made.add(name)
        return name

    @classmethod
    def drop_made(cls) -> None:
        from messageboard.server import pg

        pg.close_pools()
        with cls._connect() as a:
            for name in cls.made:
                a.execute(f'DROP DATABASE IF EXISTS "{name}" WITH (FORCE)')
        cls.made.clear()
