"""attention_service.proto's calls in core (TYPES-5): your inbox, Needs you and its records, unread mentions, read
states, the threads you follow, and the visits the apps log. Each is today's /v1 route underneath, answered as
the .proto's messages, with the summaries of what they link beside them (common.proto's Linked, from convert.linked)."""

from __future__ import annotations

import json
import time

import anyio

from pointman.v1 import attention_pb2, refs_pb2
from pointman.v1 import attention_service_pb2 as svc

from ..server import alerts, board, decisions, needs, terminals
from ..server import db as core_db
from ..server.v1 import conversations as v1_conv
from ..server.v1 import engage as v1_engage
from ..server.v1 import needs as v1_needs
from ..server.v1.common import ApiError, encode
from ..server.v1.models import EngagementClose, EngagementOpen, InboxSeen, NeedDone, NeedSeen, ReadThrough
from . import convert
from .convert import stamp
from .doors import snake
from .posts import handle_of, posts_pb
from .routes import Call


def enum(cls, word: str | None) -> int:
    """Today's word (`not_in_catalogue`) as the enum's value (NEED_STATE_NOT_IN_CATALOGUE); unset or unknown: 0."""
    if not word:
        return 0
    value = cls.DESCRIPTOR.values_by_name.get(f"{snake(cls.DESCRIPTOR.name).upper()}_{word.upper()}")
    return value.number if value is not None else 0


def word(cls, value: int) -> str:
    """An enum's value as today's word: SOURCE_SEARCH is search."""
    return cls.Name(value).removeprefix(snake(cls.DESCRIPTOR.name).upper() + "_").lower()


def page(req, default: int = 50, most: int = 200) -> tuple[str | None, int]:
    """A list's page as /v1 takes it: `after`, and a limit of 1 to `most` (`default` unless given)."""
    limit = req.page.limit if req.page.HasField("limit") else default
    if not 1 <= limit <= most:
        raise ApiError(422, "invalid_request", f"page.limit: 1 to {most}")
    return (req.page.after if req.page.HasField("after") else None), limit


def with_linked(x: Call, out):
    """A response with the summaries of everything it links, once each, as the reader may see them (convert.linked)."""
    out.linked.CopyFrom(convert.linked(x, out))
    return out


# ---------------------------------------------------------------- the inbox and mentions


def inbox_why(why: str) -> int:
    """board.inbox's rule as InboxItem.Why: its `thread` (a reply in a thread you follow, as wake headings word it)
    is WHY_FOLLOW."""
    return enum(attention_pb2.InboxItem.Why, "follow" if why == "thread" else why)


def ListInbox(req: svc.ListInboxRequest, x: Call) -> svc.ListInboxResponse:
    after, limit = page(req)
    got = v1_conv.list_inbox(after, limit, req.since.ToJsonString() if req.HasField("since") else None,
                             w=x.w, p=x.p, c=x.c, x=x.ctx)
    posts, activity = posts_pb(x.c, [i.post for i in got.items])   # each post as ListPosts has it, what's around it beside
    out = svc.ListInboxResponse(unread=got.unread, activity=activity)
    for i, post in zip(got.items, posts):
        out.items.append(attention_pb2.InboxItem(post=post, why=inbox_why(i.why),
                                                 unread=i.unread, alert=i.alert))
    if got.next:
        out.page.next = got.next
    return with_linked(x, out)


# Waits held in one reply (MB-896): on 7 Nov shipwright's reply held 2,287 take_inbox waits, which its client ran one
# after another, about a day of waiting. All that time its hooks said it was working, so nothing woke it, and its
# waits took its mentions without it reading them. Its queued calls started 0.34 to 0.48 s after the last one ended,
# a few up to 1.72 s; a model asking again takes 1.04 s or more (median 2.1 s; cairn, thread 42219 [42259]). So over
# MCP, a wait that starts within QUEUED_GAP of the caller's last empty one ending answers at once, saying why, and once
# one is caught, so does each next one starting within STREAK_GAP: the rest of such a reply drains at the client's
# pace (about 0.4 s a call, 15 minutes for 2,287), not a day. A person's or a script's takes (the CLI, /v1) wait as
# asked. Kept per process: core runs as one.
QUEUED_GAP = 0.5                          # seconds
STREAK_GAP = 2.0                          # seconds, once caught
_empty_waits: dict[int, tuple[float, bool]] = {}   # member id: when its last wait over MCP ended with nothing
                                                   # (monotonic), and whether that one was queued
