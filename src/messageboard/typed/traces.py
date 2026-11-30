"""traces_service.proto's TraceService in core (MB-669; James, thread 23172 [23222], [23223]): every agent run's
events, sent by the node that ran it as they happen, read as a run's list, a channel's waterfall or the traces list,
searched, and followed live. Trace was an extension reading one machine's run logs (pointman-trace); its reading is
server/traces.py now, over every machine's runs.

- **Only the run's node sends:** AppendRunEvents and AttachRunLog take a node token, for a run on that node's machine
  (agent_runs.machine, set when it was woken; a run from before it has its wake job's).
- **In order, once each:** a batch follows on from the run's last seq + 1 (else 409, saying which), and a seq core has
  already keeps its first copy, so a retry is safe. One batch at a time per run (an advisory lock).
- **Each batch of a running run is a run.events event** (run_event_batches names its seqs): Event.run_events, with
  each text cut to 2 KB, only to the streams whose traces_held names the run or its channel (v1/events.read), never a
  long poll. A finished run's (a backfill's) makes none.
- **What a running run is doing** (its activity and steps) comes with its events once it changed, rather than in a
  PATCH a step (VEL-9), and is kept as the run's, as update_run keeps it.
- **Words are kept from most readers:** a run's text (its prompt, what it wrote and thought, tool inputs and results)
  is for the person whose agent it is (oauth.person_of: up its spawners) and the workspace's owners and admins.
  Everyone else who sees the run's channel gets the shape: kinds, tools, timings, tokens, cost (RunEvent.withheld).
- **Searched** by words (the words index, kind trace, filled by pg.SCHEMA's trigger) and meaning (the search service,
  through trace_outbox: prompts, text and thinking), over the runs whose words you may read.
- **The run's whole log** is a blob in storage (S3), named by its sha256, which the workspace must have.
- **Kept for its workspace's trace_days** (James, thread 23172 [23403]; 90 for a new workspace, 0 for good): `prune`,
  hourly, takes a finished run's words and log away past them, and keeps its shape and summary."""

from __future__ import annotations

import json
import re
import time

from pointman.v1 import refs_pb2, traces_pb2, traces_service_pb2 as ts, waterfall_pb2
from google.protobuf import timestamp_pb2

from ..server import board, node_binding, oauth, search
from ..server import db as core_db
from ..server import traces as model
from ..server.pg import EVENTS_LOCK
from ..server.v1 import agents as v1_agents
from ..server.v1.common import ApiError, decode, encode
from ..server.v1.conversations import channel_row
from ..server.v1.files import has_bytes
from . import convert
from .routes import Call

RE = traces_pb2.RunEvent
WORDS = {RE.KIND_PROMPT: "prompt", RE.KIND_TEXT: "text", RE.KIND_THINKING: "thinking", RE.KIND_TOOL_CALL: "tool_call",
         RE.KIND_TOOL_RESULT: "tool_result", RE.KIND_TURN_END: "turn_end", RE.KIND_SYSTEM: "system"}
KINDS = {v: k for k, v in WORDS.items()}
LIVE_BYTES = 2048           # of an event's text in Event.run_events (ListRunEvents gives the 16 KB)
RUN_LOCK = 0x6D6272         # "mbr": one batch at a time per run, with the run's id as the second key
READERS = ("owner", "admin")   # a workspace's roles that read every run's words
DAY = 86_400
LIST_DAYS = 7
SNIPPET = 600
COLUMNS = ("run_id", "seq", "at", "kind", "model", "tool", "call", "parent_call", "request", "text", "cut", "error",
           "tokens_in", "tokens_out", "tokens_cached", "cost_usd", "ms", "channel_id")
SHAPE = ("seq", "at", "kind", "model", "tool", "call", "parent_call", "request", "cut", "error", "tokens_in",
         "tokens_out", "tokens_cached", "cost_usd", "ms", "channel_id")
Span = waterfall_pb2.WaterfallView.Span
SPAN_KINDS = {"agent": Span.KIND_AGENT, "run": Span.KIND_RUN, "llm": Span.KIND_LLM, "tool": Span.KIND_TOOL,
              "task": Span.KIND_TASK}
SPAN_STATES = {"running": Span.STATE_RUNNING, "ok": Span.STATE_OK, "error": Span.STATE_ERROR}
VIEW_STATES = {"live": waterfall_pb2.WaterfallView.STATE_LIVE, "done": waterfall_pb2.WaterfallView.STATE_DONE}
RUNNING = ("running", "cancelling")
IS = re.compile(r"(?<!\S)is:(\S+)", re.I)


def stamp_ms(ms: int) -> timestamp_pb2.Timestamp:
    t = timestamp_pb2.Timestamp()
    t.FromMilliseconds(int(ms))
    return t


def plain(s: str | None) -> str | None:
    """Text as Postgres keeps it: no NUL (a tool result's bytes can have one)."""
    return s.replace("\x00", "") if s else s


