"""What the conversation areas' typed calls share (TYPES-5): /v1's answers as the .proto's messages, and the Linked
summaries a response carries beside them (common.proto; James, 5918 [19400]), found from the ids its messages hold.

Linked is gathered by walking the response: every MemberId, ChannelId, ThreadId, PostId, FileId, TaskId, EpicId,
ProjectId, WorkflowId and WorkflowRunId in it gets its summary, once, unless the response holds that post, thread,
channel, member, workflow or run whole. Only what the reader can see is summarized (a post or thread in a channel of
theirs, an item or workflow of the workspace)."""

from __future__ import annotations

import re

from collections import defaultdict

from google.api import field_behavior_pb2
from google.protobuf import duration_pb2, timestamp_pb2

from pointman.v1 import (agents_pb2, approvals_pb2, attention_pb2, calls_pb2, common_pb2, conversations_pb2,
                         extensions_pb2, files_pb2, jobs_pb2, nodes_pb2, panes_pb2, people_pb2, projects_pb2,
                         refs_pb2, secrets_pb2, terminals_pb2, text_pb2, workflows_pb2)

from ..server import answer
from ..server.v1.common import encode

# the kind a Ref names, for Linked's summaries: an item's of any level
ID_KINDS = {"pointman.v1.MemberRef": "member", "pointman.v1.ChannelRef": "channel", "pointman.v1.PostRef": "post",
            "pointman.v1.FileRef": "file", "pointman.v1.TaskRef": "item",
            "pointman.v1.EpicRef": "item", "pointman.v1.ProjectRef": "item", "pointman.v1.WorkflowRef": "workflow",
            "pointman.v1.WorkflowRunRef": "workflow_run", "pointman.v1.InitiativeRef": "item",
            "pointman.v1.ItemRef": "item", "pointman.v1.MilestoneRef": "milestone", "pointman.v1.SprintRef": "sprint",
            "pointman.v1.MachineRef": "machine", "pointman.v1.RunRef": "run", "pointman.v1.ExtensionRef": "extension",
            "pointman.v1.PaneRef": "pane", "pointman.v1.CallRef": "call", "pointman.v1.JobRef": "job",
            "pointman.v1.ApprovalRef": "approval", "pointman.v1.NeedRecordRef": "need_record",
            "pointman.v1.TerminalRef": "terminal", "pointman.v1.SecretRef": "secret",
            "pointman.v1.SignInRef": "sign_in"}
# summarised by name, as core keeps them today (TYPES-19 moves them to ids)
BY_NAME = {"machine", "secret"}
WHOLE = {"pointman.v1.Post": "post", "pointman.v1.Channel": "channel",
         "pointman.v1.Member": "member", "pointman.v1.Workflow": "workflow", "pointman.v1.WorkflowRun": "workflow_run"}
LEVELS = {"task": ("task", refs_pb2.TaskRef, "task"), "epic": ("epic", refs_pb2.EpicRef, "epic"),
          "project": ("project", refs_pb2.ProjectRef, "project"), "initiative": ("initiative", refs_pb2.InitiativeRef, "init")}
# a member's kind as core keeps it (members.kind): a robot is automated, not an LLM (EXT-83): @board, a machine's node
MEMBER_KINDS = {"human": people_pb2.Member.KIND_PERSON, "agent": people_pb2.Member.KIND_AGENT,
                "robot": people_pb2.Member.KIND_ROBOT}


def member_kind(kind: str | None) -> int:
    return MEMBER_KINDS.get(kind or "", people_pb2.Member.KIND_UNSPECIFIED)


def stamp(at: str | float | None) -> timestamp_pb2.Timestamp | None:
    """A time as /v1 gives it (ISO 8601) or core keeps it (epoch seconds)."""
    if at is None or at == "":
        return None
    t = timestamp_pb2.Timestamp()
    if isinstance(at, str):
        t.FromJsonString(at)
    else:
        t.FromNanoseconds(int(at * 1e9))
    return t


def seconds(value: float | None) -> duration_pb2.Duration | None:
    if value is None:
        return None
    d = duration_pb2.Duration()
    d.FromNanoseconds(int(value * 1e9))
    return d


def number(value: str | None) -> int | None:
    """core's number in a /v1 id (post_1803 -> 1803)."""
    if not value:
        return None
    n = value.rpartition("_")[2]
    return int(n) if n.isdigit() else None


def marks(ids) -> str:
    return ",".join("?" * len(ids))


