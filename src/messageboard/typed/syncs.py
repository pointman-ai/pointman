"""syncs_service.proto's calls in core (TYPES-5), each over today's /v1 route functions (server/v1/syncs.py)."""

from __future__ import annotations

from pointman.v1 import ids_pb2, syncs_pb2, syncs_service_pb2 as svc

from ..server.v1 import syncs as v1_syncs
from ..server.v1.models import NewSync
from .agents import Links, body, member_id, page, paged, put, stamp
from .routes import Call


def sync_pb(c, links: Links, s) -> syncs_pb2.Sync:
    """Today's SyncItemOut as a Sync; its thread's title goes in linked."""
    out = syncs_pb2.Sync(id=ids_pb2.SyncId(value=s.id), path=s.path, channel=ids_pb2.ChannelId(value=s.channel),
                         thread=ids_pb2.ThreadId(value=s.thread), created_at=stamp(s.created_at),
                         include_existing=s.include_existing, paused=s.paused)
    put(out, "created_by", member_id(c, s.created_by))
    put(out, "last_synced_at", stamp(s.last_synced_at))
    links.thread(s.thread, s.thread_title, s.channel)
    return out


def ListSyncs(req: svc.ListSyncsRequest, x: Call) -> svc.ListSyncsResponse:
    links = Links(x.c, x.w.id)
    got, nxt = page(v1_syncs.list_syncs(w=x.w, p=x.p, c=x.c), req.page, key=lambda s: s.id)
    out = svc.ListSyncsResponse(syncs=[sync_pb(x.c, links, s) for s in got])
    out.linked.CopyFrom(links.linked())
    return paged(out, nxt)


def CreateSync(req: svc.CreateSyncRequest, x: Call) -> svc.CreateSyncResponse:
    b = body(NewSync, path=req.path, thread=req.thread.value if req.HasField("thread") else None,
             channel=req.channel.value if req.HasField("channel") else None,
             title=req.title if req.HasField("title") else None, include_existing=req.include_existing)
    links = Links(x.c, x.w.id)
    s = sync_pb(x.c, links, v1_syncs.new_sync(b, w=x.w, p=x.p, c=x.c))
    return svc.CreateSyncResponse(sync=s, linked=links.linked())


def DeleteSync(req: svc.DeleteSyncRequest, x: Call) -> svc.DeleteSyncResponse:
    v1_syncs.delete_sync(req.sync.value, w=x.w, p=x.p, c=x.c)
    return svc.DeleteSyncResponse()


def GetFolder(req: svc.GetFolderRequest, x: Call) -> svc.GetFolderResponse:
    f = v1_syncs.browse(x.request, path=req.path, w=x.w, p=x.p, c=x.c)
    out = syncs_pb2.Folder(path=f.path)
    put(out, "root", f.root)
    put(out, "updated_at", stamp(f.updated_at))
    for e in f.entries:
        entry = out.entries.add(name=e.name, path=e.path, dir=e.dir, size=e.size)
        if e.mtime:
            entry.modified_at.CopyFrom(stamp(e.mtime))
        put(entry, "count", e.count)
        put(entry, "kind", e.kind)
        if e.file:
            entry.file.value = e.file
    return svc.GetFolderResponse(folder=out)


IMPLS = {f"{service}.{fn.__name__}": fn for service, fns in (
    ("SyncService", (ListSyncs, CreateSync, DeleteSync)), ("FolderService", (GetFolder,))) for fn in fns}
