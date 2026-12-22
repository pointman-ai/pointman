"""conversations_service.proto's and posts_service.proto's calls beside posts' own (TYPES-5): channels, DMs, threads,
groups, channels' pins and files, search, commands, a post's edits, reactions, decisions and buttons. Each is today's /v1 route
function underneath, its answer as the .proto's messages with the summaries of what it links (convert.linked)."""

from __future__ import annotations

from pointman.v1 import blocks_pb2, conversations_pb2, conversations_service_pb2 as cs, refs_pb2
from pointman.v1 import posts_service_pb2 as ps

from ..server import board, db as core_db, github_watch, robots
from ..server.v1 import commands as v1_commands, conversations as v1_conv
from ..server.v1.common import CODES, ApiError, decode, encode, not_found
from ..server.v1.models import (Answer, ChannelChanges, ChannelMove, ChannelOut, CommandRun, GroupChanges, NewChannel,
                                NewDM, NewGroup, Settle)
from . import blockrows, convert
from .agents import available_pb, run_pb
from .v1bits import checked
from .convert import number, stamp
from .posts import extras, item_key, node_post, posts_pb
from .routes import Call


def page_of(req, default: int, most: int) -> tuple[str | None, int]:
    after = req.page.after if req.page.HasField("after") else None
    limit = req.page.limit if req.page.HasField("limit") else default
    if not 1 <= limit <= most:
        raise ApiError(422, "invalid_request", f"page.limit: 1 to {most}")
    return after, limit


# ---------------------------------------------------------------- channels and DMs (ChannelService, DmService)


def channel_out(x: Call, channel) -> tuple:
    [out] = convert.channels_pb(x.c, [channel], x.w)
    return out, convert.linked(x, out)


def channels_page(x: Call, page, out):
    out.channels.extend(convert.channels_pb(x.c, page.items, x.w))
    out.linked.CopyFrom(convert.linked(x, out))
    if page.next:
        out.page.next = page.next
    return out


def ListChannels(req: cs.ListChannelsRequest, x: Call) -> cs.ListChannelsResponse:
    after, limit = page_of(req, 200, 500)
    kind = {conversations_pb2.Channel.KIND_CHANNEL: "channel", conversations_pb2.Channel.KIND_DM: "dm"}.get(req.kind)
    page = v1_conv.list_channels(after, limit, group=req.group.id if req.HasField("group") else None,
                                 item=item_key(req.item) if req.HasField("item") else None, kind=kind,
                                 archived=req.archived, w=x.w, p=x.p, c=x.c, x=x.ctx)
    return channels_page(x, page, cs.ListChannelsResponse())


def BrowseChannels(req: cs.BrowseChannelsRequest, x: Call) -> cs.BrowseChannelsResponse:
    after, limit = page_of(req, 50, 200)
    page = v1_conv.browse_channels(req.query or None, after, limit, w=x.w, p=x.p, c=x.c, x=x.ctx)
    return channels_page(x, page, cs.BrowseChannelsResponse())


def pins_pb(c, pins) -> list[conversations_pb2.ChannelPin]:
    by_handle = convert.members_by_handle(c, [p.pinned_by for p in pins])
    out = []
    for p in pins:
        pin = conversations_pb2.ChannelPin(url=p.url, pinned_at=stamp(p.pinned_at))
        if p.title:
            pin.title = p.title
        if p.pinned_by.lower() in by_handle:
            pin.pinned_by.CopyFrom(convert.member(by_handle[p.pinned_by.lower()]))
        out.append(pin)
    return out


def GetChannel(req: cs.GetChannelRequest, x: Call) -> cs.GetChannelResponse:
    include = ",".join(k for k, on in (("posts", req.include_posts), ("pins", req.include_pins),
                                        ("runs", req.include_runs), ("available", req.include_available)) if on) or None
    ch = v1_conv.get_channel(req.channel.id, include, req.limit if req.HasField("limit") else 50,
                             w=x.w, p=x.p, c=x.c, x=x.ctx)
    out = cs.GetChannelResponse(channel=convert.channels_pb(x.c, [ch], x.w)[0], present=convert.presence_pb(ch.present or []),
                                status=convert.status_pb(ch.status or []))
    if req.include_posts:
        posts, activity = posts_pb(x.c, ch.posts or [])
        out.posts.extend(posts)
        out.activity.extend(activity)
        if ch.earlier:
            out.earlier = ch.earlier
    if req.include_pins:
        out.pins.extend(pins_pb(x.c, ch.pins or []))
    out.runs.extend(run_pb(x.c, r) for r in ch.runs or [])
    out.available.extend(available_pb(a) for a in ch.available or [])
    out.linked.CopyFrom(convert.linked(x, out))
    return out


