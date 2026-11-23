"""Channels, threads, posts and search, in a workspace.

People (through their apps) and agents use these. A node reads them (GET) as its machine's own member, an agent, and
never writes, since a node never acts as anyone (MB-549). With `Pointman-Reads-As: owner` it reads its machine's owner's
Needs you and events, DMs among them, and nothing else (common.reads_as_owner, PT-6), for `pm`'s view.
Every list pages by cursor; every new post takes an Idempotency-Key, so a retry never posts twice.
"""

from __future__ import annotations

import json
import re
import sqlite3
from typing import Literal

from fastapi import APIRouter, Depends, Header, Query, Request, Response

from .. import agent_registry, agent_extensions, alerts, answer, audit, board, commands as table, db as core_db, decisions, ext_commands, names, pins, post_pins, projects, refs as refs_, replies, search as core_search, secret_access, secret_requests, spawning, text_refs, thread_status
from ..renditions import RESIZABLE
from .common import ApiError, Workspace, caller, conn, decode, encode, iso, moment, not_found, workspace
from .models import (Answer, AnswerOut, AnswerResult, TextRefOut, AttachedFileOut, AuthorOut, ChannelChanges, ChannelOut, ChannelRead,
                     DecisionOut, SignInOut, EditPost, InboxCount, InboxItem, InboxPage, InboxSeen,
                     LastPostOut, MentionOut, NeedDone, NeedsYouItem, NewChannel, NewDM, NewPost, NewThread, Page, PinOut, PostInThread,
                     PostItemOut, PostOut, PresentOut,
                     StatusLineOut, ProfileOut, ProfilePostOut, ProfileStatsOut, RankedHit, RankedOut,
                     ReactionOut, ReadThrough, RenditionOut, ReplyQuoteOut, SearchOut, Settle, SideFollowOut, SideOut,
                     SpawnOut, SyncOut, ThreadChanges, ThreadFileOut, ThreadOut, ThreadRef)

router = APIRouter()
IDEMPOTENT_SECONDS = core_db.IDEMPOTENT_SECONDS


def actor(request: Request, p=Depends(caller)):
    """A person through an app, or an agent. A node only reads (MB-549, shipwright [16911]): as its machine's own
    member, which `visible()` and the walls treat as any agent. The method is checked here, not a list of routes, so
    no route that writes can let a node through."""
    if p.token_kind == "node" and request.method != "GET":
        raise ApiError(403, "forbidden", "nodes don't read or post; an app or an agent does")
    return p


def visible(c: sqlite3.Connection, w: Workspace, p, channel_id: int) -> sqlite3.Row:
    row = c.execute("""SELECT * FROM channels WHERE id = ? AND workspace_id = ? AND deleted_at IS NULL
                       AND (kind = 'channel' OR id IN (SELECT channel_id FROM channel_members WHERE member_id = ?))""",
                    (channel_id, w.id, p.member_id)).fetchone()
    if row is None:
        gone = c.execute("SELECT name FROM channels WHERE id = ? AND workspace_id = ? AND kind = 'channel' "
                         "AND deleted_at IS NOT NULL", (channel_id, w.id)).fetchone()
        if gone is not None:
            raise ApiError(404, "not_found", f"#{gone['name']} was deleted")
        raise not_found("channel")
    answer.channels([row])
    return row


def thread_row(c: sqlite3.Connection, w: Workspace, p, thr: str) -> sqlite3.Row:
    row = c.execute("SELECT * FROM messages WHERE id = ? AND thread_id IS NULL AND deleted = 0",
                    (decode("thread", thr),)).fetchone()
    if row is None:
        raise not_found("thread")
    visible(c, w, p, row["channel_id"])
    answer.messages([row])
    return row


def core(request: Request):
    """Core's shared pieces (signing links, serializers), for routes that draw posts and files."""
    return request.app.state.ctx


def marks(ids) -> str:
    return ",".join("?" * len(ids))


THUMB_ROLES = ("thumb", "poster")
SCREEN = "&w=640"           # a screen-sized WebP of an image (any w= works)
ITEMS = 5                   # tasks beside a search's posts: by words alone, so the search stays one embedding


def attached_file(asset_id: int, title: str, kind: str, v: dict | None) -> AttachedFileOut:
    files = v["files"] if v else []
    main = next((f for f in files if f["role"] not in THUMB_ROLES), files[0] if files else None)
    thumb = next((f for f in files if f["role"] in THUMB_ROLES), None)

    def screen(f: dict) -> str:
        return f["url"] + SCREEN if (f["mime"] or "") in RESIZABLE else f["url"]
    shown = thumb or (main if main and main["role"] == "image" else None)
    return AttachedFileOut(
        id=encode("file", asset_id), name=title, kind=kind, version=encode("version", v["id"]) if v else None,
        number=v["number"] if v else None, role=main["role"] if main else None, mime=main["mime"] if main else None,
        size=main["size"] if main else None, width=main["width"] if main else None,
        height=main["height"] if main else None, duration=main["duration"] if main else None,
        url=main["url"] if main else None, thumb_url=screen(shown) if shown else None,
        stream_url=main.get("stream_url") if main else None, page_url=v["page_url"] if v else None,
        renditions=[RenditionOut(**{k: f.get(k) for k in RenditionOut.model_fields}) for f in files])


def attached(c: sqlite3.Connection, ctx, message_ids: list[int]) -> dict[int, list[AttachedFileOut]]:
    """Each post's files, in order: three queries however many posts (attachments, versions, files), and none for
    posts the answer read them for already (answer.py: a thread's page read its first post's twice; VEL-9)."""
    if not message_ids:
        return {}
    have = answer.rows()
    kept = have.attached if have is not None else {}
    if want := [m for m in dict.fromkeys(message_ids) if m not in kept]:
        rows = c.execute(f"""SELECT x.message_id, x.asset_id, COALESCE(x.version_id, a.latest_version_id) AS version_id,
                                    a.title, a.kind FROM message_attachments x JOIN assets a ON a.id = x.asset_id
                             WHERE x.message_id IN ({marks(want)}) ORDER BY x.message_id, x.position""",
                         want).fetchall()
        vids = sorted({r["version_id"] for r in rows if r["version_id"]})
        versions = {v["id"]: v for v in ctx.versions_out(c, c.execute(
            f"SELECT * FROM versions WHERE id IN ({marks(vids)})", vids).fetchall())} if vids else {}
        got: dict[int, list[AttachedFileOut]] = {m: [] for m in want}
        for r in rows:
            got[r["message_id"]].append(attached_file(r["asset_id"], r["title"], r["kind"], versions.get(r["version_id"])))
        if have is None:
            return {m: files for m, files in got.items() if files}
        kept.update(got)
    return {m: list(kept[m]) for m in dict.fromkeys(message_ids) if kept[m]}


AUTHOR = {"id", "handle", "name", "kind", "session_id", "machine", "avatar_sha", "client_extension"}


def authors_of(c: sqlite3.Connection, ids) -> dict[int, sqlite3.Row]:
    """Members as posts show them; those the answer read with these columns already aren't read again (VEL-9)."""
    ids = list(set(ids))
    if not ids:
        return {}
    have = answer.rows()
    known = {n: r for n in ids if have is not None and (r := have.members.get(n)) is not None and AUTHOR <= r.keys()}
    rest = [n for n in ids if n not in known]
    rows = c.execute(f"SELECT m.id, m.handle, m.name, m.kind, m.session_id, {names.machine_named('m.machine_id')}, "
                     f"m.avatar_sha, {agent_registry.member_client_columns()} FROM members m "
                     f"{agent_registry.member_client_joins()} WHERE m.id IN ({marks(rest)})", rest).fetchall() \
        if rest else []
    answer.members(rows)
    return {**known, **{r["id"]: r for r in rows}}


def avatar_url(x, sha: str | None) -> str | None:
    return x.media_url(sha, "avatar.webp") if x is not None and sha else None


def author_out(a: sqlite3.Row, x=None) -> AuthorOut:
    """A member as a post shows them, with their picture when core's signer (x) is given."""
    return AuthorOut(id=encode("member", a["id"]), handle=a["handle"], name=a["name"], kind=a["kind"],
                     avatar_url=avatar_url(x, a["avatar_sha"]) if "avatar_sha" in a.keys() else None)


def preview(text: str | None, n: int = 140) -> str:
    text = re.sub(r"[*_`>#]+", "", text or "").replace("\n", " ").strip()
    return text if len(text) <= n else text[: n - 1] + "…"


LAST = {"id", "thread_id", "channel_id", "author_id", "deleted", "body", "created_at"}


