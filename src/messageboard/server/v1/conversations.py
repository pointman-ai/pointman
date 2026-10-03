"""Channels, threads, posts and search, in a workspace.

People (through their apps) and agents use these; nodes don't, since a node never acts as anyone.
Every list pages by cursor; every new post takes an Idempotency-Key, so a retry never posts twice.
"""

from __future__ import annotations

import json
import sqlite3

from fastapi import APIRouter, Depends, Header, Query, Request, Response

from .. import board, db as core_db, search as core_search
from .common import ApiError, Workspace, caller, conn, decode, encode, iso, not_found, workspace
from .models import AuthorOut, ChannelOut, NewPost, NewThread, Page, PostOut, SearchOut, ThreadOut

router = APIRouter()
IDEMPOTENT_SECONDS = 86400


def actor(p=Depends(caller)):
    """A person through an app, or an agent: nodes don't read or post."""
    if p.token_kind == "node":
        raise ApiError(403, "forbidden", "nodes don't read or post; an app or an agent does")
    return p


def visible(c: sqlite3.Connection, w: Workspace, p, channel_id: int) -> sqlite3.Row:
    row = c.execute("""SELECT * FROM channels WHERE id = ? AND workspace_id = ? AND (kind = 'channel'
                       OR id IN (SELECT channel_id FROM channel_members WHERE member_id = ?))""",
                    (channel_id, w.id, p.member_id)).fetchone()
    if row is None:
        raise not_found("channel")
    return row


def thread_row(c: sqlite3.Connection, w: Workspace, p, thr: str) -> sqlite3.Row:
    row = c.execute("SELECT * FROM messages WHERE id = ? AND thread_id IS NULL AND deleted = 0",
                    (decode("thread", thr),)).fetchone()
    if row is None:
        raise not_found("thread")
    visible(c, w, p, row["channel_id"])
    return row


def thread_out(r: sqlite3.Row) -> ThreadOut:
    return ThreadOut(id=encode("thread", r["id"]), channel=encode("channel", r["channel_id"]), title=r["title"],
                     created_at=iso(r["created_at"]), last_post_at=iso(r["last_reply_at"] or r["created_at"]),
                     replies=r["reply_count"])


def posts_out(c: sqlite3.Connection, rows: list[sqlite3.Row]) -> list[PostOut]:
    """In one query each for authors, files and reactions, however many posts."""
    if not rows:
        return []
    ids = [r["id"] for r in rows]
    marks = ",".join("?" * len(ids))
    authors = {r["id"]: r for r in c.execute(
        f"SELECT id, handle, name, kind FROM members WHERE id IN ({','.join('?' * len({r['author_id'] for r in rows}))})",
        list({r["author_id"] for r in rows}))}
    files: dict[int, list[str]] = {}
    for r in c.execute(f"SELECT message_id, asset_id FROM message_attachments WHERE message_id IN ({marks}) "
                       f"ORDER BY message_id, position", ids):
        files.setdefault(r["message_id"], []).append(encode("file", r["asset_id"]))
    reactions: dict[int, dict[str, int]] = {}
    for r in c.execute(f"SELECT message_id, emoji, COUNT(*) n FROM reactions WHERE message_id IN ({marks}) "
                       f"GROUP BY message_id, emoji", ids):
        reactions.setdefault(r["message_id"], {})[r["emoji"]] = r["n"]
    out = []
    for r in rows:
        a = authors[r["author_id"]]
        out.append(PostOut(id=encode("post", r["id"]), thread=encode("thread", r["thread_id"] or r["id"]),
                           channel=encode("channel", r["channel_id"]),
                           author=AuthorOut(id=encode("member", a["id"]), handle=a["handle"], name=a["name"],
                                            kind=a["kind"]),
                           text=r["body"], created_at=iso(r["created_at"]), edited_at=iso(r["edited_at"]),
                           files=files.get(r["id"], []), reactions=reactions.get(r["id"], {})))
    return out


def cursor(value: str | None) -> int | None:
    if value is None:
        return None
    prefix, _, n = value.partition("_")
    if prefix != "cur" or not n.isdigit():
        raise ApiError(400, "invalid_request", "after: pass the `next` of the page before")
    return int(n)


def once(c: sqlite3.Connection, p, key: str | None, make):
    """make() once per Idempotency-Key: a retry with the same key gets the first answer."""
    if key:
        row = c.execute("SELECT response FROM idempotency WHERE member_id = ? AND key = ? AND created_at > ?",
                        (p.member_id, key[:200], core_db.now() - IDEMPOTENT_SECONDS)).fetchone()
        if row:
            return json.loads(row["response"])
    with core_db.transaction(c):
        out = make()
        if key:
            c.execute("INSERT OR REPLACE INTO idempotency (member_id, key, response, created_at) VALUES (?, ?, ?, ?)",
                      (p.member_id, key[:200], json.dumps(out), core_db.now()))
    return out


