import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.api import field_behavior_pb2 as _field_behavior_pb2
from google.api import resource_pb2 as _resource_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import ids_pb2 as _ids_pb2
from pointman.v1 import people_pb2 as _people_pb2
from pointman.v1 import waterfall_pb2 as _waterfall_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class RunEvent(_message.Message):
    __slots__ = ("run", "seq", "at", "kind", "model", "tool", "call", "parent_call", "text", "cut", "error", "tokens_in", "tokens_out", "tokens_cached", "cost_usd", "ms", "request", "withheld")
    class Kind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        KIND_UNSPECIFIED: _ClassVar[RunEvent.Kind]
        KIND_PROMPT: _ClassVar[RunEvent.Kind]
        KIND_TEXT: _ClassVar[RunEvent.Kind]
        KIND_THINKING: _ClassVar[RunEvent.Kind]
        KIND_TOOL_CALL: _ClassVar[RunEvent.Kind]
        KIND_TOOL_RESULT: _ClassVar[RunEvent.Kind]
        KIND_TURN_END: _ClassVar[RunEvent.Kind]
        KIND_SYSTEM: _ClassVar[RunEvent.Kind]
    KIND_UNSPECIFIED: RunEvent.Kind
    KIND_PROMPT: RunEvent.Kind
    KIND_TEXT: RunEvent.Kind
    KIND_THINKING: RunEvent.Kind
    KIND_TOOL_CALL: RunEvent.Kind
    KIND_TOOL_RESULT: RunEvent.Kind
    KIND_TURN_END: RunEvent.Kind
    KIND_SYSTEM: RunEvent.Kind
    RUN_FIELD_NUMBER: _ClassVar[int]
    SEQ_FIELD_NUMBER: _ClassVar[int]
    AT_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    MODEL_FIELD_NUMBER: _ClassVar[int]
    TOOL_FIELD_NUMBER: _ClassVar[int]
    CALL_FIELD_NUMBER: _ClassVar[int]
    PARENT_CALL_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    CUT_FIELD_NUMBER: _ClassVar[int]
    ERROR_FIELD_NUMBER: _ClassVar[int]
    TOKENS_IN_FIELD_NUMBER: _ClassVar[int]
    TOKENS_OUT_FIELD_NUMBER: _ClassVar[int]
    TOKENS_CACHED_FIELD_NUMBER: _ClassVar[int]
    COST_USD_FIELD_NUMBER: _ClassVar[int]
    MS_FIELD_NUMBER: _ClassVar[int]
    REQUEST_FIELD_NUMBER: _ClassVar[int]
    WITHHELD_FIELD_NUMBER: _ClassVar[int]
    run: _ids_pb2.RunId
    seq: int
    at: _timestamp_pb2.Timestamp
    kind: RunEvent.Kind
    model: str
    tool: str
    call: str
    parent_call: str
    text: str
    cut: bool
    error: bool
    tokens_in: int
    tokens_out: int
    tokens_cached: int
    cost_usd: float
    ms: int
    request: str
    withheld: bool
    def __init__(self, run: _Optional[_Union[_ids_pb2.RunId, _Mapping]] = ..., seq: _Optional[int] = ..., at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., kind: _Optional[_Union[RunEvent.Kind, str]] = ..., model: _Optional[str] = ..., tool: _Optional[str] = ..., call: _Optional[str] = ..., parent_call: _Optional[str] = ..., text: _Optional[str] = ..., cut: _Optional[bool] = ..., error: _Optional[bool] = ..., tokens_in: _Optional[int] = ..., tokens_out: _Optional[int] = ..., tokens_cached: _Optional[int] = ..., cost_usd: _Optional[float] = ..., ms: _Optional[int] = ..., request: _Optional[str] = ..., withheld: _Optional[bool] = ...) -> None: ...

class Trace(_message.Message):
    __slots__ = ("view",)
    VIEW_FIELD_NUMBER: _ClassVar[int]
    view: _waterfall_pb2.WaterfallView
    def __init__(self, view: _Optional[_Union[_waterfall_pb2.WaterfallView, _Mapping]] = ...) -> None: ...

class RunLog(_message.Message):
    __slots__ = ("run", "sha256", "bytes", "attached_at")
    RUN_FIELD_NUMBER: _ClassVar[int]
    SHA256_FIELD_NUMBER: _ClassVar[int]
    BYTES_FIELD_NUMBER: _ClassVar[int]
    ATTACHED_AT_FIELD_NUMBER: _ClassVar[int]
    run: _ids_pb2.RunId
    sha256: str
    bytes: int
    attached_at: _timestamp_pb2.Timestamp
    def __init__(self, run: _Optional[_Union[_ids_pb2.RunId, _Mapping]] = ..., sha256: _Optional[str] = ..., bytes: _Optional[int] = ..., attached_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...

class TracesView(_message.Message):
    __slots__ = ("days", "more", "loading", "items")
    class Row(_message.Message):
        __slots__ = ("id", "thread", "title", "state", "start", "end", "agents", "machines", "totals")
        ID_FIELD_NUMBER: _ClassVar[int]
        THREAD_FIELD_NUMBER: _ClassVar[int]
        TITLE_FIELD_NUMBER: _ClassVar[int]
        STATE_FIELD_NUMBER: _ClassVar[int]
        START_FIELD_NUMBER: _ClassVar[int]
        END_FIELD_NUMBER: _ClassVar[int]
        AGENTS_FIELD_NUMBER: _ClassVar[int]
        MACHINES_FIELD_NUMBER: _ClassVar[int]
        TOTALS_FIELD_NUMBER: _ClassVar[int]
        id: str
        thread: _ids_pb2.ThreadId
        title: str
        state: _waterfall_pb2.WaterfallView.State
        start: _timestamp_pb2.Timestamp
        end: _timestamp_pb2.Timestamp
        agents: _containers.RepeatedCompositeFieldContainer[_people_pb2.MemberRef]
        machines: _containers.RepeatedCompositeFieldContainer[_ids_pb2.MachineId]
        totals: _waterfall_pb2.WaterfallView.Totals
        def __init__(self, id: _Optional[str] = ..., thread: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ..., title: _Optional[str] = ..., state: _Optional[_Union[_waterfall_pb2.WaterfallView.State, str]] = ..., start: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., end: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., agents: _Optional[_Iterable[_Union[_people_pb2.MemberRef, _Mapping]]] = ..., machines: _Optional[_Iterable[_Union[_ids_pb2.MachineId, _Mapping]]] = ..., totals: _Optional[_Union[_waterfall_pb2.WaterfallView.Totals, _Mapping]] = ...) -> None: ...
    DAYS_FIELD_NUMBER: _ClassVar[int]
    MORE_FIELD_NUMBER: _ClassVar[int]
    LOADING_FIELD_NUMBER: _ClassVar[int]
    ITEMS_FIELD_NUMBER: _ClassVar[int]
    days: int
    more: bool
    loading: bool
    items: _containers.RepeatedCompositeFieldContainer[TracesView.Row]
    def __init__(self, days: _Optional[int] = ..., more: _Optional[bool] = ..., loading: _Optional[bool] = ..., items: _Optional[_Iterable[_Union[TracesView.Row, _Mapping]]] = ...) -> None: ...