def items(c, ids) -> dict[int, refs_pb2.ObjectRef]:
    """Today's items (item_412) as the typed id their level gives: task_412, epic_40, project_3, init_2. Those the
    answer read already aren't read again, and those read here are kept for its next call (VEL-9: the thread page asked
    four times)."""
    ids = sorted({i for i in ids if i})
    have = answer.rows()
    known = [r for i in ids if have is not None and (r := have.items.get(i)) is not None and "level" in r]
    rest = [i for i in ids if i not in {r["id"] for r in known}]
    read = c.execute(f"SELECT id, workspace_id, level FROM items WHERE id IN ({marks(rest)})", rest).fetchall() \
        if rest else []
    answer.items(read)
    out = {}
    for r in sorted([*known, *read], key=lambda r: r["id"]):
        field, cls, prefix = LEVELS.get(r["level"], LEVELS["task"])
        out[r["id"]] = refs_pb2.ObjectRef(**{field: cls(id=f"{prefix}_{r['id']}")})
    return out


def item_ref(o: refs_pb2.ObjectRef) -> refs_pb2.ItemRef:
    """An item's ObjectRef as an ItemRef."""
    got = getattr(o, o.WhichOneof("kind"))
    return refs_pb2.ItemRef(id=got.id, name=got.name)


def members_by_handle(c, handles) -> dict[str, int]:
    handles = sorted({h.lstrip("@").lower() for h in handles if h})
    have = answer.rows()     # those the answer read already (answer.py)
    known = {h: r["id"] for h, r in (have.by_handle(handles) if have else {}).items()}
    rest = [h for h in handles if h not in known]
    return known | ({r["handle"]: r["id"] for r in c.execute(
        f"SELECT id, handle FROM members WHERE handle IN ({marks(rest)})", rest)} if rest else {})


def member(n: int | str | None) -> refs_pb2.MemberRef | None:
    if n is None:
        return None
    return refs_pb2.MemberRef(id=n if isinstance(n, str) else encode("member", n))


# ---------------------------------------------------------------- channels and threads


def channel_pb(o, w, about: dict[int, refs_pb2.ObjectRef] | None = None) -> conversations_pb2.Channel:
    """/v1's ChannelOut as a Channel; `about`: items' typed ids (items())."""
    out = conversations_pb2.Channel(
        id=o.id, workspace=refs_pb2.WorkspaceRef(id=encode("workspace", w.id)),
        kind=conversations_pb2.Channel.KIND_DM if o.kind == "dm" else conversations_pb2.Channel.KIND_CHANNEL,
        members=[refs_pb2.MemberRef(id=m.id) for m in o.members or []], unread=o.unread, mentions=o.mentions,
        post_count=o.post_count, joined=o.joined)
    if o.name is not None:
        out.name = o.name
    if o.topic:
        out.topic = o.topic
    if o.item and about and number(o.item.id) in about:
        out.item.CopyFrom(about[number(o.item.id)])
    if o.created_by:
        out.created_by.id = o.created_by.id
    if o.created_at:
        out.created_at.CopyFrom(stamp(o.created_at))
    if o.last_post_at:
        out.last_post_at.CopyFrom(stamp(o.last_post_at))
    if o.last_post and o.last_post.id:
        out.last_post.id = o.last_post.id
    if o.read_through:
        out.read_through.id = o.read_through
    if o.group:
        out.group.id = o.group
    if o.sync is not None:   # a folder that posts into it: its row's folder line
        out.sync.path, out.sync.paused = o.sync.path, o.sync.paused
        if o.sync.id:
            out.sync.id = o.sync.id
    if o.archived_at:
        out.archived_at.CopyFrom(stamp(o.archived_at))
    if o.archived_by:
        out.archived_by.id = o.archived_by.id
    return out


def channels_pb(c, outs, w) -> list[conversations_pb2.Channel]:
    about = items(c, [number(o.item.id) for o in outs if o.item])
    return [channel_pb(o, w, about) for o in outs]


def thread_pb(c, o) -> conversations_pb2.Thread:
    """/v1's ThreadOut (a post's thread) as a Thread."""
    out = conversations_pb2.Thread(post=refs_pb2.PostRef(id=o.post), channel=refs_pb2.ChannelRef(id=o.channel),
                                   replies=o.replies, unread=o.unread, following=o.following)
    if o.last_reply:
        out.last_reply.id = o.last_reply
    if o.last_reply_at:
        out.last_reply_at.CopyFrom(stamp(o.last_reply_at))
    by_handle = members_by_handle(c, o.people) if o.people else {}
    out.people.extend(member(by_handle[h.lower()]) for h in o.people if h.lower() in by_handle)
    if o.done_at:
        out.done_at.CopyFrom(stamp(o.done_at))
    return out


def group_pb(o) -> conversations_pb2.Group:
    """/v1's GroupOut as a Group."""
    return conversations_pb2.Group(id=o.id, name=o.name, folded=o.folded,
                                   channels=[refs_pb2.ChannelRef(id=ch) for ch in o.channels])


def presence_pb(outs) -> list[conversations_pb2.Presence]:
    return [conversations_pb2.Presence(
        member=refs_pb2.MemberRef(id=o.member.id), state=conversations_pb2.Presence.State.Value(f"STATE_{o.state.upper()}"),
        working=o.working, **({"doing": o.doing} if o.doing else {}), **({"until": stamp(o.until)} if o.until else {}))
        for o in outs]