@router.get("/workspaces/{ws}/channels", response_model=list[ChannelOut], tags=["conversations"])
def channels(w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Channels you can see in the workspace, and your DMs, most recently active first."""
    return [ChannelOut(id=encode("channel", r["id"]), name=r["name"], kind=r["kind"], topic=r["topic"],
                       last_post_at=iso(r["last_message_at"]))
            for r in c.execute("""SELECT * FROM channels WHERE workspace_id = ? AND archived = 0 AND (kind = 'channel'
                                  OR id IN (SELECT channel_id FROM channel_members WHERE member_id = ?))
                                  ORDER BY COALESCE(last_message_at, created_at) DESC""", (w.id, p.member_id))]


@router.get("/workspaces/{ws}/channels/{ch}/threads", response_model=Page[ThreadOut], tags=["conversations"])
def threads(ch: str, after: str | None = None, limit: int = Query(30, ge=1, le=100),
            w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """A channel's threads, the latest activity first."""
    channel = visible(c, w, p, decode("channel", ch))
    before = cursor(after)
    rows = c.execute(f"""SELECT * FROM messages WHERE channel_id = ? AND thread_id IS NULL AND deleted = 0
                         {"AND last_post_id < ?" if before else ""} ORDER BY last_post_id DESC LIMIT ?""",
                     (channel["id"], *([before] if before else []), limit + 1)).fetchall()
    more = len(rows) > limit
    rows = rows[:limit]
    return Page[ThreadOut](items=[thread_out(r) for r in rows],
                           next=f"cur_{rows[-1]['last_post_id']}" if more else None)


@router.post("/workspaces/{ws}/channels/{ch}/threads", response_model=ThreadOut, status_code=201,
             tags=["conversations"])
def new_thread(ch: str, body: NewThread, idempotency_key: str | None = Header(None),
               w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Start a thread with its first post."""
    channel = visible(c, w, p, decode("channel", ch))

    def make():
        mid = board.post(c, channel["id"], p.member_id, body.text, title=body.title)
        return thread_out(board.message(c, mid)).model_dump()
    return once(c, p, idempotency_key, make)


@router.get("/workspaces/{ws}/threads/{thr}", response_model=ThreadOut, tags=["conversations"])
def get_thread(thr: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    return thread_out(thread_row(c, w, p, thr))


@router.get("/workspaces/{ws}/threads/{thr}/posts", response_model=Page[PostOut], tags=["conversations"])
def posts(thr: str, after: str | None = None, limit: int = Query(50, ge=1, le=200),
          w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """A thread's posts, oldest first, starting after `after` (a post id)."""
    root = thread_row(c, w, p, thr)
    since = decode("post", after) if after else 0
    rows = c.execute("""SELECT * FROM messages WHERE (id = ? OR thread_id = ?) AND deleted = 0 AND id > ?
                        ORDER BY id LIMIT ?""", (root["id"], root["id"], since, limit + 1)).fetchall()
    more = len(rows) > limit
    rows = rows[:limit]
    return Page[PostOut](items=posts_out(c, rows), next=encode("post", rows[-1]["id"]) if more else None)


@router.post("/workspaces/{ws}/threads/{thr}/posts", response_model=PostOut, status_code=201, tags=["conversations"])
def reply(thr: str, body: NewPost, idempotency_key: str | None = Header(None),
          w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Reply in a thread. @mentions in the text reach who they name."""
    root = thread_row(c, w, p, thr)

    def make():
        mid = board.post(c, root["channel_id"], p.member_id, body.text, thread_id=root["id"])
        return posts_out(c, [board.message(c, mid)])[0].model_dump()
    return once(c, p, idempotency_key, make)


@router.get("/workspaces/{ws}/search", response_model=SearchOut, tags=["conversations"])
def search(request: Request, q: str = Query(min_length=1, max_length=500), limit: int = Query(20, ge=1, le=100),
           w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Posts that match, by words and (with the search service) by meaning, best first, and their
    threads. Filters in `q`: from:@handle, in:#channel, has:file, is:decision, before:/after:YYYY-MM-DD."""
    rows = core_search.search(c, p.member_id, q, limit, request.app.state.ctx.search_service, workspace_id=w.id)
    roots: dict[int, sqlite3.Row] = {}
    for r in rows:
        tid = r["thread_id"] or r["id"]
        if tid not in roots:
            roots[tid] = board.message(c, tid)
    return SearchOut(posts=posts_out(c, rows), threads=[thread_out(r) for r in roots.values()])
