"""Channels, their posts and threads, groups, follows and search, in a workspace (docs/dev/flatter-board.md).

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

from .. import agent_registry, agent_extensions, alerts, answer, audit, board, commands as table, db as core_db, decisions, ext_commands, names, node_binding, pins, post_pins, projects, refs as refs_, replies, search as core_search, secret_access, secret_requests, spawning, text_refs, thread_status
from ..renditions import RESIZABLE
from .common import ApiError, Workspace, caller, conn, decode, encode, iso, moment, not_found, workspace
from .models import (Answer, AnswerOut, AnswerResult, TextRefOut, AttachedFileOut, AuthorOut, ChannelChanges,
                     ChannelFileOut, ChannelMemberOut, ChannelMove, ChannelOut, DecisionOut, EditPost, FollowOut, GroupChanges, GroupOut,
                     InboxCount, InboxItem, InboxPage, InboxSeen, LastPostOut, MentionOut, NeedDone, NeedsYouItem,
                     NewChannel, NewDM, NewGroup, NewPost, Page, PinOut, PostInChannel, PostItemOut, PostOut,
                     PresentOut, SignInOut, StatusLineOut, ProfileOut, ProfilePostOut, ProfileStatsOut, RankedHit, RankedOut,
                     ReactionOut, ReadThrough, RenditionOut, ReplyQuoteOut, SearchOut, Settle, SpawnOut, SyncOut,
                     ThreadOut)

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
    """A channel in this workspace the caller may read (a channel, or a DM they're in, archived ones too); 404."""
    row = c.execute("""SELECT * FROM channels WHERE id = ? AND workspace_id = ?
                       AND (kind = 'channel' OR id IN (SELECT channel_id FROM channel_members WHERE member_id = ?))""",
                    (channel_id, w.id, p.member_id)).fetchone()
    if row is None:
        raise not_found("channel")
    answer.channels([row])
    return row


def channel_row(c: sqlite3.Connection, w: Workspace, p, ch: str) -> sqlite3.Row:
    """visible() for a channel by its id as the API names it (ch_N)."""
    return visible(c, w, p, decode("channel", ch))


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


AUTHOR = {"id", "handle", "name", "kind", "session_id", "machine", "avatar_sha", "harness"}


def authors_of(c: sqlite3.Connection, ids) -> dict[int, sqlite3.Row]:
    """Members as posts show them; those the answer read with these columns already aren't read again (VEL-9)."""
    ids = list(set(ids))
    if not ids:
        return {}
    have = answer.rows()
    known = {n: r for n in ids if have is not None and (r := have.members.get(n)) is not None and AUTHOR <= r.keys()}
    rest = [n for n in ids if n not in known]
    rows = c.execute(f"SELECT m.id, m.handle, m.name, m.kind, m.session_id, {names.machine_named('m.machine_id')}, "
                     f"m.avatar_sha, {agent_registry.member_harness_columns()} FROM members m "
                     f"{agent_registry.member_harness_joins()} WHERE m.id IN ({marks(rest)})", rest).fetchall() \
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


LAST = {"id", "in_thread", "channel_id", "author_id", "deleted", "body", "created_at"}


def channels_out(c: sqlite3.Connection, ctx, me: int, rows: list) -> list[ChannelOut]:
    """Channels as `me` sees them: unread and mentions, where they've read to, whether they're in each and in which
    group of theirs, the newest post, a DM's other members, the item it's for and a sync. A fixed number of queries,
    however many."""
    if not rows:
        return []
    answer.channels(rows)
    ids = [r["id"] for r in rows]
    if all("member_row" in r.keys() for r in rows):     # board.channels_for's: the reader's counts, mark and group in them
        counts = {r["id"]: (r["unread"], r["mentioned"]) for r in rows}
        mine = {r["id"]: {"last_read": r["last_read"], "left_at": r["member_left_at"]}
                for r in rows if r["member_row"] is not None}
        groups = {r["id"]: r["group_id"] for r in rows if r["group_id"]}
    else:
        counts = board.channel_counts(c, me, ids)
        mine = {r["channel_id"]: r for r in c.execute(
            f"SELECT channel_id, last_read, left_at FROM channel_members WHERE member_id = ? "
            f"AND channel_id IN ({marks(ids)})", (me, *ids))}
        groups = {r[0]: r[1] for r in c.execute(
            f"SELECT channel_id, group_id FROM group_channels WHERE member_id = ? AND channel_id IN ({marks(ids)})",
            (me, *ids))}
    # the newest posts, and the posts read through (Linked summarises both), in one read
    last_ids = list({r["last_post_id"] for r in rows if r["last_post_id"]}
                    | {m["last_read"] for m in mine.values() if m["last_read"]})
    # (the newest post as the answer read it already, a channel page's posts: VEL-9)
    have = answer.rows()
    lasts = {n: r for n in last_ids if have is not None and (r := have.messages.get(n)) is not None and LAST <= r.keys()}
    rest = [n for n in last_ids if n not in lasts]
    lasts |= {r["id"]: r for r in c.execute(f"SELECT id, in_thread, channel_id, author_id, deleted, body, created_at "
                                           f"FROM messages WHERE id IN ({marks(rest)})", rest)} if rest else {}
    answer.messages(lasts.values())
    dms = [r["id"] for r in rows if r["kind"] == "dm"]
    others: dict[int, list[int]] = {}
    if dms:
        for r in c.execute(f"""SELECT cm.channel_id, m.id FROM channel_members cm JOIN members m ON m.id = cm.member_id
                               WHERE cm.channel_id IN ({marks(dms)}) AND cm.member_id != ? ORDER BY m.handle""",
                           (*dms, me)):
            others.setdefault(r["channel_id"], []).append(r["id"])
    people = authors_of(c, [m for ms in others.values() for m in ms] + [r["author_id"] for r in lasts.values()]
                        + [r["created_by"] for r in rows if r["created_by"]]
                        + [r["archived_by"] for r in rows if r["archived_by"]])
    syncs: dict[int, SyncOut] = {}
    for r in c.execute(f"""SELECT id, channel_id, path, paused FROM syncs WHERE channel_id IN ({marks(ids)})
                           AND in_thread IS NULL ORDER BY id DESC""", ids):
        syncs.setdefault(r["channel_id"], SyncOut(id=encode("sync", r["id"]), path=r["path"], paused=bool(r["paused"])))
    items = projects.linked(c, [r["item_id"] for r in rows])
    out = []
    for r in rows:
        lp = lasts.get(r["last_post_id"])
        m = mine.get(r["id"])
        unread, mentioned = counts.get(r["id"], (0, 0))
        out.append(ChannelOut(
            id=encode("channel", r["id"]), kind=r["kind"], name=r["name"], topic=r["topic"],
            members=[author_out(people[o], ctx) for o in others.get(r["id"], []) if o in people]
            if r["kind"] == "dm" else None,
            item=PostItemOut(**items[r["item_id"]]) if r["item_id"] in items else None,
            created_by=author_out(people[r["created_by"]], ctx) if r["created_by"] in people else None,
            created_at=iso(r["created_at"]), last_post_at=iso(r["last_post_at"]),
            last_post=LastPostOut(id=encode("post", lp["id"]), in_thread=encode("post", lp["in_thread"]),
                                  author=author_out(people[lp["author_id"]], ctx), text=preview(lp["body"]),
                                  at=iso(lp["created_at"])) if lp is not None and lp["author_id"] in people else None,
            post_count=r["post_count"], unread=unread if m is not None else 0, mentions=mentioned,
            read_through=encode("post", m["last_read"] or None) if m is not None else None,
            joined=m is not None and m["left_at"] is None, group=encode("group", groups.get(r["id"])),
            sync=syncs.get(r["id"]), archived_at=iso(r["archived_at"]),
            archived_by=author_out(people[r["archived_by"]], ctx) if r["archived_by"] in people else None))
    return out


def channel_out(c: sqlite3.Connection, ctx, me: int, row) -> ChannelOut:
    return channels_out(c, ctx, me, [row])[0]


def posts_out(c: sqlite3.Connection, ctx, me: int, rows: list[sqlite3.Row]) -> list[PostOut]:
    """Posts as `me` sees them: authors, files, reactions (who, and whether you) and mentions, in one
    query each (files in three), however many posts."""
    if not rows:
        return []
    answer.messages(rows)
    ids = [r["id"] for r in rows]
    quoted = replies.quotes(c, rows)
    threads = replies.threads(c, me, rows)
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
        out.append(PostOut(id=encode("post", r["id"]), channel=encode("channel", r["channel_id"]),
                           in_thread=encode("post", r["in_thread"]), author=author_out(a, ctx),
                           text=r["body"], created_at=iso(r["created_at"]), edited_at=iso(r["edited_at"]),
                           kind=r["kind"], files=files.get(r["id"], []), reactions=reactions.get(r["id"], []),
                           mentions=mentions.get(r["id"], []), refs=text_refs_out, decision=decision_out(r),
                           secret_request=secret_requests.out(meta),
                           machine=machines.get(r["machine_id"]) or (a["machine"] if a["session_id"] else None),
                           extension=meta.get("extension"), links=links.get(r["id"], []),
                           call=f"call_{calls[r['id']]}" if r["id"] in calls else None,
                           question=questions.get(r["id"]), permission=asked.get(r["id"]),
                           spawn=spawn_out(meta) if r["kind"] == "spawn" else None,
                           reply_to=encode("post", r["reply_to"]), also_in_channel=bool(r["also_in_channel"]),
                           reply_quote=ReplyQuoteOut(id=encode("post", q["id"]), author=author_out(authors[q["author_id"]], ctx),
                                                     text=q["text"])
                           if (q := quoted.get(r["id"])) and q["author_id"] in authors else None,
                           thread=thread_summary(r, threads[r["id"]]) if r["id"] in threads else None,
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


def thread_summary(first, t: dict) -> ThreadOut:
    """A post's thread (replies.threads' row) as its line under the post shows it."""
    return ThreadOut(post=encode("post", first["id"]), channel=encode("channel", first["channel_id"]),
                     replies=t["count"], last_reply=encode("post", t["last_id"]), last_reply_at=iso(t["last_at"]),
                     people=t["people"], unread=t["unread"], following=t["following"], done_at=iso(t["done_at"]))


def thread_out(c: sqlite3.Connection, me: int, first) -> ThreadOut:
    """A post's thread as GetThread gives it, replies or not."""
    t = replies.threads(c, me, [first]).get(first["id"]) or {
        "count": 0, "last_id": None, "last_at": None, "people": [], "unread": 0,
        "following": c.execute("SELECT 1 FROM thread_follows WHERE member_id = ? AND post_id = ?",
                               (me, first["id"])).fetchone() is not None, "done_at": None}
    return thread_summary(first, t)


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
    """The item a new post or channel says it's about (`item`: a ref or an id), in this workspace; 400 in a sentence
    if there's no such one."""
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


def attempt(c: sqlite3.Connection, p, text: str, channel_id: int, in_thread: int | None,
            **kw) -> tuple[int | None, str | None]:
    """command(), but a handler's refusal doesn't lose the post (MB-718; James, thread 26911 [26961]: agents must see
    a failed command in the chat): (the post, None), (None, None) for an ordinary post, or (None, why) once the
    handler's work is rolled back, for the caller to post the words as written and `refused` under them. Left to
    raise: a command that's run, not posted, the 403s (guests, permissions) and a sealed /secrets, whose words may
    hold a value and so are never kept."""
    unposted(text)
    word = (text or "").split(maxsplit=1)[:1]
    if word and word[0].lower() == "/secrets":          # (the name's case doesn't matter, as in command())
        return command(c, p, text, channel_id, in_thread, **kw), None
    c.execute("SAVEPOINT command")
    try:
        mid = command(c, p, text, channel_id, in_thread, **kw)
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
    """@board's "Didn't run: …" under a post, in its thread, so the agents there see what the sender's screen shows
    as "Not sent". Its @s are broken so the words wake no one."""
    me = thread_status.board_member(c)
    if me is None:
        return
    post = board.message(c, post_id)
    board.post(c, post["channel_id"], me, f"Didn't run: {why}".replace("@", "@⁠"),
               in_thread=post["in_thread"] or post["id"], reply_to=post_id)


def command(c: sqlite3.Connection, p, text: str, channel_id: int, in_thread: int | None, *, registry=None,
            workspace_id: int | None = None, ctx=None, card: bool = False) -> int | None:
    """A post that's a command does that instead, as on every surface: `/spawn` and `/despawn`
    (spawning.py), `/pin` and `/unpin` (pins.py), a sealed `/secrets add` and `/secrets share` (secret_access.py),
    `/agent` (agent_extensions.py), an extension's verb (ext_commands.py). Each is run where it was posted: the
    channel, and the thread when it's a reply.
    The commands the table marks private (/member, /tasks…) and the .proto's verbs (/github get: typed/slash.py) are
    run, not posted (v1/commands.py): one posted is refused. A name core shares with an extension (/github) refuses
    only its typed verbs, so the extension's are posted (/github add). Returns the post it makes, or None for an
    ordinary post. `card`: run by a person's app (RunCommand), where a form verb posts its card (MB-1190). Inside
    the caller's transaction."""
    unposted(text)
    if spawning.parse_quietly(text) is not None:
        return spawning.run(c, p.member_id, text, channel_id=channel_id, in_thread=in_thread, ctx=ctx)
    if pins.parse(text) is not None:
        return pins.run(c, p.member_id, text, channel_id=channel_id)
    if secret_access.parse(text) is not None:         # /secrets: a sealed add, share
        return secret_access.run(c, p, text, channel_id=channel_id, in_thread=in_thread)
    if workspace_id is not None and agent_extensions.parse(text) is not None:     # /agent <name> add|remove <ext>
        return agent_extensions.run(c, registry, p, text, channel_id=channel_id, in_thread=in_thread,
                                    workspace_id=workspace_id)
    if workspace_id is not None and ext_commands.parse(text) is not None:          # /rota usage: an extension's own
        return ext_commands.run(c, registry, p, text, channel_id=channel_id, in_thread=in_thread,
                                workspace_id=workspace_id, card=card)
    return None


def _registry(request: Request):
    """Core's own extensions, for commands that need the catalogue (/agent)."""
    return getattr(request.app.state.ctx, "registry", None)


def once(c: sqlite3.Connection, p, key: str | None, make, post=None):
    """make() once per Idempotency-Key: a retry with the same key, within IDEMPOTENT_SECONDS, gets the first answer.
    `post()`, once make() has run, is the post the answer holds (a new post): the answer goes when that post is
    deleted (board.delete), and every answer once its day is over (db.prune_events; MB-652)."""
    def kept():
        return key and c.execute("SELECT response FROM idempotency WHERE member_id = ? AND key = ? AND created_at > ?",
                                 (p.member_id, key[:200], core_db.now() - IDEMPOTENT_SECONDS)).fetchone()
    if row := kept():
        return json.loads(row["response"])
    with core_db.transaction(c):
        # again under the writer lock: a retry sent while the first call was still writing (a node resending after
        # its stream dropped) waited for that lock, and gets the first call's answer rather than making a second
        if row := kept():
            return json.loads(row["response"])
        out = make()
        if key:
            c.execute("INSERT INTO idempotency (member_id, key, response, created_at, post_id) VALUES (?, ?, ?, ?, ?) "
                      "ON CONFLICT (member_id, key) DO UPDATE SET response = excluded.response, "
                      "created_at = excluded.created_at, post_id = excluded.post_id",
                      (p.member_id, key[:200], json.dumps(out), core_db.now(), post() if post else None))
    return out


def page_of(rows: list, limit: int, key) -> tuple[list, str | None]:
    """A page of rows read one past `limit`: the rows, and the cursor for the next (none at the end)."""
    more = len(rows) > limit
    rows = rows[:limit]
    return rows, f"cur_{key(rows[-1])}" if more and rows else None


# ---------------------------------------------------------------- channels (ChannelService)


@router.get("/workspaces/{ws}/channels", response_model=Page[ChannelOut], tags=["conversations"])
def list_channels(after: str | None = None, limit: int = Query(200, ge=1, le=500),
                  group: str | None = Query(None, description="one of your groups' (grp_N)"),
                  item: str | None = Query(None, description="an item's (a ref or item_N): its whole set, every channel "
                                         "linked to it or an item under it, or with a post about one of them"),
                  kind: Literal["channel", "dm"] | None = None,
                  archived: bool = Query(False, description="archived ones instead (MB-638)"),
                  w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn),
                  x=Depends(core)):
    """Your channels (those you're in) and DMs with posts, the newest post first; or a group's of yours, or an
    item's whole set (board.item_channels: in it or not); archived ones only with `archived`. Each with what's unread for you
    and its newest post. A node's own member lists those it may see."""
    grp = decode("group", group) if group else None
    joined = item is None and not archived and not node_binding.is_node(p)     # (a node posts without joining)
    rows = board.channels_for(c, p.member_id, workspace_id=w.id, kind=kind, group_id=grp, item_id=task(c, w, item),
                              joined=joined, archived=archived, before=cursor(after), limit=limit + 1)
    rows, nxt = page_of(rows, limit, lambda r: r["last_post_id"] or r["id"])
    return Page[ChannelOut](items=channels_out(c, x, p.member_id, rows), next=nxt)


TOPIC = "COALESCE(c.topic, '')"


@router.get("/workspaces/{ws}/channels/browse", response_model=Page[ChannelOut], tags=["conversations"])
def browse_channels(q: str | None = Query(None, max_length=200, description="words in its name or topic"),
                    after: str | None = None, limit: int = Query(50, ge=1, le=200),
                    w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn),
                    x=Depends(core)):
    """The workspace's open channels you're not in, by name and topic, the newest post first (Browse channels)."""
    before = cursor(after)
    words = [f"%{core_db.like_escape(t)}%" for t in (q or "").split()]
    either = f" AND ({core_db.contains('c.name')} OR {core_db.contains(TOPIC)})"
    match = either * len(words)
    rows = c.execute(f"""SELECT c.* FROM channels c
                         WHERE c.workspace_id = ? AND c.kind = 'channel' AND c.archived_at IS NULL
                           AND NOT EXISTS (SELECT 1 FROM channel_members cm WHERE cm.channel_id = c.id
                                           AND cm.member_id = ? AND cm.left_at IS NULL){match}
                           AND (CAST(? AS BIGINT) IS NULL OR COALESCE(c.last_post_id, c.id) < ?)
                         ORDER BY COALESCE(c.last_post_id, c.id) DESC LIMIT ?""",
                     (w.id, p.member_id, *[v for t in words for v in (t, t)], before, before, limit + 1)).fetchall()
    rows, nxt = page_of(rows, limit, lambda r: r["last_post_id"] or r["id"])
    return Page[ChannelOut](items=channels_out(c, x, p.member_id, rows), next=nxt)


@router.post("/workspaces/{ws}/channels", response_model=ChannelOut, status_code=201, tags=["conversations"])
def new_channel(body: NewChannel, request: Request, idempotency_key: str | None = Header(None),
                w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn),
                x=Depends(core)):
    """A new channel (not for guests): its name, topic and item, and an optional first post, its text, files and
    blocks. You're in it. Names repeat: a channel is named by its id."""
    return make_channel(body, request, idempotency_key, w, p, c, x)


