"""Files in a workspace: reading them (versions, and each version's renditions with signed links),
making them from uploaded bytes, and the uploads.

Bytes and files are separate. An upload sends bytes, named by their sha256; a file is a named thing
with versions, each made of one or more of those bytes (the original first, then a poster, a
page's files). A post attaches files by id.

**Uploads.** Start one with the bytes' sha256 and size, and it says how to send them:
- `via: core` (up to 16 MiB, or any size when storage is on core's own disk): PUT the bytes to the
  upload at `received`, in one go or in pieces. The last byte finishes it.
- `via: bucket` (bigger, with bucket storage): PUT each part to its signed URL, in parallel, then
  complete. The bytes never pass through core. They land on a key of the upload's own, and become
  the blob only once core has checked them against the sha256, so an upload can never overwrite or
  delete bytes already stored.
Starting the same upload again resumes it: what's there is kept, and missing parts get fresh URLs.

**Who may use which bytes.** Blobs are stored once by content, whichever workspace sent them, so a
workspace may use bytes only once it has sent them itself (or a file there already uses them).
Otherwise, knowing a file's hash would be enough to get the file.

**Who sees a file:** a file attached to a post is seen by whoever can see one of its posts. A file
published to the workspace (the dailies) and never posted is seen by its members. An upload not yet
posted is seen only by whoever uploaded it.
"""

from __future__ import annotations

import asyncio
import hashlib
import mimetypes
import re
import sqlite3
import time
import uuid
from types import SimpleNamespace

from fastapi import APIRouter, Depends, Header, Query, Request, Response

from .. import audit, board, node_binding
from .. import db as core_db
from .common import ApiError, Workspace, caller, conn, decode, encode, iso, not_found, workspace
from .conversations import actor, once
from .models import (FileOut, LinkOut, NewFile, NewNote, NewVersion, NoteChanges, NoteOut, Page, PostInChannel, RenditionOut,
                     StartUpload,
                     UploadOut, UploadPartOut, VersionOut)

router = APIRouter()
MiB = 1 << 20
THROUGH_CORE = 16 * MiB        # bigger than this, with bucket storage: straight to the bucket
PART_URL_TTL = 12 * 3600
UPLOADS = "board/uploads/"     # where uploads live in a workspace's "board" project (CreateFile's, uploads_project)
KINDS = {"video", "image", "audio", "page", "model", "document", "timeline", "other"}
KIND_OF_ROLE = {"image": "image", "video": "video", "audio": "audio", "document": "document"}


# ---------------------------------------------------------------- reading


def seen_where(w: Workspace, p) -> tuple[str, tuple]:
    """The files `p` may see in `w` (see the module), as SQL over assets `a` and projects `p`."""
    mine = f"{UPLOADS}{p.handle}/"
    return ("""p.workspace_id = ? AND (substr(a.path, 1, ?) = ?
               OR EXISTS (SELECT 1 FROM message_attachments x JOIN messages m ON m.id = x.message_id
                          JOIN channels c ON c.id = m.channel_id
                          WHERE x.asset_id = a.id AND m.deleted = 0 AND (c.kind = 'channel'
                                OR c.id IN (SELECT channel_id FROM channel_members WHERE member_id = ?)))
               OR (substr(a.path, 1, ?) != ? AND NOT EXISTS (SELECT 1 FROM message_attachments x
                                                            WHERE x.asset_id = a.id)))""",
            (w.id, len(mine), mine, p.member_id, len(UPLOADS), UPLOADS))


def seen_files(c: sqlite3.Connection, p, node: bool | None = None) -> tuple[str, list]:
    """SQL over assets `a` and projects `p` for the files `p` may see in every workspace they're in (MB-653): a person's
    or agent's as seen_where; a node's (its token, or `node`), every file in its workspace, since it acts for its
    machine and its extensions (Resolve's markers, the dailies' notes), not as one viewer (shipwright, thread 2650
    [22414]). None of them: false."""
    if node is None:              # (a member with no token at hand is never a node's: member_sees_file says)
        node = hasattr(p, "token_kind") and node_binding.is_node(p)
    conds, args = [], []
    for (ws,) in c.execute("SELECT workspace_id FROM workspace_members WHERE member_id = ? ORDER BY workspace_id",
                           (p.member_id,)):
        cond, more = ("p.workspace_id = ?", (ws,)) if node else seen_where(SimpleNamespace(id=ws), p)
        conds.append(f"({cond})")
        args += more
    return "(" + (" OR ".join(conds) or "false") + ")", args