QUEUED = ("This take_inbox wait started as soon as your last one ended, so your reply holds more than one wait. "
          "Nothing new, so it answered at once. Wait in one call at a time, or end your turn: a post for you wakes "
          "you.")


def over_mcp(x: Call) -> bool:
    """An agent's tool call (typed/mcp.py gives the /mcp request's own scope), not an app's, the CLI's or a script's."""
    return str(x.request.scope.get("path", "")).startswith("/mcp")


async def TakeInbox(req: svc.TakeInboxRequest, x: Call) -> svc.TakeInboxResponse:
    """What's past your inbox's place (board.inbox, an agent's with what wakes it), oldest first,
    then the place moved past it. With `wait` and nothing new,
    a wait first: woken by core's change feed, the database polled without one. Over MCP, a wait queued behind the
    last one in the same reply doesn't wait (QUEUED_GAP, STREAK_GAP)."""
    limit = req.limit if req.HasField("limit") else 20
    wakes = x.p.kind == "agent"      # an agent's inbox is what wakes it (board.WAKE_RULES)
    changes = getattr(x.ctx, "changes", None)
    wait = req.wait.ToTimedelta().total_seconds() if req.HasField("wait") else 0
    watched = wait > 0 and over_mcp(x)
    last = _empty_waits.get(x.p.member_id) if watched else None
    queued = last is not None and time.monotonic() - last[0] < (STREAK_GAP if last[1] else QUEUED_GAP)
    deadline = time.monotonic() + (0 if queued else wait)
    while True:
        seen = changes.inbox if changes else 0
        items = board.inbox(x.c, x.p.member_id, limit=limit, wakes=wakes)
        if wakes:
            items = board.before_held(x.c, items)   # a post its router may still pick it for waits, as for the waker
        left = deadline - time.monotonic()
        if items or left <= 0:
            break
        if changes and changes.closing:
            raise ApiError(503, "unavailable", "the board is restarting: take again in a few seconds")
        if changes:
            await changes.until(lambda: changes.inbox > seen, min(left, 5))
        else:
            await anyio.sleep(min(left, 2))
    if watched:
        if items:
            _empty_waits.pop(x.p.member_id, None)
        else:
            _empty_waits[x.p.member_id] = (time.monotonic(), queued)
            if queued:
                raise ApiError(429, "rate_limited", QUEUED)
    if items:
        with core_db.transaction(x.c):
            board.advance_inbox(x.c, x.p.member_id, items[-1][0]["id"])
    posts, _ = posts_pb(x.c, v1_conv.posts_out(x.c, x.ctx, x.p.member_id, [r for r, _ in items]))
    out = svc.TakeInboxResponse(unread=board.unread_inbox(x.c, x.p.member_id, wakes=wakes))
    for (_, why), post in zip(items, posts):
        out.items.append(attention_pb2.InboxItem(post=post, why=inbox_why(why), unread=True,
                                                 alert=alerts.post(why)))
    return with_linked(x, out)


def ListUnreadMentions(req: svc.ListUnreadMentionsRequest, x: Call) -> svc.ListUnreadMentionsResponse:
    after, limit = page(req)
    got = v1_conv.channel_mentions(req.channel.id, None, after, limit, w=x.w, p=x.p, c=x.c)
    out = svc.ListUnreadMentionsResponse()
    for m in got.items:
        u = out.unread_mentions.add(post=refs_pb2.PostRef(id=m.post), channel=refs_pb2.ChannelRef(id=req.channel.id))
        if m.in_thread:
            u.in_thread.id = m.in_thread
    if got.next:
        out.page.next = got.next
    return out


# ---------------------------------------------------------------- read states


