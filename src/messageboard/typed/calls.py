"""calls_service.proto's CallService in core (VOICE-16, docs/dev/calls.md): calls in threads, hosted by one machine's
node. People start, join, leave, mute and end them; anyone in one shows things in it; and only the node of the call's
machine reports who's in it, its captions and its end.

Core keeps who started it, who joined (JoinCall, until LeaveCall: only they open its pane), who's in it as its node
reports them, everyone ever in it, and its final captions, which become the transcript on its card when it ends. Each
change is a call.started, call.updated or call.ended event in its thread's channel (pg.SCHEMA's events_call). Core
tells the node through jobs: call.start, call.invite, call.show, call.member and call.end.

Every call ends with a reason: EndCall (ENDED), the node's CloseCall (EMPTY, ERROR, SHUTDOWN), or core itself (tick):
ERROR when no node takes call.start in 30 s, SHUTDOWN when its node is off the stream 60 s, and SHUTDOWN for the live
calls a node's hello leaves out (hello). A call whose machine's node has been off the stream 30 s already doesn't start
at all: StartCall says which machine and since when (VOICE-48)."""

from __future__ import annotations

import hashlib
import json
import logging
import tempfile
import time
from pathlib import Path

from google.protobuf import duration_pb2, json_format

from pointman.v1 import blocks_pb2, calls_pb2, calls_service_pb2 as cs, refs_pb2, jobs_pb2

from ..env import env
from ..server import audit, board, names, node_binding, permissions
from ..server import db as core_db
from ..server.v1.common import ApiError, encode
from . import blockrows, convert, jobparams
from .routes import Call, kind_of

log = logging.getLogger(__name__)
C = calls_pb2.Call
STATES = {"starting": C.STATE_STARTING, "live": C.STATE_LIVE, "ended": C.STATE_ENDED}
REASONS = {"ended": C.END_REASON_ENDED, "empty": C.END_REASON_EMPTY, "error": C.END_REASON_ERROR,
           "shutdown": C.END_REASON_SHUTDOWN}
WORDS = {v: k for k, v in REASONS.items()}
START_WAIT = 30         # seconds: no node took call.start, so it ends with ERROR
NODE_GONE = 60          # seconds its node is off the stream before it ends with SHUTDOWN
CAPTION_GRACE = 60      # seconds after its end a call still takes captions, into its transcript
CARD_BYTES = 32_000     # the transcript's lines on the card at most (a post is at most 64 KiB): the latest that fit
CARD_SHOWN = 12         # lines shown before "Show all"
DEFAULT_MACHINE = "mac-m4"
PERSON_WAIT = 60        # seconds a call waits with no person in it before its node closes it EMPTY (call.start)
AGENT_WAIT = 600        # an agent's call waits longer for a person to come (VOICE-25)
SH = calls_pb2.CallShare
SHARE_KINDS = {"camera": SH.KIND_CAMERA, "screen": SH.KIND_SCREEN, "pane": SH.KIND_PANE}
SHARE_ENDS = {"stopped": SH.END_REASON_STOPPED, "left": SH.END_REASON_LEFT, "pane_closed": SH.END_REASON_PANE_CLOSED,
              "call_ended": SH.END_REASON_CALL_ENDED, "no_frames": SH.END_REASON_NO_FRAMES}
PANE_SHARES = 4         # video panes shown in a call at once (VOICE-32): a camera and a screen are one each a person
SHARE_NOS = 65535       # a share's `no` on the wire is 1..65535, never used again in its call


def call_id(n: int) -> str:
    """A call's id as the .proto writes it (CallId: call_N)."""
    return f"call_{n}"


def machine_default() -> str:
    """The workspace's call machine when neither the request nor an agent says one (calls.md)."""
    return env("CALLS_MACHINE", "mac-m4") or DEFAULT_MACHINE


# ---------------------------------------------------------------- reading


def row_of(c, workspace_id: int, call: str):
    n = convert.number(call) if call.startswith("call_") else None
    row = c.execute(f"{names.CALLS} WHERE id = ? AND workspace_id = ?", (n, workspace_id)).fetchone() \
        if n is not None else None
    if row is None:
        raise ApiError(404, "not_found", "no such call")
    return row


def sees(c, p, row) -> bool:
    """They can see its thread: its channel isn't deleted, and it's a channel or a DM they're in. A node sees its own
    machine's calls."""
    if node_binding.is_node(p) and node_binding.machine_of(c, p.token_id) == row["machine"]:
        return True
    ch = c.execute("SELECT * FROM channels WHERE id = ?", (row["channel_id"],)).fetchone()
    return ch is not None and board.can_see(c, ch, p.member_id)


def seen(x: Call, call: str):
    """A call in a thread the caller can see, else 404 (one in a DM they're not in isn't there for them)."""
    row = row_of(x.c, x.w.id, call)
    if not sees(x.c, x.p, row):
        raise ApiError(404, "not_found", "no such call")
    return row


def share_id(n: int) -> str:
    """A share's id as the .proto writes it (CallShareId: share_N)."""
    return f"share_{n}"


def share_pb(s) -> calls_pb2.CallShare:
    """A call_shares row as the .proto's CallShare."""
    out = SH(id=share_id(s["id"]), no=s["no"], member=convert.member(s["member_id"]),
             kind=SHARE_KINDS[s["kind"]], title=s["title"], started_at=convert.stamp(s["started_at"]))
    if s["pane_id"] is not None:
        out.pane.id = encode("pane", s["pane_id"])
    if s["live_at"] is not None:
        out.live_at.CopyFrom(convert.stamp(s["live_at"]))
    if s["ended_at"] is not None:
        out.ended_at.CopyFrom(convert.stamp(s["ended_at"]))
        out.end_reason = SHARE_ENDS.get(s["end_reason"], SH.END_REASON_UNSPECIFIED)
    return out


def calls_pb(c, rows) -> list[calls_pb2.Call]:
    """Calls as the .proto's, their members, who joined and their shares (the live ones while a call is, all once
    it has ended) in three lookups however many."""
    ids = [r["id"] for r in rows]
    members, joined, shares, waiting = {}, {}, {}, {}
    if ids:
        for m in c.execute(f"SELECT * FROM call_members WHERE call_id IN ({convert.marks(ids)}) "
                           "ORDER BY joined_at, member_id", ids):
            members.setdefault(m["call_id"], []).append(m)
        for j in c.execute(f"SELECT call_id, member_id FROM call_joined WHERE call_id IN ({convert.marks(ids)}) "
                           "ORDER BY id", ids):
            joined.setdefault(j["call_id"], []).append(j["member_id"])
        for s in c.execute(f"""SELECT s.* FROM call_shares s JOIN calls k ON k.id = s.call_id
                               WHERE s.call_id IN ({convert.marks(ids)}) AND (s.ended_at IS NULL OR k.state = 'ended')
                               ORDER BY s.id""", ids):
            shares.setdefault(s["call_id"], []).append(s)
        for w in c.execute(f"""SELECT w.call_id, w.member_id, w.since, r.id AS run, r.thread_id
                               FROM call_waits w JOIN calls k ON k.id = w.call_id AND k.state = 'live'
                               LEFT JOIN LATERAL (SELECT id, thread_id FROM agent_runs WHERE member_id = w.member_id
                                                  AND status IN ('running', 'cancelling') ORDER BY id DESC LIMIT 1) r
                                 ON true
                               WHERE w.call_id IN ({convert.marks(ids)}) ORDER BY w.since, w.member_id""", ids):
            waiting.setdefault(w["call_id"], []).append(w)
    out = []
    for r in rows:
        call = C(id=call_id(r["id"]), thread=refs_pb2.ThreadRef(id=encode("thread", r["thread_id"])),
                 machine=refs_pb2.MachineRef(name=r["machine"]), state=STATES[r["state"]],
                 started_by=convert.member(r["started_by"]), started_at=convert.stamp(r["started_at"]))
        if r["ended_at"] is not None:
            call.ended_at.CopyFrom(convert.stamp(r["ended_at"]))
            call.end_reason = REASONS.get(r["end_reason"], C.END_REASON_UNSPECIFIED)
        if r["ended_by"] is not None:
            call.ended_by.CopyFrom(convert.member(r["ended_by"]))
        for m in members.get(r["id"], []):
            call.members.add(member=convert.member(m["member_id"]), agent=m["agent"],
                             joined_at=convert.stamp(m["joined_at"]), muted=m["muted"], hand=m["hand"])
        call.joined.extend(convert.member(i) for i in joined.get(r["id"], []))
        call.agents.extend(convert.member(i) for i in json.loads(r["agents"] or "[]"))
        call.shares.extend(share_pb(s) for s in shares.get(r["id"], []))
        for w in waiting.get(r["id"], []):
            out_w = call.waiting.add(agent=convert.member(w["member_id"]), since=convert.stamp(w["since"]))
            if w["run"] is not None:
                out_w.run.id = encode("run", w["run"])
                out_w.thread.id = encode("thread", w["thread_id"])
        if r["post_id"] is not None:
            call.post.id = encode("post", r["post_id"])
        out.append(call)
    return out