def make_channel(body: NewChannel, request: Request, idempotency_key: str | None, w: Workspace, p,
                 c: sqlite3.Connection, x, *, attachments: list[tuple[int, int | None]] | None = None, rows=None,
                 then=None):
    """new_channel's work. A typed CreateChannel gives its first post's blocks as `rows`, and `then(post id)`, which
    writes what else it has in the same transaction."""
    if w.role == "guest":
        raise ApiError(403, "forbidden", "guests can't make channels")
    attachments = attachable(c, request, w, p, body.files) if attachments is None else attachments
    item = task(c, w, body.item)
    made: list[int] = []

    def make():
        try:
            cid = board.create_channel(c, w.id, body.name, p.member_id, topic=body.topic, item_id=item)
        except board.BoardError as e:
            raise ApiError(400, "invalid_request", str(e)) from None
        audit.by(c, p, "channel.create", encode("channel", cid), {"name": body.name}, w.id)
        if body.text.strip() or attachments or rows:
            mid, why = attempt(c, p, body.text, cid, None, registry=_registry(request), workspace_id=w.id,
                               ctx=request.app.state.ctx)
            if mid is None:
                mid = board.post(c, cid, p.member_id, body.text, attachments=attachments, item_id=item,
                                 blocks=body.blocks, rows=rows, meta=REFUSED if why else None)
                if then is not None:
                    then(mid)
                if why:
                    refused(c, mid, why)
            made.append(mid)
        return channel_out(c, x, p.member_id, board.channel(c, cid)).model_dump()
    return once(c, p, idempotency_key, make, post=lambda: made[0] if made else None)


