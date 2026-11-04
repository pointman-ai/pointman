"""files_service.proto's FileService, FileVersionService, FilePostService, UploadService and NoteService in core
(TYPES-5): each call is today's /v1 route underneath (v1/files.py), answered as the .proto's messages. /v1's handles
become MemberIds, its seconds Durations, its kind words the File's own kind with that kind's details. An upload's
bytes go to /v1's upload or the bucket's URLs, never as JSON, so SendUpload has no call here."""

from __future__ import annotations

import posixpath
import time
from pathlib import PurePosixPath

import anyio
from google.protobuf import json_format, struct_pb2

from pointman.v1 import common_pb2, conversations_pb2, files_pb2, files_service_pb2, refs_pb2

from ..server import audit, board, db, deliveries, design, names as core_names
from ..server.v1 import files as v1_files
from ..server.v1.common import ApiError, encode
from ..server.v1.models import FileOut, NewFile, NewNote, NewRendition, NewVersion, NoteChanges, StartUpload
from . import convert, jobparams, refs
from .posts import posts_pb
from .routes import Call
from .v1bits import checked, duration, json_value, link, members, page, paged, paged_in_order, seconds, stamp, word

File, Kind = files_pb2.File, files_pb2.FileKind


def rendition_pb(r, c=None) -> files_pb2.Rendition:
    """A rendition, and (given the connection) where its bytes are while the board hasn't got them."""
    out = files_pb2.Rendition(role=r.role, name=r.name, mime=r.mime or "", size=r.size or 0, sha256=r.sha256, url=r.url)
    for held in (deliveries.held_on(c, r.sha256) or []) if c is not None else []:
        out.held_on.add(machine=refs_pb2.MachineRef(name=held.get("machine") or ""), path=held.get("path") or "")
    for name in ("width", "height", "stream_url"):
        if getattr(r, name) is not None:
            setattr(out, name, getattr(r, name))
    if r.duration is not None:
        out.duration.CopyFrom(duration(r.duration))
    return out


def struct(d) -> struct_pb2.Struct | None:
    return json_format.ParseDict(d, struct_pb2.Struct()) if isinstance(d, dict) else None


def version_pb(v, ids, c=None) -> files_pb2.FileVersion:
    out = files_pb2.FileVersion(id=v.id, number=v.number, at=stamp(v.created_at),
                                notes=v.notes, renditions=[rendition_pb(r, c) for r in v.renditions],
                                meta=struct(v.meta))
    if v.by in ids:
        out.by.CopyFrom(ids[v.by])
    for name in ("caption", "page_url"):
        if getattr(v, name) is not None:
            setattr(out, name, getattr(v, name))
    if v.link is not None:
        out.link.CopyFrom(files_pb2.FileVersion.Link(url=v.link.url, label=v.link.label))
    if v.timeline is not None:
        out.timeline.CopyFrom(json_value(v.timeline))
    if v.source is not None:
        out.source.CopyFrom(struct(v.source))
    return out


def kind_of(f: File, kind: str, latest) -> None:
    """The File's kind, with what its latest original says of it (its size, how long it runs)."""
    first = latest.renditions[0] if latest and latest.renditions else None
    w, h = (first.width or 0, first.height or 0) if first else (0, 0)
    d = duration(first.duration) if first and first.duration is not None else None
    if kind == "image":
        f.image.CopyFrom(File.Image(width=w, height=h))
    elif kind == "video":
        f.video.CopyFrom(File.Video(width=w, height=h, duration=d))
    elif kind == "audio":
        f.audio.CopyFrom(File.Audio(duration=d))
    elif kind in ("page", "model", "document", "timeline"):
        getattr(f, kind).SetInParent()
    else:
        f.other.SetInParent()


def files_pb(c, items) -> tuple[list[files_pb2.File], common_pb2.Linked]:
    """/v1's FileOuts as Files, with who published their versions."""
    ids, summaries = members(c, [v.by for q in items for v in [q.latest, *(q.versions or [])] if v])
    out = []
    for q in items:
        f = File(id=q.id, name=q.name, path=q.path, created_at=stamp(q.created_at),
                 updated_at=stamp(q.updated_at), version_count=q.version_count, project=q.project,
                 open_notes=q.open_notes, versions=[version_pb(v, ids, c) for v in q.versions or []])
        if q.latest is not None:
            f.latest.CopyFrom(version_pb(q.latest, ids, c))
        kind_of(f, q.kind, q.latest)
        out.append(f)
    return out, common_pb2.Linked(members=summaries)