def status_pb(outs) -> list[conversations_pb2.StatusLine]:
    out = []
    for o in outs:
        line = conversations_pb2.StatusLine(
            member=refs_pb2.MemberRef(id=o.member.id),
            state=conversations_pb2.StatusLine.State.Value(f"STATE_{o.state.upper()}"), since=stamp(o.since),
            waiting_on=[refs_pb2.MemberRef(id=m.id) for m in o.waiting_on])
        if o.doing:
            line.doing = o.doing
        if o.last_active_at:
            line.last_active_at.CopyFrom(stamp(o.last_active_at))
        if o.expect_by:
            line.expect_by.CopyFrom(stamp(o.expect_by))
        if o.run:
            line.run.id = o.run
        if o.channel:
            line.channel.id = o.channel
        if o.post:
            line.post.id = o.post
        out.append(line)
    return out


# ---------------------------------------------------------------- what's around a post


OBJECTS = {"person": ("member", refs_pb2.MemberRef), "agent": ("member", refs_pb2.MemberRef),
           "channel": ("channel", refs_pb2.ChannelRef), "post": ("post", refs_pb2.PostRef),
           "file": ("file", refs_pb2.FileRef), "run": ("run", refs_pb2.RunRef),
           "sprint": ("sprint", refs_pb2.SprintRef), "machine": ("machine", refs_pb2.MachineRef),
           "workflow": ("workflow", refs_pb2.WorkflowRef), "workflow_run": ("workflow_run", refs_pb2.WorkflowRunRef),
           "call": ("call", refs_pb2.CallRef), "job": ("job", refs_pb2.JobRef), "approval": ("approval", refs_pb2.ApprovalRef),
           "pane": ("pane", refs_pb2.PaneRef), "terminal": ("terminal", refs_pb2.TerminalRef),
           "need_record": ("need_record", refs_pb2.NeedRecordRef), "extension": ("extension", refs_pb2.ExtensionRef),
           "secret": ("secret", refs_pb2.SecretRef), "sign_in": ("sign_in", refs_pb2.SignInRef)}
STATES = {"open": text_pb2.TextRef.STATE_OPEN, "done": text_pb2.TextRef.STATE_DONE,
          "missing": text_pb2.TextRef.STATE_MISSING, "no_access": text_pb2.TextRef.STATE_NO_ACCESS}


def text_ref_pb(r, block: refs_pb2.BlockRef | None, about: dict[int, refs_pb2.ObjectRef]) -> text_pb2.TextRef:
    """/v1's TextRefOut (a span and its Ref) as a TextRef. What can't be seen, or has no id type yet (a label, a node,
    an extension…), keeps only its words."""
    out = text_pb2.TextRef(start=r.at[0], end=r.at[1], written=r.written,
                           state=STATES.get(r.ref.state, text_pb2.TextRef.STATE_UNSPECIFIED))
    if block is not None:
        out.block.CopyFrom(block)
    kind, ident = r.ref.kind, r.ref.id
    if r.ref.state == "no_access":
        return out
    if kind in ("item", "project") and number(ident) in about:
        out.object.CopyFrom(about[number(ident)])
    elif kind == "milestone" and number(ident):
        out.object.milestone.id = f"ms_{number(ident)}"
    elif kind == "link":
        out.object.url = r.ref.url or ident
    elif kind in OBJECTS and ident:
        field, cls = OBJECTS[kind]
        # an id by its prefix (mem_7); a machine's or a vault item's name (mac-m4) as its name
        named = "name" in cls.DESCRIPTOR.fields_by_name and not re.fullmatch(r"[a-z]+_[0-9]+", ident)
        getattr(out.object, field).CopyFrom(cls(name=ident) if named else cls(id=ident))
    labelled(out, r.ref.label)
    return out


def labelled(out: text_pb2.TextRef, label: str | None) -> None:
    """A ref's label where no summary in Linked says it (a link, a kind with no id type yet), unless it's the words."""
    if label and label != out.written and out.object.WhichOneof("kind") in (None, "url"):
        out.label = label


