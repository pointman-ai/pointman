"""posts_service.proto's PostService and BlockService in core (TYPES-4, TYPES-5, TYPES-13): each call is today's /v1
route underneath, answered as the .proto's messages, with what's around each post (PostActivity) and the summaries of
what they link (Linked). A post made here keeps its blocks as rows (blockrows.py), each with core's id; one made
through /v1 reads as its words in one text block, with a placeholder id, and an Empty block saying what else it has.

The calls agents get as MCP tools are this module's (typed/mcp.py registers IMPLS); PostService's others (UpdatePost,
SearchPosts, PinPost, UnpinPost) are implemented beside the rest of their areas, so their tools come with step 4."""

from __future__ import annotations

from pointman.v1 import blocks_pb2, conversations_pb2, ids_pb2, posts_service_pb2

from ..server import board, decisions, thread_status
from ..server import db as core_db
from ..server.v1 import conversations as v1_conv
from ..server.v1.common import ApiError
from ..server.v1.models import NewPost, PostOut
from .v1bits import checked
from . import blockrows, convert
from .convert import stamp  # noqa: F401  (posts.stamp, as step 1 had it)
from .routes import Call


def text_block(post_id: str) -> ids_pb2.BlockId:
    """A /v1 post's words' block: a placeholder id, until the switch moves its blocks into rows (types.md)."""
    return blockrows.placeholder(convert.number(post_id), 1)


def post_pb(q, about: dict[int, ids_pb2.ObjectId] | None = None, rows: list | None = None) -> conversations_pb2.Post:
    """Today's PostOut as a Post: its ids, author, times, what it's about, and its blocks: its `rows`, or for a post
    made through /v1, its words as one text block."""
    out = conversations_pb2.Post(id=ids_pb2.PostId(value=q.id), thread=ids_pb2.ThreadId(value=q.thread),
                                 author=ids_pb2.MemberId(value=q.author.id), created_at=stamp(q.created_at))
    if q.edited_at:
        out.edited_at.CopyFrom(stamp(q.edited_at))
    if getattr(q, "reply_to", None):
        out.reply_to.value = q.reply_to
    if getattr(q, "side_of", None):
        out.side_of.value = q.side_of
    out.also_in_thread = bool(getattr(q, "also_in_thread", False))
    if q.machine:
        out.machine.value = q.machine
    for i in q.items if about else []:   # its own item first, then those its words name (MB-618)
        if convert.number(i.id) in about:
            out.about.append(about[convert.number(i.id)])
    if rows is not None:
        out.blocks.extend(rows)
        return out
    number = convert.number(q.id)
    if q.text:   # its words and files; the ids are placeholders until the switch moves its blocks into rows (types.md)
        out.blocks.append(blocks_pb2.Block(id=text_block(q.id), text=blocks_pb2.Text(markdown=q.text)))
    if q.files:
        out.blocks.append(blocks_pb2.Block(id=blockrows.placeholder(number, 2), files=blocks_pb2.Files(
            files=[blocks_pb2.Files.FileRef(file=ids_pb2.FileId(value=f.id)) for f in q.files])))
    left = [k for k, here in (("blocks", q.blocks), ("a chart", q.chart), ("a decision", q.decision),
                              ("a secret request", q.secret_request), ("an extension's answer", q.extension)) if here]
    if left:     # what /v1 has of it and the switch brings: said, not dropped silently
        out.blocks.append(blocks_pb2.Block(id=blockrows.placeholder(number, 99), empty=blocks_pb2.Empty(
            title="Not shown here yet", note=f"This post also has {', '.join(left)}, read through /v1 until the switch.")))
    return out


def posts_pb(c, qs) -> tuple[list, list]:
    """/v1's posts as Posts, and what's around each (PostActivity), in three lookups however many."""
    about = convert.items(c, convert.items_of(qs))
    by_handle = convert.members_by_handle(c, convert.handles_of(qs))
    rows = blockrows.read(c, [convert.number(q.id) for q in qs])
    posts = [post_pb(q, about, rows.get(convert.number(q.id))) for q in qs]
    activity = [convert.activity_pb(q, by_handle, about, None if convert.number(q.id) in rows else
                                    text_block(q.id) if q.text else None) for q in qs]
    for q, post, a in zip(qs, posts, activity):
        if convert.number(q.id) in rows:
            placed(post, a)
            if q.decision:   # its Ask block as the decision is now: its row keeps only the choice
                live = ask_pb(c, q.decision)
                for b, _ in blockrows.walk(post.blocks):
                    if b.WhichOneof("family") == "ask":
                        b.ask.CopyFrom(live)
    return posts, activity


ASK = {"open": blocks_pb2.Ask.STATE_OPEN, "answered": blocks_pb2.Ask.STATE_ANSWERED,
       "settled": blocks_pb2.Ask.STATE_SETTLED}


