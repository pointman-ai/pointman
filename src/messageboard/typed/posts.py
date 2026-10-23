"""posts_service.proto's PostService in core (TYPES-4, TYPES-5): each call is today's /v1 route underneath, answered as
the .proto's messages, with what's around each post (PostActivity) and the summaries of what they link (Linked). A
post's blocks: its words are its text block; the other block families come with TYPES-13, so a create that sends one
is refused for now (422), and a post read back says what it holds beyond its words in an Empty block.

The calls agents get as MCP tools are this module's (typed/mcp.py registers IMPLS); PostService's others (UpdatePost,
SearchPosts, PinPost, UnpinPost) are implemented beside the rest of their areas, so their tools come with step 4."""

from __future__ import annotations

from pointman.v1 import blocks_pb2, conversations_pb2, ids_pb2, posts_service_pb2

from ..server.v1 import conversations as v1_conv
from ..server.v1.common import ApiError
from ..server.v1.models import NewPost, PostOut
from . import convert
from .convert import stamp  # noqa: F401  (posts.stamp, as step 1 had it)
from .routes import Call


def text_block(post_id: str) -> ids_pb2.BlockId:
    """A post's words' block: a placeholder id until TYPES-13 keeps blocks with their own sequence (types.md)."""
    return ids_pb2.BlockId(value=f"block_{convert.number(post_id) * 100 + 1}")


def post_pb(q, about: dict[int, ids_pb2.ObjectId] | None = None) -> conversations_pb2.Post:
    """Today's PostOut as a Post: its ids, author, times, what it's about, and its words as one text block."""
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
    number = convert.number(q.id)
    if q.text:   # its words; the id is a placeholder until TYPES-13 keeps blocks with their own sequence (types.md)
        out.blocks.append(blocks_pb2.Block(id=text_block(q.id), text=blocks_pb2.Text(markdown=q.text)))
    left = [k for k, here in (("blocks", q.blocks), ("a chart", q.chart), ("a decision", q.decision),
                              ("files", q.files), ("a secret request", q.secret_request), ("an extension's answer", q.extension))
            if here]
    if left:     # what /v1 has of it and TYPES-13 brings: said, not dropped silently
        out.blocks.append(blocks_pb2.Block(id=ids_pb2.BlockId(value=f"block_{number * 100 + 99}"), empty=blocks_pb2.Empty(
            title="Not shown here yet", note=f"This post also has {', '.join(left)}, read through /v1 until TYPES-13.")))
    return out


def posts_pb(c, qs) -> tuple[list, list]:
    """/v1's posts as Posts, and what's around each (PostActivity), in two lookups however many."""
    about = convert.items(c, convert.items_of(qs))
    by_handle = convert.members_by_handle(c, convert.handles_of(qs))
    return ([post_pb(q, about) for q in qs],
            [convert.activity_pb(q, by_handle, about, text_block(q.id) if q.text else None) for q in qs])


def words(blocks) -> str:
    """A new post's text from its blocks: each text block's words, in order. Other families come with TYPES-13."""
    out = []
    for i, b in enumerate(blocks):
        family = b.WhichOneof("family")
        if family != "text":
            raise ApiError(422, "invalid_request", f"blocks[{i}]: only text blocks for now, not {family} (TYPES-13)")
        out.append(b.text.markdown)
    return "\n\n".join(out)


def item_key(task) -> str:
    """A TaskRef as /v1 takes an item: its ref, or today's item_412 for task_412 (ids get their prefixes at the
    switch)."""
    return task.ref if task.WhichOneof("kind") == "ref" else "item_" + task.id.value.split("_", 1)[1]


def CreatePost(req: posts_service_pb2.CreatePostRequest, x: Call) -> posts_service_pb2.CreatePostResponse:
    body = NewPost(text=words(req.blocks), reply_to=req.reply_to.value if req.HasField("reply_to") else None,
                   side_of=req.side_of.value if req.HasField("side_of") else None, side=req.side,
                   also_in_thread=req.also_in_thread)
    if req.HasField("task"):
        body.item = item_key(req.task)
    q = v1_conv.reply(req.thread.value, body, x.request, req.request_id if req.HasField("request_id") else None,
                      w=x.w, p=x.p, c=x.c, x=x.ctx)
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


IMPLS = {f"PostService.{fn.__name__}": fn for fn in (CreatePost, ListPosts, GetPost, DeletePost)}