def activity_pb(q, by_handle: dict[str, int], about: dict[int, refs_pb2.ObjectRef],
                block: refs_pb2.BlockRef | None) -> conversations_pb2.PostActivity:
    """What's around /v1's PostOut: reactions, its thread, your pin, what its words name (`block`: its text's)."""
    out = conversations_pb2.PostActivity(post=refs_pb2.PostRef(id=q.id))
    for r in q.reactions:
        out.reactions.add(emoji=r.emoji, by=[member(by_handle[h]) for h in r.by if h in by_handle])
    if q.thread:
        t = out.thread
        t.post.id, t.channel.id = q.thread.post, q.thread.channel
        t.replies, t.unread, t.following = q.thread.replies, q.thread.unread, q.thread.following
        t.people.extend(member(by_handle[h]) for h in q.thread.people if h in by_handle)
        if q.thread.last_reply:
            t.last_reply.id = q.thread.last_reply
        if q.thread.last_reply_at:
            t.last_reply_at.CopyFrom(stamp(q.thread.last_reply_at))
        if q.thread.done_at:
            t.done_at.CopyFrom(stamp(q.thread.done_at))
    if q.pinned:
        out.pinned = conversations_pb2.PostActivity.Pinned.Value(f"PINNED_{q.pinned.upper()}")
    out.refs.extend(text_ref_pb(r, block, about) for r in q.refs)
    return out


def handles_of(qs) -> set[str]:
    """The handles /v1's posts name in their reactions, threads and extension answers: one lookup for all."""
    return ({h for q in qs for r in q.reactions for h in r.by} | {h for q in qs if q.thread for h in q.thread.people}
            | {q.extension.get(k) for q in qs if q.extension for k in ("asked_by", "tapped_by") if q.extension.get(k)})


def items_of(qs) -> list[int]:
    """The items /v1's posts are about or name in their words."""
    return [number(i.id) for q in qs for i in q.items] + [number(r.ref.id) for q in qs for r in q.refs
                                                         if r.ref.kind in ("item", "project")]


# ---------------------------------------------------------------- Linked


_OWN: dict = {}


def own(d) -> tuple[str, object] | None:
    """A resource's own id, its IDENTIFIER field (Job.id; Machine's and Secret's name), as (kind, field): an answer
    holding it whole doesn't summarise it again (MB-659; shipwright, 22629 [22866]). Only its own id, a string: a
    record keyed by another's Ref (a Follow by its PostRef, an agent's settings by its MemberRef) isn't that one, and
    its summary still comes beside it."""
    if d.full_name not in _OWN:
        f = next((f for f in d.fields if field_behavior_pb2.IDENTIFIER
                  in f.GetOptions().Extensions[field_behavior_pb2.field_behavior]), None)
        kind = ID_KINDS.get(f"pointman.v1.{d.name}Ref") if f is not None and f.message_type is None else None
        if kind in BY_NAME:
            f = d.fields_by_name["name"]
        _OWN[d.full_name] = (kind, f) if kind else None
    return _OWN[d.full_name]


def walk(m, found: dict, present: dict) -> None:
    kind = WHOLE.get(m.DESCRIPTOR.full_name)
    if kind and m.id:
        present[kind].add(m.id)
    if (mine := own(m.DESCRIPTOR)) and mine[0] != "item":    # (an item's summary is sent beside it, as before)
        value = getattr(m, mine[1].name)
        if mine[1].message_type is None or m.HasField(mine[1].name):
            present[mine[0]].add(value if isinstance(value, str) else value.value)
    fields = m.DESCRIPTOR.fields_by_name   # a file at a version (a pinned FileRef, a ThreadFile): that version's summary
    if ("file" in fields and "version" in fields and fields["file"].message_type is not None
            and fields["file"].message_type.full_name == "pointman.v1.FileRef" and m.HasField("file")
            and m.HasField("version")):
        found["file_version"].add((m.file.id, m.version.id))
    for field, value in m.ListFields():
        t = field.message_type
        if t is None or t.GetOptions().map_entry or t.full_name.startswith("google."):
            continue
        for v in value if field.is_repeated else [value]:
            if t.full_name in ID_KINDS:
                kind = ID_KINDS[t.full_name]
                if key := (v.name or v.id if kind in BY_NAME else v.id):
                    found[kind].add(key)
            else:
                walk(v, found, present)


def file_summary(f) -> files_pb2.FileSummary:
    """/v1's AttachedFileOut as what a Files block draws: its version's main rendition and every rendition."""
    from .files import rendition_pb

    out = files_pb2.FileSummary(id=f.id, name=f.name, kind=f.kind,
                                renditions=[rendition_pb(r) for r in f.renditions])
    if f.thumb_url:
        out.thumb_url = f.thumb_url
    if f.version:
        out.version.id = f.version
    if f.number is not None:
        out.number = f.number
    if (main := next((r for r in f.renditions if f.url and r.url == f.url), None)) is not None:
        out.main.CopyFrom(rendition_pb(main))
    if f.page_url:
        out.page_url = f.page_url
    return out


def visible(me: int) -> tuple[str, tuple]:
    """A channel `ch` the reader may see, whichever its workspace: a public one, or one they're in (refs.py names
    only these, TYPES-20)."""
    return "(ch.kind = 'channel' OR ch.id IN (SELECT channel_id FROM channel_members WHERE member_id = ?))", (me,)


def seen(w, me: int) -> tuple[str, tuple]:
    """A channel `ch` the reader can see in this workspace, as SQL and its arguments."""
    where, args = visible(me)
    return f"ch.workspace_id = ? AND {where}", (w.id, *args)


