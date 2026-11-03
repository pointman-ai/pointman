"""An extension's own files (EXT-62; James, thread 18342 [18417]): text it keeps in the workspace and reads
back, from whichever node it runs on. The CVE tracker keeps its records this way.

- **Where:** versioned files in a project of the node's workspace, `ext-<id>` ("<Extension> files"), so the
  apps show them and their versions. The project is made with the extension's first file.
- **Who:** only a node, for an extension it last reported installed on its machine (as `/v1/node/vault`),
  and only that extension's own files: the node names the extension, never the extension itself.
- **What:** a path relative to the project, at most 200 characters of `a-z 0-9 . _ - /`, with no `..` or
  empty part, and text of at most 256 KiB; at most MAX_FILES files an extension. Stored as plain text unless its
  ending is .txt, .md, .json or .toml (MIMES). A put the same as the newest version is no new version. `by` is the machine
  that wrote a version. Every put is audited (`extfile.put`).
- **Not trusted:** it's an ordinary project, so whoever may add a version to a file there (a person, from the
  apps) can change one; a version bigger than an extension's text is refused, never read whole.
"""

from __future__ import annotations

import hashlib
import re
import sqlite3
import tempfile
from pathlib import Path

from fastapi import APIRouter, Depends, Query, Request

from .. import audit, extension_releases
from .. import db as core_db
from .common import ApiError, conn, iso
from .health import node
from .models import NodeExtFile
from .secrets import _for_extension

router = APIRouter()
EXT = re.compile(r"[a-z][a-z0-9_]{1,31}")       # an extension's id (extensions/manifest.py)
PATH = re.compile(r"[a-z0-9._/-]{0,200}")
MAX_TEXT = 256 << 10
MAX_FILES = 5000                                # an extension's files in a workspace (the node keeps 5,000 own posts)
# what a file is stored as, by its ending: anything else is plain text, so nothing an extension writes is served as a
# page or an image (.html, .svg)
MIMES = {".txt": "text/plain", ".md": "text/markdown", ".json": "application/json", ".toml": "application/toml"}


def _ext(ext: str) -> str:
    if not EXT.fullmatch(ext):
        raise ApiError(400, "invalid_request", "ext: an extension's id")
    return ext


def checked(path: str, what: str = "path") -> str:
    """A path (or a prefix, which may be empty) as an extension may name one: relative, at most 200
    characters of a-z 0-9 . _ - /, with no `..` and no empty part (a prefix may end in /)."""
    parts = path.split("/")[:-1] if what == "prefix" else path.split("/")
    if not PATH.fullmatch(path) or ".." in path or "" in parts or (what == "path" and not path):
        raise ApiError(400, "invalid_request",
                       f"{what}: relative, at most 200 characters of a-z 0-9 . _ - /, with no .. or empty part")
    return path


def slug_of(c: sqlite3.Connection, ws: int, ext: str) -> str:
    """The extension's project: `ext-<id>`, and another workspace's `ext-<id>-<workspace>` (project slugs
    are unique across workspaces, as the uploads project's are)."""
    if ws == 1:
        return f"ext-{ext}"
    return f"ext-{ext}-{c.execute('SELECT slug FROM workspaces WHERE id = ?', (ws,)).fetchone()[0]}"


def project_id(c: sqlite3.Connection, ws: int, ext: str) -> int | None:
    row = c.execute("SELECT id FROM projects WHERE slug = ? AND workspace_id = ?", (slug_of(c, ws, ext), ws)).fetchone()
    return row[0] if row else None


def make_project(c: sqlite3.Connection, ws: int, ext: str) -> str:
    """The extension's project, made the first time, named for the extension as its newest release is."""
    slug = slug_of(c, ws, ext)
    if project_id(c, ws, ext) is None:
        entry = extension_releases.catalogue(c, workspace_id=ws).get(ext)
        name = f"{entry.manifest.extension.name if entry else ext} files"
        t = core_db.now()
        c.execute("""INSERT INTO projects (slug, name, created_at, updated_at, workspace_id) VALUES (?, ?, ?, ?, ?)
                     ON CONFLICT (slug) DO NOTHING""", (slug, name, t, t, ws))
        if project_id(c, ws, ext) is None:
            raise ApiError(409, "conflict", f"project {slug} belongs to another workspace")
    return slug


def mime_of(path: str) -> str:
    """What a file is stored as: its ending's type when it's one of MIMES, else plain text."""
    dot = path.rfind(".")
    return MIMES.get(path[dot:] if dot > path.rfind("/") else "", "text/plain")


def store_text(storage, data: bytes, mime: str) -> str:
    sha = hashlib.sha256(data).hexdigest()
    if not storage.has(sha):
        with tempfile.TemporaryDirectory() as tmp:
            f = Path(tmp) / "text"
            f.write_bytes(data)
            storage.put_file(sha, f, mime)
    return sha


