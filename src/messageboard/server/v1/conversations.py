"""Channels, threads, posts and search, in a workspace.

People (through their apps) and agents use these; nodes don't, since a node never acts as anyone.
Every list pages by cursor; every new post takes an Idempotency-Key, so a retry never posts twice.
"""

from __future__ import annotations

import json
import sqlite3

from fastapi import APIRouter, Depends, Header, Query, Request, Response

from .. import audit, board, db as core_db, decisions, search as core_search
from .common import ApiError, Workspace, caller, conn, decode, encode, iso, not_found, workspace
from .models import (Answer, AnswerOut, AnswerResult, AuthorOut, ChannelOut, DecisionOut, EditPost, InboxItem,
                     NeedsYouItem, NewPost, NewThread, Page, PostOut, ReadThrough, SearchOut, ThreadOut)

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
    mentions: dict[int, list[str]] = {}
    for r in c.execute(f"SELECT x.message_id, m.handle FROM mentions x JOIN members m ON m.id = x.member_id "
                       f"WHERE x.message_id IN ({marks}) ORDER BY m.handle", ids):
        mentions.setdefault(r["message_id"], []).append(r["handle"])
    out = []
    for r in rows:
        a = authors[r["author_id"]]
        out.append(PostOut(id=encode("post", r["id"]), thread=encode("thread", r["thread_id"] or r["id"]),
                           channel=encode("channel", r["channel_id"]),
                           author=AuthorOut(id=encode("member", a["id"]), handle=a["handle"], name=a["name"],
                                            kind=a["kind"]),
                           text=r["body"], created_at=iso(r["created_at"]), edited_at=iso(r["edited_at"]),
                           files=files.get(r["id"], []), reactions=reactions.get(r["id"], {}),
                           mentions=mentions.get(r["id"], []), decision=decision_out(r)))
    return out


def decision_out(r: sqlite3.Row) -> DecisionOut | None:
    d = (core_db.loads(r["meta"], {}) or {}).get("decision")
    if not d:
        return None
    a = d.get("answer")
    return DecisionOut(options=d["options"], pick=d.get("pick"), asker=d["asker"],
                       for_=[encode("member", m) for m in d.get("for", [])], status=d["status"],
                       answer=AnswerOut(by=a["handle"], choice=a.get("choice"), text=a["text"], at=iso(a["at"]),
                                        post=encode("post", a["message_id"])) if a else None)


def cursor(value: str | None) -> int | None:
    if value is None:
        return None
    prefix, _, n = value.partition("_")
    if prefix != "cur" or not n.isdigit():
        raise ApiError(400, "invalid_request", "after: pass the `next` of the page before")
    return int(n)