def member_seen(x) -> tuple[str, tuple]:
    """SQL on `members m` for those `x`'s reader may see named: a member of the workspace, or one who wrote something
    here the reader can see (Linked's summaries, and refs.fill's names, TYPES-20)."""
    where, args = seen(x.w, x.p.member_id)
    return (f"""(m.id IN (SELECT member_id FROM workspace_members WHERE workspace_id = ?)
                 OR EXISTS (SELECT 1 FROM messages wrote JOIN channels ch ON ch.id = wrote.channel_id
                            WHERE wrote.author_id = m.id AND wrote.deleted = 0 AND {where}))""", (x.w.id, *args))


def linked(x, *messages) -> common_pb2.Linked:
    """The summaries of everything `messages` link, once each, as `x` (a typed Call) may see them."""
    from ..server.v1.conversations import attached_file, preview
    from ..server.v1.files import seen_where

    c, w, me = x.c, x.w, x.p.member_id
    found, present = defaultdict(set), defaultdict(set)
    for m in messages:
        if m is not None:
            walk(m, found, present)
    out = common_pb2.Linked()
    where, args = seen(w, me)
    # the posts, channels and members the answer read already, that the reader may see (answer.py): taken as
    # they are, and only the others read (TYPES-15)
    have = answer.rows() or answer.Rows()

    def read(ids, take, sql, args_) -> list:
        """Each of `ids` the answer has (`take`), and the others read with `sql`, by id."""
        got = {n: r for n in ids if (r := take(n)) is not None}
        rest = [n for n in ids if n not in got]
        if rest:
            got.update((r["id"], r) for r in c.execute(sql.format(marks(rest)), (*rest, *args_)))
        return [got[n] for n in sorted(got)]

    posts = sorted({number(p) for p in found["post"] - present["post"]} - {None})
    for r in read(posts, lambda n: have.post(n, w.id),
                  f"""SELECT m.id, m.channel_id, m.author_id, m.body, m.created_at FROM messages m
                      JOIN channels ch ON ch.id = m.channel_id
                      WHERE m.id IN ({{}}) AND m.deleted = 0 AND {where}""", args):
        out.posts.add(id=encode("post", r["id"]), channel=refs_pb2.ChannelRef(id=encode("channel", r["channel_id"])),
                      author=member(r["author_id"]), preview=preview(r["body"]), created_at=stamp(r["created_at"]))
        found["member"].add(encode("member", r["author_id"]))
        found["channel"].add(encode("channel", r["channel_id"]))
    channels = sorted({number(ch) for ch in found["channel"] - present["channel"]} - {None})
    for r in read(channels, lambda n: have.channel(n, w.id),
                  f"SELECT ch.id, ch.kind, ch.name FROM channels ch WHERE ch.id IN ({{}}) AND {where}", args):
        s = out.channels.add(id=encode("channel", r["id"]),
                             kind=conversations_pb2.Channel.KIND_DM if r["kind"] == "dm"
                             else conversations_pb2.Channel.KIND_CHANNEL)
        if r["name"]:
            s.name = r["name"]
    signs = sign_in_rows(x, found, present)     # (first: whose they are and their machines get summaries too)
    # a member of the workspace, or one who wrote something here the reader can see (someone taken out of it since:
    # their old posts still say who wrote them), never anyone else a stray id names
    people = sorted({number(m) for m in found["member"] - present["member"]} - {None})
    sign = getattr(getattr(x, "ctx", None), "media_url", None)     # core's signer, for their pictures
    wrote = have.authors(w.id)
    may, may_args = member_seen(x)
    from ..server import agent_registry
    for r in read(people, lambda n: have.member(n, w.id, wrote),
                  f"""SELECT m.id, m.kind, m.handle, m.name, m.avatar_sha,
                             {agent_registry.member_harness_columns()} FROM members m
                      {agent_registry.member_harness_joins()} WHERE m.id IN ({{}}) AND {may}""", may_args):
        s = out.members.add(id=encode("member", r["id"]), handle=r["handle"], name=r["name"], kind=member_kind(r["kind"]))
        if sign is not None and r["avatar_sha"]:      # their picture, as /v1's author_out signs it; unset: initials
            s.avatar_url = sign(r["avatar_sha"], "avatar.webp")
        if r["kind"] == "agent" and (harness := r["harness"]):
            s.harness.id = harness
            found["extension"].add(harness)
    # the files /v1 shows the reader (files.seen_where): the workspace's, posted where they can read it, their own
    # uploads, or a project's own that nobody posted
    files = sorted({number(f) for f in found["file"]} - {None})
    pinned: dict[int, set[int]] = defaultdict(set)   # a file's versions posts pinned: a summary each, as well
    for f, v in found["file_version"]:
        if number(f) is not None and number(v) is not None:
            pinned[number(f)].add(number(v))
    cond, cond_args = seen_where(w, x.p)
    rows = c.execute(f"""SELECT a.id, a.title, a.kind, a.latest_version_id FROM assets a JOIN projects p ON p.id = a.project_id
                         WHERE a.id IN ({marks(files)}) AND {cond} ORDER BY a.id""",
                     (*files, *cond_args)).fetchall() if files else []
    vids = sorted({r["latest_version_id"] for r in rows if r["latest_version_id"]}
                  | {v for r in rows for v in pinned.get(r["id"], ())})
    kept = c.execute(f"SELECT * FROM versions WHERE id IN ({marks(vids)})", vids).fetchall() if vids else []
    of = {v["id"]: v["asset_id"] for v in kept}
    versions = {v["id"]: v for v in x.ctx.versions_out(c, kept)} if kept else {}
    for r in rows:
        shown = [r["latest_version_id"], *sorted(v for v in pinned.get(r["id"], ())
                                                 if v != r["latest_version_id"] and of.get(v) == r["id"])]
        for vid in shown:
            out.files.append(file_summary(attached_file(r["id"], r["title"], r["kind"], versions.get(vid))))
    item_ids = sorted({number(i) for i in found["item"]} - {None})
    for r in read(item_ids, lambda n: have.item(n, w.id, "kind", "ref", "title", "state", "category", "archived_at"),
                  """SELECT id, level, kind, ref, title, state, category, archived_at FROM items
                     WHERE id IN ({}) AND workspace_id = ?""", (w.id,)):
        state = projects_pb2.State(kind=r["kind"], name=r["state"],
                                   category=projects_pb2.Category.Value(f"CATEGORY_{r['category'].upper()}"))
        if r["level"] == "task":
            out.tasks.add(id=f"task_{r['id']}", ref=r["ref"] or "", title=r["title"], state=state)
        elif r["level"] == "epic":
            out.epics.add(id=f"epic_{r['id']}", ref=r["ref"] or "", title=r["title"], state=state)
        elif r["level"] == "project":
            out.projects.add(id=f"project_{r['id']}", key=r["ref"] or "", title=r["title"],
                             archived=r["archived_at"] is not None)
        elif r["level"] == "initiative":
            out.initiatives.add(id=f"init_{r['id']}", ref=r["ref"] or "", title=r["title"],
                                state=state)
    for k, r in signs.items():
        _sign_in(x, out, k, r, stamp)
    kind_summaries(x, out, found, present)
    workflow_summaries(c, w.id, out, sorted({number(f) for f in found["workflow"] - present["workflow"]} - {None}),
                       sorted({number(r) for r in found["workflow_run"] - present["workflow_run"]} - {None}))
    return out


