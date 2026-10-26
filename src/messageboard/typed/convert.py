"""What the conversation areas' typed calls share (TYPES-5): /v1's answers as the .proto's messages, and the Linked
summaries a response carries beside them (common.proto; James, 5918 [19400]), found from the ids its messages hold.

Linked is gathered by walking the response: every MemberId, ChannelId, ThreadId, PostId, FileId, TaskId, EpicId,
ProjectId, WorkflowId and WorkflowRunId in it gets its summary, once, unless the response holds that post, thread,
channel, member, workflow or run whole. Only what the reader can see is summarized (a post or thread in a channel of
theirs, an item or workflow of the workspace)."""

from __future__ import annotations

from collections import defaultdict

from google.protobuf import duration_pb2, timestamp_pb2

from pointman.v1 import (common_pb2, conversations_pb2, files_pb2, ids_pb2, people_pb2, projects_pb2, text_pb2,
                         workflows_pb2)

from ..server.v1.common import encode

ID_KINDS = {"pointman.v1.MemberId": "member", "pointman.v1.ChannelId": "channel", "pointman.v1.ThreadId": "thread",
            "pointman.v1.PostId": "post", "pointman.v1.FileId": "file", "pointman.v1.TaskId": "item",
            "pointman.v1.EpicId": "item", "pointman.v1.ProjectId": "item", "pointman.v1.WorkflowId": "workflow",
            "pointman.v1.WorkflowRunId": "workflow_run"}
WHOLE = {"pointman.v1.Post": "post", "pointman.v1.Thread": "thread", "pointman.v1.Channel": "channel",
         "pointman.v1.Member": "member", "pointman.v1.Workflow": "workflow", "pointman.v1.WorkflowRun": "workflow_run"}
LEVELS = {"task": ("task", ids_pb2.TaskId, "task"), "epic": ("epic", ids_pb2.EpicId, "epic"),
          "project": ("project", ids_pb2.ProjectId, "project"), "initiative": ("initiative", ids_pb2.InitiativeId, "init")}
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


def items(c, ids) -> dict[int, ids_pb2.ObjectId]:
    """Today's items (item_412) as the typed id their level gives: task_412, epic_40, project_3, init_2."""
    ids = sorted({i for i in ids if i})
    out = {}
    for r in c.execute(f"SELECT id, level FROM items WHERE id IN ({marks(ids)})", ids) if ids else []:
        field, cls, prefix = LEVELS.get(r["level"], LEVELS["task"])
        out[r["id"]] = ids_pb2.ObjectId(**{field: cls(value=f"{prefix}_{r['id']}")})
    return out


def item_ref(o: ids_pb2.ObjectId) -> projects_pb2.ItemRef:
    """An item's ObjectId as projects.proto's ItemRef."""
    kind = o.WhichOneof("kind")
    return projects_pb2.ItemRef(**{kind: getattr(o, kind)})


def members_by_handle(c, handles) -> dict[str, int]:
    handles = sorted({h.lstrip("@").lower() for h in handles if h})
    return {r["handle"]: r["id"] for r in c.execute(
        f"SELECT id, handle FROM members WHERE handle IN ({marks(handles)})", handles)} if handles else {}


def member(n: int | str | None) -> ids_pb2.MemberId | None:
    if n is None:
        return None
    return ids_pb2.MemberId(value=n if isinstance(n, str) else encode("member", n))


# ---------------------------------------------------------------- channels and threads


def channel_pb(o, w) -> conversations_pb2.Channel:
    """/v1's ChannelOut as a Channel."""
    out = conversations_pb2.Channel(
        id=ids_pb2.ChannelId(value=o.id), workspace=ids_pb2.WorkspaceId(value=encode("workspace", w.id)),
        kind=conversations_pb2.Channel.KIND_DM if o.kind == "dm" else conversations_pb2.Channel.KIND_CHANNEL,
        members=[ids_pb2.MemberId(value=m.id) for m in o.members or []], unread=o.unread, mentions=o.mentions,
        thread_count=o.thread_count)
    if o.name is not None:
        out.name = o.name
    if o.topic:
        out.topic = o.topic
    if o.last_post_at:
        out.last_post_at.CopyFrom(stamp(o.last_post_at))
    if o.latest_thread:
        out.latest_thread.value = o.latest_thread.id
    if o.last_post:
        out.last_post.value = o.last_post.id
    return out


