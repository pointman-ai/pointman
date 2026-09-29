"""The review server: the Mac agent publishes here, the iPhone app reads from here.

Everything under /api needs `Authorization: Bearer <token>` (see `mb token`).
Media and pages use signed URLs instead, so AVPlayer, web views and Quick Look
can load them without headers.
"""

import gzip
import hashlib
import hmac
import json
import os
import secrets
import sqlite3
import time
import uuid
from contextlib import asynccontextmanager
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Literal
from urllib.parse import quote

from fastapi import Depends, FastAPI, Header, HTTPException, Query, Request
from fastapi.responses import FileResponse, HTMLResponse, JSONResponse, RedirectResponse, StreamingResponse
from pydantic import BaseModel, Field

from .. import __version__
from ..env import env
from . import db, push
from .storage import from_env

ROLES = {"viewer": 0, "agent": 1, "admin": 2}
KINDS = {"video", "image", "audio", "page", "model", "document", "timeline", "other"}
REQUEST_KINDS = {"publish", "resolve_render", "resolve_still", "rescan"}
ONLINE_SECONDS = 90


def default_data_dir() -> Path:
    if data := env("DATA"):
        return Path(data).expanduser()
    return Path.home() / "Library" / "Application Support" / "message-board" / "server"


def hash_token(token: str) -> str:
    return hashlib.sha256(token.encode()).hexdigest()


def load_secret(data_dir: Path) -> bytes:
    if secret := env("SECRET"):
        return secret.encode()
    path = data_dir / "secret"
    if not path.exists():
        path.write_text(secrets.token_hex(32), encoding="utf-8")
        path.chmod(0o600)
    return path.read_text(encoding="utf-8").strip().encode()


@dataclass
class Principal:
    name: str
    role: str


# ---------------------------------------------------------------- request bodies


class FileIn(BaseModel):
    role: str
    sha256: str
    name: str
    path: str | None = None
    mime: str | None = None
    size: int | None = None
    width: int | None = None
    height: int | None = None
    duration: float | None = None


class PublishIn(BaseModel):
    project: dict[str, str]
    asset: dict[str, str]
    caption: str | None = None
    source: dict[str, Any] | None = None
    meta: dict[str, Any] | None = None
    files: list[FileIn]
    by: str | None = None
    force_new_version: bool = False


class UploadIn(BaseModel):
    sha256: str = Field(pattern=r"^[0-9a-f]{64}$")
    size: int
    mime: str | None = None


class NoteIn(BaseModel):
    body: str
    version_id: int | None = None
    timecode: float | None = None
    x: float | None = None
    y: float | None = None


class NotePatch(BaseModel):
    body: str | None = None
    resolved: bool | None = None


class NoteSynced(BaseModel):
    info: dict[str, Any] | None = None


class RequestIn(BaseModel):
    kind: str
    params: dict[str, Any] = {}


class RequestPatch(BaseModel):
    status: Literal["queued", "running", "done", "failed", "cancelled"] | None = None
    progress: float | None = None
    message: str | None = None
    result: dict[str, Any] | None = None


class ClaimIn(BaseModel):
    kinds: list[str] | None = None


class HeartbeatIn(BaseModel):
    info: dict[str, Any] = {}


class PushRegisterIn(BaseModel):
    token: str
    device_name: str | None = None
    environment: Literal["development", "production"] = "development"


# ---------------------------------------------------------------- app


