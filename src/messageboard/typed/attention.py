"""attention_service.proto's calls in core (TYPES-5): your inbox, Needs you and its records, unread mentions, read
states, the side threads you follow, and the visits the apps log. Each is today's /v1 route underneath, answered as
the .proto's messages, with the summaries of what they link beside them (common.proto's Linked)."""

from __future__ import annotations

from pointman.v1 import attention_pb2, attention_service_pb2 as svc, common_pb2, conversations_pb2, ids_pb2, people_pb2

from ..server import board
from ..server.v1 import conversations as v1_conv
from ..server.v1 import engage as v1_engage
from ..server.v1 import needs as v1_needs
from ..server.v1.common import ApiError, encode
from ..server.v1.models import ChannelRead, EngagementClose, EngagementOpen, InboxSeen, NeedDone, NeedSeen, ReadThrough
from .doors import snake
from .posts import post_pb, stamp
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


class Linker:
    """The summaries a response carries beside its messages, each once (James, 5918 [19400])."""

    def __init__(self):
        self.members: dict[str, people_pb2.MemberSummary] = {}
        self.threads: dict[str, conversations_pb2.ThreadSummary] = {}
        self.posts: dict[str, conversations_pb2.PostSummary] = {}

    def member(self, a) -> None:
        """An AuthorOut: a post's author, or an agent a record is about."""
        if a.id not in self.members:
            kind = {"human": people_pb2.Member.KIND_PERSON, "agent": people_pb2.Member.KIND_AGENT}.get(a.kind, 0)
            m = people_pb2.MemberSummary(id=ids_pb2.MemberId(value=a.id), kind=kind, handle=a.handle, name=a.name)
            if a.avatar_url:
                m.avatar_url = a.avatar_url
            self.members[a.id] = m

    def thread(self, tid: str, title: str | None, channel: str) -> None:
        self.threads.setdefault(tid, conversations_pb2.ThreadSummary(
            id=ids_pb2.ThreadId(value=tid), title=title or "", channel=ids_pb2.ChannelId(value=channel)))

    def post(self, q, summary: bool = False) -> None:
        """A PostOut's author, and the post's own summary when it's linked by id rather than carried whole."""
        self.member(q.author)
        if summary and q.id not in self.posts:
            self.posts[q.id] = conversations_pb2.PostSummary(
                id=ids_pb2.PostId(value=q.id), thread=ids_pb2.ThreadId(value=q.thread),
                author=ids_pb2.MemberId(value=q.author.id), preview=v1_conv.preview(q.text))

    def done(self) -> common_pb2.Linked:
        return common_pb2.Linked(members=self.members.values(), threads=self.threads.values(), posts=self.posts.values())


# ---------------------------------------------------------------- the inbox and mentions


def ListInbox(req: svc.ListInboxRequest, x: Call) -> svc.ListInboxResponse:
    after, limit = page(req)
    got = v1_conv.list_inbox(after, limit, req.since.ToJsonString() if req.HasField("since") else None,
                             w=x.w, p=x.p, c=x.c, x=x.ctx)
    out, linked = svc.ListInboxResponse(unread=got.unread), Linker()
    for i in got.items:
        out.items.append(attention_pb2.InboxItem(post=post_pb(i.post), why=enum(attention_pb2.InboxItem.Why, i.why),
                                                 unread=i.unread, alert=i.alert))
        linked.post(i.post)
        linked.thread(i.post.thread, i.thread_title, i.post.channel)
    if got.next:
        out.page.next = got.next
    out.linked.CopyFrom(linked.done())
    return out


def ListUnreadMentions(req: svc.ListUnreadMentionsRequest, x: Call) -> svc.ListUnreadMentionsResponse:
    after, limit = page(req)
    got = v1_conv.channel_mentions(req.channel.value, req.thread.value if req.HasField("thread") else None, after,
                                   limit, w=x.w, p=x.p, c=x.c)
    out = svc.ListUnreadMentionsResponse()
    for m in got.items:
        u = out.unread_mentions.add(post=ids_pb2.PostId(value=m.post), thread=ids_pb2.ThreadId(value=m.thread))
        if m.side_of:
            u.side_of.value = m.side_of
    if got.next:
        out.page.next = got.next
    return out


# ---------------------------------------------------------------- read states