def CreateChannel(req: cs.CreateChannelRequest, x: Call) -> cs.CreateChannelResponse:
    """A channel, with a first post when it has blocks: checked and kept as rows (blockrows.py), and its needs and
    promise, as CreatePost's (posts.extras)."""
    text, attachments = blockrows.check(x, req.blocks) if req.blocks else ("", [])
    body = checked(NewChannel, name=req.name, topic=req.topic if req.HasField("topic") else None, text=text,
                   files=[f"file_{a}" for a, _ in attachments], item=item_key(req.item) if req.HasField("item") else None)
    made = v1_conv.make_channel(body, x.request, req.request_id if req.HasField("request_id") else None, x.w, x.p,
                                x.c, x.ctx, attachments=attachments, rows=list(req.blocks) if req.blocks else None,
                                then=extras(x, req))
    channel, linked = channel_out(x, ChannelOut.model_validate(made) if isinstance(made, dict) else made)
    return cs.CreateChannelResponse(channel=channel, linked=linked)


def UpdateChannel(req: cs.UpdateChannelRequest, x: Call) -> cs.UpdateChannelResponse:
    """Only what update_mask names changes (name, topic, item); a topic or an item named but not given goes."""
    paths = set(req.update_mask.paths) or {k for k in ("name", "topic", "item") if req.HasField(k)}
    if paths - {"name", "topic", "item"}:
        raise ApiError(422, "invalid_request", "update_mask: name, topic, item")
    body = ChannelChanges(name=req.name if "name" in paths else None,
                          topic=(req.topic if req.HasField("topic") else "") if "topic" in paths else None,
                          item=(item_key(req.item) if req.HasField("item") else "") if "item" in paths else None)
    channel, linked = channel_out(x, v1_conv.edit_channel(req.channel.id, body, w=x.w, p=x.p, c=x.c, x=x.ctx))
    return cs.UpdateChannelResponse(channel=channel, linked=linked)


def ArchiveChannel(req: cs.ArchiveChannelRequest, x: Call) -> cs.ArchiveChannelResponse:
    channel, linked = channel_out(x, v1_conv.archive_channel(req.channel.id, archive=True, w=x.w, p=x.p, c=x.c,
                                                             x=x.ctx))
    return cs.ArchiveChannelResponse(channel=channel, linked=linked)


def RestoreChannel(req: cs.RestoreChannelRequest, x: Call) -> cs.RestoreChannelResponse:
    channel, linked = channel_out(x, v1_conv.archive_channel(req.channel.id, archive=False, w=x.w, p=x.p, c=x.c,
                                                             x=x.ctx))
    return cs.RestoreChannelResponse(channel=channel, linked=linked)


def JoinChannel(req: cs.JoinChannelRequest, x: Call) -> cs.JoinChannelResponse:
    channel, linked = channel_out(x, v1_conv.join_channel(req.channel.id, w=x.w, p=x.p, c=x.c, x=x.ctx))
    return cs.JoinChannelResponse(channel=channel, linked=linked)


def LeaveChannel(req: cs.LeaveChannelRequest, x: Call) -> cs.LeaveChannelResponse:
    v1_conv.leave_channel(req.channel.id, w=x.w, p=x.p, c=x.c)
    return cs.LeaveChannelResponse()


def ListChannelMembers(req: cs.ListChannelMembersRequest, x: Call) -> cs.ListChannelMembersResponse:
    after, limit = page_of(req, 200, 500)
    page = v1_conv.list_channel_members(req.channel.id, after, limit, w=x.w, p=x.p, c=x.c, x=x.ctx)
    out = cs.ListChannelMembersResponse(members=[conversations_pb2.ChannelMember(
        member=convert.member(decode("member", m.member.id)), joined_at=stamp(m.joined_at)) for m in page.items])
    out.linked.CopyFrom(convert.linked(x, out))
    if page.next:
        out.page.next = page.next
    return out


