"""conversations_service.proto's and posts_service.proto's calls beside posts' own (TYPES-5): channels, DMs, threads,
their pins and files, search, commands, a post's edits, reactions, decisions and buttons. Each is today's /v1 route
function underneath, its answer as the .proto's messages with the summaries of what it links (convert.linked)."""

from __future__ import annotations

from pointman.v1 import blocks_pb2, conversations_pb2, conversations_service_pb2 as cs, ids_pb2
from pointman.v1 import posts_service_pb2 as ps

from ..server import board, db as core_db, github_watch
from ..server.v1 import commands as v1_commands, conversations as v1_conv
from ..server.v1.common import ApiError, decode, not_found
from ..server.v1.models import (Answer, ChannelChanges, CommandRun, NewChannel, NewDM, NewThread, Settle,
                                ThreadChanges, ThreadOut)
from . import blockrows, convert
from .agents import available_pb, run_pb
from .v1bits import checked
from .convert import number, stamp
from .posts import item_key, posts_pb
from .routes import Call


def page_of(req, default: int, most: int) -> tuple[str | None, int]:
    after = req.page.after if req.page.HasField("after") else None
    limit = req.page.limit if req.page.HasField("limit") else default
    if not 1 <= limit <= most:
        raise ApiError(422, "invalid_request", f"page.limit: 1 to {most}")
    return after, limit


# ---------------------------------------------------------------- channels and DMs


def channel_out(x: Call, channel) -> tuple:
    out = convert.channel_pb(channel, x.w)
    return out, convert.linked(x, out)


def ListChannels(req: cs.ListChannelsRequest, x: Call) -> cs.ListChannelsResponse:
    out = cs.ListChannelsResponse(channels=[convert.channel_pb(ch, x.w)
                                            for ch in v1_conv.list_channels(w=x.w, p=x.p, c=x.c, x=x.ctx)])
    out.linked.CopyFrom(convert.linked(x, out))
    return out


def GetChannel(req: cs.GetChannelRequest, x: Call) -> cs.GetChannelResponse:
    row = v1_conv.visible(x.c, x.w, x.p, decode("channel", req.channel.value))
    channel, linked = channel_out(x, v1_conv.channel_listing(x.c, x.w, x.p, x.ctx, row["id"]))
    return cs.GetChannelResponse(channel=channel, linked=linked)


def CreateChannel(req: cs.CreateChannelRequest, x: Call) -> cs.CreateChannelResponse:
    body = NewChannel(name=req.name, topic=req.topic if req.HasField("topic") else None)
    channel, linked = channel_out(x, v1_conv.new_channel(body, w=x.w, p=x.p, c=x.c, x=x.ctx))
    return cs.CreateChannelResponse(channel=channel, linked=linked)


def UpdateChannel(req: cs.UpdateChannelRequest, x: Call) -> cs.UpdateChannelResponse:
    channel, linked = channel_out(x, v1_conv.edit_channel(req.channel.value, ChannelChanges(name=req.name),
                                                          w=x.w, p=x.p, c=x.c, x=x.ctx))
    return cs.UpdateChannelResponse(channel=channel, linked=linked)


def DeleteChannel(req: cs.DeleteChannelRequest, x: Call) -> cs.DeleteChannelResponse:
    v1_conv.delete_channel(req.channel.value, w=x.w, p=x.p, c=x.c)
    return cs.DeleteChannelResponse()


def RestoreChannel(req: cs.RestoreChannelRequest, x: Call) -> cs.RestoreChannelResponse:
    channel, linked = channel_out(x, v1_conv.restore_channel(req.channel.value, w=x.w, p=x.p, c=x.c, x=x.ctx))
    return cs.RestoreChannelResponse(channel=channel, linked=linked)


def OpenDm(req: cs.OpenDmRequest, x: Call) -> cs.OpenDmResponse:
    handles = []
    for m in req.members:   # /v1 takes handles: an id is its member's
        if m.WhichOneof("kind") == "handle":
            handles.append(m.handle.lstrip("@").lower())
            continue
        row = x.c.execute("SELECT handle FROM members WHERE id = ?", (decode("member", m.id.value),)).fetchone()
        if row is None:
            raise not_found("member")
        handles.append(row["handle"])
    channel, linked = channel_out(x, v1_conv.open_dm(NewDM(with_=handles), w=x.w, p=x.p, c=x.c, x=x.ctx))
    return cs.OpenDmResponse(channel=channel, linked=linked)