def one(c, q):
    (f,), linked = files_pb(c, [FileOut.model_validate(q) if isinstance(q, dict) else q])
    return f, linked


def renditions(req) -> list[NewRendition]:
    out = []
    for r in req.renditions:
        out.append(checked(NewRendition, sha256=r.sha256, name=r.name, role=r.role if r.HasField("role") else None,
                           mime=r.mime if r.HasField("mime") else None,
                           width=r.width if r.HasField("width") else None,
                           height=r.height if r.HasField("height") else None,
                           duration=seconds(r.duration) if r.HasField("duration") else None))
    return out


def upload_pb(u) -> files_pb2.Upload:
    out = files_pb2.Upload(sha256=u.sha256, size=u.size, done=u.done, received=u.received,
                           via=files_pb2.Upload.VIA_BUCKET if u.via == "bucket" else files_pb2.Upload.VIA_CORE,
                           parts=[files_pb2.Upload.Part(number=x.number, size=x.size, url=x.url) for x in u.parts])
    if u.id:
        out.id = u.id
    if u.part_size is not None:
        out.part_size = u.part_size
    return out


def note_pb(n, ids) -> files_pb2.Note:
    out = files_pb2.Note(id=n.id, file=refs_pb2.FileRef(id=n.file), text=n.text,
                         resolved=n.resolved, created_at=stamp(n.created_at), updated_at=stamp(n.updated_at))
    if n.version:
        out.version.id = n.version
    if n.timecode is not None:
        out.timecode.CopyFrom(duration(n.timecode))
    for name in ("x", "y"):
        if getattr(n, name) is not None:
            setattr(out, name, getattr(n, name))
    if n.author in ids:
        out.author.CopyFrom(ids[n.author])
    if n.post:
        out.post.id = n.post
    if n.synced_at:
        out.synced_at.CopyFrom(stamp(n.synced_at))
    if isinstance(n.sync_info, dict):
        out.sync_info.CopyFrom(struct(n.sync_info))
    return out


def notes_pb(c, items):
    ids, summaries = members(c, [n.author for n in items])
    return [note_pb(n, ids) for n in items], common_pb2.Linked(members=summaries)


def ListFiles(req: files_service_pb2.ListFilesRequest, x: Call) -> files_service_pb2.ListFilesResponse:
    after, limit = page(req.page, 30, 100)
    got = v1_files.list_files(x.request, Kind.Name(req.kind).removeprefix("FILE_KIND_").lower()
                              if req.HasField("kind") else None,
                              req.project if req.HasField("project") else None,
                              req.query if req.HasField("query") else None, after, limit, w=x.w, p=x.p, c=x.c)
    files, linked = files_pb(x.c, got.items)
    out = files_service_pb2.ListFilesResponse(files=files, linked=linked)
    if got.next:
        out.page.next = got.next
    return link(x, out)


def GetFile(req: files_service_pb2.GetFileRequest, x: Call) -> files_service_pb2.GetFileResponse:
    f, linked = one(x.c, v1_files.get_file(req.file.id, x.request, w=x.w, p=x.p, c=x.c))
    return link(x, files_service_pb2.GetFileResponse(file=f, linked=linked))


def CreateFile(req: files_service_pb2.CreateFileRequest, x: Call) -> files_service_pb2.CreateFileResponse:
    body = checked(NewFile, name=req.name, kind=word(req.kind, Kind).removeprefix("file_kind_")
                   if req.HasField("kind") else None, renditions=renditions(req),
                   caption=req.caption if req.HasField("caption") else None)
    q = v1_files.new_file(body, x.request, req.request_id if req.HasField("request_id") else None,
                          w=x.w, p=x.p, c=x.c)
    f, linked = one(x.c, q)
    return link(x, files_service_pb2.CreateFileResponse(file=f, linked=linked))


def DeleteFile(req: files_service_pb2.DeleteFileRequest, x: Call) -> files_service_pb2.DeleteFileResponse:
    v1_files.delete_file(req.file.id, x.request, w=x.w, p=x.p, c=x.c)
    return files_service_pb2.DeleteFileResponse()