# ---------------------------------------------------------------- whose runs, and who reads their words


def run_in(c, w, run: str):
    """A run in the workspace, whoever's: its row, with its agent's handle and its channel's workspace, else 404."""
    try:
        rid = decode("run", run)
    except ApiError:
        rid = None
    row = c.execute(v1_agents.RUN_SELECT + " WHERE r.id = ? AND c.workspace_id = ?", (rid, w.id)).fetchone() \
        if rid is not None else None
    if row is None:
        raise ApiError(404, "not_found", "no such run")
    return row


def machine_of(c, row) -> str | None:
    """The machine a run went to: agent_runs.machine, set when it was woken; for a run from before that, its wake
    job's (kept on the row once found), else its agent's machine now."""
    if row["machine"]:
        return row["machine"]
    got = c.execute("""SELECT r.machine_id, mc.name AS machine FROM requests r JOIN machines mc ON mc.id = r.machine_id
                       WHERE r.kind IN ('agent.wake', 'agent.prompt') AND r.member_id = ?
                       AND r.params::jsonb ->> 'run_id' = ? ORDER BY r.id LIMIT 1""",
                    (row["member_id"], str(row["id"]))).fetchone()
    if got is not None:
        c.execute("UPDATE agent_runs SET machine_id = ? WHERE id = ? AND machine_id IS NULL",
                  (got["machine_id"], row["id"]))
        return got["machine"]
    now = c.execute("SELECT mc.name FROM agent_settings s JOIN machines mc ON mc.id = s.machine_id WHERE s.member_id = ?",
                    (row["member_id"],)).fetchone()
    return now[0] if now else None


def nodes_run(x: Call, run: str):
    """The run, for the node of the machine it runs on: else 403 (another machine's node), or 404 (not in its
    workspace)."""
    row = run_in(x.c, x.w, run)
    mine = node_binding.machine_of(x.c, getattr(x.p, "token_id", None))
    if mine is None or mine != machine_of(x.c, row):
        raise ApiError(403, "forbidden", f"run_{row['id']} isn't on this node's machine: only its own node sends it")
    return row


def seen_run(x: Call, run: str):
    """A run the caller may read: one in a channel they can see, as GetRun has it; a node, its own machine's."""
    if node_binding.is_node(x.p):
        return nodes_run(x, run)
    return v1_agents.run_row(x.c, x.w, x.p, run)


class Words:
    """Whose runs' words a caller may read: every run's for the workspace's owners and admins (and a node, its own
    machine's, which it sent), else only those of the agents whose person is theirs (an agent reads as its person)."""

    def __init__(self, c, workspace_id: int, p, role: str | None = None):
        self.c, self.p = c, p
        if role is None:
            got = c.execute("SELECT role FROM workspace_members WHERE workspace_id = ? AND member_id = ?",
                            (workspace_id, p.member_id)).fetchone()
            role = got[0] if got else None
        self.all = role in READERS or node_binding.is_node(p)
        self.me = None if self.all else oauth.person_of(c, p.member_id)
        self.people: dict[int, int] = {}

    def of(self, agent_id: int) -> bool:
        if self.all:
            return True
        if agent_id not in self.people:
            self.people[agent_id] = oauth.person_of(self.c, agent_id)
        return self.people[agent_id] == self.me

    def agents(self, workspace_id: int) -> list[int] | None:
        """The agents whose words they read: None for all."""
        if self.all:
            return None
        ids = [r[0] for r in self.c.execute("""SELECT m.id FROM members m JOIN workspace_members w ON w.member_id = m.id
                                               WHERE w.workspace_id = ? AND m.kind = 'agent'""", (workspace_id,))]
        return [i for i in ids if self.of(i)]


def words_for(x: Call) -> Words:
    return Words(x.c, x.w.id, x.p, getattr(x.w, "role", None))


# ---------------------------------------------------------------- events


def event_pb(r, words: bool, cut: int | None = None) -> traces_pb2.RunEvent:
    """A run_events row as a RunEvent: its text only for one who may read it (else `withheld`), cut to `cut` bytes."""
    out = RE(run=refs_pb2.RunRef(id=encode("run", r["run_id"])), seq=r["seq"], at=convert.stamp(r["at"]),
             kind=KINDS.get(r["kind"], RE.KIND_SYSTEM), cut=bool(r["cut"]), error=bool(r["error"]))
    for f in ("model", "tool", "call", "parent_call", "request", "tokens_in", "tokens_out", "tokens_cached",
              "cost_usd", "ms"):
        if r[f] is not None:
            setattr(out, f, r[f])
    if r["text"] is not None:
        if not words:
            out.withheld = True
        elif cut is not None and len(r["text"].encode()) > cut:
            out.text, out.cut = r["text"].encode()[:cut].decode(errors="ignore"), True
        else:
            out.text = r["text"]
    return out


