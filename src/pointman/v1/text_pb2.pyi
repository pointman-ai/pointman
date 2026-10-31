from pointman.v1 import refs_pb2 as _refs_pb2
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class TextRef(_message.Message):
    __slots__ = ("block", "start", "end", "written", "object", "state", "label")
    class State(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STATE_UNSPECIFIED: _ClassVar[TextRef.State]
        STATE_OPEN: _ClassVar[TextRef.State]
        STATE_DONE: _ClassVar[TextRef.State]
        STATE_MISSING: _ClassVar[TextRef.State]
        STATE_NO_ACCESS: _ClassVar[TextRef.State]
    STATE_UNSPECIFIED: TextRef.State
    STATE_OPEN: TextRef.State
    STATE_DONE: TextRef.State
    STATE_MISSING: TextRef.State
    STATE_NO_ACCESS: TextRef.State
    BLOCK_FIELD_NUMBER: _ClassVar[int]
    START_FIELD_NUMBER: _ClassVar[int]
    END_FIELD_NUMBER: _ClassVar[int]
    WRITTEN_FIELD_NUMBER: _ClassVar[int]
    OBJECT_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    LABEL_FIELD_NUMBER: _ClassVar[int]
    block: _refs_pb2.BlockRef
    start: int
    end: int
    written: str
    object: _refs_pb2.ObjectRef
    state: TextRef.State
    label: str
    def __init__(self, block: _Optional[_Union[_refs_pb2.BlockRef, _Mapping]] = ..., start: _Optional[int] = ..., end: _Optional[int] = ..., written: _Optional[str] = ..., object: _Optional[_Union[_refs_pb2.ObjectRef, _Mapping]] = ..., state: _Optional[_Union[TextRef.State, str]] = ..., label: _Optional[str] = ...) -> None: ...
