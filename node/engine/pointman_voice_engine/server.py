"""The engine as the node runs it: JSON-RPC 2.0 on stdin and stdout, one object a line; logs on stderr.

The node asks engine.hello, engine.start, engine.invite, engine.seat, engine.unseat and engine.end, and sends pane.mic and
agents.text, tool, turn and left as they come. The engine sends pane.audio, pane.flush and pane.event, and asks
agents.join, say, interrupt and leave. Those keep the meanings and the protobuf JSON shapes they have between a
node and an extension (docs/dev/call.md), so a node sends them as it did. README.md has every message.
"""

from __future__ import annotations

import base64
import itertools
import json
import queue
import sys
import threading
import time
from typing import Any

PROTOCOL = 1
VERSION = "0.1.0"
WARM_WAIT_S = 240.0   # the longest engine.start waits for a cold engine's models (the node waits 5 min)


def _id(v: Any) -> str:
    """An id bare ("pane_12", as the node's engine.* params have it) or as a reference in protobuf JSON, a PaneRef
    or RunRef ({"id": "pane_12"}), as pane.mic and agents.* carry it (TYPES-20)."""
    if isinstance(v, dict):
        v = v.get("id")
    return "" if v is None else str(v)


def _get(p: dict, *names, default=None):
    for n in names:
        if n in p:
            return p[n]
    return default


def _handles(v: Any) -> list[str]:
    """Agents by handle ("research" or "@research"), or as a MemberRef by its name ({"name": "research"})."""
    out = []
    for a in v or []:
        h = (a.get("name") or "") if isinstance(a, dict) else str(a)
        out.append(h.lstrip("@"))
    return [h for h in out if h]


def _bytes(v: Any) -> bytes:
    if isinstance(v, (bytes, bytearray)):
        return bytes(v)
    try:
        return base64.b64decode(v or "")
    except (ValueError, TypeError):
        return b""


def _ms(v: Any) -> int | None:
    """A Unix ms time, as a number or protobuf JSON's int64 string; None when it's missing or not one."""
    try:
        return int(v) if v not in (None, "") else None
    except (TypeError, ValueError):
        return None


def _state(v: Any) -> str:
    """A tool's state, by its enum's name or number."""
    s = str(v).upper()
    return "start" if s in ("1", "STATE_START", "START") else "end"


def warm_voices() -> list[str]:
    """One voice for each accent the call's voices use (Kokoro's prefix: a American, b British)."""
    from .live import VOICES

    firsts: dict[str, str] = {}
    for v in VOICES:
        firsts.setdefault(v[0], v)
    return list(firsts.values())


class Wire:
    """The line to the node: writes are whole lines under one lock; a request waits for its answer."""

    def __init__(self, out=None):
        self._out = out or sys.stdout
        self._lock = threading.Lock()
        self._ids = itertools.count(1)
        self._waiting: dict[str, list] = {}
        self.gone = False                              # stdin closed: nothing will answer
        self.read_answers: list[str] = []              # answers read, for the tests

    def send(self, obj: dict) -> None:
        line = json.dumps(obj, separators=(",", ":"))
        with self._lock:
            self._out.write(line + "\n")
            self._out.flush()

    def notify(self, method: str, params: dict) -> None:
        self.send({"jsonrpc": "2.0", "method": method, "params": params})

    def request(self, method: str, params: dict, timeout: float = 30) -> dict:
        rid = f"e{next(self._ids)}"
        if self.gone:
            self.send({"jsonrpc": "2.0", "id": rid, "method": method, "params": params})
            return {}
        slot = self._waiting[rid] = [threading.Event(), None, None]
        try:
            self.send({"jsonrpc": "2.0", "id": rid, "method": method, "params": params})
            if not slot[0].wait(timeout):
                raise RuntimeError(f"the node didn't answer {method} in {timeout:.0f} s")
        finally:
            self._waiting.pop(rid, None)
        if slot[2] is not None:
            raise RuntimeError(slot[2])
        return slot[1] or {}

    def close(self) -> None:
        """stdin closed: nothing will answer, so nothing waits for an answer any more."""
        self.gone = True
        for slot in list(self._waiting.values()):
            slot[0].set()

    def answered(self, msg: dict) -> None:
        self.read_answers.append(str(msg.get("id")))
        slot = self._waiting.get(str(msg.get("id")))
        if slot:
            slot[1] = msg.get("result")
            slot[2] = (msg.get("error") or {}).get("message") or "refused" if "error" in msg else None
            slot[0].set()


