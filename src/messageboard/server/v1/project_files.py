"""A project as its TOML file on /v1 (MB-14 phase 2; docs/dev/projects.md section 7): read it with its
revision, and send it back changed. An edit is applied whole or not at all: a file with mistakes is a
422 listing each with its line and column; a field the board changed too since the revision you read
is a 409 listing each conflict.
"""

from __future__ import annotations

import sqlite3

from fastapi import APIRouter, Depends, Header, Response

from .. import db as core_db
from .. import project_files as files
from .. import projects as pj
from .common import ApiError, Workspace, conn, not_found, workspace
from .conversations import actor
from .items import item_row, writer
from .models import ProjectFileApplied, ProjectFileIn, ProjectFileOut

router = APIRouter()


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
                     w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Apply a project file (making the project, if its key is new), in one transaction. With If-Match
    (the revision you read), what you changed is merged with what changed on the board since, and an
    item you took out is dropped; without it, the file wins and nothing is dropped. Answers with the
    file as applied: new items' refs and states filled in, your comments kept."""
    writer(w, p)
    if not pj.KEY.match(key.upper()):
        raise not_found("project")
    tag = (if_match or "").strip().strip('"')
    if tag and not tag.isdigit():
        raise ApiError(400, "invalid_request", "If-Match: the file's revision, a number")
    try:
        with core_db.transaction(c):
            out = files.apply(c, w.id, key, body.text, p.member_id, int(tag) if tag else None)
    except files.FileProblems as e:
        raise ApiError(422, "invalid_request", str(e)[:2000], more={"problems": e.problems}) from None
    except files.FileConflict as e:
        raise ApiError(409, "conflict", str(e), {"ETag": str(e.revision)},
                       more={"revision": e.revision, "conflicts": e.conflicts}) from None
    except pj.ProjectError as e:
        raise ApiError(422, "invalid_request", str(e)) from None
    except LookupError as e:
        raise ApiError(404, "not_found", str(e)) from None
    response.headers["ETag"] = str(out["revision"])
    return out
