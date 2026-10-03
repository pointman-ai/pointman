"""A throwaway local core for trying mb-node against, never the production one.

A fresh data dir, the stream switched on (MB_STREAM=1), and three tokens made for it and written to
files in that dir: the node's (role daemon, as a machine's agent token), a session's (an agent
member, for MCP calls) and a person's (to queue jobs). Prints one JSON line saying where they are,
then serves on 127.0.0.1 until stopped. Run it from the repo root with the repo's environment:

    PYTHONDONTWRITEBYTECODE=1 .venv/bin/python node/scripts/local_core.py --dir /tmp/mbcore --port 8765

Tokens are made the way tests/test_server.py's make_token makes them.
"""

from __future__ import annotations

import argparse
import json
import os
import secrets
import sys
import time
from pathlib import Path

# nothing a local core does may reach a real service: no push, search, routing or bucket settings
for key in list(os.environ):
    if key.startswith(("MB_", "DAILIES_")):
        del os.environ[key]
os.environ["MB_STORAGE"] = "local"
os.environ["MB_STREAM"] = "1"

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "src"))

import uvicorn  # noqa: E402

from messageboard.server import db  # noqa: E402
from messageboard.server.admin import hash_token  # noqa: E402
from messageboard.server.app import create_app  # noqa: E402


def make_token(data_dir: Path, name: str, role: str, kind: str) -> Path:
    token = secrets.token_urlsafe(24)
    conn = db.connect(data_dir / "board.db")
    member_id = db.ensure_member(conn, name.lower(), name.title(), kind, None)
    conn.execute("INSERT INTO tokens (name, role, token_hash, member_id, created_at) VALUES (?, ?, ?, ?, ?)",
                 (name, role, hash_token(token), member_id, time.time()))
    conn.close()
    path = data_dir / f"{name}.token"
    path.write_text(token + "\n", encoding="utf-8")
    path.chmod(0o600)
    return path


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--dir", required=True, help="the data dir (made if needed)")
    ap.add_argument("--port", type=int, default=8765)
    ap.add_argument("--log-level", default="warning")
    ap.add_argument("--token", action="append", default=[], metavar="NAME:ROLE:KIND",
                    help="a token to make, e.g. mac:daemon:agent or editor:member:agent (repeatable); "
                         "default: localnode:daemon:agent, scene:member:agent, james:admin:human")
    a = ap.parse_args()
    data = Path(a.dir).resolve()
    data.mkdir(parents=True, exist_ok=True)
    app = create_app(data)
    wanted = [t.split(":") for t in a.token] or [["localnode", "daemon", "agent"], ["scene", "member", "agent"],
                                                  ["james", "admin", "human"]]
    files = {}
    for name, role, kind in wanted:
        path = data / f"{name}.token"
        files[name] = str(path if path.exists() else make_token(data, name, role, kind))
    out = {"server": f"http://127.0.0.1:{a.port}", "tokens": files}
    if not a.token:
        out.update(node_token_file=files["localnode"], session_token_file=files["scene"],
                   person_token_file=files["james"])
    print(json.dumps(out), flush=True)
    uvicorn.run(app, host="127.0.0.1", port=a.port, log_level=a.log_level)


if __name__ == "__main__":
    main()
