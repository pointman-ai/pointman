"""events_service.proto's ListEvents in core (TYPES-6, docs/dev/types.md): /v1's events long poll underneath
(server/v1/events.py), each EventOut as an Event: its id, time and place, and its kind's payload holding what changed
as step 2's resources, with the summaries of what they link beside them (convert.linked).

/v1's kind names its payload (`post.created` is `post_created`). A kind the .proto has no payload for (one core added
since) is left out, as the cursor moves past it. The stream's `event` frame carries the same Event: stream.py calls
event_pb."""

from __future__ import annotations

import asyncio
import re
from types import SimpleNamespace

from pointman.v1 import attention_pb2, events_pb2, events_service_pb2 as es, refs_pb2

from ..server.v1 import events as v1_events, items as v1_items
from ..server.v1.common import ApiError, decode, encode
from ..server.v1.models import EventOut
from . import convert
from .convert import stamp
from .routes import Call

Event = events_pb2.Event
PAYLOADS = {f.name for f in Event.DESCRIPTOR.oneofs_by_name["payload"].fields}
# /v1's kinds by their payload's name: the kind with its dot as an underscore (needs_you.changed: needs_you_changed)
KINDS = {k.replace(".", "_"): k for k in (
    "channel.created", "channel.updated", "channel.archived", "channel.restored", "channel.members", "channel.read",
    "channel.present", "channel.status", "post.created", "post.edited", "post.deleted", "reaction.changed",
    "thread.read", "thread.updated", "follow.updated", "group.updated", "question.updated", "permission.updated",
    "pin.added", "pin.removed", "member.created", "member.updated", "run.updated", "agent.updated", "job.updated",
    "work.updated", "node.updated", "extension.updated", "item.created", "item.updated", "item.moved",
    "project.updated", "project.archived", "project.restored", "needs_you.changed", "today.updated",
    "approval.created", "approval.updated", "layout.updated", "pane.controlled", "config.updated", "themes.updated",
    "device.updated", "call.started", "call.updated", "call.ended", "run.events")}
assert set(KINDS) == PAYLOADS, "every /v1 kind has its payload in events.proto, and no other"
WITH_POST = ("post_created", "post_edited", "reaction_changed", "question_updated", "permission_updated",
             "channel_created")   # (a channel made with its first post: that post)
ITEMS = ("item_created", "item_updated", "item_moved")
PROJECTS = ("project_updated", "project_archived", "project_restored")


def counts_pb(o) -> Event.Counts | None:
    if o is None:
        return None
    return Event.Counts(unread=o.unread, mentions=o.mentions, inbox=o.inbox, needs_you=o.needs_you or 0)


DEVICE_ID = re.compile(r"dev_[1-9][0-9]*")


def device_ref(c, member_id: int | None, word: str | None) -> refs_pb2.DeviceRef | None:
    """A stored word for a person's device (its label, as "iPhone", or its id) as its DeviceRef by id (refs.fill adds
    its short name): an id as it is, else their device by its short name, then by its label; None for one that's
    gone since (refsmain, [24864])."""
    if not word:
        return None
    if DEVICE_ID.fullmatch(word):
        return refs_pb2.DeviceRef(id=word)
    if member_id is None:
        return None
    from ..server import pane_agents

    devices = pane_agents.devices_of(c, member_id)
    d = next((d for d in devices if d["slug"] == word), None) or next((d for d in devices if d["name"] == word), None)
    return refs_pb2.DeviceRef(id=encode("device", d["id"])) if d is not None else None