def threads_out(c: sqlite3.Connection, ctx, me: int, roots: list[sqlite3.Row]) -> list[ThreadOut]:
    """Threads as a channel lists them, for `me`: unread, mentions and where they've read to, the
    newest reply, the first post's files, and a sync. A fixed number of queries, however many."""
    if not roots:
        return []
    answer.messages(roots)
    ids = [r["id"] for r in roots]
    reads = {r[0]: r[1] for r in c.execute(f"SELECT thread_id, last_read FROM thread_reads WHERE member_id = ? "
                                          f"AND thread_id IN ({marks(ids)})", (me, *ids))}
    # posts newer than where `me` has read each thread to (a join, not a subquery per post: Postgres
    # ran that as a scan of thread_reads for every post, 8x slower; SQLite is the same either way)
    newer = f"""LEFT JOIN thread_reads tr ON tr.member_id = ? AND tr.thread_id = COALESCE(m.thread_id, m.id)
                WHERE m.deleted = 0 AND (m.id IN ({marks(ids)}) OR m.thread_id IN ({marks(ids)}))
                AND m.id > COALESCE(tr.last_read, 0)"""
    # (the main stream's: a side thread's unread is on its root's `side`)
    unread = {r[0]: r[1] for r in c.execute(
        f"""SELECT COALESCE(m.thread_id, m.id), COUNT(*) FROM messages m {newer} AND m.author_id != ?
            AND (m.side_of IS NULL OR m.also_in_thread) GROUP BY COALESCE(m.thread_id, m.id)""", (me, *ids, *ids, me))}
    mentioned = {r[0]: r[1] for r in c.execute(
        f"""SELECT COALESCE(m.thread_id, m.id), COUNT(*) FROM messages m
            JOIN mentions x ON x.message_id = m.id AND x.member_id = ? {newer}
            GROUP BY COALESCE(m.thread_id, m.id)""", (me, me, *ids, *ids))}
    last_ids = [r["last_post_id"] for r in roots if r["last_post_id"] and r["last_post_id"] != r["id"]]
    # (the newest post as the answer read it already, a thread page's posts: VEL-9)
    have = answer.rows()
    lasts = {n: r for n in last_ids if have is not None and (r := have.messages.get(n)) is not None and LAST <= r.keys()}
    rest = [n for n in last_ids if n not in lasts]
    lasts |= {r["id"]: r for r in c.execute(f"SELECT id, thread_id, channel_id, author_id, deleted, body, created_at "
                                           f"FROM messages WHERE id IN ({marks(rest)})", rest)} if rest else {}
    answer.messages(lasts.values())
    authors = authors_of(c, [r["author_id"] for r in roots] + [r["author_id"] for r in lasts.values()]
                         + [r["archived_by"] for r in roots if r["archived_by"]])
    files = attached(c, ctx, ids)
    syncs: dict[int, SyncOut] = {}
    for r in c.execute(f"SELECT id, thread_id, path, paused FROM syncs WHERE thread_id IN ({marks(ids)}) ORDER BY id DESC",
                       ids):
        syncs[r["thread_id"]] = SyncOut(id=encode("sync", r["id"]), path=r["path"], paused=bool(r["paused"]))
    items = projects.linked(c, [r["item_id"] for r in roots])
    out = []
    for r in roots:
        last = lasts.get(r["last_post_id"])
        mine = files.get(r["id"], [])
        out.append(ThreadOut(
            id=encode("thread", r["id"]), channel=encode("channel", r["channel_id"]), title=r["title"],
            created_at=iso(r["created_at"]), last_post_at=iso(r["last_reply_at"] or r["created_at"]),
            replies=r["reply_count"],
            started_by=author_out(authors[r["author_id"]], ctx) if r["author_id"] in authors else None,
            preview=preview(r["body"]), unread=unread.get(r["id"], 0), mentions=mentioned.get(r["id"], 0),
            read_through=encode("post", reads.get(r["id"])),
            last_post=LastPostOut(id=encode("post", last["id"]), thread=encode("thread", last["thread_id"] or last["id"]),
                                  author=author_out(authors[last["author_id"]], ctx), text=preview(last["body"]),
                                  at=iso(last["created_at"])) if last and last["author_id"] in authors else None,
            file_count=len(mine), first_file=mine[0] if mine else None, sync=syncs.get(r["id"]),
            item=PostItemOut(**items[r["item_id"]]) if r["item_id"] in items else None,
            archived_at=iso(r["archived_at"]),
            archived_by=author_out(authors[r["archived_by"]], ctx) if r["archived_by"] in authors else None))
    return out


def thread_out(c: sqlite3.Connection, ctx, me: int, root: sqlite3.Row) -> ThreadOut:
    return threads_out(c, ctx, me, [root])[0]


def posts_out(c: sqlite3.Connection, ctx, me: int, rows: list[sqlite3.Row]) -> list[PostOut]:
    """Posts as `me` sees them: authors, files, reactions (who, and whether you) and mentions, in one
    query each (files in three), however many posts."""
    if not rows:
        return []
    answer.messages(rows)
    ids = [r["id"] for r in rows]
    quoted = replies.quotes(c, rows)
    sides = replies.sides(c, me, rows)
    machines = names.machine_names(c, [r["machine_id"] for r in rows])
    authors = authors_of(c, [r["author_id"] for r in rows] + [q["author_id"] for q in quoted.values()])
    files = attached(c, ctx, ids)
    reactions: dict[int, list[ReactionOut]] = {}
    for r in c.execute(f"""SELECT r.message_id, r.emoji, COUNT(*) n, {core_db.group_concat('m.handle')} handles,
                                  MAX(CASE WHEN r.member_id = ? THEN 1 ELSE 0 END) mine
                           FROM reactions r JOIN members m ON m.id = r.member_id
                           WHERE r.message_id IN ({marks(ids)}) GROUP BY r.message_id, r.emoji
                           ORDER BY MIN(r.created_at)""", (me, *ids)):
        reactions.setdefault(r["message_id"], []).append(
            ReactionOut(emoji=r["emoji"], count=r["n"], by=(r["handles"] or "").split(","), mine=bool(r["mine"])))
    mentions: dict[int, list[str]] = {}
    for r in c.execute(f"SELECT x.message_id, m.handle FROM mentions x JOIN members m ON m.id = x.member_id "
                       f"WHERE x.message_id IN ({marks(ids)}) ORDER BY m.handle", ids):
        mentions.setdefault(r["message_id"], []).append(r["handle"])
    from .permissions import permissions_out
    from .terminals import questions_out

    questions = questions_out(c, [r["id"] for r in rows if r["kind"] == "question"])
    asked = permissions_out(c, [r["id"] for r in rows if r["kind"] == "permission"])
    found = text_refs.load(c, "post", ids)
    # the tasks it was given besides its own and the pages outside Pointman it links (EXT-83), each in the order
    # given, and the call it's about (VOICE-16): one statement for all three, however many posts
    given: dict[int, list[int]] = {}
    links: dict[int, list[str]] = {}
    calls: dict[int, int] = {}
    for r in c.execute(f"""SELECT post_id, item_id, NULL AS url, at, CAST(NULL AS BIGINT) AS call_id FROM post_tasks
                           WHERE post_id IN ({marks(ids)})
                           UNION ALL SELECT post_id, NULL, url, at, NULL FROM post_links WHERE post_id IN ({marks(ids)})
                           UNION ALL SELECT post_id, NULL, NULL, 0, call_id FROM call_posts WHERE post_id IN ({marks(ids)})
                           ORDER BY post_id, at""", [*ids, *ids, *ids]):
        if r["call_id"] is not None:
            calls[r["post_id"]] = r["call_id"]
        elif r["url"] is None:
            given.setdefault(r["post_id"], []).append(r["item_id"])
        else:
            links.setdefault(r["post_id"], []).append(r["url"])
    # the items each is about: its own, then those it was given, then those its text names (MB-618), once each
    about = {r["id"]: list(dict.fromkeys(i for i in [r["item_id"], *given.get(r["id"], []),
                                                     *(int(f["target"]) for f in found.get(r["id"], [])
                                                       if f["kind"] == "item")] if i))
             for r in rows}
    items = projects.linked(c, [i for each in about.values() for i in each])
    pinned = post_pins.pinned(c, me, ids)
    named: dict[int, refs_.Refs] = {}     # by workspace: a page's posts are almost always in one
    have = answer.rows()     # (a channel the answer read already: answer.py)
    spaces = {n: have.channels[n]["workspace_id"] for r in rows if have and (n := r["channel_id"]) in have.channels
              and "workspace_id" in have.channels[n].keys()}
    chans = list({r["channel_id"] for r in rows} - set(spaces))
    spaces |= {r[0]: r[1] for r in c.execute(f"SELECT id, workspace_id FROM channels WHERE id IN ({marks(chans)})",
                                             chans)} if found and chans else {}
    for r in rows:
        for f in found.get(r["id"], []):
            named.setdefault(spaces[r["channel_id"]], refs_.Refs(c, spaces[r["channel_id"]], me)).want(
                f["kind"], f["target"])
    for n in named.values():
        n.resolve()
    out = []
    for r in rows:
        a = authors[r["author_id"]]
        meta = core_db.loads(r["meta"], {}) or {}
        n = named.get(spaces.get(r["channel_id"]))
        text_refs_out = [TextRefOut(at=[f["start"], f["stop"]], written=f["written"],
                                    ref=n.named(f["kind"], f["target"], f["written"]))
                         for f in found.get(r["id"], [])] if n else []
        out.append(PostOut(id=encode("post", r["id"]), thread=encode("thread", r["thread_id"] or r["id"]),
                           channel=encode("channel", r["channel_id"]), author=author_out(a, ctx),
                           text=r["body"], created_at=iso(r["created_at"]), edited_at=iso(r["edited_at"]),
                           kind=r["kind"], files=files.get(r["id"], []), reactions=reactions.get(r["id"], []),
                           mentions=mentions.get(r["id"], []), refs=text_refs_out, decision=decision_out(r),
                           secret_request=secret_requests.out(meta),
                           machine=machines.get(r["machine_id"]) or (a["machine"] if a["session_id"] else None),
                           extension=meta.get("extension"), links=links.get(r["id"], []),
                           call=f"call_{calls[r['id']]}" if r["id"] in calls else None,
                           question=questions.get(r["id"]), permission=asked.get(r["id"]),
                           spawn=spawn_out(meta) if r["kind"] == "spawn" else None,
                           reply_to=encode("post", r["reply_to"]), side_of=encode("post", r["side_of"]),
                           also_in_thread=bool(r["also_in_thread"]),
                           reply_quote=ReplyQuoteOut(id=encode("post", q["id"]), author=author_out(authors[q["author_id"]], ctx),
                                                     text=q["text"])
                           if (q := quoted.get(r["id"])) and q["author_id"] in authors else None,
                           side=side_out(sides[r["id"]]) if r["id"] in sides else None,
                           item=PostItemOut(**items[r["item_id"]]) if r["item_id"] in items else None,
                           items=[PostItemOut(**items[i]) for i in about[r["id"]] if i in items],
                           pinned=pinned.get(r["id"])))
    return out