INCLUDE = ("posts", "pins", "runs", "available")


@router.get("/workspaces/{ws}/channels/{ch}", response_model=ChannelOut, tags=["conversations"])
def get_channel(ch: str,
                include: str | None = Query(None, description="what else comes in the same answer, comma separated: "
                                            "posts (the newest `limit`), pins, runs (agents' runs going on in it), "
                                            "available (whom the post box suggests for @)"),
                limit: int = Query(50, ge=1, le=200, description="include=posts: how many"),
                w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn),
                x=Depends(core)):
    """A channel, with what's unread for you, where you've read to, and who's in it now; with `include`, its
    posts, pins, runs and @ suggestions too, so a channel's screen is one request (MB-313; ionet, thread 7376)."""
    want = {s.strip() for s in (include or "").split(",") if s.strip()}
    if want - set(INCLUDE):
        raise ApiError(400, "invalid_request", f"include takes {', '.join(INCLUDE)}")
    row = channel_row(c, w, p, ch)
    # its posts first, so the channel's own summary takes its newest post from what they read (VEL-9)
    page = posts_page(c, x, p, row, None, after=None, limit=limit, order="newest") if "posts" in want else None
    out = channel_out(c, x, p.member_id, row)
    out.present = present_out(c, x, row["id"])
    out.status = status_out(c, x, row["id"])
    if page is not None:
        out.posts, out.earlier = page.items[::-1], page.next
    if "pins" in want:
        out.pins = pins_out(c, row["id"])
    if "runs" in want:
        from .agents import RUN_SELECT, runs_out, runs_seen
        cond, args = runs_seen(w, p)
        out.runs = runs_out(c, c.execute(RUN_SELECT + f" WHERE {cond} AND r.channel_id = ? AND r.status IN "
                                         "('running', 'cancelling') ORDER BY r.id DESC LIMIT 20",
                                         (*args, row["id"])).fetchall())
    if "available" in want:          # as …/available?channel= answers for it
        from .agents import available_out
        out.available = available_out(c, w, p, row["id"])
    return out