class NodeHost:
    """The engine's Host, over the wire. The node keeps who's in the call, so joined and left are its own."""

    def __init__(self, wire: Wire):
        self.w = wire

    def audio(self, pane, captured_ms, opus):
        self.w.notify("pane.audio", {"pane": {"id": pane}, "capturedMs": captured_ms,
                                     "opus": base64.b64encode(opus).decode()})

    def flush(self, pane):
        self.w.notify("pane.flush", {"pane": {"id": pane}})

    def event(self, pane, event):
        self.w.notify("pane.event", {"pane": {"id": pane}, "event": event})

    def join(self, agent, pane, instructions, effort):
        r = self.w.request("agents.join", {"agent": {"name": agent}, "pane": {"id": pane},
                                           "instructions": instructions, "effort": f"EFFORT_{effort.upper()}"},
                           timeout=120)
        return {"live": _id(r.get("live")), "voice": r.get("voice"),
                "voice_speed": _get(r, "voiceSpeed", "voice_speed")}

    def say(self, live, text, span=None):
        params = {"live": {"id": live}, "text": text}
        if span:                       # the turn's start and end on this machine's clock (call-video.md)
            params["fromMs"], params["toMs"] = span
        self.w.request("agents.say", params)

    def interrupt(self, live):
        self.w.request("agents.interrupt", {"live": {"id": live}}, timeout=10)

    def leave(self, live):
        self.w.request("agents.leave", {"live": {"id": live}}, timeout=5)

    def joined(self, call, handle):
        pass

    def left(self, call, handle):
        pass

    def log(self, line):
        sys.stderr.write(line + "\n")   # in one write: print's two let threads' lines run together
        sys.stderr.flush()