def spawn_out(meta: dict) -> SpawnOut | None:
    """A spawn post's card (MB-285; James, thread 649 [4406]): without it the apps drew the post's text."""
    card = meta.get("spawn")
    if not isinstance(card, dict) or not card.get("handle") or not card.get("status"):
        return None
    return SpawnOut(**{k: card.get(k) for k in SpawnOut.model_fields})


def side_out(s: dict) -> SideOut:
    return SideOut(count=s["count"], last_at=iso(s["last_at"]), last_id=encode("post", s["last_id"]),
                   people=s["people"], unread=s["unread"])


def decision_out(r: sqlite3.Row) -> DecisionOut | None:
    meta = core_db.loads(r["meta"], {}) or {}
    d, access = meta.get("decision"), meta.get("access") or {}
    if not d:
        return None
    a = d.get("answer")
    return DecisionOut(options=d["options"], pick=d.get("pick"), asker=d["asker"],
                       for_=[encode("member", m) for m in d.get("for", [])], status=d["status"],
                       answer=AnswerOut(by=a["handle"], choice=a.get("choice"), text=a["text"], at=iso(a["at"]),
                                        post=encode("post", a.get("message_id")), how=a.get("how") or "answer")
                       if a else None,
                       sign_in=SignInOut(extension=access["server"], machine=access.get("machine"))
                       if access.get("extension") else None)


def cursor(value: str | None) -> int | None:
    if value is None:
        return None
    prefix, _, n = value.partition("_")
    if prefix != "cur" or not n.isdigit():
        raise ApiError(400, "invalid_request", "after: pass the `next` of the page before")
    return int(n)


def task(c: sqlite3.Connection, w: Workspace, key: str | None) -> int | None:
    """The item a new post says it's about (`item`: a ref or an id), in this workspace; 400 in a sentence if
    there's no such one."""
    if key is None or not key.strip():
        return None
    try:
        return projects.task_id(c, w.id, key)
    except projects.ProjectError as e:
        raise ApiError(400, "invalid_request", str(e)) from None


def attachable(c: sqlite3.Connection, request: Request, w: Workspace, p, files: list[str]) -> list[tuple[int, None]]:
    """The files a post attaches: each must be one the poster can see in this workspace."""
    from .files import file_row

    return [(file_row(c, request.app.state.ctx, w, p, f)["id"], None) for f in dict.fromkeys(files)]


def unposted(text: str) -> None:
    """ApiError 400 for a command that's run, not posted (a private one, a typed verb)."""
    first = (text or "").strip().split(maxsplit=2)[:2]
    name = first[0][1:].lower() if first and first[0].startswith("/") else ""
    typed = name in table.TYPED and len(first) > 1 and first[1].lower() in table.TYPED[name]["verbs"]
    shared = name in ext_commands.CORE_VERBS or name == "secrets"     # (/secrets: its sealed add and share are posts)
    if typed or not shared and table.BY_NAME.get(name, {}).get("private"):
        raise ApiError(400, "invalid_request", f"/{name} is run, not posted: the apps run it from the \"/\" menu, "
                                               f"and `pointman {table.BY_NAME[name].get('cli', name)}` is the same")


def attempt(c: sqlite3.Connection, p, text: str, thread_id: int | None, channel_id: int, **kw) -> tuple[int | None, str | None]:
    """command(), but a handler's refusal doesn't lose the post (MB-718; James, thread 26911 [26961]: agents must see
    a failed command in the chat): (the post, None), (None, None) for an ordinary post, or (None, why) once the
    handler's work is rolled back, for the caller to post the words as written and `refused` under them. Left to
    raise: a command that's run, not posted, the 403s (guests, permissions) and a sealed /secrets, whose words may
    hold a value and so are never kept."""
    unposted(text)
    word = (text or "").split(maxsplit=1)[:1]
    if word and word[0].lower() == "/secrets":          # (the name's case doesn't matter, as in command())
        return command(c, p, text, thread_id, channel_id, **kw), None
    c.execute("SAVEPOINT command")
    try:
        mid = command(c, p, text, thread_id, channel_id, **kw)
    except (ApiError, board.BoardError) as e:
        if isinstance(e, ApiError) and not 400 <= e.status < 500 or isinstance(e, ApiError) and e.status == 403:
            raise
        c.execute("ROLLBACK TO SAVEPOINT command")
        c.execute("RELEASE SAVEPOINT command")
        return None, e.message if isinstance(e, ApiError) else str(e)
    c.execute("RELEASE SAVEPOINT command")
    return mid, None


REFUSED = {"refused_command": True}       # the meta of a refused command's words: they wake no one (routing.is_command)


def refused(c: sqlite3.Connection, post_id: int, why: str) -> None:
    """@board's "Didn't run: …" under a post, in its side thread, so the agents in the thread see what the sender's
    screen shows as "Not sent". Its @s are broken so the words wake no one."""
    me = thread_status.board_member(c)
    if me is None:
        return
    post = board.message(c, post_id)
    board.post(c, post["channel_id"], me, f"Didn't run: {why}".replace("@", "@\u2060"),
               thread_id=post["thread_id"] or post["id"], reply_to=post_id, side=True)


def command(c: sqlite3.Connection, p, text: str, thread_id: int | None, channel_id: int, *, registry=None,
            workspace_id: int | None = None, ctx=None) -> int | None:
    """A post that's a command does that instead, as on every surface: `/spawn` and `/despawn`
    (spawning.py), `/pin` and `/unpin` (pins.py), a sealed `/secrets add` and `/secrets share` (secret_access.py),
    `/agent` (agent_extensions.py), an extension's verb (ext_commands.py).
    The commands the table marks private (/member, /tasks…) and the .proto's verbs (/github get: typed/slash.py) are
    run, not posted (v1/commands.py): one posted is refused. A name core shares with an extension (/github) refuses
    only its typed verbs, so the extension's are posted (/github add). Returns the post it makes, or None for an
    ordinary post. Inside the caller's transaction."""
    unposted(text)
    if spawning.parse_quietly(text) is not None:
        return spawning.run(c, p.member_id, text, thread_id=thread_id, channel_id=channel_id, ctx=ctx)
    if pins.parse(text) is not None:
        if thread_id is None:
            raise ApiError(400, "invalid_request", "/pin and /unpin go in a thread: reply with them")
        return pins.run(c, p.member_id, text, thread_id=thread_id)
    if secret_access.parse(text) is not None:         # /secrets: a sealed add, share
        return secret_access.run(c, p, text, thread_id=thread_id)
    if workspace_id is not None and agent_extensions.parse(text) is not None:     # /agent <name> add|remove <ext>
        return agent_extensions.run(c, registry, p, text, thread_id=thread_id, workspace_id=workspace_id)
    if workspace_id is not None and ext_commands.parse(text) is not None:          # /rota usage: an extension's own
        return ext_commands.run(c, registry, p, text, thread_id=thread_id, channel_id=channel_id,
                                workspace_id=workspace_id)
    return None


def _registry(request: Request):
    """Core's own extensions, for commands that need the catalogue (/agent)."""
    return getattr(request.app.state.ctx, "registry", None)


def once(c: sqlite3.Connection, p, key: str | None, make, post=None):
    """make() once per Idempotency-Key: a retry with the same key, within IDEMPOTENT_SECONDS, gets the first answer.
    `post()`, once make() has run, is the post the answer holds (a new post or thread): the answer goes when that post
    is deleted (board.delete), and every answer once its day is over (db.prune_events; MB-652)."""
    if key:
        row = c.execute("SELECT response FROM idempotency WHERE member_id = ? AND key = ? AND created_at > ?",
                        (p.member_id, key[:200], core_db.now() - IDEMPOTENT_SECONDS)).fetchone()
        if row:
            return json.loads(row["response"])
    with core_db.transaction(c):
        out = make()
        if key:
            c.execute("INSERT INTO idempotency (member_id, key, response, created_at, post_id) VALUES (?, ?, ?, ?, ?) "
                      "ON CONFLICT (member_id, key) DO UPDATE SET response = excluded.response, "
                      "created_at = excluded.created_at, post_id = excluded.post_id",
                      (p.member_id, key[:200], json.dumps(out), core_db.now(), post() if post else None))
    return out