def thread_pb(o, about: dict[int, ids_pb2.ObjectId]) -> conversations_pb2.Thread:
    """/v1's ThreadOut as a Thread; `about`: items' typed ids (items())."""
    out = conversations_pb2.Thread(id=ids_pb2.ThreadId(value=o.id), channel=ids_pb2.ChannelId(value=o.channel),
                                   title=o.title or "", created_at=stamp(o.created_at), replies=o.replies,
                                   file_count=o.file_count, unread=o.unread, mentions=o.mentions)
    if o.started_by:
        out.started_by.value = o.started_by.id
    if o.last_post_at:
        out.last_post_at.CopyFrom(stamp(o.last_post_at))
    if o.item and number(o.item.id) in about:
        out.item.CopyFrom(about[number(o.item.id)])
    if o.preview:
        out.preview = o.preview
    if o.last_post:
        out.last_post.value = o.last_post.id
    if o.first_file:
        out.first_file.value = o.first_file.id
    if o.read_through:
        out.read_through.value = o.read_through
    if o.sync is not None:   # a folder that posts into it: its row's folder line
        out.sync.path, out.sync.paused = o.sync.path, o.sync.paused
        if o.sync.id:
            out.sync.id.value = o.sync.id
    if o.archived_at:
        out.archived_at.CopyFrom(stamp(o.archived_at))
    if o.archived_by:
        out.archived_by.value = o.archived_by.id
    return out


def threads_pb(c, outs) -> list[conversations_pb2.Thread]:
    about = items(c, [number(o.item.id) for o in outs if o.item])
    return [thread_pb(o, about) for o in outs]


def presence_pb(outs) -> list[conversations_pb2.Presence]:
    return [conversations_pb2.Presence(
        member=ids_pb2.MemberId(value=o.member.id), state=conversations_pb2.Presence.State.Value(f"STATE_{o.state.upper()}"),
        working=o.working, **({"doing": o.doing} if o.doing else {}), **({"until": stamp(o.until)} if o.until else {}))
        for o in outs]


def status_pb(outs) -> list[conversations_pb2.StatusLine]:
    out = []
    for o in outs:
        line = conversations_pb2.StatusLine(
            member=ids_pb2.MemberId(value=o.member.id),
            state=conversations_pb2.StatusLine.State.Value(f"STATE_{o.state.upper()}"), since=stamp(o.since),
            waiting_on=[ids_pb2.MemberId(value=m.id) for m in o.waiting_on])
        if o.doing:
            line.doing = o.doing
        if o.last_active_at:
            line.last_active_at.CopyFrom(stamp(o.last_active_at))
        if o.expect_by:
            line.expect_by.CopyFrom(stamp(o.expect_by))
        if o.run:
            line.run.value = o.run
        if o.thread:
            line.thread.value = o.thread
        out.append(line)
    return out


# ---------------------------------------------------------------- what's around a post


OBJECTS = {"person": ("member", ids_pb2.MemberId), "agent": ("member", ids_pb2.MemberId),
           "channel": ("channel", ids_pb2.ChannelId), "thread": ("thread", ids_pb2.ThreadId),
           "post": ("post", ids_pb2.PostId), "file": ("file", ids_pb2.FileId), "run": ("run", ids_pb2.RunId),
           "sprint": ("sprint", ids_pb2.SprintId), "machine": ("machine", ids_pb2.MachineId),
           "workflow": ("workflow", ids_pb2.WorkflowId), "workflow_run": ("workflow_run", ids_pb2.WorkflowRunId)}
STATES = {"open": text_pb2.TextRef.STATE_OPEN, "done": text_pb2.TextRef.STATE_DONE,
          "missing": text_pb2.TextRef.STATE_MISSING, "no_access": text_pb2.TextRef.STATE_NO_ACCESS}


def text_ref_pb(r, block: ids_pb2.BlockId | None, about: dict[int, ids_pb2.ObjectId]) -> text_pb2.TextRef:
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
        out.object.milestone.value = f"ms_{number(ident)}"
    elif kind == "link":
        out.object.url = r.ref.url or ident
    elif kind in OBJECTS and ident:
        field, cls = OBJECTS[kind]
        getattr(out.object, field).CopyFrom(cls(value=ident))
    labelled(out, r.ref.label)
    return out


def labelled(out: text_pb2.TextRef, label: str | None) -> None:
    """A ref's label where no summary in Linked says it (a link, a kind with no id type yet), unless it's the words."""
    if label and label != out.written and out.object.WhichOneof("kind") in (None, "url"):
        out.label = label