def call_pb(c, call_id: int) -> calls_pb2.Call | None:
    row = c.execute(f"{names.CALLS} WHERE id = ?", (call_id,)).fetchone()
    return calls_pb(c, [row])[0] if row is not None else None


# ---------------------------------------------------------------- changing


def touch(c, call_id: int) -> None:
    """Something about it changed: its call.updated (events_call)."""
    c.execute("UPDATE calls SET updated_at = ? WHERE id = ?", (core_db.now(), call_id))


def queue(c, row, kind: str, params, member_id: int | None, by: str | None) -> int:
    """A job for the call's node: `params` its kind's message (jobs.proto), stored as today's JSON."""
    t = core_db.now()
    today = jobparams.params(kind, jobparams.params_dict(jobs_pb2.JobParams(**{jobparams.member(kind): params})))
    return c.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine_id, workspace_id, created_at,
                                              updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                     (kind, json.dumps(today), by, member_id, names.known_machine(c, row["machine"]),
                      row["workspace_id"], t, t)).fetchone()[0]


def name_of(c, member_id: int) -> str:
    r = c.execute("SELECT name, handle FROM members WHERE id = ?", (member_id,)).fetchone()
    return (r["name"] or r["handle"]) if r else "someone"


def end(c, row, reason: str, *, by: int | None = None, detail: str | None = None, ctx=None) -> None:
    """End it, inside the caller's transaction: its reason, who's in it emptied, its shares ended, its call.start
    cancelled if no node has finished it, and its transcript on its card. EndCall's own call.end is the caller's to
    send."""
    t = core_db.now()
    c.execute("""UPDATE calls SET state = 'ended', end_reason = ?, ended_by = ?, ended_at = ?, detail = ?,
                 updated_at = ? WHERE id = ?""", (reason, by, t, (detail or "")[:300] or None, t, row["id"]))
    c.execute("DELETE FROM call_members WHERE call_id = ?", (row["id"],))
    c.execute("DELETE FROM call_joins WHERE call_id = ?", (row["id"],))
    c.execute("DELETE FROM call_waits WHERE call_id = ?", (row["id"],))
    c.execute("UPDATE call_shares SET ended_at = ?, end_reason = 'call_ended' WHERE call_id = ? AND ended_at IS NULL",
              (t, row["id"]))     # (no call.unshare: its node ends them with it)
    if row["start_job"] is not None:
        # a SHUTDOWN's taken one too: its node took it and went (tick: asleep, VOICE-48), or is back and says it hasn't
        # got it (hello: the frame went with the stream), and would be sent it again as it's back, to host a call that
        # has ended (call_13's call.start came 27 min late). A node starting one has it in its hello (its start() holds
        # the call before it asks the engine), so hello keeps that call. Any other end never cancels one a node on the
        # stream is starting: stopped halfway, its call would stay hosted with nothing to end it.
        taken = "'queued', 'running'" if reason == "shutdown" else "'queued'"
        c.execute(f"""UPDATE requests SET status = 'cancelled', message = ?, updated_at = ?
                      WHERE id = ? AND status IN ({taken})""",
                  (f"the call ended ({reason})", t, row["start_job"]))
    transcript(c, row["id"], ctx)
    unasked(c, row)
    relay = getattr(getattr(ctx, "streams", None), "calls", None) if ctx is not None else None
    if relay is not None:
        relay.ended(call_id(row["id"]))     # its relayed agents' sessions leave (call_relay.py, VOICE-23)


def ended_conflict(row) -> ApiError:
    return ApiError(409, "conflict", f"this call has ended ({row['end_reason']})", more={"field": "call"})


def live_conflict(row) -> ApiError:
    return ApiError(409, "conflict", f"this call isn't live: it's {row['state']}", more={"field": "call"})


def end_shares(c, row, reason: str, *, share: int | None = None, member: int | None = None,
               staying: list[int] | None = None, pane: int | None = None, unshare: bool = True,
               touching: bool = True) -> int:
    """Its live shares that end now, inside the caller's transaction: one (`share`), a person's (`member`), everyone's
    but those `staying`, or one pane's (`pane`); each with call.unshare for its node unless the node ended it itself
    (`unshare` False), and the call's call.updated unless the caller moves it itself (`touching` False: one event, not
    two). How many ended."""
    where, args = ["call_id = ?", "ended_at IS NULL"], [row["id"]]
    if share is not None:
        where.append("id = ?")
        args.append(share)
    if member is not None:
        where.append("member_id = ?")
        args.append(member)
    if staying:
        where.append(f"member_id NOT IN ({convert.marks(staying)})")
        args.extend(staying)
    if pane is not None:
        where.append("pane_id = ?")
        args.append(pane)
    ended = c.execute(f"UPDATE call_shares SET ended_at = ?, end_reason = ? WHERE {' AND '.join(where)} "
                      "RETURNING id, member_id", (core_db.now(), reason, *args)).fetchall()
    for s in ended if unshare else ():
        queue(c, row, "call.unshare", jobs_pb2.CallUnshareParams(
            call=refs_pb2.CallRef(id=call_id(row["id"])), share=refs_pb2.CallShareRef(id=share_id(s["id"]))),
            s["member_id"], handle_of(c, s["member_id"]))
    if ended and touching:
        touch(c, row["id"])
    return len(ended)


def pane_closed(c, pane, fmt: str) -> None:
    """A pane closed (panes.record_close, inside its transaction): the shares showing a video pane end PANE_CLOSED,
    and a call pane's person's shares in its call end LEFT unless another of their call panes is still in it."""
    from ..server import panes

    if fmt == panes.VIDEO:
        for k in c.execute("SELECT DISTINCT call_id FROM call_shares WHERE pane_id = ? AND ended_at IS NULL",
                           (pane["id"],)).fetchall():
            end_shares(c, c.execute(f"{names.CALLS} WHERE id = ?", (k["call_id"],)).fetchone(), "pane_closed",
                       pane=pane["id"])
    elif fmt == panes.CALL:
        try:
            n = convert.number(str(json.loads(pane["target"]).get("call") or ""))
        except (ValueError, AttributeError):
            return
        row = c.execute(f"{names.CALLS} WHERE id = ? AND state <> 'ended'", (n,)).fetchone() if n else None
        if row is None or c.execute("SELECT 1 FROM panes WHERE member_id = ? AND key = ? AND closed_at IS NULL AND id <> ?",
                                    (pane["member_id"], pane["key"], pane["id"])).fetchone() is not None:
            return
        end_shares(c, row, "left", member=pane["member_id"])


# ---------------------------------------------------------------- the transcript on its card


SHOWN_AS = {"camera": "their camera", "screen": "their screen", "pane": "a video pane"}


def span(seconds: float) -> str:
    """How long a share was on, for its line: 40 s, 7 min, 1 h 5 min."""
    s = max(0, round(seconds))
    if s < 60:
        return f"{s} s"
    m = round(s / 60)
    return f"{m} min" if m < 60 else f"{m // 60} h" + (f" {m % 60} min" if m % 60 else "")


