"""memory_service.proto's MemoryService in core (TYPES-5): each call is today's /v1 route underneath (v1/memories.py),
answered as the .proto's messages. A memory is its member's own; /v1's handles become MemberIds."""

from __future__ import annotations

from pointman.v1 import common_pb2, conversations_pb2, ids_pb2, memory_pb2, memory_service_pb2

from ..server.v1 import memories as v1_mem
from ..server.v1.common import ApiError
from ..server.v1.models import MemoryChanges, NewMemory
from .routes import Call
from .v1bits import checked, members, page, stamp, value, word

Kind = memory_pb2.Memory.Kind


def memory_pb(m) -> memory_pb2.Memory:
    """/v1's MemoryOut as a Memory."""
    return memory_pb2.Memory(
        id=ids_pb2.MemoryId(value=m.id), kind=value(Kind, m.kind), text=m.text,
        sources=[memory_pb2.Memory.Source(post=ids_pb2.PostId(value=r.post), thread=ids_pb2.ThreadId(value=r.thread))
                 for r in m.refs],
        created_at=stamp(m.created_at), updated_at=stamp(m.updated_at))


def threads(ms) -> common_pb2.Linked:
    """The threads memories' posts are in, once each."""
    seen = {}
    for m in ms:
        for r in m.refs:
            seen.setdefault(r.thread, conversations_pb2.ThreadSummary(id=ids_pb2.ThreadId(value=r.thread),
                                                                      title=r.thread_title))
    return common_pb2.Linked(threads=list(seen.values()))


def ListMemories(req: memory_service_pb2.ListMemoriesRequest, x: Call) -> memory_service_pb2.ListMemoriesResponse:
    after, limit = page(req.page, 50, 200)
    got = v1_mem.list_memories(word(req.kind, Kind) if req.HasField("kind") else None, after, limit,
                               w=x.w, p=x.p, c=x.c)
    out = memory_service_pb2.ListMemoriesResponse(memories=[memory_pb(m) for m in got.items], linked=threads(got.items))
    if got.next:
        out.page.next = got.next
    return out


def CreateMemory(req: memory_service_pb2.CreateMemoryRequest, x: Call) -> memory_service_pb2.CreateMemoryResponse:
    body = checked(NewMemory, text=req.text, kind=word(req.kind, Kind) if req.HasField("kind") else "note",
                   refs=[p.value for p in req.posts])
    m = v1_mem.new_memory(body, w=x.w, p=x.p, c=x.c)
    return memory_service_pb2.CreateMemoryResponse(memory=memory_pb(m), linked=threads([m]))


def UpdateMemory(req: memory_service_pb2.UpdateMemoryRequest, x: Call) -> memory_service_pb2.UpdateMemoryResponse:
    refs = None
    if req.posts_add or req.posts_remove:   # the list changes by adding and taking away, so the rest stays
        now = [r.post for r in v1_mem.memory_out(x.c, x.p.member_id, v1_mem.own(x.c, x.p, req.memory.value)).refs]
        gone = {p.value for p in req.posts_remove}
        refs = [r for r in now if r not in gone]
        refs += [p.value for p in req.posts_add if p.value not in refs]
        if len(refs) > 20:
            raise ApiError(422, "invalid_request", "posts_add: a memory comes from at most 20 posts")
    body = checked(MemoryChanges, text=req.text if req.HasField("text") else None,
                   kind=word(req.kind, Kind) if req.HasField("kind") else None, refs=refs)
    m = v1_mem.edit_memory(req.memory.value, body, w=x.w, p=x.p, c=x.c)
    return memory_service_pb2.UpdateMemoryResponse(memory=memory_pb(m), linked=threads([m]))


def DeleteMemory(req: memory_service_pb2.DeleteMemoryRequest, x: Call) -> memory_service_pb2.DeleteMemoryResponse:
    v1_mem.forget_memory(req.memory.value, w=x.w, p=x.p, c=x.c)
    return memory_service_pb2.DeleteMemoryResponse()


def near(posts, ids) -> list[memory_pb2.NearPost]:
    return [memory_pb2.NearPost(id=ids_pb2.PostId(value=n.id), author=ids.get(n.author), created_at=stamp(n.created_at),
                                text=n.text) for n in posts]


def RecallMemories(req: memory_service_pb2.RecallMemoriesRequest, x: Call) -> memory_service_pb2.RecallMemoriesResponse:
    scope = memory_pb2.RecallScope.Name(req.scope).removeprefix("RECALL_SCOPE_").lower() if req.HasField("scope") else "all"
    got = v1_mem.recall(x.request, req.query, scope, req.limit if req.HasField("limit") else 10,
                        w=x.w, p=x.p, c=x.c)
    hits = [h for h in got.hits if h.type == "post"]
    ids, summaries = members(x.c, [h.author for h in hits] + [n.author for h in hits for n in h.before + h.after])
    out = memory_service_pb2.RecallMemoriesResponse(unanswered=got.unanswered)
    seen = {}
    for n in got.notes:
        out.notes.append(memory_pb2.RecallNote(
            id=ids_pb2.MemoryId(value=n.id), kind=value(memory_pb2.RecallNote.Kind, n.kind), text=n.text,
            thread=ids_pb2.ThreadId(value=n.thread), posts=[ids_pb2.PostId(value=p) for p in n.posts],
            updated_at=stamp(n.updated_at), score=n.score, **({"about": n.about} if n.about else {})))
        seen.setdefault(n.thread, conversations_pb2.ThreadSummary(id=ids_pb2.ThreadId(value=n.thread),
                                                                  title=n.thread_title))
    for h in got.hits:
        hit = memory_pb2.RecallHit(score=h.score, lanes=h.lanes)
        if h.type == "memory":
            hit.memory.CopyFrom(memory_pb(h.memory))
        else:
            hit.post.CopyFrom(memory_pb2.RecallPost(
                id=ids_pb2.PostId(value=h.post), thread=ids_pb2.ThreadId(value=h.thread),
                channel=ids_pb2.ChannelId(value=h.channel), author=ids.get(h.author), created_at=stamp(h.created_at),
                text=h.text or "", before=near(h.before, ids), after=near(h.after, ids),
                memories=[memory_pb2.RecallPost.Citing(id=ids_pb2.MemoryId(value=m.id), kind=value(Kind, m.kind),
                                                       text=m.text) for m in h.memories]))
            seen.setdefault(h.thread, conversations_pb2.ThreadSummary(
                id=ids_pb2.ThreadId(value=h.thread), title=h.thread_title or "",
                channel=ids_pb2.ChannelId(value=h.channel)))
        out.hits.append(hit)
    out.linked.CopyFrom(common_pb2.Linked(threads=list(seen.values()), members=summaries))
    return out


IMPLS = {f"MemoryService.{fn.__name__}": fn
         for fn in (ListMemories, CreateMemory, UpdateMemory, DeleteMemory, RecallMemories)}