def activity_pb(q, by_handle: dict[str, int], about: dict[int, ids_pb2.ObjectId],
                block: ids_pb2.BlockId | None) -> conversations_pb2.PostActivity:
    """What's around /v1's PostOut: reactions, its side thread, your pin, what its words name (`block`: its text's)."""
    out = conversations_pb2.PostActivity(post=ids_pb2.PostId(value=q.id))
    for r in q.reactions:
        out.reactions.add(emoji=r.emoji, by=[member(by_handle[h]) for h in r.by if h in by_handle])
    if q.side:
        s = out.side
        s.count, s.unread = q.side.count, q.side.unread
        s.people.extend(member(by_handle[h]) for h in q.side.people if h in by_handle)
        if q.side.last_id:
            s.last.value = q.side.last_id
        if q.side.last_at:
            s.last_at.CopyFrom(stamp(q.side.last_at))
    if q.pinned:
        out.pinned = conversations_pb2.PostActivity.Pinned.Value(f"PINNED_{q.pinned.upper()}")
    out.refs.extend(text_ref_pb(r, block, about) for r in q.refs)
    return out


def handles_of(qs) -> set[str]:
    """The handles /v1's posts name in their reactions, side threads and extension answers: one lookup for all."""
    return ({h for q in qs for r in q.reactions for h in r.by} | {h for q in qs if q.side for h in q.side.people}
            | {q.extension.get(k) for q in qs if q.extension for k in ("asked_by", "tapped_by") if q.extension.get(k)})


def items_of(qs) -> list[int]:
    """The items /v1's posts are about or name in their words."""
    return [number(i.id) for q in qs for i in q.items] + [number(r.ref.id) for q in qs for r in q.refs
                                                         if r.ref.kind in ("item", "project")]


# ---------------------------------------------------------------- Linked


def walk(m, found: dict, present: dict) -> None:
    kind = WHOLE.get(m.DESCRIPTOR.full_name)
    if kind and m.HasField("id"):
        present[kind].add(m.id.value)
    fields = m.DESCRIPTOR.fields_by_name   # a file at a version (a pinned FileRef, a ThreadFile): that version's summary
    if ("file" in fields and "version" in fields and fields["file"].message_type is not None
            and fields["file"].message_type.full_name == "pointman.v1.FileId" and m.HasField("file")
            and m.HasField("version")):
        found["file_version"].add((m.file.value, m.version.value))
    for field, value in m.ListFields():
        t = field.message_type
        if t is None or t.GetOptions().map_entry or t.full_name.startswith("google."):
            continue
        for v in value if field.is_repeated else [value]:
            if t.full_name in ID_KINDS:
                found[ID_KINDS[t.full_name]].add(v.value)
            else:
                walk(v, found, present)


def file_summary(f) -> files_pb2.FileSummary:
    """/v1's AttachedFileOut as what a Files block draws: its version's main rendition and every rendition."""
    from .files import rendition_pb

    out = files_pb2.FileSummary(id=ids_pb2.FileId(value=f.id), name=f.name, kind=f.kind,
                                renditions=[rendition_pb(r) for r in f.renditions])
    if f.thumb_url:
        out.thumb_url = f.thumb_url
    if f.version:
        out.version.value = f.version
    if f.number is not None:
        out.number = f.number
    if (main := next((r for r in f.renditions if f.url and r.url == f.url), None)) is not None:
        out.main.CopyFrom(rendition_pb(main))
    if f.page_url:
        out.page_url = f.page_url
    return out