# ---------------------------------------------------------------- threads


def thread_out(x: Call, t) -> tuple:
    t = ThreadOut.model_validate(t) if isinstance(t, dict) else t
    [out] = convert.threads_pb(x.c, [t])
    return out, convert.linked(x, out)


def ListThreads(req: cs.ListThreadsRequest, x: Call) -> cs.ListThreadsResponse:
    after, limit = page_of(req, 30, 100)
    if req.WhichOneof("where") == "project":
        from ..server.v1.project_files import project_threads

        if after is not None:
            raise ApiError(422, "invalid_request", "a project's threads come in one page (at most 500)")
        p = req.project
        key = p.key if p.WhichOneof("kind") == "key" else "item_" + p.id.value.split("_", 1)[1]
        ids = [number(t.id) for t in project_threads(key, w=x.w, p=x.p, c=x.c).threads]
        rows = {r["id"]: r for r in x.c.execute(f"SELECT * FROM messages WHERE id IN ({convert.marks(ids)})",
                                                ids)} if ids else {}
        found, nxt = v1_conv.threads_out(x.c, x.ctx, x.p.member_id, [rows[i] for i in ids if i in rows]), None
    else:
        page = v1_conv.list_threads(req.channel.value, after, limit, w=x.w, p=x.p, c=x.c, x=x.ctx)
        found, nxt = page.items, page.next
    out = cs.ListThreadsResponse(threads=convert.threads_pb(x.c, found))
    out.linked.CopyFrom(convert.linked(x, out))
    if nxt:
        out.page.next = nxt
    return out


def pins_pb(c, pins) -> list[conversations_pb2.ThreadPin]:
    by_handle = convert.members_by_handle(c, [p.pinned_by for p in pins])
    out = []
    for p in pins:
        pin = conversations_pb2.ThreadPin(url=p.url, pinned_at=stamp(p.pinned_at))
        if p.title:
            pin.title = p.title
        if p.pinned_by.lower() in by_handle:
            pin.pinned_by.CopyFrom(convert.member(by_handle[p.pinned_by.lower()]))
        out.append(pin)
    return out


def GetThread(req: cs.GetThreadRequest, x: Call) -> cs.GetThreadResponse:
    include = ",".join(k for k, on in (("posts", req.include_posts), ("pins", req.include_pins),
                                        ("runs", req.include_runs), ("available", req.include_available)) if on) or None
    t = v1_conv.get_thread(req.thread.value, include, req.limit if req.HasField("limit") else 50,
                           w=x.w, p=x.p, c=x.c, x=x.ctx)
    [thread] = convert.threads_pb(x.c, [t])
    out = cs.GetThreadResponse(thread=thread, present=convert.presence_pb(t.present or []),
                               status=convert.status_pb(t.status or []))
    if req.include_posts:
        posts, activity = posts_pb(x.c, t.posts or [])
        out.posts.extend(posts)
        out.activity.extend(activity)
        if t.earlier:
            out.earlier = t.earlier
    if req.include_pins:
        out.pins.extend(pins_pb(x.c, t.pins or []))
    out.runs.extend(run_pb(x.c, r) for r in t.runs or [])
    out.available.extend(available_pb(a) for a in t.available or [])
    out.linked.CopyFrom(convert.linked(x, out))
    return out


def CreateThread(req: cs.CreateThreadRequest, x: Call) -> cs.CreateThreadResponse:
    """A title alone, or with a first post: its blocks checked and kept as rows (blockrows.py), as CreatePost's."""
    text, attachments = blockrows.check(x, req.blocks) if req.blocks else ("", [])
    body = checked(NewThread, title=req.title, text=text, files=[f"file_{a}" for a, _ in attachments],
                   item=item_key(req.task) if req.HasField("task") else None)
    thread, linked = thread_out(x, v1_conv.post_thread(
        req.channel.value, body, x.request, req.request_id if req.HasField("request_id") else None, x.w, x.p, x.c,
        x.ctx, attachments=attachments, then=(lambda mid: blockrows.write(x.c, mid, req.blocks)) if req.blocks else None))
    return cs.CreateThreadResponse(thread=thread, linked=linked)


def UpdateThread(req: cs.UpdateThreadRequest, x: Call) -> cs.UpdateThreadResponse:
    thread, linked = thread_out(x, v1_conv.rename_thread(req.thread.value, ThreadChanges(title=req.title),
                                                         w=x.w, p=x.p, c=x.c, x=x.ctx))
    return cs.UpdateThreadResponse(thread=thread, linked=linked)


