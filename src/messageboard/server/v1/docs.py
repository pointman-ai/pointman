"""The developer docs as pages (docs.py): each doc's source on GitHub and its published page, so
the apps open a doc link as the page; and asking for them to be published again."""

from __future__ import annotations

import sqlite3

from fastapi import APIRouter, Depends
from pydantic import BaseModel, Field

from .. import docs
from .. import db as core_db
from .common import ApiError, Workspace, caller, conn, encode, iso, workspace

router = APIRouter()


class DocOut(BaseModel):
    name: str = Field(examples=["extensions"])
    title: str | None = Field(None, examples=["Message Board · Extensions and integrations"])
    source: str | None = Field(None, examples=["docs/dev/extensions.md"], description="none for the docs' index")
    github_url: str | None = Field(None, description="its Markdown on GitHub: a link to this opens the page instead")
    page_url: str = Field(examples=["https://spacesheep.dev/@james/message-board-extensions"])
    commit: str | None = Field(None, description="the commit it was last built from")
    published_at: str | None = Field(None, description="when its page last changed")


class PublishOut(BaseModel):
    job: str = Field(examples=["job_2040"])


@router.get("/workspaces/{ws}/docs", response_model=list[DocOut], tags=["docs"])
def list_docs(w: Workspace = Depends(workspace), c: sqlite3.Connection = Depends(conn)):
    """The docs and their pages: a link to a doc on GitHub (`github_url`, `#anchors` too) opens
    `page_url` in the app."""
    return [DocOut(name=r["name"], title=r["title"], source=r["source"], github_url=docs.github_url(r),
                   page_url=r["url"], commit=r["commit_sha"], published_at=iso(r["published_at"]))
            for r in docs.pages(c, w.id)]


@router.post("/workspaces/{ws}/docs/publish", response_model=PublishOut, status_code=202, tags=["docs"])
def publish_docs(w: Workspace = Depends(workspace), p=Depends(caller), c: sqlite3.Connection = Depends(conn)):
    """Build the docs from main and publish the pages that changed, through the Spacesheep
    integration (as on every push to main that changes them)."""
    if w.role == "guest":
        raise ApiError(403, "forbidden", "guests can't publish the docs")
    with core_db.transaction(c):
        rid = docs.queue(c, commit="main", member_id=p.member_id, by=p.handle, workspace_id=w.id)
    return PublishOut(job=encode("job", rid))