def ListRunEvents(req: ts.ListRunEventsRequest, x: Call) -> ts.ListRunEventsResponse:
    row = seen_run(x, req.run.id)
    limit = req.page.limit if req.page.HasField("limit") else 200
    if not 1 <= limit <= 1000:
        raise ApiError(422, "invalid_request", "page.limit: from 1 to 1000")
    after = -1          # page.after: a seq, the events after it (the last page's `next`)
    if req.page.HasField("after"):
        if not re.fullmatch(r"-?\d+", req.page.after):
            raise ApiError(400, "invalid_request", "page.after: a seq (the `next` of the last page), or -1")
        after = int(req.page.after)
    kinds = [WORDS[k] for k in req.kinds]
    rows = x.c.execute(f"""SELECT * FROM run_events WHERE run_id = ? AND seq > ?
                           {f"AND kind IN ({convert.marks(kinds)})" if kinds else ""}
                           ORDER BY seq LIMIT ?""", (row["id"], after, *kinds, limit + 1)).fetchall()
    words = words_for(x).of(row["member_id"])
    out = ts.ListRunEventsResponse(events=[event_pb(r, words) for r in rows[:limit]])
    if len(rows) > limit:
        out.page.next = str(rows[limit - 1]["seq"])
    return out


def AppendRunEvents(req: ts.AppendRunEventsRequest, x: Call) -> ts.AppendRunEventsResponse:
    row = nodes_run(x, req.run.id)
    rid = row["id"]
    events = list(req.events)
    for n, e in enumerate(events):
        if e.HasField("run") and e.run.id != req.run.id:
            raise ApiError(422, "invalid_request", f"events[{n}].run: this batch is {req.run.id}'s")
        if n and e.seq < events[n - 1].seq:
            raise ApiError(422, "invalid_request", "events: in seq order")
    c = x.c
    with core_db.transaction(c):
        c.execute("SELECT pg_advisory_xact_lock(?, ?)", (RUN_LOCK, rid)).fetchone()
        last = c.execute("SELECT MAX(seq) FROM run_events WHERE run_id = ?", (rid,)).fetchone()[0]
        last = -1 if last is None else last
        new, at = [], last
        for e in events:
            if e.seq <= at:
                continue                  # one core has (or a repeat in the batch): its first copy stays
            if e.seq != at + 1:
                if at == last:
                    raise ApiError(409, "conflict", f"{req.run.id}'s events go on from seq {last + 1}: core has up "
                                                    f"to {last}", more={"last": last})
                raise ApiError(422, "invalid_request", f"events: no gaps (seq {at + 1} is missing)")
            new.append(e)
            at = e.seq
        if new:
            now = core_db.now()
            values = []
            for e in new:
                tool = plain(e.tool) if e.HasField("tool") else None
                text = plain(e.text) if e.HasField("text") else None
                values.append((rid, e.seq, e.at.ToMilliseconds() / 1000 if e.HasField("at") else now, WORDS[e.kind],
                               plain(e.model) if e.HasField("model") else None, tool,
                               *(getattr(e, f) if e.HasField(f) else None for f in ("call", "parent_call", "request")),
                               text, e.cut, e.error,
                               *(getattr(e, f) if e.HasField(f) else None
                                 for f in ("tokens_in", "tokens_out", "tokens_cached", "cost_usd", "ms")),
                               model.channel_named(tool, text) if e.kind == RE.KIND_TOOL_CALL
                               else model.channel_posted(tool, text) if e.kind == RE.KIND_TOOL_RESULT and not e.error
                               else None))
            row_marks = "(" + ",".join("?" * len(COLUMNS)) + ")"
            c.execute(f"INSERT INTO run_events ({', '.join(COLUMNS)}) VALUES {','.join([row_marks] * len(values))}",
                      [v for vs in values for v in vs])
        if new and row["status"] in RUNNING:
            # the live event last, under the event log's lock (the order readers follow): its words were indexed
            # above, under this run's lock alone. None for a run that has ended (a backfill, a batch sent late): an
            # app reads it again with GetTrace on its run.updated (boardsmith, thread 23172 [23332])
            c.execute(f"SELECT pg_advisory_xact_lock({EVENTS_LOCK})").fetchone()
            eid = c.execute("""INSERT INTO events (at, workspace_id, channel_id, kind, subject)
                               VALUES (mb_now(), ?, ?, 'run.events', ?) RETURNING id""",
                            (x.w.id, row["channel_id"], rid)).fetchone()[0]
            c.execute("INSERT INTO run_event_batches (event_id, run_id, first_seq, last_seq) VALUES (?, ?, ?, ?)",
                      (eid, rid, new[0].seq, at))
        doing = {f: getattr(req, f) for f in ("activity", "steps") if req.HasField(f)}
        if "activity" in doing:
            doing["activity"] = plain(doing["activity"])
        if doing:
            # what it's doing, as PATCH …/runs/{id} says it (VEL-9): while it's going, when it changed; activity_at
            # moves the channel's rev, so open apps show it. After the event log's lock, as above
            sets = ", ".join(f"{f} = ?" for f in doing)
            changed = " OR ".join(f"{f} IS DISTINCT FROM ?" for f in doing)
            c.execute(f"""UPDATE agent_runs SET {sets}, activity_at = ?
                          WHERE id = ? AND status IN ('running', 'cancelling') AND ({changed})""",
                      (*doing.values(), core_db.now(), rid, *doing.values()))
    return ts.AppendRunEventsResponse(last=at)


