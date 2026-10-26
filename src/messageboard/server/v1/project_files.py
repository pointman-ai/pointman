"""A project as its TOML file on /v1 (MB-14 phase 2; docs/dev/projects.md section 7): read it with its
revision, and send it back changed. An edit is applied whole or not at all: a file with mistakes is a
422 listing each with its line and column; a field the board changed too since the revision you read
is a 409 listing each conflict.
"""

from __future__ import annotations

import sqlite3
from typing import Annotated

from fastapi import APIRouter, Depends, Header, Query, Response

from .. import db as core_db
from .. import project_files as files
from .. import project_sources
from .. import projects as pj
from .. import refs as refs_
from .. import search
from .common import ApiError, Workspace, conn, iso, not_found, workspace
from .conversations import actor
from .items import item_row, writer
from .models import (ConnectedProject, ConnectProject, ProjectFileApplied, ProjectFileIn, ProjectFileOut,
                     ProjectThreadsOut)

router = APIRouter()


class _DryRun(Exception):
    """A check of a file (`?dry_run=true`): applied in its transaction, answered, and rolled back."""

    def __init__(self, out: dict):
        super().__init__("dry run")
        self.out = out


@router.get("/workspaces/{ws}/projects/{key}/toml", response_model=ProjectFileOut, tags=["projects"])
def get_project_file(key: str, response: Response, w: Workspace = Depends(workspace), p=Depends(actor),
                     c: sqlite3.Connection = Depends(conn)):
    """The project's file (TOML) as it is now, keeping the comments and order of the last one applied.
    Send `revision` back as If-Match with your edit."""
    proj = item_row(c, w, key)
    if proj["level"] != "project":
        raise not_found("project")
    with core_db.transaction(c):
        text, rev = files.read(c, proj)
    response.headers["ETag"] = str(rev)
    return ProjectFileOut(project=proj["ref"], revision=rev, text=text)