def CreateFileVersion(req: files_service_pb2.CreateFileVersionRequest, x: Call):
    body = checked(NewVersion, renditions=renditions(req), caption=req.caption if req.HasField("caption") else None)
    q = v1_files.new_version(req.file.id, body, x.request, req.request_id if req.HasField("request_id") else None,
                             w=x.w, p=x.p, c=x.c)
    f, linked = one(x.c, q)
    return link(x, files_service_pb2.CreateFileVersionResponse(file=f, linked=linked))


def ListFilePosts(req: files_service_pb2.ListFilePostsRequest, x: Call) -> files_service_pb2.ListFilePostsResponse:
    every = v1_files.file_posts(req.file.id, x.request, w=x.w, p=x.p, c=x.c)
    some, more = paged(every, lambda o: o.post.id, req.page, 50, 50, order=lambda i: -int(i.rsplit("_", 1)[1]))
    posts, _ = posts_pb(x.c, [o.post for o in some])
    out = files_service_pb2.ListFilePostsResponse(file_posts=[files_pb2.FilePost(
        post=post, thread=conversations_pb2.ThreadSummary(
            id=o.thread.id, title=o.thread.title or "",
            channel=refs_pb2.ChannelRef(id=o.thread.channel))) for o, post in zip(some, posts)])
    if more:
        out.page.next = more
    out.linked.CopyFrom(convert.linked(x, out))
    return out


def CreateUpload(req: files_service_pb2.CreateUploadRequest, x: Call) -> files_service_pb2.CreateUploadResponse:
    body = checked(StartUpload, sha256=req.sha256, size=req.size, mime=req.mime if req.HasField("mime") else None)
    return files_service_pb2.CreateUploadResponse(upload=upload_pb(
        v1_files.start_upload(body, x.request, w=x.w, p=x.p, c=x.c)))


def CompleteUpload(req: files_service_pb2.CompleteUploadRequest, x: Call):
    return files_service_pb2.CompleteUploadResponse(upload=upload_pb(
        v1_files.complete_upload(req.upload.id, x.request, w=x.w, p=x.p, c=x.c)))


def ListNotes(req: files_service_pb2.ListNotesRequest, x: Call) -> files_service_pb2.ListNotesResponse:
    every = v1_files.list_notes(req.file.id, x.request, w=x.w, p=x.p, c=x.c)
    some, more = paged_in_order(every, lambda n: n.id, req.page, 200, 500)
    notes, linked = notes_pb(x.c, some)
    out = files_service_pb2.ListNotesResponse(notes=notes, linked=linked)
    if more:
        out.page.next = more
    return link(x, out)


def CreateNote(req: files_service_pb2.CreateNoteRequest, x: Call) -> files_service_pb2.CreateNoteResponse:
    body = checked(NewNote, text=req.text, version=req.version.id if req.HasField("version") else None,
                   timecode=seconds(req.timecode) if req.HasField("timecode") else None,
                   x=req.x if req.HasField("x") else None, y=req.y if req.HasField("y") else None)
    (note,), linked = notes_pb(x.c, [v1_files.new_note(req.file.id, body, x.request, w=x.w, p=x.p, c=x.c)])
    return link(x, files_service_pb2.CreateNoteResponse(note=note, linked=linked))


def UpdateNote(req: files_service_pb2.UpdateNoteRequest, x: Call) -> files_service_pb2.UpdateNoteResponse:
    body = checked(NoteChanges, text=req.text if req.HasField("text") else None,
                   resolved=req.resolved if req.HasField("resolved") else None)
    (note,), linked = notes_pb(x.c, [v1_files.edit_note(req.note.id, body, x.request, w=x.w, p=x.p, c=x.c)])
    return link(x, files_service_pb2.UpdateNoteResponse(note=note, linked=linked))


def DeleteNote(req: files_service_pb2.DeleteNoteRequest, x: Call) -> files_service_pb2.DeleteNoteResponse:
    v1_files.delete_note(req.note.id, x.request, w=x.w, p=x.p, c=x.c)
    return files_service_pb2.DeleteNoteResponse()


# ---------------------------------------------------------------- shared from a machine (TYPES-14)
# ShareFile's work, once a hand-written MCP tool. A file shared in a thread under the watched folder is read by the node
# with it (the Mac's `publish`); any other, by its full path, is uploaded from the caller's own machine (`upload`,
# MB-873); one sent to an agent or a machine goes node to node from the caller's own (deliveries.py).

SHARE_WAIT = 300   # seconds a share waits at most for its post
WATCHED = "~/Documents/youtube"     # the Mac's watched folder as agents have written it (file_index.root says its own)