def AttachRunLog(req: ts.AttachRunLogRequest, x: Call) -> ts.AttachRunLogResponse:
    row = nodes_run(x, req.run.id)
    if not has_bytes(x.c, x.w.id, req.sha256):
        raise ApiError(404, "not_found", "this workspace has no such bytes: send them first (CreateUpload, "
                                         "CompleteUpload)")
    size, now = x.c.execute("SELECT size FROM blobs WHERE sha256 = ?", (req.sha256,)).fetchone()[0], core_db.now()
    with core_db.transaction(x.c):
        was = x.c.execute("SELECT blob FROM run_logs WHERE run_id = ?", (row["id"],)).fetchone()
        x.c.execute("""INSERT INTO run_logs (run_id, blob, bytes, attached_at) VALUES (?, ?, ?, ?)
                       ON CONFLICT (run_id) DO UPDATE SET blob = excluded.blob, bytes = excluded.bytes,
                       attached_at = excluded.attached_at""", (row["id"], req.sha256, size, now))
    if was is not None and was[0] != req.sha256 and (gc := getattr(x.ctx, "collect_garbage", None)) is not None:
        gc(x.c, [was[0]])           # the log it replaced, unless something else has those bytes
    return ts.AttachRunLogResponse(log=traces_pb2.RunLog(run=req.run, sha256=req.sha256, bytes=size,
                                                         attached_at=convert.stamp(now)))


def live(c, p, event_ids) -> dict[int, tuple[int, list]]:
    """Each run.events event's run and events (by its event id), as `p` may read them, each text cut to 2 KB: for
    typed/events.py."""
    ids = list(event_ids)
    if not ids:
        return {}
    batches = c.execute(f"""SELECT b.event_id, b.run_id, b.first_seq, b.last_seq, r.member_id, k.workspace_id
                            FROM run_event_batches b JOIN agent_runs r ON r.id = b.run_id
                            JOIN channels k ON k.id = r.channel_id
                            WHERE b.event_id IN ({convert.marks(ids)})""", ids).fetchall()
    out: dict[int, list] = {}
    readers: dict[int, Words] = {}
    for b in batches:
        words = readers.setdefault(b["workspace_id"], Words(c, b["workspace_id"], p)).of(b["member_id"])
        rows_ = c.execute("SELECT * FROM run_events WHERE run_id = ? AND seq BETWEEN ? AND ? ORDER BY seq",
                          (b["run_id"], b["first_seq"], b["last_seq"])).fetchall()
        out[b["event_id"]] = (b["run_id"], [event_pb(r, words, LIVE_BYTES) for r in rows_])
    return out


# ---------------------------------------------------------------- waterfalls


def runs_of(c, rows, words: Words, texts: bool = True) -> list[model.Run]:
    """agent_runs rows as the model's Runs, read from their events: with their words for those who may read them
    (`texts`: at all), else their shape alone (a tool call's name, and the channel it named, are its own columns)."""
    if not rows:
        return []
    ids = [r["id"] for r in rows]
    keep = {r["id"]: texts and words.of(r["member_id"]) for r in rows}
    out: dict[int, model.Run] = {}
    # a finished run's turns, read once for each of its two forms (run_turns): good while its last seq is the same
    done = [r["id"] for r in rows if r["status"] not in RUNNING]
    lasts = {r[0]: r[1] for r in c.execute(f"""SELECT run_id, MAX(seq) FROM run_events WHERE run_id IN
                                               ({convert.marks(done)}) GROUP BY run_id""", done)} if done else {}
    if lasts:
        for k in c.execute(f"""SELECT run_id, words, last_seq, turns FROM run_turns
                               WHERE run_id IN ({convert.marks(list(lasts))})""", list(lasts)):
            if k["words"] == int(keep[k["run_id"]]) and k["last_seq"] == lasts[k["run_id"]]:
                out[k["run_id"]] = model.Run.load(json.loads(k["turns"]))
    todo = [i for i in ids if i not in out]
    read = [i for i in todo if keep[i]]
    text = f"CASE WHEN run_id IN ({convert.marks(read)}) THEN text END" if read else "CAST(NULL AS text)"
    events: dict[int, list] = {i: [] for i in todo}
    if todo:
        for e in c.execute(f"""SELECT run_id, {', '.join(SHAPE)}, {text} AS text FROM run_events
                               WHERE run_id IN ({convert.marks(todo)}) ORDER BY run_id, seq""", (*read, *todo)):
            events[e["run_id"]].append(e)
    for r in rows:
        if r["id"] in out:
            continue
        ended = None if r["status"] in RUNNING else int((r["finished_at"] or r["started_at"]) * 1000)
        run = model.Run(r["id"], r["handle"], r["channel_id"], int(r["started_at"] * 1000), ended, texts=keep[r["id"]])
        out[r["id"]] = run.take(events[r["id"]]).close()
        if r["id"] in lasts and events[r["id"]]:
            # kept only while its events are those it was read from (a change to them drops it, pg.SCHEMA's trigger)
            c.execute("""INSERT INTO run_turns (run_id, words, last_seq, turns)
                         SELECT ?, ?, ?, ? WHERE EXISTS (SELECT 1 FROM run_events WHERE run_id = ? AND seq = ?)
                         ON CONFLICT (run_id, words) DO UPDATE SET last_seq = excluded.last_seq, turns = excluded.turns""",
                      (r["id"], int(keep[r["id"]]), lasts[r["id"]], json.dumps(out[r["id"]].dump(), separators=(",", ":")),
                       r["id"], lasts[r["id"]]))
    return [out[i] for i in ids]


