"""The node ⇄ extension protocol's methods, from proto/pointman/extension/v1/protocol.proto (TYPES-9): each JSON-RPC
method's name, who answers it, and its params' and answer's messages. A method's name is its rpc's: the first word, a
dot, then the rest in snake case (PaneOpen is pane.open). An rpc that returns google.protobuf.Empty is a notification."""

from __future__ import annotations

import re
from dataclasses import dataclass

from google.protobuf import empty_pb2, json_format, message
from google.protobuf.message_factory import GetMessageClass

from pointman.extension.v1 import protocol_pb2

PROTOCOL = protocol_pb2.PROTOCOL_TYPED


def method_name(rpc: str) -> str:
    """PaneOpen → pane.open, CredentialsSignIn → credentials.sign_in, Initialize → initialize."""
    words = re.findall(r"[A-Z][a-z0-9]*", rpc)
    return words[0].lower() + ("." + "_".join(w.lower() for w in words[1:]) if len(words) > 1 else "")


@dataclass(frozen=True)
class Method:
    name: str
    rpc: str
    # who answers it: "extension" (the node asks) or "node" (the extension asks)
    answers: str
    params: type[message.Message]
    # None: a notification, never answered
    result: type[message.Message] | None


def _methods() -> dict[str, Method]:
    out = {}
    for svc, answers in (("ExtensionProcessService", "extension"), ("ExtensionHostService", "node")):
        for m in protocol_pb2.DESCRIPTOR.services_by_name[svc].methods:
            empty = m.output_type.full_name == empty_pb2.Empty.DESCRIPTOR.full_name
            result = None if empty else GetMessageClass(m.output_type)
            out[method_name(m.name)] = Method(method_name(m.name), m.name, answers, GetMessageClass(m.input_type), result)
    return out


METHODS = _methods()


def read(cls: type[message.Message], value) -> message.Message:
    """A method's params or answer from its JSON, unknown fields skipped (an older or newer other side)."""
    return json_format.ParseDict(value if value is not None else {}, cls(), ignore_unknown_fields=True)


def write(msg: message.Message) -> dict:
    """A message as protobuf's standard JSON."""
    return json_format.MessageToDict(msg)