def watched(path: str, root: str) -> str | None:
    """`path` relative to the Mac's watched folder `root` when it's under it (by its full path, as
    ~/Documents/youtube/…, or relative to it): the Mac publishes it. None for a full path elsewhere: it goes from the
    caller's own machine. Any other is refused, naming full paths only: an agent's ~ may be a home of its own
    (MB-873)."""
    root = root.rstrip("/")
    if not path:
        raise ApiError(422, "invalid_request", "path: the file to share")
    if path.startswith("/"):
        path = posixpath.normpath(path)                 # (so no .. climbs out of the watched folder)
    under = next((u for u in (root, WATCHED) if u and path.startswith(u + "/")), None)
    if under is None and path.startswith("/"):
        return None
    rel = posixpath.normpath(path[len(under) + 1:] if under else path)
    if not rel.startswith(("/", "~", "../")) and rel not in (".", ".."):
        return rel
    folder = f"the Mac's watched folder ({root})" if root.startswith("/") else "the Mac's watched folder"
    if path.startswith("~"):
        raise ApiError(422, "invalid_request", f"{path}: give its full path (/…), as your ~ may be a home of your "
                                               f"own: a file under {folder}, or any of yours on your machine")
    full = f" is {posixpath.normpath(root + '/' + path)}," if root.startswith("/") else ""
    raise ApiError(422, "invalid_request", f"{path}{full} outside {folder}: share a file under there, or any of "
                                           "yours on your machine by its full path (/…)")


def channel_of(c, p, thread_id: int | None, channel_id: int | None):
    """The channel a share goes in: the thread's, or the one named for a new thread, if the caller may post there."""
    if thread_id is None and channel_id is None:
        raise ApiError(422, "invalid_request", "Say where: thread=<id>, or channel='#…' and a title for a new thread.")
    ch = board.channel(c, board.message(c, thread_id)["channel_id"] if thread_id is not None else channel_id)
    if not board.can_see(c, ch, p.member_id):
        raise ApiError(403, "forbidden", board.unseen(ch))
    return ch


async def share(x: Call, *, path: str, thread_id: int | None = None, channel_id: int | None = None,
                title: str | None = None, text: str = "", as_is: bool = False, link: str | None = None,
                wait: float = 60) -> dict:
    """share_file: the Mac posts a file under its watched folder in the thread as the caller, with its proxies (none
    with as_is); any other file, by its full path, goes as it is from the caller's own machine (`upload`). {job,
    channel, online, done} and, once posted, {post, thread}."""
    ch = channel_of(x.c, x.p, thread_id, channel_id)
    index = x.c.execute("SELECT root FROM file_index ORDER BY updated_at DESC LIMIT 1").fetchone()
    root = (index["root"] if index else "") or ""
    rel = watched(path.strip(), root)
    if thread_id is not None:
        board.in_thread(x.c, x.p.member_id, thread_id, "sharing a file")
    try:
        opens = design.link(link)
    except design.LinkError as e:
        raise ApiError(422, "invalid_request", str(e)) from None
    if rel is None:
        return await upload(x, path=posixpath.normpath(path.strip()), channel=ch, thread_id=thread_id, title=title,
                            text=text, link=opens, wait=wait)
    params = {"path": rel, "channel_id": ch["id"], "thread_id": thread_id, "text": text,
              "title": title if thread_id is None else None, **({"as_is": True} if as_is else {}),
              **({"link": opens} if opens else {})}
    t = db.now()
    rid = x.c.execute("""INSERT INTO requests (kind, params, created_by, member_id, created_at, updated_at)
                         VALUES ('publish', ?, ?, ?, ?, ?) RETURNING id""",
                      (db.dumps(jobparams.params("publish", params)), x.p.handle, x.p.member_id, t, t)).fetchone()[0]
    agent = x.c.execute("SELECT last_seen FROM agents ORDER BY last_seen DESC LIMIT 1").fetchone()
    online = bool(agent and db.now() - agent["last_seen"] < 90)
    out = {"job": rid, "channel": ch["id"], "online": online, "done": False}
    deadline = time.monotonic() + max(0, min(wait, SHARE_WAIT))
    changes = getattr(x.ctx, "changes", None)
    while online and time.monotonic() < deadline and not (changes and changes.closing):
        if changes:      # woken as soon as the Mac updates the request
            await changes.wait(changes.version, min(deadline - time.monotonic(), 5))
        else:
            await anyio.sleep(1.5)
        r = x.c.execute(f"{core_names.JOBS} WHERE id = ?", (rid,)).fetchone()
        if r["status"] == "failed":
            raise ApiError(422, "failed", f"The Mac couldn't share it: {r['message']}")
        if r["status"] == "done":
            mid = (db.loads(r["result"], {}) or {}).get("message_id")
            out |= {"done": True, "said": r["message"]}
            if mid:
                out |= {"post": mid, "thread": board.message(x.c, mid)["thread_id"] or mid}
            return out
    return out