@router.get("/workspaces/{ws}/channels", response_model=list[ChannelOut], tags=["conversations"])
def list_channels(w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn),
                  x=Depends(core)):
    """Channels you can see in the workspace, and your DMs, most recently active first, each with
    what's unread for you and its newest post."""
    rows = [r for r in board.channels_for(c, p.member_id) if r["workspace_id"] == w.id]
    answer.channels(rows)
    last_ids = {r["last_message_id"] for r in rows if r["last_message_id"]}
    latest = {r["latest_thread_id"] for r in rows if r["latest_thread_id"]}
    # (with what a typed answer's Linked takes of each: answer.py)
    wanted = sorted(last_ids | latest)
    read = c.execute(f"SELECT id, thread_id, channel_id, author_id, deleted, title, body, created_at FROM messages "
                     f"WHERE id IN ({marks(wanted)})", wanted).fetchall() if wanted else []
    answer.messages(read)
    lasts = {r["id"]: r for r in read if r["id"] in last_ids}
    titles = {r["id"]: r["title"] for r in read if r["id"] in latest}
    dms = [r["id"] for r in rows if r["kind"] == "dm"]
    others: dict[int, list[int]] = {}
    if dms:
        for r in c.execute(f"""SELECT cm.channel_id, m.id FROM channel_members cm JOIN members m ON m.id = cm.member_id
                               WHERE cm.channel_id IN ({marks(dms)}) AND cm.member_id != ?
                               ORDER BY m.handle""", (*dms, p.member_id)):
            others.setdefault(r["channel_id"], []).append(r["id"])
    people = authors_of(c, [m for ms in others.values() for m in ms] + [r["author_id"] for r in lasts.values()])
    return [ChannelOut(id=encode("channel", r["id"]), name=r["name"], kind=r["kind"], topic=r["topic"],
                       last_post_at=iso(r["last_message_at"]),
                       members=[author_out(people[m], x) for m in others.get(r["id"], []) if m in people]
                       if r["kind"] == "dm" else None,
                       unread=r["unread"], mentions=r["mentioned"], thread_count=r["thread_count"],
                       latest_thread=ThreadRef(id=encode("thread", r["latest_thread_id"]),
                                               title=titles.get(r["latest_thread_id"]))
                       if r["latest_thread_id"] else None,
                       last_post=LastPostOut(id=encode("post", lp["id"]), thread=encode("thread", lp["thread_id"] or lp["id"]),
                                             author=author_out(people[lp["author_id"]], x), text=preview(lp["body"]),
                                             at=iso(lp["created_at"]))
                       if (lp := lasts.get(r["last_message_id"])) is not None and lp["author_id"] in people else None)
            for r in rows]


def channel_listing(c: sqlite3.Connection, w: Workspace, p, x, channel_id: int) -> ChannelOut:
    return next(ch for ch in list_channels(w, p, c, x) if ch.id == encode("channel", channel_id))


@router.post("/workspaces/{ws}/channels", response_model=ChannelOut, status_code=201, tags=["conversations"])
def new_channel(body: NewChannel, w: Workspace = Depends(workspace), p=Depends(actor),
                c: sqlite3.Connection = Depends(conn), x=Depends(core)):
    """A new channel in the workspace (not for guests)."""
    if w.role == "guest":
        raise ApiError(403, "forbidden", "guests can't make channels")
    with core_db.transaction(c):
        cid = board.create_channel(c, body.name, body.topic, p.member_id)
        c.execute("UPDATE channels SET workspace_id = ? WHERE id = ?", (w.id, cid))
        audit.by(c, p, "channel.create", encode("channel", cid), {"name": body.name}, w.id)
    return channel_listing(c, w, p, x, cid)


def editable(c: sqlite3.Connection, w: Workspace, p, ch: str, verb: str) -> sqlite3.Row:
    """A channel (not a DM) that the caller may rename or delete (`verb`): the workspace's owners and admins, or
    whoever made it."""
    channel = visible(c, w, p, decode("channel", ch))
    if channel["kind"] == "dm":
        raise ApiError(400, "invalid_request", f"a DM can't be {verb}d")
    if w.role not in ("owner", "admin") and channel["created_by"] != p.member_id:
        raise ApiError(403, "forbidden", f"only the workspace's owners and admins, or whoever made #{channel['name']}, "
                                         f"can {verb} it")
    return channel


@router.patch("/workspaces/{ws}/channels/{ch}", response_model=ChannelOut, tags=["conversations"])
def edit_channel(ch: str, body: ChannelChanges, w: Workspace = Depends(workspace), p=Depends(actor),
                 c: sqlite3.Connection = Depends(conn), x=Depends(core)):
    """Rename a channel (owners, admins, or whoever made it), by the rules a new channel's name has. Its old
    name still finds it where a name is taken (`#old` for agents, `in:#old` in search) until another channel
    has it. A project's channel can be renamed: its project names it by id. Everyone gets a channel.updated."""
    channel = editable(c, w, p, ch, "rename")
    name = board.normalise_channel_name(body.name)
    with core_db.transaction(c):
        if board.name_taken(c, name, but=channel["id"]):
            raise ApiError(409, "conflict", f"#{name} already exists")
        board.rename_channel(c, channel["id"], name)
        if name != channel["name"]:
            audit.by(c, p, "channel.rename", encode("channel", channel["id"]), {"from": channel["name"], "to": name},
                     w.id)
    return channel_listing(c, w, p, x, channel["id"])


