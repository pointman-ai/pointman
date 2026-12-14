"""Posts an extension reads (EXT-151; James, thread 49759 [54134], [54148]: "Extensions may read posts"): the board's
posts as the extension's robot member (robots.extension_robot) sees them, through its node's `core.call`. The
Spacesheep extension finds where a page is talked about from the posts that link it (EXT-150).

- **Who:** a node's token alone, for an extension its machine runs now (as node_post checks `as_extension`), whose
  manifest at the version that machine runs grants `[permissions] read = true`: else 403. The node names the
  extension (`extension=`, set by the node over whatever the extension sent), never the extension itself.
- **What:** only what the robot may read: the workspace's open channels and the DMs it's in, never another. A channel it
  can't read is a 404, as one that isn't there.
- **Routes,** GET only: posts that link pages (`posts?link=`), a search (`posts/search?q=`, search_posts' words and
  filters), a channel's posts or a thread's (`channels/{id}/posts?in_thread=`, as list_posts pages them), and one
  member by handle (`members/{handle}`: who spawned and despawned it, EXT-214).
- **A post** is `{id, channel_id, in_thread, author: {id, handle}, created_at, text, links}`: its words and its link
  chips, nothing else (no blocks, files or reactions).
"""

from __future__ import annotations

import re
import sqlite3
from typing import Literal

from fastapi import APIRouter, Depends, Query, Request

from .. import audit, board, ext_commands, extension_releases, node_binding, replies, robots
from .. import db as core_db
from .. import search as core_search
from .common import ApiError, conn, decode, encode, iso, not_found
from .health import node

router = APIRouter()
EXT = re.compile(r"[a-z][a-z0-9_]{1,31}")        # an extension's id (extensions/manifest.py)
MAX_LINKS = 10
LINK_MAX = 2048                                 # as a post's links (board.post, CreatePost)
URL = re.compile(r"https://[^\s<>\"'`()\[\]{}|\\^]+")
TRAILING = ".,;:!?*_~"                          # after a link in words: the sentence's, not the link's
SEEN = """c.workspace_id = ? AND (c.kind = 'channel' OR c.id IN (SELECT channel_id FROM channel_members WHERE member_id = ?))"""


def reader(c: sqlite3.Connection, p, ext: str) -> tuple[int, int]:
    """(workspace, robot member) for a node reading as `ext`: its machine runs `ext` now, and the manifest of the
    version it runs grants `read`; else 403."""
    if not EXT.fullmatch(ext or ""):
        raise ApiError(400, "invalid_request", "extension: an extension's id (the node sets it)")
    machine = node_binding.machine_of(c, p.token_id)
    if not machine or machine not in ext_commands.machines_running(c, ext):
        raise ApiError(403, "forbidden", f"{machine or 'this node'} isn't running {ext}")
    ws = audit.workspace_of(c, p.member_id)
    version = ext_commands.version_on(c, machine, ext)
    entry = extension_releases.catalogue(c, workspace_id=ws, only=(ext, version)).get(ext) if version else None
    if entry is None or not entry.manifest.permissions.read:
        raise ApiError(403, "forbidden", f"{ext} may not read posts: its permissions have no read = true"
                       + (f" ({version} on {machine})" if version else f" (no version of it known on {machine})"))
    with core_db.transaction(c):
        robot = robots.extension_robot(c, ws, ext)
    return ws, robot


def bare(url: str) -> str:
    """A link as links are matched: without its #fragment, ?query or a trailing /."""
    return url.split("#", 1)[0].split("?", 1)[0].rstrip("/")


def links_in(text: str | None) -> set[str]:
    """The https links in a post's words, each bare."""
    return {bare(u.rstrip(TRAILING)) for u in URL.findall(text or "")}


def posts_of(c: sqlite3.Connection, rows: list) -> list[dict]:
    """Rows of messages as an extension reads them, their authors and link chips in two lookups."""
    ids = [r["id"] for r in rows]
    if not ids:
        return []
    authors = sorted({r["author_id"] for r in rows})
    handles = {r["id"]: r["handle"] for r in c.execute(
        f"SELECT id, handle FROM members WHERE id IN ({','.join('?' * len(authors))})", authors)}
    links: dict[int, list[str]] = {}
    for r in c.execute(f"SELECT post_id, url FROM post_links WHERE post_id IN ({','.join('?' * len(ids))}) "
                       "ORDER BY post_id, at", ids):
        links.setdefault(r["post_id"], []).append(r["url"])
    return [{"id": encode("post", r["id"]), "channel_id": r["channel_id"], "in_thread": encode("post", r["in_thread"]),
             "author": {"id": encode("member", r["author_id"]), "handle": handles.get(r["author_id"])},
             "created_at": iso(r["created_at"]), "text": r["body"] or "", "links": links.get(r["id"], [])}
            for r in rows]