def attachable(c: sqlite3.Connection, request: Request, w: Workspace, p, files: list[str]) -> list[tuple[int, None]]:
    """The files a post attaches: each must be one the poster can see in this workspace."""
    from .files import file_row

    return [(file_row(c, request.app.state.ctx, w, p, f)["id"], None) for f in dict.fromkeys(files)]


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
def list_channels(w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Channels you can see in the workspace, and your DMs, most recently active first."""
    rows = c.execute("""SELECT * FROM channels WHERE workspace_id = ? AND archived = 0 AND (kind = 'channel'
                         OR id IN (SELECT channel_id FROM channel_members WHERE member_id = ?))
                         ORDER BY COALESCE(last_message_at, created_at) DESC""", (w.id, p.member_id)).fetchall()
    dms = [r["id"] for r in rows if r["kind"] == "dm"]
    others: dict[int, list[str]] = {}
    if dms:
        for r in c.execute(f"""SELECT cm.channel_id, m.handle FROM channel_members cm JOIN members m ON m.id = cm.member_id
                               WHERE cm.channel_id IN ({','.join('?' * len(dms))}) AND cm.member_id != ?
                               ORDER BY m.handle""", (*dms, p.member_id)):
            others.setdefault(r["channel_id"], []).append(r["handle"])
    return [ChannelOut(id=encode("channel", r["id"]), name=r["name"], kind=r["kind"], topic=r["topic"],
                       last_post_at=iso(r["last_message_at"]),
                       members=others.get(r["id"], []) if r["kind"] == "dm" else None) for r in rows]


@router.get("/workspaces/{ws}/channels/{ch}/threads", response_model=Page[ThreadOut], tags=["conversations"])
def list_threads(ch: str, after: str | None = None, limit: int = Query(30, ge=1, le=100),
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
def new_thread(ch: str, body: NewThread, request: Request, idempotency_key: str | None = Header(None),
               w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Start a thread with its first post."""
    channel = visible(c, w, p, decode("channel", ch))
    attachments = attachable(c, request, w, p, body.files)

    def make():
        mid = board.post(c, channel["id"], p.member_id, body.text, title=body.title, attachments=attachments)
        return thread_out(board.message(c, mid)).model_dump()
    return once(c, p, idempotency_key, make)


@router.get("/workspaces/{ws}/threads/{thr}", response_model=ThreadOut, tags=["conversations"])
def get_thread(thr: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    return thread_out(thread_row(c, w, p, thr))


@router.get("/workspaces/{ws}/threads/{thr}/posts", response_model=Page[PostOut], tags=["conversations"])
def list_posts(thr: str, after: str | None = None, limit: int = Query(50, ge=1, le=200),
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
def reply(thr: str, body: NewPost, request: Request, idempotency_key: str | None = Header(None),
          w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Reply in a thread. @mentions in the text reach who they name."""
    root = thread_row(c, w, p, thr)
    attachments = attachable(c, request, w, p, body.files)

    def make():
        mid = board.post(c, root["channel_id"], p.member_id, body.text, thread_id=root["id"],
                         attachments=attachments)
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


def post_row(c: sqlite3.Connection, w: Workspace, p, post: str) -> sqlite3.Row:
    row = c.execute("SELECT * FROM messages WHERE id = ? AND deleted = 0", (decode("post", post),)).fetchone()
    if row is None:
        raise not_found("post")
    visible(c, w, p, row["channel_id"])
    return row


@router.patch("/workspaces/{ws}/posts/{post}", response_model=PostOut, tags=["conversations"])
def edit_post(post: str, body: EditPost, w: Workspace = Depends(workspace), p=Depends(actor),
              c: sqlite3.Connection = Depends(conn)):
    """Edit your own post. Mentions follow the new text."""
    row = post_row(c, w, p, post)
    with core_db.transaction(c):
        board.edit(c, row["id"], p.member_id, body.text)
    return posts_out(c, [board.message(c, row["id"])])[0]


@router.delete("/workspaces/{ws}/posts/{post}", status_code=204, tags=["conversations"])
def delete_post(post: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Delete your own post (a workspace's owner and admins may delete any)."""
    row = post_row(c, w, p, post)
    with core_db.transaction(c):
        board.delete(c, row["id"], p.member_id, admin=w.role in ("owner", "admin"))
    return Response(status_code=204)


@router.put("/workspaces/{ws}/posts/{post}/reactions/{emoji}", status_code=204, tags=["conversations"])
def add_reaction(post: str, emoji: str, w: Workspace = Depends(workspace), p=Depends(actor),
          c: sqlite3.Connection = Depends(conn)):
    """Add your reaction (doing it twice is the same as once)."""
    row = post_row(c, w, p, post)
    if not c.execute("SELECT 1 FROM reactions WHERE message_id = ? AND member_id = ? AND emoji = ?",
                     (row["id"], p.member_id, emoji.strip())).fetchone():
        board.toggle_reaction(c, row["id"], p.member_id, emoji)
    return Response(status_code=204)


@router.delete("/workspaces/{ws}/posts/{post}/reactions/{emoji}", status_code=204, tags=["conversations"])
def remove_reaction(post: str, emoji: str, w: Workspace = Depends(workspace), p=Depends(actor),
            c: sqlite3.Connection = Depends(conn)):
    row = post_row(c, w, p, post)
    c.execute("DELETE FROM reactions WHERE message_id = ? AND member_id = ? AND emoji = ?",
              (row["id"], p.member_id, emoji.strip()))
    return Response(status_code=204)


@router.post("/workspaces/{ws}/posts/{post}/answer", response_model=AnswerResult, tags=["conversations"])
def answer_decision(post: str, body: Answer, w: Workspace = Depends(workspace), p=Depends(actor),
           c: sqlite3.Connection = Depends(conn)):
    """Answer a decision: an option's number, or your own words. Posted in the thread as your reply,
    mentioning only the agent that asked. Only someone it's for may answer, and only once."""
    row = post_row(c, w, p, post)
    with core_db.transaction(c):
        reply_id = decisions.answer(c, row["id"], p.member_id, body.choice, body.text)
        audit.by(c, p, "decision.answer", encode("post", row["id"]), {"choice": body.choice, "text": body.text},
                 w.id)
    reply = posts_out(c, [board.message(c, reply_id)])[0]
    return AnswerResult(reply=reply, decision=decision_out(board.message(c, row["id"])))


@router.get("/workspaces/{ws}/inbox", response_model=Page[InboxItem], tags=["attention"])
def list_inbox(after: str | None = None, limit: int = Query(50, ge=1, le=200), w: Workspace = Depends(workspace),
          p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """What's for you, newest first: mentions, DMs, and replies in threads you're in."""
    before = decode("post", after) if after else None
    items = [(r, why) for r, why in board.inbox(c, p.member_id, since=0, limit=1000, newest_first=True)
             if before is None or r["id"] < before]
    chans = {r["id"] for r in c.execute("SELECT id FROM channels WHERE workspace_id = ?", (w.id,))}
    items = [(r, why) for r, why in items if r["channel_id"] in chans]
    more = len(items) > limit
    items = items[:limit]
    out = posts_out(c, [r for r, _ in items])
    return Page[InboxItem](items=[InboxItem(post=o, why=why) for o, (_, why) in zip(out, items)],
                           next=encode("post", items[-1][0]["id"]) if more else None)


@router.get("/workspaces/{ws}/needs-you", response_model=list[NeedsYouItem], tags=["attention"])
def list_needs_you(w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """What's waiting on you, newest first: decisions for you, and agents' questions you haven't answered."""
    chans = {r["id"] for r in c.execute("SELECT id FROM channels WHERE workspace_id = ?", (w.id,))}
    items = [(r, kind) for r, kind in decisions.needs_you(c, p.member_id) if r["channel_id"] in chans]
    posts = posts_out(c, [r for r, _ in items])
    return [NeedsYouItem(kind=kind, post=o, thread=thread_out(board.message(c, r["thread_id"] or r["id"])))
            for o, (r, kind) in zip(posts, items)]


@router.post("/workspaces/{ws}/needs-you/{post}/done", status_code=204, tags=["attention"])
def done_needs_you(post: str, w: Workspace = Depends(workspace), p=Depends(actor),
                   c: sqlite3.Connection = Depends(conn)):
    """Take an item off Needs you (you dealt with it somewhere else)."""
    row = post_row(c, w, p, post)
    decisions.mark_done(c, p.member_id, row["id"])
    return Response(status_code=204)


@router.post("/workspaces/{ws}/threads/{thr}/read", status_code=204, tags=["attention"])
def read_thread(thr: str, body: ReadThrough | None = None, w: Workspace = Depends(workspace), p=Depends(actor),
         c: sqlite3.Connection = Depends(conn)):
    """Mark a thread read, up to a post or all of it."""
    root = thread_row(c, w, p, thr)
    upto = decode("post", body.through) if body and body.through else None
    board.mark_thread_read(c, root["id"], p.member_id, upto)
    return Response(status_code=204)