def UpdateInboxReadState(req: svc.UpdateInboxReadStateRequest, x: Call) -> svc.UpdateInboxReadStateResponse:
    got = v1_conv.inbox_seen(InboxSeen(through=req.through.id), w=x.w, p=x.p, c=x.c)
    out = svc.UpdateInboxReadStateResponse(read_state=attention_pb2.InboxReadState(unread=got.unread))
    if cursor := board.member(x.c, x.p.member_id)["inbox_cursor"]:   # (it only moves on: an older post leaves it)
        out.read_state.through.id = encode("post", cursor)
    return out


def UpdateThreadReadState(req: svc.UpdateThreadReadStateRequest, x: Call) -> svc.UpdateThreadReadStateResponse:
    v1_conv.update_thread_read_state(req.post.id,
                                     ReadThrough(through=req.through.id if req.HasField("through") else None),
                                     w=x.w, p=x.p, c=x.c)
    return svc.UpdateThreadReadStateResponse()


def UpdateChannelReadState(req: svc.UpdateChannelReadStateRequest, x: Call) -> svc.UpdateChannelReadStateResponse:
    v1_conv.update_channel_read_state(req.channel.id,
                                      ReadThrough(through=req.read_through.id if req.HasField("read_through") else None),
                                      w=x.w, p=x.p, c=x.c, threads=req.threads)
    return svc.UpdateChannelReadStateResponse()


# ---------------------------------------------------------------- Needs you: posts and records


def ListNeedsYou(req: svc.ListNeedsYouRequest, x: Call) -> svc.ListNeedsYouResponse:
    got = v1_conv.list_needs_you(w=x.w, p=x.p, c=x.c, x=x.ctx)
    posts, activity = posts_pb(x.c, [i.post for i in got])   # each post as ListPosts has it, what's around it beside
    out = svc.ListNeedsYouResponse(activity=activity)
    for i, post in zip(got, posts):
        out.items.append(attention_pb2.NeedsYouItem(kind=enum(attention_pb2.NeedsYouItem.Kind, i.kind), post=post))
    return with_linked(x, out)


def ListAsked(req: svc.ListAskedRequest, x: Call) -> svc.ListAskedResponse:
    got = v1_conv.list_asked(w=x.w, p=x.p, c=x.c, x=x.ctx)
    posts, activity = posts_pb(x.c, [i.post for i in got])   # each post as ListPosts has it, what's around it beside
    out = svc.ListAskedResponse(activity=activity)
    for i, post in zip(got, posts):
        out.items.append(attention_pb2.AskedItem(kind=enum(attention_pb2.NeedsYouItem.Kind, i.kind), post=post))
    return with_linked(x, out)


def ClearNeedsYou(req: svc.ClearNeedsYouRequest, x: Call) -> svc.ClearNeedsYouResponse:
    reason = "dismissed" if req.reason == svc.ClearNeedsYouRequest.REASON_DISMISSED else "complete"
    v1_conv.done_needs_you(req.post.id, NeedDone(reason=reason), w=x.w, p=x.p, c=x.c)
    return svc.ClearNeedsYouResponse()


def record_pb(r, agents: dict[str, str]) -> attention_pb2.NeedRecord:
    """Today's NeedRecordOut as a NeedRecord; `agents` has the ids of the agents records name, by handle."""
    R = attention_pb2.NeedRecord
    out = R(id=r.id, state=enum(R.State, r.state), version=r.version, alert=r.alert,
            updated_at=stamp(r.updated_at))
    for name in ("app", "title", "msg", "progress"):
        if getattr(r, name) is not None:
            setattr(out, name, getattr(r, name))
    if r.kind:
        out.kind = enum(R.Kind, r.kind)
    if r.action:
        out.action.label = r.action["label"]
        if "open" in r.action:
            out.action.open = r.action["open"]
        else:
            out.action.command.command, out.action.command.machine.name = r.action["command"], r.action["machine"]
            out.action.command.params.update(r.action.get("params") or {})
    if r.agent and r.agent in agents:
        out.agent.id = agents[r.agent]
    if r.node:
        out.node.name = r.node
    if r.channel:
        out.channel.id = r.channel
    if r.post:
        out.post.id = r.post
    if r.workflow:
        out.workflow.id = r.workflow
    return out