def create_app(data_dir: Path | None = None) -> FastAPI:
    data_dir = (data_dir or default_data_dir()).expanduser()
    data_dir.mkdir(parents=True, exist_ok=True)
    db_path = data_dir / "board.db"
    db.init(db_path)
    storage = from_env(data_dir)
    secret = load_secret(data_dir)
    upload_dir = data_dir / "uploads"
    upload_dir.mkdir(exist_ok=True)
    notifier = push.from_env()

    @asynccontextmanager
    async def lifespan(app):
        yield

    app = FastAPI(title="Message Board", version=__version__, lifespan=lifespan)
    app.state.data_dir = data_dir
    app.state.storage = storage

    def get_db():
        conn = db.connect(db_path)
        try:
            yield conn
        finally:
            conn.close()

    def principal(authorization: str | None = Header(default=None),
                  conn: sqlite3.Connection = Depends(get_db)) -> Principal:
        if not authorization or not authorization.lower().startswith("bearer "):
            raise HTTPException(401, "missing bearer token")
        token = authorization.split(" ", 1)[1].strip()
        row = conn.execute("SELECT id, name, role, last_used FROM tokens WHERE token_hash = ?",
                           (hash_token(token),)).fetchone()
        if row is None:
            raise HTTPException(401, "unknown token")
        if not row["last_used"] or db.now() - row["last_used"] > 60:
            conn.execute("UPDATE tokens SET last_used = ? WHERE id = ?", (db.now(), row["id"]))
        return Principal(row["name"], row["role"])

    def require(role: str):
        def check(p: Principal = Depends(principal)) -> Principal:
            if ROLES[p.role] < ROLES[role]:
                raise HTTPException(403, f"needs the {role} role")
            return p
        return check

    viewer, agent = require("viewer"), require("agent")

    # ------------------------------------------------------------ signing

    def expiry() -> int:
        # valid for 24-25 hours, and the same all hour so URLs stay cacheable
        return (int(time.time()) // 3600 + 25) * 3600

    def sign(message: str) -> str:
        return hmac.new(secret, message.encode(), hashlib.sha256).hexdigest()[:32]

    def check_sig(message: str, exp: int, sig: str) -> None:
        if exp < time.time() or not hmac.compare_digest(sign(f"{message}:{exp}"), sig):
            raise HTTPException(403, "link expired or invalid")

    def media_url(sha: str, name: str) -> str:
        exp = expiry()
        return f"/media/{sha}/{quote(name)}?e={exp}&s={sign(f'm:{sha}:{exp}')}"

    def page_url(version_id: int, path: str) -> str:
        exp = expiry()
        return f"/p/{version_id}/{exp}/{sign(f'p:{version_id}:{exp}')}/{quote(path)}"

    # ------------------------------------------------------------ serializers

    def file_out(f: sqlite3.Row) -> dict:
        return {
            "role": f["role"], "name": f["name"], "path": f["path"], "mime": f["mime"],
            "size": f["size"], "width": f["width"], "height": f["height"],
            "duration": f["duration"], "sha256": f["sha256"],
            "url": media_url(f["sha256"], f["name"]),
        }

    def files_for(conn, version_ids: list[int]) -> dict[int, list[sqlite3.Row]]:
        out: dict[int, list] = {v: [] for v in version_ids}
        if not version_ids:
            return out
        marks = ",".join("?" * len(version_ids))
        for f in conn.execute(f"SELECT * FROM files WHERE version_id IN ({marks}) ORDER BY id", version_ids):
            out[f["version_id"]].append(f)
        return out

    def note_counts(conn, version_ids: list[int]) -> dict[int, int]:
        if not version_ids:
            return {}
        marks = ",".join("?" * len(version_ids))
        rows = conn.execute(
            f"SELECT version_id, COUNT(*) n FROM notes WHERE deleted = 0 AND version_id IN ({marks}) "
            "GROUP BY version_id", version_ids)
        return {r["version_id"]: r["n"] for r in rows}

    def version_out(v: sqlite3.Row, files: list[sqlite3.Row], notes: int = 0) -> dict:
        meta = db.loads(v["meta"], {}) or {}
        timeline = meta.pop("timeline", None)
        page = next((f for f in files if f["role"] == "page"), None)
        return {
            "id": v["id"], "asset_id": v["asset_id"], "number": v["number"],
            "created_at": v["created_at"], "caption": v["caption"],
            "published_by": v["published_by"], "source": db.loads(v["source"]),
            "meta": meta, "timeline": timeline, "note_count": notes,
            "files": [file_out(f) for f in files if f["role"] != "page_file"],
            "page_url": page_url(v["id"], page["path"] or page["name"]) if page else None,
        }

    def versions_out(conn, rows: list[sqlite3.Row]) -> list[dict]:
        ids = [r["id"] for r in rows]
        files, counts = files_for(conn, ids), note_counts(conn, ids)
        return [version_out(r, files[r["id"]], counts.get(r["id"], 0)) for r in rows]

    ASSET_SELECT = """
        SELECT a.*, p.slug AS project_slug, p.name AS project_name,
            (SELECT COUNT(*) FROM versions WHERE asset_id = a.id) AS version_count,
            (SELECT COUNT(*) FROM notes WHERE asset_id = a.id AND deleted = 0 AND resolved = 0) AS open_notes
        FROM assets a JOIN projects p ON p.id = a.project_id
    """

    def assets_out(conn, rows: list[sqlite3.Row]) -> list[dict]:
        latest_ids = [r["latest_version_id"] for r in rows if r["latest_version_id"]]
        latest = {}
        if latest_ids:
            marks = ",".join("?" * len(latest_ids))
            vrows = conn.execute(f"SELECT * FROM versions WHERE id IN ({marks})", latest_ids).fetchall()
            latest = {v["id"]: v for v in versions_out(conn, vrows)}
        return [asset_out(r, latest.get(r["latest_version_id"])) for r in rows]

    def asset_out(a: sqlite3.Row, latest: dict | None) -> dict:
        return {
            "id": a["id"], "path": a["path"], "title": a["title"], "kind": a["kind"],
            "project": {"slug": a["project_slug"], "name": a["project_name"]},
            "created_at": a["created_at"], "updated_at": a["updated_at"],
            "version_count": a["version_count"], "open_notes": a["open_notes"],
            "latest": latest,
        }

    def note_out(n: sqlite3.Row) -> dict:
        out = {k: n[k] for k in ("id", "asset_id", "version_id", "body", "timecode", "x", "y",
                                 "author", "created_at", "updated_at", "synced_at")}
        out["resolved"] = bool(n["resolved"])
        out["deleted"] = bool(n["deleted"])
        out["sync_info"] = db.loads(n["sync_info"])
        keys = n.keys()
        if "asset_title" in keys:
            out["asset"] = {"title": n["asset_title"], "kind": n["asset_kind"], "path": n["asset_path"],
                            "project": {"slug": n["project_slug"], "name": n["project_name"]}}
            out["version_number"] = n["version_number"]
        return out

    def request_out(r: sqlite3.Row) -> dict:
        return {
            "id": r["id"], "kind": r["kind"], "params": db.loads(r["params"], {}),
            "status": r["status"], "progress": r["progress"], "message": r["message"],
            "result": db.loads(r["result"]), "created_by": r["created_by"],
            "claimed_by": r["claimed_by"], "created_at": r["created_at"], "updated_at": r["updated_at"],
        }

    # ------------------------------------------------------------ basics

    @app.get("/api/health")
    def health():
        return {"ok": True, "version": __version__}

    @app.get("/api/me")
    def me(p: Principal = Depends(viewer)):
        return {"name": p.name, "role": p.role}

    @app.get("/api/status")
    def status(p: Principal = Depends(viewer), conn=Depends(get_db)):
        agents = []
        for r in conn.execute("SELECT * FROM agents ORDER BY last_seen DESC"):
            agents.append({"name": r["name"], "last_seen": r["last_seen"],
                           "online": db.now() - r["last_seen"] < ONLINE_SECONDS,
                           "info": db.loads(r["info"], {})})
        counts = conn.execute("""
            SELECT (SELECT COUNT(*) FROM assets) assets, (SELECT COUNT(*) FROM versions) versions,
                   (SELECT COUNT(*) FROM notes WHERE deleted = 0 AND resolved = 0) open_notes,
                   (SELECT COUNT(*) FROM requests WHERE status IN ('queued', 'running')) open_requests,
                   (SELECT COALESCE(SUM(size), 0) FROM blobs) stored_bytes
        """).fetchone()
        return {"server": {"version": __version__, "storage": storage.kind, "time": db.now()},
                "agents": agents, "counts": dict(counts)}

    # ------------------------------------------------------------ browsing

    @app.get("/api/feed")
    def feed(before: str | None = None, kind: str | None = None, project: str | None = None,
             limit: int = Query(40, le=200), p: Principal = Depends(viewer), conn=Depends(get_db)):
        where, args = [], []
        if before:
            t, _, vid = before.partition(":")
            where.append("(v.created_at < ? OR (v.created_at = ? AND v.id < ?))")
            args += [float(t), float(t), int(vid or 0)]
        if kind:
            where.append("a.kind = ?")
            args.append(kind)
        if project:
            where.append("p.slug = ?")
            args.append(project)
        sql = """SELECT v.* FROM versions v JOIN assets a ON a.id = v.asset_id
                 JOIN projects p ON p.id = a.project_id"""
        if where:
            sql += " WHERE " + " AND ".join(where)
        sql += " ORDER BY v.created_at DESC, v.id DESC LIMIT ?"
        vrows = conn.execute(sql, args + [limit]).fetchall()
        versions = versions_out(conn, vrows)
        asset_ids = sorted({v["asset_id"] for v in versions})
        assets = {}
        if asset_ids:
            marks = ",".join("?" * len(asset_ids))
            for a in conn.execute(ASSET_SELECT + f" WHERE a.id IN ({marks})", asset_ids):
                assets[a["id"]] = asset_out(a, None)
        items = [{"asset": assets[v["asset_id"]], "version": v} for v in versions]
        nxt = f"{vrows[-1]['created_at']}:{vrows[-1]['id']}" if len(vrows) == limit else None
        return {"items": items, "next": nxt}

    @app.get("/api/projects")
    def projects(p: Principal = Depends(viewer), conn=Depends(get_db)):
        out = []
        for r in conn.execute("""
            SELECT p.*, COUNT(a.id) asset_count FROM projects p LEFT JOIN assets a ON a.project_id = p.id
            GROUP BY p.id ORDER BY p.updated_at DESC"""):
            cover = conn.execute("""
                SELECT f.sha256, f.name FROM assets a JOIN files f ON f.version_id = a.latest_version_id
                WHERE a.project_id = ? AND f.role = 'thumb' ORDER BY a.updated_at DESC LIMIT 1""",
                (r["id"],)).fetchone()
            kinds = {k["kind"]: k["n"] for k in conn.execute(
                "SELECT kind, COUNT(*) n FROM assets WHERE project_id = ? GROUP BY kind", (r["id"],))}
            out.append({"slug": r["slug"], "name": r["name"], "created_at": r["created_at"],
                        "updated_at": r["updated_at"], "asset_count": r["asset_count"], "kinds": kinds,
                        "cover_url": media_url(cover["sha256"], cover["name"]) if cover else None})
        return out

    @app.get("/api/assets")
    def list_assets(project: str | None = None, kind: str | None = None, q: str | None = None,
                    prefix: str | None = None, parent: str | None = None, limit: int = Query(200, le=1000),
                    p: Principal = Depends(viewer), conn=Depends(get_db)):
        where, args = [], []
        if parent is not None:
            # files directly inside this folder (not in subfolders)
            base = parent.strip("/") + "/"
            where.append("substr(a.path, 1, ?) = ? AND instr(substr(a.path, ?), '/') = 0")
            args += [len(base), base, len(base) + 1]
        if prefix:
            # not LIKE: underscores are common in file names
            where.append("substr(a.path, 1, ?) = ?")
            args += [len(prefix), prefix]
        if project:
            where.append("p.slug = ?")
            args.append(project)
        if kind:
            where.append("a.kind = ?")
            args.append(kind)
        if q:
            where.append("(a.title LIKE ? OR a.path LIKE ?)")
            args += [f"%{q}%", f"%{q}%"]
        sql = ASSET_SELECT + (" WHERE " + " AND ".join(where) if where else "")
        sql += " ORDER BY a.updated_at DESC LIMIT ?"
        return assets_out(conn, conn.execute(sql, args + [limit]).fetchall())

    @app.get("/api/assets/{asset_id}")
    def get_asset(asset_id: int, p: Principal = Depends(viewer), conn=Depends(get_db)):
        a = conn.execute(ASSET_SELECT + " WHERE a.id = ?", (asset_id,)).fetchone()
        if a is None:
            raise HTTPException(404, "no such asset")
        vrows = conn.execute("SELECT * FROM versions WHERE asset_id = ? ORDER BY number DESC",
                             (asset_id,)).fetchall()
        versions = versions_out(conn, vrows)
        notes = conn.execute("SELECT * FROM notes WHERE asset_id = ? AND deleted = 0 "
                             "ORDER BY COALESCE(timecode, 1e18), created_at", (asset_id,)).fetchall()
        out = asset_out(a, versions[0] if versions else None)
        out["versions"] = versions
        out["notes"] = [note_out(n) for n in notes]
        return out

    @app.delete("/api/assets/{asset_id}")
    def delete_asset(asset_id: int, p: Principal = Depends(viewer), conn=Depends(get_db)):
        if conn.execute("SELECT 1 FROM assets WHERE id = ?", (asset_id,)).fetchone() is None:
            raise HTTPException(404, "no such asset")
        shas = [r[0] for r in conn.execute(
            "SELECT DISTINCT f.sha256 FROM files f JOIN versions v ON v.id = f.version_id WHERE v.asset_id = ?",
            (asset_id,))]
        conn.execute("BEGIN")
        conn.execute("DELETE FROM notes WHERE asset_id = ?", (asset_id,))
        conn.execute("DELETE FROM files WHERE version_id IN (SELECT id FROM versions WHERE asset_id = ?)",
                     (asset_id,))
        conn.execute("DELETE FROM versions WHERE asset_id = ?", (asset_id,))
        conn.execute("DELETE FROM assets WHERE id = ?", (asset_id,))
        conn.execute("COMMIT")
        freed = collect_garbage(conn, shas)
        return {"deleted": asset_id, "freed_bytes": freed}

    def collect_garbage(conn, shas: list[str]) -> int:
        """Drop blobs nothing references any more. The check and the row delete
        share a transaction, so a publish can't grab a blob that's being removed;
        the files themselves go only after the commit."""
        doomed, freed = [], 0
        conn.execute("BEGIN IMMEDIATE")
        try:
            for sha in shas:
                if conn.execute("SELECT 1 FROM files WHERE sha256 = ? LIMIT 1", (sha,)).fetchone():
                    continue
                row = conn.execute("SELECT size FROM blobs WHERE sha256 = ?", (sha,)).fetchone()
                conn.execute("DELETE FROM blobs WHERE sha256 = ?", (sha,))
                doomed.append(sha)
                freed += row["size"] if row else 0
            conn.execute("COMMIT")
        except Exception:
            conn.execute("ROLLBACK")
            raise
        for sha in doomed:
            storage.delete(sha)
        return freed

    # ------------------------------------------------------------ media

    def blob_mime(conn, sha: str) -> str | None:
        row = conn.execute("SELECT mime FROM blobs WHERE sha256 = ?", (sha,)).fetchone()
        return row["mime"] if row else None

    # Published HTML is untrusted: it runs in a sandbox with an opaque origin, so it
    # can't read the web viewer's token or call the API as the viewer.
    SANDBOX = {"Content-Security-Policy": "sandbox allow-scripts allow-popups allow-forms allow-modals",
               "X-Content-Type-Options": "nosniff", "Access-Control-Allow-Origin": "*"}
    SCRIPTABLE = ("text/html", "application/xhtml", "image/svg", "text/xml", "application/xml")

    def safety_headers(mime: str | None) -> dict:
        if (mime or "").startswith(SCRIPTABLE):
            return SANDBOX
        return {"X-Content-Type-Options": "nosniff", "Access-Control-Allow-Origin": "*"}

    def serve_blob(conn, sha: str, name: str, mime: str | None):
        url = storage.presigned_url(sha, name, mime)
        if url:
            return RedirectResponse(url, status_code=307)
        path = storage.local_path(sha)
        if path is None:
            raise HTTPException(404, "blob missing from storage")
        return FileResponse(path, media_type=mime or "application/octet-stream",
                            headers={"Cache-Control": "private, max-age=31536000, immutable",
                                     **safety_headers(mime)})

    @app.api_route("/media/{sha}/{name}", methods=["GET", "HEAD"])
    def media(sha: str, name: str, e: int, s: str, conn=Depends(get_db)):
        check_sig(f"m:{sha}", e, s)
        return serve_blob(conn, sha, name, blob_mime(conn, sha))

    @app.api_route("/p/{version_id}/{e}/{s}/{path:path}", methods=["GET", "HEAD"])
    def page(version_id: int, e: int, s: str, path: str, conn=Depends(get_db)):
        check_sig(f"p:{version_id}", e, s)
        f = conn.execute("""SELECT * FROM files WHERE version_id = ? AND role IN ('page', 'page_file')
                            AND COALESCE(path, name) = ?""", (version_id, path)).fetchone()
        if f is None:
            raise HTTPException(404, "not part of this page")
        if f["role"] == "page" and storage.local_path(f["sha256"]) is None:
            # the HTML itself has to come from this origin so relative links resolve here
            return StreamingResponse(storage.iter_bytes(f["sha256"]), media_type="text/html; charset=utf-8",
                                     headers=SANDBOX)
        return serve_blob(conn, f["sha256"], f["name"], f["mime"])

    # ------------------------------------------------------------ uploads (agent)

    @app.get("/api/blobs/{sha}")
    def blob_exists(sha: str, p: Principal = Depends(agent), conn=Depends(get_db)):
        row = conn.execute("SELECT * FROM blobs WHERE sha256 = ?", (sha,)).fetchone()
        if row is None or not storage.has(sha):
            raise HTTPException(404, "no such blob")
        return dict(row)

    @app.post("/api/uploads")
    def start_upload(body: UploadIn, p: Principal = Depends(agent), conn=Depends(get_db)):
        row = conn.execute("SELECT 1 FROM blobs WHERE sha256 = ?", (body.sha256,)).fetchone()
        if row and storage.has(body.sha256):
            return {"exists": True}
        up = conn.execute("SELECT * FROM uploads WHERE sha256 = ? AND size = ?",
                          (body.sha256, body.size)).fetchone()
        if up:
            part = upload_dir / f"{up['id']}.part"
            received = part.stat().st_size if part.exists() else 0
            conn.execute("UPDATE uploads SET received = ? WHERE id = ?", (received, up["id"]))
            return {"exists": False, "id": up["id"], "received": received}
        uid = uuid.uuid4().hex
        conn.execute("INSERT INTO uploads (id, sha256, size, mime, created_at) VALUES (?, ?, ?, ?, ?)",
                     (uid, body.sha256, body.size, body.mime, db.now()))
        (upload_dir / f"{uid}.part").touch()
        return {"exists": False, "id": uid, "received": 0}

    @app.put("/api/uploads/{uid}")
    async def upload_chunk(uid: str, offset: int, request: Request, p: Principal = Depends(agent),
                           conn=Depends(get_db)):
        up = conn.execute("SELECT * FROM uploads WHERE id = ?", (uid,)).fetchone()
        if up is None:
            raise HTTPException(404, "no such upload")
        part = upload_dir / f"{uid}.part"
        size = part.stat().st_size if part.exists() else 0
        if offset != size:
            return JSONResponse({"received": size, "error": "offset mismatch"}, status_code=409)
        with open(part, "ab") as f:
            async for chunk in request.stream():
                f.write(chunk)
        size = part.stat().st_size
        if size > up["size"]:
            part.unlink()
            conn.execute("DELETE FROM uploads WHERE id = ?", (uid,))
            raise HTTPException(400, "upload is larger than declared")
        conn.execute("UPDATE uploads SET received = ? WHERE id = ?", (size, uid))
        return {"received": size}

    @app.post("/api/uploads/{uid}/complete")
    def complete_upload(uid: str, p: Principal = Depends(agent), conn=Depends(get_db)):
        up = conn.execute("SELECT * FROM uploads WHERE id = ?", (uid,)).fetchone()
        if up is None:
            raise HTTPException(404, "no such upload")
        part = upload_dir / f"{uid}.part"
        h = hashlib.sha256()
        with open(part, "rb") as f:
            while data := f.read(1 << 22):
                h.update(data)
        if part.stat().st_size != up["size"] or h.hexdigest() != up["sha256"]:
            part.unlink(missing_ok=True)
            conn.execute("DELETE FROM uploads WHERE id = ?", (uid,))
            raise HTTPException(400, "upload doesn't match its sha256; start again")
        storage.put_file(up["sha256"], part, up["mime"])
        conn.execute("INSERT OR IGNORE INTO blobs (sha256, size, mime, created_at) VALUES (?, ?, ?, ?)",
                     (up["sha256"], up["size"], up["mime"], db.now()))
        conn.execute("DELETE FROM uploads WHERE id = ?", (uid,))
        return {"sha256": up["sha256"]}

    # ------------------------------------------------------------ publish (agent)

    @app.post("/api/publish")
    def publish(body: PublishIn, p: Principal = Depends(agent), conn=Depends(get_db)):
        kind = body.asset.get("kind", "other")
        if kind not in KINDS:
            raise HTTPException(400, f"unknown kind {kind!r}")
        if not body.files:
            raise HTTPException(400, "a version needs at least one file")
        slug = body.project["slug"]
        path, title = body.asset["path"], body.asset.get("title") or body.asset["path"].rsplit("/", 1)[-1]
        fingerprint = hashlib.sha1(json.dumps(sorted((f.role, f.path or "", f.sha256) for f in body.files))
                                   .encode()).hexdigest()
        t = db.now()
        conn.execute("BEGIN IMMEDIATE")
        try:
            missing = [f.sha256 for f in body.files
                       if conn.execute("SELECT 1 FROM blobs WHERE sha256 = ?", (f.sha256,)).fetchone() is None]
            if missing:
                raise HTTPException(400, f"upload these blobs first: {missing}")
            conn.execute("""INSERT INTO projects (slug, name, created_at, updated_at) VALUES (?, ?, ?, ?)
                            ON CONFLICT(slug) DO NOTHING""",
                         (slug, body.project.get("name") or slug, t, t))
            project_id = conn.execute("SELECT id FROM projects WHERE slug = ?", (slug,)).fetchone()["id"]
            a = conn.execute("SELECT * FROM assets WHERE project_id = ? AND path = ?", (project_id, path)).fetchone()
            if a is None:
                asset_id = conn.execute("""INSERT INTO assets (project_id, path, title, kind, created_at, updated_at)
                                           VALUES (?, ?, ?, ?, ?, ?)""",
                                        (project_id, path, title, kind, t, t)).lastrowid
                latest = None
            else:
                asset_id = a["id"]
                latest = conn.execute("SELECT * FROM versions WHERE id = ?", (a["latest_version_id"],)).fetchone()
            if latest is not None and latest["fingerprint"] == fingerprint and not body.force_new_version:
                conn.execute("COMMIT")
                return {"asset_id": asset_id, "version_id": latest["id"], "number": latest["number"],
                        "deduped": True}
            number = (conn.execute("SELECT MAX(number) FROM versions WHERE asset_id = ?",
                                   (asset_id,)).fetchone()[0] or 0) + 1
            version_id = conn.execute("""
                INSERT INTO versions (asset_id, number, created_at, caption, source, meta, fingerprint, published_by)
                VALUES (?, ?, ?, ?, ?, ?, ?, ?)""",
                (asset_id, number, t, body.caption, db.dumps(body.source), db.dumps(body.meta or {}),
                 fingerprint, body.by or p.name)).lastrowid
            for f in body.files:
                conn.execute("""INSERT INTO files (version_id, role, sha256, name, path, mime, size, width, height, duration)
                                VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)""",
                             (version_id, f.role, f.sha256, f.name, f.path, f.mime, f.size, f.width,
                              f.height, f.duration))
            conn.execute("UPDATE assets SET latest_version_id = ?, updated_at = ?, title = ?, kind = ? WHERE id = ?",
                         (version_id, t, title, kind, asset_id))
            conn.execute("UPDATE projects SET updated_at = ? WHERE id = ?", (t, project_id))
            conn.execute("COMMIT")
        except Exception:
            conn.execute("ROLLBACK")
            raise
        notifier.send_async(conn_factory=lambda: db.connect(db_path),
                            title=f"{body.project.get('name') or slug}: {title}",
                            body=body.caption or f"New {kind}" + (f" (v{number})" if number > 1 else ""),
                            data={"asset_id": asset_id, "version_id": version_id})
        return {"asset_id": asset_id, "version_id": version_id, "number": number, "deduped": False}

    # ------------------------------------------------------------ notes

    NOTE_SELECT = """
        SELECT n.*, a.title asset_title, a.kind asset_kind, a.path asset_path,
               p.slug project_slug, p.name project_name, v.number version_number
        FROM notes n JOIN assets a ON a.id = n.asset_id JOIN projects p ON p.id = a.project_id
        LEFT JOIN versions v ON v.id = n.version_id
    """

    @app.get("/api/notes")
    def list_notes(asset_id: int | None = None, open: bool | None = None, since: float | None = None,
                   include_deleted: bool = False, limit: int = Query(500, le=5000),
                   p: Principal = Depends(viewer), conn=Depends(get_db)):
        where, args = [], []
        if asset_id is not None:
            where.append("n.asset_id = ?")
            args.append(asset_id)
        if open is not None:
            where.append("n.resolved = ?")
            args.append(0 if open else 1)
        if since is not None:
            where.append("n.updated_at > ?")
            args.append(since)
        if not include_deleted:
            where.append("n.deleted = 0")
        sql = NOTE_SELECT + (" WHERE " + " AND ".join(where) if where else "")
        sql += " ORDER BY n.updated_at DESC LIMIT ?" if since is None else " ORDER BY n.updated_at ASC LIMIT ?"
        return [note_out(n) for n in conn.execute(sql, args + [limit])]

    @app.post("/api/assets/{asset_id}/notes")
    def add_note(asset_id: int, body: NoteIn, p: Principal = Depends(viewer), conn=Depends(get_db)):
        a = conn.execute("SELECT * FROM assets WHERE id = ?", (asset_id,)).fetchone()
        if a is None:
            raise HTTPException(404, "no such asset")
        version_id = body.version_id or a["latest_version_id"]
        t = db.now()
        nid = conn.execute("""INSERT INTO notes (asset_id, version_id, body, timecode, x, y, author, created_at, updated_at)
                              VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)""",
                           (asset_id, version_id, body.body.strip(), body.timecode, body.x, body.y, p.name, t, t)
                           ).lastrowid
        return note_out(conn.execute(NOTE_SELECT + " WHERE n.id = ?", (nid,)).fetchone())

    @app.patch("/api/notes/{note_id}")
    def patch_note(note_id: int, body: NotePatch, p: Principal = Depends(viewer), conn=Depends(get_db)):
        n = conn.execute("SELECT * FROM notes WHERE id = ?", (note_id,)).fetchone()
        if n is None:
            raise HTTPException(404, "no such note")
        conn.execute("UPDATE notes SET body = ?, resolved = ?, updated_at = ? WHERE id = ?",
                     (body.body.strip() if body.body is not None else n["body"],
                      int(body.resolved) if body.resolved is not None else n["resolved"], db.now(), note_id))
        return note_out(conn.execute(NOTE_SELECT + " WHERE n.id = ?", (note_id,)).fetchone())

    @app.delete("/api/notes/{note_id}")
    def delete_note(note_id: int, p: Principal = Depends(viewer), conn=Depends(get_db)):
        conn.execute("UPDATE notes SET deleted = 1, updated_at = ? WHERE id = ?", (db.now(), note_id))
        return {"deleted": note_id}

    @app.post("/api/notes/{note_id}/synced")
    def note_synced(note_id: int, body: NoteSynced, p: Principal = Depends(agent), conn=Depends(get_db)):
        # doesn't bump updated_at, so the agent's `since` cursor doesn't see its own write
        conn.execute("UPDATE notes SET synced_at = ?, sync_info = ? WHERE id = ?",
                     (db.now(), db.dumps(body.info), note_id))
        return {"ok": True}

    # ------------------------------------------------------------ requests (phone -> Mac)

    @app.post("/api/requests")
    def create_request(body: RequestIn, p: Principal = Depends(viewer), conn=Depends(get_db)):
        if body.kind not in REQUEST_KINDS:
            raise HTTPException(400, f"unknown request kind {body.kind!r}")
        t = db.now()
        rid = conn.execute("""INSERT INTO requests (kind, params, created_by, created_at, updated_at)
                              VALUES (?, ?, ?, ?, ?)""", (body.kind, db.dumps(body.params), p.name, t, t)).lastrowid
        return request_out(conn.execute("SELECT * FROM requests WHERE id = ?", (rid,)).fetchone())

    @app.get("/api/requests")
    def list_requests(status: str | None = None, limit: int = Query(50, le=500),
                      p: Principal = Depends(viewer), conn=Depends(get_db)):
        if status == "open":
            rows = conn.execute("SELECT * FROM requests WHERE status IN ('queued', 'running') "
                                "ORDER BY id DESC LIMIT ?", (limit,))
        elif status:
            rows = conn.execute("SELECT * FROM requests WHERE status = ? ORDER BY id DESC LIMIT ?", (status, limit))
        else:
            rows = conn.execute("SELECT * FROM requests ORDER BY id DESC LIMIT ?", (limit,))
        return [request_out(r) for r in rows]

    @app.post("/api/requests/claim")
    def claim_request(body: ClaimIn, p: Principal = Depends(agent), conn=Depends(get_db)):
        where, args = "status = 'queued'", []
        if body.kinds is not None:
            if not body.kinds:
                return None
            where += f" AND kind IN ({','.join('?' * len(body.kinds))})"
            args = list(body.kinds)
        conn.execute("BEGIN IMMEDIATE")
        row = conn.execute(f"SELECT * FROM requests WHERE {where} ORDER BY id LIMIT 1", args).fetchone()
        if row is None:
            conn.execute("COMMIT")
            return None
        conn.execute("UPDATE requests SET status = 'running', claimed_by = ?, updated_at = ? WHERE id = ?",
                     (p.name, db.now(), row["id"]))
        conn.execute("COMMIT")
        return request_out(conn.execute("SELECT * FROM requests WHERE id = ?", (row["id"],)).fetchone())

    @app.patch("/api/requests/{rid}")
    def patch_request(rid: int, body: RequestPatch, p: Principal = Depends(viewer), conn=Depends(get_db)):
        r = conn.execute("SELECT * FROM requests WHERE id = ?", (rid,)).fetchone()
        if r is None:
            raise HTTPException(404, "no such request")
        if ROLES[p.role] < ROLES["agent"] and (body.status != "cancelled" or body.progress is not None
                                               or body.result is not None):
            raise HTTPException(403, "the phone can only cancel requests")
        if r["status"] == "cancelled" and body.status not in (None, "cancelled"):
            return request_out(r)  # the phone cancelled it; the agent should stop
        conn.execute("""UPDATE requests SET status = ?, progress = ?, message = ?, result = ?, updated_at = ?
                        WHERE id = ?""",
                     (body.status or r["status"],
                      body.progress if body.progress is not None else r["progress"],
                      body.message if body.message is not None else r["message"],
                      db.dumps(body.result) if body.result is not None else r["result"], db.now(), rid))
        row = conn.execute("SELECT * FROM requests WHERE id = ?", (rid,)).fetchone()
        if body.status in ("done", "failed") and r["status"] != body.status:
            notifier.send_async(conn_factory=lambda: db.connect(db_path),
                                title="Mac: " + ("done" if body.status == "done" else "failed"),
                                body=body.message or r["kind"].replace("_", " "),
                                data={"request_id": rid, **({"asset_id": (body.result or {}).get("asset_id")}
                                                           if body.result else {})})
        return request_out(row)

    # ------------------------------------------------------------ agent status + file index

    @app.post("/api/agent/heartbeat")
    def heartbeat(body: HeartbeatIn, p: Principal = Depends(agent), conn=Depends(get_db)):
        conn.execute("""INSERT INTO agents (name, last_seen, info) VALUES (?, ?, ?)
                        ON CONFLICT(name) DO UPDATE SET last_seen = excluded.last_seen, info = excluded.info""",
                     (p.name, db.now(), db.dumps(body.info)))
        return {"ok": True, "time": db.now()}

    @app.put("/api/agent/index")
    async def put_index(request: Request, p: Principal = Depends(agent), conn=Depends(get_db)):
        raw = await request.body()
        payload = json.loads(gzip.decompress(raw))
        conn.execute("""INSERT INTO file_index (agent, updated_at, root, data) VALUES (?, ?, ?, ?)
                        ON CONFLICT(agent) DO UPDATE SET updated_at = excluded.updated_at,
                        root = excluded.root, data = excluded.data""",
                     (p.name, db.now(), payload.get("root"), raw))
        return {"ok": True, "files": len(payload.get("files", []))}

    @app.get("/api/files")
    def browse(path: str = "", p: Principal = Depends(viewer), conn=Depends(get_db)):
        row = conn.execute("SELECT * FROM file_index ORDER BY updated_at DESC LIMIT 1").fetchone()
        if row is None:
            return {"updated_at": None, "root": None, "path": path, "entries": []}
        files = json.loads(gzip.decompress(row["data"])).get("files", [])
        prefix = path.strip("/") + "/" if path.strip("/") else ""
        dirs: dict[str, dict] = {}
        entries = []
        for f in files:
            fp = f["path"]
            if not fp.startswith(prefix):
                continue
            rest = fp[len(prefix):]
            if "/" in rest:
                name = rest.split("/", 1)[0]
                d = dirs.setdefault(name, {"name": name, "path": prefix + name, "dir": True,
                                           "size": 0, "mtime": 0, "count": 0})
                d["size"] += f.get("size", 0)
                d["mtime"] = max(d["mtime"], f.get("mtime", 0))
                d["count"] += 1
            else:
                entries.append({"name": rest, "path": fp, "dir": False, "size": f.get("size"),
                                "mtime": f.get("mtime"), "kind": f.get("kind")})
        published = {}
        if entries:
            paths = [e["path"] for e in entries]
            for i in range(0, len(paths), 500):
                chunk = paths[i:i + 500]
                for a in conn.execute(f"SELECT id, path FROM assets WHERE path IN ({','.join('?' * len(chunk))})",
                                      chunk):
                    published[a["path"]] = a["id"]
        for e in entries:
            e["asset_id"] = published.get(e["path"])
        entries.sort(key=lambda e: -(e["mtime"] or 0))
        return {"updated_at": row["updated_at"], "root": row["root"], "path": path.strip("/"),
                "entries": sorted(dirs.values(), key=lambda d: -d["mtime"]) + entries}

    # ------------------------------------------------------------ push notifications

    @app.post("/api/push/register")
    def push_register(body: PushRegisterIn, p: Principal = Depends(viewer), conn=Depends(get_db)):
        conn.execute("""INSERT INTO push_devices (token, device_name, environment, created_at) VALUES (?, ?, ?, ?)
                        ON CONFLICT(token) DO UPDATE SET device_name = excluded.device_name,
                        environment = excluded.environment""",
                     (body.token, body.device_name or p.name, body.environment, db.now()))
        return {"ok": True, "enabled": notifier.enabled}

    # ------------------------------------------------------------ web viewer

    web_index = Path(__file__).parent / "web" / "index.html"

    @app.get("/", response_class=HTMLResponse)
    def web():
        if web_index.exists():
            return HTMLResponse(web_index.read_text(encoding="utf-8"))
        return HTMLResponse("<p>Message Board server</p>")

    return app