def OpenDm(req: cs.OpenDmRequest, x: Call) -> cs.OpenDmResponse:
    handles = []
    for m in req.members:   # /v1 takes handles: an id is its member's
        if m.name:
            handles.append(m.name.lower())
            continue
        row = x.c.execute("SELECT handle FROM members WHERE id = ?", (decode("member", m.id),)).fetchone()
        if row is None:
            raise not_found("member")
        handles.append(row["handle"])
    channel, linked = channel_out(x, v1_conv.open_dm(NewDM(with_=handles), w=x.w, p=x.p, c=x.c, x=x.ctx))
    return cs.OpenDmResponse(channel=channel, linked=linked)


def ListChannelPins(req: cs.ListChannelPinsRequest, x: Call) -> cs.ListChannelPinsResponse:
    out = cs.ListChannelPinsResponse(channel_pins=pins_pb(x.c, v1_conv.list_pins(req.channel.id, w=x.w, p=x.p, c=x.c)))
    out.linked.CopyFrom(convert.linked(x, out))
    return out


def ListChannelFiles(req: cs.ListChannelFilesRequest, x: Call) -> cs.ListChannelFilesResponse:
    out = cs.ListChannelFilesResponse()
    for f in v1_conv.list_channel_files(req.channel.id, w=x.w, p=x.p, c=x.c, x=x.ctx):
        one = out.channel_files.add(post=refs_pb2.PostRef(id=f.post), file=refs_pb2.FileRef(id=f.file.id))
        if f.file.version:
            one.version.id = f.file.version
        if f.file.number is not None:
            one.number = f.file.number
        if f.timecode is not None:
            one.timecode.CopyFrom(convert.seconds(f.timecode))
    out.linked.CopyFrom(convert.linked(x, out))
    return out


# ---------------------------------------------------------------- threads (ThreadService)


def GetThread(req: cs.GetThreadRequest, x: Call) -> cs.GetThreadResponse:
    t = v1_conv.get_thread(req.post.id, w=x.w, p=x.p, c=x.c)
    out = cs.GetThreadResponse(thread=convert.thread_pb(x.c, t))
    out.linked.CopyFrom(convert.linked(x, out))
    return out


# ---------------------------------------------------------------- groups (GroupService): people's own


def group_out(x: Call, g):
    out = convert.group_pb(g)
    return out, convert.linked(x, out)


def ListGroups(req: cs.ListGroupsRequest, x: Call) -> cs.ListGroupsResponse:
    out = cs.ListGroupsResponse(groups=[convert.group_pb(g) for g in v1_conv.list_groups(w=x.w, p=x.p, c=x.c)])
    out.linked.CopyFrom(convert.linked(x, out))
    return out


def CreateGroup(req: cs.CreateGroupRequest, x: Call) -> cs.CreateGroupResponse:
    group, linked = group_out(x, v1_conv.new_group(checked(NewGroup, name=req.name), w=x.w, p=x.p, c=x.c))
    return cs.CreateGroupResponse(group=group, linked=linked)


def UpdateGroup(req: cs.UpdateGroupRequest, x: Call) -> cs.UpdateGroupResponse:
    """Only what update_mask names changes (name, folded, after); `after` named but not given puts it first."""
    paths = set(req.update_mask.paths) or {k for k in ("name", "folded", "after") if req.HasField(k)}
    if paths - {"name", "folded", "after"}:
        raise ApiError(422, "invalid_request", "update_mask: name, folded, after")
    body = checked(GroupChanges, name=req.name if "name" in paths else None,
                   folded=req.folded if "folded" in paths else None,
                   after=(req.after.id if req.HasField("after") else "") if "after" in paths else None)
    group, linked = group_out(x, v1_conv.edit_group(req.group.id, body, w=x.w, p=x.p, c=x.c))
    return cs.UpdateGroupResponse(group=group, linked=linked)


def DeleteGroup(req: cs.DeleteGroupRequest, x: Call) -> cs.DeleteGroupResponse:
    v1_conv.delete_group(req.group.id, w=x.w, p=x.p, c=x.c)
    return cs.DeleteGroupResponse()


def MoveChannel(req: cs.MoveChannelRequest, x: Call) -> cs.MoveChannelResponse:
    body = ChannelMove(group=req.group.id if req.HasField("group") else None,
                       after=req.after.id if req.HasField("after") else None)
    groups = v1_conv.move_channel(req.channel.id, body, w=x.w, p=x.p, c=x.c)
    out = cs.MoveChannelResponse()
    if body.group:
        out.group.CopyFrom(convert.group_pb(next(g for g in groups if g.id == body.group)))
    out.linked.CopyFrom(convert.linked(x, out))
    return out