def transcript_items(c, call_id: int) -> tuple[list[blocks_pb2.List.Item], list[tuple[str, float, str]]]:
    """Its captions as list items, `speaker: words`, and its shares that went live as one line each, `James shared
    their screen (Display 1)` at its start with how long (VOICE-32: a span, never an image), oldest first: the latest
    that fit in CARD_BYTES; and every line, (who, at, words), for the file when they don't all fit (a share's with
    no who: its words say who)."""
    rows = c.execute("""SELECT k.id, k.speaker, k.text, k.at, m.name, m.handle FROM call_captions k
                        JOIN members m ON m.id = k.speaker WHERE k.call_id = ? ORDER BY k.at, k.id""",
                     (call_id,)).fetchall()
    shares = c.execute("""SELECT s.*, m.name, m.handle, k.ended_at AS call_ended FROM call_shares s
                          JOIN members m ON m.id = s.member_id JOIN calls k ON k.id = s.call_id
                          WHERE s.call_id = ? AND s.live_at IS NOT NULL ORDER BY s.live_at, s.id""",
                       (call_id,)).fetchall()
    said = [(r["at"], 0, r["id"], blocks_pb2.List.Item(
        id=f"cap_{r['id']}", title=f"{r['name'] or r['handle']}: {r['text']}", who=convert.member(r["speaker"]),
        at=convert.stamp(r["at"])), (r["name"] or r["handle"], r["at"], r["text"])) for r in rows]
    for s in shares:
        who = s["name"] or s["handle"]
        words = f"{who} shared {SHOWN_AS.get(s['kind'], 'something')} ({s['title']})"
        until = s["ended_at"] or s["call_ended"]
        item = blocks_pb2.List.Item(id=f"share_{s['id']}", title=words, who=convert.member(s["member_id"]),
                                    at=convert.stamp(s["live_at"]))
        if until is not None:
            item.subtitle = span(until - s["live_at"])
            words += f" until {time.strftime('%H:%M:%S', time.gmtime(until))}"
        said.append((s["live_at"], 1, s["id"], item, ("", s["live_at"], words)))
    said.sort(key=lambda t: t[:3])
    lines = [t[4] for t in said]
    kept, size = [], 0
    for *_, item, _ in reversed(said):
        size += item.ByteSize() + 64       # (its JSON's names and quotes)
        if size > CARD_BYTES:
            break
        kept.append(item)
    return list(reversed(kept)), lines


def transcript_file(c, ctx, row, lines) -> tuple[int, int] | None:
    """The whole transcript as a text file, made for the card when its lines don't all fit: (asset, version); None
    with no storage (a test's core without one) or when it can't be stored."""
    storage = getattr(ctx, "storage", None) if ctx is not None else None
    add_version = getattr(ctx, "add_version", None) if ctx is not None else None
    if storage is None or add_version is None:
        return None
    from types import SimpleNamespace

    from ..server.v1.files import uploads_project

    text = "".join(f"[{time.strftime('%H:%M:%S', time.gmtime(at))}] {f'{who}: ' if who else ''}{words}\n"
                   for who, at, words in lines)
    data = text.encode()
    sha = hashlib.sha256(data).hexdigest()
    name = f"call-{row['id']}-transcript.txt"
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / name
        path.write_bytes(data)
        storage.put_file(sha, path, "text/plain")
    c.execute("""INSERT INTO blobs (sha256, size, mime, created_at) VALUES (?, ?, ?, ?)
                 ON CONFLICT (sha256) DO UPDATE SET held_on = NULL""", (sha, len(data), "text/plain", core_db.now()))
    c.execute("INSERT INTO workspace_blobs (workspace_id, sha256, created_at) VALUES (?, ?, ?) ON CONFLICT DO NOTHING",
              (row["workspace_id"], sha, core_db.now()))
    ws = c.execute("SELECT id, slug FROM workspaces WHERE id = ?", (row["workspace_id"],)).fetchone()
    starter = c.execute("SELECT id AS member_id, handle FROM members WHERE id = ?", (row["started_by"],)).fetchone()
    p = SimpleNamespace(member_id=starter["member_id"], handle=starter["handle"])
    asset_id, version_id, _, _ = add_version(
        c, ws["id"], uploads_project(c, SimpleNamespace(id=ws["id"], slug=ws["slug"])),
        f"calls/call-{row['id']}/transcript.txt",
        name, "document", [{"role": "document", "sha256": sha, "name": name, "mime": "text/plain", "size": len(data)}], p)
    return asset_id, version_id


def transcript(c, call_id: int, ctx=None) -> None:
    """Its transcript on its card, inside the caller's transaction: a list of `speaker: words` lines, the latest that
    fit, after the card's own blocks, and all of it as a text file on the card when they don't all fit (cairn
    [21502]). Again with captions that came after its end, in place of the last. None with no captions; nothing on a
    card that's gone, or in a thread archived since."""
    row = c.execute(f"{names.CALLS} WHERE id = ?", (call_id,)).fetchone()
    if row is None or row["post_id"] is None:
        return
    items, lines = transcript_items(c, call_id)
    if not items:
        return
    mid = row["post_id"]
    if c.execute("SELECT 1 FROM messages WHERE id = ? AND deleted = 0", (mid,)).fetchone() is None:
        return
    blocks = [b for b in blockrows.read(c, [mid]).get(mid, [])
              if b.id not in {f"block_{row['transcript']}", f"block_{row['transcript_file']}"}]
    shown = blocks_pb2.Block(list=blocks_pb2.List(style=blocks_pb2.List.STYLE_LINES, items=items, limit=CARD_SHOWN))
    more = []
    whole = None
    if len(items) < len(lines):
        try:
            whole = transcript_file(c, ctx, row, lines)
        except Exception:  # noqa: BLE001 - the card keeps its latest lines without the file
            whole = None
        if whole is not None:
            ref = blocks_pb2.Files.FileRef(file=refs_pb2.FileRef(id=encode("file", whole[0])))
            ref.version.id = encode("version", whole[1])
            more = [blocks_pb2.Block(files=blocks_pb2.Files(files=[ref]))]
    try:
        blockrows.write(c, mid, [*blocks, shown, *more])
    except ApiError:            # archived since it started: the card stays as it was
        return
    got = c.execute("SELECT id, family FROM post_blocks WHERE message_id = ? AND parent_id IS NULL ORDER BY position DESC "
                    "LIMIT ?", (mid, 1 + len(more))).fetchall()
    ids = {r["family"]: r["id"] for r in got}
    c.execute("UPDATE calls SET transcript = ?, transcript_file = ? WHERE id = ?",
              (ids.get("list"), ids.get("files"), call_id))
    if whole is not None:
        attached = [(r["asset_id"], r["version_id"]) for r in c.execute(
            "SELECT asset_id, version_id FROM message_attachments WHERE message_id = ? ORDER BY position", (mid,))]
        board.reattach(c, mid, [*[a for a in attached if a[0] != whole[0]], whole])
    c.execute("UPDATE messages SET updated_at = ? WHERE id = ?", (core_db.now(), mid))   # post.edited: apps reload it


# ---------------------------------------------------------------- the node's own: who may report


def node_of(x: Call, row) -> None:
    """Only the node of the call's machine (cairn [21502]): a node token bound to Call.machine."""
    if not node_binding.is_node(x.p) or node_binding.machine_of(x.c, x.p.token_id) != row["machine"]:
        raise ApiError(403, "forbidden", f"only {row['machine']}'s node reports on this call")


def hello(c, workspace_id: int, machine: str, hosted: list[str], ctx=None) -> int:
    """A node that hosts calls said hello: its machine's calls not ended that it doesn't report end with SHUTDOWN
    (a restart lost them; cairn [21465]). How many ended."""
    keep = {convert.number(h) for h in hosted}
    n = 0
    with core_db.transaction(c):
        # (not one whose call.start is still waiting for it: it takes that next)
        for row in c.execute(f"""SELECT k.*, {names.machine_named('k.machine_id')} FROM calls k LEFT JOIN requests r ON r.id = k.start_job
                                WHERE k.workspace_id = ? AND {names.machine_is('k.machine_id')} AND k.state <> 'ended'
                                  AND (k.state = 'live' OR r.status IS DISTINCT FROM 'queued')""",
                             (workspace_id, machine)).fetchall():
            if row["id"] not in keep:
                end(c, row, "shutdown", detail=f"{machine}'s node came back without it", ctx=ctx)
                n += 1
    return n