def ListThreadPins(req: cs.ListThreadPinsRequest, x: Call) -> cs.ListThreadPinsResponse:
    out = cs.ListThreadPinsResponse(thread_pins=pins_pb(x.c, v1_conv.list_pins(req.thread.value, w=x.w, p=x.p, c=x.c)))
    out.linked.CopyFrom(convert.linked(x, out))
    return out


def ListThreadFiles(req: cs.ListThreadFilesRequest, x: Call) -> cs.ListThreadFilesResponse:
    out = cs.ListThreadFilesResponse()
    for f in v1_conv.list_thread_files(req.thread.value, w=x.w, p=x.p, c=x.c, x=x.ctx):
        one = out.thread_files.add(post=ids_pb2.PostId(value=f.post), file=ids_pb2.FileId(value=f.file.id))
        if f.file.version:
            one.version.value = f.file.version
        if f.file.number is not None:
            one.number = f.file.number
        if f.timecode is not None:
            one.timecode.CopyFrom(convert.seconds(f.timecode))
    out.linked.CopyFrom(convert.linked(x, out))
    return out


# ---------------------------------------------------------------- search


def SearchPosts(req: ps.SearchPostsRequest, x: Call) -> ps.SearchPostsResponse:
    found = v1_conv.search(x.request, req.query, req.limit if req.HasField("limit") else 20, w=x.w, p=x.p, c=x.c)
    posts, activity = posts_pb(x.c, found.posts)
    about = convert.items(x.c, [number(i.id) for i in found.items])
    out = ps.SearchPostsResponse(posts=posts, activity=activity, threads=convert.threads_pb(x.c, found.threads),
                                 files=[ids_pb2.FileId(value=f.id) for f in found.files],
                                 items=[convert.item_ref(about[number(i.id)]) for i in found.items
                                        if number(i.id) in about])
    out.linked.CopyFrom(convert.linked(x, out))
    return out


def SearchThreads(req: cs.SearchThreadsRequest, x: Call) -> cs.SearchThreadsResponse:
    kinds = ",".join(cs.SearchThreadsRequest.Kind.Name(k).removeprefix("KIND_").lower()
                     for k in req.kinds if k) or "thread,item"
    found = v1_conv.search_ranked(x.request, req.query, req.limit if req.HasField("limit") else 20, kinds,
                                  w=x.w, p=x.p, c=x.c)
    threads = convert.threads_pb(x.c, [h.thread for h in found.results if h.kind == "thread" and h.thread])
    about = convert.items(x.c, [number(h.item.id) for h in found.results if h.kind == "item" and h.item])
    out, at = cs.SearchThreadsResponse(), iter(threads)
    for h in found.results:
        if h.kind == "thread" and h.thread:
            out.hits.add(score=h.score, thread=next(at))
        elif h.kind == "item" and h.item and number(h.item.id) in about:
            out.hits.add(score=h.score, item=convert.item_ref(about[number(h.item.id)]))
    out.linked.CopyFrom(convert.linked(x, out))
    return out


# ---------------------------------------------------------------- commands


def command_pb(o) -> conversations_pb2.Command:
    out = conversations_pb2.Command(name=o.name, usage=o.usage, summary=o.summary, private=o.private)
    if o.extension:
        out.extension = o.extension
    for v in o.verbs or []:
        verb = out.verbs.add(name=v["name"], summary=v.get("summary") or "")
        if v.get("form"):
            verb.form = v["form"]
    for a in o.args:
        arg = out.args.add(name=a.name, omittable=a.optional, rest=a.rest, choices=a.choices or [],
                           prefixes=a.prefixes or [], verbs=a.verbs or [])
        if a.hint:
            arg.hint = a.hint
        if a.flag:
            arg.flag = a.flag
        if a.choices_by:
            arg.choices_by.arg = a.choices_by["arg"]
            for value, choices in a.choices_by.get("values", {}).items():
                arg.choices_by.values[value].values.extend(choices)
    return out


def ListCommands(req: cs.ListCommandsRequest, x: Call) -> cs.ListCommandsResponse:
    return cs.ListCommandsResponse(commands=[command_pb(o) for o in v1_commands.list_commands(x.request, w=x.w,
                                                                                               p=x.p, c=x.c)])