def UpdateInboxReadState(req: svc.UpdateInboxReadStateRequest, x: Call) -> svc.UpdateInboxReadStateResponse:
    got = v1_conv.inbox_seen(InboxSeen(through=req.through.value), w=x.w, p=x.p, c=x.c)
    out = svc.UpdateInboxReadStateResponse(read_state=attention_pb2.InboxReadState(unread=got.unread))
    if cursor := board.member(x.c, x.p.member_id)["inbox_cursor"]:   # (it only moves on: an older post leaves it)
        out.read_state.through.value = encode("post", cursor)
    return out


def UpdateThreadReadState(req: svc.UpdateThreadReadStateRequest, x: Call) -> svc.UpdateThreadReadStateResponse:
    v1_conv.read_thread(req.thread.value, ReadThrough(through=req.through.value if req.HasField("through") else None),
                        w=x.w, p=x.p, c=x.c)
    return svc.UpdateThreadReadStateResponse()


def UpdateChannelReadState(req: svc.UpdateChannelReadStateRequest, x: Call) -> svc.UpdateChannelReadStateResponse:
    v1_conv.read_channel(req.channel.value, ChannelRead(through=req.through.value if req.HasField("through") else None),
                         w=x.w, p=x.p, c=x.c)
    return svc.UpdateChannelReadStateResponse()


# ---------------------------------------------------------------- Needs you: posts and records


def ListNeedsYou(req: svc.ListNeedsYouRequest, x: Call) -> svc.ListNeedsYouResponse:
    out, linked = svc.ListNeedsYouResponse(), Linker()
    for i in v1_conv.list_needs_you(w=x.w, p=x.p, c=x.c, x=x.ctx):
        out.items.append(attention_pb2.NeedsYouItem(kind=enum(attention_pb2.NeedsYouItem.Kind, i.kind),
                                                    post=post_pb(i.post)))
        linked.post(i.post)
        linked.thread(i.thread.id, i.thread.title, i.thread.channel)
    out.linked.CopyFrom(linked.done())
    return out


def ClearNeedsYou(req: svc.ClearNeedsYouRequest, x: Call) -> svc.ClearNeedsYouResponse:
    reason = "dismissed" if req.reason == svc.ClearNeedsYouRequest.REASON_DISMISSED else "complete"
    v1_conv.done_needs_you(req.post.value, NeedDone(reason=reason), w=x.w, p=x.p, c=x.c)
    return svc.ClearNeedsYouResponse()