def ListNeedRecords(req: svc.ListNeedRecordsRequest, x: Call) -> svc.ListNeedRecordsResponse:
    records = v1_needs.my_records(w=x.w, p=x.p, c=x.c)
    handles = sorted({r.agent for r in records if r.agent})
    # the agents they're about, by id: the workspace's members of those handles, in one query however many
    agents = {row["handle"]: encode("member", row["id"]) for row in x.c.execute(
        f"""SELECT m.id, m.handle FROM members m JOIN workspace_members w ON w.member_id = m.id
            WHERE w.workspace_id = ? AND m.handle IN ({convert.marks(handles)})""", (x.w.id, *handles))} if handles else {}
    return with_linked(x, svc.ListNeedRecordsResponse(need_records=[record_pb(r, agents) for r in records]))


def AcknowledgeNeedRecord(req: svc.AcknowledgeNeedRecordRequest, x: Call) -> svc.AcknowledgeNeedRecordResponse:
    v1_needs.record_seen(req.record.id, NeedSeen(version=req.version), w=x.w, p=x.p, c=x.c)
    return svc.AcknowledgeNeedRecordResponse()


def DismissNeedRecord(req: svc.DismissNeedRecordRequest, x: Call) -> svc.DismissNeedRecordResponse:
    v1_needs.record_dismiss(req.record.id, NeedSeen(version=req.version), w=x.w, p=x.p, c=x.c)
    return svc.DismissNeedRecordResponse()


def need_id(x: Call, rid: str) -> tuple[str, str]:
    """An agent's own prefix, and its record's whole id under it, as RaiseNeedRecord and ClearNeedRecord make them."""
    prefix = f"agents/{x.p.handle}"
    return prefix, f"{prefix}/{rid.strip('/')}" if rid else prefix


def RaiseNeedRecord(req: svc.RaiseNeedRecordRequest, x: Call) -> svc.RaiseNeedRecordResponse:
    """One record replaced whole (needs.put_one, which checks it), for the people named or the
    workspace's owners, and the Needs you of everyone it changes for refreshed."""
    R = attention_pb2.NeedRecord
    prefix, rid = need_id(x, req.id)
    if req.people:
        people = [handle_of(x, ref, "people") for ref in req.people]
    else:
        handles = {v: k for k, v in needs.people_of(x.c, x.w.id).items()}
        people = [handles[m] for m in terminals.owners(x.c, x.w.id) if m in handles]
    raw = {"id": rid, "state": word(R.State, req.state) if req.state else "blocked",
           "kind": word(R.Kind, req.kind) if req.HasField("kind") else None, "app": "pointman", "title": req.title,
           "msg": req.msg if req.HasField("msg") else None, "for": people}
    if req.HasField("link"):
        raw["action"] = {"label": req.label or "Open", "open": req.link}
    elif req.label:
        raise ApiError(422, "invalid_request", "label goes with link, what its button opens")
    try:
        with core_db.transaction(x.c):
            touched = needs.put_one(x.c, x.w.id, prefix, raw, f"agent:{x.p.handle}")
            decisions.refresh(x.c, sorted(touched))
    except needs.Refused as e:
        raise v1_needs.refused(e) from None
    row = x.c.execute("SELECT * FROM needs_records WHERE workspace_id = ? AND id = ?", (x.w.id, rid)).fetchone()
    record = record_pb(v1_needs.record_out(dict(row)), {x.p.handle: encode("member", x.p.member_id)})
    out = svc.RaiseNeedRecordResponse(need_record=record, people=[convert.member(m) for m in json.loads(row["members"])])
    return with_linked(x, out)


def ClearNeedRecord(req: svc.ClearNeedRecordRequest, x: Call) -> svc.ClearNeedRecordResponse:
    """The record and everything under it, within the agent's own prefix (needs.clear)."""
    prefix, rid = need_id(x, req.id)
    try:
        with core_db.transaction(x.c):
            touched = needs.clear(x.c, x.w.id, rid, prefix)
            decisions.refresh(x.c, sorted(touched))
    except needs.Refused as e:
        raise v1_needs.refused(e) from None
    return svc.ClearNeedRecordResponse(record=refs_pb2.NeedRecordRef(id=rid), cleared=bool(touched))