def spawners(c, handles) -> dict[str, str]:
    """Each agent's spawner's handle (members.spawned_by), for nesting it under them."""
    handles = sorted(set(handles))
    if not handles:
        return {}
    return {r[0]: r[1] for r in c.execute(f"""SELECT m.handle, s.handle FROM members m JOIN members s ON s.id = m.spawned_by
                                              WHERE m.handle IN ({convert.marks(handles)})""", handles)}


def channel_names(c, channels) -> dict[int, str]:
    channels = sorted({t for t in channels if t})
    if not channels:
        return {}
    return {r[0]: r[1] for r in c.execute(f"SELECT id, name FROM channels WHERE id IN ({convert.marks(channels)})",
                                          channels) if r[1]}


def view_pb(v: dict, ids: dict[str, int]) -> waterfall_pb2.WaterfallView:
    """server/traces.py's view as a WaterfallView: agents by their ids, where core knows them."""
    out = waterfall_pb2.WaterfallView(title=v["title"] or "Trace", state=VIEW_STATES[v["state"]],
                                      started=stamp_ms(v["started"]), compact=v["compact"])
    for k, n in v["totals"].items():
        setattr(out.totals, k, n)
    if v["channel"]:
        out.channel.id = encode("channel", v["channel"])
    for s in v["spans"]:
        span = out.spans.add(id=s["id"], kind=SPAN_KINDS[s["kind"]], name=s["name"], start_ms=s["start_ms"],
                             state=SPAN_STATES[s["state"]])
        if s.get("parent") is not None:
            span.parent = s["parent"]
        if s.get("end_ms") is not None:
            span.end_ms = s["end_ms"]
        for f in ("detail", "model", "service", "cost_usd", "tokens_in", "tokens_out", "tokens_cached"):
            if s.get(f) not in (None, ""):
                setattr(span, f, s[f])
        for f in ("input", "output"):
            if s.get(f):
                setattr(span, f, s[f][:model.CUT])
        span.withheld = bool(s.get("withheld"))     # its run's words kept from this reader: only its shape
        if s.get("agent"):
            if s["agent"] in ids:
                span.agent.id = encode("member", ids[s["agent"]])
            else:
                span.agent.name = s["agent"]
    return out


def GetTrace(req: ts.GetTraceRequest, x: Call) -> ts.GetTraceResponse:
    c, words = x.c, words_for(x)
    cond, args = v1_agents.runs_seen(x.w, x.p)
    if req.HasField("run"):
        row = seen_run(x, req.run.id)
        runs = runs_of(c, [row], words)
        channel = row["channel_id"]
        title = channel_names(c, [channel]).get(channel) or f"Run {row['id']}"
        v = model.Waterfall(title, [t for r in runs for t in r.turns], channel=None, compact=req.compact,
                            spawner={}).view(texts=True)
        v["channel"] = channel
        return ts.GetTraceResponse(trace=traces_pb2.Trace(view=view_pb(v, {row["handle"]: row["member_id"]})))
    ch = channel_row(c, x.w, x.p, req.channel.id)
    channel = ch["id"]
    rows = c.execute(v1_agents.RUN_SELECT + f""" WHERE {cond} AND (r.channel_id = ? OR r.id IN
                         (SELECT DISTINCT run_id FROM run_events WHERE channel_id = ?)) ORDER BY r.id""",
                     (*args, channel, channel)).fetchall()
    now = core_db.now()
    until = req.until.ToMilliseconds() / 1000 if req.HasField("until") else None
    if req.HasField("since"):
        since = req.since.ToMilliseconds() / 1000
    else:   # its last day of agent work
        since = max((now if r["status"] in RUNNING else r["finished_at"] or r["started_at"] for r in rows),
                    default=now) - DAY
    rows = [r for r in rows if (r["finished_at"] or now) >= since and (until is None or r["started_at"] <= until)]
    turns = [t for run in runs_of(c, rows, words) for t in run.turns if channel in t.channels
             and (t.running_for(channel) or t.last_for(channel) >= since * 1000)
             and (until is None or t.span(channel)["start_ms"] <= until * 1000)]
    handles = {r["handle"]: r["member_id"] for r in rows}
    v = model.Waterfall(ch["name"] or f"Channel {channel}", turns, channel=channel, compact=req.compact,
                        spawner=spawners(c, handles)).view(texts=True)
    return ts.GetTraceResponse(trace=traces_pb2.Trace(view=view_pb(v, handles)))


