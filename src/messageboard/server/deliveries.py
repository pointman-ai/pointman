"""Deliveries: one file sent as it is from the machine it's on (S) into another's inbox (D), for an agent there or for
the machine itself (docs/dev/deliveries.md; PFE-18, thread 13661). The bytes go node to node over iroh when the two
can reach each other, and through core (the relay) when they can't; either way core keeps the record.

A delivery is a chain of jobs, each a `requests` row for one machine, made in the transaction that takes the last
one's end (`ended`), as moves are (agent_moves.py):

1. **`file.offer` on S** (`start`): params `{path, delivery}`. S hashes the file and offers it on its iroh endpoint.
2. **`file.fetch` on D,** once job 1 is done: `{sha256, size, name, into, from: S, offer, delivery}`. D fetches it
   from S into its inbox. Failed with `result.relay == false` (D can't take it): the delivery fails.
3. **`file.upload` on S,** job 2 failed otherwise (S unreachable, the offer gone, a bad checksum), or job 1 done with
   `offer: null` (iroh is off on S): `{path, sha256, delivery}`. S uploads the file to core, as push does.
4. **`file.fetch` on D again,** with `url` (core's signed /media link) in place of `from` and `offer`.

Each job's result gets `next` (the next job, `job_<id>`), so job 1's id follows the chain (GET /api/deliveries/{id}).
Every job's params carry `delivery`, core's own context, which nodes pass over: `{to, to_machine, into, post,
caption, by, path}`, and from job 2 on `id` (job 1's) and `file` (what job 1 offered).

**The record,** when the last fetch is done: a version of the asset at the offer's `rel` (or
`deliveries/<into>/<name>`), and a post, as the sender, in the thread asked for (else the receiving agent's DM with the
sender; a delivery to a machine with neither posts nothing) that names the agent, which wakes it (PFE-21). Sent
directly, the bytes aren't on the board: the blob's row says where they are (`held_on`), /media answers 404 with that,
and an upload of the same bytes later stores them and clears it. A delivery that fails posts one line saying why, with
no mention, so nobody's woken for it, unless share_file is still waiting on it: then the tool tells its caller, and
nothing is posted (`follow`; MB-593).

**Shared into a thread** from the sender's own machine (share_file with a path outside the Mac's watched folder,
MB-873; `share`): one job, `file.upload` on S, `{path, delivery: {by, path, post: {thread_id | channel_id + title,
text, link}}}`, with no `to_machine`. S's node sends from its own folders and from the agent `by`'s own there (its
folder, private home and scratch, as S's registry has them). Once it's done, core has the bytes: the record is a
version of `shared/<by>/<name>` and a post as the sender in that thread, with its text (`_shared`), and no fetch.
"""

from __future__ import annotations

import logging
import re
from pathlib import PurePosixPath

from ..typed import jobparams
from . import board, db, names, sessions

log = logging.getLogger(__name__)

OFFER, FETCH, UPLOAD = "file.offer", "file.fetch", "file.upload"
KINDS = (OFFER, FETCH, UPLOAD)
OPEN = ("queued", "running")
ENDED = ("done", "failed", "cancelled")
# A share_file waiting on its delivery renews this each time it looks (every 5 s at most): while it holds, a failure
# isn't posted, since the tool says it to its caller (loupe, thread 649 [18070]; MB-593)
FOLLOW_LEASE = 15.0
HEX64 = re.compile(r"[0-9a-f]{64}")       # a sha256, an iroh ID, an offer's key
MAX_INTO = 8                              # parts of `into`, a folder under D's inbox
MAX_HELD = 8                              # places a held blob's row remembers
VIAS = ("direct", "local", "relay", "already")      # how a fetch got the bytes (file.fetch's result)


class Refused(Exception):
    """A delivery that can't start: its HTTP status and why."""

    def __init__(self, status: int, message: str):
        super().__init__(message)
        self.status = status


# ---------------------------------------------------------------- starting one


def clean_into(into: str | None) -> str | None:
    """`into` as D's folder under its inbox: relative, no `..`, at most 8 parts (None: the inbox itself)."""
    into = (into or "").strip()
    if not into:
        return None
    parts = [p for p in into.split("/") if p not in ("", ".")]
    if into.startswith(("/", "~")) or "\\" in into or "\0" in into or ".." in parts:
        raise Refused(400, f"into: {into!r} isn't a folder under the inbox (relative, with no ..)")
    if len(parts) > MAX_INTO:
        raise Refused(400, f"into: {into!r} is {len(parts)} folders deep; at most {MAX_INTO}")
    return "/".join(parts) or None