@router.get("/node/ext/posts", include_in_schema=False)
def linked_posts(extension: str = "", link: list[str] = Query([]), limit: int = Query(20, ge=1, le=50),
                 p=Depends(node), c: sqlite3.Connection = Depends(conn)) -> dict:
    """Posts whose words or link chips have any of the links (each matched bare: no ?query, #fragment or trailing /),
    oldest first: `{posts}`."""
    if not 1 <= len(link) <= MAX_LINKS:
        raise ApiError(400, "invalid_request", f"link: 1 to {MAX_LINKS} links")
    wanted = set()
    for url in link:
        if not url.startswith("https://") or len(url) > LINK_MAX or len(bare(url)) <= len("https://"):
            raise ApiError(400, "invalid_request", f"link: an https link, at most {LINK_MAX:,} characters: {url[:200]}")
        wanted.add(bare(url))
    ws, robot = reader(c, p, extension)
    # candidates by SQL (a chip that starts with one, or words that have one), each then checked bare
    likes = [f"{core_db.like_escape(u)}%" for u in sorted(wanted)]
    chips = " OR ".join(["l.url LIKE ? ESCAPE '\\'"] * len(likes))
    words = " OR ".join(["m.body LIKE ? ESCAPE '\\'"] * len(likes))
    rows = c.execute(f"""SELECT m.* FROM messages m JOIN channels c ON c.id = m.channel_id
                         WHERE {SEEN} AND m.deleted = 0 AND (EXISTS (SELECT 1 FROM post_links l WHERE l.post_id = m.id AND ({chips}))
                                          OR {words})
                         ORDER BY m.id""", (ws, robot, *likes, *(f"%{x}" for x in likes))).fetchall()
    chips_of: dict[int, set[str]] = {}
    if rows:
        for r in c.execute(f"SELECT post_id, url FROM post_links WHERE post_id IN ({','.join('?' * len(rows))})",
                           [r["id"] for r in rows]):
            chips_of.setdefault(r["post_id"], set()).add(bare(r["url"]))
    found = [r for r in rows if (chips_of.get(r["id"], set()) | links_in(r["body"])) & wanted][:limit]
    return {"posts": posts_of(c, found)}


@router.get("/node/ext/posts/search", include_in_schema=False)
def search_posts(request: Request, extension: str = "", q: str = Query(min_length=1, max_length=500),
                 limit: int = Query(20, ge=1, le=50), p=Depends(node), c: sqlite3.Connection = Depends(conn)) -> dict:
    """Posts that match, best first, as search_posts finds them (its words and filters: from:@handle, has:file,
    is:decision, before:/after:YYYY-MM-DD) among those the robot sees: `{posts}`."""
    ws, robot = reader(c, p, extension)
    try:
        rows = core_search.search(c, robot, q, limit, request.app.state.ctx.search_service, workspace_id=ws)
    except board.BoardError as e:
        raise ApiError(400, "invalid_request", str(e)) from None
    return {"posts": posts_of(c, rows)}


@router.get("/node/ext/channels/{channel}/posts", include_in_schema=False)
def channel_posts(channel: str, extension: str = "", order: Literal["oldest", "newest"] = "oldest",
                  in_thread: str | None = None, after: str | None = None, limit: int = Query(50, ge=1, le=200),
                  p=Depends(node), c: sqlite3.Connection = Depends(conn)) -> dict:
    """A channel's posts (or with in_thread, that post's thread), oldest first after `after`, or newest first before
    it, as list_posts pages them: `{posts, next}`. `channel` is its number or ch_<number>."""
    ws, robot = reader(c, p, extension)
    number = channel.removeprefix("ch_")
    if not (number.isascii() and number.isdigit()) or len(number) > 18:
        raise not_found("channel")
    cid = int(number)
    if c.execute(f"SELECT 1 FROM channels c WHERE c.id = ? AND {SEEN}", (cid, ws, robot)).fetchone() is None:
        raise not_found("channel")
    if in_thread is not None:
        first = replies.first_post(c, decode("post", in_thread))
        if first is None or first["channel_id"] != cid:
            raise ApiError(422, "invalid_request", "in_thread: a post in this channel")
        where, args = "(id = ? OR in_thread = ?)", [first["id"], first["id"]]
    else:
        where, args = "channel_id = ? AND (in_thread IS NULL OR also_in_channel)", [cid]
    mark = decode("post", after) if after else None
    if order == "newest":
        rows = c.execute(f"""SELECT * FROM messages WHERE {where} AND deleted = 0 {"AND id < ?" if mark else ""}
                             ORDER BY id DESC LIMIT ?""", (*args, *([mark] if mark else []), limit + 1)).fetchall()
    else:
        rows = c.execute(f"""SELECT * FROM messages WHERE {where} AND deleted = 0 AND id > ? ORDER BY id LIMIT ?""",
                         (*args, mark or 0, limit + 1)).fetchall()
    more = len(rows) > limit
    rows = rows[:limit]
    return {"posts": posts_of(c, rows), "next": encode("post", rows[-1]["id"]) if more else None}


@router.get("/node/ext/members/{handle}", include_in_schema=False)
def ext_member(handle: str, extension: str = "", p=Depends(node), c: sqlite3.Connection = Depends(conn)) -> dict:
    """One member of the workspace by handle (EXT-214: whom a finished agent's page comment goes to): `{handle, kind,
    despawned_at, spawned_by, despawned_by}`, the last two `{handle, kind}` or null. One at a time, never a list."""
    ws, _ = reader(c, p, extension)
    m = c.execute("""SELECT m.handle, m.kind, m.despawned_at, s.handle AS s_handle, s.kind AS s_kind,
                            d.handle AS d_handle, d.kind AS d_kind
                     FROM members m JOIN workspace_members w ON w.member_id = m.id
                     LEFT JOIN members s ON s.id = m.spawned_by LEFT JOIN members d ON d.id = m.despawned_by
                     WHERE w.workspace_id = ? AND m.handle = ?""", (ws, handle.lstrip("@").lower())).fetchone()
    if m is None:
        raise not_found("member")
    who = lambda x: {"handle": m[f"{x}_handle"], "kind": m[f"{x}_kind"]} if m[f"{x}_handle"] else None
    return {"handle": m["handle"], "kind": m["kind"], "despawned_at": iso(m["despawned_at"]),
            "spawned_by": who("s"), "despawned_by": who("d")}