def tick(c, off_since, ctx=None) -> int:
    """Core's own two ends, every few seconds: ERROR for a call whose call.start no node took in START_WAIT, SHUTDOWN
    for one whose node has been off the stream NODE_GONE (`off_since(machine)`: None while one is on, else since
    when). How many ended."""
    now = core_db.now()
    n = 0
    rows = c.execute(f"""SELECT k.*, {names.machine_named('k.machine_id')}, r.status AS job_status, r.message AS job_message FROM calls k
                        LEFT JOIN requests r ON r.id = k.start_job WHERE k.state <> 'ended'""").fetchall()
    for row in rows:
        if row["state"] == "live" and row["starter_waits"] and not running(c, row["started_by"]):
            with core_db.transaction(c):     # an agent's own call: its seat joins now its run has ended (VOICE-25)
                if c.execute("UPDATE calls SET starter_waits = false WHERE id = ? AND starter_waits RETURNING id",
                             (row["id"],)).fetchone() is not None:
                    queue(c, row, "call.invite", jobs_pb2.CallInviteParams(
                        call=refs_pb2.CallRef(id=call_id(row["id"])), agents=[who(handle_of(c, row["started_by"]))]),
                        row["started_by"], handle_of(c, row["started_by"]))
        if row["state"] == "live":
            for w in c.execute("SELECT member_id FROM call_waits WHERE call_id = ? ORDER BY since",
                               (row["id"],)).fetchall():
                if running(c, w["member_id"]):
                    continue
                with core_db.transaction(c):     # an agent asked in mid-run joins now that run has ended (VOICE-39)
                    if c.execute("DELETE FROM call_waits WHERE call_id = ? AND member_id = ? RETURNING member_id",
                                 (row["id"], w["member_id"])).fetchone() is not None:
                        touch(c, row["id"])     # no longer waiting: the apps' Call.waiting says so at once
                        queue(c, row, "call.invite", jobs_pb2.CallInviteParams(
                            call=refs_pb2.CallRef(id=call_id(row["id"])), agents=[who(handle_of(c, w["member_id"]))]),
                            row["started_by"], handle_of(c, row["started_by"]))
        reason = detail = None
        if row["state"] == "starting" and row["job_status"] in ("queued", None) and now - row["started_at"] >= START_WAIT:
            reason, detail = "error", f"no node on {row['machine']} took the call in {START_WAIT} s"
        elif row["state"] == "starting" and row["job_status"] in ("failed", "error", "cancelled"):
            reason, detail = "error", row["job_message"] or f"{row['machine']}'s node couldn't host it"
        elif (gone := off_since(row["machine"])) is not None and now - max(gone, row["started_at"]) >= NODE_GONE:
            reason, detail = "shutdown", f"{row['machine']}'s node was gone {NODE_GONE} s"
        if reason is None:
            continue
        with core_db.transaction(c):
            fresh = c.execute(f"{names.CALLS} WHERE id = ? AND state <> 'ended'", (row["id"],)).fetchone()
            if fresh is not None:
                end(c, fresh, reason, detail=detail, ctx=ctx)
                n += 1
    return n


# ---------------------------------------------------------------- CallService


def answer(x: Call, cls, row):
    call = call_pb(x.c, row["id"])
    return cls(call=call, linked=convert.linked(x, call))


def agents_of(x: Call, refs, field: str) -> list:
    """MemberRefs as agents of the workspace (their member rows), in order, each once."""
    out, seen_ids = [], set()
    for ref in refs:
        if ref.name:
            m = x.c.execute(f"SELECT m.*, {names.member_machines('m')} FROM members m JOIN workspace_members w ON w.member_id = m.id AND w.workspace_id = ? "
                            "WHERE m.handle = ?", (x.w.id, ref.name.lower())).fetchone()
        elif ref.id:
            m = x.c.execute(f"SELECT m.*, {names.member_machines('m')} FROM members m JOIN workspace_members w ON w.member_id = m.id AND w.workspace_id = ? "
                            "WHERE m.id = ?", (x.w.id, convert.number(ref.id))).fetchone()
        else:
            m = None
        if m is None:
            raise ApiError(422, "invalid_request", f"{field}: each is an agent here, by handle or id")
        if m["kind"] not in ("agent",):
            raise ApiError(422, "invalid_request", f"{field}: @{m['handle']} isn't an agent: people join themselves")
        if m["id"] not in seen_ids:
            seen_ids.add(m["id"])
            out.append(m)
    return out


def in_call(c, call_id: int, member_id: int) -> bool:
    """In it now, as its node says, or joined (JoinCall) and not left."""
    return c.execute("""SELECT 1 FROM call_members WHERE call_id = ? AND member_id = ?
                        UNION ALL SELECT 1 FROM call_joins WHERE call_id = ? AND member_id = ?""",
                     (call_id, member_id, call_id, member_id)).fetchone() is not None


def offline_since(x: Call, machine: str) -> float | None:
    """When the machine's node went off the stream, once that's START_WAIT ago or more: a call it would host can't
    start, so StartCall says so at once rather than leaving a call that dies unseen (VOICE-48: James's calls while
    mac-m4 slept on battery). None while its node is on, or only just gone (a reconnect takes seconds)."""
    streams = getattr(x.ctx, "streams", None)
    gone = streams.off_since(machine) if streams is not None else None
    return gone if gone is not None and core_db.now() - gone >= START_WAIT else None


def when(t: float) -> str:
    """A time for a person, in UTC: `01:01 UTC` today, `4 Nov 23:41 UTC` before."""
    at, now = time.gmtime(t), time.gmtime(core_db.now())
    day = "" if at[:3] == now[:3] else f"{at.tm_mday} {time.strftime('%b', at)} "
    return f"{day}{time.strftime('%H:%M', at)} UTC"


