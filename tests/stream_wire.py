"""A test's side of /v1/stream in protocol 2 (TYPES-12): frames are given and read as the dicts core's relays check
(typed/stream.py's frame_dict), and go on the wire as stream.proto's Frames in protobuf's standard JSON, as a node's
or an app's do. A frame core sends that isn't a Frame fails the test.

An event has no dict form, so it comes back as {"t": "event", "cursor", "type", "event", "linked"}: `type` its /v1
kind (post.created), `cursor` its id, and `event` and `linked` the EventFrame's own JSON, as core wrote it."""

from __future__ import annotations

import json
from contextlib import contextmanager

from messageboard.typed import events as typed_events
from messageboard.typed import stream as wire

HELLO_PROTOCOL = 2


def read(text: str) -> dict:
    """One frame core sent, as the test reads it."""
    f = wire.loads(text)
    assert f is not None and f.WhichOneof("kind"), f"not one of stream.proto's frames: {text[:300]}"
    if f.WhichOneof("kind") == "event":
        payload = f.event.event.WhichOneof("payload")
        raw = json.loads(text)["event"]                    # as core wrote it
        return {"t": "event", "cursor": f.event.event.id.value, "type": typed_events.KINDS.get(payload, payload),
                "event": raw.get("event", {}), "linked": raw.get("linked", {})}
    out = wire.frame_dict(f)
    assert out is not None, text[:300]
    return out


def text(d: dict) -> str:
    """One of the relays' frame dicts as it goes on the wire."""
    f = wire.frame_pb(d)
    assert f is not None, f"not a frame of stream.proto's: {d}"
    return wire.dumps(f)


def text_with(d: dict, at: str, value) -> str:
    """A frame dict on the wire with `value` put as it is at `at`, a dotted path in the standard JSON
    (paneCtl.opened.call): what a node with a bug might send, for a value no Frame holds (a count of -1)."""
    out = json.loads(text(d))
    *path, last = at.split(".")
    into = out
    for k in path:
        into = into.setdefault(k, {})
    into[last] = value
    return json.dumps(out)


class Typed:
    """A websocket that sends and takes frames in protocol 2. send_text and receive_text stay raw, for tests of what
    isn't a frame."""

    def __init__(self, ws):
        self.ws = ws

    def send_json(self, d: dict) -> None:
        self.ws.send_text(text(d))

    def receive_json(self) -> dict:
        return read(self.ws.receive_text())

    def __getattr__(self, name):
        return getattr(self.ws, name)


@contextmanager
def opened(c, headers: dict, path: str = "/v1/stream"):
    """The stream, opened with these headers, before any hello."""
    with c.websocket_connect(path, headers=headers) as ws:
        yield Typed(ws)