def resolve_to(conn, to: str, workspace_id: int) -> tuple[str, str | None]:
    """`to` as (D, the agent): `@editor` is the machine the agent is registered on, anything else a machine."""
    from .agent_registry import IN_REGISTRY

    to = (to or "").strip()
    if to.startswith("@"):
        handle = to[1:].lower()
        row = conn.execute(f"""SELECT m.handle, {names.machine_named('s.machine_id')} FROM members m JOIN agent_settings s ON s.member_id = m.id
                               WHERE m.handle = ? AND m.kind = 'agent' AND m.despawned_at IS NULL AND {IN_REGISTRY}
                               AND s.workspace_id = ?""", (handle, workspace_id)).fetchone()
        if row is None:
            raise Refused(404, f"to: no agent @{handle} in this workspace's registry")
        if not row["machine"]:
            raise Refused(409, f"to: @{row['handle']} isn't registered on a machine, so there's no inbox to send to")
        return row["machine"], row["handle"]
    machine = sessions.clean_machine(to)
    if not machine:
        raise Refused(400, "to: an agent (@editor) or a machine (mac-m4)")
    return machine, None


def start(conn, streams, *, member_id: int, handle: str, machine: str, workspace_id: int, path: str, to: str,
          into: str | None = None, thread_id: int | None = None, channel_id: int | None = None,
          title: str | None = None, text: str | None = None, by: str | None = None) -> dict:
    """Inside a transaction: a delivery of `path` on `machine` (S), as the member asking, to `to`. Job 1 queued on S;
    `{id, from, to_machine, to_agent}`. Refused when `to` or `into` doesn't hold, the thread isn't theirs to post in,
    or either node isn't on the stream taking its kind."""
    path = (path or "").strip()
    if not path or "\0" in path:
        raise Refused(400, "path: the file on the sending machine")
    into = clean_into(into)
    dest, agent = resolve_to(conn, to, workspace_id)
    post = where(conn, member_id, thread_id, channel_id, title)
    for m, kind in ((machine, OFFER), (dest, FETCH)):
        if not streams.takes(m, kind, workspace_id):
            raise Refused(409, f"{m}'s node isn't connected, or doesn't take {kind}: update it (`pointman upgrade` "
                               "there)")
    delivery = {"to": f"@{agent}" if agent else dest, "to_machine": dest, "into": into, "post": post,
                "caption": (text or "").strip() or None, "by": (by or "").strip() or None, "path": path}
    t = db.now()
    rid = conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine_id, workspace_id, created_at,
                                                updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                       (OFFER, db.dumps(jobparams.params(OFFER, {"path": path, "delivery": delivery})), handle,
                        member_id, names.known_machine(conn, machine),
                        workspace_id, t, t)).fetchone()[0]
    return {"id": rid, "from": machine, "to_machine": dest, "to_agent": agent}


def share(conn, streams, *, member_id: int, handle: str, machine: str, workspace_id: int, path: str,
          thread_id: int | None = None, channel_id: int | None = None, title: str | None = None,
          text: str | None = None, link: dict | None = None) -> int:
    """Inside a transaction: a file shared into a thread from the sender's own machine (S), as it is (share_file with a
    path outside the Mac's watched folder, MB-873). One job, `file.upload` on S, by `handle`: S's node sends only from
    its own folders and that agent's own there (its folder, private home and scratch, as S's registry has them). Its
    end is the record (`_shared`), not a fetch. Its id; refused when the path isn't a full one, there's nowhere to
    post, the thread isn't theirs to post in, or S's node doesn't take uploads."""
    path = (path or "").strip()
    if not path.startswith("/") or "\0" in path:
        raise Refused(400, f"path: {path!r} isn't a full path on {machine} (/…)")
    post = where(conn, member_id, thread_id, channel_id, title)
    if post is None:
        raise Refused(400, "say where: a thread, or a channel and a title for a new thread")
    if not streams.takes(machine, UPLOAD, workspace_id):
        raise Refused(409, f"{machine}'s node isn't connected, or doesn't take {UPLOAD}: update it (`pointman upgrade` "
                           "there)")
    post |= {k: v for k, v in (("text", text or None), ("link", link)) if v}
    t = db.now()
    return conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine_id, workspace_id,
                                                 created_at, updated_at)
                           VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                        (UPLOAD, db.dumps(jobparams.params(UPLOAD, {"path": path, "delivery": {
                            "post": post, "by": handle, "path": path}})), handle, member_id,
                         names.known_machine(conn, machine), workspace_id, t, t)).fetchone()[0]