# ---------------------------------------------------------------- threads you follow


def follow_pb(f) -> attention_pb2.Follow:
    """/v1's FollowOut as a Follow: its first post, newest reply and channel by id, their summaries in Linked."""
    out = attention_pb2.Follow(post=refs_pb2.PostRef(id=f.post.id), channel=refs_pb2.ChannelRef(id=f.channel.id),
                               unread=f.unread, done=f.done, reason=enum(attention_pb2.Follow.Reason, f.reason),
                               followed_at=stamp(f.followed_at))
    if f.latest is not None:
        out.latest.id = f.latest.id
    return out


def ListFollows(req: svc.ListFollowsRequest, x: Call) -> svc.ListFollowsResponse:
    follows = [follow_pb(f) for f in v1_conv.list_follows(req.unread, w=x.w, p=x.p, c=x.c, x=x.ctx)]
    return with_linked(x, svc.ListFollowsResponse(follows=follows))


def CreateFollow(req: svc.CreateFollowRequest, x: Call) -> svc.CreateFollowResponse:
    follow = follow_pb(v1_conv.follow_post(req.post.id, w=x.w, p=x.p, c=x.c, x=x.ctx))
    return with_linked(x, svc.CreateFollowResponse(follow=follow))


def DeleteFollow(req: svc.DeleteFollowRequest, x: Call) -> svc.DeleteFollowResponse:
    v1_conv.unfollow_post(req.post.id, w=x.w, p=x.p, c=x.c)
    return svc.DeleteFollowResponse()


def CompleteFollow(req: svc.CompleteFollowRequest, x: Call) -> svc.CompleteFollowResponse:
    v1_conv.follow_done(req.post.id, w=x.w, p=x.p, c=x.c)
    return svc.CompleteFollowResponse()


# ---------------------------------------------------------------- visits


def CreateEngagement(req: svc.CreateEngagementRequest, x: Call) -> svc.CreateEngagementResponse:
    E = attention_pb2.Engagement
    if req.WhichOneof("subject") == "channel":
        subject = req.channel.id
    elif req.task.name:
        subject = req.task.name
    else:   # a TaskId's task_412 is today's item_412 (ids get their own prefixes at the switch)
        subject = "item_" + req.task.id.split("_", 1)[1]
    query = req.query if req.HasField("query") else None
    got = v1_engage.open_engagement(EngagementOpen(subject=subject, source=word(E.Source, req.source), query=query),
                                    w=x.w, p=x.p, c=x.c)
    out = E(id=got.id, source=req.source)
    if req.WhichOneof("subject") == "channel":
        out.channel.CopyFrom(req.channel)
    else:
        out.task.CopyFrom(req.task)
    if query is not None and req.source == E.SOURCE_SEARCH:   # (kept for a search only, as engage.open_ does)
        out.query = query
    return svc.CreateEngagementResponse(engagement=out)


def CloseEngagement(req: svc.CloseEngagementRequest, x: Call) -> svc.CloseEngagementResponse:
    dwell = req.dwell.seconds + req.dwell.nanos / 1e9
    v1_engage.close_engagement(req.engagement.id, EngagementClose(dwell=dwell, read_to_end=req.read_to_end),
                               w=x.w, p=x.p, c=x.c)
    return svc.CloseEngagementResponse()


IMPLS = {f"{service}.{fn.__name__}": fn for service, fns in (
    ("InboxService", (ListInbox, TakeInbox, ListUnreadMentions)),
    ("ReadStateService", (UpdateInboxReadState, UpdateThreadReadState, UpdateChannelReadState)),
    ("NeedsYouService", (ListNeedsYou, ClearNeedsYou, ListAsked, ListNeedRecords, AcknowledgeNeedRecord,
                         DismissNeedRecord, RaiseNeedRecord, ClearNeedRecord)),
    ("FollowService", (ListFollows, CreateFollow, DeleteFollow, CompleteFollow)),
    ("EngagementService", (CreateEngagement, CloseEngagement)),
) for fn in fns}
