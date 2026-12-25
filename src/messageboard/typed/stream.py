"""The stream's frames (docs/dev/stream.md, protocol 2) as stream.proto's Frame (TYPES-6; the wire from TYPES-12).

Every frame on the stream is a Frame in protobuf's standard JSON: `loads` reads one, `dumps` writes one, and `check`
holds it to the .proto's rules. Inside core, the relays (stream.py, terminals.py, panes.py) still check a frame as a
dict of its fields: `frame_dict` gives that dict from a Frame, and `frame_pb` makes the Frame from it, so every frame
core sends is made through the classes. proto/fixtures/stream/ holds each kind both ways; the node's tests read it too.

- **hello and welcome** are a node's or an app's, two messages each: as a dict, an app's hello says `kind: "app"`, an
  app's welcome names its `app`.
- **Lists stay open:** a kind or an op this side doesn't know is None (skipped), never an error.
- **Ids** are their messages (`term_7` a TerminalId, a command's 412 the JobId `job_412`), times Timestamps (a
  command's `created_at`, a driver's `until`) and Durations (welcome's `ping`, `pane_resume`, `term_resume`, in
  seconds as a dict), a terminal's and a page's bytes `bytes` (base64 in both).
- **A command's params** are its kind's message (jobs.proto's JobParams). Core keeps a job's params in its rows as
  before, and typed/jobparams.py maps them to the message and back; a command core sends has both halves of each
  reference in them (`command_frame`).
- **Bodies are JSON text:** a call's and a reply's body is another API's own JSON, which the stream only carries, so
  it's a string kept byte for byte (as node_socket.proto's bodies are), never a Value whose writers turn 3 into 3.0.
- **What stays free-form:** a call's query, a board, a pane input's fields, an extension's target. Their whole
  numbers come back as ints (typed/jsonout.py).
- **An event frame** is made from its EventOut (`event_frame`, through typed/events.py), one way: an Event holds ids
  where EventOut holds whole objects.
- **A pane's content** is panes.proto's PaneContent (blocks.proto's blocks, or a board), its changes PaneEdits
  (`edit`)."""

from __future__ import annotations

import base64
import binascii
import json
import logging
import math
import re
from datetime import datetime, timedelta, timezone

import protovalidate
from google.protobuf import duration_pb2, json_format, struct_pb2, timestamp_pb2

from pointman.v1 import blocks_pb2, jobs_pb2, refs_pb2, panes_pb2, signed_pb2, terminals_pb2
from pointman.v1 import stream_pb2 as S

from . import jobparams
from .jsonout import as_json, ints

log = logging.getLogger(__name__)
Frame = S.Frame
TermCtl, PaneCtl, Pane = S.TermCtlFrame, S.PaneCtlFrame, S.PaneFrame
FORMATS = {"blocks": panes_pb2.PANE_FORMAT_BLOCKS, "board": panes_pb2.PANE_FORMAT_BOARD,
           "page": panes_pb2.PANE_FORMAT_PAGE, "video": panes_pb2.PANE_FORMAT_VIDEO,
           "call": panes_pb2.PANE_FORMAT_CALL}
FORMAT_WORDS = {v: k for k, v in FORMATS.items()}
MODES = {"read": terminals_pb2.Terminal.DRIVER_MODE_READ, "type": terminals_pb2.Terminal.DRIVER_MODE_TYPE}
MODE_WORDS = {v: k for k, v in MODES.items()}
CONTEXT_IDS = {"channel": refs_pb2.ChannelRef, "post": refs_pb2.PostRef, "file": refs_pb2.FileRef}


class Bad(Exception):
    """A field of the wrong type: the frame isn't one of these."""


# ---------------------------------------------------------------- small parts, both ways


def _str(v, what: str) -> str:
    if not isinstance(v, str):
        raise Bad(f"{what}: text")
    return v


def _int(v, what: str) -> int:
    if type(v) is not int:
        raise Bad(f"{what}: a whole number")
    return v


def _bool(v, what: str) -> bool:
    if not isinstance(v, bool):
        raise Bad(f"{what}: true or false")
    return v


def _number(v, what: str) -> float:
    if type(v) not in (int, float) or not math.isfinite(v):
        raise Bad(f"{what}: a number")
    return v




def _list(v, what: str) -> list:
    """A list, or none (left out, null): never a string's characters."""
    if v is None:
        return []
    if not isinstance(v, list):
        raise Bad(f"{what}: a list")
    return v


def _struct(v, what: str) -> struct_pb2.Struct:
    if not isinstance(v, dict):
        raise Bad(f"{what}: an object")
    out = struct_pb2.Struct()
    out.update(v)
    return out


def _json_text(v) -> str:
    """A body as JSON text (node_socket.proto's rule for what's only passed on): compact, as the node's serde_json
    writes it, so the two sides agree on a body read from today's frame. The node's own bodies are its bytes as sent."""
    return json.dumps(v, ensure_ascii=False, separators=(",", ":"))





def _seconds(v, what: str) -> duration_pb2.Duration:
    v = _number(v, what)
    whole = math.floor(v)
    return duration_pb2.Duration(seconds=whole, nanos=round((v - whole) * 1e9))


def _seconds_out(d: duration_pb2.Duration) -> int | float:
    v = d.seconds + d.nanos / 1e9
    return int(v) if d.nanos == 0 else v


def _time(v, what: str) -> timestamp_pb2.Timestamp:
    """Unix seconds (a float from the database, or whole seconds) as a Timestamp, to the nanosecond: a double this
    size is 238 ns apart, so the way back is the same double."""
    v = _number(v, what)
    whole = math.floor(v)
    nanos = round((v - whole) * 1e9)
    if nanos == 1_000_000_000:
        whole, nanos = whole + 1, 0
    return timestamp_pb2.Timestamp(seconds=whole, nanos=nanos)


def _iso(v, what: str) -> timestamp_pb2.Timestamp:
    """A time as /v1 writes them (2026-10-24T05:02:00.123Z) as a Timestamp."""
    out = timestamp_pb2.Timestamp()
    try:
        out.FromJsonString(_str(v, what))
    except ValueError as e:
        raise Bad(f"{what}: a time") from e
    return out