# ---------------------------------------------------------------- search


def SearchPosts(req: ps.SearchPostsRequest, x: Call) -> ps.SearchPostsResponse:
    found = v1_conv.search(x.request, req.query, req.limit if req.HasField("limit") else 20,
                           req.channel.id if req.HasField("channel") else None, w=x.w, p=x.p, c=x.c)
    posts, activity = posts_pb(x.c, found.posts)
    about = convert.items(x.c, [number(i.id) for i in found.items])
    out = ps.SearchPostsResponse(posts=posts, activity=activity,
                                 channels=convert.channels_pb(x.c, found.channels, x.w),
                                 files=[refs_pb2.FileRef(id=f.id) for f in found.files],
                                 items=[convert.item_ref(about[number(i.id)]) for i in found.items
                                        if number(i.id) in about])
    out.linked.CopyFrom(convert.linked(x, out))
    return out


# ---------------------------------------------------------------- commands


def command_pb(o) -> conversations_pb2.Command:
    out = conversations_pb2.Command(name=o.name, usage=o.usage, summary=o.summary, private=o.private)
    if o.extension:
        out.extension.id = o.extension
    for v in o.verbs or []:
        verb = out.verbs.add(name=v["name"], summary=v.get("summary") or "")
        if v.get("form"):
            verb.form = v["form"]
        if v.get("machines"):
            verb.machines = v["machines"]
        verb.required.extend(v.get("required") or [])
    for a in o.args:
        arg = out.args.add(name=a.name, omittable=a.optional, rest=a.rest, choices=a.choices or [],
                           prefixes=a.prefixes or [], verbs=a.verbs or [], lines=a.lines)
        if a.hint:
            arg.hint = a.hint
        if a.title:
            arg.title = a.title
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
    body = CommandRun(text=text, channel=req.channel.id if req.HasField("channel") else None,
                      in_thread=req.in_thread.id if req.HasField("in_thread") else None)
    r = v1_commands.run_command(body, x.request, w=x.w, p=x.p, c=x.c)
    out = cs.RunCommandResponse(reply=r.reply)
    if r.post:
        out.post.id = r.post
    if r.setup:
        out.setup.approval.id = r.setup["approval"]
        by_handle = convert.members_by_handle(x.c, r.setup.get("for", []))
        out.setup.decides.extend(convert.member(by_handle[h.lstrip("@").lower()]) for h in r.setup.get("for", [])
                                 if h.lstrip("@").lower() in by_handle)
    return out


def CancelCommand(req: cs.CancelCommandRequest, x: Call) -> cs.CancelCommandResponse:
    """A command's card, stopped by whoever ran it (MB-1190): a form verb's (form_cards.py) or a verb's answer still
    running (ext_commands.cancel). One that has ended is answered as it is."""
    from ..server import ext_commands, form_cards, job_cards

    mid = decode("post", req.post.id)
    post = x.c.execute("""SELECT m.channel_id FROM messages m JOIN channels ch ON ch.id = m.channel_id
                          WHERE m.id = ? AND m.deleted = 0 AND ch.workspace_id = ?""", (mid, x.w.id)).fetchone()
    if post is None or not board.can_see(x.c, board.channel(x.c, post["channel_id"]), x.p.member_id):
        raise not_found("post")
    try:
        with core_db.transaction(x.c):
            if form_cards.row(x.c, mid) is not None:
                form_cards.cancel(x.c, mid, x.p.member_id)
            elif job_cards.row(x.c, mid) is not None:
                job_cards.cancel(x.c, mid, x.p.member_id)
            else:
                ext_commands.cancel(x.c, mid, x.p.member_id)
    except form_cards.CardError as e:
        raise ApiError(e.status, CODES.get(e.status, "invalid_request"), str(e)) from None
    except PermissionError as e:
        raise ApiError(403, "forbidden", str(e)) from None
    except board.BoardError as e:
        raise ApiError(400, "invalid_request", str(e)) from None
    return cs.CancelCommandResponse(post=refs_pb2.PostRef(id=encode("post", mid)))


# ---------------------------------------------------------------- a channel's watches of PRs' CI


def watch_pb(r) -> conversations_pb2.GithubWatch:
    out = conversations_pb2.GithubWatch(
        id=f"ghw_{r['id']}", channel=refs_pb2.ChannelRef(id=f"ch_{r['channel_id']}"),
        repo=r["repo"], number=r["number"], sha=r["sha"] or "", asked_by=convert.member(r["member_id"]),
        created_at=stamp(r["created_at"]))
    if r["in_thread"]:
        out.in_thread.id = f"post_{r['in_thread']}"
    if r["checked_at"]:
        out.checked_at.CopyFrom(stamp(r["checked_at"]))
    return out