def where(conn, member_id: int, thread_id: int | None, channel_id: int | None, title: str | None) -> dict | None:
    """Where the delivery's post goes, as the sender may post: a thread, or a new one in a channel (with a title).
    None: the receiving agent's DM with the sender, or nowhere for a machine."""
    try:
        if thread_id is not None:
            root = board.message(conn, thread_id)
            if not board.can_see(conn, board.channel(conn, root["channel_id"]), member_id):
                raise Refused(403, f"thread {thread_id}: not one you can post in")
            return {"thread_id": root["thread_id"] or root["id"]}
        if channel_id is not None:
            if not (title or "").strip():
                raise Refused(400, "a new thread needs a title (or give thread_id)")
            if not board.can_see(conn, board.channel(conn, channel_id), member_id):
                raise Refused(403, f"channel {channel_id}: not one you can post in")
            return {"channel_id": channel_id, "title": " ".join(title.split())[:200]}
    except board.BoardError as e:
        raise Refused(404, str(e)) from None
    return None


# ---------------------------------------------------------------- the chain


def ended(conn, job_id: int, ctx) -> None:
    """A delivery's job just ended (inside the transaction that took its status and result): the next job, the
    record, or the line saying it failed. `ctx`: core's (media_url, insert_version)."""
    job = conn.execute(f"{names.JOBS} WHERE id = ?", (job_id,)).fetchone()
    params = db.loads(job["params"], {}) or {}
    result = db.loads(job["result"], {}) or {}
    result = result if isinstance(result, dict) else {}
    delivery = params.get("delivery") if isinstance(params.get("delivery"), dict) else {}
    if result.get("next") or result.get("delivered"):
        return                                      # (taken already)
    done, why = job["status"] == "done", _why(job)
    if job["kind"] == OFFER:
        if not done:
            return _failed(conn, job, delivery, why, params.get("path"))
        file, bad = _offered(result)
        if bad:
            return _fail(conn, job, delivery, bad, params.get("path"))
        delivery = {**delivery, "id": job["id"], "file": file}
        if result.get("offer") is None:
            # iroh is off on S: no direct fetch can work, so straight to the relay
            _queue(conn, job, UPLOAD, job["machine"], {"path": _sent(delivery), "sha256": file["sha256"],
                                                       "delivery": delivery}, result)
        else:
            nxt = {"sha256": file["sha256"], "size": file["size"], "name": file["name"],
                   "into": delivery.get("into"), "from": job["machine"], "offer": result["offer"], "delivery": delivery}
            _queue(conn, job, FETCH, delivery.get("to_machine"), nxt, result)
    elif job["kind"] == FETCH:
        relayed = "url" in params
        if done:
            return _landed(conn, job, params, delivery, result, ctx)
        if relayed or job["status"] == "cancelled" or result.get("relay") is False:
            return _failed(conn, job, delivery, why)
        first = conn.execute(f"SELECT {names.machine_named('machine_id')} FROM requests WHERE id = ?",
                             (delivery.get("id"),)).fetchone()
        if first is None:
            return _failed(conn, job, delivery, why)
        nxt = {"path": _sent(delivery), "sha256": params.get("sha256"), "delivery": delivery}
        _queue(conn, job, UPLOAD, first["machine"], nxt, result)
    elif job["kind"] == UPLOAD:
        if not done:
            return _failed(conn, job, delivery, why)
        sha = result.get("sha256") if isinstance(result.get("sha256"), str) else params.get("sha256")
        blob = conn.execute("SELECT size, mime, held_on FROM blobs WHERE sha256 = ?", (sha,)).fetchone() \
            if isinstance(sha, str) and HEX64.fullmatch(sha) else None
        if blob is None or blob["held_on"] is not None:
            return _fail(conn, job, delivery, f"core hasn't got {str(sha)[:12]}… (its upload didn't finish)")
        if delivery.get("post") and not delivery.get("to_machine"):
            return _shared(conn, job, params, delivery, result, sha, blob, ctx)    # into a thread: no fetch follows
        file = {**(delivery.get("file") or {}), "sha256": sha, "size": blob["size"]}   # what was uploaded
        name = file.get("name") or "file"
        nxt = {"sha256": sha, "size": blob["size"], "name": name, "into": delivery.get("into"),
               "url": ctx.media_url(sha, name), "delivery": {**delivery, "file": file}}
        _queue(conn, job, FETCH, delivery.get("to_machine"), nxt, result)