def sending_machine(x: Call) -> str:
    """The machine a file is sent from: the caller's own (x.machine()), else the one the agent is registered on."""
    try:
        return x.machine()[0]
    except ApiError:
        row = x.c.execute(f"SELECT {core_names.machine_named('machine_id')} FROM agent_settings WHERE member_id = ?",
                          (x.p.member_id,)).fetchone()
        if row is None:
            raise ApiError(403, "forbidden", "The board can't tell which machine you're on (no session on a node, and "
                                             "you're not registered on one), so there's nowhere to send from.") from None
        return row["machine"]


async def upload(x: Call, *, path: str, channel, thread_id: int | None, title: str | None, text: str,
                 link: dict | None, wait: float) -> dict:
    """share_file of a file outside the Mac's watched folder (MB-873): its node on the caller's own machine uploads it
    as it is (`file.upload`, sending only from that agent's own folders there and the node's own), and core posts it
    in the thread as the caller (deliveries.share). Followed up to `wait` seconds, as send() follows a delivery; a
    failure while it waits is refused here, not posted. {job, channel, online, done} and, once posted, {post,
    thread}."""
    machine = sending_machine(x)
    name = PurePosixPath(path).name
    new = None if thread_id is not None else (title or "").strip() or name
    deadline = time.monotonic() + max(0, min(wait, SHARE_WAIT))
    try:
        with db.transaction(x.c):
            rid = deliveries.share(x.c, x.ctx.streams, member_id=x.p.member_id, handle=x.p.handle, machine=machine,
                                   workspace_id=audit.workspace_of(x.c, x.p.member_id), path=path,
                                   thread_id=thread_id, channel_id=None if thread_id is not None else channel["id"],
                                   title=new, text=text, link=link)
            if wait > 0:
                deliveries.follow(x.c, rid, True)
    except deliveries.Refused as e:
        raise ApiError(e.status, "refused", str(e)) from None
    out = {"job": rid, "channel": channel["id"], "online": True, "done": False}
    changes = getattr(x.ctx, "changes", None)
    while True:
        seen = changes.jobs if changes else None
        left = deadline - time.monotonic()
        with db.transaction(x.c):
            r = x.c.execute(f"{core_names.JOBS} WHERE id = ?", (rid,)).fetchone()
            if r["status"] not in deliveries.ENDED and wait > 0:
                # a failure while this waits is said here, not posted; once it stops waiting, it's posted
                deliveries.follow(x.c, rid, left > 0 and not (changes and changes.closing))
        got = (db.loads(r["result"], {}) or {}).get("delivered") if r["status"] == "done" else None
        if got:
            out |= {"done": True}
            if mid := got.get("message_id"):
                out |= {"post": mid, "thread": board.message(x.c, mid)["thread_id"] or mid}
            return out
        if r["status"] in ("failed", "cancelled"):
            raise ApiError(422, "failed", f"{machine} couldn't share {name}: {r['message'] or r['status']}")
        if left <= 0 or (changes and changes.closing):
            return out
        if changes:
            await changes.until(lambda: changes.jobs > seen, min(left, 5))   # the job list alone (pg.JOBS)
        else:
            await anyio.sleep(min(left, 1))