class Server:
    def __init__(self, engine_factory=None, stdin=None, stdout=None):
        self.wire = Wire(stdout)
        self.host = NodeHost(self.wire)
        self._factory = engine_factory
        self._engine = None
        self._engine_lock = threading.Lock()
        self._in = stdin or sys.stdin
        self._ready = threading.Event()   # the models are warm (warm() clears it till they are)
        self._ready.set()

    def engine(self, settings: dict | None = None):
        with self._engine_lock:
            if self._engine is None:
                if self._factory is not None:
                    self._engine = self._factory(self.host, settings)
                else:
                    from .live import Engine

                    self._engine = Engine(self.host, settings, ready=self._ready)
            return self._engine

    def warm(self) -> None:
        """Fetch the models if they're missing (about 3 GB, once), then load them, off the loop, so the first
        call's first words don't wait ~5 s for them. A request that comes meanwhile waits its turn on the models'
        thread."""

        self._ready.clear()

        def go():
            t = time.perf_counter()
            try:
                import numpy as np

                from . import models, stt, tts, vad

                self.host.log(models.Models().fetch_once())   # a machine without them fetches them first
                vad.Vad()
                stt.load()
                stt.transcribe(np.zeros(16000, dtype=np.int16))
                tts.load()
                for voice in warm_voices():   # each accent loads its own pipeline on first use: ~1.2 s
                    tts.speak_now("Hello.", voice, 1.0)
                self.host.log(f"models ready in {time.perf_counter() - t:.1f} s")
            except Exception as e:  # noqa: BLE001 - a call then loads what it needs, and says what's wrong
                self.host.log(f"warming the models: {type(e).__name__}: {e}")
            finally:
                self._ready.set()

        threading.Thread(target=go, name="warm", daemon=True).start()

    # --------------------------------------------- the node's requests

    def hello(self, p: dict) -> dict:
        return {"protocol": PROTOCOL, "version": VERSION}

    def start(self, p: dict) -> dict:
        # answered once the voices are ready (a cold engine: up to a minute), so a call shows starting until its
        # agents can be heard, never live with a silent agent
        if not self._ready.wait(WARM_WAIT_S):
            self.host.log(f"the models aren't ready after {WARM_WAIT_S:.0f} s; starting the call anyway")
        self.engine(p.get("settings")).start(_id(p.get("call")), _id(p.get("channel")), _handles(p.get("agents")))
        return {}

    def invite(self, p: dict) -> dict:
        self.engine().invite(_id(p.get("call")), _handles(p.get("agents")))
        return {}

    def seat(self, p: dict) -> dict:
        self.engine().seat(_id(p.get("call")), _id(p.get("pane")), _id(_get(p, "person", default="")))
        return {}

    def unseat(self, p: dict) -> dict:
        self.engine().unseat(_id(p.get("call")), _id(p.get("pane")))
        return {}

    def end(self, p: dict) -> dict:
        self.engine().end(_id(p.get("call")), str(p.get("reason") or "ended"))
        return {}

    REQUESTS = {"engine.hello": "hello", "engine.start": "start", "engine.invite": "invite", "engine.seat": "seat",
                "engine.unseat": "unseat", "engine.end": "end"}

    # --------------------------------------------- the node's notifications, in order on the reading thread

    def notified(self, method: str, p: dict) -> None:
        if method == "pane.mic":
            self.engine().mic(_id(p.get("pane")), _bytes(p.get("opus")), _ms(_get(p, "capturedMs", "captured_ms")))
            return
        kind = {"agents.text": "text", "agents.tool": "tool", "agents.turn": "turn", "agents.left": "left"}.get(method)
        if kind is None:
            return
        live, seq = _id(p.get("live")), int(p.get("seq") or 0)
        if kind == "text":
            payload = {"text": p.get("text") or ""}
        elif kind == "tool":
            payload = {"name": p.get("name") or "", "state": _state(p.get("state"))}
        elif kind == "turn":
            payload = {"text": p.get("text") or "", "interrupted": bool(p.get("interrupted"))}
        else:
            payload = {"reason": p.get("reason"), "error": p.get("error")}
        self.engine().agents_event(live, seq, kind, payload)

    # --------------------------------------------- the loop

    def _answer(self, rid, name: str, params: dict) -> None:
        try:
            result = getattr(self, name)(params)
            self.wire.send({"jsonrpc": "2.0", "id": rid, "result": result})
        except Exception as e:  # noqa: BLE001 - the node hears why
            self.host.log(f"{name}: {type(e).__name__}: {e}")
            self.wire.send({"jsonrpc": "2.0", "id": rid, "error": {"code": -32000, "message": str(e) or type(e).__name__}})

    def run(self) -> None:
        """Until stdin closes, or `shutdown` is answered. The node's lines are read on a thread of their own, so the
        answers to the engine's own requests (agents.join, leave, interrupt) are read whatever else is going on.
        Notifications are acted on as they're read, in order. Requests go to one worker and are answered one at a
        time, in the order they came: a node can send engine.start and engine.seat together."""
        work: queue.Queue = queue.Queue()
        done = threading.Event()
        threading.Thread(target=self._requests, args=(work, done), name="requests", daemon=True).start()
        threading.Thread(target=self._read, args=(work,), name="read", daemon=True).start()
        done.wait()

    def _read(self, work: queue.Queue) -> None:
        for line in self._in:
            line = line.strip()
            if not line:
                continue
            try:
                msg = json.loads(line)
            except json.JSONDecodeError:
                self.host.log(f"not JSON: {line[:200]}")
                continue
            method, rid, params = msg.get("method"), msg.get("id"), msg.get("params") or {}
            if method is None:
                self.wire.answered(msg)
            elif method == "shutdown" or (method in self.REQUESTS and rid is not None):
                work.put((rid, method, params))
            elif rid is not None:
                self.wire.send({"jsonrpc": "2.0", "id": rid, "error": {"code": -32601, "message": f"no method {method}"}})
            else:
                try:
                    self.notified(method, params)
                except Exception as e:  # noqa: BLE001 - one bad notification never stops the engine
                    self.host.log(f"{method}: {type(e).__name__}: {e}")
        self.wire.close()
        work.put(None)

    def _requests(self, work: queue.Queue, done: threading.Event) -> None:
        while True:
            item = work.get()
            if item is None:                                  # stdin closed
                self.shutdown()
                break
            rid, method, params = item
            if method == "shutdown":                          # the node still reads: the agents leave properly
                self.shutdown()
                if rid is not None:
                    self.wire.send({"jsonrpc": "2.0", "id": rid, "result": {}})
                break
            self._answer(rid, self.REQUESTS[method], params)
        done.set()

    def shutdown(self) -> None:
        """stdin closed, or the node said shutdown: every call's agents leave."""
        e = self._engine
        if e is None:
            return
        for call in list(e.calls):
            try:
                e.end(call, "shutdown")
            except Exception as ex:  # noqa: BLE001
                self.host.log(f"ending {call}: {ex}")