def _queue(conn, job, kind: str, machine: str | None, params: dict, result: dict) -> None:
    """The chain's next job, as the same member, and `next` in this one's result."""
    from .v1.common import encode      # (v1's routers import this module)

    try:
        number = names.known_machine(conn, machine)
    except names.NotFound as e:             # renamed since the delivery began: it ends here, saying so
        return _fail(conn, job, params.get("delivery") or {}, str(e))
    t = db.now()
    rid = conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine_id, workspace_id,
                                                created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                       (kind, db.dumps(jobparams.params(kind, params)), job["created_by"], job["member_id"], number,
                        job["workspace_id"], t, t)).fetchone()[0]
    conn.execute("UPDATE requests SET result = ? WHERE id = ?", (db.dumps({**result, "next": encode("job", rid)}),
                                                                job["id"]))


def _offered(result: dict) -> tuple[dict | None, str | None]:
    """Job 1's file (`{sha256, size, name, mime, mtime, rel, path}`), its offer checked (null: iroh is off on S); else why
    it can't be fetched."""
    sha, size, name, offer = result.get("sha256"), result.get("size"), result.get("name"), result.get("offer")
    if not (isinstance(sha, str) and HEX64.fullmatch(sha)):
        return None, "its result has no sha256"
    if not (isinstance(size, int) and not isinstance(size, bool) and size >= 0):
        return None, "its result doesn't say the file's size"
    if not (isinstance(name, str) and name.strip() and "/" not in name and name not in (".", "..")):
        return None, "its result doesn't name the file"
    if offer is not None and not _offer_ok(offer):
        return None, f"{name} isn't offered (offer: its node's iroh ID, relay, addrs and key; null with iroh off)"
    text = lambda k: v if isinstance(v := result.get(k), str) and v else None      # noqa: E731
    mtime = result.get("mtime") if isinstance(result.get("mtime"), (int, float)) else None
    rel = text("rel")
    if rel and (rel.startswith("/") or ".." in PurePosixPath(rel).parts):
        rel = None
    path = text("path") if (text("path") or "").startswith("/") else None      # where it is on S, absolute
    return {"sha256": sha, "size": size, "name": name, "mime": text("mime"), "mtime": mtime, "rel": rel,
            "path": path}, None


def _offer_ok(offer) -> bool:
    """Where S offers the file: its iroh endpoint (`{iroh, relay, addrs}`) and the offer's own key."""
    if not isinstance(offer, dict):
        return False
    iroh, relay, addrs, key = (offer.get(k) for k in ("iroh", "relay", "addrs", "key"))
    return (isinstance(iroh, str) and HEX64.fullmatch(iroh) is not None and (relay is None or isinstance(relay, str))
            and isinstance(addrs, list) and all(isinstance(a, str) for a in addrs)
            and isinstance(key, str) and HEX64.fullmatch(key) is not None)


def _sent(delivery: dict) -> str | None:
    """The file's path on S: as file.offer found it (absolute), else as it was asked for (`~/…`, say)."""
    return (delivery.get("file") or {}).get("path") or delivery.get("path")


def _why(job) -> str:
    return (job["message"] or "").strip() or ("cancelled" if job["status"] == "cancelled" else f"{job['kind']} failed")


def _fail(conn, job, delivery: dict, why: str, path: str | None = None) -> None:
    """A job that said it was done but can't be followed: failed, saying why, and the delivery with it."""
    conn.execute("UPDATE requests SET status = 'failed', message = ?, updated_at = ? WHERE id = ?",
                 (why, db.now(), job["id"]))
    _failed(conn, job, delivery, why, path)