@router.put("/workspaces/{ws}/projects/{key}/toml", response_model=ProjectFileApplied, tags=["projects"])
def put_project_file(key: str, body: ProjectFileIn, response: Response, if_match: str | None = Header(None),
                     dry_run: Annotated[bool, Query(description="check it: the same answer, nothing saved")] = False,
                     w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Apply a project file (making the project, if its key is new), in one transaction. With If-Match
    (the revision you read), what you changed is merged with what changed on the board since, and an
    item you took out is dropped; without it, the file wins and nothing is dropped. Answers with the
    file as applied: new items' refs and states filled in, your comments kept. With `dry_run`, the file is
    checked the same way and nothing is saved (`pointman projects check`, MB-379)."""
    writer(w, p)
    if not pj.KEY.match(key.upper()):
        raise not_found("project")
    tag = (if_match or "").strip().strip('"')
    if tag and not tag.isdigit():
        raise ApiError(400, "invalid_request", "If-Match: the file's revision, a number")
    try:
        with core_db.transaction(c):
            out = files.apply(c, w.id, key, body.text, p.member_id, int(tag) if tag else None)
            if dry_run:
                raise _DryRun(out)
    except _DryRun as d:
        return d.out
    except files.FileProblems as e:
        raise ApiError(422, "invalid_request", str(e)[:2000], more={"problems": e.problems}) from None
    except files.FileConflict as e:
        raise ApiError(409, "conflict", str(e), {"ETag": str(e.revision)},
                       more={"revision": e.revision, "conflicts": e.conflicts}) from None
    except pj.ProjectError as e:
        raise ApiError(422, "invalid_request", str(e)) from None
    except LookupError as e:
        raise ApiError(404, "not_found", str(e)) from None
    with core_db.transaction(c):   # an agent's edits are its work (`working`)
        changed = [o["ref"] for o in out["operations"] if o.get("ref")] + [r for r in out["created"].values() if r]
        pj.touched(c, p.member_id, [i for i in (_id(c, w, r) for r in changed) if i])
    response.headers["ETag"] = str(out["revision"])
    return out


def _id(c, w: Workspace, ref: str) -> int | None:
    try:
        return pj.item(c, w.id, ref)["id"]
    except LookupError:
        return None


def _owners(w: Workspace, p, what: str = "the workspace file (teams, kinds, initiatives) is") -> None:
    if w.role not in ("owner", "admin"):
        raise ApiError(403, "forbidden", f"{what} for owners and admins")


@router.get("/workspaces/{ws}/projects.toml", response_model=ProjectFileOut, tags=["projects"])
def get_workspace_file(response: Response, w: Workspace = Depends(workspace), p=Depends(actor),
                       c: sqlite3.Connection = Depends(conn)):
    """The workspace file (TOML): teams and their sprint cadences, initiatives, and kinds."""
    with core_db.transaction(c):
        text, rev = files.read_workspace(c, w.id)
    response.headers["ETag"] = str(rev)
    return ProjectFileOut(project="workspace", revision=rev, text=text)


@router.put("/workspaces/{ws}/projects.toml", response_model=ProjectFileApplied, tags=["projects"])
def put_workspace_file(body: ProjectFileIn, response: Response, if_match: str | None = Header(None),
                       dry_run: Annotated[bool, Query(description="check it: the same answer, nothing saved")] = False,
                       w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Apply the workspace file, as a project file is: one transaction, three ways with If-Match. A
    kind is refused while items would be left in a state it no longer has. Owners and admins."""
    _owners(w, p)
    tag = (if_match or "").strip().strip('"')
    if tag and not tag.isdigit():
        raise ApiError(400, "invalid_request", "If-Match: the file's revision, a number")
    try:
        with core_db.transaction(c):
            out = files.apply_workspace(c, w.id, body.text, p.member_id, int(tag) if tag else None)
            if dry_run:
                raise _DryRun(out)
    except _DryRun as d:
        return d.out
    except files.FileProblems as e:
        raise ApiError(422, "invalid_request", str(e)[:2000], more={"problems": e.problems}) from None
    except files.FileConflict as e:
        raise ApiError(409, "conflict", str(e), {"ETag": str(e.revision)},
                       more={"revision": e.revision, "conflicts": e.conflicts}) from None
    except pj.ProjectError as e:
        raise ApiError(422, "invalid_request", str(e)) from None
    response.headers["ETag"] = str(out["revision"])
    return out


# ---------------------------------------------------------------- the projects a Project pane shows (MB-376)


def project_out(x: dict) -> ConnectedProject:
    """A project as project_sources lists it, on /v1 (its archived_at as ISO)."""
    return ConnectedProject(**{**x, "archived_at": iso(x.get("archived_at"))})


@router.get("/workspaces/{ws}/projects", response_model=list[ConnectedProject], tags=["projects"])
def list_projects(archived: bool = Query(False, description="the archived ones instead (MB-537)"),
                  w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Every live project here, with where its board comes from: core's own (`native`), or an extension's pane
    (`{extension, open, target}`). The Project pane offers these. `archived`: every archived one instead, each
    with when."""
    return [project_out(x) for x in project_sources.listing(c, w.id, archived)]


THREADS = 500


@router.get("/workspaces/{ws}/projects/{key}/threads", response_model=ProjectThreadsOut, tags=["projects"])
def project_threads(key: str, w: Workspace = Depends(workspace), p=Depends(actor),
                    c: sqlite3.Connection = Depends(conn)) -> ProjectThreadsOut:
    """A project's threads (EXT-70; loupe, thread 17979 [19193]: the trace navigator filters by project): its
    channel's, each of its items' own, and every thread with a post about one of its items, carrying it or naming it
    (projects.about, MB-618; patchbay, [19201]: most of a project's work is in other channels' threads). As Refs, the
    latest activity first. Only threads you can read, at most 500. An archived project's too, read by its key."""
    it = item_row(c, w, key)
    if it["level"] != "project":
        raise not_found("project")
    seen = search.visible_channels(c, p.member_id, w.id)
    if not seen:
        return ProjectThreadsOut(threads=[])
    items = [r[0] for r in c.execute("SELECT id FROM items WHERE workspace_id = ? AND (project_id = ? OR id = ?)",
                                     (w.id, it["id"], it["id"]))]
    pairs, args = pj.about(items)
    ids = [r[0] for r in c.execute(
        f"""SELECT t.id FROM messages t WHERE t.thread_id IS NULL AND t.deleted = 0
            AND t.channel_id IN ({",".join("?" * len(seen))})
            AND (t.channel_id = CAST(? AS BIGINT)
                 OR t.id IN (SELECT thread_id FROM items WHERE thread_id IS NOT NULL AND (project_id = ? OR id = ?))
                 OR t.id IN (SELECT COALESCE(m.thread_id, m.id) FROM ({pairs}) a JOIN messages m ON m.id = a.post_id
                             WHERE m.deleted = 0))
            ORDER BY t.last_post_id DESC NULLS LAST LIMIT ?""",
        (*seen, it["channel_id"], it["id"], it["id"], *args, THREADS))]
    named = refs_.Refs(c, w.id, p.member_id)
    for t in ids:
        named.want_thread(t)
    named.resolve()
    return ProjectThreadsOut(threads=[named.thread(t) for t in ids])


def _archived(verb: str, key: str, w: Workspace, p, c: sqlite3.Connection) -> ConnectedProject:
    """Archive or restore a project (MB-537): any person in the workspace, an agent only one it owns."""
    writer(w, p)
    it = item_row(c, w, key)
    if it["level"] != "project":
        raise not_found("project")
    if why := pj.archive_refusal(c, it, p, verb):
        raise ApiError(403, "forbidden", why)
    try:
        with core_db.transaction(c):
            (pj.archive if verb == "archive" else pj.restore)(c, pj.item(c, w.id, it["id"]), p)
    except pj.ProjectError as e:
        raise ApiError(409, "conflict", str(e)) from None
    return project_out(project_sources.one(c, it["id"]))


@router.post("/workspaces/{ws}/projects/{key}/archive", response_model=ConnectedProject, tags=["projects"])
def archive_project(key: str, w: Workspace = Depends(workspace), p=Depends(actor),
                    c: sqlite3.Connection = Depends(conn)):
    """Archive a project: it leaves the project lists, task search and auto mode (none of its items wakes anyone),
    and stays as it is, read by its key, until it's restored. Any person in the workspace; an agent only one it
    owns. 409 if it's archived already."""
    return _archived("archive", key, w, p, c)


@router.post("/workspaces/{ws}/projects/{key}/restore", response_model=ConnectedProject, tags=["projects"])
def restore_project(key: str, w: Workspace = Depends(workspace), p=Depends(actor),
                    c: sqlite3.Connection = Depends(conn)):
    """Bring an archived project back as it was: into the lists, task search and auto mode. Who may: as for
    archiving. 409 if it isn't archived."""
    return _archived("restore", key, w, p, c)


def _refused(e: project_sources.Refused) -> ApiError:
    code = {400: "invalid_request", 404: "not_found", 409: "conflict"}.get(e.status, "invalid_request")
    return ApiError(e.status, code, e.message)


@router.post("/workspaces/{ws}/projects", response_model=ConnectedProject, status_code=201, tags=["projects"])
def connect_project(body: ConnectProject, w: Workspace = Depends(workspace), p=Depends(actor),
                    c: sqlite3.Connection = Depends(conn)):
    """A new project for the Project pane: a native one (its key and name), or one an extension serves (the
    `{extension, open, target}` its board pane's `targets` command offered). Whoever may make a project may: any
    member or agent, not a guest (James, thread 22216 [22516], MB-655). Disconnecting one deletes it, so that stays
    the owners' and admins', as deleting an item is."""
    writer(w, p)
    try:
        with core_db.transaction(c):
            return ConnectedProject(**project_sources.connect(c, w.id, body.key, body.name, body.source, p.member_id))
    except project_sources.Refused as e:
        raise _refused(e) from None


@router.delete("/workspaces/{ws}/projects/{key}", status_code=204, tags=["projects"])
def disconnect_project(key: str, w: Workspace = Depends(workspace), p=Depends(actor),
                       c: sqlite3.Connection = Depends(conn)):
    """Take a project an extension serves off the panes (its items stay in the tracker). Owners and admins."""
    _owners(w, p, "disconnecting a project is")
    try:
        with core_db.transaction(c):
            project_sources.disconnect(c, w.id, key, p)
    except project_sources.Refused as e:
        raise _refused(e) from None
    return Response(status_code=204)

