"""posts_service.proto's PostService and BlockService in core (TYPES-4, TYPES-5, TYPES-13): each call is today's /v1
route underneath, answered as the .proto's messages, with what's around each post (PostActivity) and the summaries of
what they link (Linked). Every post is its blocks as rows (blockrows.py), each with core's id.

PostService's others (UpdatePost, SearchPosts, PinPost, UnpinPost) are implemented beside the rest of their areas;
a post's tasks after it's written (LinkPost, UnlinkPost, SuggestTasks: MB-535) are here, over post_tasks.py.
Every one agents may make is an MCP tool at /next/mcp (typed/mcp.py, TYPES-7)."""

from __future__ import annotations

from pointman.v1 import conversations_pb2, refs_pb2, posts_service_pb2

from ..server import board, decisions, ext_commands, node_binding, post_tasks, projects, robots, thread_status
from ..server import db as core_db
from ..server.v1 import conversations as v1_conv
from ..server.v1.common import ApiError
from ..server.v1.models import NewPost, PostOut
from .v1bits import checked
from . import blockrows, convert
from .convert import stamp  # noqa: F401  (posts.stamp, as step 1 had it)
from .routes import Call


def post_pb(q, about: dict[int, refs_pb2.ObjectRef] | None = None, rows: list | None = None,
            by_handle: dict[str, int] | None = None, lives: dict[int, str] | None = None) -> conversations_pb2.Post:
    """Today's PostOut as a Post: its ids, author, times, what it links (its own item too), and its blocks, its
    `rows`, the drawn ones filled in from its records (`by_handle`: members' ids by handle, for who asked, answered
    or tapped; `lives`: spawned agents' live states, by member id)."""
    out = conversations_pb2.Post(id=q.id, channel=refs_pb2.ChannelRef(id=q.channel),
                                 author=refs_pb2.MemberRef(id=q.author.id), created_at=stamp(q.created_at))
    if q.edited_at:
        out.edited_at.CopyFrom(stamp(q.edited_at))
    if getattr(q, "reply_to", None):
        out.reply_to.id = q.reply_to
    if getattr(q, "in_thread", None):
        out.in_thread.id = q.in_thread
    out.also_in_channel = bool(getattr(q, "also_in_channel", False))
    if q.machine:
        out.machine.name = q.machine
    for i in q.items if about else []:   # its own task first, then those it's given or its words name (MB-618)
        o = about.get(convert.number(i.id))
        if o is not None and o.HasField("task"):   # tasks only: an epic or project is in its words' refs
            out.tasks.append(o.task)
    out.links.extend(q.links or [])   # pages outside Pointman (EXT-83)
    if getattr(q, "call", None):         # a call's card, or what was shown in it (VOICE-16)
        out.call.id = q.call
    if q.item and about and convert.number(q.item.id) in about:   # its own: carried, or its channel's
        out.item.CopyFrom(about[convert.number(q.item.id)])
    out.blocks.extend(rows or [])
    blockrows.draw(out.blocks, q, by_handle or {}, lives)
    return out


def posts_pb(c, qs) -> tuple[list, list]:
    """/v1's posts as Posts, and what's around each (PostActivity), in three lookups however many."""
    about = convert.items(c, convert.items_of(qs))
    rows = blockrows.read(c, [convert.number(q.id) for q in qs])
    by_handle = convert.members_by_handle(c, convert.handles_of(qs) | blockrows.record_handles(qs))
    lives = blockrows.spawn_lives(c, qs, by_handle)
    posts = [post_pb(q, about, rows.get(convert.number(q.id)), by_handle, lives) for q in qs]
    activity = [convert.activity_pb(q, by_handle, about, None) for q in qs]
    for post, a in zip(posts, activity):
        placed(post, a)
    return posts, activity


def units(s: str) -> int:
    """Its length in UTF-16 code units, as a TextRef counts."""
    return len(s.encode("utf-16-le")) // 2


def placed(post: conversations_pb2.Post, activity: conversations_pb2.PostActivity) -> None:
    """What a post's words name, each in the text block it's in and counted from that block's start: core finds them
    in the post's body, its word blocks' words with a blank line between (blockrows.words)."""
    spans, at = [], 0
    for b, w in blockrows.word_blocks(post.blocks):
        spans.append((b.id, at, at + units(w)))
        at += units(w) + 2
    for ref in activity.refs:
        for block, start, end in spans:
            if start <= ref.start < end:
                ref.block.id = block
                ref.start, ref.end = ref.start - start, ref.end - start
                break


def item_key(task) -> str:
    """A TaskRef as /v1 takes an item: today's item_412 for task_412 (ids get their prefixes at the switch), else its
    ref. The id first: refs.fill names an id from any workspace, so another workspace's task is refused by the id it
    was given, not by that workspace's ref (refsc-proj [25056])."""
    return "item_" + task.id.split("_", 1)[1] if task.id else task.name