def ask_pb(c, d) -> blocks_pb2.Ask:
    """/v1's DecisionOut as an Ask block's: its options, state, who asked and decides, and the answer."""
    by_handle = convert.members_by_handle(c, [d.asker, *([d.answer.by] if d.answer else [])])
    out = blocks_pb2.Ask(state=ASK.get(d.status, blocks_pb2.Ask.STATE_UNSPECIFIED),
                         decides=[ids_pb2.MemberId(value=m) for m in d.for_],
                         choice=blocks_pb2.Ask.Choice(options=d.options, **({"pick": d.pick} if d.pick else {})))
    if d.asker.lstrip("@").lower() in by_handle:
        out.asker.CopyFrom(convert.member(by_handle[d.asker.lstrip("@").lower()]))
    if d.answer:
        a = out.answer
        a.text = d.answer.text
        if d.answer.at:
            a.at.CopyFrom(stamp(d.answer.at))
        if d.answer.by.lower() in by_handle:
            a.by.CopyFrom(convert.member(by_handle[d.answer.by.lower()]))
        if d.answer.choice is not None:
            a.choice = d.answer.choice
        if d.answer.post:
            a.post.value = d.answer.post
    return out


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
                ref.block.CopyFrom(block)
                ref.start, ref.end = ref.start - start, ref.end - start
                break


def item_key(task) -> str:
    """A TaskRef as /v1 takes an item: its ref, or today's item_412 for task_412 (ids get their prefixes at the
    switch)."""
    return task.ref if task.WhichOneof("kind") == "ref" else "item_" + task.id.value.split("_", 1)[1]


def handle_of(x: Call, ref, field: str) -> str:
    """A MemberRef as today's tools take a member: its handle (an id's member's)."""
    kind = ref.WhichOneof("kind")
    if kind == "handle":
        return ref.handle.lstrip("@").lower()
    row = x.c.execute("SELECT handle FROM members WHERE id = ?", (convert.number(ref.id.value),)).fetchone() \
        if kind == "id" else None
    if row is None:
        raise ApiError(422, "invalid_request", f"{field}: {ref.id.value} isn't anyone here" if kind
                       else f"{field}: each is a handle or an id")
    return row["handle"]


