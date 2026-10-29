"""OpenCode v2 config metadata only: exit 0 clean, 2 remote config, 1 cannot verify.

This never prints a value or writes to the database. Credentials stay in OpenCode.
Schema/key verified in the installed official 2.2.1 binary's KV and legacy-auth code.
"""
import json
import sqlite3
import sys
from pathlib import Path


def check(folder):
    legacy = folder / "auth.json"
    if legacy.exists():
        if legacy.stat().st_size > 8 * 1024 * 1024:
            return 1
        records = json.loads(legacy.read_text())
        if not isinstance(records, dict):
            return 1
        if any(isinstance(record, dict) and record.get("type") == "wellknown" for record in records.values()):
            return 2
    db = folder / "opencode.db"
    if db.exists():
        with sqlite3.connect(db.resolve().as_uri() + "?mode=ro", uri=True, timeout=2) as conn:
            if conn.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name='kv'").fetchone():
                row = conn.execute("SELECT value FROM kv WHERE key = 'wellknown:sources'").fetchone()
                if row is not None:
                    sources = json.loads(row[0])
                    if not isinstance(sources, list):
                        return 1
                    if sources:
                        return 2
    return 0


if __name__ == "__main__":
    try:
        result = check(Path(sys.argv[1]))
    except Exception:
        result = 1
    sys.exit(result)