def workflow_summaries(c, ws: int, out: common_pb2.Linked, flows: list[int], runs: list[int]) -> None:
    """What the chips of the workspace's workflows and runs draw (MB-657): a workflow's title, on or off, an agent's
    draft waiting (the panel's rule: it's on, and its newest revision isn't the one that runs or one turned down), and
    its last run; a run's workflow, title, state and when it last moved."""
    from ..server.workflows import title

    Run = workflows_pb2.WorkflowRun
    for r in c.execute(f"""SELECT w.id, w.name, w.text, w.enabled, w.revision, w.live_revision, w.rejected_revision,
                                  l.state AS last_state, l.started_at AS last_at
                           FROM workflows w
                           LEFT JOIN LATERAL (SELECT state, started_at FROM workflow_runs WHERE workflow_id = w.id
                                              ORDER BY id DESC LIMIT 1) l ON true
                           WHERE w.id IN ({marks(flows)}) AND w.workspace_id = ? ORDER BY w.id""",
                       (*flows, ws)) if flows else []:
        s = out.workflows.add(id=f"flow_{r['id']}", name=r["name"], title=title(r),
                         on=bool(r["enabled"]),
                         draft=bool(r["enabled"]) and r["live_revision"] is not None
                         and r["revision"] not in (r["live_revision"], r["rejected_revision"]))
        if r["last_state"]:
            s.last_run = state_of(Run.State, r["last_state"])
            s.last_run_at.CopyFrom(stamp(r["last_at"]))
    for r in c.execute(f"""SELECT r.id, r.workflow_id, r.state, r.updated_at, w.name, w.text FROM workflow_runs r
                           JOIN workflows w ON w.id = r.workflow_id
                           WHERE r.id IN ({marks(runs)}) AND w.workspace_id = ? ORDER BY r.id""",
                       (*runs, ws)) if runs else []:
        out.workflow_runs.add(id=f"flowrun_{r['id']}",
                         workflow=refs_pb2.WorkflowRef(id=f"flow_{r['workflow_id']}"), title=title(r),
                         state=state_of(Run.State, r["state"]), at=stamp(r["updated_at"]))