def sees_file(c: sqlite3.Connection, p, asset_id: int, node: bool | None = None) -> bool:
    """Whether `p` may see file `asset_id` (MB-818): the one check every route that takes a file's id asks, answering
    as for an unknown id when it's no. `p` is anyone with a member_id and handle, a token's or not (a job's requester,
    MB-817); `node` as seen_files."""
    cond, args = seen_files(c, p, node)
    return c.execute(f"SELECT 1 FROM assets a JOIN projects p ON p.id = a.project_id WHERE a.id = ? AND {cond}",
                     (asset_id, *args)).fetchone() is not None


def member_sees_file(c: sqlite3.Connection, member_id: int, asset_id: int) -> bool:
    """sees_file for a member, with no token at hand (a post's author, a job's requester): a machine's own member
    (EXT-83) sees as its node does."""
    m = c.execute("SELECT handle, kind FROM members WHERE id = ?", (member_id,)).fetchone()
    return m is not None and sees_file(c, SimpleNamespace(member_id=member_id, handle=m["handle"]), asset_id,
                                       node=m["kind"] == "robot")


def file_row(c: sqlite3.Connection, ctx, w: Workspace, p, file: str) -> sqlite3.Row:
    cond, args = seen_where(w, p)
    row = c.execute(ctx.asset_select + f" WHERE a.id = ? AND {cond}", (decode("file", file), *args)).fetchone()
    if row is None:
        raise not_found("file")
    return row


def version_out(v: dict) -> VersionOut:
    link = (v.get("meta") or {}).get("link")
    return VersionOut(id=encode("version", v["id"]), number=v["number"], created_at=iso(v["created_at"]),
                      caption=v["caption"], by=v["published_by"], notes=v["note_count"], page_url=v["page_url"],
                      link=LinkOut(**link) if isinstance(link, dict) and link.get("url") else None,
                      renditions=[RenditionOut(**{k: f.get(k) for k in RenditionOut.model_fields})
                                  for f in v["files"]],
                      timeline=v.get("timeline"), meta=v.get("meta") or {},
                      source=v.get("source") if isinstance(v.get("source"), dict) else None)


def file_out(a: dict, versions: list[dict] | None = None) -> FileOut:
    return FileOut(id=encode("file", a["id"]), name=a["title"], kind=a["kind"], project=a["project"]["slug"],
                   path=a["path"],
                   created_at=iso(a["created_at"]), updated_at=iso(a["updated_at"]),
                   version_count=a["version_count"], open_notes=a["open_notes"] or 0,
                   latest=version_out(a["latest"]) if a["latest"] else None,
                   versions=[version_out(v) for v in versions] if versions is not None else None)


def one_file(c: sqlite3.Connection, ctx, row: sqlite3.Row) -> FileOut:
    versions = ctx.versions_out(c, c.execute("SELECT * FROM versions WHERE asset_id = ? ORDER BY number DESC",
                                              (row["id"],)).fetchall())
    return file_out(ctx.assets_out(c, [row])[0], versions)


@router.get("/workspaces/{ws}/files", response_model=Page[FileOut], tags=["files"])
def list_files(request: Request, kind: str | None = None, project: str | None = None,
               q: str | None = Query(None, max_length=200), after: str | None = None,
               limit: int = Query(30, ge=1, le=100), w: Workspace = Depends(workspace), p=Depends(actor),
               c: sqlite3.Connection = Depends(conn)):
    """Files you can see in the workspace, the most recently changed first, each with its latest
    version. Filter by kind, project (slug), or words in the name or path."""
    ctx = request.app.state.ctx
    cond, args = seen_where(w, p)
    where, params = [cond], list(args)
    if kind:
        where.append("a.kind = ?")
        params.append(kind)
    if project:
        where.append("p.slug = ?")
        params.append(project)
    if q and q.strip():
        where.append(f"({core_db.contains('a.title')} OR {core_db.contains('a.path')})")
        params += [f"%{core_db.like_escape(q.strip())}%"] * 2
    if after:
        m = re.fullmatch(r"cur_([0-9.e+-]+)_(\d+)", after)
        if not m:
            raise ApiError(400, "invalid_request", "after: pass the `next` of the page before")
        where.append("(a.updated_at < ? OR (a.updated_at = ? AND a.id < ?))")
        params += [float(m[1]), float(m[1]), int(m[2])]
    rows = c.execute(ctx.asset_select + " WHERE " + " AND ".join(where) +
                     " ORDER BY a.updated_at DESC, a.id DESC LIMIT ?", (*params, limit + 1)).fetchall()
    more = len(rows) > limit
    rows = rows[:limit]
    return Page[FileOut](items=[file_out(a) for a in ctx.assets_out(c, rows)],
                         next=f"cur_{rows[-1]['updated_at']!r}_{rows[-1]['id']}" if more else None)