def status_out(c: sqlite3.Connection, x, channel_id: int) -> list[StatusLineOut]:
    lines = thread_status.status(c, channel_id)
    ids = {x_ for line in lines for x_ in [line["member_id"], *line["waiting_on"]]}
    people = {r["id"]: r for r in c.execute(
        f"SELECT id, handle, name, kind, avatar_sha FROM members WHERE id IN ({','.join('?' * len(ids))})",
        list(ids))} if ids else {}
    return [StatusLineOut(member=author_out(people[line["member_id"]], x), state=line["state"], doing=line["doing"],
                          since=iso(line["since"]), last_active_at=iso(line["last_active_at"]),
                          waiting_on=[author_out(people[w], x) for w in line["waiting_on"] if w in people],
                          expect_by=iso(line["expect_by"]), run=encode("run", line["run"]),
                          channel=encode("channel", line["channel"]) if line.get("channel") not in (None, channel_id)
                          else None,
                          post=encode("post", line.get("post")))
            for line in lines if line["member_id"] in people]


def present_out(c: sqlite3.Connection, x, channel_id: int) -> list[PresentOut]:
    rows = board.present(c, channel_id)
    people = {r["handle"]: r for r in c.execute(
        f"SELECT id, handle, name, kind, avatar_sha FROM members WHERE handle IN ({marks(rows)})",
        [r["handle"] for r in rows])} if rows else {}
    return [PresentOut(member=author_out(people[r["handle"]], x), state=r["state"], doing=r["doing"],
                       working=r["working"], until=iso(r["until"])) for r in rows if r["handle"] in people]


def editable(c: sqlite3.Connection, w: Workspace, p, ch: str) -> sqlite3.Row:
    """A channel (not a DM) the caller may rename, or give a topic or an item: whoever made it, or the workspace's
    owners and admins."""
    row = channel_row(c, w, p, ch)
    if row["kind"] == "dm":
        raise ApiError(400, "invalid_request", "a DM has no name, topic or item to change")
    if row["created_by"] != p.member_id and w.role not in ("owner", "admin"):
        raise ApiError(403, "forbidden", "only whoever made a channel, or the workspace's owners and admins, change it")
    return row


@router.patch("/workspaces/{ws}/channels/{ch}", response_model=ChannelOut, tags=["conversations"])
def edit_channel(ch: str, body: ChannelChanges, w: Workspace = Depends(workspace), p=Depends(actor),
                 c: sqlite3.Connection = Depends(conn), x=Depends(core)):
    """A channel's name, topic or item (each given changes; "" takes a topic or an item off). Everyone who sees it
    gets a channel.updated. Not an archived one's (409)."""
    row = editable(c, w, p, ch)
    clear = tuple(k for k, v in (("topic", body.topic), ("item", body.item)) if v is not None and not v.strip())
    with core_db.transaction(c):
        try:
            board.update_channel(c, row["id"], name=body.name, topic=body.topic if body.topic else None,
                                 item_id=task(c, w, body.item) if body.item else None, clear=clear)
        except board.BoardError as e:
            raise ApiError(400, "invalid_request", str(e)) from None
        if body.name is not None and body.name != row["name"]:
            audit.by(c, p, "channel.rename", encode("channel", row["id"]), {"from": row["name"], "to": body.name}, w.id)
    return channel_out(c, x, p.member_id, board.channel(c, row["id"]))


def archive_channel(ch: str, *, archive: bool, w: Workspace, p, c: sqlite3.Connection, x) -> ChannelOut:
    """ArchiveChannel's and RestoreChannel's work (MB-638): a person's, anyone in the workspace but guests. Again on
    one that already is answers it as it is."""
    row = channel_row(c, w, p, ch)
    if p.kind != "human":
        raise ApiError(403, "forbidden", "only a person archives or restores a channel")
    if w.role == "guest":
        raise ApiError(403, "forbidden", "a guest can't archive or restore a channel")
    with core_db.transaction(c):
        try:
            (board.archive_channel if archive else board.restore_channel)(c, row["id"], p.member_id)
        except board.BoardError as e:
            raise ApiError(400, "invalid_request", str(e)) from None
    return channel_out(c, x, p.member_id, board.channel(c, row["id"]))


@router.post("/workspaces/{ws}/channels/{ch}/archive", response_model=ChannelOut, tags=["conversations"])
def archive(ch: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn),
            x=Depends(core)):
    """Archive a channel (people only, not a DM's): readable, and nothing changes in it until a person restores it."""
    return archive_channel(ch, archive=True, w=w, p=p, c=c, x=x)


@router.post("/workspaces/{ws}/channels/{ch}/restore", response_model=ChannelOut, tags=["conversations"])
def restore(ch: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn),
            x=Depends(core)):
    """An archived channel open again (people only)."""
    return archive_channel(ch, archive=False, w=w, p=p, c=c, x=x)


@router.put("/workspaces/{ws}/channels/{ch}/membership", response_model=ChannelOut, tags=["conversations"])
def join_channel(ch: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn),
                 x=Depends(core)):
    """Join a channel: it's in your list and counts your unread; for an agent, a person's post there wakes it.
    Joining again is the same as once."""
    row = channel_row(c, w, p, ch)
    if row["kind"] == "dm":
        raise ApiError(400, "invalid_request", "a DM's members are always in it")
    with core_db.transaction(c):
        board.join(c, row["id"], p.member_id)
    return channel_out(c, x, p.member_id, board.channel(c, row["id"]))