# ---------------------------------------------------------------- the traces list


def summaries(c, rows, words: Words) -> list[tuple[str, str | None, dict]]:
    """Each run's (handle, machine, its summary by channel), oldest first: a finished run's summed up once and kept
    (run_summaries), a running one's each time."""
    if not rows:
        return []
    ids = [r["id"] for r in rows]
    lasts = {r[0]: r[1] for r in c.execute(f"""SELECT run_id, MAX(seq) FROM run_events WHERE run_id IN
                                               ({convert.marks(ids)}) GROUP BY run_id""", ids)}
    kept = {r[0]: (r[1], r[2]) for r in c.execute(f"""SELECT run_id, last_seq, summary FROM run_summaries
                                                      WHERE run_id IN ({convert.marks(ids)})""", ids)}
    done = {i: json.loads(s) for i, (seq, s) in kept.items() if seq == lasts.get(i, -1)}
    todo = [r for r in rows if r["id"] not in done or r["status"] in RUNNING]
    for run in runs_of(c, todo, words, texts=False):
        got = {str(n): s for n, s in model.summarize(run).items()}
        done[run.rid] = got
        row = next(r for r in todo if r["id"] == run.rid)
        if row["status"] not in RUNNING:
            c.execute("""INSERT INTO run_summaries (run_id, last_seq, summary) VALUES (?, ?, ?)
                         ON CONFLICT (run_id) DO UPDATE SET last_seq = excluded.last_seq, summary = excluded.summary""",
                      (run.rid, lasts.get(run.rid, -1), json.dumps(got, separators=(",", ":"))))
    return [(r["handle"], r["machine"], {int(n): s for n, s in done.get(r["id"], {}).items()}) for r in rows]


def ListTraces(req: ts.ListTracesRequest, x: Call) -> ts.ListTracesResponse:
    c = x.c
    days = req.days if req.HasField("days") else LIST_DAYS
    limit = req.page.limit if req.page.HasField("limit") else 200
    if not 1 <= limit <= 1000:
        raise ApiError(422, "invalid_request", "page.limit: from 1 to 1000")
    start = int(req.page.after) if req.page.HasField("after") and req.page.after.isdigit() else 0
    now = core_db.now()
    cond, args = v1_agents.runs_seen(x.w, x.p)
    rows = c.execute(v1_agents.RUN_SELECT + f" WHERE {cond} AND (r.status IN ('running', 'cancelling') "
                     "OR COALESCE(r.finished_at, r.started_at) >= ?) ORDER BY r.id",
                     (*args, now - days * DAY)).fetchall()
    listed = model.rows(summaries(c, rows, words_for(x)), int(now * 1000), days)
    # only channels they can see: a run's work in another channel is listed under that channel
    seen = {r[0] for r in c.execute(f"""SELECT k.id FROM channels k
                                        WHERE k.id IN ({convert.marks([r['channel'] for r in listed]) or 'NULL'})
                                        AND k.workspace_id = ? AND {board.visible_sql("k", x.p.member_id)}""",
                                     (*[r["channel"] for r in listed], x.w.id))}
    listed = [r for r in listed if r["channel"] in seen]
    if req.HasField("agent"):
        who = c.execute("SELECT handle FROM members WHERE id = ?", (convert.number(req.agent.id),)).fetchone()
        listed = [r for r in listed if who is not None and who[0] in r["agents"]]
    named, ids = channel_names(c, [r["channel"] for r in listed]), {r["handle"]: r["member_id"] for r in rows}
    page = listed[start:start + limit]
    out = ts.ListTracesResponse(traces=traces_pb2.TracesView(days=days))
    for r in page:
        item = out.traces.items.add(id=str(r["channel"]), channel=refs_pb2.ChannelRef(id=encode("channel", r["channel"])),
                                    title=named.get(r["channel"]) or f"Channel {r['channel']}",
                                    state=VIEW_STATES[r["state"]], start=stamp_ms(r["start"]))
        if r["end"] is not None:
            item.end.CopyFrom(stamp_ms(r["end"]))
        for h in r["agents"]:
            if h in ids:
                item.agents.add().id = encode("member", ids[h])
            else:
                item.agents.add().name = h
        item.machines.extend(refs_pb2.MachineRef(name=m) for m in r["machines"])
        for k, n in r["totals"].items():
            setattr(item.totals, k, n)
    if start + limit < len(listed):
        out.page.next = str(start + limit)
    return out