def RunCommand(req: cs.RunCommandRequest, x: Call) -> cs.RunCommandResponse:
    text = f"/{req.command}" + (f" {req.args}" if req.args.strip() else "")
    body = CommandRun(text=text, thread=req.thread.value if req.HasField("thread") else None)
    r = v1_commands.run_command(body, x.request, w=x.w, p=x.p, c=x.c)
    out = cs.RunCommandResponse(reply=r.reply)
    if r.post:
        out.post.value = r.post
    if r.setup:
        out.setup.approval.value = r.setup["approval"]
        by_handle = convert.members_by_handle(x.c, r.setup.get("for", []))
        out.setup.decides.extend(convert.member(by_handle[h.lstrip("@").lower()]) for h in r.setup.get("for", [])
                                 if h.lstrip("@").lower() in by_handle)
    return out


# ---------------------------------------------------------------- a thread's watches of PRs' CI


def watch_pb(r) -> conversations_pb2.GithubWatch:
    out = conversations_pb2.GithubWatch(
        id=ids_pb2.GithubWatchId(value=f"ghw_{r['id']}"), thread=ids_pb2.ThreadId(value=f"thr_{r['thread_id']}"),
        repo=r["repo"], number=r["number"], sha=r["sha"] or "", asked_by=convert.member(r["member_id"]),
        created_at=stamp(r["created_at"]))
    if r["checked_at"]:
        out.checked_at.CopyFrom(stamp(r["checked_at"]))
    return out


def watching(x: Call, thread: str, *also: str, args=()) -> list:
    """The thread's open watches (github_watches), once the reader may see the thread."""
    root = v1_conv.thread_row(x.c, x.w, x.p, thread)
    return x.c.execute(f"SELECT * FROM github_watches WHERE thread_id = ? AND done_at IS NULL {' '.join(also)} ORDER BY id",
                       (root["id"], *args)).fetchall()


def noted(x: Call, thread: str, text: str) -> int:
    """A watch's change in the thread, as github_watch.py makes it: GitHub asked first, before the transaction (a
    slow GitHub mustn't hold the writer lock), then the change and its note. Returns the note's id."""
    root = v1_conv.thread_row(x.c, x.w, x.p, thread)
    try:
        asked = github_watch.ask(x.c, text, thread_id=root["id"])
        with core_db.transaction(x.c):
            return github_watch.run(x.c, x.p.member_id, text, thread_id=root["id"], asked=asked)
    except board.BoardError as e:
        raise ApiError(400, "invalid_request", str(e)) from None


def CreateGithubWatch(req: cs.CreateGithubWatchRequest, x: Call) -> cs.CreateGithubWatchResponse:
    """The thread watches the PR's CI (github_watch.py), and its note says so."""
    post = noted(x, req.thread.value, f"/github watch {req.pr}")
    out = cs.CreateGithubWatchResponse(post=ids_pb2.PostId(value=f"post_{post}"))
    asked = (core_db.loads(x.c.execute("SELECT meta FROM messages WHERE id = ?", (post,)).fetchone()["meta"], {})
             or {}).get("github_watch") or {}
    made = watching(x, req.thread.value, "AND member_id = ? AND LOWER(repo) = LOWER(?) AND number = ?",
                    args=(x.p.member_id, asked.get("repo") or "", asked.get("number") or 0))
    if made:            # (none when its CI had already finished: the note says how)
        out.github_watch.CopyFrom(watch_pb(made[-1]))
    out.linked.CopyFrom(convert.linked(x, out))
    return out


def ListGithubWatches(req: cs.ListGithubWatchesRequest, x: Call) -> cs.ListGithubWatchesResponse:
    out = cs.ListGithubWatchesResponse(github_watches=[watch_pb(r) for r in watching(x, req.thread.value)])
    out.linked.CopyFrom(convert.linked(x, out))
    return out


def DeleteGithubWatch(req: cs.DeleteGithubWatchRequest, x: Call) -> cs.DeleteGithubWatchResponse:
    """The thread stops watching that PR, for everyone, and its note says so."""
    found = watching(x, req.thread.value, "AND id = ?", args=(number(req.github_watch.value),))
    if not found:
        raise not_found("github watch")
    w = found[0]
    post = noted(x, req.thread.value, f"/github unwatch {w['repo']}#{w['number']}")
    return cs.DeleteGithubWatchResponse(post=ids_pb2.PostId(value=f"post_{post}"))


# ---------------------------------------------------------------- a post's edits, reactions, decisions, buttons