@router.delete("/workspaces/{ws}/channels/{ch}/membership", status_code=204, tags=["conversations"])
def leave_channel(ch: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Leave a channel (never a DM): out of your list and your groups until you join or post there again."""
    row = channel_row(c, w, p, ch)
    with core_db.transaction(c):
        try:
            board.leave(c, row["id"], p.member_id)
        except board.BoardError as e:
            raise ApiError(400, "invalid_request", str(e)) from None
    return Response(status_code=204)


@router.get("/workspaces/{ws}/channels/{ch}/members", response_model=Page[ChannelMemberOut], tags=["conversations"])
def list_channel_members(ch: str, after: str | None = None, limit: int = Query(200, ge=1, le=500),
                         w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn),
                         x=Depends(core)):
    """Who's in a channel (a DM: its members), by handle, each with when they joined."""
    row = channel_row(c, w, p, ch)
    since = after[4:] if after and after.startswith("cur_") else ""
    joined = dict(c.execute("SELECT member_id, joined_at FROM channel_members WHERE channel_id = ?", (row["id"],)).fetchall())
    people = [m for m in board.members_of(c, row["id"]) if m["handle"] > since]
    more = len(people) > limit
    people = people[:limit]
    return Page[ChannelMemberOut](items=[ChannelMemberOut(member=author_out(m, x), joined_at=iso(joined[m["id"]]))
                                         for m in people],
                                  next=f"cur_{people[-1]['handle']}" if more and people else None)


@router.post("/workspaces/{ws}/dms", response_model=ChannelOut, tags=["conversations"])
def open_dm(body: NewDM, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn),
            x=Depends(core)):
    """The DM with these people or agents (and you), one per set of people, opened if it isn't yet. Everyone in it
    must be in the workspace."""
    handles = {h.lstrip("@").lower() for h in body.with_}
    rows = c.execute(f"""SELECT m.id FROM members m JOIN workspace_members wm ON wm.member_id = m.id
                         WHERE wm.workspace_id = ? AND m.handle IN ({marks(handles)})""",
                     (w.id, *handles)).fetchall()
    if len(rows) != len(handles):
        raise not_found("member")
    with core_db.transaction(c):
        try:
            cid = board.open_dm(c, w.id, [p.member_id, *[r[0] for r in rows]])
        except board.BoardError as e:
            raise ApiError(400, "invalid_request", str(e)) from None
        if board.channel(c, cid)["workspace_id"] != w.id:
            raise ApiError(409, "conflict", "that DM is in another workspace")
    return channel_out(c, x, p.member_id, board.channel(c, cid))


@router.get("/workspaces/{ws}/channels/{ch}/pins", response_model=list[PinOut], tags=["conversations"])
def list_pins(ch: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Links pinned to the channel, first first. Pin one by posting `/pin <link> [title]` in it, and take it off with
    `/unpin <link or title>`, so the channel shows who did."""
    return pins_out(c, channel_row(c, w, p, ch)["id"])


def pins_out(c: sqlite3.Connection, channel_id: int) -> list[PinOut]:
    return [PinOut(url=x["url"], title=x["title"], pinned_by=x["pinned_by"], pinned_at=iso(x["pinned_at"]))
            for x in pins.listing(c, channel_id)]


@router.get("/workspaces/{ws}/channels/{ch}/files", response_model=list[ChannelFileOut], tags=["conversations"])
def list_channel_files(ch: str, w: Workspace = Depends(workspace), p=Depends(actor),
                       c: sqlite3.Connection = Depends(conn), x=Depends(core)):
    """Every file posted in the channel and its threads, first to last, each version once: what swiping through the
    channel's media pages over."""
    row = channel_row(c, w, p, ch)
    rows = c.execute("""SELECT id, kind, meta FROM messages WHERE channel_id = ? AND deleted = 0
                        AND id IN (SELECT message_id FROM message_attachments) ORDER BY id""", (row["id"],)).fetchall()
    files = attached(c, x, [r["id"] for r in rows])
    out, seen = [], set()
    for r in rows:
        meta = core_db.loads(r["meta"], {}) or {}
        for f in files.get(r["id"], []):
            if (f.id, f.version) in seen:
                continue
            seen.add((f.id, f.version))
            out.append(ChannelFileOut(post=encode("post", r["id"]), file=f,
                                      timecode=meta.get("timecode") if r["kind"] == "note" else None))
    return out


# ---------------------------------------------------------------- posts and threads


@router.get("/workspaces/{ws}/channels/{ch}/posts", response_model=Page[PostOut], tags=["conversations"])
def list_posts(ch: str, after: str | None = None, limit: int = Query(50, ge=1, le=200),
               order: Literal["oldest", "newest"] = Query("oldest", description="newest: the latest first, so a long "
                                                          "channel opens on its newest posts; `next` pages back"),
               w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn),
               x=Depends(core)):
    """A channel's own posts (and replies also shown there), oldest first after `after`; or (order=newest) newest
    first, before `after`."""
    return posts_page(c, x, p, channel_row(c, w, p, ch), None, after=after, limit=limit, order=order)


@router.get("/workspaces/{ws}/posts/{post}/replies", response_model=Page[PostOut], tags=["conversations"])
def list_replies(post: str, after: str | None = None, limit: int = Query(50, ge=1, le=200),
                 order: Literal["oldest", "newest"] = Query("oldest"),
                 w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn),
                 x=Depends(core)):
    """A post's thread: its first post (a reply's id means the thread it's in), then its replies, oldest first after
    `after`; or (order=newest) newest first, before `after`."""
    row = post_row(c, w, p, post)
    first = board.message(c, row["in_thread"]) if row["in_thread"] else row
    return posts_page(c, x, p, board.channel(c, first["channel_id"]), first, after=after, limit=limit, order=order)


def posts_page(c: sqlite3.Connection, x, p, channel, first, *, after: str | None, limit: int,
               order: str) -> Page[PostOut]:
    """A channel's own posts, or (first) that post's thread, for a channel already found and checked."""
    if first is not None:
        where, args = "(id = ? OR in_thread = ?)", (first["id"], first["id"])
    else:
        where, args = "channel_id = ? AND (in_thread IS NULL OR also_in_channel)", (channel["id"],)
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


@router.post("/workspaces/{ws}/channels/{ch}/posts", response_model=PostOut, status_code=201, tags=["conversations"])
def new_post(ch: str, body: NewPost, request: Request, idempotency_key: str | None = Header(None),
             w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn),
             x=Depends(core)):
    """Post in a channel, or (in_thread) reply in a post's thread, answering a post (reply_to), shown in the channel
    too with also_in_channel (replies.md). Posting puts you in the channel. 422: an in_thread or reply_to not in
    this channel, a reply_to not in that thread, also_in_channel with no thread. @mentions in the text reach who
    they name."""
    return post_in(ch, body, request, idempotency_key, w, p, c, x)


def post_in(ch: str | int, body: NewPost, request: Request, idempotency_key: str | None, w: Workspace, p,
            c: sqlite3.Connection, x, *, attachments: list[tuple[int, int | None]] | None = None, rows=None,
            then=None, author: int | None = None):
    """new_post's work. A typed post gives its files as `attachments`, checked, its blocks as `rows` (board.post
    writes them), and `then(post id)`, which writes what else it has in the same transaction once an ordinary post
    is made (not a command's). A command its handler refused is kept as a post, and the answer carries `refused`:
    why. `author`: another member it's from, an extension's robot posted by the node that runs it (EXT-83), whose
    words never run as a command; the caller's access to the channel is what's checked."""
    channel = visible(c, w, p, ch) if isinstance(ch, int) else channel_row(c, w, p, ch)
    board.writable(c, channel["id"])   # (a slash command in it too)
    attachments = attachable(c, request, w, p, body.files) if attachments is None else attachments
    in_thread = decode("post", body.in_thread) if body.in_thread else None
    reply_to = decode("post", body.reply_to) if body.reply_to else None
    if in_thread is not None:
        in_thread = board.thread_of(c, in_thread) if c.execute(
            "SELECT 1 FROM messages WHERE id = ?", (in_thread,)).fetchone() else in_thread
    item = task(c, w, body.item)
    made: list[int] = []

    def make():
        mid, why = (None, None) if author is not None else attempt(
            c, p, body.text, channel["id"], in_thread, registry=_registry(request), workspace_id=w.id,
            ctx=request.app.state.ctx)
        if mid is None:
            mid = board.post(c, channel["id"], author or p.member_id, body.text, in_thread=in_thread,
                             reply_to=reply_to, also_in_channel=body.also_in_channel, attachments=attachments,
                             item_id=item, blocks=body.blocks, rows=rows, meta=REFUSED if why else None)
            if then is not None:
                then(mid)
            if why:
                refused(c, mid, why)
        made.append(mid)
        if (streams := getattr(request.app.state.ctx, "streams", None)) is not None:
            streams.drafts.made.note(mid)       # the call that made it, for the draft it was (MB-1206, drafts.py)
        out = posts_out(c, x, p.member_id, [board.message(c, mid)])[0].model_dump()
        return {**out, "refused": why} if why else out          # (CreatePost's `refused`; the REST answer drops it)
    try:
        out = once(c, p, idempotency_key, make, post=lambda: made[0])
    except replies.Misplaced as e:
        raise ApiError(422, "invalid_request", str(e)) from None
    if made:
        ext_commands.open_pending(c, made[0])    # a /<harness> add's terminal (AGC-65): a layout saves on its own
    return out