# ---------------------------------------------------------------- search


def snippet(text: str | None, words: list[str]) -> str:
    """The matching words with a little either side, on one line, at most SNIPPET characters."""
    text = " ".join((text or "").split())
    low = text.lower()
    at = min((i for w in words if len(w) > 1 and (i := low.find(w)) >= 0), default=0)
    start = max(0, at - SNIPPET // 3)
    out = text[start:start + SNIPPET - 2]
    return ("…" if start else "") + out + ("…" if start + len(out) < len(text) else "")


def SearchTraces(req: ts.SearchTracesRequest, x: Call) -> ts.SearchTracesResponse:
    c = x.c
    limit = req.page.limit if req.page.HasField("limit") else 20
    if not 1 <= limit <= 100:
        raise ApiError(422, "invalid_request", "page.limit: from 1 to 100")
    start = int(req.page.after) if req.page.HasField("after") and req.page.after.isdigit() else 0
    query = req.query
    kinds = [k.lower() for k in IS.findall(query)]
    if bad := [k for k in kinds if k not in KINDS]:
        raise ApiError(422, "invalid_request", f"is:{bad[0]}: one of {', '.join('is:' + k for k in KINDS)}")
    text, filters = board.search_filters(IS.sub(" ", query))
    text = text.strip()
    if not text:
        raise ApiError(422, "invalid_request", "query: words to look for, as well as filters")
    try:
        dates = board.search_dates(filters)
    except board.BoardError as e:
        raise ApiError(422, "invalid_request", str(e)) from None
    cond, args = v1_agents.runs_seen(x.w, x.p)
    where, wargs = [cond], list(args)
    agents = words_for(x).agents(x.w.id)
    if agents is not None:      # only the runs whose words they may read
        where.append(f"r.member_id IN ({convert.marks(agents) or 'NULL'})")
        wargs += agents
    if kinds:
        where.append(f"e.kind IN ({convert.marks(kinds)})")
        wargs += kinds
    if "from" in filters:
        where.append("r.member_id = (SELECT id FROM members WHERE handle = ?)")
        wargs.append(filters["from"].lower())
    for key, op in (("before", "<"), ("after", ">=")):
        if key in dates:
            where.append(f"e.at {op} ?")
            wargs.append(dates[key])
    join = "JOIN run_events e ON e.id = hit.doc_id JOIN agent_runs r ON r.id = e.run_id JOIN channels c ON c.id = r.channel_id"
    n = start + limit
    found = [r["id"] for r in c.execute(core_db.words_search("trace", "hit.doc_id AS id", join, " AND ".join(where)),
                                        (text, *wargs, max(n, search.CANDIDATES)))]
    rankings = {"words": found}
    service = getattr(x.ctx, "search_service", None)
    if service is not None:
        try:
            near = [i for kind, i, _ in service.hits(text, ["trace"], [], [x.w.id], search.CANDIDATES,
                                                     after=dates.get("after"), before=dates.get("before"))
                    if kind == "trace"]
        except Exception as e:  # noqa: BLE001 - the service is down or slow: words alone
            search.log.warning("search: the service didn't answer for traces (%s); words alone", e)
            near = []
        if near:
            ok = {r[0] for r in c.execute(f"""SELECT e.id FROM run_events e JOIN agent_runs r ON r.id = e.run_id
                                              JOIN channels c ON c.id = r.channel_id
                                              WHERE e.id IN ({convert.marks(near)}) AND {' AND '.join(where)}""",
                                          (*near, *wargs))}
            rankings["meaning"] = [i for i in near if i in ok]
    score = search.fuse(rankings, search.SEARCH_WEIGHTS)
    ranked = sorted(score, key=lambda i: -score[i])
    page = ranked[start:n]
    rows = {r["id"]: r for r in c.execute(f"""SELECT e.id, e.run_id, e.seq, e.at, e.kind, e.tool, e.text, r.member_id,
                                                     r.channel_id FROM run_events e JOIN agent_runs r ON r.id = e.run_id
                                              WHERE e.id IN ({convert.marks(page) or 'NULL'})""", page)}
    said = [w.lower() for w in re.findall(r"[A-Za-z0-9_-]+", text)]
    out = ts.SearchTracesResponse()
    for i in page:
        r = rows.get(i)
        if r is None:
            continue
        hit = out.hits.add(run=refs_pb2.RunRef(id=encode("run", r["run_id"])), seq=r["seq"],
                           agent=refs_pb2.MemberRef(id=encode("member", r["member_id"])), at=convert.stamp(r["at"]),
                           kind=KINDS.get(r["kind"], RE.KIND_SYSTEM), snippet=snippet(r["text"], said))
        if r["channel_id"]:
            hit.channel.id = encode("channel", r["channel_id"])
        if r["tool"]:
            hit.tool = r["tool"]
    if n < len(ranked):
        out.page.next = str(n)
    return out


# ---------------------------------------------------------------- keeping them


def read_posted(conn) -> int:
    """Once, at the first start that has it: the channel each create_post's result says its post went in
    (run_events.channel_id), for those sent before core read it (AppendRunEvents): their runs drawn again, their turns
    by the update's trigger, their summaries here. One whose words were pruned can't be read, and keeps its turns where
    they were. How many."""
    if conn.execute("INSERT INTO core_moves_done (move, at) VALUES ('read_posted', ?) ON CONFLICT DO NOTHING",
                    (time.time(),)).rowcount == 0:
        return 0
    found = [(n, r["id"], r["run_id"]) for r in conn.execute(
        """SELECT id, run_id, tool, text FROM run_events WHERE kind = 'tool_result' AND channel_id IS NULL AND error = 0
           AND text IS NOT NULL AND tool LIKE '%create_post'""") if (n := model.channel_posted(r["tool"], r["text"]))]
    if found:
        conn.execute("""UPDATE run_events e SET channel_id = f.channel FROM unnest(CAST(? AS bigint[]), CAST(? AS bigint[]))
                        AS f(channel, id) WHERE e.id = f.id""", ([f[0] for f in found], [f[1] for f in found]))
        runs = sorted({f[2] for f in found})
        conn.execute(f"DELETE FROM run_summaries WHERE run_id IN ({convert.marks(runs)})", runs)
    return len(found)


PRUNE_BATCH = 1000          # events whose words go in one transaction (a backfill's first prune is big)
LOG_BATCH = 100             # runs whose logs go in one


def prune(conn, collect_garbage=None, now: float | None = None) -> tuple[int, int]:
    """Each workspace's finished runs past its trace_days (0: kept for good): their events' words (text) and their
    logs taken away, a batch to a transaction, the words' index and the search service following by trigger; the
    logs' bytes to `collect_garbage` (app.py's: gone from storage unless something else has them). Their shape and
    summaries stay. Returns (events, logs)."""
    now = core_db.now() if now is None else now
    old = """SELECT r.id FROM agent_runs r JOIN channels k ON k.id = r.channel_id JOIN workspaces w ON w.id = k.workspace_id
             WHERE w.trace_days > 0 AND r.status NOT IN ('running', 'cancelling')
               AND COALESCE(r.finished_at, r.started_at) < ? - w.trace_days * 86400.0"""
    events = logs = 0
    while True:
        with core_db.transaction(conn):
            n = conn.execute(f"""UPDATE run_events SET text = NULL WHERE id IN (
                                     SELECT e.id FROM run_events e WHERE e.text IS NOT NULL AND e.run_id IN ({old})
                                     LIMIT ?)""", (now, PRUNE_BATCH)).rowcount
        events += n
        if n < PRUNE_BATCH:
            break
    # their turns as kept with words (run_turns): a change to their events drops them too, and this catches one a
    # GetTrace wrote from words it read just before they went
    conn.execute(f"DELETE FROM run_turns WHERE words = 1 AND run_id IN ({old})", (now,))
    while True:
        with core_db.transaction(conn):
            gone = [r[0] for r in conn.execute(f"""DELETE FROM run_logs WHERE run_id IN (
                                                       SELECT g.run_id FROM run_logs g WHERE g.run_id IN ({old}) LIMIT ?)
                                                   RETURNING blob""", (now, LOG_BATCH))]
        logs += len(gone)
        if gone and collect_garbage is not None:
            collect_garbage(conn, sorted(set(gone)))
        if len(gone) < LOG_BATCH:
            break
    return events, logs


def collect_logs(conn, collect_garbage) -> int:
    """The bytes of deleted posts' runs' logs (board.forget_runs queued them) to `collect_garbage`, which drops
    each from storage unless something else has it. How many."""
    gone = [r[0] for r in conn.execute("SELECT blob FROM run_logs_gone ORDER BY at, blob LIMIT ?", (LOG_BATCH * 10,))]
    if gone and collect_garbage is not None:
        collect_garbage(conn, gone)
        conn.execute(f"DELETE FROM run_logs_gone WHERE blob IN ({convert.marks(gone)})", gone)
    return len(gone)


IMPLS = {f"TraceService.{fn.__name__}": fn
         for fn in (ListRunEvents, AppendRunEvents, AttachRunLog, GetTrace, ListTraces, SearchTraces)}
