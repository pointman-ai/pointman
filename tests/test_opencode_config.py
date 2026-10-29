"""The node's metadata check refuses imported config without exposing sign-in data."""
import importlib.util
import json
from pathlib import Path
import sqlite3
import subprocess
import sys

import pytest

SCRIPT = Path(__file__).resolve().parents[1] / "node/src/clientmanifest/opencode_config.py"
spec = importlib.util.spec_from_file_location("opencode_config", SCRIPT)
guard = importlib.util.module_from_spec(spec)
spec.loader.exec_module(guard)


def test_a_missing_or_fresh_database_needs_no_remote_config(tmp_path):
    assert guard.check(tmp_path) == 0
    with sqlite3.connect(tmp_path / "opencode.db") as conn:
        conn.execute("CREATE TABLE unrelated (value TEXT)")
    assert guard.check(tmp_path) == 0


@pytest.mark.parametrize("sources,code", [(None, 0), ([], 0), (["https://managed.example"], 2), ({}, 1)])
def test_remote_config_metadata_is_read_only_and_values_never_leave_the_guard(tmp_path, sources, code):
    db = tmp_path / "opencode.db"
    with sqlite3.connect(db) as conn:
        conn.execute("CREATE TABLE kv (key TEXT PRIMARY KEY, value TEXT)")
        if sources is not None:
            conn.execute("INSERT INTO kv VALUES ('wellknown:sources', ?)", (json.dumps(sources),))
        conn.execute("CREATE TABLE credential (integration_id TEXT, secret TEXT)")
        conn.execute("INSERT INTO credential VALUES ('zai-coding-plan', 'private-placeholder')")
    before = db.read_bytes()
    run = subprocess.run([sys.executable, "-I", str(SCRIPT), str(tmp_path)], capture_output=True)
    assert run.returncode == code
    assert run.stdout == run.stderr == b""
    assert db.read_bytes() == before


def test_legacy_machine_sign_in_stays_in_place_but_remote_imports_are_refused(tmp_path):
    auth = tmp_path / "auth.json"
    auth.write_text(json.dumps({"zai-coding-plan": {"type": "api", "key": "private-placeholder"}}))
    before = auth.read_bytes()
    assert guard.check(tmp_path) == 0
    assert auth.read_bytes() == before
    auth.write_text(json.dumps({"managed": {"type": "wellknown", "token": "private-placeholder"}}))
    assert guard.check(tmp_path) == 2


def test_unknown_database_fails_without_a_traceback_or_contents(tmp_path):
    (tmp_path / "opencode.db").write_text("private-placeholder")
    run = subprocess.run([sys.executable, "-I", str(SCRIPT), str(tmp_path)], capture_output=True)
    assert run.returncode == 1
    assert run.stdout == run.stderr == b""