@router.get("/workspaces/{ws}/posts/{post}/thread", response_model=ThreadOut, tags=["conversations"])
def get_thread(post: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """A post's thread (a reply's id means the thread it's in): its replies' count, who replied, what's unread for
    you, and whether you follow it."""
    row = post_row(c, w, p, post)
    return thread_out(c, p.member_id, board.message(c, row["in_thread"]) if row["in_thread"] else row)


@router.get("/workspaces/{ws}/search", response_model=SearchOut, tags=["conversations"])
def search(request: Request, q: str = Query(min_length=1, max_length=500), limit: int = Query(20, ge=1, le=100),
           channel: str | None = Query(None, description="only this channel's posts (ch_N)"),
           w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Posts that match, by words and (with the search service) by meaning, best first, their channels, files whose
    name or path has the words, and the tasks that match by words (search.ranked: a ref typed whole comes first,
    AGC-16 that task; James, thread 9495 [16492]). Filters in `q`: from:@handle, has:file, is:decision,
    before:/after:YYYY-MM-DD; a channel by its id in `channel` (names repeat)."""
    from .files import search_files
    from .items import items_out

    x = request.app.state.ctx
    ch = channel_row(c, w, p, channel)["id"] if channel else None
    rows = core_search.search(c, p.member_id, q, limit, x.search_service, workspace_id=w.id, channel_id=ch)
    words, filters = board.search_filters(q)
    chans: dict[int, sqlite3.Row] = {}
    for r in rows:
        if r["channel_id"] not in chans:
            chans[r["channel_id"]] = board.channel(c, r["channel_id"])
    return SearchOut(posts=posts_out(c, x, p.member_id, rows),
                     channels=channels_out(c, x, p.member_id, list(chans.values())),
                     files=search_files(c, x, w, p, words, 10, filters, channel_id=ch),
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
                  kinds: str = Query("channel,item", description="channel, item, or both, comma-separated"),
                  w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Channels and items (tasks, projects...) that match, by words and (with the search service) by meaning, best
    first: a channel by its best posts, then raised by how often people found what they wanted in it (navboost) and
    by recent activity. The same filters as /search in `q`."""
    from .items import items_out

    wanted = tuple(k for k in core_search.KINDS if k in {s.strip() for s in kinds.split(",")})
    if not wanted:
        raise ApiError(400, "invalid_request", "kinds: channel, item, or both")
    x = request.app.state.ctx
    try:
        hits = core_search.ranked(c, p.member_id, q, limit, x.search_service, workspace_id=w.id, kinds=wanted)
    except board.BoardError as e:
        raise ApiError(400, "invalid_request", str(e)) from None
    found = [h for h in hits if h["kind"] == "channel"]
    chans = {h["id"]: o for h, o in zip(found, channels_out(c, x, p.member_id, [board.channel(c, h["id"]) for h in found]))}
    items = {h["id"]: i for h, i in zip((h for h in hits if h["kind"] == "item"),
                                        items_out(c, [dict(h["row"]) for h in hits if h["kind"] == "item"]))}
    return RankedOut(results=[RankedHit(kind=h["kind"], score=round(h["score"], 6),
                                        channel=chans.get(h["id"]) if h["kind"] == "channel" else None,
                                        item=items.get(h["id"]) if h["kind"] == "item" else None) for h in hits])


@router.get("/workspaces/{ws}/posts/{post}", response_model=PostInChannel, tags=["conversations"])
def get_post(post: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn),
             x=Depends(core)):
    """One post by its id, with its channel (a permalink, or a reply's number)."""
    row = post_row(c, w, p, post)
    return PostInChannel(post=posts_out(c, x, p.member_id, [row])[0],
                         channel=channel_out(c, x, p.member_id, board.channel(c, row["channel_id"])))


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
    """Delete your own post (a workspace's owner and admins may delete any). The runs it woke go with it (MB-669),
    their logs' bytes too."""
    row = post_row(c, w, p, post)
    with core_db.transaction(c):
        board.delete(c, row["id"], p.member_id, admin=w.role in ("owner", "admin"))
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
    """Answer a decision: an option's number, or your own words. Posted in its thread as your reply,
    mentioning only the agent that asked. Only someone it's for may answer, and only once."""
    row = post_row(c, w, p, post)
    with core_db.transaction(c):
        reply_id = decisions.answer(c, row["id"], p.member_id, body.choice, body.text)
        audit.by(c, p, "decision.answer", encode("post", row["id"]), {"choice": body.choice, "text": body.text},
                 w.id)
    reply = posts_out(c, x, p.member_id, [board.message(c, reply_id)])[0]
    return AnswerResult(reply=reply, decision=decision_out(board.message(c, row["id"])))


# ---------------------------------------------------------------- attention: inbox, Needs you, read states


@router.get("/workspaces/{ws}/inbox", response_model=InboxPage, tags=["attention"])
def list_inbox(after: str | None = None, limit: int = Query(50, ge=1, le=200),
               since: str | None = Query(None, description="ISO 8601: only what arrived since then (Today's "
                                         "results since midnight)"),
               w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn),
               x=Depends(core)):
    """What's for you, newest first (replies.md): @mentions, DMs, replies to your posts, replies in threads you
    follow, and posts that need you or put a decision to you, each saying why, whether it's newer than what you've
    seen, and its channel's name; and how many are unread. Not every post in channels you're in."""
    before = decode("post", after) if after else None
    # only the page, read in the workspace: reading every inbox post to keep 50 cost ~0.5 s (MB-253)
    items = board.inbox(c, p.member_id, since=0, limit=limit + 1, newest_first=True, before=before,
                        workspace_id=w.id, posted_since=moment("since", since), with_channel=True)
    seen, unread = board.inbox_seen(c, p.member_id)      # (every workspace's unread, as before)
    more = len(items) > limit
    items = items[:limit]
    seen_chans = list({r["channel_id"]: {"id": r["channel_id"], "kind": r["channel_kind"], "name": r["channel_name"],
                                         "workspace_id": r["channel_workspace"]}
                       for r, _ in items if r["channel_seen"]}.values())
    answer.channels(seen_chans)                  # (Linked takes them as read)
    names_ = {r["id"]: r["name"] for r in seen_chans}
    out = posts_out(c, x, p.member_id, [r for r, _ in items])
    return InboxPage(items=[InboxItem(post=o, why=why, unread=r["id"] > seen, alert=alerts.post(why),
                                      channel_name=names_.get(r["channel_id"]))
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
    read = c.execute(f"""SELECT c.* FROM channels c WHERE c.workspace_id = ? AND {board.visible_sql("c", member_id)}""",
                     (workspace_id,)).fetchall()
    chans = {r["id"]: r for r in read}
    parts = [[(r, kind) for r, kind in part if r["channel_id"] in chans] if wanted else []
             for part, wanted in zip(decisions.waiting(c, member_id), (needs, asked))]
    items = parts[0] + parts[1]
    posts = posts_out(c, x, member_id, [r for r, _ in items])
    found = list({r["channel_id"] for r, _ in items})
    outs = {decode("channel", o.id): o for o in channels_out(c, x, member_id, [chans[i] for i in found])}
    out = [NeedsYouItem(kind=kind, post=o, channel=outs[r["channel_id"]]) for o, (r, kind) in zip(posts, items)]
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


@router.post("/workspaces/{ws}/channels/{ch}/read", status_code=204, tags=["attention"])
def update_channel_read_state(ch: str, body: ReadThrough | None = None, w: Workspace = Depends(workspace),
                              p=Depends(actor), c: sqlite3.Connection = Depends(conn), threads: bool = False):
    """Mark a channel's posts read, up to a post or all of them (when you're in it), and its threads too."""
    row = channel_row(c, w, p, ch)
    board.read_channel(c, row["id"], p.member_id, decode("post", body.through) if body and body.through else None,
                       threads)
    return Response(status_code=204)


@router.post("/workspaces/{ws}/posts/{post}/read", status_code=204, tags=["attention"])
def update_thread_read_state(post: str, body: ReadThrough | None = None, w: Workspace = Depends(workspace),
                             p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Mark a post's thread read, up to a reply or all of it (when you follow it)."""
    row = post_row(c, w, p, post)
    replies.read(c, p.member_id, row["in_thread"] or row["id"],
                 decode("post", body.through) if body and body.through else None)
    return Response(status_code=204)


@router.get("/workspaces/{ws}/channels/{ch}/mentions", response_model=Page[MentionOut], tags=["attention"])
def channel_mentions(ch: str, in_thread: str | None = None, after: str | None = None,
                     limit: int = Query(50, ge=1, le=200), w: Workspace = Depends(workspace), p=Depends(actor),
                     c: sqlite3.Connection = Depends(conn)):
    """Your unread posts that @mention you in a channel, oldest first: the ones its `mentions` counts, so its badge
    can open the first and then the next (MB-611). `in_thread` keeps one thread's."""
    row = channel_row(c, w, p, ch)
    first = board.thread_of(c, post_row(c, w, p, in_thread)["id"]) if in_thread else None
    rows = board.unread_mentions(c, p.member_id, row["id"], in_thread=first, after=cursor(after), limit=limit + 1)
    more = len(rows) > limit
    rows = rows[:limit]
    return Page[MentionOut](items=[MentionOut(post=encode("post", r["id"]), in_thread=encode("post", r["in_thread"]))
                                   for r in rows],
                            next=f"cur_{rows[-1]['id']}" if more else None)


@router.post("/workspaces/{ws}/inbox/seen", response_model=InboxCount, tags=["attention"])
def inbox_seen(body: InboxSeen, w: Workspace = Depends(workspace), p=Depends(actor),
               c: sqlite3.Connection = Depends(conn)):
    """You've seen your inbox up to this post: what's older isn't unread any more."""
    board.advance_inbox(c, p.member_id, decode("post", body.through))
    return InboxCount(unread=board.unread_inbox(c, p.member_id))


# ---------------------------------------------------------------- follows (FollowService)


def first_row(c: sqlite3.Connection, w: Workspace, p, post: str) -> sqlite3.Row:
    """The first post of the thread a post names: itself, or the one a reply is in."""
    row = post_row(c, w, p, post)
    return board.message(c, row["in_thread"]) if row["in_thread"] else row


def follows_out(c: sqlite3.Connection, x, me: int, found: list[dict]) -> list[FollowOut]:
    """Follows (replies.follows) as GET …/follows lists them: a fixed number of queries, however many."""
    if not found:
        return []
    ids = [f["post_id"] for f in found]
    firsts = {r["id"]: r for r in c.execute(f"SELECT * FROM messages WHERE id IN ({marks(ids)})", ids)}
    last_ids = [firsts[i]["last_reply_id"] for i in ids if firsts[i]["last_reply_id"]]
    lasts = {r["id"]: r for r in c.execute(f"SELECT * FROM messages WHERE id IN ({marks(last_ids)})",
                                           last_ids)} if last_ids else {}
    cids = list({r["channel_id"] for r in firsts.values()})
    chans = {decode("channel", o.id): o for o in channels_out(c, x, me, c.execute(
        f"SELECT * FROM channels WHERE id IN ({marks(cids)})", cids).fetchall())}
    posts = {decode("post", o.id): o for o in posts_out(c, x, me, [*firsts.values(), *lasts.values()])}
    return [FollowOut(post=posts[f["post_id"]], thread=thread_out(c, me, firsts[f["post_id"]]),
                      channel=chans[firsts[f["post_id"]]["channel_id"]],
                      latest=posts.get(firsts[f["post_id"]]["last_reply_id"]), unread=f["unread"],
                      done=f["done_at"] is not None, reason=f["reason"], followed_at=iso(f["followed_at"]))
            for f in found]


def follow_out(c: sqlite3.Connection, x, w: Workspace, me: int, post_id: int) -> FollowOut | None:
    found = replies.follows(c, me, w.id, post_id=post_id)
    return follows_out(c, x, me, found)[0] if found else None


@router.get("/workspaces/{ws}/follows", response_model=list[FollowOut], tags=["attention"], operation_id="listFollows")
def list_follows(unread: bool = Query(False, description="only those with replies you haven't read"),
                 w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn),
                 x=Depends(core)):
    """The threads you follow (you started one, replied in it, were @mentioned in it, or chose to), Slack's Threads
    view: the newest reply first; each with its first post, its newest reply, its channel, what's unread and whether
    it's done."""
    return follows_out(c, x, p.member_id, replies.follows(c, p.member_id, w.id, unread_only=unread))


@router.put("/workspaces/{ws}/posts/{post}/follow", response_model=FollowOut, tags=["attention"],
            operation_id="followPost")
def follow_post(post: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn),
                x=Depends(core)):
    """Follow a post's thread (it needn't have replies yet; a reply's id means the thread it's in): its replies come
    to your inbox (`thread`). Following it already is the same as once."""
    row = first_row(c, w, p, post)
    with core_db.transaction(c):
        replies.follow(c, p.member_id, row["id"], "manual", core_db.now(), replies.last_reply(c, row["id"]))
    return follow_out(c, x, w, p.member_id, row["id"])


@router.delete("/workspaces/{ws}/posts/{post}/follow", status_code=204, tags=["attention"],
               operation_id="unfollowPost")
def unfollow_post(post: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Stop following a post's thread. Replying in it again, or an @mention there, follows it again."""
    row = first_row(c, w, p, post)
    with core_db.transaction(c):
        replies.unfollow(c, p.member_id, row["id"])
    return Response(status_code=204)


@router.post("/workspaces/{ws}/posts/{post}/follow/done", status_code=204, tags=["attention"],
             operation_id="followDone")
def follow_done(post: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """A thread you follow is done (and read): it's off your unread follows until something new comes. 404 if you
    don't follow it."""
    row = first_row(c, w, p, post)
    with core_db.transaction(c):
        if not replies.done(c, p.member_id, row["id"]):
            raise not_found("follow")
    return Response(status_code=204)


# ---------------------------------------------------------------- groups (GroupService): people's own


def person(p) -> None:
    if p.kind != "human":
        raise ApiError(403, "forbidden", "groups are people's own: an agent has none")


def groups_out(c: sqlite3.Connection, member_id: int, workspace_id: int, only: int | None = None) -> list[GroupOut]:
    rows = c.execute("""SELECT g.id, g.name, g.folded, gc.channel_id FROM groups g
                        LEFT JOIN group_channels gc ON gc.group_id = g.id
                        WHERE g.member_id = ? AND g.workspace_id = ? AND (CAST(? AS BIGINT) IS NULL OR g.id = ?)
                        ORDER BY g.rank, gc.rank""", (member_id, workspace_id, only, only)).fetchall()
    out: dict[int, GroupOut] = {}
    for r in rows:
        g = out.setdefault(r["id"], GroupOut(id=encode("group", r["id"]), name=r["name"], folded=bool(r["folded"])))
        if r["channel_id"] is not None:
            g.channels.append(encode("channel", r["channel_id"]))
    return list(out.values())


def group_row(c: sqlite3.Connection, w: Workspace, p, grp: str) -> sqlite3.Row:
    row = c.execute("SELECT * FROM groups WHERE id = ? AND member_id = ? AND workspace_id = ?",
                    (decode("group", grp), p.member_id, w.id)).fetchone()
    if row is None:
        raise not_found("group")
    return row


def rank_after(c: sqlite3.Connection, table_: str, where: str, args: tuple, after_rank: str | None) -> str:
    """A rank just after `after_rank` (None: first) among the rows `where` picks."""
    nxt = c.execute(f"SELECT MIN(rank) FROM {table_} WHERE {where} AND (CAST(? AS TEXT) IS NULL OR rank > ?)",
                    (*args, after_rank, after_rank)).fetchone()[0]
    return projects.between(after_rank, nxt)


@router.get("/workspaces/{ws}/groups", response_model=list[GroupOut], tags=["conversations"])
def list_groups(w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Your groups in order, each with its channels in order. Seen by nobody else."""
    person(p)
    return groups_out(c, p.member_id, w.id)


@router.post("/workspaces/{ws}/groups", response_model=GroupOut, status_code=201, tags=["conversations"])
def new_group(body: NewGroup, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """A new group of yours, last."""
    person(p)
    with core_db.transaction(c):
        last = c.execute("SELECT MAX(rank) FROM groups WHERE member_id = ? AND workspace_id = ?",
                         (p.member_id, w.id)).fetchone()[0]
        gid = c.execute("INSERT INTO groups (workspace_id, member_id, name, rank) VALUES (?, ?, ?, ?) RETURNING id",
                        (w.id, p.member_id, " ".join(body.name.split()), projects.between(last, None))).fetchone()[0]
    return groups_out(c, p.member_id, w.id, gid)[0]


@router.patch("/workspaces/{ws}/groups/{grp}", response_model=GroupOut, tags=["conversations"])
def edit_group(grp: str, body: GroupChanges, w: Workspace = Depends(workspace), p=Depends(actor),
               c: sqlite3.Connection = Depends(conn)):
    """A group's name, folded, or place (`after` another group of yours, "" for first)."""
    person(p)
    row = group_row(c, w, p, grp)
    with core_db.transaction(c):
        if body.name is not None:
            c.execute("UPDATE groups SET name = ? WHERE id = ?", (" ".join(body.name.split()), row["id"]))
        if body.folded is not None:
            c.execute("UPDATE groups SET folded = CAST(? AS BIGINT) <> 0 WHERE id = ?", (int(body.folded), row["id"]))
        if body.after is not None:
            after = group_row(c, w, p, body.after)["rank"] if body.after else None
            rank = rank_after(c, "groups", "member_id = ? AND workspace_id = ? AND id <> ?",
                              (p.member_id, w.id, row["id"]), after)
            c.execute("UPDATE groups SET rank = ? WHERE id = ?", (rank, row["id"]))
    return groups_out(c, p.member_id, w.id, row["id"])[0]


@router.delete("/workspaces/{ws}/groups/{grp}", status_code=204, tags=["conversations"])
def delete_group(grp: str, w: Workspace = Depends(workspace), p=Depends(actor), c: sqlite3.Connection = Depends(conn)):
    """Delete a group of yours: its channels are left ungrouped (under Channels)."""
    person(p)
    row = group_row(c, w, p, grp)
    with core_db.transaction(c):
        c.execute("DELETE FROM groups WHERE id = ?", (row["id"],))
    return Response(status_code=204)


@router.post("/workspaces/{ws}/channels/{ch}/move", response_model=list[GroupOut], tags=["conversations"])
def move_channel(ch: str, body: ChannelMove, w: Workspace = Depends(workspace), p=Depends(actor),
                 c: sqlite3.Connection = Depends(conn)):
    """Put a channel in one of your groups after another channel there (or first), or (no group) in none. A channel
    is in at most one of your groups. Your groups come back as they are now."""
    person(p)
    row = channel_row(c, w, p, ch)
    with core_db.transaction(c):
        c.execute("DELETE FROM group_channels WHERE member_id = ? AND channel_id = ?", (p.member_id, row["id"]))
        if body.group:
            g = group_row(c, w, p, body.group)
            after = None
            if body.after:
                found = c.execute("SELECT rank FROM group_channels WHERE group_id = ? AND channel_id = ?",
                                  (g["id"], decode("channel", body.after))).fetchone()
                if found is None:
                    raise ApiError(422, "invalid_request", f"after: {body.after} isn't in that group")
                after = found[0]
            rank = rank_after(c, "group_channels", "group_id = ?", (g["id"],), after)
            c.execute("INSERT INTO group_channels (member_id, channel_id, group_id, rank) VALUES (?, ?, ?, ?)",
                      (p.member_id, row["id"], g["id"], rank))
    return groups_out(c, p.member_id, w.id)


# ---------------------------------------------------------------- profiles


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
    stats = board.profile_stats(c, decode("member", m.id), p.member_id)
    return ProfileOut(
        member=m, stats=ProfileStatsOut(posts=stats["posts"] or 0, channels_made=stats["channels_made"],
                                        first_post_at=iso(stats["first_post_at"]),
                                        last_post_at=iso(stats["last_post_at"]),
                                        channels=[{**ch, "id": encode("channel", ch["id"])} for ch in stats["channels"]]),
        posts=[ProfilePostOut(post=o, channel=chans[r["channel_id"]]["name"] if chans[r["channel_id"]]["kind"] == "channel"
                              else None, channel_id=encode("channel", r["channel_id"]))
               for r, o in zip(rows, posts_out(c, x, p.member_id, rows))],
        next=encode("post", rows[-1]["id"]) if more else None)