def expect_words(d) -> str:
    """A Duration as post_message's `expect` says it, in whole hours and minutes (1h30m), as thread_status keeps it."""
    hours, minutes = divmod(d.seconds // 60, 60)
    return (f"{hours}h" if hours else "") + (f"{minutes}m" if minutes else "")


def extras(x: Call, req):
    """What a post has beyond its words and files, as post_message takes it, checked before it's made: its decision
    (its Ask block's choice, blockrows.asked), whom it needs (people only), and when you'll report and whom you're
    waiting on. Returns `then(post id)`, which writes its blocks as rows and these in the post's own transaction."""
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

    def then(mid: int) -> None:
        if req.blocks:
            blockrows.write(x.c, mid, req.blocks)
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


def CreatePost(req: posts_service_pb2.CreatePostRequest, x: Call) -> posts_service_pb2.CreatePostResponse:
    """Its words and files as /v1 posts them (its words run as a command, as on every surface), and its blocks as rows,
    its decision, needs and promise (extras) in the same transaction."""
    text, attachments = blockrows.check(x, req.blocks)
    then = extras(x, req)
    body = checked(NewPost, text=text, files=[f"file_{a}" for a, _ in attachments],
                   reply_to=req.reply_to.value if req.HasField("reply_to") else None,
                   side_of=req.side_of.value if req.HasField("side_of") else None, side=req.side,
                   also_in_thread=req.also_in_thread, item=item_key(req.task) if req.HasField("task") else None)
    q = v1_conv.post_reply(req.thread.value, body, x.request, req.request_id if req.HasField("request_id") else None,
                           x.w, x.p, x.c, x.ctx, attachments=attachments, then=then)
    q = PostOut.model_validate(q) if isinstance(q, dict) else q
    [post], _ = posts_pb(x.c, [q])
    return posts_service_pb2.CreatePostResponse(post=post, linked=convert.linked(x, post))


def ListPosts(req: posts_service_pb2.ListPostsRequest, x: Call) -> posts_service_pb2.ListPostsResponse:
    after = req.page.after if req.page.HasField("after") else None
    limit = req.page.limit if req.page.HasField("limit") else 50
    if not 1 <= limit <= 200:
        raise ApiError(422, "invalid_request", "page.limit: 1 to 200")
    if req.WhichOneof("where") == "task":
        if req.HasField("order") or req.HasField("side_of"):
            raise ApiError(422, "invalid_request", "a task's posts come newest first, outside side threads: "
                                                   "order and side_of are a thread's")
        from ..server.v1.items import item_posts

        page = item_posts(item_key(req.task), after, limit, req.elsewhere, w=x.w, p=x.p, c=x.c, x=x.ctx)
        qs = [i.post for i in page.items]
    else:
        if req.elsewhere:
            raise ApiError(422, "invalid_request", "elsewhere: a task's posts, not a thread's")
        order = "newest" if req.order == posts_service_pb2.ListPostsRequest.ORDER_NEWEST else "oldest"
        page = v1_conv.list_posts(req.thread.value, after, limit, order,
                                  req.side_of.value if req.HasField("side_of") else None,
                                  w=x.w, p=x.p, c=x.c, x=x.ctx)
        qs = page.items
    posts, activity = posts_pb(x.c, qs)
    out = posts_service_pb2.ListPostsResponse(posts=posts, activity=activity)
    out.linked.CopyFrom(convert.linked(x, out))
    if page.next:
        out.page.next = page.next
    return out


def GetPost(req: posts_service_pb2.GetPostRequest, x: Call) -> posts_service_pb2.GetPostResponse:
    q = v1_conv.get_post(req.post.value, w=x.w, p=x.p, c=x.c, x=x.ctx).post
    [post], [activity] = posts_pb(x.c, [q])
    return posts_service_pb2.GetPostResponse(post=post, activity=activity, linked=convert.linked(x, post, activity))


def DeletePost(req: posts_service_pb2.DeletePostRequest, x: Call) -> posts_service_pb2.DeletePostResponse:
    v1_conv.delete_post(req.post.value, w=x.w, p=x.p, c=x.c)
    return posts_service_pb2.DeletePostResponse()


# ---------------------------------------------------------------- a post's blocks, one at a time


def changed(x: Call, post: str, edit):
    """A post's blocks after one change, `edit(tree)` on them as JSON: read and saved in one transaction
    (blockrows.change), then the post read back."""
    blockrows.change(x, post, lambda blocks, _: blockrows.as_blocks(edit(blockrows.as_dicts(blocks))))
    q = v1_conv.get_post(post, w=x.w, p=x.p, c=x.c, x=x.ctx).post
    [out], _ = posts_pb(x.c, [q])
    return out, convert.linked(x, out)


def CreateBlock(req: posts_service_pb2.CreateBlockRequest, x: Call) -> posts_service_pb2.CreateBlockResponse:
    """A new block after another (in the same list: a stack's children, a post's own), or first in the post."""
    if req.block.HasField("id"):
        raise ApiError(422, "invalid_request", "block.id: a new block's id is core's: leave it out")

    def edit(tree):
        where, at = blockrows.place(tree, req.after.value, "block to put it after") if req.HasField("after") else (tree, -1)
        where.insert(at + 1, blockrows.as_dicts([req.block])[0])
        return tree

    post, linked = changed(x, req.post.value, edit)
    return posts_service_pb2.CreateBlockResponse(post=post, linked=linked)


def UpdateBlock(req: posts_service_pb2.UpdateBlockRequest, x: Call) -> posts_service_pb2.UpdateBlockResponse:
    """A block replaced, its id saying which: its children sent with their ids keep them, and a layout sent with no
    children keeps the ones it has (cairn, 5918 [19877])."""
    if not req.block.HasField("id"):
        raise ApiError(422, "invalid_request", "block.id: which block: its id")

    def edit(tree):
        where, at = blockrows.place(tree, req.block.id.value)
        where[at] = blockrows.kept_children(where[at], blockrows.as_dicts([req.block])[0])
        return tree

    post, linked = changed(x, req.post.value, edit)
    return posts_service_pb2.UpdateBlockResponse(post=post, linked=linked)


def DeleteBlock(req: posts_service_pb2.DeleteBlockRequest, x: Call) -> posts_service_pb2.DeleteBlockResponse:
    def edit(tree):
        where, at = blockrows.place(tree, req.block.value)
        del where[at]
        if not tree:
            raise ApiError(422, "invalid_request", "block: it's the post's last: delete the post instead")
        return tree

    post, linked = changed(x, req.post.value, edit)
    return posts_service_pb2.DeleteBlockResponse(post=post, linked=linked)


def MoveBlock(req: posts_service_pb2.MoveBlockRequest, x: Call) -> posts_service_pb2.MoveBlockResponse:
    """A block put after another (into that one's list), or first among its own."""
    def edit(tree):
        where, at = blockrows.place(tree, req.block.value)
        moving = where.pop(at)
        if req.HasField("after"):
            if req.after.value == req.block.value or blockrows.find([moving], req.after.value) is not None:
                raise ApiError(422, "invalid_request", "after: a block can't go after itself or inside itself")
            where, at = blockrows.place(tree, req.after.value, "block to put it after")
            where.insert(at + 1, moving)
        else:
            where.insert(0, moving)
        return tree

    post, linked = changed(x, req.post.value, edit)
    return posts_service_pb2.MoveBlockResponse(post=post, linked=linked)


IMPLS = {**{f"PostService.{fn.__name__}": fn for fn in (CreatePost, ListPosts, GetPost, DeletePost)},
         **{f"BlockService.{fn.__name__}": fn for fn in (CreateBlock, UpdateBlock, DeleteBlock, MoveBlock)}}