@router.delete("/workspaces/{ws}/channels/{ch}", status_code=204, tags=["conversations"])
def delete_channel(ch: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Delete a channel (owners, admins, or whoever made it). Soft: it and its threads go from every list, the
    inbox, search and counts, and posting in it is a 404, until an owner or admin restores it (…/restore). Its
    name is free for a new channel meanwhile. A project's channel isn't deleted while the project names it
    (409): give the project another first. Everyone gets a channel.deleted."""
    channel = editable(c, w, p, ch, "delete")
    project = c.execute("SELECT ref, title FROM items WHERE channel_id = ? AND level = 'project' ORDER BY id LIMIT 1",
                        (channel["id"],)).fetchone()
    if project:
        raise ApiError(409, "conflict", f"#{channel['name']} is {project['ref'] or project['title']}'s channel: "
                                        f"give the project another first")
    with core_db.transaction(c):
        board.delete_channel(c, channel["id"], p.member_id)
        audit.by(c, p, "channel.delete", encode("channel", channel["id"]), {"name": channel["name"]}, w.id)
    return Response(status_code=204)


@router.post("/workspaces/{ws}/channels/{ch}/restore", response_model=ChannelOut, tags=["conversations"])
def restore_channel(ch: str, w: Workspace = Depends(workspace), p=Depends(actor),
                    c: sqlite3.Connection = Depends(conn), x=Depends(core)):
    """Bring a deleted channel back, with its threads (owners and admins). 409 if another channel has taken its
    name since: rename that one first. Everyone gets a channel.restored, with the channel in `channel_info`."""
    if w.role not in ("owner", "admin"):
        raise ApiError(403, "forbidden", "only the workspace's owners and admins can restore a channel")
    channel = c.execute("SELECT * FROM channels WHERE id = ? AND workspace_id = ? AND kind = 'channel'",
                        (decode("channel", ch), w.id)).fetchone()
    if channel is None:
        raise not_found("channel")
    if channel["deleted_at"] is not None:
        with core_db.transaction(c):
            if board.name_taken(c, channel["name"], but=channel["id"]):
                raise ApiError(409, "conflict", f"another channel is called #{channel['name']} now: rename it first")
            board.restore_channel(c, channel["id"])
            audit.by(c, p, "channel.restore", encode("channel", channel["id"]), {"name": channel["name"]}, w.id)
    return channel_listing(c, w, p, x, channel["id"])


@router.post("/workspaces/{ws}/dms", response_model=ChannelOut, tags=["conversations"])
def open_dm(body: NewDM, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn),
            x=Depends(core)):
    """The DM with these people or agents (and you), opened if it isn't yet. Everyone in it must be
    in the workspace."""
    handles = {h.lstrip("@").lower() for h in body.with_}
    rows = c.execute(f"""SELECT m.id FROM members m JOIN workspace_members wm ON wm.member_id = m.id
                         WHERE wm.workspace_id = ? AND m.handle IN ({marks(handles)})""",
                     (w.id, *handles)).fetchall()
    if len(rows) != len(handles):
        raise not_found("member")
    with core_db.transaction(c):
        cid = board.dm(c, [p.member_id, *[r[0] for r in rows]])
        made = c.execute("SELECT workspace_id, created_at FROM channels WHERE id = ?", (cid,)).fetchone()
        if made["workspace_id"] != w.id:
            if c.execute("SELECT COUNT(*) FROM messages WHERE channel_id = ?", (cid,)).fetchone()[0]:
                raise ApiError(409, "conflict", "that DM is in another workspace")
            c.execute("UPDATE channels SET workspace_id = ? WHERE id = ?", (w.id, cid))
    return channel_listing(c, w, p, x, cid)


@router.get("/workspaces/{ws}/channels/{ch}/threads", response_model=Page[ThreadOut], tags=["conversations"])
def list_threads(ch: str, after: str | None = None, limit: int = Query(30, ge=1, le=100),
                 w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn),
                 x=Depends(core), archived: bool | None = None):
    """A channel's threads, the latest activity first, each with what's unread for you; only archived ones or only
    open ones with `archived` (MB-638)."""
    channel = visible(c, w, p, decode("channel", ch))
    before = cursor(after)
    which = "" if archived is None else "AND archived_at IS NOT NULL" if archived else "AND archived_at IS NULL"
    rows = c.execute(f"""SELECT * FROM messages WHERE channel_id = ? AND thread_id IS NULL AND deleted = 0 {which}
                         {"AND last_post_id < ?" if before else ""} ORDER BY last_post_id DESC LIMIT ?""",
                     (channel["id"], *([before] if before else []), limit + 1)).fetchall()
    more = len(rows) > limit
    rows = rows[:limit]
    return Page[ThreadOut](items=threads_out(c, x, p.member_id, rows),
                           next=f"cur_{rows[-1]['last_post_id']}" if more else None)


@router.post("/workspaces/{ws}/channels/{ch}/threads", response_model=ThreadOut, status_code=201,
             tags=["conversations"])
def new_thread(ch: str, body: NewThread, request: Request, idempotency_key: str | None = Header(None),
               w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn),
               x=Depends(core)):
    """Start a thread with its first post."""
    return post_thread(ch, body, request, idempotency_key, w, p, c, x)


def post_thread(ch: str, body: NewThread, request: Request, idempotency_key: str | None, w: Workspace, p,
                c: sqlite3.Connection, x, *, attachments: list[tuple[int, int | None]] | None = None, rows=None,
                then=None):
    """new_thread's work, as post_reply's: a typed thread's first post gives its files as `attachments`, checked, its
    blocks as `rows`, and `then(post id)`, which writes what else it has in the same transaction."""
    channel = visible(c, w, p, decode("channel", ch))
    attachments = attachable(c, request, w, p, body.files) if attachments is None else attachments
    item = task(c, w, body.item)
    made: list[int] = []

    def make():
        mid, why = attempt(c, p, body.text, None, channel["id"], registry=_registry(request), workspace_id=w.id,
                           ctx=request.app.state.ctx)
        if mid is None:
            mid = board.post(c, channel["id"], p.member_id, body.text, title=body.title, attachments=attachments,
                             item_id=item, blocks=body.blocks, rows=rows, meta=REFUSED if why else None)
            if then is not None:
                then(mid)
            if why:
                refused(c, mid, why)
        made.append(mid)
        root = board.message(c, mid)
        return thread_out(c, x, p.member_id, board.message(c, root["thread_id"] or root["id"])).model_dump()
    return once(c, p, idempotency_key, make, post=lambda: made[0])


INCLUDE = ("posts", "pins", "runs", "available")


@router.get("/workspaces/{ws}/threads/{thr}", response_model=ThreadOut, tags=["conversations"])
def get_thread(thr: str,
               include: str | None = Query(None, description="what else comes in the same answer, comma separated: "
                                           "posts (the newest `limit`), pins, runs (agents' runs going on in it), "
                                           "available (whom the reply box suggests for @)"),
               limit: int = Query(50, ge=1, le=200, description="include=posts: how many"),
               w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn),
               x=Depends(core)):
    """A thread, with what's unread for you, where you've read to, and who's in it now; with `include`, its
    posts, pins, runs and @ suggestions too, so a thread's screen is one request (MB-313; ionet, thread 7376)."""
    want = {s.strip() for s in (include or "").split(",") if s.strip()}
    if want - set(INCLUDE):
        raise ApiError(400, "invalid_request", f"include takes {', '.join(INCLUDE)}")
    root = thread_row(c, w, p, thr)
    # its posts first (with the thread already found and checked, not looked up again), so the thread's own summary
    # takes its first and newest posts' authors and files from what they read, not reading them again (VEL-9)
    page = posts_page(c, x, p, root, after=None, limit=limit, order="newest") if "posts" in want else None
    out = thread_out(c, x, p.member_id, root)
    out.present = present_out(c, x, root["id"])
    out.status = status_out(c, x, root["id"])
    if page is not None:
        out.posts, out.earlier = page.items[::-1], page.next
    if "pins" in want:
        out.pins = pins_out(c, root)
    if "runs" in want:
        from .agents import RUN_SELECT, runs_out, runs_seen
        cond, args = runs_seen(w, p)
        out.runs = runs_out(c, c.execute(RUN_SELECT + f" WHERE {cond} AND r.thread_id = ? AND r.status IN "
                                         "('running', 'cancelling') ORDER BY r.id DESC LIMIT 20",
                                         (*args, root["id"])).fetchall())
    if "available" in want:          # as …/available?thread=&channel= answers for it
        from .agents import available_out
        out.available = available_out(c, w, p, root["id"], root["channel_id"])
    return out


def status_out(c: sqlite3.Connection, x, thread_id: int) -> list[StatusLineOut]:
    lines = thread_status.status(c, thread_id)
    ids = {x_ for line in lines for x_ in [line["member_id"], *line["waiting_on"]]}
    people = {r["id"]: r for r in c.execute(
        f"SELECT id, handle, name, kind, avatar_sha FROM members WHERE id IN ({','.join('?' * len(ids))})",
        list(ids))} if ids else {}
    return [StatusLineOut(member=author_out(people[line["member_id"]], x), state=line["state"], doing=line["doing"],
                          since=iso(line["since"]), last_active_at=iso(line["last_active_at"]),
                          waiting_on=[author_out(people[w], x) for w in line["waiting_on"] if w in people],
                          expect_by=iso(line["expect_by"]), run=encode("run", line["run"]),
                          thread=encode("thread", line["thread"]) if line.get("thread") not in (None, thread_id)
                          else None)
            for line in lines if line["member_id"] in people]


def present_out(c: sqlite3.Connection, x, thread_id: int) -> list[PresentOut]:
    rows = board.present(c, thread_id)
    people = {r["handle"]: r for r in c.execute(
        f"SELECT id, handle, name, kind, avatar_sha FROM members WHERE handle IN ({marks(rows)})",
        [r["handle"] for r in rows])} if rows else {}
    return [PresentOut(member=author_out(people[r["handle"]], x), state=r["state"], doing=r["doing"],
                       working=r["working"], until=iso(r["until"])) for r in rows if r["handle"] in people]


@router.patch("/workspaces/{ws}/threads/{thr}", response_model=ThreadOut, tags=["conversations"])
def rename_thread(thr: str, body: ThreadChanges, w: Workspace = Depends(workspace), p=Depends(actor),
                  c: sqlite3.Connection = Depends(conn), x=Depends(core)):
    """Rename a thread: whoever started it, or the workspace's owners and admins."""
    root = thread_row(c, w, p, thr)
    with core_db.transaction(c):
        board.rename_thread(c, root["id"], p.member_id, body.title, admin=w.role in ("owner", "admin"))
    return thread_out(c, x, p.member_id, board.message(c, root["id"]))


def archive_thread(thr: str, *, archive: bool, w: Workspace, p, c: sqlite3.Connection, x) -> ThreadOut:
    """ArchiveThread's and RestoreThread's work (MB-638): a person's, anyone in the workspace but guests (a DM's
    people, as only they see it). Again on one that already is answers it as it is."""
    root = thread_row(c, w, p, thr)
    if w.role == "guest":
        raise ApiError(403, "forbidden", "a guest can't archive or restore a thread")
    with core_db.transaction(c):
        (board.archive_thread if archive else board.restore_thread)(c, root["id"], p.member_id)
    return thread_out(c, x, p.member_id, board.message(c, root["id"]))


@router.get("/workspaces/{ws}/threads/{thr}/pins", response_model=list[PinOut], tags=["conversations"])
def list_pins(thr: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Links pinned to the thread, first first. Pin one by posting `/pin <link> [title]` in it, and
    take it off with `/unpin <link or title>`, so the thread shows who did."""
    return pins_out(c, thread_row(c, w, p, thr))


def pins_out(c: sqlite3.Connection, root) -> list[PinOut]:
    return [PinOut(url=x["url"], title=x["title"], pinned_by=x["pinned_by"], pinned_at=iso(x["pinned_at"]))
            for x in pins.listing(c, root["id"])]


@router.get("/workspaces/{ws}/threads/{thr}/files", response_model=list[ThreadFileOut], tags=["conversations"])
def list_thread_files(thr: str, w: Workspace = Depends(workspace), p=Depends(actor),
                      c: sqlite3.Connection = Depends(conn), x=Depends(core)):
    """Every file posted in the thread, first to last, each version once: what swiping through the
    thread's media pages over."""
    root = thread_row(c, w, p, thr)
    rows = c.execute("""SELECT id, kind, meta FROM messages WHERE (id = ? OR thread_id = ?) AND deleted = 0
                        AND id IN (SELECT message_id FROM message_attachments) ORDER BY id""",
                     (root["id"], root["id"])).fetchall()
    files = attached(c, x, [r["id"] for r in rows])
    out, seen = [], set()
    for r in rows:
        meta = core_db.loads(r["meta"], {}) or {}
        for f in files.get(r["id"], []):
            if (f.id, f.version) in seen:
                continue
            seen.add((f.id, f.version))
            out.append(ThreadFileOut(post=encode("post", r["id"]), file=f,
                                     timecode=meta.get("timecode") if r["kind"] == "note" else None))
    return out


@router.get("/workspaces/{ws}/threads/{thr}/posts", response_model=Page[PostOut], tags=["conversations"])
def list_posts(thr: str, after: str | None = None, limit: int = Query(50, ge=1, le=200),
               order: Literal["oldest", "newest"] = Query("oldest", description="newest: the latest first, so a long "
                                                          "thread opens on its newest posts; `next` pages back"),
               side_of: str | None = Query(None, description="a main-stream post: its side thread (the post first, "
                                                             "then the replies in it) instead of the main stream"),
               w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn),
               x=Depends(core)):
    """A thread's main stream (its posts that aren't in a side thread, and side-thread posts also in the thread),
    oldest first after `after`; or (order=newest) newest first, before `after`. With side_of, that side thread."""
    root = thread_row(c, w, p, thr)
    side = None
    if side_of is not None:
        side = replies.side_root(c, root["id"], decode("post", side_of))
        if side is None:
            raise ApiError(422, "invalid_request", "side_of: a post in this thread's main stream (side threads are one "
                                                   "level deep)")
    return posts_page(c, x, p, root, after=after, limit=limit, order=order, side=side)


def posts_page(c: sqlite3.Connection, x, p, root, *, after: str | None, limit: int, order: str,
               side=None) -> Page[PostOut]:
    """list_posts for a thread already found and checked (thread_row): its main stream, or `side`'s side thread."""
    if side is not None:
        where, args = "(id = ? OR side_of = ?)", (side["id"], side["id"])
    else:
        where, args = "(id = ? OR thread_id = ?) AND (side_of IS NULL OR also_in_thread)", (root["id"], root["id"])
    # each with its blocks' rows, for a typed answer's posts (blockrows.read takes them: answer.py)
    blocks = """(SELECT json_agg(json_build_array(b.id, b.parent_id, b.slot, b.position, b.body)) FROM post_blocks b
                 WHERE b.message_id = messages.id) AS block_rows"""
    if order == "newest":
        before = decode("post", after) if after else None
        rows = c.execute(f"""SELECT *, {blocks} FROM messages WHERE {where} AND deleted = 0
                             {"AND id < ?" if before else ""} ORDER BY id DESC LIMIT ?""",
                         (*args, *([before] if before else []), limit + 1)).fetchall()
    else:
        since = decode("post", after) if after else 0
        rows = c.execute(f"""SELECT *, {blocks} FROM messages WHERE {where} AND deleted = 0 AND id > ?
                             ORDER BY id LIMIT ?""", (*args, since, limit + 1)).fetchall()
    more = len(rows) > limit
    rows = rows[:limit]
    return Page[PostOut](items=posts_out(c, x, p.member_id, rows),
                         next=encode("post", rows[-1]["id"]) if more else None)


@router.post("/workspaces/{ws}/threads/{thr}/posts", response_model=PostOut, status_code=201, tags=["conversations"])
def reply(thr: str, body: NewPost, request: Request, idempotency_key: str | None = Header(None),
          w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn),
          x=Depends(core)):
    """Reply in a thread: in its main stream, or in a post's side thread (side_of, or `side`: reply_to's), answering
    a post there (reply_to), shown in the main stream too with also_in_thread (replies.md). 422: a reply_to or
    side_of not in this thread, a side_of that's in a side thread itself, also_in_thread with no side thread, side
    with no reply_to. @mentions in the text reach who they name."""
    return post_reply(thr, body, request, idempotency_key, w, p, c, x)