@router.put("/node/extfiles/{ext}/{path:path}", include_in_schema=False)
def put_ext_file(ext: str, path: str, body: NodeExtFile, request: Request, machine: str, p=Depends(node),
                 c: sqlite3.Connection = Depends(conn)) -> dict:
    """A new version of one of the extension's files: `{path, version}`."""
    machine, ws = _for_extension(c, p, machine, _ext(ext))
    path = checked(path)
    data = body.text.encode()
    if len(data) > MAX_TEXT:
        raise ApiError(413, "too_large", f"text: at most {MAX_TEXT >> 10} KiB, and this is {len(data):,} bytes")
    pid = project_id(c, ws, ext)
    new = pid is not None and not c.execute("SELECT 1 FROM assets WHERE project_id = ? AND path = ?",
                                            (pid, path)).fetchone()
    if new and c.execute("SELECT COUNT(*) FROM assets WHERE project_id = ?", (pid,)).fetchone()[0] >= MAX_FILES:
        raise ApiError(409, "conflict", f"{ext} keeps {MAX_FILES:,} files already: write to one of them")
    ctx = request.app.state.ctx
    mime = mime_of(path)
    sha = store_text(ctx.storage, data, mime)
    with core_db.transaction(c):
        c.execute("""INSERT INTO blobs (sha256, size, mime, created_at) VALUES (?, ?, ?, ?)
                     ON CONFLICT (sha256) DO UPDATE SET held_on = NULL""", (sha, len(data), mime, core_db.now()))
        slug = make_project(c, ws, ext)
        file = {"role": "document", "sha256": sha, "name": path.rsplit("/", 1)[-1], "mime": mime, "size": len(data)}
        _, _, number, same = ctx.insert_version(c, {"project": {"slug": slug},
                                                    "asset": {"path": path, "title": path, "kind": "document"},
                                                    "files": [file]}, machine, ws)
        audit.by(c, p, "extfile.put", f"{ext}/{path}",
                 {"machine": machine, "version": number, "size": len(data), "new": not same}, ws)
    return {"path": path, "version": number}


@router.get("/node/extfiles/{ext}", include_in_schema=False)
def list_ext_files(ext: str, machine: str, prefix: str = "", p=Depends(node),
                   c: sqlite3.Connection = Depends(conn)) -> dict:
    """The extension's files under `prefix`, by path, each with its newest version."""
    machine, ws = _for_extension(c, p, machine, _ext(ext))
    prefix = checked(prefix, "prefix")
    pid = project_id(c, ws, ext)
    rows = c.execute("""SELECT a.path, v.number, v.created_at, v.published_by FROM assets a
                        JOIN versions v ON v.id = a.latest_version_id
                        WHERE a.project_id = ? AND substr(a.path, 1, ?) = ? ORDER BY a.path""",
                     (pid, len(prefix), prefix)).fetchall() if pid is not None else []
    return {"files": [{"path": r["path"], "version": r["number"], "updated_at": iso(r["created_at"]),
                       "by": r["published_by"]} for r in rows]}


@router.get("/node/extfiles/{ext}/{path:path}", include_in_schema=False)
def get_ext_file(ext: str, path: str, request: Request, machine: str, version: int | None = Query(None, ge=1),
                 p=Depends(node), c: sqlite3.Connection = Depends(conn)) -> dict:
    """One of the extension's files, its newest version or the one asked for, with its text."""
    machine, ws = _for_extension(c, p, machine, _ext(ext))
    path = checked(path)
    pid = project_id(c, ws, ext)
    which = "v.number = ?" if version is not None else "v.id = a.latest_version_id"
    row = c.execute(f"""SELECT v.number, v.created_at, v.published_by, f.sha256, f.size FROM assets a
                        JOIN versions v ON v.asset_id = a.id
                        JOIN files f ON f.version_id = v.id AND f.role = 'document'
                        WHERE a.project_id = ? AND a.path = ? AND {which}""",
                    (pid, path, *([version] if version is not None else []))).fetchone() if pid is not None else None
    storage = request.app.state.ctx.storage
    if row is None or not storage.has(row["sha256"]):
        raise ApiError(404, "not_found", f"no file {path}" + (f" at version {version}" if version is not None else ""))
    if (row["size"] or 0) > MAX_TEXT:      # a version someone added from the apps: not read whole into memory
        raise ApiError(409, "conflict", f"{path} at version {row['number']} is {row['size']:,} bytes: more than "
                                        f"{MAX_TEXT >> 10} KiB of text")
    text = b"".join(storage.iter_bytes(row["sha256"])).decode("utf-8", "replace")
    return {"path": path, "version": row["number"], "text": text, "updated_at": iso(row["created_at"]),
            "by": row["published_by"]}
