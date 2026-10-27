from buf.validate import validate_pb2 as _validate_pb2
from pointman.v1 import conversations_pb2 as _conversations_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class RegisterRelaysRequest(_message.Message):
    __slots__ = ("workspace", "endpoint_id")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    ENDPOINT_ID_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    endpoint_id: str
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., endpoint_id: _Optional[str] = ...) -> None: ...

class RegisterRelaysResponse(_message.Message):
    __slots__ = ("relays",)
    RELAYS_FIELD_NUMBER: _ClassVar[int]
    relays: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.Relay]
    def __init__(self, relays: _Optional[_Iterable[_Union[_conversations_pb2.Relay, _Mapping]]] = ...) -> None: ...