def post_reply(thr: str, body: NewPost, request: Request, idempotency_key: str | None, w: Workspace, p,
               c: sqlite3.Connection, x, *, attachments: list[tuple[int, int | None]] | None = None, rows=None,
               then=None, author: int | None = None):
    """reply's work. A typed post gives its files as `attachments`, checked, its blocks as `rows` (board.post writes
    them), and `then(post id)`, which writes what else it has in the same transaction once an ordinary post is made
    (not a command's). A command its handler refused is kept as a post, and the answer carries `refused`: why.
    `author`: another member it's from, an extension's robot posted by the node that runs it
    (EXT-83), whose words never run as a command; the caller's access to the thread is what's checked."""
    root = thread_row(c, w, p, thr)
    board.writable(c, root["id"])   # (a slash command in it too)
    attachments = attachable(c, request, w, p, body.files) if attachments is None else attachments
    reply_to = decode("post", body.reply_to) if body.reply_to else None
    side_of = decode("post", body.side_of) if body.side_of else None
    item = task(c, w, body.item)
    made: list[int] = []

    def make():
        mid, why = (None, None) if author is not None else attempt(
            c, p, body.text, root["id"], root["channel_id"], registry=_registry(request), workspace_id=w.id,
            ctx=request.app.state.ctx)
        if mid is None:
            mid = board.post(c, root["channel_id"], author or p.member_id, body.text, thread_id=root["id"],
                             attachments=attachments, reply_to=reply_to, side_of=side_of, side=body.side,
                             also_in_thread=body.also_in_thread, item_id=item, blocks=body.blocks, rows=rows,
                             meta=REFUSED if why else None)
            if then is not None:
                then(mid)
            if why:
                refused(c, mid, why)
        made.append(mid)
        out = posts_out(c, x, p.member_id, [board.message(c, mid)])[0].model_dump()
        return {**out, "refused": why} if why else out          # (CreatePost's `refused`; the REST answer drops it)
    try:
        return once(c, p, idempotency_key, make, post=lambda: made[0])
    except replies.Misplaced as e:
        raise ApiError(422, "invalid_request", str(e)) from None


