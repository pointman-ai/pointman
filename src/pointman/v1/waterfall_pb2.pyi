import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import ids_pb2 as _ids_pb2
from pointman.v1 import people_pb2 as _people_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class WaterfallView(_message.Message):
    __slots__ = ("title", "state", "started", "totals", "compact", "thread", "spans", "machine")
    class State(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STATE_UNSPECIFIED: _ClassVar[WaterfallView.State]
        STATE_LIVE: _ClassVar[WaterfallView.State]
        STATE_DONE: _ClassVar[WaterfallView.State]
    STATE_UNSPECIFIED: WaterfallView.State
    STATE_LIVE: WaterfallView.State
    STATE_DONE: WaterfallView.State
    class Totals(_message.Message):
        __slots__ = ("ms", "cost_usd", "tokens", "tokens_cached", "llm_calls", "tool_calls", "errors")
        MS_FIELD_NUMBER: _ClassVar[int]
        COST_USD_FIELD_NUMBER: _ClassVar[int]
        TOKENS_FIELD_NUMBER: _ClassVar[int]
        TOKENS_CACHED_FIELD_NUMBER: _ClassVar[int]
        LLM_CALLS_FIELD_NUMBER: _ClassVar[int]
        TOOL_CALLS_FIELD_NUMBER: _ClassVar[int]
        ERRORS_FIELD_NUMBER: _ClassVar[int]
        ms: int
        cost_usd: float
        tokens: int
        tokens_cached: int
        llm_calls: int
        tool_calls: int
        errors: int
        def __init__(self, ms: _Optional[int] = ..., cost_usd: _Optional[float] = ..., tokens: _Optional[int] = ..., tokens_cached: _Optional[int] = ..., llm_calls: _Optional[int] = ..., tool_calls: _Optional[int] = ..., errors: _Optional[int] = ...) -> None: ...
    class Span(_message.Message):
        __slots__ = ("id", "parent", "kind", "name", "detail", "agent", "model", "service", "start_ms", "end_ms", "cost_usd", "tokens_in", "tokens_out", "tokens_cached", "state", "input", "output", "withheld")
        class Kind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
            __slots__ = ()
            KIND_UNSPECIFIED: _ClassVar[WaterfallView.Span.Kind]
            KIND_AGENT: _ClassVar[WaterfallView.Span.Kind]
            KIND_RUN: _ClassVar[WaterfallView.Span.Kind]
            KIND_LLM: _ClassVar[WaterfallView.Span.Kind]
            KIND_TOOL: _ClassVar[WaterfallView.Span.Kind]
            KIND_TASK: _ClassVar[WaterfallView.Span.Kind]
        KIND_UNSPECIFIED: WaterfallView.Span.Kind
        KIND_AGENT: WaterfallView.Span.Kind
        KIND_RUN: WaterfallView.Span.Kind
        KIND_LLM: WaterfallView.Span.Kind
        KIND_TOOL: WaterfallView.Span.Kind
        KIND_TASK: WaterfallView.Span.Kind
        class State(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
            __slots__ = ()
            STATE_UNSPECIFIED: _ClassVar[WaterfallView.Span.State]
            STATE_RUNNING: _ClassVar[WaterfallView.Span.State]
            STATE_OK: _ClassVar[WaterfallView.Span.State]
            STATE_ERROR: _ClassVar[WaterfallView.Span.State]
        STATE_UNSPECIFIED: WaterfallView.Span.State
        STATE_RUNNING: WaterfallView.Span.State
        STATE_OK: WaterfallView.Span.State
        STATE_ERROR: WaterfallView.Span.State
        ID_FIELD_NUMBER: _ClassVar[int]
        PARENT_FIELD_NUMBER: _ClassVar[int]
        KIND_FIELD_NUMBER: _ClassVar[int]
        NAME_FIELD_NUMBER: _ClassVar[int]
        DETAIL_FIELD_NUMBER: _ClassVar[int]
        AGENT_FIELD_NUMBER: _ClassVar[int]
        MODEL_FIELD_NUMBER: _ClassVar[int]
        SERVICE_FIELD_NUMBER: _ClassVar[int]
        START_MS_FIELD_NUMBER: _ClassVar[int]
        END_MS_FIELD_NUMBER: _ClassVar[int]
        COST_USD_FIELD_NUMBER: _ClassVar[int]
        TOKENS_IN_FIELD_NUMBER: _ClassVar[int]
        TOKENS_OUT_FIELD_NUMBER: _ClassVar[int]
        TOKENS_CACHED_FIELD_NUMBER: _ClassVar[int]
        STATE_FIELD_NUMBER: _ClassVar[int]
        INPUT_FIELD_NUMBER: _ClassVar[int]
        OUTPUT_FIELD_NUMBER: _ClassVar[int]
        WITHHELD_FIELD_NUMBER: _ClassVar[int]
        id: str
        parent: str
        kind: WaterfallView.Span.Kind
        name: str
        detail: str
        agent: _people_pb2.MemberRef
        model: str
        service: str
        start_ms: int
        end_ms: int
        cost_usd: float
        tokens_in: int
        tokens_out: int
        tokens_cached: int
        state: WaterfallView.Span.State
        input: str
        output: str
        withheld: bool
        def __init__(self, id: _Optional[str] = ..., parent: _Optional[str] = ..., kind: _Optional[_Union[WaterfallView.Span.Kind, str]] = ..., name: _Optional[str] = ..., detail: _Optional[str] = ..., agent: _Optional[_Union[_people_pb2.MemberRef, _Mapping]] = ..., model: _Optional[str] = ..., service: _Optional[str] = ..., start_ms: _Optional[int] = ..., end_ms: _Optional[int] = ..., cost_usd: _Optional[float] = ..., tokens_in: _Optional[int] = ..., tokens_out: _Optional[int] = ..., tokens_cached: _Optional[int] = ..., state: _Optional[_Union[WaterfallView.Span.State, str]] = ..., input: _Optional[str] = ..., output: _Optional[str] = ..., withheld: _Optional[bool] = ...) -> None: ...
    TITLE_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    STARTED_FIELD_NUMBER: _ClassVar[int]
    TOTALS_FIELD_NUMBER: _ClassVar[int]
    COMPACT_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    SPANS_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    title: str
    state: WaterfallView.State
    started: _timestamp_pb2.Timestamp
    totals: WaterfallView.Totals
    compact: bool
    thread: _ids_pb2.ThreadId
    spans: _containers.RepeatedCompositeFieldContainer[WaterfallView.Span]
    machine: _ids_pb2.MachineId
    def __init__(self, title: _Optional[str] = ..., state: _Optional[_Union[WaterfallView.State, str]] = ..., started: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., totals: _Optional[_Union[WaterfallView.Totals, _Mapping]] = ..., compact: _Optional[bool] = ..., thread: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ..., spans: _Optional[_Iterable[_Union[WaterfallView.Span, _Mapping]]] = ..., machine: _Optional[_Union[_ids_pb2.MachineId, _Mapping]] = ...) -> None: ...