def search_files(c: sqlite3.Connection, ctx, w: Workspace, p, words: str, limit: int,
                 filters: dict[str, str] | None = None, channel_id: int | None = None) -> list[FileOut]:
    """Files you can see whose name or path has every word, the most recently changed first. With a search's
    filters (from:, is:, before:, after:) or its channel, only files a post that meets them attaches: they were left
    out, so "from:@dawn footer" listed files nobody but Loupe had posted, and "is:decision" every file (macaudit,
    thread 9175)."""
    terms = [t for t in words.split() if t][:8]
    if not terms:
        return []
    cond, args = seen_where(w, p)
    where = " AND ".join([f"({core_db.contains('a.title')} OR {core_db.contains('a.path')})"] * len(terms))
    likes = [f"%{core_db.like_escape(t)}%" for t in terms]
    posted, posted_args = "", ()
    if {k for k in (filters or {}) if k != "has"} or channel_id is not None:
        m_where, m_args = board.search_where(p.member_id, filters or {}, w.id, channel_id)
        posted = (" AND EXISTS (SELECT 1 FROM message_attachments x JOIN messages m ON m.id = x.message_id"
                  f" JOIN channels c ON c.id = m.channel_id WHERE x.asset_id = a.id AND {m_where})")
        posted_args = tuple(m_args)
    rows = c.execute(ctx.asset_select + f" WHERE {cond} AND {where}{posted} ORDER BY a.updated_at DESC LIMIT ?",
                     (*args, *[x for t in likes for x in (t, t)], *posted_args, limit)).fetchall()
    return [file_out(a) for a in ctx.assets_out(c, rows)]


@router.get("/workspaces/{ws}/files/{file}", response_model=FileOut, tags=["files"])
def get_file(file: str, request: Request, w: Workspace = Depends(workspace), p=Depends(actor),
             c: sqlite3.Connection = Depends(conn)):
    """A file and every version, newest first, with signed links to each rendition."""
    ctx = request.app.state.ctx
    return one_file(c, ctx, file_row(c, ctx, w, p, file))


# ---------------------------------------------------------------- making files


def has_bytes(c: sqlite3.Connection, workspace_id: int, sha: str) -> bool:
    """The workspace has sent these bytes, or one of its files already uses them (and they're stored: not held on
    the machines a direct delivery left them on, deliveries.py)."""
    return c.execute("""SELECT 1 FROM blobs WHERE sha256 = ? AND held_on IS NULL AND (
                            EXISTS (SELECT 1 FROM workspace_blobs WHERE workspace_id = ? AND sha256 = ?)
                            OR EXISTS (SELECT 1 FROM files f JOIN versions v ON v.id = f.version_id
                                       JOIN assets a ON a.id = v.asset_id JOIN projects p ON p.id = a.project_id
                                       WHERE f.sha256 = ? AND p.workspace_id = ?))""",
                     (sha, workspace_id, sha, sha, workspace_id)).fetchone() is not None


def renditions_in(c: sqlite3.Connection, w: Workspace, body: NewVersion) -> list[dict]:
    """The version's files as core stores them: each one's bytes must be the workspace's, and its
    size is what was stored, whatever the client says."""
    out = []
    for r in body.renditions:
        if not has_bytes(c, w.id, r.sha256):
            raise ApiError(400, "invalid_request", f"upload {r.sha256[:12]}… to this workspace first")
        blob = c.execute("SELECT size, mime FROM blobs WHERE sha256 = ?", (r.sha256,)).fetchone()
        mime = r.mime or blob["mime"] or mimetypes.guess_type(r.name)[0]
        role = r.role or next((k for k in ("image", "video", "audio") if (mime or "").startswith(k + "/")),
                              "document" if mime == "application/pdf" else "file")
        out.append({"role": role, "sha256": r.sha256, "name": re.sub(r"[/\\:]", "-", r.name.strip()) or "file",
                    "mime": mime, "size": blob["size"], "width": r.width, "height": r.height,
                    "duration": r.duration})
    return out