def StartCall(req: cs.StartCallRequest, x: Call) -> cs.StartCallResponse:
    from ..server.v1.conversations import thread_row

    c = x.c
    with core_db.transaction(c):
        root = thread_row(c, x.w, x.p, req.thread.id)
        ch = c.execute("SELECT * FROM channels WHERE id = ?", (root["channel_id"],)).fetchone()
        if not board.may_post_in(c, ch, x.p.member_id):
            raise ApiError(403, "forbidden", "you can't post in this thread")
        board.writable(c, root["id"])
        live = c.execute(f"{names.CALLS} WHERE thread_id = ? AND state <> 'ended'", (root["id"],)).fetchone()
        if live is not None:
            raise ApiError(409, "conflict", "this thread has a call going: join it",
                           more={"call": json_format.MessageToDict(calls_pb(c, [live])[0])})
        agents = agents_of(x, req.agents, "agents")
        by_agent = kind_of(x.p) == 2
        waits = False
        if by_agent:     # an agent's own call (VOICE-25): one at a time, and its own seat first
            own = c.execute(f"{names.CALLS} WHERE started_by = ? AND state <> 'ended' ORDER BY id DESC LIMIT 1",
                            (x.p.member_id,)).fetchone()
            if own is not None:
                raise ApiError(409, "conflict", "you have a call going: end it first",
                               more={"call": json_format.MessageToDict(calls_pb(c, [own])[0])})
            me = c.execute(f"SELECT *, {names.member_machines()} FROM members WHERE id = ?",
                           (x.p.member_id,)).fetchone()
            agents = [me, *(a for a in agents if a["id"] != me["id"])]
            waits = running(c, me["id"])     # it joins once the run it's in now ends (tick sends call.invite)
        machine = (req.machine.name if req.HasField("machine") else None) \
            or next((m for a in agents if (m := permissions.machine_of(a))), None) or machine_default()
        if (gone := offline_since(x, machine)) is not None:
            raise ApiError(503, "unavailable", f"{machine} is offline: its node has been off since {when(gone)}, so "
                                               f"it can't host the call. Start it again once {machine} is back.",
                           more={"field": "machine"})
        t = core_db.now()
        cid = c.execute("""INSERT INTO calls (workspace_id, thread_id, channel_id, machine_id, started_by, started_at,
                                              updated_at, agents, starter_waits)
                           VALUES (?, ?, ?, ?, ?, ?, ?, ?, CAST(? AS BIGINT) <> 0) RETURNING id""",
                        (x.w.id, root["id"], root["channel_id"], names.known_machine(c, machine), x.p.member_id, t, t,
                         json.dumps([a["id"] for a in agents]), waits)).fetchone()[0]
        mid = board.post(c, root["channel_id"], x.p.member_id, f"📞 {name_of(c, x.p.member_id)} started a call",
                         thread_id=root["id"])
        c.execute("INSERT INTO call_posts (post_id, call_id) VALUES (?, ?)", (mid, cid))
        row = c.execute(f"{names.CALLS} WHERE id = ?", (cid,)).fetchone()
        joining = [a["handle"] for a in agents if not (waits and a["id"] == x.p.member_id)]
        job = queue(c, row, "call.start", jobs_pb2.CallStartParams(
            call=refs_pb2.CallRef(id=call_id(cid)), workspace=refs_pb2.WorkspaceRef(id=encode("workspace", x.w.id)),
            thread=refs_pb2.ThreadRef(id=encode("thread", root["id"])), agents=[who(h) for h in joining], started_by=who(x.p.handle),
            wait_for_people=duration_pb2.Duration(seconds=AGENT_WAIT if by_agent else PERSON_WAIT)),
            x.p.member_id, x.p.handle)
        c.execute("UPDATE calls SET post_id = ?, start_job = ? WHERE id = ?", (mid, job, cid))
        audit.by(c, x.p, "call.start", call_id(cid), {"thread": encode("thread", root["id"]), "machine": machine,
                                                       "agents": [a["handle"] for a in agents],
                                                       "by": "agent" if by_agent else "person"}, x.w.id)
        if by_agent:
            asked(c, row, root, mid)
    return answer(x, cs.StartCallResponse, row)


def call_of_pane(c, pane: str | None) -> int | None:
    """The live call a call pane is in, by its target ({call: call_N}); None for one that names none."""
    row = c.execute("SELECT target FROM panes WHERE id = ? AND format = 'call'",
                    (convert.number(pane),)).fetchone() if pane and pane.startswith("pane_") else None
    try:
        n = convert.number(str(json.loads(row["target"] or "{}").get("call") or "")) if row else None
    except (ValueError, AttributeError):
        return None
    return n or None


def wait_for_run(c, call: int | None, member_id: int) -> None:
    """An agent asked into a live call has a run going: it waits, and core's tick invites it once that run ends
    (VOICE-39). Its own transaction, since the join that found the run is refused. A new wait is a call.updated, so
    the apps show it busy at once (Call.waiting; callbusy, 22556 [23539])."""
    if call is None:
        return
    with core_db.transaction(c):
        if c.execute("""INSERT INTO call_waits (call_id, member_id, since)
                        SELECT id, ?, ? FROM calls WHERE id = ? AND state = 'live'
                        ON CONFLICT (call_id, member_id) DO NOTHING RETURNING call_id""",
                     (member_id, core_db.now(), call)).fetchone() is not None:
            touch(c, call)


def running(c, member_id: int) -> bool:
    """A run of theirs going now: an agent in one joins a call only once it ends (a live session is a run too)."""
    return c.execute("SELECT 1 FROM agent_runs WHERE member_id = ? AND status IN ('running', 'cancelling') LIMIT 1",
                     (member_id,)).fetchone() is not None


def handle_of(c, member_id: int) -> str:
    return c.execute("SELECT handle FROM members WHERE id = ?", (member_id,)).fetchone()[0]


def who(handle: str) -> refs_pb2.MemberRef:
    """A member in a job's params by their handle, as today's JSON keeps them (core fills the id as it sends it)."""
    return refs_pb2.MemberRef(name=handle)


def record_id(call: int) -> str:
    """An agent's call's line on Needs you (needs.py's core prefix)."""
    return f"core/calls/call_{call}"


def asked(c, row, root, card: int) -> None:
    """An agent's call on Needs you for the thread's people (VOICE-25), with Join: the people in a DM, else those who
    posted in the thread, else the workspace's owners. Gone when the call ends."""
    from ..server import decisions, needs

    ch = c.execute("SELECT * FROM channels WHERE id = ?", (row["channel_id"],)).fetchone()
    if ch["kind"] == "dm":
        people = [r[0] for r in c.execute("""SELECT m.handle FROM channel_members cm JOIN members m ON m.id = cm.member_id
                                             WHERE cm.channel_id = ? AND m.kind = 'human' ORDER BY m.handle""", (ch["id"],))]
    else:
        people = [r[0] for r in c.execute("""SELECT DISTINCT m.handle FROM messages p JOIN members m ON m.id = p.author_id
                                             WHERE (p.id = ? OR p.thread_id = ?) AND p.deleted = 0 AND m.kind = 'human'
                                             ORDER BY m.handle""", (root["id"], root["id"]))]
        people = people or [o["handle"] for o in permissions.owners(c, row["workspace_id"])]
    if not people:
        return
    title = (root["title"] or "").strip() or "a thread"
    raw = {"id": record_id(row["id"]), "state": "blocked", "app": "pointman",
           "title": f"@{handle_of(c, row['started_by'])} started a call in “{title}”"[:180],
           "msg": "Join it from its card in the thread.", "for": people[:64],
           "action": {"label": "Join", "open": f"pointman://thread/{root['id']}?post={card}"}}
    try:
        decisions.refresh(c, sorted(needs.put_one(c, row["workspace_id"], "core", raw, "core")))
    except needs.Refused as e:          # the call goes on: only its line on Needs you is missing
        log.warning("calls: call_%d isn't on Needs you: %s", row["id"], e.message)


def unasked(c, row) -> None:
    """Its line on Needs you, gone with the call."""
    from ..server import decisions, needs

    rid = record_id(row["id"])
    if c.execute("SELECT 1 FROM needs_records WHERE workspace_id = ? AND id = ?", (row["workspace_id"], rid)).fetchone():
        decisions.refresh(c, sorted(needs.clear(c, row["workspace_id"], rid, "core")))


def JoinCall(req: cs.JoinCallRequest, x: Call) -> cs.JoinCallResponse:
    with core_db.transaction(x.c):
        row = seen(x, req.call.id)
        if row["state"] != "live":
            raise ended_conflict(row) if row["state"] == "ended" else live_conflict(row)
        x.c.execute("""INSERT INTO call_joins (call_id, member_id, at) VALUES (?, ?, ?)
                       ON CONFLICT (call_id, member_id) DO UPDATE SET at = excluded.at""",
                    (row["id"], x.p.member_id, core_db.now()))
    return answer(x, cs.JoinCallResponse, row)


def LeaveCall(req: cs.LeaveCallRequest, x: Call) -> cs.LeaveCallResponse:
    with core_db.transaction(x.c):
        row = seen(x, req.call.id)
        if row["state"] != "ended":
            x.c.execute("DELETE FROM call_joins WHERE call_id = ? AND member_id = ?", (row["id"], x.p.member_id))
            end_shares(x.c, row, "left", member=x.p.member_id)
            queue(x.c, row, "call.member", jobs_pb2.CallMemberParams(
                call=refs_pb2.CallRef(id=call_id(row["id"])), member=who(x.p.handle), left=True),
                x.p.member_id, x.p.handle)
    return answer(x, cs.LeaveCallResponse, row)