def UpdatePost(req: ps.UpdatePostRequest, x: Call) -> ps.UpdatePostResponse:
    """Its blocks replaced whole (blockrows.change): a block given with its id keeps it."""
    blockrows.change(x, req.post.value, lambda _blocks, _placeholders: list(req.blocks))
    [post], _ = posts_pb(x.c, [v1_conv.get_post(req.post.value, w=x.w, p=x.p, c=x.c, x=x.ctx).post])
    return ps.UpdatePostResponse(post=post, linked=convert.linked(x, post))


def reaction(x: Call, post: str, emoji: str) -> conversations_pb2.Reaction:
    rows = x.c.execute("SELECT member_id FROM reactions WHERE message_id = ? AND emoji = ? ORDER BY created_at, member_id",
                       (decode("post", post), emoji.strip())).fetchall()
    return conversations_pb2.Reaction(emoji=emoji.strip(), by=[convert.member(r["member_id"]) for r in rows])


def CreateReaction(req: ps.CreateReactionRequest, x: Call) -> ps.CreateReactionResponse:
    v1_conv.add_reaction(req.post.value, req.emoji, w=x.w, p=x.p, c=x.c)
    out = ps.CreateReactionResponse(reaction=reaction(x, req.post.value, req.emoji))
    out.linked.CopyFrom(convert.linked(x, out))
    return out


def DeleteReaction(req: ps.DeleteReactionRequest, x: Call) -> ps.DeleteReactionResponse:
    v1_conv.remove_reaction(req.post.value, req.emoji, w=x.w, p=x.p, c=x.c)
    return ps.DeleteReactionResponse()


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


def AnswerDecision(req: ps.AnswerDecisionRequest, x: Call) -> ps.AnswerDecisionResponse:
    body = Answer(choice=req.choice if req.WhichOneof("answer") == "choice" else None,
                  text=req.text if req.WhichOneof("answer") == "text" else None)
    r = v1_conv.answer_decision(req.decision.value, body, w=x.w, p=x.p, c=x.c, x=x.ctx)
    [reply], _ = posts_pb(x.c, [r.reply])
    out = ps.AnswerDecisionResponse(reply=reply, ask=ask_pb(x.c, r.decision))
    out.linked.CopyFrom(convert.linked(x, out))
    return out


def SettleDecision(req: ps.SettleDecisionRequest, x: Call) -> ps.SettleDecisionResponse:
    body = Settle(choice=req.choice if req.WhichOneof("outcome") == "choice" else None,
                  text=req.text if req.WhichOneof("outcome") == "text" else None)
    d = v1_conv.settle_decision(req.decision.value, body, w=x.w, p=x.p, c=x.c)
    out = ps.SettleDecisionResponse(ask=ask_pb(x.c, d))
    out.linked.CopyFrom(convert.linked(x, out))
    return out


def TapAction(req: ps.TapActionRequest, x: Call) -> ps.TapActionResponse:
    q = v1_conv.tap_action(req.post.value, req.action, x.request, w=x.w, p=x.p, c=x.c, x=x.ctx)
    [post], _ = posts_pb(x.c, [q])
    return ps.TapActionResponse(post=post, linked=convert.linked(x, post))


IMPLS = {
    **{f"ChannelService.{fn.__name__}": fn for fn in (ListChannels, GetChannel, CreateChannel, UpdateChannel,
                                                       DeleteChannel, RestoreChannel)},
    "DmService.OpenDm": OpenDm,
    **{f"ThreadService.{fn.__name__}": fn for fn in (ListThreads, GetThread, CreateThread, UpdateThread,
                                                      SearchThreads)},
    "ThreadPinService.ListThreadPins": ListThreadPins,
    "ThreadFileService.ListThreadFiles": ListThreadFiles,
    "CommandService.ListCommands": ListCommands,
    "CommandService.RunCommand": RunCommand,
    "GithubWatchService.CreateGithubWatch": CreateGithubWatch,
    "GithubWatchService.ListGithubWatches": ListGithubWatches,
    "GithubWatchService.DeleteGithubWatch": DeleteGithubWatch,
    "PostService.UpdatePost": UpdatePost,
    "PostService.SearchPosts": SearchPosts,
    "ReactionService.CreateReaction": CreateReaction,
    "ReactionService.DeleteReaction": DeleteReaction,
    "DecisionService.AnswerDecision": AnswerDecision,
    "DecisionService.SettleDecision": SettleDecision,
    "ActionService.TapAction": TapAction,
}