def sign_in_rows(x, found: dict, present: dict) -> dict[str, dict]:
    """The sign-ins the answer names that the reader may see (MB-1056), by number; their people and machines are added
    to what the answer names, so those get summaries too."""
    from ..server import refkinds

    keys = {str(number(v)) for v in found.get("sign_in", set()) - present.get("sign_in", set()) if number(v)}
    rows = {k: r for k, r in sorted(refkinds.load(x.c, x.w.id, "sign_in", keys, x.p.member_id).items())
            if refkinds.sees(x.c, "sign_in", r, x.w.id, x.p.member_id, None)}
    for r in rows.values():
        found["member"].update(encode("member", m) for m in (r["person"], r["agent"]) if m)
        found["machine"].add(r["machine"])
        found["extension"].add(r["service"])
    return rows


def _sign_in(x, out, k, r, at):
    """A sign-in's card (SignInSummary): never its go link's hash or key."""
    s = out.sign_ins.add(id=f"sgn_{k}", service=refs_pb2.ExtensionRef(id=r["service"]), service_name=r["service_name"],
                         person=member(r["person"]), machine=refs_pb2.MachineRef(name=r["machine"]),
                         state=state_of(secrets_pb2.SignInSummary.State, r["state"]), expires_at=at(r["expires_at"]))
    if r["agent"]:
        s.agent.CopyFrom(member(r["agent"]))
    if r["done_at"] is not None:
        s.done_at.CopyFrom(at(r["done_at"]))
    if r["account"] and x.w.role != "guest":         # which account: the workspace's members, never its guests
        s.account = r["account"]
    if r["error"]:
        s.error = r["error"]


KEY = {"call": "call", "run": "run", "job": "job", "approval": "apr", "pane": "pane", "terminal": "term",
       "milestone": "ms", "sprint": "sprint"}     # a kind's id prefix in the .proto (ms_2), where its id has a number


def kind_summaries(x, out: common_pb2.Linked, found: dict, present: dict) -> None:
    """refkinds' summaries (MB-659): every one the answer names and doesn't hold whole, that the reader may see, each
    with its resource's own state; one statement a kind (refkinds.load)."""
    from ..server import refkinds

    c, w, me = x.c, x.w, x.p.member_id
    stamp_of = lambda t: stamp(t) if t is not None else None   # noqa: E731
    for kind in ("milestone", "sprint", "machine", "run", "extension", "pane", "call", "job", "approval",
                 "need_record", "terminal", "secret"):
        values = found.get(kind, set()) - present.get(kind, set())
        keys = {str(number(v)) for v in values if number(v) is not None} if kind in KEY else set(values)
        rows = refkinds.load(c, w.id, kind, keys, me)
        rows = {k: r for k, r in sorted(rows.items()) if refkinds.sees(c, kind, r, w.id, me, None)}
        if not rows:
            continue
        if kind == "extension" and getattr(x, "request", None) is not None \
                and (new := set(rows) - set(built := getattr(x, "_extensions", {}))):
            # their states: these extensions alone, built once for the answer (shipwright [25033])
            from ..server.v1 import extensions as v1_ext
            x._extensions = {**built, **{e.id: e for e in v1_ext.workspace_extensions(x.request, c, w, x.p, only=new)}}
        add = KIND_SUMMARY[kind]
        for k, r in rows.items():
            add(x, out, k, r, stamp_of)


def _machine(x, out, k, r, at):
    """Online as needs.online_machines says: on the stream, or heard in the last OFFLINE seconds (refkinds.load)."""
    from ..server import db as core_db, needs, vault
    since = core_db.now() - needs.OFFLINE
    online = k in needs.streaming() or any(t is not None and t > since for t in (r["last_seen"], r["reported_at"]))
    s = out.machines.add(id=f"machine_{r['number']}", name=k, online=online,
                         state=state_of(nodes_pb2.Machine.State, vault.key_status(r)) if r["public_key"] else 0)
    if r["last_seen"] is not None:
        s.last_seen_at.CopyFrom(at(r["last_seen"]))


def _run(x, out, k, r, at):
    s = out.runs.add(id=f"run_{k}", agent=member(r["member_id"]),
                     state=state_of(agents_pb2.Run.State, r["status"]), started_at=at(r["started_at"]))
    if r["activity"]:
        s.activity = r["activity"]
    if r["finished_at"] is not None:
        s.finished_at.CopyFrom(at(r["finished_at"]))


def _extension(x, out, k, r, at):
    s = out.extensions.add(id=k, name=r["name"])
    if e := getattr(x, "_extensions", {}).get(k):       # kind_summaries built them
        s.state = state_of(extensions_pb2.Extension.State, e.state)
        if getattr(e, "version", None):
            s.version = e.version


