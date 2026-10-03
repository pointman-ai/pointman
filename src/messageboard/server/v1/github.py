"""GitHub (github.py): the signed webhook GitHub delivers to, and which repos a workspace's channels
follow."""

from __future__ import annotations

import json
import sqlite3

from fastapi import APIRouter, Depends, Request
from pydantic import BaseModel, Field
from starlette.concurrency import run_in_threadpool

from .. import audit, github
from .. import db as core_db
from .common import ApiError, Workspace, caller, conn, decode, encode, iso, limited, not_found, workspace
from .conversations import visible

router = APIRouter()
MAX_BODY = 5 << 20
BAD_SIGNATURES = (0.2, 10.0)      # per address: a secret can't be guessed by trying many


class GitHubStatus(BaseModel):
    connected: bool = Field(description="core has a webhook secret, so it accepts GitHub's deliveries")
    hook_url: str = Field(description="where a repo webhook or a GitHub App sends its events (content type JSON)")
    events: list[str] = Field(description="the events worth sending")


class FollowIn(BaseModel):
    repo: str = Field(examples=["jamescalam/message-board"], description="owner/name")
    channel: str = Field(examples=["ch_3"])


class FollowOut(BaseModel):
    id: str = Field(examples=["ghf_1"])
    repo: str
    channel: str
    created_at: str | None


EVENTS = ["pull_request", "pull_request_review", "issues", "issue_comment", "push", "workflow_run", "release"]


def follow_out(row) -> FollowOut:
    return FollowOut(id=f"ghf_{row['id']}", repo=row["repo"], channel=encode("channel", row["channel_id"]),
                     created_at=iso(row["created_at"]))


@router.post("/hooks/github", status_code=202, tags=["github"])
async def github_hook(request: Request):
    """GitHub's deliveries. Signed with core's webhook secret (`X-Hub-Signature-256`); anything else
    is refused. Each delivery is handled once, and posts only in channels following its repo."""
    secret = github.webhook_secret()
    if not secret:
        raise ApiError(503, "not_connected", "GitHub isn't connected to this core")
    # never more than MAX_BODY in memory, whatever Content-Length says (or doesn't)
    declared = request.headers.get("content-length", "")
    if declared.isdigit() and int(declared) > MAX_BODY:
        raise ApiError(413, "too_large", "that delivery is too large")
    chunks, size = [], 0
    async for chunk in request.stream():
        size += len(chunk)
        if size > MAX_BODY:
            raise ApiError(413, "too_large", "that delivery is too large")
        chunks.append(chunk)
    body = b"".join(chunks)
    if not github.verify(secret, body, request.headers.get("x-hub-signature-256")):
        limited(("github", request.client.host if request.client else "?"), *BAD_SIGNATURES, "unsigned deliveries")
        raise ApiError(401, "unauthenticated", "the signature doesn't match")
    event = request.headers.get("x-github-event", "")
    if event == "ping":
        return {"ok": True, "posted": 0}
    try:
        payload = json.loads(body)
    except ValueError:
        raise ApiError(400, "invalid_request", "not JSON") from None

    def deliver() -> int:
        c = core_db.connect(request.app.state.ctx.db_path)
        try:
            with core_db.transaction(c):
                return len(github.deliver(c, event, request.headers.get("x-github-delivery"), payload))
        finally:
            c.close()
    return {"ok": True, "posted": await run_in_threadpool(deliver)}


@router.get("/github", response_model=GitHubStatus, tags=["github"])
def github_status(request: Request, p=Depends(caller)):
    """Whether GitHub is connected, and what to give GitHub to connect a repo."""
    base = str(request.base_url).rstrip("/")
    return GitHubStatus(connected=bool(github.webhook_secret()), hook_url=f"{base}/v1/hooks/github",
                        events=EVENTS)


@router.get("/workspaces/{ws}/github/follows", response_model=list[FollowOut], tags=["github"])
def list_follows(w: Workspace = Depends(workspace), c: sqlite3.Connection = Depends(conn)):
    """The repos this workspace's channels follow."""
    return [follow_out(r) for r in c.execute("SELECT * FROM github_follows WHERE workspace_id = ? ORDER BY id",
                                             (w.id,))]


@router.post("/workspaces/{ws}/github/follows", response_model=FollowOut, status_code=201, tags=["github"])
def add_follow(body: FollowIn, w: Workspace = Depends(workspace), p=Depends(caller),
               c: sqlite3.Connection = Depends(conn)):
    """A channel follows a repo: its PRs, reviews, CI, issues, pushes and releases post there."""
    if w.role == "guest":
        raise ApiError(403, "forbidden", "guests can't connect repos")
    ch = visible(c, w, p, decode("channel", body.channel))
    if ch["kind"] != "channel":
        raise ApiError(400, "invalid_request", "only a channel can follow a repo, not a DM")
    with core_db.transaction(c):
        fid = github.follow(c, w.id, body.repo.strip(), ch["id"], p.member_id)
        audit.by(c, p, "github.follow", f"ghf_{fid}", {"repo": body.repo, "channel": body.channel}, w.id)
    return follow_out(c.execute("SELECT * FROM github_follows WHERE id = ?", (fid,)).fetchone())


@router.delete("/workspaces/{ws}/github/follows/{follow}", status_code=204, tags=["github"])
def remove_follow(follow: str, w: Workspace = Depends(workspace), p=Depends(caller),
                  c: sqlite3.Connection = Depends(conn)):
    prefix, _, n = follow.partition("_")
    row = c.execute("SELECT * FROM github_follows WHERE id = ? AND workspace_id = ?",
                    (int(n) if prefix == "ghf" and n.isdigit() else -1, w.id)).fetchone()
    if row is None:
        raise not_found("follow")
    if w.role == "guest":
        raise ApiError(403, "forbidden", "guests can't disconnect repos")
    with core_db.transaction(c):
        c.execute("DELETE FROM github_follows WHERE id = ?", (row["id"],))
        audit.by(c, p, "github.unfollow", follow, {"repo": row["repo"]}, w.id)