def _iso_out(t: timestamp_pb2.Timestamp) -> str:
    """As /v1 writes a time (panes.iso): to the millisecond, in UTC."""
    at = datetime.fromtimestamp(t.seconds, timezone.utc) + timedelta(microseconds=t.nanos // 1000)
    return at.isoformat(timespec="milliseconds").replace("+00:00", "Z")


def _bytes(v, what: str) -> bytes:
    try:
        return base64.b64decode(_str(v, what), validate=True)
    except (binascii.Error, ValueError) as e:
        raise Bad(f"{what}: base64") from e


def _b64(b: bytes) -> str:
    return base64.b64encode(b).decode()


def _numbered(v, prefix: str, what: str) -> str:
    """Today's number as its id, `<prefix>_<n>` (a command's job)."""
    return f"{prefix}_{_int(v, what)}"


def _number_of(id_: str, prefix: str) -> int:
    return int(id_.removeprefix(f"{prefix}_"))


ID_SHAPED = re.compile(r"^[a-z]+_[0-9]+$")     # an id's shape, which a name never has (refs.toml's rule)


def _ref(cls, v, what: str):
    """Today's one word for a named kind as its Ref (jobparams.py's rule): id-shaped text is its id, other text its name
    (a handle, a machine, a device's short name), with no leading @ or #."""
    v = _str(v, what)
    return cls(id=v) if ID_SHAPED.match(v) else cls(name=v.lstrip("@#"))


def _handle(v, what: str) -> refs_pb2.MemberRef:
    return _ref(refs_pb2.MemberRef, v, what)


def _word(r) -> str:
    """A named kind's Ref as today's one word: its name, else its id."""
    return r.name or r.id


def _direct(v) -> S.DirectPath:
    if not isinstance(v, dict):
        raise Bad("direct: an object")
    out = S.DirectPath()
    if v.get("port") is not None:
        out.port = _int(v["port"], "direct.port")
    out.addrs.extend(_str(a, "direct.addrs") for a in _list(v.get("addrs"), "addrs"))
    for k in ("iroh", "relay"):
        if v.get(k) is not None:
            setattr(out, k, _str(v[k], f"direct.{k}"))
    return out


def _direct_out(d: S.DirectPath) -> dict:
    """As terminals._direct passes it on: the listener as port and addrs, or neither; addresses without a port as they
    came, which the relays refuse."""
    out: dict = {"port": d.port, "addrs": list(d.addrs)} if d.HasField("port") else {"addrs": list(d.addrs)} if d.addrs \
        else {}
    for k in ("iroh", "relay"):
        if d.HasField(k):
            out[k] = getattr(d, k)
    return out


# ---------------------------------------------------------------- the way in


def frame_pb(d) -> Frame | None:
    """One of today's frames as a Frame; None for a kind or an op this side doesn't know, or one that isn't one (a
    field of the wrong type). An event frame is made from its EventOut instead (event_frame)."""
    if not isinstance(d, dict) or not isinstance(d.get("t"), str):
        return None
    try:
        return _IN[d["t"]](d) if d["t"] in _IN else None
    except (Bad, KeyError, TypeError, ValueError, AttributeError, json_format.ParseError):
        return None


def _offer(d: dict) -> S.NodeOffer:
    out = S.NodeOffer(kinds=[_str(k, "kinds") for k in _list(d.get("kinds"), "kinds")])
    for e in _list(d.get("extensions"), "extensions"):
        x = out.extensions.add(id=_str(e["id"], "extensions.id"))
        for k in ("version", "state"):
            if e.get(k) is not None:
                setattr(x, k, _str(e[k], f"extensions.{k}"))
        for t in _list(e.get("today"), "today"):
            x.today.add(id=_str(t["id"], "today.id"), title=_str(t["title"], "today.title"),
                        pane=_str(t["pane"], "today.pane"), target=_struct(t.get("target", {}), "today.target"))
    for c in _list(d.get("harnesses"), "harnesses"):
        out.harnesses.add(id=_str(c["id"], "harnesses.id"), version=_str(c.get("version") or "", "harnesses.version"),
                        how=_str(c.get("how") or "", "harnesses.how"))
    # its node.toml, its version and its keep-awake status (MB-782): the messages' standard JSON in the dict
    for k in ("settings", "awake"):
        if d.get(k) is not None:
            json_format.ParseDict(d[k], getattr(out, k))
    if d.get("settings_version") is not None:
        out.settings_version = _str(d["settings_version"], "settings_version")
    return out


def _hello(d: dict) -> Frame:
    if d.get("kind") == "app":
        h = S.AppHelloFrame(protocol=_int(d["protocol"], "protocol"), app=_str(d.get("app") or "", "app"),
                            version=_str(d.get("version") or "", "version"))
        if d.get("after") is not None:
            h.after.id = _str(d["after"], "after")
        return Frame(app_hello=h)
    h = S.NodeHelloFrame(protocol=_int(d["protocol"], "protocol"), node=_str(d.get("node") or "", "node"),
                         version=_str(d.get("version") or "", "version"), offer=_offer(d))
    if d.get("machine") is not None:
        h.machine.name = _str(d["machine"], "machine")
    for call in d.get("calls") or []:   # the calls it hosts now (VOICE-16)
        h.calls.add(id=_str(call, "calls"))
    for job in d.get("run_steps") or []:    # the run steps it holds now (FLOW-37)
        h.run_steps.add(id=_str(job, "run_steps"))
    return Frame(node_hello=h)


def _welcome(d: dict) -> Frame:
    if "app" in d:
        return Frame(app_welcome=S.AppWelcomeFrame(
            protocol=_int(d["protocol"], "protocol"), core=_str(d["core"], "core"), app=_str(d["app"], "app"),
            cursor=refs_pb2.EventRef(id=_str(d["cursor"], "cursor")), ping=_seconds(d["ping"], "ping"),
            keeps_shells=_bool(d.get("keeps_shells", False), "keeps_shells")))
    w = S.NodeWelcomeFrame(protocol=_int(d["protocol"], "protocol"), core=_str(d["core"], "core"),
                           node=_str(d["node"], "node"), ping=_seconds(d["ping"], "ping"))
    for k in ("pane_resume", "term_resume"):
        if d.get(k) is not None:
            getattr(w, k).CopyFrom(_seconds(d[k], k))
    if d.get("machine") is not None:    # {id, name}, as core fills it
        w.machine.id, w.machine.name = _str(d["machine"]["id"], "machine"), _str(d["machine"]["name"], "machine")
    return Frame(node_welcome=w)


def _call(d: dict) -> Frame:
    c = S.CallFrame(id=_int(d["id"], "id"), method=_str(d.get("method") or "GET", "method"),
                    path=_str(d["path"], "path"),
                    headers={_str(k, "headers"): _str(v, "headers") for k, v in (d.get("headers") or {}).items()})
    if d.get("query") is not None:
        c.query.CopyFrom(_struct(d["query"], "query"))
    if d.get("body") is not None:
        c.body = _json_text(d["body"])
    return Frame(call=c)


def _reply(d: dict) -> Frame:
    r = S.ReplyFrame(id=_int(d["id"], "id"), status=_int(d["status"], "status"))
    if d.get("body") is not None:
        r.body = _json_text(d["body"])
    return Frame(reply=r)


def _command(d: dict) -> Frame:
    kind, params = _str(d["kind"], "kind"), d.get("params") or {}
    if not isinstance(params, dict):
        raise Bad("params: an object")
    c = S.CommandFrame(id=_numbered(d["id"], "job", "id"), kind=kind,
                       params=jobparams.params_pb(kind, params))
    if d.get("machine") is not None:
        c.machine.name = _str(d["machine"], "machine")
    if d.get("created_at") is not None:
        c.created_at.CopyFrom(_time(d["created_at"], "created_at"))
    if d.get("created_by") is not None:
        c.created_by.CopyFrom(_handle(d["created_by"], "created_by"))
    return Frame(command=c)


def _job_ended(d: dict) -> Frame:
    kind, status = _str(d["kind"], "kind"), _str(d["status"], "status")
    if status not in ("done", "failed", "cancelled"):
        raise Bad("status: done, failed or cancelled")
    e = S.JobEndedFrame(job=refs_pb2.JobRef(id=_numbered(d["id"], "job", "id")), kind=kind,
                        state=jobs_pb2.Job.State.Value(f"STATE_{status.upper()}"))
    if d.get("message") is not None:
        e.message = _str(d["message"], "message")
    if d.get("result") is not None:
        if not isinstance(d["result"], dict):
            raise Bad("result: an object")
        if (result := jobparams.result_pb(kind, d["result"])) is not None:
            e.result.CopyFrom(result)
    return Frame(job_ended=e)


def _job_ended_out(e: S.JobEndedFrame) -> dict:
    # as stream.py's push_ended writes it: message and result null when there's none
    return {"t": "job_ended", "id": _number_of(e.job.id, "job"), "kind": e.kind,
            "status": jobs_pb2.Job.State.Name(e.state).removeprefix("STATE_").lower(),
            "message": e.message if e.HasField("message") else None,
            "result": jobparams.result_dict(e.result) if e.HasField("result") else None}


def command_frame(c, workspace_id: int | None, d: dict) -> Frame:
    """A job for a node as its Frame, from today's command (server/stream.py's): each reference in its params with both
    halves (refs.fill, TYPES-20), since the node finds an agent by its handle and a machine by its name, so it reads
    `name`. A reference nothing has keeps the half it came with. Core fills it as itself, for no reader (p None).
    Never raises: it runs in the stream's job loop, where an exception would stop every job after it; a fill that
    fails is logged, and the frame goes with the halves the job has."""
    from types import SimpleNamespace

    from . import refs
    f = _command(d)
    try:
        refs.fill(f.command.params, SimpleNamespace(c=c, w=SimpleNamespace(id=workspace_id) if workspace_id else None,
                                                    p=None))
    except Exception:  # noqa: BLE001 - the job still goes: the node reads the half it was stored with
        log.exception("stream: job %s's params couldn't be filled; sent as stored", d.get("id"))
        f = _command(d)
    return f


def _term_ctl(d: dict) -> Frame | None:
    op = d.get("op")
    out = TermCtl()
    if d.get("id") is not None:
        out.terminal.id = _str(d["id"], "id")
    if op == "resize":
        out.resize.SetInParent()
        out.resize.cols, out.resize.rows = _int(d["cols"], "cols"), _int(d["rows"], "rows")
    elif op == "keys":
        out.keys.on = _bool(d["on"], "on")
    elif op == "close":
        out.close.reason = _str(d.get("reason") or "", "reason")
    elif op == "reattach":
        out.reattach.SetInParent()
    elif op == "opened":
        out.opened.SetInParent()
        for k in ("cols", "rows"):
            if d.get(k) is not None:
                setattr(out.opened, k, _int(d[k], k))
        if d.get("direct") is not None:
            out.opened.direct.CopyFrom(_direct(d["direct"]))
    elif op == "closed":
        out.closed.reason = _str(d.get("reason") or "", "reason")
        for k in ("bytes_up", "bytes_down"):
            if d.get(k) is not None:
                setattr(out.closed, k, _int(d[k], k))
    elif op == "direct":
        out.direct.SetInParent()
        if d.get("on") is not None:
            out.direct.on = _bool(d["on"], "on")
        if d.get("direct") is not None:
            out.direct.direct.CopyFrom(_direct(d["direct"]))
    elif op == "driver":
        out.driver.SetInParent()
        if d.get("handle") is not None:
            out.driver.agent.CopyFrom(_handle(d["handle"], "handle"))
            out.driver.until.CopyFrom(timestamp_pb2.Timestamp(seconds=_int(d["until"], "until")))
            out.driver.mode = MODES[d["mode"]]
    elif op == "resumed":
        out.resumed.epoch = _int(d["epoch"], "epoch")
        if d.get("screen") is not None:
            out.resumed.screen = _bool(d["screen"], "screen")
    elif op == "resume":
        out.resume.SetInParent()
        for c in _list(d.get("terminals"), "terminals"):
            try:                          # one that isn't a claim is passed over, as core passes it over
                claim = TermCtl.Resume.Claim(terminal=refs_pb2.TerminalRef(id=_str(c["id"], "terminals.id")),
                                             epoch=_int(c["epoch"], "terminals.epoch"))
            except (Bad, KeyError, TypeError, ValueError, AttributeError):
                continue
            out.resume.terminals.append(claim)
    elif op == "away":
        out.away.SetInParent()
    else:
        return None
    return Frame(term_ctl=out)


def _pane(d: dict) -> Frame | None:
    op = d.get("op")
    out = Pane(pane=refs_pb2.PaneRef(id=_str(d["id"], "id")), seq=_int(d["seq"], "seq"))
    if op == "set":
        out.set.SetInParent()
        if "board" in d:
            out.set.board.CopyFrom(_struct(d["board"], "board"))
        else:
            if not isinstance(d.get("blocks"), list):
                raise Bad("blocks: a list")
            if not all(isinstance(b, dict) for b in d["blocks"]):
                raise Bad("blocks: blocks.proto's, each an object")
            out.set.blocks.extend(json_format.ParseDict(b, blocks_pb2.Block()) for b in d["blocks"])
    elif op == "edit":
        out.edit.edits.extend(json_format.ParseDict(e, panes_pb2.PaneEdit()) for e in _list(d.get("edits"), "edits"))
    elif op == "input":
        event = d["event"]
        if not isinstance(event, dict):
            raise Bad("event: an object")
        out.input.kind = _str(event.get("kind"), "event.kind")
        out.input.fields.CopyFrom(_struct({k: v for k, v in event.items() if k != "kind"}, "event"))
    elif op == "refused":
        out.refused.input, out.refused.reason = _int(d["input"], "input"), _str(d.get("reason") or "", "reason")
    elif op == "file":
        out.file.SetInParent()
        f = out.file
        f.req, f.path, f.status = _int(d["req"], "req"), _str(d["path"], "path"), _int(d["status"], "status")
        f.content_type, f.data = _str(d["type"], "type"), _bytes(d["data"], "data")
        f.part, f.more = _int(d.get("part", 0), "part"), not _bool(d.get("last", True), "last")
    elif op == "message":
        out.message.SetInParent()
        out.message.data.CopyFrom(json_format.ParseDict(d.get("data"), struct_pb2.Value()))
    else:
        return None
    return Frame(pane=out)


def _audio(v: dict) -> S.PaneCtlFrame.Opened.Audio:
    return PaneCtl.Opened.Audio(codec=_str(v["codec"], "codec"), rate=_int(v["rate"], "rate"),
                                channels=_int(v["channels"], "channels"))


def _pane_ctl(d: dict) -> Frame | None:
    op = d.get("op")
    out = PaneCtl()
    if d.get("id") is not None:
        out.pane.id = _str(d["id"], "id")
    if op == "opened":
        o = out.opened
        o.format, o.title = FORMATS[d["format"]], _str(d.get("title") or "", "title")
        if d.get("path") is not None:
            o.path = _str(d["path"], "path")
        if d.get("video") is not None:
            v = d["video"]
            o.video.SetInParent()
            o.video.codec, o.video.width, o.video.height = (_str(v["codec"], "codec"), _int(v["width"], "width"),
                                                            _int(v["height"], "height"))
            o.video.fps = _number(v["fps"], "fps")
            if v.get("audio") is not None:
                o.video.audio.CopyFrom(_audio(v["audio"]))
        if d.get("call") is not None:
            o.call.down.CopyFrom(_audio(d["call"]["down"]))
            o.call.up.CopyFrom(_audio(d["call"]["up"]))
        if d.get("direct") is not None:
            o.direct.CopyFrom(_direct(d["direct"]))
        if d.get("control") is not None:      # a pane people may control (EXT-156)
            o.control = _bool(d["control"], "control")
    elif op == "title":
        out.title.title = _str(d.get("title") or "", "title")
    elif op == "context":
        out.context.SetInParent()
        c, ctx = d.get("context") or {}, out.context.context
        ctx.SetInParent()
        for k, cls in CONTEXT_IDS.items():
            if c.get(k) is not None:
                getattr(ctx, k).CopyFrom(cls(id=_str(c[k], f"context.{k}")))
        if c.get("item") is not None:
            ctx.item.CopyFrom(_ref(refs_pb2.ItemRef, c["item"], "context.item"))
        if c.get("agent") is not None:
            ctx.agent.CopyFrom(_handle(c["agent"], "context.agent"))
        if c.get("path") is not None:
            ctx.path = _str(c["path"], "context.path")
        for k in ("line", "end"):
            if c.get(k) is not None:
                setattr(ctx, k, _int(c[k], f"context.{k}"))
    elif op == "resend":
        out.resend.SetInParent()
    elif op == "get":
        out.get.path, out.get.req = _str(d["path"], "path"), _int(d["req"], "req")
    elif op == "close":
        out.close.reason = _str(d.get("reason") or "", "reason")
    elif op == "closed":
        out.closed.reason = _str(d.get("reason") or "", "reason")
        for k in ("bytes_down", "bytes_up"):
            if d.get(k) is not None:
                setattr(out.closed, k, _int(d[k], k))
        if d.get("as_of") is not None:
            out.closed.as_of.CopyFrom(_iso(d["as_of"], "as_of"))
    elif op == "direct":
        out.direct.SetInParent()
        if d.get("on") is not None:
            out.direct.on = _bool(d["on"], "on")
        if d.get("direct") is not None:
            out.direct.direct.CopyFrom(_direct(d["direct"]))
    elif op == "controlled":
        out.controlled.SetInParent()
        if d.get("until") is not None:
            out.controlled.until.CopyFrom(timestamp_pb2.Timestamp(seconds=_int(d["until"], "until")))
        if d.get("by") is not None:
            out.controlled.by.person.CopyFrom(_handle(d["by"]["person"], "by.person"))
            out.controlled.by.device.CopyFrom(_ref(refs_pb2.DeviceRef, d["by"]["device"], "by.device"))
        if d.get("reason"):
            out.controlled.reason = _str(d["reason"], "reason")
    elif op == "control":
        out.control.SetInParent()
        if d.get("signed") is not None:
            s = d["signed"]
            out.control.signed.CopyFrom(signed_pb2.Signed(device=_str(s["device"], "signed.device"),
                                                          payload=_str(s["payload"], "signed.payload"),
                                                          signature=_str(s["signature"], "signed.signature")))
    elif op == "resume":
        out.resume.SetInParent()
        for c in _list(d.get("panes"), "panes"):
            try:                          # one that isn't a claim is passed over, as core passes it over
                claim = PaneCtl.Resume.Claim(pane=refs_pb2.PaneRef(id=_str(c["id"], "panes.id")),
                                             target=_struct(c.get("target") or {}, "panes.target"),
                                             person=_handle(c["person"], "panes.person"))
                if c.get("call"):   # a call's pane (VOICE-16): its call, in place of an extension and its pane
                    claim.call.id = _str(c["call"], "panes.call")
                else:
                    claim.extension.id = _str(c["extension"], "panes.extension")
                    claim.open = _str(c["open"], "panes.open")
                if c.get("up") is not None:
                    claim.up = _int(c["up"], "panes.up")
            except (Bad, KeyError, TypeError, ValueError, AttributeError):
                continue
            out.resume.panes.append(claim)
    else:
        return None
    return Frame(pane_ctl=out)


Relay = S.CallRelayFrame
RELAY_OPS = ("join", "joined", "say", "interrupt", "leave", "text", "tool", "turn", "left", "hello", "ack", "look",
             "looked")


def _shown(v) -> S.CallRelayFrame.Shown:
    if not isinstance(v, dict):
        raise Bad("shown: an object")
    out = S.CallRelayFrame.Shown(caption=_str(v["caption"], "shown.caption"))
    if v.get("jpeg") is not None:
        out.jpeg = _bytes(v["jpeg"], "shown.jpeg")
    return out


def _shown_out(m: S.CallRelayFrame.Shown) -> dict:
    return {"caption": m.caption, **({"jpeg": _b64(m.jpeg)} if m.HasField("jpeg") else {})}


def _call_relay(d: dict) -> Frame | None:
    """An agent's live session in a call hosted on another machine (VOICE-23, docs/dev/calls.md): today's
    {t: call_relay, call, agent, n, op, …its fields flat}; a secret as base64 (VOICE-28); what's shown as
    [{caption, jpeg}], each JPEG as base64 (VOICE-30)."""
    op = d.get("op")
    if op not in RELAY_OPS:
        return None
    out = Relay(call=refs_pb2.CallRef(id=_str(d["call"], "call")), agent=_handle(d["agent"], "agent"))
    if d.get("n"):
        out.n = _int(d["n"], "n")
    getattr(out, op).SetInParent()
    if op == "join":
        for k in ("instructions", "effort"):
            if d.get(k) is not None:
                setattr(out.join, k, _str(d[k], k))
        if d.get("direct") is not None:
            out.join.direct.CopyFrom(_direct(d["direct"]))
        if d.get("secret") is not None:
            out.join.secret = _bytes(d["secret"], "secret")
    elif op == "hello":
        out.hello.secret = _bytes(d["secret"], "secret")
    elif op == "ack":
        out.ack.n = _int(d["acked"], "acked")
    elif op == "joined":
        out.joined.live.id = _str(d["live"], "live")
        if d.get("voice") is not None:
            out.joined.voice = _str(d["voice"], "voice")
        if d.get("voice_speed") is not None:
            out.joined.voice_speed = _number(d["voice_speed"], "voice_speed")
    elif op == "say":
        out.say.text = _str(d["text"], "text")
        out.say.shown.extend(_shown(v) for v in _list(d.get("shown"), "shown"))
    elif op == "look":
        out.look.id = _int(d["id"], "id")
        if d.get("share") is not None:
            out.look.share.id = _str(d["share"], "share")
        if d.get("region") is not None:
            r = d["region"]
            if not isinstance(r, dict):
                raise Bad("region: an object")
            for k in ("x", "y", "w", "h"):
                setattr(out.look.region, k, _number(r[k], f"region.{k}"))
    elif op == "looked":
        out.looked.id = _int(d["id"], "id")
        out.looked.shown.extend(_shown(v) for v in _list(d.get("shown"), "shown"))
        if d.get("error") is not None:
            out.looked.error = _str(d["error"], "error")
    elif op in ("text", "tool", "turn", "left"):
        m = getattr(out, op)
        m.seq = _int(d["seq"], "seq")
        if op in ("text", "turn"):
            m.text = _str(d.get("text") or "", "text")
        if op == "turn":
            m.interrupted = _bool(d.get("interrupted", False), "interrupted")
        if op == "tool":
            m.name, m.state = _str(d["name"], "name"), _str(d["state"], "state")
            m.id, m.text = _str(d.get("id") or "", "id"), _str(d.get("text") or "", "text")
        if op == "left":
            m.reason = _str(d["reason"], "reason")
            if d.get("error") is not None:
                m.error = _str(d["error"], "error")
    return Frame(call_relay=out)


def _draft(d: dict) -> Frame:
    out = S.DraftFrame(run=refs_pb2.RunRef(id=_str(d["run"], "run")), call=_str(d["call"], "call"))
    if d.get("channel") is not None:
        out.channel.id = _str(d["channel"], "channel")
    if d.get("in_thread") is not None:
        out.in_thread.id = _str(d["in_thread"], "in_thread")
    if (by := d.get("author")) is not None:
        out.author.id, out.author.name = _str(by["id"], "author.id"), _str(by["handle"], "author.handle")
    if d["op"] == "words":
        out.words.SetInParent()
        for part in _list(d.get("parts"), "parts"):
            [(kind, v)] = part.items()
            if kind not in ("text", "other"):
                raise Bad("parts: text or other")
            setattr(out.words.parts.add(), kind, _str(v, f"parts.{kind}"))
    elif d["op"] == "end":
        out.end.SetInParent()
        if d.get("post") is not None:
            out.end.post.id = _str(d["post"], "post")
    else:
        raise Bad("op: words or end")
    return Frame(draft=out)


_IN = {
    "hello": _hello,
    "welcome": _welcome,
    "call": _call,
    "reply": _reply,
    "command": _command,
    "cancel": lambda d: Frame(cancel=S.CancelFrame(job=refs_pb2.JobRef(id=_numbered(d["id"], "job", "id")))),
    "update": lambda d: Frame(update=S.UpdateFrame(offer=_offer(d))),
    "error": lambda d: Frame(error=S.ErrorFrame(message=_str(d["error"], "error"))),
    "config": lambda d: Frame(config=S.ConfigFrame(version=_int(d["version"], "version"))),
    "themes": lambda d: Frame(themes=S.ThemesFrame(version=_int(d["version"], "version"))),
    "vault": lambda d: Frame(vault=S.VaultFrame(version=_int(d["version"], "version"))),
    "notes": lambda d: Frame(notes=S.NotesFrame()),
    "syncs": lambda d: Frame(syncs=S.SyncsFrame()),
    "job_ended": _job_ended,
    "gap": lambda d: Frame(gap=S.GapFrame(cursor=refs_pb2.EventRef(id=_str(d["cursor"], "cursor")))),
    "term": lambda d: Frame(term=S.TermFrame(terminal=refs_pb2.TerminalRef(id=_str(d["id"], "id")),
                                             seq=_int(d["seq"], "seq"), data=_bytes(d["data"], "data"))),
    "term_ctl": _term_ctl,
    "pane": _pane,
    "pane_ctl": _pane_ctl,
    "panes_held": lambda d: Frame(panes_held=S.PanesHeldFrame(
        ids=[refs_pb2.PaneRef(id=_str(i, "ids")) for i in _list(d.get("ids"), "ids")])),
    "traces_held": lambda d: Frame(traces_held=S.TracesHeldFrame(
        runs=[refs_pb2.RunRef(id=_str(i, "runs")) for i in _list(d.get("runs"), "runs")],
        channels=[refs_pb2.ChannelRef(id=_str(i, "channels")) for i in _list(d.get("channels"), "channels")])),
    "call_relay": _call_relay,
    "draft": _draft,
    "drafts_held": lambda d: Frame(drafts_held=S.DraftsHeldFrame(
        channels=[refs_pb2.ChannelRef(id=_str(i, "channels")) for i in _list(d.get("channels"), "channels")],
        threads=[refs_pb2.PostRef(id=_str(i, "threads")) for i in _list(d.get("threads"), "threads")])),
}


def event_frame(x, out) -> Frame | None:
    """An event for an app, from its EventOut (typed/events.py: `x` has the connection, the reader and ctx), with
    the summaries of what it names; None for a kind the .proto has no payload for."""
    from . import convert, events, refs

    event = events.event_pb(x, out)
    if event is None:
        return None
    refs.fill(event, x)   # both halves of what it names, as ListEvents answers them (its reader's, member_seen)
    return Frame(event=S.EventFrame(event=event, linked=convert.linked(x, event)))


# ---------------------------------------------------------------- the way out


def frame_dict(f: Frame) -> dict | None:
    """A Frame as today's frame, its fields as today's senders write them; None for a kind this side doesn't know,
    for an event (one way: see event_frame), and for one it can't write so (a value of a later build's, read as unset).
    Never raises: it runs in the stream's receive loop, where an exception would drop the whole stream."""
    kind = f.WhichOneof("kind")
    try:
        return _OUT[kind](getattr(f, kind)) if kind in _OUT else None
    except (KeyError, ValueError, TypeError, AttributeError):
        return None


def _offer_out(o: S.NodeOffer) -> dict:
    exts = []
    for e in o.extensions:
        x = {"id": e.id, "version": e.version, "state": e.state}
        if e.today:
            x["today"] = [{"id": t.id, "title": t.title, "pane": t.pane, "target": as_json(t.target)} for t in e.today]
        exts.append(x)
    out = {"kinds": list(o.kinds), "extensions": exts,
           "harnesses": [{"id": c.id, "version": c.version, "how": c.how} for c in o.harnesses]}
    # only those it sent: an update without them (a node from before MB-782) leaves core's as they were
    for k in ("settings", "awake"):
        if o.HasField(k):
            out[k] = json_format.MessageToDict(getattr(o, k))
    if o.HasField("settings_version"):
        out["settings_version"] = o.settings_version
    return out


def _node_hello(h: S.NodeHelloFrame) -> dict:
    out = {"t": "hello", "protocol": h.protocol, "node": h.node}
    if h.HasField("machine"):
        out["machine"] = h.machine.name
    if h.calls:
        out["calls"] = [c.id for c in h.calls]
    if h.run_steps:
        out["run_steps"] = [j.id for j in h.run_steps]
    return {**out, "version": h.version, **_offer_out(h.offer)}


def _app_hello(h: S.AppHelloFrame) -> dict:
    out = {"t": "hello", "protocol": h.protocol, "kind": "app", "app": h.app, "version": h.version}
    if h.HasField("after"):
        out["after"] = h.after.id
    return out


def _node_welcome(w: S.NodeWelcomeFrame) -> dict:
    out = {"t": "welcome", "protocol": w.protocol, "core": w.core, "node": w.node, "ping": _seconds_out(w.ping)}
    for k in ("pane_resume", "term_resume"):
        if w.HasField(k):
            out[k] = _seconds_out(getattr(w, k))
    if w.HasField("machine"):
        out["machine"] = {"id": w.machine.id, "name": w.machine.name}
    return out


def _app_welcome(w: S.AppWelcomeFrame) -> dict:
    return {"t": "welcome", "protocol": w.protocol, "core": w.core, "app": w.app, "cursor": w.cursor.id,
            "ping": _seconds_out(w.ping), "keeps_shells": w.keeps_shells}


def _call_out(c: S.CallFrame) -> dict:
    # as the node's Call writes it: query and headers always, body null when there's none
    return {"t": "call", "id": c.id, "method": c.method, "path": c.path,
            "query": as_json(c.query) if c.HasField("query") else {}, "headers": dict(c.headers),
            "body": json.loads(c.body) if c.HasField("body") else None}


def _command_out(c: S.CommandFrame) -> dict:
    # as stream._command writes it: machine and created_by null when there's none
    return {"t": "command", "id": _number_of(c.id, "job"), "kind": c.kind, "params": jobparams.params_dict(c.params),
            "machine": c.machine.name if c.HasField("machine") else None,
            "created_at": c.created_at.seconds + c.created_at.nanos / 1e9 if c.HasField("created_at") else None,
            "created_by": _word(c.created_by) if c.HasField("created_by") else None}


def _term_ctl_out(f: S.TermCtlFrame) -> dict | None:
    op = f.WhichOneof("op")
    if op is None:
        return None
    out: dict = {"t": "term_ctl", "id": f.terminal.id} if f.HasField("terminal") else {"t": "term_ctl"}
    out["op"] = op
    x = getattr(f, op)
    if op == "resize":
        out.update(cols=x.cols, rows=x.rows)
    elif op == "keys":
        out["on"] = x.on
    elif op == "close":
        out["reason"] = x.reason
    elif op == "opened":
        for k in ("cols", "rows"):
            if getattr(x, k):
                out[k] = getattr(x, k)
        if x.HasField("direct"):
            out["direct"] = _direct_out(x.direct)
    elif op == "closed":
        out["reason"] = x.reason
        for k in ("bytes_up", "bytes_down"):
            if x.HasField(k):
                out[k] = getattr(x, k)
    elif op == "direct":
        if x.HasField("on"):
            out["on"] = x.on
        if x.HasField("direct"):
            out["direct"] = _direct_out(x.direct)
    elif op == "driver":
        if x.HasField("agent"):
            out.update(handle=_word(x.agent), until=x.until.seconds, mode=MODE_WORDS.get(x.mode))
        else:
            out.update(handle=None, until=None, mode=None)
    elif op == "resumed":
        out["epoch"] = x.epoch
        if x.HasField("screen"):
            out["screen"] = x.screen
    elif op == "resume":
        out["terminals"] = [{"id": c.terminal.id, "epoch": c.epoch} for c in x.terminals]
    return out


def _pane_out(f: S.PaneFrame) -> dict | None:
    op = f.WhichOneof("op")
    if op is None:
        return None
    out: dict = {"t": "pane", "id": f.pane.id, "seq": f.seq, "op": op}
    x = getattr(f, op)
    if op == "set":
        if x.HasField("board"):
            out["board"] = as_json(x.board)
        else:
            out["blocks"] = [as_json(b) for b in x.blocks]
    elif op == "edit":
        out["edits"] = [as_json(e) for e in x.edits]
    elif op == "input":
        out["event"] = {"kind": x.kind, **as_json(x.fields)}
    elif op == "refused":
        out.update(input=x.input, reason=x.reason)
    elif op == "file":
        out.update(req=x.req, path=x.path, status=x.status, type=x.content_type, data=_b64(x.data), part=x.part,
                   last=not x.more)
    elif op == "message":
        out["data"] = as_json(x.data) if x.HasField("data") else None
    return out


def _audio_out(a) -> dict:
    return {"codec": a.codec, "rate": a.rate, "channels": a.channels}


def _pane_ctl_out(f: S.PaneCtlFrame) -> dict | None:
    op = f.WhichOneof("op")
    if op is None:
        return None
    out: dict = {"t": "pane_ctl", "id": f.pane.id} if f.HasField("pane") else {"t": "pane_ctl"}
    out["op"] = op
    x = getattr(f, op)
    if op == "opened":
        out["format"] = FORMAT_WORDS.get(x.format)
        if x.HasField("path"):
            out["path"] = x.path
        if x.HasField("video"):
            v = x.video
            out["video"] = {"codec": v.codec, "width": v.width, "height": v.height, "fps": ints(v.fps)}
            if v.HasField("audio"):
                out["video"]["audio"] = _audio_out(v.audio)
        if x.HasField("call"):
            out["call"] = {"down": _audio_out(x.call.down), "up": _audio_out(x.call.up)}
        if x.HasField("direct"):
            out["direct"] = _direct_out(x.direct)
        if x.HasField("control"):
            out["control"] = x.control
        out["title"] = x.title
    elif op == "title":
        out["title"] = x.title
    elif op == "context":
        c, ctx = x.context, {}
        for k in ("channel", "item", "agent", "post", "file"):
            if c.HasField(k):
                v = getattr(c, k)
                ctx[k] = _word(v) if k in ("item", "agent") else v.id
        for k in ("path", "line", "end"):
            if c.HasField(k):
                ctx[k] = getattr(c, k)
        out["context"] = ctx
    elif op == "get":
        out.update(path=x.path, req=x.req)
    elif op == "close":
        out["reason"] = x.reason
    elif op == "closed":
        out["reason"] = x.reason
        for k in ("bytes_down", "bytes_up"):
            if x.HasField(k):
                out[k] = getattr(x, k)
        if x.HasField("as_of"):
            out["as_of"] = _iso_out(x.as_of)
    elif op == "direct":
        if x.HasField("on"):
            out["on"] = x.on
        if x.HasField("direct"):
            out["direct"] = _direct_out(x.direct)
    elif op == "controlled":
        out["until"] = x.until.seconds if x.HasField("until") else None
        out["by"] = {"person": _word(x.by.person), "device": _word(x.by.device)} if x.HasField("by") else None
        if x.HasField("reason"):
            out["reason"] = x.reason
    elif op == "control":
        s = x.signed
        out["signed"] = {"device": s.device, "payload": s.payload, "signature": s.signature} \
            if x.HasField("signed") else None
    elif op == "resume":
        out["panes"] = [{"id": c.pane.id, "extension": c.extension.id, "open": c.open, "target": as_json(c.target),
                         "person": _word(c.person), **({"call": c.call.id} if c.HasField("call") else {}),
                         **({"up": c.up} if c.HasField("up") else {})} for c in x.panes]
    return out


def _call_relay_out(r: S.CallRelayFrame) -> dict | None:
    op = r.WhichOneof("op")
    if op is None:
        return None
    out = {"t": "call_relay", "call": r.call.id, "agent": _word(r.agent), "op": op}
    if r.n:
        out["n"] = r.n
    m = getattr(r, op)
    if op == "join":
        out.update({k: getattr(m, k) for k in ("instructions", "effort") if m.HasField(k)})
        if m.HasField("direct"):
            out["direct"] = _direct_out(m.direct)
        if m.HasField("secret"):
            out["secret"] = _b64(m.secret)
    elif op == "hello":
        out["secret"] = _b64(m.secret)
    elif op == "ack":
        out["acked"] = m.n
    elif op == "joined":
        out["live"] = m.live.id
        out.update({k: getattr(m, k) for k in ("voice", "voice_speed") if m.HasField(k)})
    elif op == "say":
        out["text"] = m.text
        if m.shown:
            out["shown"] = [_shown_out(v) for v in m.shown]
    elif op == "look":
        out["id"] = m.id
        if m.HasField("share"):
            out["share"] = m.share.id
        if m.HasField("region"):
            out["region"] = {k: getattr(m.region, k) for k in ("x", "y", "w", "h")}
    elif op == "looked":
        out["id"] = m.id
        if m.shown:
            out["shown"] = [_shown_out(v) for v in m.shown]
        if m.HasField("error"):
            out["error"] = m.error
    elif op in ("text", "tool", "turn", "left"):
        out["seq"] = m.seq
        if op in ("text", "turn"):
            out["text"] = m.text
        if op == "turn":
            out["interrupted"] = m.interrupted
        if op == "tool":
            out.update(name=m.name, state=m.state)
            out.update({k: getattr(m, k) for k in ("id", "text") if getattr(m, k)})
        if op == "left":
            out["reason"] = m.reason
            if m.HasField("error"):
                out["error"] = m.error
    return out


def _draft_out(m: S.DraftFrame) -> dict | None:
    op = m.WhichOneof("op")
    if op is None:
        return None
    out: dict = {"t": "draft", "run": m.run.id, "call": m.call, "op": op}
    for k in ("channel", "in_thread"):
        if m.HasField(k):
            out[k] = getattr(m, k).id
    if m.HasField("author"):
        out["author"] = {"id": m.author.id, "handle": m.author.name}
    if op == "words":
        # (a part of a later build's kind reads as a block not shown, so the rest keep their places)
        out["parts"] = [{"text": p.text} if p.WhichOneof("part") == "text" else {"other": p.other} for p in m.words.parts]
    elif m.end.HasField("post"):
        out["post"] = m.end.post.id
    return out


_OUT = {
    "node_hello": _node_hello,
    "app_hello": _app_hello,
    "node_welcome": _node_welcome,
    "app_welcome": _app_welcome,
    "call": _call_out,
    "reply": lambda r: {"t": "reply", "id": r.id, "status": r.status,
                        "body": json.loads(r.body) if r.HasField("body") else None},
    "command": _command_out,
    "cancel": lambda c: {"t": "cancel", "id": _number_of(c.job.id, "job")},
    "update": lambda u: {"t": "update", **_offer_out(u.offer)},
    "error": lambda e: {"t": "error", "error": e.message},
    "config": lambda c: {"t": "config", "version": c.version},
    "themes": lambda c: {"t": "themes", "version": c.version},
    "vault": lambda c: {"t": "vault", "version": c.version},
    "notes": lambda n: {"t": "notes"},
    "syncs": lambda s: {"t": "syncs"},
    "job_ended": _job_ended_out,
    "gap": lambda g: {"t": "gap", "cursor": g.cursor.id},
    "term": lambda t: {"t": "term", "id": t.terminal.id, "seq": t.seq, "data": _b64(t.data)},
    "term_ctl": _term_ctl_out,
    "pane": _pane_out,
    "pane_ctl": _pane_ctl_out,
    "panes_held": lambda p: {"t": "panes_held", "ids": [i.id for i in p.ids]},
    "traces_held": lambda p: {"t": "traces_held", "runs": [i.id for i in p.runs],
                              "channels": [i.id for i in p.channels]},
    "call_relay": _call_relay_out,
    "draft": _draft_out,
    "drafts_held": lambda h: {"t": "drafts_held", "channels": [i.id for i in h.channels],
                              "threads": [i.id for i in h.threads]},
}


# ---------------------------------------------------------------- the standard JSON, and the rules


def loads(text: str | bytes) -> Frame | None:
    """A frame in the standard JSON (from the switch): a field or kind this side doesn't know is skipped."""
    out = Frame()
    try:
        js = json.loads(text)
        if not _shaped(js, Frame.DESCRIPTOR):
            return None
        json_format.ParseDict(js, out, ignore_unknown_fields=True)
    except (ValueError, json_format.ParseError):
        return None
    return out


def _shaped(js, d) -> bool:
    """Every message in this JSON an object, and no float a bool, as the standard JSON writes them. Told to skip
    unknown fields, protobuf's parser reads a string where a message goes as a message with nothing set (each of its
    characters a field it doesn't know), and it reads true as a float's 1: `"call": "opus"` would be a call pane's
    sound, empty, and `"width": true` an image 1 px wide. The well-known types write their own way."""
    if not isinstance(js, dict):
        return False
    for key, v in js.items():
        f = d.fields_by_camelcase_name.get(key) or d.fields_by_name.get(key)
        if f is not None and f.type in (f.TYPE_DOUBLE, f.TYPE_FLOAT) \
                and any(isinstance(x, bool) for x in (v if isinstance(v, list) else [v])):
            return False
        if f is None or v is None or f.message_type is None or f.message_type.full_name.startswith("google.protobuf."):
            continue
        if f.message_type.GetOptions().map_entry:
            value = f.message_type.fields_by_name["value"].message_type
            if not isinstance(v, dict):
                return False
            if value is not None and not value.full_name.startswith("google.protobuf.") \
                    and not all(x is None or _shaped(x, value) for x in v.values()):
                return False
        elif f.is_repeated:
            if not isinstance(v, list) or not all(x is None or _shaped(x, f.message_type) for x in v):
                return False
        elif not _shaped(v, f.message_type):
            return False
    return True


def dumps(f: Frame) -> str:
    """A frame in the standard JSON, as core writes it: whole numbers as ints (typed/jsonout.py)."""
    return json.dumps(as_json(f), ensure_ascii=False, separators=(",", ":"))


def check(f) -> list[str]:
    """What the .proto's rules find wrong with a frame (or any message), each as `field: why`; empty when it holds."""
    try:
        protovalidate.validate(f)
    except protovalidate.ValidationError as e:
        return [f"{'.'.join(el.field_name for el in v.proto.field.elements) or 'frame'}: {v.proto.message}"
                for v in e.violations]
    return []