def uploads_project(c: sqlite3.Connection, w: Workspace) -> str:
    """The workspace's "board" project, where uploads go (made the first time). Project slugs are
    unique across workspaces, so the first workspace's is `board` and another's `board-<slug>`."""
    slug = "board" if w.id == 1 else f"board-{w.slug}"
    t = core_db.now()
    c.execute("""INSERT INTO projects (slug, name, created_at, updated_at, workspace_id) VALUES (?, ?, ?, ?, ?)
                 ON CONFLICT(slug) DO NOTHING""", (slug, "Board uploads", t, t, w.id))
    if c.execute("SELECT workspace_id FROM projects WHERE slug = ?", (slug,)).fetchone()[0] != w.id:
        raise ApiError(409, "conflict", f"project {slug} belongs to another workspace")
    return slug


def warm(ctx, files: list[dict]) -> None:
    images = [f["sha256"] for f in files if f["role"] == "image"]
    if images:
        ctx.warm_renditions(images)


@router.post("/workspaces/{ws}/files", response_model=FileOut, status_code=201, tags=["files"])
def new_file(body: NewFile, request: Request, idempotency_key: str | None = Header(None),
             w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """A file from uploaded bytes, to attach to a post (its id in the post's `files`). Until it's
    posted, only you see it."""
    ctx = request.app.state.ctx
    files = renditions_in(c, w, body)
    kind = body.kind or KIND_OF_ROLE.get(files[0]["role"], "other")
    if kind not in KINDS:
        raise ApiError(400, "invalid_request", f"kind: one of {', '.join(sorted(KINDS))}")
    name = files[0]["name"] if body.name.strip() == "" else re.sub(r"[/\\:]", "-", body.name.strip())
    path = f"{UPLOADS}{p.handle}/{time.strftime('%Y%m%d-%H%M%S', time.gmtime())}-{uuid.uuid4().hex[:6]}-{name}"

    def make():
        asset_id, _, _, _ = ctx.add_version(c, w.id, uploads_project(c, w), path, name, kind, files, p, body.caption)
        return one_file(c, ctx, c.execute(ctx.asset_select + " WHERE a.id = ?", (asset_id,)).fetchone()).model_dump()
    out = once(c, p, idempotency_key, make)
    warm(ctx, files)
    return out


@router.post("/workspaces/{ws}/files/{file}/versions", response_model=FileOut, status_code=201, tags=["files"])
def new_version(file: str, body: NewVersion, request: Request, idempotency_key: str | None = Header(None),
                w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """A new version of a file you can see (the same renditions as the latest is no new version).
    Guests can't."""
    ctx = request.app.state.ctx
    if w.role == "guest":
        raise ApiError(403, "forbidden", "guests can't change files")
    a = file_row(c, ctx, w, p, file)
    files = renditions_in(c, w, body)

    def make():
        ctx.add_version(c, w.id, a["project_slug"], a["path"], a["title"], a["kind"], files, p, body.caption)
        return one_file(c, ctx, c.execute(ctx.asset_select + " WHERE a.id = ?", (a["id"],)).fetchone()).model_dump()
    out = once(c, p, idempotency_key, make)
    warm(ctx, files)
    return out


# ---------------------------------------------------------------- uploads


def upload_id(upl: str) -> str:
    m = re.fullmatch(r"upl_([0-9a-f]{32})", upl or "")
    if not m:
        raise not_found("upload")
    return m[1]


def upload_row(c: sqlite3.Connection, w: Workspace, upl: str) -> sqlite3.Row:
    row = c.execute("SELECT * FROM uploads WHERE id = ? AND workspace_id = ?", (upload_id(upl), w.id)).fetchone()
    if row is None:
        raise ApiError(404, "not_found", "no such upload (finished? start it again: it says if it's done)")
    return row


def done(sha: str, size: int) -> UploadOut:
    return UploadOut(sha256=sha, size=size, done=True, received=size, via="core")


def grant(c: sqlite3.Connection, w: Workspace, up: sqlite3.Row) -> None:
    c.execute("""INSERT INTO blobs (sha256, size, mime, created_at) VALUES (?, ?, ?, ?)
                 ON CONFLICT (sha256) DO UPDATE SET held_on = NULL""",      # stored now: held nowhere else
              (up["sha256"], up["size"], up["mime"], core_db.now()))
    c.execute("INSERT INTO workspace_blobs (workspace_id, sha256, created_at) VALUES (?, ?, ?) ON CONFLICT DO NOTHING",
              (w.id, up["sha256"], core_db.now()))
    c.execute("DELETE FROM uploads WHERE id = ?", (up["id"],))


def part_length(up, n: int) -> int:
    return min(up["part_size"], up["size"] - (n - 1) * up["part_size"])


def to_bucket(c: sqlite3.Connection, ctx, w: Workspace, body: StartUpload) -> UploadOut:
    """Start or resume an upload straight to the bucket: URLs for the parts it hasn't got."""
    from botocore.exceptions import ClientError

    from ..app import choose_part_size

    storage = ctx.storage
    up = c.execute("""SELECT * FROM uploads WHERE workspace_id = ? AND sha256 = ? AND size = ?
                      AND s3_upload_id IS NOT NULL""", (w.id, body.sha256, body.size)).fetchone()
    finished: list[dict] = []
    if up is not None:
        try:
            finished = storage.uploaded_parts(up["sha256"], up["s3_upload_id"], storage.staging_key(up["id"]))
        except ClientError:          # aborted or expired in the bucket: start over
            c.execute("DELETE FROM uploads WHERE id = ?", (up["id"],))
            up = None
    if up is None:
        uid = uuid.uuid4().hex
        c.execute("""INSERT INTO uploads (id, sha256, size, mime, created_at, s3_upload_id, part_size, workspace_id)
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?)""",
                  (uid, body.sha256, body.size, body.mime, core_db.now(),
                   storage.start_multipart(body.sha256, body.mime, storage.staging_key(uid)),
                   choose_part_size(body.size, None), w.id))
        up = c.execute("SELECT * FROM uploads WHERE id = ?", (uid,)).fetchone()
    count = -(-up["size"] // up["part_size"])
    have = {d["PartNumber"] for d in finished if d["Size"] == part_length(up, d["PartNumber"])}
    missing = [n for n in range(1, count + 1) if n not in have]
    urls = storage.part_urls(up["sha256"], up["s3_upload_id"], missing, PART_URL_TTL, storage.staging_key(up["id"]))
    received = sum(part_length(up, n) for n in have)
    c.execute("UPDATE uploads SET received = ? WHERE id = ?", (received, up["id"]))
    return UploadOut(id=f"upl_{up['id']}", sha256=up["sha256"], size=up["size"], done=False, received=received,
                     via="bucket", part_size=up["part_size"],
                     parts=[UploadPartOut(number=n, size=part_length(up, n), url=urls[n]) for n in missing])


@router.post("/workspaces/{ws}/uploads", response_model=UploadOut, tags=["files"])
def start_upload(body: StartUpload, request: Request, w: Workspace = Depends(workspace), p=Depends(actor),
                 c: sqlite3.Connection = Depends(conn)):
    """Start sending bytes (or resume): `done` if the workspace has them already. See `via` for how
    to send them."""
    ctx = request.app.state.ctx
    if has_bytes(c, w.id, body.sha256):
        return done(body.sha256, body.size)
    if ctx.storage.kind == "s3" and body.size > THROUGH_CORE:
        return to_bucket(c, ctx, w, body)
    up = c.execute("""SELECT * FROM uploads WHERE workspace_id = ? AND sha256 = ? AND size = ?
                      AND s3_upload_id IS NULL""", (w.id, body.sha256, body.size)).fetchone()
    if up is None:
        uid = uuid.uuid4().hex
        c.execute("""INSERT INTO uploads (id, sha256, size, mime, created_at, workspace_id)
                     VALUES (?, ?, ?, ?, ?, ?)""", (uid, body.sha256, body.size, body.mime, core_db.now(), w.id))
        (ctx.upload_dir / f"{uid}.part").touch()
        up = c.execute("SELECT * FROM uploads WHERE id = ?", (uid,)).fetchone()
    part = ctx.upload_dir / f"{up['id']}.part"
    received = part.stat().st_size if part.exists() else 0
    return UploadOut(id=f"upl_{up['id']}", sha256=up["sha256"], size=up["size"], done=False, received=received,
                     via="core")


def finish_through_core(c: sqlite3.Connection, ctx, w: Workspace, up: sqlite3.Row) -> UploadOut:
    """Every byte is here: check them against the sha256, store them, and the workspace has them."""
    part = ctx.upload_dir / f"{up['id']}.part"
    h = hashlib.sha256()
    with open(part, "rb") as f:
        while data := f.read(1 << 22):
            h.update(data)
    if h.hexdigest() != up["sha256"]:
        part.unlink(missing_ok=True)
        c.execute("DELETE FROM uploads WHERE id = ?", (up["id"],))
        raise ApiError(400, "invalid_request", "the bytes don't match the sha256: start again")
    if not ctx.storage.has(up["sha256"]):
        ctx.storage.put_file(up["sha256"], part, up["mime"])
    part.unlink(missing_ok=True)
    with core_db.transaction(c):
        grant(c, w, up)
    return done(up["sha256"], up["size"])


@router.put("/workspaces/{ws}/uploads/{upl}", response_model=UploadOut, tags=["files"],
            openapi_extra={"requestBody": {"required": True, "content": {
                "application/octet-stream": {"schema": {"type": "string", "format": "binary"}}}}})
async def send_upload(upl: str, request: Request, offset: int = Query(ge=0, description="= `received`"),
                      w: Workspace = Depends(workspace), p=Depends(caller), c: sqlite3.Connection = Depends(conn)):
    """Bytes for an upload through core, from `offset` (what it has received). The last byte
    finishes it: `done`. A node's too, between its CreateUpload and CompleteUpload (a run's log, MB-669): only
    bytes for an upload already started in this workspace, which is all this route takes."""
    ctx = request.app.state.ctx
    up = upload_row(c, w, upl)
    if up["s3_upload_id"]:
        raise ApiError(409, "conflict", "this upload goes to the bucket: PUT its parts to their URLs")
    part = ctx.upload_dir / f"{up['id']}.part"
    size = part.stat().st_size if part.exists() else 0
    if offset != size:
        raise ApiError(409, "conflict", f"core has {size} bytes of this upload: send from offset={size}")
    with open(part, "ab") as f:
        async for chunk in request.stream():
            size += len(chunk)
            if size > up["size"]:
                break
            f.write(chunk)
    if size > up["size"]:
        part.unlink(missing_ok=True)
        c.execute("DELETE FROM uploads WHERE id = ?", (up["id"],))
        raise ApiError(400, "invalid_request", f"more bytes than the {up['size']} declared: start again")
    if size == up["size"]:
        return await asyncio.to_thread(finish_through_core, c, ctx, w, up)
    c.execute("UPDATE uploads SET received = ? WHERE id = ?", (size, up["id"]))
    return UploadOut(id=upl, sha256=up["sha256"], size=up["size"], done=False, received=size, via="core")


@router.post("/workspaces/{ws}/uploads/{upl}/complete", response_model=UploadOut, tags=["files"])
def complete_upload(upl: str, request: Request, w: Workspace = Depends(workspace), p=Depends(actor),
                    c: sqlite3.Connection = Depends(conn)):
    """After the last part goes to the bucket: core checks them all and the workspace has the bytes."""
    ctx = request.app.state.ctx
    up = upload_row(c, w, upl)
    if not up["s3_upload_id"]:
        part = ctx.upload_dir / f"{up['id']}.part"
        if (part.stat().st_size if part.exists() else 0) != up["size"]:
            raise ApiError(409, "conflict", "not every byte is here yet: PUT the rest first")
        return finish_through_core(c, ctx, w, up)
    storage = ctx.storage
    key = storage.staging_key(up["id"])
    parts = storage.uploaded_parts(up["sha256"], up["s3_upload_id"], key)
    numbers = {d["PartNumber"] for d in parts}
    missing = [n for n in range(1, -(-up["size"] // up["part_size"]) + 1) if n not in numbers]
    if missing or sum(d["Size"] for d in parts) != up["size"]:
        raise ApiError(409, "conflict", f"parts missing: {missing[:20]} (start it again for their URLs)")
    storage.finish_multipart(up["sha256"], up["s3_upload_id"], parts, key)
    if storage.key_sha256(key) != up["sha256"]:
        storage.delete_key(key)
        c.execute("DELETE FROM uploads WHERE id = ?", (up["id"],))
        raise ApiError(400, "invalid_request", "the bytes don't match the sha256: start again")
    storage.adopt(key, up["sha256"])
    with core_db.transaction(c):
        grant(c, w, up)
    return done(up["sha256"], up["size"])


# ---------------------------------------------------------------- notes (review comments on a file)


# a note with its author's handle (the row keeps their number: TYPES-19)
NOTES = "SELECT n.*, au.handle AS author FROM notes n LEFT JOIN members au ON au.id = n.author_id"


def note_out(n: sqlite3.Row) -> NoteOut:
    return NoteOut(id=encode("note", n["id"]), file=encode("file", n["asset_id"]), version=encode("version", n["version_id"]),
                   text=n["body"], timecode=n["timecode"], x=n["x"], y=n["y"], author=n["author"],
                   resolved=bool(n["resolved"]), created_at=iso(n["created_at"]), updated_at=iso(n["updated_at"]),
                   post=encode("post", n["message_id"]) if "message_id" in n.keys() else None,
                   synced_at=iso(n["synced_at"]), sync_info=core_db.loads(n["sync_info"]))


def note_row(c: sqlite3.Connection, ctx, w: Workspace, p, note: str) -> sqlite3.Row:
    n = c.execute(NOTES + " WHERE n.id = ? AND n.deleted = 0", (decode("note", note),)).fetchone()
    if n is None:
        raise not_found("note")
    try:
        file_row(c, ctx, w, p, encode("file", n["asset_id"]))  # a note is seen where its file is
    except ApiError as e:
        raise not_found("note") if e.status == 404 else e      # (a hidden one isn't told apart from none)
    return n


@router.get("/workspaces/{ws}/files/{file}/notes", response_model=list[NoteOut], tags=["files"])
def list_notes(file: str, request: Request, w: Workspace = Depends(workspace), p=Depends(actor),
               c: sqlite3.Connection = Depends(conn)):
    """A file's notes, in time order (those without a timecode last)."""
    a = file_row(c, request.app.state.ctx, w, p, file)
    return [note_out(n) for n in c.execute(NOTES + """ WHERE n.asset_id = ? AND n.deleted = 0
                                              ORDER BY n.timecode IS NULL, n.timecode, n.created_at""", (a["id"],))]


@router.post("/workspaces/{ws}/files/{file}/notes", response_model=NoteOut, status_code=201, tags=["files"])
def new_note(file: str, body: NewNote, request: Request, w: Workspace = Depends(workspace), p=Depends(actor),
             c: sqlite3.Connection = Depends(conn)):
    """A note on a file: at a moment and a spot, if you give them. The machine with the project
    (Resolve) adds it as a marker."""
    if w.role == "guest":
        raise ApiError(403, "forbidden", "guests can't add notes")
    a = file_row(c, request.app.state.ctx, w, p, file)
    version = decode("version", body.version) if body.version else None
    if version and not c.execute("SELECT 1 FROM versions WHERE id = ? AND asset_id = ?", (version, a["id"])).fetchone():
        raise not_found("version")
    with core_db.transaction(c):
        nid = board.add_note(c, a["id"], p.member_id, body.text, version_id=version, timecode=body.timecode,
                             x=body.x, y=body.y)
    return note_out(c.execute(NOTES + " WHERE n.id = ?", (nid,)).fetchone())


@router.patch("/workspaces/{ws}/notes/{note}", response_model=NoteOut, tags=["files"])
def edit_note(note: str, body: NoteChanges, request: Request, w: Workspace = Depends(workspace), p=Depends(actor),
              c: sqlite3.Connection = Depends(conn)):
    """Resolve a note (or open it again): anyone but a guest. Change its words: whoever wrote it."""
    n = note_row(c, request.app.state.ctx, w, p, note)
    if w.role == "guest":
        raise ApiError(403, "forbidden", "guests can't change notes")
    if body.text is not None and n["author_id"] != p.member_id:
        raise ApiError(403, "forbidden", "only whoever wrote a note changes its words")
    c.execute("UPDATE notes SET body = ?, resolved = ?, updated_at = ? WHERE id = ?",
              (body.text.strip() if body.text is not None else n["body"],
               int(body.resolved) if body.resolved is not None else n["resolved"], core_db.now(), n["id"]))
    return note_out(c.execute(NOTES + " WHERE n.id = ?", (n["id"],)).fetchone())


@router.delete("/workspaces/{ws}/notes/{note}", status_code=204, tags=["files"])
def delete_note(note: str, request: Request, w: Workspace = Depends(workspace), p=Depends(actor),
                c: sqlite3.Connection = Depends(conn)):
    """Delete a note: whoever wrote it, or the workspace's owners and admins."""
    n = note_row(c, request.app.state.ctx, w, p, note)
    if n["author_id"] != p.member_id and w.role not in ("owner", "admin"):
        raise ApiError(403, "forbidden", "only whoever wrote a note (or an owner or admin) deletes it")
    with core_db.transaction(c):
        board.delete_note(c, n["id"], p.member_id)
        audit.by(c, p, "note.delete", note, {"author": n["author"]}, w.id)       # who and when, not its words
    return Response(status_code=204)


# ---------------------------------------------------------------- where a file is, and deleting one


@router.get("/workspaces/{ws}/files/{file}/posts", response_model=list[PostInChannel], tags=["files"])
def file_posts(file: str, request: Request, w: Workspace = Depends(workspace), p=Depends(actor),
               c: sqlite3.Connection = Depends(conn)):
    """The posts a file is on that you can see, newest first, each with its channel."""
    from .conversations import channels_out, posts_out

    ctx = request.app.state.ctx
    a = file_row(c, ctx, w, p, file)
    rows = [r for r in board.asset_messages(c, a["id"], p.member_id, limit=50)
            if c.execute("SELECT 1 FROM channels WHERE id = ? AND workspace_id = ?", (r["channel_id"], w.id)).fetchone()]
    posts = posts_out(c, ctx, p.member_id, rows)
    cids = {r["channel_id"] for r in rows}
    channels = {ch.id: ch for ch in channels_out(c, ctx, p.member_id, c.execute(
        f"SELECT * FROM channels WHERE id IN ({','.join('?' * len(cids))})", list(cids)).fetchall())} if cids else {}
    return [PostInChannel(post=o, channel=channels[o.channel]) for o in posts if o.channel in channels]


@router.delete("/workspaces/{ws}/files/{file}", status_code=204, tags=["files"])
def delete_file(file: str, request: Request, w: Workspace = Depends(workspace), p=Depends(actor),
                c: sqlite3.Connection = Depends(conn)):
    """Delete a file, every version and note, and its place in posts: whoever uploaded it, or the
    workspace's owners and admins, through an app. Audited. Its bytes go once nothing else uses them."""
    ctx = request.app.state.ctx
    a = file_row(c, ctx, w, p, file)
    mine = a["path"].startswith(f"{UPLOADS}{p.handle}/")
    if p.token_kind != "app" or not (mine or w.role in ("owner", "admin")):
        raise ApiError(403, "forbidden", "whoever uploaded it, or a workspace's owner or admin, through an app")
    shas = [r[0] for r in c.execute("""SELECT DISTINCT f.sha256 FROM files f JOIN versions v ON v.id = f.version_id
                                       WHERE v.asset_id = ?""", (a["id"],))]
    with core_db.transaction(c):
        c.execute("DELETE FROM notes WHERE asset_id = ?", (a["id"],))
        c.execute("DELETE FROM message_attachments WHERE asset_id = ?", (a["id"],))
        from ...typed import blockrows   # (it imports this module) the posts' files blocks drop it too
        blockrows.unfiled(c, a["id"])
        c.execute("DELETE FROM files WHERE version_id IN (SELECT id FROM versions WHERE asset_id = ?)", (a["id"],))
        c.execute("UPDATE assets SET latest_version_id = NULL WHERE id = ?", (a["id"],))
        c.execute("DELETE FROM versions WHERE asset_id = ?", (a["id"],))
        c.execute("DELETE FROM assets WHERE id = ?", (a["id"],))
        audit.by(c, p, "file.delete", file, {"name": a["title"], "path": a["path"]}, w.id)
    ctx.collect_garbage(c, shas)
    return Response(status_code=204)