def UpdateCallMember(req: cs.UpdateCallMemberRequest, x: Call) -> cs.UpdateCallMemberResponse:
    if convert.number(req.member.id) != x.p.member_id:
        raise ApiError(403, "forbidden", "member: only your own mute and hand (your own id)")
    with core_db.transaction(x.c):
        row = seen(x, req.call.id)
        if row["state"] == "ended":
            raise ended_conflict(row)
        if not in_call(x.c, row["id"], x.p.member_id):
            raise ApiError(409, "conflict", "you're not in this call: join it first", more={"field": "call"})
        sets = {k: getattr(req, k) for k in ("muted", "hand") if req.HasField(k)}
        if sets:
            x.c.execute(f"UPDATE call_members SET {', '.join(k + ' = CAST(? AS BIGINT) <> 0' for k in sets)} "
                        "WHERE call_id = ? AND member_id = ?",
                        (*sets.values(), row["id"], x.p.member_id))
            touch(x.c, row["id"])
            queue(x.c, row, "call.member", jobs_pb2.CallMemberParams(
                call=refs_pb2.CallRef(id=call_id(row["id"])), member=who(x.p.handle), **sets),
                x.p.member_id, x.p.handle)
    return answer(x, cs.UpdateCallMemberResponse, row)


def InviteCall(req: cs.InviteCallRequest, x: Call) -> cs.InviteCallResponse:
    """Bring agents in: each joins now, or once its run ends when it's busy (VOICE-39). With `force` (VOICE-40), a busy
    one's run is stopped as the person's Stop would (only a run they can see), it's told why in that run's thread, and
    it joins once the run has ended."""
    if req.force:
        force_in(req, x)
    with core_db.transaction(x.c):
        row = seen(x, req.call.id)
        if row["state"] != "live":
            raise ended_conflict(row) if row["state"] == "ended" else live_conflict(row)
        if not in_call(x.c, row["id"], x.p.member_id):
            raise ApiError(409, "conflict", "you're not in this call: join it first", more={"field": "call"})
        had = json.loads(row["agents"] or "[]")
        new = [a for a in agents_of(x, req.agents, "agents") if a["id"] not in had]
        if new:
            x.c.execute("UPDATE calls SET agents = ?, updated_at = ? WHERE id = ?",
                        (json.dumps([*had, *(a["id"] for a in new)]), core_db.now(), row["id"]))
            queue(x.c, row, "call.invite", jobs_pb2.CallInviteParams(
                call=refs_pb2.CallRef(id=call_id(row["id"])), agents=[who(a["handle"]) for a in new]),
                x.p.member_id, x.p.handle)
    return answer(x, cs.InviteCallResponse, row)


def force_in(req: cs.InviteCallRequest, x: Call) -> None:
    """InviteCall's `force` (VOICE-40; James, 22556 [23219]): for each agent named with a run going, a post in that
    run's thread saying who stopped it and why (an @mention, so it reads it once the call is over), then the run stopped
    as a person's Stop does, and the agent waiting for its run to end, as VOICE-39's wait."""
    from ..server import waking
    from ..server.v1 import agents as v1_agents
    from .posts import CreatePost

    row = seen(x, req.call.id)
    if row["state"] != "live":
        raise ended_conflict(row) if row["state"] == "ended" else live_conflict(row)
    if not in_call(x.c, row["id"], x.p.member_id):
        raise ApiError(409, "conflict", "you're not in this call: join it first", more={"field": "call"})
    for a in agents_of(x, req.agents, "agents"):
        going = x.c.execute("""SELECT id, thread_id FROM agent_runs WHERE member_id = ?
                               AND status = 'running' ORDER BY id DESC LIMIT 1""", (a["id"],)).fetchone()
        if going is None:
            continue
        v1_agents.run_row(x.c, x.w, x.p, encode("run", going["id"]))     # a run they can see, else 404
        who = name_of(x.c, x.p.member_id)
        words = (f"@{a['handle']} {who} stopped this run to bring you into a call "
                 f"(pointman://thread/{row['thread_id']}). Pick it up again once the call is over.")
        CreatePost(posts_service_request({"thread_id": going["thread_id"], "workspace_id": row["workspace_id"]},
                                         words, []), x)
        with core_db.transaction(x.c):
            if waking.stop_run(x.c, going["id"]) is not None:
                audit.by(x.c, x.p, "run.stop", encode("run", going["id"]), {"call": call_id(row["id"])}, x.w.id)
        wait_for_run(x.c, row["id"], a["id"])


def ShowCall(req: cs.ShowCallRequest, x: Call) -> cs.ShowCallResponse:
    """A post in the call's thread with `call` set, its words first (the request's, else a line naming who showed
    it), then its blocks; and call.show for the node. Only its members, people or agents (calls.md)."""
    from .posts import CreatePost, posts_pb

    row = seen(x, req.call.id)
    if row["state"] != "live":
        raise ended_conflict(row) if row["state"] == "ended" else live_conflict(row)
    if x.c.execute("SELECT 1 FROM call_members WHERE call_id = ? AND member_id = ?",
                   (row["id"], x.p.member_id)).fetchone() is None:
        raise ApiError(403, "forbidden", "only someone in the call shows things in it")
    words = req.text if req.HasField("text") and req.text.strip() else f"Shown in the call by {name_of(x.c, x.p.member_id)}"
    if words.lstrip().startswith("/"):
        raise ApiError(422, "invalid_request", "text: what's shown is words, never a slash command")
    made = CreatePost(posts_service_request(row, words, req.blocks), x)
    mid = convert.number(made.post.id)
    with core_db.transaction(x.c):
        x.c.execute("INSERT INTO call_posts (post_id, call_id) VALUES (?, ?) ON CONFLICT DO NOTHING", (mid, row["id"]))
        post = made.post
        queue(x.c, row, "call.show", jobs_pb2.CallShowParams(
            call=refs_pb2.CallRef(id=call_id(row["id"])), post=refs_pb2.PostRef(id=post.id),
            blocks=list(post.blocks)[1:], by=who(x.p.handle)), x.p.member_id, x.p.handle)
    from ..server.v1 import conversations as v1_conv

    q = v1_conv.get_post(post.id, w=x.w, p=x.p, c=x.c, x=x.ctx).post
    [post], _ = posts_pb(x.c, [q])
    return cs.ShowCallResponse(post=post, linked=convert.linked(x, post))


def posts_service_request(row, words: str, blocks):
    from pointman.v1 import posts_service_pb2

    out = posts_service_pb2.CreatePostRequest(thread=refs_pb2.ThreadRef(id=encode("thread", row["thread_id"])))
    out.workspace.id = encode("workspace", row["workspace_id"])
    out.blocks.add(text=blocks_pb2.Text(markdown=words))
    out.blocks.extend(blocks)
    return out


def EndCall(req: cs.EndCallRequest, x: Call) -> cs.EndCallResponse:
    with core_db.transaction(x.c):
        row = seen(x, req.call.id)
        if row["state"] == "ended":
            raise ended_conflict(row)
        if kind_of(x.p) == 2:      # an agent ends only its own call (VOICE-25)
            if row["started_by"] != x.p.member_id:
                raise ApiError(403, "forbidden", "an agent ends only a call it started")
        elif row["started_by"] != x.p.member_id and x.c.execute(
                "SELECT 1 FROM call_members WHERE call_id = ? AND member_id = ?", (row["id"], x.p.member_id)).fetchone() is None:
            raise ApiError(403, "forbidden", "only someone in the call, or whoever started it, ends it")
        end(x.c, row, "ended", by=x.p.member_id, ctx=x.ctx)
        queue(x.c, row, "call.end", jobs_pb2.CallEndParams(call=refs_pb2.CallRef(id=call_id(row["id"])),
                                                           by=who(x.p.handle)), x.p.member_id, x.p.handle)
    return answer(x, cs.EndCallResponse, row)


def GetCall(req: cs.GetCallRequest, x: Call) -> cs.GetCallResponse:
    return answer(x, cs.GetCallResponse, seen(x, req.call.id))