def watching(x: Call, channel: str, *also: str, args=()) -> list:
    """The channel's open watches (github_watches), once the reader may see the channel."""
    row = v1_conv.channel_row(x.c, x.w, x.p, channel)
    return x.c.execute(f"SELECT * FROM github_watches WHERE channel_id = ? AND done_at IS NULL {' '.join(also)} "
                       "ORDER BY id", (row["id"], *args)).fetchall()


def noted(x: Call, channel: str, in_thread: str | None, text: str) -> int:
    """A watch's change in the channel (or a post's thread), as github_watch.py makes it: GitHub asked first, before
    the transaction (a slow GitHub mustn't hold the writer lock), then the change and its note. Returns the note's
    id."""
    row = v1_conv.channel_row(x.c, x.w, x.p, channel)
    first = board.thread_of(x.c, v1_conv.post_row(x.c, x.w, x.p, in_thread)["id"]) if in_thread else None
    try:
        asked = github_watch.ask(x.c, text, channel_id=row["id"])
        with core_db.transaction(x.c):
            return github_watch.run(x.c, x.p.member_id, text, channel_id=row["id"], in_thread=first, asked=asked)
    except board.BoardError as e:
        raise ApiError(400, "invalid_request", str(e)) from None


def CreateGithubWatch(req: cs.CreateGithubWatchRequest, x: Call) -> cs.CreateGithubWatchResponse:
    """The channel watches the PR's CI (github_watch.py), and its note says so: in the channel, or in the thread it
    was asked in, where the result goes too."""
    post = noted(x, req.channel.id, req.in_thread.id if req.HasField("in_thread") else None, f"/github watch {req.pr}")
    out = cs.CreateGithubWatchResponse(post=refs_pb2.PostRef(id=f"post_{post}"))
    asked = (core_db.loads(x.c.execute("SELECT meta FROM messages WHERE id = ?", (post,)).fetchone()["meta"], {})
             or {}).get("github_watch") or {}
    made = watching(x, req.channel.id, "AND member_id = ? AND LOWER(repo) = LOWER(?) AND number = ?",
                    args=(x.p.member_id, asked.get("repo") or "", asked.get("number") or 0))
    if made:            # (none when its CI had already finished: the note says how)
        out.github_watch.CopyFrom(watch_pb(made[-1]))
    out.linked.CopyFrom(convert.linked(x, out))
    return out


def ListGithubWatches(req: cs.ListGithubWatchesRequest, x: Call) -> cs.ListGithubWatchesResponse:
    out = cs.ListGithubWatchesResponse(github_watches=[watch_pb(r) for r in watching(x, req.channel.id)])
    out.linked.CopyFrom(convert.linked(x, out))
    return out


def DeleteGithubWatch(req: cs.DeleteGithubWatchRequest, x: Call) -> cs.DeleteGithubWatchResponse:
    """The channel stops watching that PR, for everyone, and its note says so."""
    found = watching(x, req.channel.id, "AND id = ?", args=(number(req.github_watch.id),))
    if not found:
        raise not_found("github watch")
    w = found[0]
    post = noted(x, req.channel.id, f"post_{w['in_thread']}" if w["in_thread"] else None,
                 f"/github unwatch {w['repo']}#{w['number']}")
    return cs.DeleteGithubWatchResponse(post=refs_pb2.PostRef(id=f"post_{post}"))


# ---------------------------------------------------------------- a post's edits, reactions, decisions, buttons


def UpdatePost(req: ps.UpdatePostRequest, x: Call) -> ps.UpdatePostResponse:
    """Its blocks replaced whole (blockrows.change): a block given with its id keeps it. A node edits only for an
    extension it runs, and only that extension's robot's posts (EXT-231). Links given replace its chips."""
    ext = node_post(req, x)
    if ext and blockrows.check(x, req.blocks, {})[0].lstrip().startswith("/"):
        raise ApiError(422, "invalid_request", "an extension's post is words, never a slash command")
    author = robots.extension_robot(x.c, x.w.id, ext) if ext else None
    links = list(dict.fromkeys(req.links))

    def relinked(mid: int) -> None:
        if links:
            x.c.execute("DELETE FROM post_links WHERE post_id = ?", (mid,))
            x.c.executemany("INSERT INTO post_links (post_id, url, at) VALUES (?, ?, ?)",
                            [(mid, url, at) for at, url in enumerate(links)])

    blockrows.change(x, req.post.id, lambda _blocks: list(req.blocks), author, relinked)
    [post], _ = posts_pb(x.c, [v1_conv.get_post(req.post.id, w=x.w, p=x.p, c=x.c, x=x.ctx).post])
    return ps.UpdatePostResponse(post=post, linked=convert.linked(x, post))