def seen(w, me: int) -> tuple[str, tuple]:
    """A channel `ch` the reader can see in this workspace, as SQL and its arguments."""
    return ("""ch.workspace_id = ? AND ch.deleted_at IS NULL
               AND (ch.kind = 'channel' OR ch.id IN (SELECT channel_id FROM channel_members WHERE member_id = ?))""",
            (w.id, me))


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
    posts = sorted({number(p) for p in found["post"] - present["post"]} - {None})
    for r in c.execute(f"""SELECT m.id, m.thread_id, m.author_id, m.body, m.created_at FROM messages m
                           JOIN channels ch ON ch.id = m.channel_id
                           WHERE m.id IN ({marks(posts)}) AND m.deleted = 0 AND {where} ORDER BY m.id""",
                       (*posts, *args)) if posts else []:
        out.posts.add(id=ids_pb2.PostId(value=encode("post", r["id"])),
                      thread=ids_pb2.ThreadId(value=encode("thread", r["thread_id"] or r["id"])),
                      author=member(r["author_id"]), preview=preview(r["body"]), created_at=stamp(r["created_at"]))
        found["member"].add(encode("member", r["author_id"]))
        found["thread"].add(encode("thread", r["thread_id"] or r["id"]))
    threads = sorted({number(t) for t in found["thread"] - present["thread"]} - {None})
    for r in c.execute(f"""SELECT m.id, m.title, m.channel_id FROM messages m JOIN channels ch ON ch.id = m.channel_id
                           WHERE m.id IN ({marks(threads)}) AND m.thread_id IS NULL AND m.deleted = 0 AND {where}
                           ORDER BY m.id""", (*threads, *args)) if threads else []:
        out.threads.add(id=ids_pb2.ThreadId(value=encode("thread", r["id"])), title=r["title"] or "",
                        channel=ids_pb2.ChannelId(value=encode("channel", r["channel_id"])))
        found["channel"].add(encode("channel", r["channel_id"]))
    channels = sorted({number(ch) for ch in found["channel"] - present["channel"]} - {None})
    for r in c.execute(f"SELECT ch.id, ch.kind, ch.name FROM channels ch WHERE ch.id IN ({marks(channels)}) AND {where} "
                       f"ORDER BY ch.id", (*channels, *args)) if channels else []:
        s = out.channels.add(id=ids_pb2.ChannelId(value=encode("channel", r["id"])),
                             kind=conversations_pb2.Channel.KIND_DM if r["kind"] == "dm"
                             else conversations_pb2.Channel.KIND_CHANNEL)
        if r["name"]:
            s.name = r["name"]
    # a member of the workspace, or one who wrote something here the reader can see (someone taken out of it since:
    # their old posts still say who wrote them), never anyone else a stray id names
    people = sorted({number(m) for m in found["member"] - present["member"]} - {None})
    sign = getattr(getattr(x, "ctx", None), "media_url", None)     # core's signer, for their pictures
    for r in c.execute(f"""SELECT m.id, m.kind, m.handle, m.name, m.avatar_sha FROM members m
                           WHERE m.id IN ({marks(people)})
                           AND (m.id IN (SELECT member_id FROM workspace_members WHERE workspace_id = ?)
                                OR EXISTS (SELECT 1 FROM messages wrote JOIN channels ch ON ch.id = wrote.channel_id
                                           WHERE wrote.author_id = m.id AND wrote.deleted = 0 AND {where}))
                           ORDER BY m.id""", (*people, w.id, *args)) if people else []:
        s = out.members.add(id=member(r["id"]), handle=r["handle"], name=r["name"], kind=member_kind(r["kind"]))
        if sign is not None and r["avatar_sha"]:      # their picture, as /v1's author_out signs it; unset: initials
            s.avatar_url = sign(r["avatar_sha"], "avatar.webp")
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
    for r in c.execute(f"""SELECT id, level, kind, ref, title, state, category FROM items
                           WHERE id IN ({marks(item_ids)}) AND workspace_id = ? ORDER BY id""",
                       (*item_ids, w.id)) if item_ids else []:
        state = projects_pb2.State(kind=r["kind"], name=r["state"],
                                   category=projects_pb2.Category.Value(f"CATEGORY_{r['category'].upper()}"))
        if r["level"] == "task":
            out.tasks.add(id=ids_pb2.TaskId(value=f"task_{r['id']}"), ref=r["ref"] or "", title=r["title"], state=state)
        elif r["level"] == "epic":
            out.epics.add(id=ids_pb2.EpicId(value=f"epic_{r['id']}"), ref=r["ref"] or "", title=r["title"], state=state)
        elif r["level"] == "project":
            out.projects.add(id=ids_pb2.ProjectId(value=f"project_{r['id']}"), key=r["ref"] or "", title=r["title"])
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
        s = out.workflows.add(id=ids_pb2.WorkflowId(value=f"flow_{r['id']}"), name=r["name"], title=title(r),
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
        out.workflow_runs.add(id=ids_pb2.WorkflowRunId(value=f"flowrun_{r['id']}"),
                              workflow=ids_pb2.WorkflowId(value=f"flow_{r['workflow_id']}"), title=title(r),
                              state=state_of(Run.State, r["state"]), at=stamp(r["updated_at"]))


def state_of(enum, word: str | None) -> int:
    """A state core keeps as a word (waiting) as its enum's value (STATE_WAITING); unspecified for one it doesn't
    know."""
    try:
        return enum.Value("STATE_" + (word or "").upper())
    except ValueError:
        return 0