def ListCalls(req: cs.ListCallsRequest, x: Call) -> cs.ListCallsResponse:
    from .conversations import page_of

    after, limit = page_of(req, 50, 200)
    where, args = ["k.workspace_id = ?"], [x.w.id]
    if req.HasField("thread"):
        where.append("k.thread_id = ?")
        args.append(convert.number(req.thread.id))
    if req.HasField("live"):
        where.append("k.state <> 'ended'" if req.live else "k.state = 'ended'")
    if after:
        if not after.startswith("call_") or convert.number(after) is None:
            raise ApiError(422, "invalid_request", "page.after: the `next` you were given")
        where.append("k.id < ?")
        args.append(convert.number(after))
    node_machine = node_binding.machine_of(x.c, x.p.token_id) if node_binding.is_node(x.p) else None
    # in threads they can see: a channel's, or a DM they're in, not deleted; a node sees its own machine's too
    rows = x.c.execute(f"""SELECT k.*, {names.machine_named('k.machine_id')} FROM calls k JOIN channels ch ON ch.id = k.channel_id
                           WHERE {' AND '.join(where)}
                             AND ((ch.deleted_at IS NULL AND (ch.kind <> 'dm' OR ch.id IN
                                   (SELECT channel_id FROM channel_members WHERE member_id = ?)))
                                  OR {names.machine_is('k.machine_id')})
                           ORDER BY k.id DESC LIMIT ?""", (*args, x.p.member_id, node_machine, limit + 1)).fetchall()
    out = cs.ListCallsResponse(calls=calls_pb(x.c, rows[:limit]))
    out.linked.CopyFrom(convert.linked(x, out))
    if len(rows) > limit:
        out.page.next = call_id(rows[limit - 1]["id"])
    return out


def ReportCall(req: cs.ReportCallRequest, x: Call) -> cs.ReportCallResponse:
    """Everyone in it now, from its node: its members replaced, the new ones added to `joined`; the first report makes
    a starting call live. Only the node ends a call EMPTY (CloseCall: shipwright [21524])."""
    with core_db.transaction(x.c):
        row = row_of(x.c, x.w.id, req.call.id)
        node_of(x, row)
        if row["state"] == "ended":
            raise ended_conflict(row)
        given = {}
        for m in req.members:
            n = convert.number(m.member.id)
            if n is None or x.c.execute("SELECT 1 FROM workspace_members WHERE workspace_id = ? AND member_id = ?",
                                        (x.w.id, n)).fetchone() is None:
                raise ApiError(422, "invalid_request", f"members: {m.member.id} isn't anyone here")
            given[n] = m
        now = core_db.now()
        x.c.execute("DELETE FROM call_members WHERE call_id = ?", (row["id"],))
        for n, m in given.items():
            x.c.execute("""INSERT INTO call_members (call_id, member_id, agent, joined_at, muted, hand)
                           VALUES (?, ?, CAST(? AS BIGINT) <> 0, ?, CAST(? AS BIGINT) <> 0, CAST(? AS BIGINT) <> 0)""",
                        (row["id"], n, m.agent, m.joined_at.ToNanoseconds() / 1e9 if m.HasField("joined_at") else now,
                         m.muted, m.hand))
            x.c.execute("INSERT INTO call_joined (call_id, member_id) VALUES (?, ?) ON CONFLICT DO NOTHING", (row["id"], n))
        end_shares(x.c, row, "left", staying=list(given), touching=False)     # (VOICE-32: only someone in it shares)
        x.c.execute("UPDATE calls SET state = 'live', updated_at = ? WHERE id = ?", (now, row["id"]))
    call = call_pb(x.c, row["id"])
    return cs.ReportCallResponse(call=call)


def CaptionCall(req: cs.CaptionCallRequest, x: Call) -> cs.CaptionCallResponse:
    """Final captions, in order, kept for the transcript; for CAPTION_GRACE after its end too, into the card's."""
    with core_db.transaction(x.c):
        row = row_of(x.c, x.w.id, req.call.id)
        node_of(x, row)
        if row["state"] == "ended" and core_db.now() - row["ended_at"] > CAPTION_GRACE:
            raise ended_conflict(row)
        for k in req.captions:
            n = convert.number(k.speaker.id)
            if n is None or x.c.execute("SELECT 1 FROM members WHERE id = ?", (n,)).fetchone() is None:
                raise ApiError(422, "invalid_request", f"captions: {k.speaker.id} isn't anyone here")
            x.c.execute("INSERT INTO call_captions (call_id, speaker, text, at) VALUES (?, ?, ?, ?)",
                        (row["id"], n, k.text, k.at.ToNanoseconds() / 1e9))
        if row["state"] == "ended":
            transcript(x.c, row["id"], x.ctx)
    return cs.CaptionCallResponse()


def CloseCall(req: cs.CloseCallRequest, x: Call) -> cs.CloseCallResponse:
    with core_db.transaction(x.c):
        row = row_of(x.c, x.w.id, req.call.id)
        node_of(x, row)
        if row["state"] == "ended":
            raise ended_conflict(row)
        end(x.c, row, WORDS[req.reason], detail=req.detail if req.HasField("detail") else None, ctx=x.ctx)
    return cs.CloseCallResponse(call=call_pb(x.c, row["id"]))


# ---------------------------------------------------------------- its shares (VOICE-32, docs/dev/call-video.md)


def share_of(c, row, share: str):
    """A share of this call, else 404."""
    n = convert.number(share) if share.startswith("share_") else None
    s = c.execute("SELECT * FROM call_shares WHERE id = ? AND call_id = ?", (n, row["id"])).fetchone() \
        if n is not None else None
    if s is None:
        raise ApiError(404, "not_found", "share: no such share in this call")
    return s


def taken(why: str, shares) -> ApiError:
    """A share refused for the one there (or the panes shown, at PANE_SHARES): 409 with them in `more`."""
    there = [json_format.MessageToDict(share_pb(s)) for s in shares]
    return ApiError(409, "conflict", why, more={"field": "kind", "share": there[0]} if len(there) == 1
                    else {"field": "kind", "shares": there})