async def send(x: Call, *, path: str, to: str, into: str | None = None, thread_id: int | None = None,
               channel_id: int | None = None, title: str | None = None, text: str = "", wait: float = 60) -> dict:
    """share_file(to=…): a file as it is, from the caller's machine straight into an agent's (or a machine's) inbox,
    node to node, followed up to `wait` seconds (deliveries.py). {delivery, machine, whom, status, job} and, once it's
    landed, {delivered}; a failure while it waits is refused here, not posted."""
    machine = sending_machine(x)
    if not path.strip().startswith(("/", "~/")):
        raise ApiError(422, "invalid_request", f"path: {path!r} is a file on {machine}: give it absolute or as ~/…")
    if thread_id is None and channel_id is not None and not (title or "").strip():
        raise ApiError(422, "invalid_request", "A new thread needs a short title (or pass thread to post in one).")
    deadline = time.monotonic() + max(0, min(wait, SHARE_WAIT))
    try:
        with db.transaction(x.c):
            # `by`: whose own folders the sending node may send from too, as its own registry has them (MB-873)
            started = deliveries.start(x.c, x.ctx.streams, member_id=x.p.member_id, handle=x.p.handle, machine=machine,
                                       workspace_id=audit.workspace_of(x.c, x.p.member_id), path=path, to=to,
                                       into=into, thread_id=thread_id, channel_id=channel_id, title=title, text=text,
                                       by=x.p.handle)
            if wait > 0:
                deliveries.follow(x.c, started["id"], True)
    except deliveries.Refused as e:
        raise ApiError(e.status, "refused", str(e)) from None
    whom = f"@{started['to_agent']} on {started['to_machine']}" if started["to_agent"] else started["to_machine"]
    changes = getattr(x.ctx, "changes", None)
    while True:
        seen = changes.jobs if changes else None
        left = deadline - time.monotonic()
        with db.transaction(x.c):
            d = deliveries.out(x.c, x.c.execute(f"{core_names.JOBS} WHERE id = ?", (started["id"],)).fetchone())
            if d["status"] not in ("done", "failed") and wait > 0:
                # a failure while this waits is said here, not posted; once it stops waiting, it's posted
                deliveries.follow(x.c, started["id"], left > 0 and not (changes and changes.closing))
        out = {"delivery": started["id"], "machine": machine, "whom": whom, "status": d["status"], "job": d["job"]}
        if d["status"] == "done":
            return out | {"delivered": d["delivered"]}
        if d["status"] == "failed":
            name = PurePosixPath(path.strip()).name
            raise ApiError(422, "failed", f"Couldn't deliver {name} to {whom}: {d['job']['message'] or 'it failed'}")
        if left <= 0 or (changes and changes.closing):
            return out
        if changes:
            await changes.until(lambda: changes.jobs > seen, min(left, 5))   # the job list alone (pg.JOBS)
        else:
            await anyio.sleep(min(left, 1))


async def ShareFile(req: files_service_pb2.ShareFileRequest, x: Call):
    """share_file: posted by the Mac from its watched folder, or uploaded from the caller's machine (share), or sent
    node to node from the caller's machine (send) with `to_agent` or `to_machine`."""
    where = {"thread_id": refs.number(req.thread.id) if req.HasField("thread") else None,
             "channel_id": refs.number(req.channel.id) if req.HasField("channel") else None,
             "title": req.title if req.HasField("title") else None, "text": req.text,
             "wait": seconds(req.wait) if req.HasField("wait") else 60}
    out = files_service_pb2.ShareFileResponse()
    if req.HasField("to_agent") or req.HasField("to_machine"):
        refs.fill(req, x)   # (a delivery goes to @handle or a machine's name)
        to = "@" + req.to_agent.name if req.HasField("to_agent") else req.to_machine.name
        got = await send(x, path=req.path, to=to, into=req.into if req.HasField("into") else None, **where)
        out.online = True
        out.job.id = encode("job", got["delivery"])
        if d := got.get("delivered"):
            out.delivered_to, out.via = d["path"], d["via"]
            if d.get("message_id"):
                out.post.id = encode("post", d["message_id"])
        return link(x, out)
    got = await share(x, path=req.path, as_is=req.as_is, link=req.link if req.HasField("link") else None, **where)
    out.online = got["online"]
    if got.get("post"):
        out.post.id = encode("post", got["post"])
    else:
        out.job.id = encode("job", got["job"])
    return link(x, out)


IMPLS = {**{f"FileService.{fn.__name__}": fn for fn in (ListFiles, GetFile, CreateFile, DeleteFile, ShareFile)},
         "FileVersionService.CreateFileVersion": CreateFileVersion,
         "FilePostService.ListFilePosts": ListFilePosts,
         **{f"UploadService.{fn.__name__}": fn for fn in (CreateUpload, CompleteUpload)},
         **{f"NoteService.{fn.__name__}": fn for fn in (ListNotes, CreateNote, UpdateNote, DeleteNote)}}