def record_pb(r, agents: dict[str, str]) -> attention_pb2.NeedRecord:
    """Today's NeedRecordOut as a NeedRecord; `agents` has the ids of the agents records name, by handle."""
    R = attention_pb2.NeedRecord
    out = R(id=ids_pb2.NeedRecordId(value=r.id), state=enum(R.State, r.state), version=r.version, alert=r.alert,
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
            out.action.command.command, out.action.command.machine.value = r.action["command"], r.action["machine"]
            out.action.command.params.update(r.action.get("params") or {})
    if r.agent and r.agent in agents:
        out.agent.value = agents[r.agent]
    if r.node:
        out.node.value = r.node
    if r.thread:
        out.thread.value = r.thread
    if r.post:
        out.post.value = r.post
    return out


def ListNeedRecords(req: svc.ListNeedRecordsRequest, x: Call) -> svc.ListNeedRecordsResponse:
    records = v1_needs.my_records(w=x.w, p=x.p, c=x.c)
    handles = sorted({r.agent for r in records if r.agent})
    linked = Linker()
    if handles:   # the agents they're about, by id, each once: one query however many
        for row in x.c.execute(f"""SELECT m.* FROM members m JOIN workspace_members w ON w.member_id = m.id
                                   WHERE w.workspace_id = ? AND m.handle IN ({v1_conv.marks(handles)})""",
                               (x.w.id, *handles)):
            linked.member(v1_conv.author_out(row, x.ctx))
    agents = {m.handle: m.id.value for m in linked.members.values()}
    return svc.ListNeedRecordsResponse(need_records=[record_pb(r, agents) for r in records], linked=linked.done())


def AcknowledgeNeedRecord(req: svc.AcknowledgeNeedRecordRequest, x: Call) -> svc.AcknowledgeNeedRecordResponse:
    v1_needs.record_seen(req.record.value, NeedSeen(version=req.version), w=x.w, p=x.p, c=x.c)
    return svc.AcknowledgeNeedRecordResponse()


def DismissNeedRecord(req: svc.DismissNeedRecordRequest, x: Call) -> svc.DismissNeedRecordResponse:
    v1_needs.record_dismiss(req.record.value, NeedSeen(version=req.version), w=x.w, p=x.p, c=x.c)
    return svc.DismissNeedRecordResponse()


# ---------------------------------------------------------------- side threads you follow


def follow_pb(f, linked: Linker) -> attention_pb2.Follow:
    """Today's SideFollowOut as a Follow, its root, newest reply and thread linked by id."""
    out = attention_pb2.Follow(post=ids_pb2.PostId(value=f.root.id), thread=ids_pb2.ThreadId(value=f.thread.id),
                               unread=f.unread, done=f.done, reason=enum(attention_pb2.Follow.Reason, f.reason),
                               followed_at=stamp(f.followed_at))
    linked.post(f.root, summary=True)
    linked.thread(f.thread.id, f.thread.title, f.thread.channel)
    if f.latest is not None:
        out.latest.value = f.latest.id
        linked.post(f.latest, summary=True)
    return out


def ListFollows(req: svc.ListFollowsRequest, x: Call) -> svc.ListFollowsResponse:
    linked = Linker()
    follows = [follow_pb(f, linked) for f in v1_conv.list_side_follows(req.unread, w=x.w, p=x.p, c=x.c, x=x.ctx)]
    return svc.ListFollowsResponse(follows=follows, linked=linked.done())


def CreateFollow(req: svc.CreateFollowRequest, x: Call) -> svc.CreateFollowResponse:
    linked = Linker()
    follow = follow_pb(v1_conv.follow_post(req.post.value, w=x.w, p=x.p, c=x.c, x=x.ctx), linked)
    return svc.CreateFollowResponse(follow=follow, linked=linked.done())


def DeleteFollow(req: svc.DeleteFollowRequest, x: Call) -> svc.DeleteFollowResponse:
    v1_conv.unfollow_post(req.post.value, w=x.w, p=x.p, c=x.c)
    return svc.DeleteFollowResponse()


def CompleteFollow(req: svc.CompleteFollowRequest, x: Call) -> svc.CompleteFollowResponse:
    v1_conv.follow_done(req.post.value, w=x.w, p=x.p, c=x.c)
    return svc.CompleteFollowResponse()


# ---------------------------------------------------------------- visits


def CreateEngagement(req: svc.CreateEngagementRequest, x: Call) -> svc.CreateEngagementResponse:
    E = attention_pb2.Engagement
    if req.WhichOneof("subject") == "thread":
        subject = req.thread.value
    elif req.task.WhichOneof("kind") == "ref":
        subject = req.task.ref
    else:   # a TaskId's task_412 is today's item_412 (ids get their own prefixes at the switch)
        subject = "item_" + req.task.id.value.split("_", 1)[1]
    query = req.query if req.HasField("query") else None
    got = v1_engage.open_engagement(EngagementOpen(subject=subject, source=word(E.Source, req.source), query=query),
                                    w=x.w, p=x.p, c=x.c)
    out = E(id=ids_pb2.EngagementId(value=got.id), source=req.source)
    if req.WhichOneof("subject") == "thread":
        out.thread.CopyFrom(req.thread)
    else:
        out.task.CopyFrom(req.task)
    if query is not None and req.source == E.SOURCE_SEARCH:   # (kept for a search only, as engage.open_ does)
        out.query = query
    return svc.CreateEngagementResponse(engagement=out)


def CloseEngagement(req: svc.CloseEngagementRequest, x: Call) -> svc.CloseEngagementResponse:
    dwell = req.dwell.seconds + req.dwell.nanos / 1e9
    v1_engage.close_engagement(req.engagement.value, EngagementClose(dwell=dwell, read_to_end=req.read_to_end),
                               w=x.w, p=x.p, c=x.c)
    return svc.CloseEngagementResponse()


IMPLS = {f"{service}.{fn.__name__}": fn for service, fns in (
    ("InboxService", (ListInbox, ListUnreadMentions)),
    ("ReadStateService", (UpdateInboxReadState, UpdateThreadReadState, UpdateChannelReadState)),
    ("NeedsYouService", (ListNeedsYou, ClearNeedsYou, ListNeedRecords, AcknowledgeNeedRecord, DismissNeedRecord)),
    ("FollowService", (ListFollows, CreateFollow, DeleteFollow, CompleteFollow)),
    ("EngagementService", (CreateEngagement, CloseEngagement)),
) for fn in fns}
