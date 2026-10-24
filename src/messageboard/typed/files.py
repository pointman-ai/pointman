"""files_service.proto's FileService, FileVersionService, FilePostService, UploadService and NoteService in core
(TYPES-5): each call is today's /v1 route underneath (v1/files.py), answered as the .proto's messages. /v1's handles
become MemberIds, its seconds Durations, its kind words the File's own kind with that kind's details. An upload's
bytes go to /v1's upload or the bucket's URLs, never as JSON, so SendUpload has no call here."""

from __future__ import annotations

from google.protobuf import json_format, struct_pb2

from pointman.v1 import common_pb2, conversations_pb2, files_pb2, files_service_pb2, ids_pb2

from ..server import deliveries
from ..server.v1 import files as v1_files
from ..server.v1.models import FileOut, NewFile, NewNote, NewRendition, NewVersion, NoteChanges, StartUpload
from . import convert
from .posts import posts_pb
from .routes import Call
from .v1bits import checked, duration, json_value, link, members, page, paged, paged_in_order, seconds, stamp, word

File, Kind = files_pb2.File, files_pb2.FileKind


def rendition_pb(r, c=None) -> files_pb2.Rendition:
    """A rendition, and (given the connection) where its bytes are while the board hasn't got them."""
    out = files_pb2.Rendition(role=r.role, name=r.name, mime=r.mime or "", size=r.size or 0, sha256=r.sha256, url=r.url)
    for held in (deliveries.held_on(c, r.sha256) or []) if c is not None else []:
        out.held_on.add(machine=ids_pb2.MachineId(value=held.get("machine") or ""), path=held.get("path") or "")
    for name in ("width", "height", "stream_url"):
        if getattr(r, name) is not None:
            setattr(out, name, getattr(r, name))
    if r.duration is not None:
        out.duration.CopyFrom(duration(r.duration))
    return out


def struct(d) -> struct_pb2.Struct | None:
    return json_format.ParseDict(d, struct_pb2.Struct()) if isinstance(d, dict) else None


def version_pb(v, ids, c=None) -> files_pb2.FileVersion:
    out = files_pb2.FileVersion(id=ids_pb2.FileVersionId(value=v.id), number=v.number, at=stamp(v.created_at),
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
        f = File(id=ids_pb2.FileId(value=q.id), name=q.name, path=q.path, created_at=stamp(q.created_at),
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
        out.id.value = u.id
    if u.part_size is not None:
        out.part_size = u.part_size
    return out


def note_pb(n, ids) -> files_pb2.Note:
    out = files_pb2.Note(id=ids_pb2.NoteId(value=n.id), file=ids_pb2.FileId(value=n.file), text=n.text,
                         resolved=n.resolved, created_at=stamp(n.created_at), updated_at=stamp(n.updated_at))
    if n.version:
        out.version.value = n.version
    if n.timecode is not None:
        out.timecode.CopyFrom(duration(n.timecode))
    for name in ("x", "y"):
        if getattr(n, name) is not None:
            setattr(out, name, getattr(n, name))
    if n.author in ids:
        out.author.CopyFrom(ids[n.author])
    if n.post:
        out.post.value = n.post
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
    f, linked = one(x.c, v1_files.get_file(req.file.value, x.request, w=x.w, p=x.p, c=x.c))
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
    v1_files.delete_file(req.file.value, x.request, w=x.w, p=x.p, c=x.c)
    return files_service_pb2.DeleteFileResponse()


def CreateFileVersion(req: files_service_pb2.CreateFileVersionRequest, x: Call):
    body = checked(NewVersion, renditions=renditions(req), caption=req.caption if req.HasField("caption") else None)
    q = v1_files.new_version(req.file.value, body, x.request, req.request_id if req.HasField("request_id") else None,
                             w=x.w, p=x.p, c=x.c)
    f, linked = one(x.c, q)
    return link(x, files_service_pb2.CreateFileVersionResponse(file=f, linked=linked))


def ListFilePosts(req: files_service_pb2.ListFilePostsRequest, x: Call) -> files_service_pb2.ListFilePostsResponse:
    every = v1_files.file_posts(req.file.value, x.request, w=x.w, p=x.p, c=x.c)
    some, more = paged(every, lambda o: o.post.id, req.page, 50, 50, order=lambda i: -int(i.rsplit("_", 1)[1]))
    posts, _ = posts_pb(x.c, [o.post for o in some])
    out = files_service_pb2.ListFilePostsResponse(file_posts=[files_pb2.FilePost(
        post=post, thread=conversations_pb2.ThreadSummary(
            id=ids_pb2.ThreadId(value=o.thread.id), title=o.thread.title or "",
            channel=ids_pb2.ChannelId(value=o.thread.channel))) for o, post in zip(some, posts)])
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
        v1_files.complete_upload(req.upload.value, x.request, w=x.w, p=x.p, c=x.c)))


def ListNotes(req: files_service_pb2.ListNotesRequest, x: Call) -> files_service_pb2.ListNotesResponse:
    every = v1_files.list_notes(req.file.value, x.request, w=x.w, p=x.p, c=x.c)
    some, more = paged_in_order(every, lambda n: n.id, req.page, 200, 500)
    notes, linked = notes_pb(x.c, some)
    out = files_service_pb2.ListNotesResponse(notes=notes, linked=linked)
    if more:
        out.page.next = more
    return link(x, out)


def CreateNote(req: files_service_pb2.CreateNoteRequest, x: Call) -> files_service_pb2.CreateNoteResponse:
    body = checked(NewNote, text=req.text, version=req.version.value if req.HasField("version") else None,
                   timecode=seconds(req.timecode) if req.HasField("timecode") else None,
                   x=req.x if req.HasField("x") else None, y=req.y if req.HasField("y") else None)
    (note,), linked = notes_pb(x.c, [v1_files.new_note(req.file.value, body, x.request, w=x.w, p=x.p, c=x.c)])
    return link(x, files_service_pb2.CreateNoteResponse(note=note, linked=linked))


def UpdateNote(req: files_service_pb2.UpdateNoteRequest, x: Call) -> files_service_pb2.UpdateNoteResponse:
    body = checked(NoteChanges, text=req.text if req.HasField("text") else None,
                   resolved=req.resolved if req.HasField("resolved") else None)
    (note,), linked = notes_pb(x.c, [v1_files.edit_note(req.note.value, body, x.request, w=x.w, p=x.p, c=x.c)])
    return link(x, files_service_pb2.UpdateNoteResponse(note=note, linked=linked))


def DeleteNote(req: files_service_pb2.DeleteNoteRequest, x: Call) -> files_service_pb2.DeleteNoteResponse:
    v1_files.delete_note(req.note.value, x.request, w=x.w, p=x.p, c=x.c)
    return files_service_pb2.DeleteNoteResponse()


IMPLS = {**{f"FileService.{fn.__name__}": fn for fn in (ListFiles, GetFile, CreateFile, DeleteFile)},
         "FileVersionService.CreateFileVersion": CreateFileVersion,
         "FilePostService.ListFilePosts": ListFilePosts,
         **{f"UploadService.{fn.__name__}": fn for fn in (CreateUpload, CompleteUpload)},
         **{f"NoteService.{fn.__name__}": fn for fn in (ListNotes, CreateNote, UpdateNote, DeleteNote)}}