def handle_of(x: Call, ref, field: str) -> str:
    """A MemberRef as today's tools take a member: its handle (an id's member's)."""
    if ref.name:
        return ref.name.lower()
    row = x.c.execute("SELECT handle FROM members WHERE id = ?", (convert.number(ref.id),)).fetchone() \
        if ref.id else None
    if row is None:
        raise ApiError(422, "invalid_request", f"{field}: {ref.id} isn't anyone here" if ref.id
                       else f"{field}: each is a handle or an id")
    return row["handle"]


def expect_words(d) -> str:
    """A Duration as /v1's `expect` says it, in whole hours and minutes (1h30m), as thread_status keeps it."""
    hours, minutes = divmod(d.seconds // 60, 60)
    return (f"{hours}h" if hours else "") + (f"{minutes}m" if minutes else "")


def extras(x: Call, req):
    """What a post has beyond its words and files, as /v1 takes it, checked before it's made: its decision
    (its Ask block's choice, blockrows.asked), whom it needs (people only), and when you'll report and whom you're
    waiting on. Returns `then(post id)`, which writes these in the post's own transaction (board.post writes its
    blocks as rows)."""
    choice = blockrows.asked(req.blocks)
    needs = []
    for ref in req.needs:
        h = handle_of(x, ref, "needs")
        m = board.member_by_handle(x.c, h)
        if m is None or m["kind"] != "human":
            raise ApiError(422, "invalid_request", f"needs is people (@handles or ids), and @{h} isn't one here")
        needs.append(m["id"])
    waiting = [handle_of(x, ref, "waiting_on") for ref in req.waiting_on]
    expect = expect_words(req.expect) if req.HasField("expect") else None
    # the tasks it's given besides its own, and the pages it links (EXT-83), checked before it's made
    given = list(dict.fromkeys(v1_conv.task(x.c, x.w, item_key(t)) for t in getattr(req, "tasks", [])))
    links = list(dict.fromkeys(getattr(req, "links", [])))

    def then(mid: int) -> None:
        own = board.message(x.c, mid)["item_id"]
        for at, item in enumerate(i for i in given if i != own):
            x.c.execute("INSERT INTO post_tasks (post_id, item_id, at) VALUES (?, ?, ?) ON CONFLICT DO NOTHING",
                        (mid, item, at))
        for at, url in enumerate(links):
            x.c.execute("INSERT INTO post_links (post_id, url, at) VALUES (?, ?, ?) ON CONFLICT DO NOTHING",
                        (mid, url, at))
        if choice is not None:
            decisions.attach(x.c, mid, *choice)
        if needs:
            meta = core_db.loads(board.message(x.c, mid)["meta"], {}) or {}
            meta["needs"] = sorted(set(needs))
            x.c.execute("UPDATE messages SET meta = ? WHERE id = ?", (core_db.dumps(meta), mid))
        try:
            thread_status.promise(x.c, mid, expect=expect, waiting_on=waiting)
        except board.BoardError as e:
            raise ApiError(422, "invalid_request", str(e)) from None

    return then


def node_post(req, x: Call) -> str | None:
    """A node posts (CreatePost) or edits (UpdatePost, EXT-231) only for an extension it runs (EXT-83, shipwright 6914
    [21151]): that extension's id, else refused. None for anyone else (the routes refuse `as_extension` from them:
    it's set_by the node)."""
    if not node_binding.is_node(x.p):
        return None
    if not req.HasField("as_extension"):
        raise ApiError(403, "forbidden", "a node posts only for an extension it runs: as_extension names it")
    ext = req.as_extension.id
    machine = node_binding.machine_of(x.c, x.p.token_id)
    if not machine or machine not in ext_commands.machines_running(x.c, ext):
        raise ApiError(403, "forbidden", f"as_extension: {machine or 'this node'} isn't running {ext}")
    return ext


def CreatePost(req: posts_service_pb2.CreatePostRequest, x: Call) -> posts_service_pb2.CreatePostResponse:
    """Its words and files as /v1 posts them (its words run as a command, as on every surface), and its blocks as rows,
    its decision, needs and promise (extras) in the same transaction."""
    ext = node_post(req, x)
    text, attachments = blockrows.check(x, req.blocks)
    if ext and text.lstrip().startswith("/"):
        raise ApiError(422, "invalid_request", "an extension's post is words, never a slash command")
    then = extras(x, req)
    body = checked(NewPost, text=text, files=[f"file_{a}" for a, _ in attachments],
                   in_thread=req.in_thread.id if req.HasField("in_thread") else None,
                   reply_to=req.reply_to.id if req.HasField("reply_to") else None,
                   also_in_channel=req.also_in_channel, item=item_key(req.task) if req.HasField("task") else None)
    # in a channel, or in a post's thread (the channel that post is in)
    where = req.channel.id if req.HasField("channel") else \
        v1_conv.post_row(x.c, x.w, x.p, req.in_thread.id)["channel_id"]
    author = robots.extension_robot(x.c, x.w.id, ext) if ext else None   # its own robot (EXT-83)
    if ext:
        robots.face(x.c, getattr(x.ctx, "storage", None), x.w.id, ext)    # with its face (EXT-85)
    q = v1_conv.post_in(where, body, x.request, req.request_id if req.HasField("request_id") else None,
                        x.w, x.p, x.c, x.ctx, attachments=attachments, rows=list(req.blocks), then=then, author=author)
    refused = q.pop("refused", None) if isinstance(q, dict) else None      # a command that didn't run (MB-718)
    q = PostOut.model_validate(q) if isinstance(q, dict) else q
    [post], _ = posts_pb(x.c, [q])
    out = posts_service_pb2.CreatePostResponse(post=post, linked=convert.linked(x, post))
    if refused:
        out.refused = refused
    return out


def ListPosts(req: posts_service_pb2.ListPostsRequest, x: Call) -> posts_service_pb2.ListPostsResponse:
    after = req.page.after if req.page.HasField("after") else None
    limit = req.page.limit if req.page.HasField("limit") else 50
    if not 1 <= limit <= 200:
        raise ApiError(422, "invalid_request", "page.limit: 1 to 200")
    if req.WhichOneof("where") == "task":
        if req.HasField("order"):
            raise ApiError(422, "invalid_request", "a task's posts come newest first: order is a channel's or a "
                                                   "thread's")
        from ..server.v1.items import item_posts

        page = item_posts(item_key(req.task), after, limit, req.elsewhere, w=x.w, p=x.p, c=x.c, x=x.ctx)
        qs = [i.post for i in page.items]
    else:
        if req.elsewhere:
            raise ApiError(422, "invalid_request", "elsewhere: a task's posts, not a channel's")
        order = "newest" if req.order == posts_service_pb2.ListPostsRequest.ORDER_NEWEST else "oldest"
        if req.WhichOneof("where") == "in_thread":
            page = v1_conv.list_replies(req.in_thread.id, after, limit, order, w=x.w, p=x.p, c=x.c, x=x.ctx)
        else:
            page = v1_conv.list_posts(req.channel.id, after, limit, order, w=x.w, p=x.p, c=x.c, x=x.ctx)
        qs = page.items
    posts, activity = posts_pb(x.c, qs)
    out = posts_service_pb2.ListPostsResponse(posts=posts, activity=activity)
    out.linked.CopyFrom(convert.linked(x, out))
    if page.next:
        out.page.next = page.next
    return out


def GetPost(req: posts_service_pb2.GetPostRequest, x: Call) -> posts_service_pb2.GetPostResponse:
    q = v1_conv.get_post(req.post.id, w=x.w, p=x.p, c=x.c, x=x.ctx).post
    [post], [activity] = posts_pb(x.c, [q])
    return posts_service_pb2.GetPostResponse(post=post, activity=activity, linked=convert.linked(x, post, activity))


def DeletePost(req: posts_service_pb2.DeletePostRequest, x: Call) -> posts_service_pb2.DeletePostResponse:
    v1_conv.delete_post(req.post.id, w=x.w, p=x.p, c=x.c, x=x.ctx)
    return posts_service_pb2.DeletePostResponse()


# ---------------------------------------------------------------- a post's tasks, after it's written (MB-535)


def task_of(x: Call, task) -> int:
    """A TaskRef as the item it names (an old ref too: MB-625), in this workspace; 404 in a sentence if none."""
    try:
        return projects.task_id(x.c, x.w.id, item_key(task))
    except projects.ProjectError as e:
        raise ApiError(404, "not_found", str(e)) from None


def relinked(x: Call, post: str, task, change):
    """A post you can see (404 before anything else) and the task a TaskRef names, `change(row, item)` in one
    transaction, then the post read back with the summaries of what it links."""
    v1_conv.post_row(x.c, x.w, x.p, post)
    item = task_of(x, task)
    with core_db.transaction(x.c):
        change(v1_conv.post_row(x.c, x.w, x.p, post), item)
    q = v1_conv.get_post(post, w=x.w, p=x.p, c=x.c, x=x.ctx).post
    [out], _ = posts_pb(x.c, [q])
    return out, convert.linked(x, out)


def LinkPost(req: posts_service_pb2.LinkPostRequest, x: Call) -> posts_service_pb2.LinkPostResponse:
    post, linked = relinked(x, req.post.id, req.task,
                            lambda row, item: post_tasks.link(x.c, x.p, x.w.id, row, item, own=req.own))
    return posts_service_pb2.LinkPostResponse(post=post, linked=linked)


def UnlinkPost(req: posts_service_pb2.UnlinkPostRequest, x: Call) -> posts_service_pb2.UnlinkPostResponse:
    post, linked = relinked(x, req.post.id, req.task,
                            lambda row, item: post_tasks.unlink(x.c, x.p, x.w.id, row, item))
    return posts_service_pb2.UnlinkPostResponse(post=post, linked=linked)


def SuggestTasks(req: posts_service_pb2.SuggestTasksRequest, x: Call) -> posts_service_pb2.SuggestTasksResponse:
    row = v1_conv.post_row(x.c, x.w, x.p, req.post.id)
    found = post_tasks.suggest(x.c, x.w.id, row, req.limit if req.HasField("limit") else 6,
                               getattr(x.ctx, "search_service", None))
    out = posts_service_pb2.SuggestTasksResponse(suggestions=[
        posts_service_pb2.TaskSuggestion(task=refs_pb2.TaskRef(id=f"task_{s['item_id']}"), score=s["score"],
                                         why=s["why"]) for s in found])
    out.linked.CopyFrom(convert.linked(x, out))
    return out


# ---------------------------------------------------------------- a post's blocks, one at a time


def changed(x: Call, post: str, edit):
    """A post's blocks after one change, `edit(tree)` on them as JSON: read and saved in one transaction
    (blockrows.change), then the post read back."""
    blockrows.change(x, post, lambda blocks: blockrows.as_blocks(edit(blockrows.as_dicts(blocks))))
    q = v1_conv.get_post(post, w=x.w, p=x.p, c=x.c, x=x.ctx).post
    [out], _ = posts_pb(x.c, [q])
    return out, convert.linked(x, out)


def CreateBlock(req: posts_service_pb2.CreateBlockRequest, x: Call) -> posts_service_pb2.CreateBlockResponse:
    """A new block after another (in the same list: a stack's children, a post's own), or first in the post."""
    if req.block.id:
        raise ApiError(422, "invalid_request", "block.id: a new block's id is core's: leave it out")

    def edit(tree):
        where, at = blockrows.place(tree, req.after.id, "block to put it after") if req.HasField("after") else (tree, -1)
        where.insert(at + 1, blockrows.as_dicts([req.block])[0])
        return tree

    post, linked = changed(x, req.post.id, edit)
    return posts_service_pb2.CreateBlockResponse(post=post, linked=linked)


def UpdateBlock(req: posts_service_pb2.UpdateBlockRequest, x: Call) -> posts_service_pb2.UpdateBlockResponse:
    """A block replaced, its id saying which: its children sent with their ids keep them, and a layout sent with no
    children keeps the ones it has (cairn, 5918 [19877])."""
    if not req.block.id:
        raise ApiError(422, "invalid_request", "block.id: which block: its id")

    def edit(tree):
        where, at = blockrows.place(tree, req.block.id)
        where[at] = blockrows.kept_children(where[at], blockrows.as_dicts([req.block])[0])
        return tree

    post, linked = changed(x, req.post.id, edit)
    return posts_service_pb2.UpdateBlockResponse(post=post, linked=linked)


def DeleteBlock(req: posts_service_pb2.DeleteBlockRequest, x: Call) -> posts_service_pb2.DeleteBlockResponse:
    def edit(tree):
        where, at = blockrows.place(tree, req.block.id)
        del where[at]
        if not tree:
            raise ApiError(422, "invalid_request", "block: it's the post's last: delete the post instead")
        return tree

    post, linked = changed(x, req.post.id, edit)
    return posts_service_pb2.DeleteBlockResponse(post=post, linked=linked)


def MoveBlock(req: posts_service_pb2.MoveBlockRequest, x: Call) -> posts_service_pb2.MoveBlockResponse:
    """A block put after another (into that one's list), or first among its own."""
    def edit(tree):
        where, at = blockrows.place(tree, req.block.id)
        moving = where.pop(at)
        if req.HasField("after"):
            if req.after.id == req.block.id or blockrows.find([moving], req.after.id) is not None:
                raise ApiError(422, "invalid_request", "after: a block can't go after itself or inside itself")
            where, at = blockrows.place(tree, req.after.id, "block to put it after")
            where.insert(at + 1, moving)
        else:
            where.insert(0, moving)
        return tree

    post, linked = changed(x, req.post.id, edit)
    return posts_service_pb2.MoveBlockResponse(post=post, linked=linked)


IMPLS = {**{f"PostService.{fn.__name__}": fn for fn in (CreatePost, ListPosts, GetPost, DeletePost, LinkPost,
                                                         UnlinkPost, SuggestTasks)},
         **{f"BlockService.{fn.__name__}": fn for fn in (CreateBlock, UpdateBlock, DeleteBlock, MoveBlock)}}