def _pane(x, out, k, r, at):
    out.panes.add(id=f"pane_{k}", extension=refs_pb2.ExtensionRef(id=r["extension"]),
                  open=r["pane"], title=r["title"] or None, machine=refs_pb2.MachineRef(name=r["machine"]),
                  state=panes_pb2.Pane.STATE_CLOSED if r["closed_at"] else panes_pb2.Pane.STATE_OPEN)


def _call(x, out, k, r, at):
    live = r["state"] != "ended"
    who = x.c.execute("SELECT member_id FROM call_members WHERE call_id = ? ORDER BY joined_at" if live else
                      "SELECT member_id FROM call_joined WHERE call_id = ? ORDER BY id", (int(k),)).fetchall()
    s = out.calls.add(id=f"call_{k}", state=state_of(calls_pb2.Call.State, r["state"]), members=[member(m[0]) for m in who],
                      started_at=at(r["started_at"]))
    if r["end_reason"]:
        s.end_reason = state_of(calls_pb2.Call.EndReason, r["end_reason"], "END_REASON_")
    if r["ended_at"] is not None:
        s.ended_at.CopyFrom(at(r["ended_at"]))


def _job(x, out, k, r, at):
    s = out.jobs.add(id=f"job_{k}", kind=r["kind"], state=state_of(jobs_pb2.Job.State, r["status"]),
                     updated_at=at(r["updated_at"]))
    if r["progress"] is not None:
        s.progress = r["progress"]
    if r["message"]:
        s.message = r["message"]
    if r["machine"]:
        s.machine.name = r["machine"]


def _approval(x, out, k, r, at):
    from ..server.refkinds import approval_state
    out.approvals.add(id=f"apr_{k}", kind=state_of(approvals_pb2.Approval.Kind, r["kind"],
                                                                              "KIND_"),
                      state=state_of(approvals_pb2.Approval.State, approval_state(r)), summary=r["summary"],
                      person=member(r["person_id"]), expires_at=at(r["expires_at"]))


def _need_record(x, out, k, r, at):
    marks = {t: x.c.execute(f"SELECT version FROM {t} WHERE member_id = ? AND workspace_id = ? AND id = ?",
                            (x.p.member_id, x.w.id, k)).fetchone() for t in ("needs_seen", "needs_dismissed")}
    seen_v, gone_v = ((m[0] if m else 0) for m in (marks["needs_seen"], marks["needs_dismissed"]))
    s = out.need_records.add(id=k, state=state_of(attention_pb2.NeedRecord.State, r["state"]),
                             dismissed=gone_v >= r["version"] or (r["state"] == "done" and seen_v >= r["version"]))
    if r["title"]:
        s.title = r["title"]
    if r["app"]:
        s.app = r["app"]


def _terminal(x, out, k, r, at):
    s = out.terminals.add(id=f"term_{k}", machine=refs_pb2.MachineRef(name=r["machine"]),
                          kind=state_of(terminals_pb2.Terminal.Kind, r["kind"], "KIND_"), live=r["closed_at"] is None)
    if r["agent"]:
        s.agent.CopyFrom(member(r["agent"]))
    if r["folder"]:
        s.folder = r["folder"]


def _secret(x, out, k, r, at):
    from ..server import vault
    cur = r.get("current") or {}
    s = out.secrets.add(id=f"secret_{r['number']}", name=k, shared=k in vault.usable(x.c, [k], x.p.member_id),
                        status=state_of(secrets_pb2.SecretVersion.Status, cur.get("status"), "STATUS_"),
                        expired=bool(cur.get("expires_at") and cur["expires_at"] < __import__("time").time()))
    if cur.get("version") is not None:
        s.version = cur["version"]


def _milestone(x, out, k, r, at):
    from datetime import date
    s = out.milestones.add(id=f"ms_{k}", title=r["title"],
                           project=refs_pb2.ProjectRef(id=f"project_{r['project_id']}"))
    for f in ("target", "deadline"):
        if r[f]:
            d = date.fromisoformat(r[f])
            getattr(s, f).year, getattr(s, f).month, getattr(s, f).day = d.year, d.month, d.day


def _sprint(x, out, k, r, at):
    from datetime import date
    s = out.sprints.add(id=f"sprint_{k}", name=r["name"])
    for f in ("start", "finish"):
        d = date.fromisoformat(r[f])
        getattr(s, f).year, getattr(s, f).month, getattr(s, f).day = d.year, d.month, d.day


KIND_SUMMARY = {"machine": _machine, "run": _run, "extension": _extension, "pane": _pane, "call": _call, "job": _job,
                "approval": _approval, "need_record": _need_record, "terminal": _terminal, "secret": _secret,
                "milestone": _milestone, "sprint": _sprint}


def state_of(enum, word: str | None, prefix: str = "STATE_") -> int:
    """A state core keeps as a word (waiting) as its enum's value (STATE_WAITING); unspecified for one it doesn't
    know."""
    try:
        return enum.Value(prefix + (word or "").upper())
    except ValueError:
        return 0