def follow(conn, delivery_id: int, waiting: bool) -> None:
    """Inside a transaction: share_file is waiting on this delivery, or share (its first job: a file.offer, or a
    share's file.upload), for FOLLOW_LEASE more seconds, or has stopped."""
    row = conn.execute("SELECT kind, params FROM requests WHERE id = ?", (delivery_id,)).fetchone()
    params = (db.loads(row["params"], {}) or {}) if row else {}
    if row is None or row["kind"] not in (OFFER, UPLOAD) or not isinstance(params, dict):
        return
    params["followed_until"] = db.now() + FOLLOW_LEASE if waiting else 0
    conn.execute("UPDATE requests SET params = ? WHERE id = ?",
                 (db.dumps(jobparams.params(row["kind"], params)), delivery_id))


def _followed(conn, delivery_id: int | None) -> bool:
    row = conn.execute("SELECT params FROM requests WHERE id = ?", (delivery_id,)).fetchone() if delivery_id else None
    params = (db.loads(row["params"], {}) or {}) if row else {}
    return isinstance(params, dict) and (params.get("followed_until") or 0) > db.now()


def _failed(conn, job, delivery: dict, why: str, path: str | None = None) -> None:
    """The delivery failed: one line where its post would have gone, with no mention, so nobody's woken for it. None
    while share_file is waiting on it: the tool says it to its caller, so a line would only repeat it."""
    if _followed(conn, delivery.get("id") or job["id"]):
        return
    name = (delivery.get("file") or {}).get("name") or PurePosixPath(path or delivery.get("path") or "file").name
    agent, machine = _agent(delivery), delivery.get("to_machine")
    line = f"couldn't deliver {name} to {f'{agent} on {machine}' if agent else machine}: {why}" if machine else \
        f"couldn't share {name} from {job['machine']}: {why}"         # a share into a thread (_shared)
    _post(conn, job, delivery, line)


def _agent(delivery: dict) -> str | None:
    to = delivery.get("to") or ""
    return to[1:] if to.startswith("@") else None


def _post(conn, job, delivery: dict, text: str, attachment: tuple[int, int] | None = None,
          shared: str | None = None) -> int | None:
    """A post as the sender where the delivery asked; else the receiving agent's DM with the sender; else none. At most
    one a delivery: posted already (a job of it that ended a second time, PFE-91), it's that one, and nobody's woken
    again."""
    post, agent = delivery.get("post") or {}, _agent(delivery)
    if (earlier := conn.execute("""SELECT id FROM messages WHERE author_id = ? AND meta IS NOT NULL
                                          AND (meta::jsonb ->> 'delivery') = ? ORDER BY id LIMIT 1""",
                                (job["member_id"], str(delivery.get("id") or job["id"]))).fetchone()) is not None:
        log.warning("delivery %s: posted already (post %s), not again", delivery.get("id") or job["id"], earlier[0])
        return earlier[0]
    try:
        if post.get("thread_id"):
            cid, thread, title = board.message(conn, post["thread_id"])["channel_id"], post["thread_id"], None
        elif post.get("channel_id"):
            cid, thread, title = post["channel_id"], None, post.get("title")
        elif agent and (m := board.member_by_handle(conn, agent)) and m["id"] != job["member_id"]:
            cid, thread, title = board.dm(conn, [job["member_id"], m["id"]]), None, None
        else:
            return None
        return board.post(conn, cid, job["member_id"], text, thread_id=thread, title=title,
                          attachments=[attachment] if attachment else None,
                          meta={"delivery": delivery.get("id") or job["id"], **({"shared": shared} if shared else {})})
    except ValueError as e:     # board.BoardError, replies.Misplaced: the thread's gone, say; the record stands
        log.warning("delivery %s: couldn't post: %s", delivery.get("id") or job["id"], e)
        return None


# ---------------------------------------------------------------- the record