def StartCallShare(req: cs.StartCallShareRequest, x: Call) -> cs.StartCallShareResponse:
    """A person in the live call (its node reports them in it: their call pane is attached) shares their camera, a
    screen or window, or a video pane of theirs that's open: one camera and one screen each, PANE_SHARES panes a call,
    each pane once. Its `no` is the next in the call; core asks its node (call.share), and the node reports its first
    frame (ReportCallShare). Agents don't share in v1."""
    from ..server import panes

    c, kind = x.c, next(k for k, v in SHARE_KINDS.items() if v == req.kind)
    title = req.title.strip()
    if not title:
        raise ApiError(422, "invalid_request", "title: what it is, as your device names it")
    pane_id = None
    if kind == "pane":
        if not req.HasField("pane"):
            raise ApiError(422, "invalid_request", "pane: KIND_PANE names the video pane to show", more={"field": "pane"})
        pane_id = convert.number(req.pane.id) if req.pane.id.startswith("pane_") else None
    elif req.HasField("pane"):
        raise ApiError(422, "invalid_request", "pane: only with KIND_PANE", more={"field": "pane"})
    with core_db.transaction(c):
        row = seen(x, req.call.id)
        row = c.execute(f"{names.CALLS} WHERE id = ? FOR UPDATE", (row["id"],)).fetchone()   # its shares, in turn
        if row["state"] != "live":
            raise ended_conflict(row) if row["state"] == "ended" else live_conflict(row)
        if c.execute("SELECT 1 FROM call_members WHERE call_id = ? AND member_id = ?",
                     (row["id"], x.p.member_id)).fetchone() is None:
            raise ApiError(409, "conflict", "you're not in this call: share once its pane is in it",
                           more={"field": "call"})
        live = c.execute("SELECT * FROM call_shares WHERE call_id = ? AND ended_at IS NULL ORDER BY id",
                         (row["id"],)).fetchall()
        if kind == "pane":
            pane = c.execute(f"{names.PANES} WHERE id = ? AND workspace_id = ? AND member_id = ?",
                             (pane_id, x.w.id, x.p.member_id)).fetchone() if pane_id is not None else None
            if pane is None:
                raise ApiError(404, "not_found", "pane: no such pane of yours")
            if pane["format"] != panes.VIDEO:
                raise ApiError(422, "invalid_request", "pane: a video pane", more={"field": "pane"})
            if pane["closed_at"] is not None:
                raise ApiError(409, "conflict", "pane: it has closed", more={"field": "pane"})
            if there := [s for s in live if s["pane_id"] == pane_id]:
                raise taken("this pane is shown in the call already", there)
            if len(there := [s for s in live if s["kind"] == "pane"]) >= PANE_SHARES:
                raise taken(f"a call shows at most {PANE_SHARES} panes: one has to stop first", there)
        elif there := [s for s in live if s["member_id"] == x.p.member_id and s["kind"] == kind]:
            raise taken(f"you're sharing your {kind} already: stop it first", there)
        no = c.execute("SELECT COALESCE(MAX(no), 0) + 1 FROM call_shares WHERE call_id = ?", (row["id"],)).fetchone()[0]
        if no > SHARE_NOS:
            raise ApiError(409, "conflict", f"this call has had {SHARE_NOS:,} shares, as many as it can: start another",
                           more={"field": "call"})
        sid = c.execute("""INSERT INTO call_shares (call_id, no, member_id, kind, title, pane_id, started_at)
                           VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                        (row["id"], no, x.p.member_id, kind, title, pane_id, core_db.now())).fetchone()[0]
        queue(c, row, "call.share", jobs_pb2.CallShareParams(
            call=refs_pb2.CallRef(id=call_id(row["id"])), share=refs_pb2.CallShareRef(id=share_id(sid)), no=no,
            member=who(x.p.handle), kind=req.kind, title=title), x.p.member_id, x.p.handle)
        touch(c, row["id"])
        audit.by(c, x.p, "call.share", share_id(sid), {"call": call_id(row["id"]), "kind": kind}
                 | ({"pane": encode("pane", pane_id)} if pane_id is not None else {}), x.w.id)
        share = share_pb(c.execute("SELECT * FROM call_shares WHERE id = ?", (sid,)).fetchone())
    call = call_pb(c, row["id"])
    return cs.StartCallShareResponse(share=share, call=call, linked=convert.linked(x, call))


def StopCallShare(req: cs.StopCallShareRequest, x: Call) -> cs.StopCallShareResponse:
    """Its person stops a share of theirs: STOPPED, and call.unshare for the node. One that has ended already stays
    as it ended."""
    with core_db.transaction(x.c):
        row = seen(x, req.call.id)
        s = share_of(x.c, row, req.share.id)
        if s["member_id"] != x.p.member_id:
            raise ApiError(403, "forbidden", "only whoever shares it stops a share")
        end_shares(x.c, row, "stopped", share=s["id"])
    return answer(x, cs.StopCallShareResponse, row)


def ReportCallShare(req: cs.ReportCallShareRequest, x: Call) -> cs.ReportCallShareResponse:
    """Its node's: a share's first frame (`live_at`, once: on the node's clock, kept within the share's start and
    now), or its end with no frame or its device stopping (`ended`: NO_FRAMES, with no call.unshare: the node ended
    it). A share that has ended already stays as it ended."""
    if not req.HasField("live_at") and not req.ended:
        raise ApiError(422, "invalid_request", "live_at or ended: what happened to the share")
    with core_db.transaction(x.c):
        row = row_of(x.c, x.w.id, req.call.id)
        node_of(x, row)
        if row["state"] == "ended":
            raise ended_conflict(row)
        s = share_of(x.c, row, req.share.id)
        if req.HasField("live_at"):
            at = min(max(req.live_at.ToNanoseconds() / 1e9, s["started_at"]), core_db.now())
            if x.c.execute("UPDATE call_shares SET live_at = ? WHERE id = ? AND live_at IS NULL AND ended_at IS NULL "
                           "RETURNING id", (at, s["id"])).fetchone() is not None and not req.ended:
                touch(x.c, row["id"])
        if req.ended:
            end_shares(x.c, row, "no_frames", share=s["id"], unshare=False)
    return cs.ReportCallShareResponse(call=call_pb(x.c, row["id"]))


# ---------------------------------------------------------------- a call's pane (PaneService.CreatePane with `call`)


def open_pane(req, x: Call):
    """A device's call pane (CreatePane with `call`): refused unless the call is live, on the machine named, and the
    person joined it (JoinCall) in a thread they can see (cairn [21502]). Its key, open id and device signature are
    checked as a video pane's are, the signature naming the call: {op: "pane.open", call, target: {call}, open_id,
    sealed_key_sha256} (shipwright [21519]). The node of the call's machine answers its pane.open, which names the
    call in place of an extension. /v1's PaneOut, opening."""
    from ..server import devices, pairing, panes, terminals
    from ..server.v1.common import iso
    from ..server.v1.models import PaneOut
    from ..server.v1.panes import refused
    from .panes import context_dict

    c, p = x.c, x.p
    if req.HasField("extension") or req.open:
        raise ApiError(422, "invalid_request", "a call's pane has no extension or open: `call` names it")
    row = seen(x, req.call.id)
    if row["state"] != "live":
        raise ended_conflict(row) if row["state"] == "ended" else live_conflict(row)
    machine = req.machine.name if req.HasField("machine") else row["machine"]
    if machine != row["machine"]:
        raise ApiError(409, "conflict", f"machine: this call is on {row['machine']}", more={"field": "machine"})
    if c.execute("SELECT 1 FROM call_joins WHERE call_id = ? AND member_id = ?", (row["id"], p.member_id)).fetchone() is None:
        raise ApiError(403, "forbidden", "join the call first (JoinCall), then open its pane")
    if not req.HasField("sealed_key") or not terminals.sealed_key_ok(req.sealed_key):
        raise ApiError(422, "invalid_request", "sealed_key: a call pane's key, 32 bytes sealed to the machine's key "
                                               "(base64 of 92 bytes)")
    if not req.HasField("signed") or not pairing.is_device(c, p.token_id):
        raise ApiError(403, "forbidden", "a call pane opens only from an app paired as a device, signed by its device "
                                         "key (signed)")
    if not req.HasField("open_id"):
        raise ApiError(422, "invalid_request", "open_id: a signed open names one")
    from .permissions import signed as signed_of

    call = call_id(row["id"])
    target = {"call": call}
    expected = {"op": panes.OPEN_KIND, "call": call, "target": target, "open_id": req.open_id,
                "sealed_key_sha256": devices.sealed_key_sha256(req.sealed_key)}
    sig = signed_of(req.signed)
    try:
        device = devices.check(c, p.member_id, sig, expected)
    except devices.Refused as e:
        raise ApiError(403, "forbidden", e.message) from None
    streams = getattr(x.ctx, "streams", None)
    if streams is None or not any(n.machine == machine and n.bound and n.workspace_id == x.w.id
                                  and panes.OPEN_KIND in n.kinds for n in list(streams.nodes.values())):
        raise ApiError(409, "conflict", f"{machine}'s node isn't on the stream now")
    context = context_dict(c, req.context) if req.HasField("context") else {}
    sealed = {"sealed_key": req.sealed_key, "open_id": req.open_id, "signed": sig.model_dump(), "device": device,
              "format": panes.CALL}
    try:
        pid, rid, at = panes.open_pane(c, p=p, workspace_id=x.w.id, machine=machine, extension="", pane="",
                                       target=target, context=panes.clean_context(context), sealed=sealed, call=call)
    except panes.Refused as e:
        raise refused(e) from None
    streams.panes.add(pid, p.member_id, machine, rid, panes.key_of("", "", target), token_id=p.token_id, extension="",
                      pane="", person=p.handle, direct_only=True, expects=panes.CALL)
    return PaneOut(id=encode("pane", pid), extension="", open="", machine=machine, state="opening", format=panes.CALL,
                   opened_at=iso(at))


IMPLS = {f"CallService.{fn.__name__}": fn for fn in (
    StartCall, JoinCall, LeaveCall, UpdateCallMember, InviteCall, ShowCall, EndCall, GetCall, ListCalls, ReportCall,
    CaptionCall, CloseCall, StartCallShare, StopCallShare, ReportCallShare)}