class Events:
    """A page of /v1's events as Events, each kind's resources converted in a fixed number of lookups however many
    events: their posts, items, moves, projects and the handles they name."""

    def __init__(self, x, outs: list[EventOut]):
        from .posts import posts_pb
        from .projects import Moves, Typed

        self.x, self.c = x, x.c
        self.outs = [o for o in outs if o.type.replace(".", "_") in PAYLOADS]
        ids = [convert.number(o.cursor) for o in self.outs]
        # what each event is about (its row's subject), which EventOut leaves out when the thing is gone (a member
        # taken away, a node, a device, a pane nobody controls)
        self.subjects = {r[0]: r[1] for r in self.c.execute(
            f"SELECT id, subject FROM events WHERE id IN ({convert.marks(ids)})", ids)} if ids else {}
        qs = list({o.post.id: o.post for o in self.outs if o.post is not None}.values())
        posts, activity = posts_pb(self.c, qs) if qs else ([], [])
        self.posts = {q.id: (p, a) for q, p, a in zip(qs, posts, activity)}
        handles = {o.extension.by for o in self.outs if o.extension and o.extension.by}
        handles |= {o.pane_control.by.person for o in self.outs if o.pane_control and o.pane_control.by}
        self.by_handle = convert.members_by_handle(self.c, handles)
        items = [o.item for o in self.outs if o.item is not None]
        self.typed = Typed(self.c, items)
        self.moves = Moves(self.c, [o.move for o in self.outs if o.move is not None])
        from .traces import live

        # each run.events' run and its events, as this reader may read them (MB-669)
        self.traced = live(self.c, self.x.p, [convert.number(o.cursor) for o in self.outs if o.type == "run.events"])
        self.projects = {}   # each workspace's projects now, as ListProjects lists them, once per workspace
        for ws in {o.workspace for o in self.outs if o.type.replace(".", "_") in PROJECTS}:
            self.projects[ws] = self.listed(ws, [p.key for o in self.outs if o.workspace == ws for p in o.projects or []])

    def listed(self, ws: str, keys: list[str]):
        from .projects import Typed

        w = SimpleNamespace(id=decode("workspace", ws))
        rows = []
        for k in dict.fromkeys(keys):   # core's own projects: one an extension serves has no item here
            try:
                rows.append(v1_items.item_row(self.c, w, k))
            except ApiError:
                pass
        found = v1_items.items_out(self.c, rows, self.x.p.member_id) if rows else []
        t = Typed(self.c, found)
        return [t.project(i) for i in found]

    def all(self) -> list[Event]:
        return [self.one(o) for o in self.outs]

    def one(self, o: EventOut) -> Event:
        kind = o.type.replace(".", "_")
        out = Event(id=o.cursor, time=stamp(o.at), workspace=refs_pb2.WorkspaceRef(id=o.workspace))
        if o.channel:
            out.channel.id = o.channel
        if o.in_thread:
            out.in_thread.id = o.in_thread
        body = getattr(out, kind)
        body.SetInParent()   # a payload with nothing in it is still its kind
        subject = self.subjects.get(convert.number(o.cursor))
        if kind in WITH_POST and o.post is not None:
            post, activity = self.posts[o.post.id]
            body.post.CopyFrom(post)
            if "activity" in body.DESCRIPTOR.fields_by_name:
                body.activity.CopyFrom(activity)
        elif kind in WITH_POST and o.post_id:   # deleted since: which post it was, and nothing of it (as /v1's post_id)
            body.post.id = o.post_id
            if o.channel:
                body.post.channel.id = o.channel
            if o.in_thread:
                body.post.in_thread.id = o.in_thread
        if "counts" in body.DESCRIPTOR.fields_by_name and o.counts is not None:
            body.counts.CopyFrom(counts_pb(o.counts))
        getattr(self, kind, lambda o, body, subject: None)(o, body, subject)
        return out

    # ------------------------------------------------------------ each kind's own, beside what one() fills

    def post_deleted(self, o, body, subject):
        if o.post_id:
            body.post.id = o.post_id

    def channel_read(self, o, body, subject):
        if o.read_through:
            body.read_through.id = o.read_through

    thread_read = channel_read

    def channel_present(self, o, body, subject):
        body.present.extend(convert.presence_pb(o.present or []))

    def channel_status(self, o, body, subject):
        body.status.extend(convert.status_pb(o.status or []))

    def thread_updated(self, o, body, subject):
        if o.thread is not None:
            body.thread.CopyFrom(convert.thread_pb(self.c, o.thread))

    def question_updated(self, o, body, subject):
        from .terminals import question_pb

        if o.question is not None:
            body.question.CopyFrom(question_pb(self.c, o.question)[0])

    def permission_updated(self, o, body, subject):
        from .permissions import permission_pb

        if o.permission is not None:
            body.permission.CopyFrom(permission_pb(self.c, o.permission)[0])

    def follow_updated(self, o, body, subject):
        from .attention import follow_pb

        body.root.id = o.post_id or encode("post", subject)
        if o.follow is not None:
            body.follow.CopyFrom(follow_pb(o.follow))

    def pin_added(self, o, body, subject):
        from .pins import pin_pb

        body.post.id = o.post_id or encode("post", subject)
        if o.pin is not None:
            body.pin.CopyFrom(pin_pb(o.pin))

    def pin_removed(self, o, body, subject):
        body.post.id = o.post_id or encode("post", subject)

    def channel_updated(self, o, body, subject):
        if o.channel_info is not None:
            body.channel.CopyFrom(convert.channels_pb(self.c, [o.channel_info],
                                                      SimpleNamespace(id=decode("workspace", o.workspace)))[0])

    channel_created = channel_restored = channel_archived = channel_updated

    def channel_members(self, o, body, subject):
        """Someone joined or left (the event's subject): whether they're in it now."""
        body.member.id = encode("member", subject)
        if o.channel:
            body.joined = self.c.execute("""SELECT 1 FROM channel_members WHERE channel_id = ? AND member_id = ?
                                            AND left_at IS NULL""", (decode("channel", o.channel), subject)).fetchone() \
                is not None

    def group_updated(self, o, body, subject):
        body.group.id = encode("group", subject)
        if o.group is not None:
            body.now.CopyFrom(convert.group_pb(o.group))

    def call_started(self, o, body, subject):
        from .calls import call_pb

        if subject is not None and (call := call_pb(self.c, subject)) is not None:   # as it is now
            body.call.CopyFrom(call)

    call_updated = call_ended = call_started

    def run_events(self, o, body, subject):
        run, events = self.traced.get(convert.number(o.cursor), (subject, []))
        if run is not None:
            body.run.id = encode("run", run)
        body.events.extend(events)

    def member_created(self, o, body, subject):
        from .workspaces import members

        body.member.id = o.member.id if o.member is not None else encode("member", subject)
        if o.member is not None:
            body.now.CopyFrom(members(self.x, [o.member])[0])

    member_updated = member_created

    def run_updated(self, o, body, subject):
        from .agents import run_pb

        if o.run is not None:
            body.run.CopyFrom(run_pb(self.c, o.run))

    def agent_updated(self, o, body, subject):
        from .agents import agent_pb

        if o.agent is not None:
            body.agent.CopyFrom(agent_pb(self.c, o.agent))

    def job_updated(self, o, body, subject):
        from .jobs import job_pb

        if o.job is not None:
            body.job.CopyFrom(job_pb(self.c, o.job))

    def work_updated(self, o, body, subject):
        from .agents import at_work_pb

        body.agent.id = encode("member", subject)
        body.work.extend(at_work_pb(self.c, a) for a in o.work or [])

    def node_updated(self, o, body, subject):
        from .nodes import node_pb

        body.node.id = o.node.id if o.node is not None else encode("node", subject)
        if o.node is not None:     # with its machine's node.toml as last reported (MB-782)
            ws = decode("workspace", o.workspace) if o.workspace else None
            body.now.CopyFrom(node_pb(self.c, o.node, workspace_id=ws))

    def extension_updated(self, o, body, subject):
        if o.extension is None:
            return
        E = Event.ExtensionUpdated
        body.extension.id = o.extension.id
        body.change = E.Change.Value(f"CHANGE_{o.extension.change.upper()}")
        if o.extension.by in self.by_handle:
            body.by.CopyFrom(convert.member(self.by_handle[o.extension.by]))

    def item(self, o, body):
        if o.item is not None:
            getattr(body, o.item.level).CopyFrom(self.typed.of(o.item))

    def item_created(self, o, body, subject):
        self.item(o, body)

    item_updated = item_created

    def item_moved(self, o, body, subject):
        self.item(o, body)
        if o.move is not None:
            body.move.CopyFrom(self.moves.move(o.move))

    def project_updated(self, o, body, subject):
        body.projects.extend(self.projects.get(o.workspace, []))

    def project_archived(self, o, body, subject):
        if o.item is not None:
            body.project.CopyFrom(self.typed.project(o.item))
        body.projects.extend(self.projects.get(o.workspace, []))

    project_restored = project_archived

    def needs_you_changed(self, o, body, subject):
        from .attention import enum, record_pb
        from .posts import posts_pb

        needs, asks = o.needs_you or [], o.asked or []
        # each its block rows, Needs you's and Asked of you's in one read
        posts, _ = posts_pb(self.c, [i.post for i in needs + asks]) if needs or asks else ([], [])
        for i, post in zip(needs, posts):
            body.items.add(kind=enum(attention_pb2.NeedsYouItem.Kind, i.kind), post=post)
        for i, post in zip(asks, posts[len(needs):]):
            body.asked.add(kind=enum(attention_pb2.NeedsYouItem.Kind, i.kind), post=post)
        records = o.needs_records or []
        handles = sorted({r.agent for r in records if r.agent})
        agents = {h: encode("member", n) for h, n in convert.members_by_handle(self.c, handles).items()}
        body.records.extend(record_pb(r, agents) for r in records)

    def today_updated(self, o, body, subject):
        if o.today is not None:
            body.sections.extend(o.today.sections)

    def approval_created(self, o, body, subject):
        from .approvals import approval_pb

        if o.approval is not None:
            body.approval.CopyFrom(approval_pb(o.approval, self.x))

    approval_updated = approval_created

    def layout_updated(self, o, body, subject):
        from .panes import layout_pb

        if o.layout is not None:
            body.layout.CopyFrom(layout_pb(self.c, o.layout)[0])

    def pane_controlled(self, o, body, subject):
        q = o.pane_control
        body.pane.id = q.pane if q is not None else encode("pane", subject)
        if q is None:
            return
        body.machine.name, body.extension.id = q.machine, q.extension
        if q.by is not None:
            who = self.by_handle.get(q.by.person)
            if who is not None:
                body.by.CopyFrom(convert.member(who))
            if (device := device_ref(self.c, who, q.by.device)) is not None:
                body.device.CopyFrom(device)
        if q.until is not None:
            body.until.CopyFrom(stamp(float(q.until)))
        if q.reason:
            body.reason = q.reason

    def config_updated(self, o, body, subject):
        from .config import config_pb

        if o.config is not None:
            body.config.CopyFrom(config_pb(self.c, o.config)[0])

    def themes_updated(self, o, body, subject):
        if o.themes is not None:
            body.version = o.themes.version

    def device_updated(self, o, body, subject):
        body.device.id = encode("device", subject)