def _landed(conn, job, params: dict, delivery: dict, result: dict, ctx) -> None:
    """The last fetch is done: the asset's version (held on D and S when it came directly), and the post."""
    from fastapi import HTTPException

    sha, file = params.get("sha256"), delivery.get("file") or {}
    got = result.get("sha256")
    if got is not None and got != sha:
        return _fail(conn, job, delivery, f"its sha256 is {str(got)[:12]}…, not {str(sha)[:12]}…")
    # direct, local (S is D), relay, or already (those bytes were at that path: nothing fetched)
    relayed = "url" in params
    via = result.get("via") if result.get("via") in VIAS else "relay" if relayed else "direct"
    dest, path = job["machine"], result.get("path") if isinstance(result.get("path"), str) else None
    size = file.get("size") if isinstance(file.get("size"), int) else params.get("size")
    first = conn.execute(f"SELECT {names.machine_named('machine_id')} FROM requests WHERE id = ?",
                         (delivery.get("id"),)).fetchone()
    source = first["machine"] if first else None
    if not relayed:         # the board never had the bytes: they're on D, and still on S
        hold(conn, sha, size, file.get("mime"), [{"machine": dest, "path": path},
                                                 {"machine": source, "path": _sent(delivery)}])
    name = file.get("name") or params.get("name") or "file"
    into = delivery.get("into")
    rel = file.get("rel") or "/".join(["deliveries", *([into] if into else []), name])
    parts = rel.split("/")
    slug = parts[0] if len(parts) > 1 else "misc"              # (as push names a file's project)
    number = {k: v for k in ("seconds", "mb_s")
              if isinstance(v := result.get(k), (int, float)) and not isinstance(v, bool)}
    delivered = {"to": delivery.get("to"), "machine": dest, "path": path, "via": via,
                 "seconds": number.get("seconds"), "mb_s": number.get("mb_s")}
    body = {"project": {"slug": slug, "name": slug}, "asset": {"path": rel, "title": name, "kind": "other"},
            "caption": delivery.get("caption"),
            "files": [{"role": "file", "sha256": sha, "name": name, "size": size, "mime": file.get("mime")}],
            "source": {"path": _sent(delivery), "size": size, "mtime": file.get("mtime"), "host": source},
            "meta": {"delivered": delivered}}
    try:
        asset_id, version_id, _, _ = ctx.insert_version(conn, body, delivery.get("by") or job["created_by"],
                                                        job["workspace_id"])
    except HTTPException as e:
        return _fail(conn, job, delivery, f"core couldn't record it: {e.detail}")
    agent = _agent(delivery)
    caption = " ".join(x for x in (f"@{agent}" if agent else "", delivery.get("caption") or "") if x)
    speed = f", {_speed(delivered['mb_s'])}" if delivered["mb_s"] else ""
    line = f"→ {dest}:{path or name} · {_size(size)} · {via}{speed}"
    message_id = _post(conn, job, delivery, f"{caption}\n{line}" if caption else line, (asset_id, version_id), rel)
    conn.execute("UPDATE requests SET result = ? WHERE id = ?", (db.dumps({**result, "delivered": {
        "asset_id": asset_id, "version_id": version_id, "message_id": message_id, "path": path, "via": via}}),
        job["id"]))


def _shared(conn, job, params: dict, delivery: dict, result: dict, sha: str, blob, ctx) -> None:
    """A file shared into a thread from S is on the board (`share`): a version of `shared/<handle>/<name>`, by the
    sender, as it is (kind other; an image stays an image), and the post, as the sender, in the thread, with what they
    said. Shared again at the same path, it's that asset's next version (MB-873)."""
    from fastapi import HTTPException

    by = delivery.get("by") or job["created_by"]
    sent = params.get("path") or delivery.get("path") or "file"
    name = PurePosixPath(sent).name or "file"
    rel = f"shared/{by}/{name}"
    post = delivery.get("post") or {}
    body = {"project": {"slug": "shared", "name": "shared"}, "asset": {"path": rel, "title": name, "kind": "other"},
            "files": [{"role": "file", "sha256": sha, "name": name, "size": blob["size"], "mime": blob["mime"]}],
            "source": {"path": sent, "size": blob["size"], "host": job["machine"]},
            "meta": {"link": post["link"]} if post.get("link") else {}}
    try:
        asset_id, version_id, _, _ = ctx.insert_version(conn, body, by, job["workspace_id"])
    except HTTPException as e:
        return _fail(conn, job, delivery, f"core couldn't record it: {e.detail}")
    message_id = _post(conn, job, delivery, post.get("text") or "", (asset_id, version_id), rel)
    conn.execute("UPDATE requests SET result = ? WHERE id = ?", (db.dumps({**result, "delivered": {
        "asset_id": asset_id, "version_id": version_id, "message_id": message_id, "path": sent}}), job["id"]))


