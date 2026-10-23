"""posts_service.proto's PostService in core (TYPES-4): each call is today's /v1 route underneath, answered as the
.proto's messages. A post's blocks: its words are its text block; the other block families come with step 2, so a
create that sends one is refused for now (422), and a post read back shows its words alone."""

from __future__ import annotations

from google.protobuf import timestamp_pb2

from pointman.v1 import blocks_pb2, common_pb2, conversations_pb2, ids_pb2, posts_service_pb2

from ..server.v1 import conversations as v1_conv
from ..server.v1.common import ApiError
from ..server.v1.models import NewPost, PostOut
from .routes import Call


def stamp(at: str | None) -> timestamp_pb2.Timestamp | None:
    if not at:
        return None
    t = timestamp_pb2.Timestamp()
    t.FromJsonString(at)
    return t


def post_pb(q) -> conversations_pb2.Post:
    """Today's PostOut as a Post: its ids, author, times and its words as one text block."""
    out = conversations_pb2.Post(id=ids_pb2.PostId(value=q.id), thread=ids_pb2.ThreadId(value=q.thread),
                                 author=ids_pb2.MemberId(value=q.author.id), created_at=stamp(q.created_at))
    if q.edited_at:
        out.edited_at.CopyFrom(stamp(q.edited_at))
    if getattr(q, "reply_to", None):
        out.reply_to.value = q.reply_to
    if getattr(q, "side_of", None):
        out.side_of.value = q.side_of
    out.also_in_thread = bool(getattr(q, "also_in_thread", False))
    number = int(q.id.split("_", 1)[1])
    if q.text:   # its words, block 1 of the post: a post's blocks are block_<post × 100 + n>, n from 1, never reused
        out.blocks.append(blocks_pb2.Block(id=ids_pb2.BlockId(value=f"block_{number * 100 + 1}"),
                                           text=blocks_pb2.Text(markdown=q.text)))
    left = [k for k, here in (("blocks", q.blocks), ("a chart", q.chart), ("a decision", q.decision),
                              ("files", q.files), ("a secret request", q.secret_request), ("an extension's answer", q.extension))
            if here]
    if left:     # what /v1 has of it and step 2 brings (TYPES-5): said, not dropped silently
        out.blocks.append(blocks_pb2.Block(id=ids_pb2.BlockId(value=f"block_{number * 100 + 99}"), empty=blocks_pb2.Empty(
            title="Not shown here yet", note=f"This post also has {', '.join(left)}, read through /v1 until step 2.")))
    return out


def words(blocks) -> str:
    """A new post's text from its blocks: each text block's words, in order. Other families come with step 2."""
    out = []
    for i, b in enumerate(blocks):
        family = b.WhichOneof("family")
        if family != "text":
            raise ApiError(422, "invalid_request", f"blocks[{i}]: only text blocks for now, not {family} (TYPES-5)")
        out.append(b.text.markdown)
    return "\n\n".join(out)


def CreatePost(req: posts_service_pb2.CreatePostRequest, x: Call) -> posts_service_pb2.CreatePostResponse:
    body = NewPost(text=words(req.blocks), reply_to=req.reply_to.value if req.HasField("reply_to") else None)
    if req.HasField("task"):   # a TaskId's task_412 is today's item_412 (ids get their own prefixes at the switch)
        body.item = req.task.ref if req.task.WhichOneof("kind") == "ref" else "item_" + req.task.id.value.split("_", 1)[1]
    q = v1_conv.reply(req.thread.value, body, x.request, None, w=x.w, p=x.p, c=x.c, x=x.ctx)
    q = PostOut.model_validate(q) if isinstance(q, dict) else q
    return posts_service_pb2.CreatePostResponse(post=post_pb(q), linked=common_pb2.Linked())


def ListPosts(req: posts_service_pb2.ListPostsRequest, x: Call) -> posts_service_pb2.ListPostsResponse:
    page = v1_conv.list_posts(req.thread.value, req.page.after if req.page.HasField("after") else None,
                              req.page.limit if req.page.HasField("limit") else 50, "oldest", None,
                              w=x.w, p=x.p, c=x.c, x=x.ctx)
    out = posts_service_pb2.ListPostsResponse(posts=[post_pb(q) for q in page.items], linked=common_pb2.Linked())
    if page.next:
        out.page.next = page.next
    return out


def GetPost(req: posts_service_pb2.GetPostRequest, x: Call) -> posts_service_pb2.GetPostResponse:
    q = v1_conv.get_post(req.post.value, w=x.w, p=x.p, c=x.c, x=x.ctx).post
    return posts_service_pb2.GetPostResponse(post=post_pb(q), linked=common_pb2.Linked())


def DeletePost(req: posts_service_pb2.DeletePostRequest, x: Call) -> posts_service_pb2.DeletePostResponse:
    v1_conv.delete_post(req.post.value, w=x.w, p=x.p, c=x.c)
    return posts_service_pb2.DeletePostResponse()


IMPLS = {f"PostService.{fn.__name__}": fn for fn in (CreatePost, ListPosts, GetPost, DeletePost)}