def events_pb(x, outs: list[EventOut]) -> list[Event]:
    """/v1's events as Events, as `x` (a Call, or what has its c, p and ctx) reads them; a kind with no payload in
    the .proto is left out."""
    return Events(x, outs).all()


def event_pb(x, out: EventOut) -> Event | None:
    """One of /v1's events (the stream's `event` frame) as an Event; None for a kind the .proto has no payload for.
    Its summaries: convert.linked(x, event), with `x.w` the event's workspace."""
    got = events_pb(x, [out])
    return got[0] if got else None


def kinds_of(names) -> str | None:
    """Payload names (work_updated) as /v1's comma-separated kinds; one core doesn't know is passed over."""
    return ",".join(KINDS[n] for n in names if n in KINDS) or None


async def ListEvents(req: es.ListEventsRequest, x: Call) -> es.ListEventsResponse:
    page = await v1_events.list_events(
        x.request, after=req.after.id if req.HasField("after") else None,
        wait=req.wait.ToTimedelta().total_seconds() if req.HasField("wait") else 0,
        limit=req.limit if req.HasField("limit") else 100, skip=kinds_of(req.skip), batch=kinds_of(req.batch),
        batch_wait=req.batch_wait.ToTimedelta().total_seconds() if req.HasField("batch_wait") else 5,
        w=x.w, p=x.p, c=x.c)
    def typed() -> es.ListEventsResponse:   # (off the loop, as /v1 reads them)
        out = es.ListEventsResponse(events=events_pb(x, page.items), next=refs_pb2.EventRef(id=page.next),
                                    gap=page.gap)
        out.linked.CopyFrom(convert.linked(x, *out.events))
        return out
    return await asyncio.to_thread(typed)


IMPLS = {"EventService.ListEvents": ListEvents}