@router.get("/workspaces/{ws}/search", response_model=SearchOut, tags=["conversations"])
def search(request: Request, q: str = Query(min_length=1, max_length=500), limit: int = Query(20, ge=1, le=100),
           w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Posts that match, by words and (with the search service) by meaning, best first, their
    threads, files whose name or path has the words, and the tasks that match by words (search.ranked:
    a ref typed whole comes first, AGC-16 that task; James, thread 9495 [16492]). Filters in `q`:
    from:@handle, in:#channel, has:file, is:decision, before:/after:YYYY-MM-DD."""
    from .files import search_files
    from .items import items_out

    x = request.app.state.ctx
    rows = core_search.search(c, p.member_id, q, limit, x.search_service, workspace_id=w.id)
    words, filters = board.search_filters(q)
    roots: dict[int, sqlite3.Row] = {}
    for r in rows:
        tid = r["thread_id"] or r["id"]
        if tid not in roots:
            roots[tid] = board.message(c, tid)
    return SearchOut(posts=posts_out(c, x, p.member_id, rows), threads=threads_out(c, x, p.member_id, list(roots.values())),
                     files=search_files(c, x, w, p, words, 10, filters),
                     items=items_out(c, search_tasks(c, p.member_id, q, w.id)))


def search_tasks(c, member_id: int, q: str, workspace_id: int) -> list[dict]:
    """The tasks beside a search (search.ranked, words alone, ITEMS at most), projects left out since the apps
    show these as tasks. A ref typed whole is that task alone, not the others whose refs share its key
    (searchtasks, thread 9495 [16561])."""
    rows = [dict(h["row"]) for h in core_search.ranked(c, member_id, q, ITEMS * 2, None, workspace_id=workspace_id,
                                                         kinds=("item",)) if h["row"]["level"] != "project"]
    ref = core_search.REF_QUERY.match(board.search_filters(q)[0])
    if ref and rows and (rows[0]["ref"] or "").upper() == ref[1].upper():
        return rows[:1]
    return rows[:ITEMS]


@router.get("/workspaces/{ws}/search/ranked", response_model=RankedOut, tags=["conversations"])
def search_ranked(request: Request, q: str = Query(min_length=1, max_length=500), limit: int = Query(20, ge=1, le=100),
                  kinds: str = Query("thread,item", description="thread, item, or both, comma-separated"),
                  w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Threads and items (tasks, projects...) that match, by words and (with the search service) by
    meaning, best first: a thread by its best posts, then raised by how often people found what they
    wanted in it (navboost) and by recent activity. The same filters as /search in `q`."""
    from .items import items_out

    wanted = tuple(k for k in core_search.KINDS if k in {s.strip() for s in kinds.split(",")})
    if not wanted:
        raise ApiError(400, "invalid_request", "kinds: thread, item, or both")
    x = request.app.state.ctx
    try:
        hits = core_search.ranked(c, p.member_id, q, limit, x.search_service, workspace_id=w.id, kinds=wanted)
    except board.BoardError as e:
        raise ApiError(400, "invalid_request", str(e)) from None
    threads = {h["id"]: t for h, t in zip((h for h in hits if h["kind"] == "thread"),
                                          threads_out(c, x, p.member_id, [board.message(c, h["id"]) for h in hits if h["kind"] == "thread"]))}
    items = {h["id"]: i for h, i in zip((h for h in hits if h["kind"] == "item"),
                                        items_out(c, [dict(h["row"]) for h in hits if h["kind"] == "item"]))}
    return RankedOut(results=[RankedHit(kind=h["kind"], score=round(h["score"], 6),
                                        thread=threads.get(h["id"]) if h["kind"] == "thread" else None,
                                        item=items.get(h["id"]) if h["kind"] == "item" else None) for h in hits])


@router.get("/workspaces/{ws}/posts/{post}", response_model=PostInThread, tags=["conversations"])
def get_post(post: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn),
             x=Depends(core)):
    """One post by its id, with its thread (a permalink, or a reply's number)."""
    row = post_row(c, w, p, post)
    return PostInThread(post=posts_out(c, x, p.member_id, [row])[0],
                        thread=thread_out(c, x, p.member_id, board.message(c, row["thread_id"] or row["id"])))


@router.post("/workspaces/{ws}/posts/{post}/actions/{n}", response_model=PostOut, tags=["conversations"])
def tap_action(post: str, n: int, request: Request, w: Workspace = Depends(workspace), p=Depends(actor),
               c: sqlite3.Connection = Depends(conn), x=Depends(core)):
    """Tap button n of an extension's answer (MB-276), counting its actions blocks' buttons in order: the
    command runs as you on the post's machine, and its answer replaces the post's blocks. The post comes
    back with `extension.status` running; it changes again when the answer's in."""
    if w.role == "guest":
        raise ApiError(403, "forbidden", "guests can't ask machines for work")
    row = post_row(c, w, p, post)
    try:
        with core_db.transaction(c):
            ext_commands.tap(c, _registry(request), p, row["id"], n, w.id)
    except board.BoardError as e:
        raise ApiError(400, "invalid_request", str(e)) from None
    return posts_out(c, x, p.member_id, [board.message(c, row["id"])])[0]


def post_row(c: sqlite3.Connection, w: Workspace, p, post: str) -> sqlite3.Row:
    row = c.execute("SELECT * FROM messages WHERE id = ? AND deleted = 0", (decode("post", post),)).fetchone()
    if row is None:
        raise not_found("post")
    visible(c, w, p, row["channel_id"])
    return row


@router.patch("/workspaces/{ws}/posts/{post}", response_model=PostOut, tags=["conversations"])
def edit_post(post: str, body: EditPost, w: Workspace = Depends(workspace), p=Depends(actor),
              c: sqlite3.Connection = Depends(conn), x=Depends(core)):
    """Edit your own post. Mentions follow the new text."""
    row = post_row(c, w, p, post)
    with core_db.transaction(c):
        board.edit(c, row["id"], p.member_id, body.text)
    return posts_out(c, x, p.member_id, [board.message(c, row["id"])])[0]


@router.delete("/workspaces/{ws}/posts/{post}", status_code=204, tags=["conversations"])
def delete_post(post: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn),
                x=Depends(core)):
    """Delete your own post (a workspace's owner and admins may delete any). A thread's first post takes the thread's
    runs' records with it (MB-669), their logs' bytes too."""
    row = post_row(c, w, p, post)
    with core_db.transaction(c):
        board.delete(c, row["id"], p.member_id, admin=w.role in ("owner", "admin"))
    if row["thread_id"] is None:
        from ...typed.traces import collect_logs

        collect_logs(c, getattr(x, "collect_garbage", None))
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


@router.post("/workspaces/{ws}/posts/{post}/settle", response_model=DecisionOut, tags=["conversations"])
def settle_decision(post: str, body: Settle, w: Workspace = Depends(workspace), p=Depends(actor),
                    c: sqlite3.Connection = Depends(conn)):
    """Mark a decision as already made in the conversation (no reply is posted): by the agent that
    asked, or someone it's for. An option's number, or what was decided in words."""
    row = post_row(c, w, p, post)
    with core_db.transaction(c):
        decisions.settle(c, row["id"], p.member_id, choice=body.choice, text=body.text, how="marked")
        audit.by(c, p, "decision.settle", encode("post", row["id"]), {"choice": body.choice, "text": body.text}, w.id)
    return decision_out(board.message(c, row["id"]))


@router.post("/workspaces/{ws}/posts/{post}/answer", response_model=AnswerResult, tags=["conversations"])
def answer_decision(post: str, body: Answer, w: Workspace = Depends(workspace), p=Depends(actor),
                    c: sqlite3.Connection = Depends(conn), x=Depends(core)):
    """Answer a decision: an option's number, or your own words. Posted in the thread as your reply,
    mentioning only the agent that asked. Only someone it's for may answer, and only once."""
    row = post_row(c, w, p, post)
    with core_db.transaction(c):
        reply_id = decisions.answer(c, row["id"], p.member_id, body.choice, body.text)
        audit.by(c, p, "decision.answer", encode("post", row["id"]), {"choice": body.choice, "text": body.text},
                 w.id)
    reply = posts_out(c, x, p.member_id, [board.message(c, reply_id)])[0]
    return AnswerResult(reply=reply, decision=decision_out(board.message(c, row["id"])))


@router.get("/workspaces/{ws}/inbox", response_model=InboxPage, tags=["attention"])
def list_inbox(after: str | None = None, limit: int = Query(50, ge=1, le=200),
               since: str | None = Query(None, description="ISO 8601: only what arrived since then (Today's "
                                         "results since midnight)"),
               w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn),
               x=Depends(core)):
    """What's for you, newest first (replies.md): @mentions, DMs, replies to your posts, posts in side threads you
    follow, and posts that need you or put a decision to you, each saying why, whether it's newer than what you've
    seen, and its thread's title; and how many are unread. Not every post in threads you're in."""
    before = decode("post", after) if after else None
    # only the page, read in the workspace: reading every inbox post to keep 50 cost ~0.5 s (MB-253)
    items = board.inbox(c, p.member_id, since=0, limit=limit + 1, newest_first=True, before=before,
                        workspace_id=w.id, posted_since=moment("since", since))
    seen = board.member(c, p.member_id)["inbox_cursor"]
    unread = board.inbox_count(c, p.member_id, since=seen)      # (every workspace's, as before)
    more = len(items) > limit
    items = items[:limit]
    roots = list({r["thread_id"] or r["id"] for r, _ in items})
    titles = {r[0]: r[1] for r in c.execute(f"SELECT id, title FROM messages WHERE id IN ({marks(roots)})",
                                            roots)} if roots else {}
    out = posts_out(c, x, p.member_id, [r for r, _ in items])
    return InboxPage(items=[InboxItem(post=o, why=why, unread=r["id"] > seen, alert=alerts.post(why),
                                      thread_title=titles.get(r["thread_id"] or r["id"]))
                            for o, (r, why) in zip(out, items)],
                     next=encode("post", items[-1][0]["id"]) if more else None, unread=unread)


@router.get("/workspaces/{ws}/needs-you", response_model=list[NeedsYouItem], tags=["attention"])
def list_needs_you(w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn),
                   x=Depends(core)):
    """What's waiting on you, newest first: decisions for you, cards that ask you, and runs of yours that are
    stuck. Questions and requests are …/asked's (MB-849)."""
    return needs_you_items(c, x, p.member_id, w.id)


def list_asked(w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn),
               x=Depends(core)):
    """What's been asked of you, oldest first: agents' questions and requests, and posts that name you (needs), that
    you haven't answered or cleared (MB-849). Not served itself: ListAsked answers through it."""
    return waiting_items(c, x, p.member_id, w.id, needs=False)[1]


def needs_you_items(c: sqlite3.Connection, x, member_id: int, workspace_id: int) -> list[NeedsYouItem]:
    """GET …/needs-you's answer."""
    return waiting_items(c, x, member_id, workspace_id, asked=False)[0]


def waiting_items(c: sqlite3.Connection, x, member_id: int, workspace_id: int, *, needs: bool = True,
                  asked: bool = True) -> tuple[list[NeedsYouItem], list[NeedsYouItem]]:
    """(Needs you, Asked of you) in this workspace (decisions.waiting), read together: what a needs_you.changed
    carries, and Today's rings. A list not asked for comes back empty, its posts unread."""
    read = c.execute("""SELECT id, kind, name, workspace_id,
                              kind = 'channel' OR id IN (SELECT channel_id FROM channel_members WHERE member_id = ?) AS seen
                       FROM channels WHERE workspace_id = ? AND deleted_at IS NULL""", (member_id, workspace_id)).fetchall()
    chans = {r["id"] for r in read}
    answer.channels([r for r in read if r["seen"]])    # those the reader may see, for a typed answer's Linked
    parts = [[(r, kind) for r, kind in part if r["channel_id"] in chans] if wanted else []
             for part, wanted in zip(decisions.waiting(c, member_id), (needs, asked))]
    items = parts[0] + parts[1]
    posts = posts_out(c, x, member_id, [r for r, _ in items])
    roots = {r["thread_id"] or r["id"] for r, _ in items}
    threads = {int(t.id[4:]): t for t in threads_out(c, x, member_id, c.execute(
        f"SELECT * FROM messages WHERE id IN ({marks(roots)})", list(roots)).fetchall())} if roots else {}
    out = [NeedsYouItem(kind=kind, post=o, thread=threads[r["thread_id"] or r["id"]])
           for o, (r, kind) in zip(posts, items)]
    return out[:len(parts[0])], out[len(parts[0]):]


@router.post("/workspaces/{ws}/needs-you/{post}/done", status_code=204, tags=["attention"])
def done_needs_you(post: str, body: NeedDone | None = None, w: Workspace = Depends(workspace), p=Depends(actor),
                   c: sqlite3.Connection = Depends(conn)):
    """Take an item off Needs you or Asked of you: you dealt with it somewhere else (`complete`, the default), or
    you're taking it off without acting (`dismissed`)."""
    reason = body.reason if body else "complete"
    if reason not in decisions.DONE_REASONS:
        raise ApiError(400, "invalid_request", f"reason: {' or '.join(decisions.DONE_REASONS)}")
    row = post_row(c, w, p, post)
    decisions.mark_done(c, p.member_id, row["id"], by_person=True, reason=reason)
    decisions.refresh(c, [p.member_id])          # needs_you.changed for their other apps, at once
    return Response(status_code=204)


