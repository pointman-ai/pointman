"""A throwaway local core for trying pointman-node against, never the production one.

A fresh data dir, the stream switched on (MB_STREAM=1), and three tokens made for it and written to
files in that dir: the node's (role daemon, as a machine's agent token), a session's (an agent
member, for MCP calls) and a person's (to queue jobs). Prints one JSON line saying where they are,
then serves on 127.0.0.1 until stopped. Run it from the repo root with the repo's environment:

    PYTHONDONTWRITEBYTECODE=1 .venv/bin/python node/scripts/local_core.py --dir /tmp/mbcore --port 8765

With --s3, files go to a fake bucket (moto, on a port of its own) as production's go to Hetzner's, so
uploads take the bucket's way: parts PUT straight to presigned URLs.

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

# nothing a local core does may reach a real service: no push, search, routing or bucket settings, and no default
# extensions fetched from GitHub (--extensions puts some in its catalogue)
for key in list(os.environ):
    if key.startswith(("MB_", "DAILIES_")):
        del os.environ[key]
os.environ["MB_STORAGE"] = "local"
os.environ["MB_STREAM"] = "1"
os.environ["MB_DEFAULT_EXTENSIONS"] = ""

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


def catalogue_from(data_dir: Path, folder: Path) -> None:
    """Each <folder>/<id>/ in the workspace's catalogue, as its pointman-ai/pointman-<id> release would be."""
    from messageboard.extensions import manifest
    from messageboard.server import extension_releases

    conn = db.connect(data_dir / "board.db")
    try:
        for ext in sorted(p for p in folder.iterdir() if (p / "extension.toml").is_file()):
            files = extension_releases.folder_files(ext)
            toml = files["extension.toml"].decode("utf-8")
            e = manifest.parse(toml, str(ext)).extension
            rel = extension_releases.Release(e.id, f"pointman-ai/pointman-{e.id}", f"v{e.version}", "0" * 40,
                                             e.version, toml, {"": extension_releases.pack(files)})
            with db.transaction(conn):
                extension_releases.keep(conn, 1, rel, None, "local")
    finally:
        conn.close()


def fake_bucket() -> str:
    """A moto S3 server on a free port with an empty bucket, and core's storage pointed at it."""
    import socket

    import boto3
    from moto.server import ThreadedMotoServer

    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    ThreadedMotoServer(ip_address="127.0.0.1", port=port, verbose=False).start()
    endpoint = f"http://127.0.0.1:{port}"
    os.environ.update({"MB_STORAGE": "s3", "MB_S3_BUCKET": "local-core", "MB_S3_REGION": "us-east-1",
                       "MB_S3_ENDPOINT": endpoint, "MB_S3_PATH_STYLE": "1",
                       "MB_S3_ACCESS_KEY": "test", "MB_S3_SECRET_KEY": "test"})
    boto3.client("s3", endpoint_url=endpoint, region_name="us-east-1", aws_access_key_id="test",
                 aws_secret_access_key="test").create_bucket(Bucket="local-core")
    return endpoint


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--dir", required=True, help="the data dir (made if needed)")
    ap.add_argument("--port", type=int, default=8765)
    ap.add_argument("--log-level", default="warning")
    ap.add_argument("--token", action="append", default=[], metavar="NAME:ROLE:KIND",
                    help="a token to make, e.g. mac:daemon:agent or editor:member:agent (repeatable); "
                         "default: localnode:daemon:agent, scene:member:agent, james:admin:human")
    ap.add_argument("--s3", action="store_true", help="keep files in a fake bucket (moto) instead of the data dir")
    ap.add_argument("--extensions", metavar="DIR", help="a folder of extensions (<id>/extension.toml) to put in the "
                                                         "workspace's catalogue, as their repos' releases would: "
                                                         "tests/fixtures/extensions has Blender, Resolve and the rest")
    a = ap.parse_args()
    data = Path(a.dir).resolve()
    data.mkdir(parents=True, exist_ok=True)
    bucket = fake_bucket() if a.s3 else None
    app = create_app(data)
    if a.extensions:
        catalogue_from(data, Path(a.extensions).resolve())
    wanted = [t.split(":") for t in a.token] or [["localnode", "daemon", "agent"], ["scene", "member", "agent"],
                                                  ["james", "admin", "human"]]
    files = {}
    for name, role, kind in wanted:
        path = data / f"{name}.token"
        files[name] = str(path if path.exists() else make_token(data, name, role, kind))
    out = {"server": f"http://127.0.0.1:{a.port}", "tokens": files, "s3": bucket}
    if not a.token:
        out.update(node_token_file=files["localnode"], session_token_file=files["scene"],
                   person_token_file=files["james"])
    print(json.dumps(out), flush=True)
    uvicorn.run(app, host="127.0.0.1", port=a.port, log_level=a.log_level)


if __name__ == "__main__":
    main()
