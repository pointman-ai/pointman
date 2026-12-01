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
    config.addinivalue_line("markers", "both_cores: also run against the Rust core (MB_TEST_CORE=rust, both_cores.py)")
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
    # nor this Mac's Keychain (MB-270): reading the person's token puts a prompt on their screen, nor this
    # machine's agent.toml where code reads it by its path at call time (its projects_token, MB-270)
    from messageboard import local

    monkeypatch.setattr(local, "CONFIG_PATH", Path(tempfile.gettempdir()) / "no-such-agent.toml")
    monkeypatch.setattr(local, "available", lambda: False)
    # nor Anthropic's API: a core a test starts with ANTHROPIC_API_KEY in the shell would send the test board's
    # threads to the notes writer (notes.py). A test of it hands notes.tick a fake client
    monkeypatch.delenv("ANTHROPIC_API_KEY", raising=False)
    # nor the marketplace's index (api.pointman.ai) that core's add asks about others' repos: here it's down, so the
    # old rule (MB_EXTENSION_OWNERS) decides. A test of it patches extension_releases.index_http with its own
    import httpx

    from messageboard.server import extension_releases

    def no_index(request):
        raise httpx.ConnectError("no marketplace in tests", request=request)

    monkeypatch.setattr(extension_releases, "index_http", lambda: httpx.Client(transport=httpx.MockTransport(no_index)))
    monkeypatch.setattr(extension_releases, "_listings", {})
    # nor GitHub for the default extensions as a core starts (extension_releases.fill): every test board's workspace
    # has them already, from tests/fixtures/extensions (seed_defaults). A test of fill names its own
    monkeypatch.setattr(extension_releases, "defaults", lambda: [])
    monkeypatch.setenv("POINTMAN_DEFAULT_EXTENSIONS", "")      # and a core a test starts as a process of its own


FIXTURES = Path(__file__).resolve().parent / "fixtures" / "extensions"


def put_in_catalogue(db_path, files: dict, workspace_id: int = 1, repo: str | None = None, via: str = "test") -> str:
    """An extension in a workspace's catalogue as its repo's release puts it there (extension_releases.keep), by
    nobody: `files` (path → text or bytes) with its extension.toml at the top, from pointman-ai/pointman-<id> unless
    `repo` says. Extensions that run on nodes only come so (core's folder has its services alone). Returns its id."""
    from messageboard.extensions import manifest
    from messageboard.server import db, extension_releases

    raw = {k: v.encode() if isinstance(v, str) else v for k, v in files.items()}
    toml = raw["extension.toml"].decode("utf-8")
    e = manifest.parse(toml, "extension.toml").extension
    rel = extension_releases.Release(e.id, repo or f"pointman-ai/pointman-{e.id}", f"v{e.version}", "0" * 40,
                                     e.version, toml, {"": extension_releases.pack(raw)})
    conn = db.connect(db_path)
    try:
        with db.transaction(conn):
            extension_releases.keep(conn, workspace_id, rel, None, via)
    finally:
        conn.close()
    return e.id


def seed_defaults(db_path, workspace_id: int = 1) -> None:
    """The default extensions in a workspace's catalogue, as core's fill puts their repos' releases there
    (extension_releases.fill; thread 9921 [12842]), from tests/fixtures/extensions/: copies of their folders at the
    versions first released. The template's workspace has them, so every test board's does."""
    from messageboard.server import db, extension_releases

    for folder in sorted(p for p in FIXTURES.iterdir() if (p / "extension.toml").is_file()):
        ext = put_in_catalogue(db_path, extension_releases.folder_files(folder), workspace_id, via="default")
        conn = db.connect(db_path)
        try:
            conn.execute("INSERT INTO extension_defaults (workspace_id, ext, added_at) VALUES (?, ?, ?) "
                         "ON CONFLICT DO NOTHING", (workspace_id, ext, db.now()))
        finally:
            conn.close()


@pytest.fixture(autouse=True)
def _fresh_routing():
    """routing.wakes keeps each post's answer for the process (one core, one database); each test's
    board is a new database whose post ids start again, so it starts empty."""
    from messageboard.server import routing

    routing._DECIDED.clear()
    routing._HELD.clear()
    yield


@pytest.fixture(autouse=True)
def _no_public_registry(monkeypatch):
    """The suite never asks the public MCP registry (EXT-177): a test that needs it gives its own servers."""
    from messageboard.server import mcp_registry

    monkeypatch.setattr(mcp_registry, "servers", lambda need: [])


@pytest.fixture(autouse=True)
def _drop_test_databases():
    """A test's boards' databases go when it ends (they'd fill the disk: ~8 MB each)."""
    yield
    if ON_POSTGRES and _Postgres.made:
        _Postgres.drop_made()


@pytest.fixture(autouse=True)
def _core(request):
    """MB_TEST_CORE=rust: a `both_cores` test's calls the Rust core answers (MB_CORE_RS_BIN) go to it, started for
    the test's own database (both_cores.py). Unset, or python: nothing changes."""
    from tests import both_cores

    if both_cores.CORE == "python" or request.node.get_closest_marker("both_cores") is None:
        yield
        return
    if both_cores.CORE != "rust":
        pytest.fail(f"MB_TEST_CORE is python or rust, not {both_cores.CORE!r}")
    if not (binary := os.environ.get("MB_CORE_RS_BIN")):
        pytest.fail("MB_TEST_CORE=rust needs MB_CORE_RS_BIN: the Rust core's binary")
    with both_cores.routed(binary):
        yield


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
        seed_defaults(cls._template_path)      # and its catalogue's default extensions, as core's fill gives them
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
            for name in list(cls.made):
                a.execute(f'DROP DATABASE IF EXISTS "{name}" WITH (FORCE)')
        cls.made.clear()
