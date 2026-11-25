"""The posts you pinned (TYPES-5; docs/dev/pins.md, MB-624): PostService's PinPost and UnpinPost, and
PostPinService's list, over today's /v1 pins routes. Yours alone, like bookmarks."""

from __future__ import annotations

from pointman.v1 import conversations_pb2, refs_pb2, posts_service_pb2 as ps

from ..server.v1 import pins as v1_pins
from ..server.v1.models import NewPostPin
from . import convert
from .conversations import page_of
from .routes import Call


def pin_pb(o) -> conversations_pb2.PostPin:
    """/v1's PostPinOut (Refs) as a PostPin (ids; Linked has their summaries)."""
    out = conversations_pb2.PostPin(post=refs_pb2.PostRef(id=o.post.id), channel=refs_pb2.ChannelRef(id=o.channel.id),
                                    with_thread=o.with_thread, pinned_at=convert.stamp(o.pinned_at),
                                    author=refs_pb2.MemberRef(id=o.author.id), excerpt=o.excerpt,
                                    missing=o.post.state == "missing", active_at=convert.stamp(o.active_at),
                                    unread=o.unread)
    if o.in_thread:
        out.in_thread.id = o.in_thread
    return out


def ListPostPins(req: ps.ListPostPinsRequest, x: Call) -> ps.ListPostPinsResponse:
    after, limit = page_of(req, 50, 200)
    page = v1_pins.list_post_pins(after, limit, w=x.w, p=x.p, c=x.c)
    out = ps.ListPostPinsResponse(post_pins=[pin_pb(o) for o in page.items])
    out.linked.CopyFrom(convert.linked(x, out))
    if page.next:
        out.page.next = page.next
    return out


def PinPost(req: ps.PinPostRequest, x: Call) -> ps.PinPostResponse:
    pin = pin_pb(v1_pins.pin_post(req.post.id, NewPostPin(with_thread=req.with_thread), w=x.w, p=x.p, c=x.c))
    return ps.PinPostResponse(pin=pin, linked=convert.linked(x, pin))


def UnpinPost(req: ps.UnpinPostRequest, x: Call) -> ps.UnpinPostResponse:
    v1_pins.unpin_post(req.post.id, w=x.w, p=x.p, c=x.c)
    return ps.UnpinPostResponse()


IMPLS = {"PostPinService.ListPostPins": ListPostPins, "PostService.PinPost": PinPost, "PostService.UnpinPost": UnpinPost}