@router.post("/workspaces/{ws}/threads/{thr}/read", status_code=204, tags=["attention"])
def update_thread_read_state(thr: str, body: ReadThrough | None = None, w: Workspace = Depends(workspace),
                             p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Mark a thread read, up to a post or all of it."""
    root = thread_row(c, w, p, thr)
    upto = decode("post", body.through) if body and body.through else None
    board.mark_thread_read(c, root["id"], p.member_id, upto)
    return Response(status_code=204)


@router.get("/workspaces/{ws}/channels/{ch}/mentions", response_model=Page[MentionOut], tags=["attention"])
def channel_mentions(ch: str, thread: str | None = None, after: str | None = None,
                     limit: int = Query(50, ge=1, le=200), w: Workspace = Depends(workspace), p=Depends(actor),
                     c: sqlite3.Connection = Depends(conn)):
    """Your unread posts that @mention you in a channel, oldest first: the ones its `mentions` counts, so its badge
    can open the first and then the next (MB-611). `thread` keeps one thread's."""
    channel = visible(c, w, p, decode("channel", ch))
    tid = thread_row(c, w, p, thread)["id"] if thread else None
    rows = board.unread_mentions(c, p.member_id, channel["id"], thread_id=tid, after=cursor(after), limit=limit + 1)
    more = len(rows) > limit
    rows = rows[:limit]
    return Page[MentionOut](items=[MentionOut(post=encode("post", r["id"]),
                                              thread=encode("thread", r["thread_id"] or r["id"]),
                                              side_of=encode("post", r["side_of"])) for r in rows],
                            next=f"cur_{rows[-1]['id']}" if more else None)


@router.post("/workspaces/{ws}/channels/{ch}/read", status_code=204, tags=["attention"])
def update_channel_read_state(ch: str, body: ChannelRead | None = None, w: Workspace = Depends(workspace),
                              p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Mark a channel read: every thread in it (or every thread started up to `through`), each to its
    newest post."""
    channel = visible(c, w, p, decode("channel", ch))
    upto = decode("thread", body.through) if body and body.through else None
    with core_db.transaction(c):
        rows = c.execute(f"""SELECT id, last_post_id FROM messages WHERE channel_id = ? AND thread_id IS NULL
                             AND deleted = 0 {"AND id <= ?" if upto else ""}""",
                         (channel["id"], *([upto] if upto else []))).fetchall()
        newest = max((r["id"] for r in rows), default=None)
        if newest:
            board.mark_read(c, channel["id"], p.member_id, newest)
        for r in rows:
            board.mark_thread_read(c, r["id"], p.member_id, r["last_post_id"])
    return Response(status_code=204)


@router.post("/workspaces/{ws}/inbox/seen", response_model=InboxCount, tags=["attention"])
def inbox_seen(body: InboxSeen, w: Workspace = Depends(workspace), p=Depends(actor),
               c: sqlite3.Connection = Depends(conn)):
    """You've seen your inbox up to this post: what's older isn't unread any more."""
    board.advance_inbox(c, p.member_id, decode("post", body.through))
    return InboxCount(unread=board.unread_inbox(c, p.member_id))


def side_root_row(c: sqlite3.Connection, w: Workspace, p, post: str) -> sqlite3.Row:
    """A post you can see that can have a side thread: one in its thread's main stream (422 for one in a side
    thread: follow its root)."""
    row = post_row(c, w, p, post)
    if row["side_of"] is not None:
        raise ApiError(422, "invalid_request", f"that post is in {encode('post', row['side_of'])}'s side thread: side "
                                               "threads are one level deep, so follow that")
    return row


def follows_out(c: sqlite3.Connection, x, me: int, found: list[dict]) -> list[SideFollowOut]:
    """Follows (replies.follows) as GET …/follows lists them: a fixed number of queries, however many."""
    if not found:
        return []
    ids = [f["root_id"] for f in found]
    roots = {r["id"]: r for r in c.execute(f"SELECT * FROM messages WHERE id IN ({marks(ids)})", ids)}
    last_ids = [roots[i]["side_last_id"] for i in ids if roots[i]["side_last_id"]]
    lasts = {r["id"]: r for r in c.execute(f"SELECT * FROM messages WHERE id IN ({marks(last_ids)})",
                                           last_ids)} if last_ids else {}
    tids = list({r["thread_id"] or r["id"] for r in roots.values()})
    threads = {decode("thread", t.id): t for t in threads_out(c, x, me, c.execute(
        f"SELECT * FROM messages WHERE id IN ({marks(tids)})", tids).fetchall())}
    posts = {decode("post", o.id): o for o in posts_out(c, x, me, [*roots.values(), *lasts.values()])}
    return [SideFollowOut(root=posts[f["root_id"]], thread=threads[roots[f["root_id"]]["thread_id"] or f["root_id"]],
                          latest=posts.get(roots[f["root_id"]]["side_last_id"]), unread=f["unread"],
                          done=f["done_at"] is not None, reason=f["reason"], followed_at=iso(f["followed_at"]))
            for f in found]


def follow_out(c: sqlite3.Connection, x, w: Workspace, me: int, root_id: int) -> SideFollowOut | None:
    found = replies.follows(c, me, w.id, root_id=root_id)
    return follows_out(c, x, me, found)[0] if found else None


@router.get("/workspaces/{ws}/follows", response_model=list[SideFollowOut], tags=["attention"],
            operation_id="listSideFollows")
def list_side_follows(unread: bool = Query(False, description="only those with replies you haven't read"),
                      w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn),
                      x=Depends(core)):
    """The side threads you follow (you started one, replied in it, were @mentioned in it, or chose to): those with
    unread replies first, then the rest, the latest reply first; each with its root, its newest reply, what's unread
    and whether it's done."""
    return follows_out(c, x, p.member_id, replies.follows(c, p.member_id, w.id, unread_only=unread))


@router.put("/workspaces/{ws}/posts/{post}/follow", response_model=SideFollowOut, tags=["attention"],
            operation_id="followPost")
def follow_post(post: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn),
                x=Depends(core)):
    """Follow a post's side thread (it needn't have one yet): its replies come to your inbox (`side`). Following it
    already is the same as once."""
    row = side_root_row(c, w, p, post)
    with core_db.transaction(c):
        replies.follow(c, p.member_id, row["id"], "manual", core_db.now(), replies.side_last(c, row["id"]))
    return follow_out(c, x, w, p.member_id, row["id"])


@router.delete("/workspaces/{ws}/posts/{post}/follow", status_code=204, tags=["attention"],
               operation_id="unfollowPost")
def unfollow_post(post: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Stop following a post's side thread. Replying in it again, or an @mention there, follows it again."""
    row = side_root_row(c, w, p, post)
    with core_db.transaction(c):
        replies.unfollow(c, p.member_id, row["id"])
    return Response(status_code=204)


@router.post("/workspaces/{ws}/posts/{post}/follow/done", status_code=204, tags=["attention"],
             operation_id="followDone")
def follow_done(post: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """A side thread you follow is done (and read): it's off your unread follows until something new comes. 404 if
    you don't follow it."""
    row = side_root_row(c, w, p, post)
    with core_db.transaction(c):
        if not replies.done(c, p.member_id, row["id"]):
            raise not_found("follow")
    return Response(status_code=204)


@router.get("/workspaces/{ws}/members/{handle}", response_model=ProfileOut, tags=["workspaces"])
def get_profile(handle: str, after: str | None = None, limit: int = Query(30, ge=1, le=100),
                w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn),
                x=Depends(core)):
    """Someone's profile: who they are, what they've done that you can see, and their posts in this
    workspace, newest first (`next` pages back)."""
    from .people import member_row

    m = member_row(c, x, w, handle)
    before = decode("post", after) if after else None
    chans = {r["id"]: r for r in c.execute("SELECT id, name, kind FROM channels WHERE workspace_id = ?", (w.id,))}
    rows = [r for r in board.member_posts(c, decode("member", m.id), p.member_id, before=before, limit=limit + 1)
            if r["channel_id"] in chans]
    more = len(rows) > limit
    rows = rows[:limit]
    roots = list({r["thread_id"] or r["id"] for r in rows})
    titles = {r[0]: r[1] for r in c.execute(f"SELECT id, title FROM messages WHERE id IN ({marks(roots)})",
                                            roots)} if roots else {}
    stats = board.profile_stats(c, decode("member", m.id), p.member_id)
    return ProfileOut(
        member=m, stats=ProfileStatsOut(posts=stats["posts"] or 0, threads=stats["threads"],
                                        first_post_at=iso(stats["first_post_at"]),
                                        last_post_at=iso(stats["last_post_at"]),
                                        channels=[{**ch, "id": encode("channel", ch["id"])} for ch in stats["channels"]]),
        posts=[ProfilePostOut(post=o, thread_title=titles.get(r["thread_id"] or r["id"]),
                              channel=chans[r["channel_id"]]["name"] if chans[r["channel_id"]]["kind"] == "channel"
                              else None, channel_id=encode("channel", r["channel_id"]))
               for r, o in zip(rows, posts_out(c, x, p.member_id, rows))],
        next=encode("post", rows[-1]["id"]) if more else None)