def reaction(x: Call, post: str, emoji: str) -> conversations_pb2.Reaction:
    rows = x.c.execute("SELECT member_id FROM reactions WHERE message_id = ? AND emoji = ? ORDER BY created_at, member_id",
                       (decode("post", post), emoji.strip())).fetchall()
    return conversations_pb2.Reaction(emoji=emoji.strip(), by=[convert.member(r["member_id"]) for r in rows])


def CreateReaction(req: ps.CreateReactionRequest, x: Call) -> ps.CreateReactionResponse:
    v1_conv.add_reaction(req.post.id, req.emoji, w=x.w, p=x.p, c=x.c)
    out = ps.CreateReactionResponse(reaction=reaction(x, req.post.id, req.emoji))
    out.linked.CopyFrom(convert.linked(x, out))
    return out


def DeleteReaction(req: ps.DeleteReactionRequest, x: Call) -> ps.DeleteReactionResponse:
    v1_conv.remove_reaction(req.post.id, req.emoji, w=x.w, p=x.p, c=x.c)
    return ps.DeleteReactionResponse()


def ask_pb(c, d) -> blocks_pb2.Ask:
    """/v1's DecisionOut as an Ask block's (blockrows.decision_ask, as a post's drawn decision reads)."""
    return blockrows.decision_ask(d, convert.members_by_handle(c, [d.asker, *([d.answer.by] if d.answer else [])]))


def AnswerDecision(req: ps.AnswerDecisionRequest, x: Call) -> ps.AnswerDecisionResponse:
    body = Answer(choice=req.choice if req.WhichOneof("answer") == "choice" else None,
                  text=req.text if req.WhichOneof("answer") == "text" else None)
    r = v1_conv.answer_decision(req.decision.id, body, w=x.w, p=x.p, c=x.c, x=x.ctx)
    [reply], _ = posts_pb(x.c, [r.reply])
    out = ps.AnswerDecisionResponse(reply=reply, ask=ask_pb(x.c, r.decision))
    out.linked.CopyFrom(convert.linked(x, out))
    return out


def SettleDecision(req: ps.SettleDecisionRequest, x: Call) -> ps.SettleDecisionResponse:
    body = Settle(choice=req.choice if req.WhichOneof("outcome") == "choice" else None,
                  text=req.text if req.WhichOneof("outcome") == "text" else None)
    d = v1_conv.settle_decision(req.decision.id, body, w=x.w, p=x.p, c=x.c)
    out = ps.SettleDecisionResponse(ask=ask_pb(x.c, d))
    out.linked.CopyFrom(convert.linked(x, out))
    return out


def TapAction(req: ps.TapActionRequest, x: Call) -> ps.TapActionResponse:
    q = v1_conv.tap_action(req.post.id, req.action, x.request, w=x.w, p=x.p, c=x.c, x=x.ctx)
    [post], _ = posts_pb(x.c, [q])
    return ps.TapActionResponse(post=post, linked=convert.linked(x, post))


IMPLS = {
    **{f"ChannelService.{fn.__name__}": fn for fn in (ListChannels, BrowseChannels, GetChannel, CreateChannel,
                                                       UpdateChannel, ArchiveChannel, RestoreChannel, JoinChannel,
                                                       LeaveChannel, ListChannelMembers, MoveChannel)},
    "DmService.OpenDm": OpenDm,
    "ThreadService.GetThread": GetThread,
    **{f"GroupService.{fn.__name__}": fn for fn in (ListGroups, CreateGroup, UpdateGroup, DeleteGroup)},
    "ChannelPinService.ListChannelPins": ListChannelPins,
    "ChannelFileService.ListChannelFiles": ListChannelFiles,
    "CommandService.ListCommands": ListCommands,
    "CommandService.RunCommand": RunCommand,
    "CommandService.CancelCommand": CancelCommand,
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