def hold(conn, sha: str, size: int | None, mime: str | None, places: list[dict]) -> None:
    """Bytes delivered directly, not on the board: the blob's row says where they are (newest first). Bytes the board
    has already stay as they are."""
    row = conn.execute("SELECT held_on FROM blobs WHERE sha256 = ?", (sha,)).fetchone()
    if row is not None and row["held_on"] is None:
        return                                   # stored: an upload (a push, a relay) got here first
    was = row["held_on"] if row is not None and isinstance(row["held_on"], list) else []
    held, seen = [], set()
    for p in [*places, *was]:
        if isinstance(p, dict) and p.get("machine") and p.get("path") and (p["machine"], p["path"]) not in seen:
            seen.add((p["machine"], p["path"]))
            held.append({"machine": p["machine"], "path": p["path"]})
    conn.execute("""INSERT INTO blobs (sha256, size, mime, created_at, held_on) VALUES (?, ?, ?, ?, ?::jsonb)
                    ON CONFLICT (sha256) DO UPDATE SET held_on = excluded.held_on""",
                 (sha, size or 0, mime, db.now(), db.dumps(held[:MAX_HELD])))


def held_on(conn, sha: str) -> list[dict] | None:
    """Where a blob's bytes are when the board hasn't got them (a direct delivery's); None when it has."""
    row = conn.execute("SELECT held_on FROM blobs WHERE sha256 = ?", (sha,)).fetchone()
    return row["held_on"] if row is not None and isinstance(row["held_on"], list) else None


def where_held(places: list[dict]) -> str:
    """`mac-m4:~/Pointman/Inbox/x.mov, nixos:/srv/x.mov`, to say where held bytes are."""
    return ", ".join(f"{p.get('machine')}:{p.get('path')}" for p in places)


def _size(n) -> str:
    if not isinstance(n, int):
        return "? bytes"
    for unit, scale in (("GB", 1e9), ("MB", 1e6), ("KB", 1e3)):
        if n >= scale:
            return f"{n / scale:.1f} {unit}"
    return f"{n} bytes"


def _speed(mb_s: float) -> str:
    return f"{mb_s:.0f} MB/s" if mb_s >= 10 else f"{mb_s:.1f} MB/s"


def unkeyed(kind: str, params, result):
    """A job's params and result as a listing shows them: a delivery's without its offer's key, which only D's node
    gets (in its job's command), so knowing a file's sha256 and S's address isn't enough to fetch it."""
    if kind not in KINDS:
        return params, result
    drop = lambda d: {**d, "offer": {k: v for k, v in d["offer"].items() if k != "key"}} \
        if isinstance(d, dict) and isinstance(d.get("offer"), dict) else d       # noqa: E731
    return drop(params), drop(result)


# ---------------------------------------------------------------- following one


def chain(conn, first_id: int) -> list:
    """Job 1 and every job after it, by `next`."""
    from .v1.common import decode      # (v1's routers import this module)

    jobs, rid = [], first_id
    while rid is not None and len(jobs) < 8:
        row = conn.execute(f"{names.JOBS} WHERE id = ?", (rid,)).fetchone()
        if row is None or row["kind"] not in KINDS:
            break
        jobs.append(row)
        nxt = (db.loads(row["result"], {}) or {}).get("next") if row["result"] else None
        try:
            rid = decode("job", nxt) if isinstance(nxt, str) else None
        except Exception:
            rid = None
    return jobs


def out(conn, first) -> dict:
    """GET /api/deliveries/{id}: where the delivery is (its newest job), and once landed what it made."""
    jobs = chain(conn, first["id"])
    last = jobs[-1]
    params = db.loads(first["params"], {}) or {}
    delivery = params.get("delivery") or {}
    result = db.loads(last["result"], {}) or {}
    landed = result.get("delivered") if last["kind"] == FETCH and last["status"] == "done" else None
    status = "done" if landed else ("failed" if last["status"] in ("failed", "cancelled") else "running"
                                    if any(j["status"] != "queued" for j in jobs) else "queued")
    return {"id": first["id"], "status": status, "from": first["machine"], "to_machine": delivery.get("to_machine"),
            "to_agent": _agent(delivery), "path": params.get("path"), "into": delivery.get("into"),
            "job": {"id": last["id"], "kind": last["kind"], "status": last["status"], "message": last["message"],
                    "progress": last["progress"]},
            "jobs": len(jobs), "delivered": landed}
