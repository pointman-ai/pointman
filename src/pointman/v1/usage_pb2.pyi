import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.api import field_behavior_pb2 as _field_behavior_pb2
from google.api import resource_pb2 as _resource_pb2
from google.protobuf import duration_pb2 as _duration_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import blocks_pb2 as _blocks_pb2
from pointman.v1 import ids_pb2 as _ids_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class PanelSize(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    PANEL_SIZE_UNSPECIFIED: _ClassVar[PanelSize]
    PANEL_SIZE_SMALL: _ClassVar[PanelSize]
    PANEL_SIZE_MEDIUM: _ClassVar[PanelSize]
    PANEL_SIZE_FULL: _ClassVar[PanelSize]

class TimingApp(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    TIMING_APP_UNSPECIFIED: _ClassVar[TimingApp]
    TIMING_APP_IOS: _ClassVar[TimingApp]
    TIMING_APP_MAC: _ClassVar[TimingApp]
PANEL_SIZE_UNSPECIFIED: PanelSize
PANEL_SIZE_SMALL: PanelSize
PANEL_SIZE_MEDIUM: PanelSize
PANEL_SIZE_FULL: PanelSize
TIMING_APP_UNSPECIFIED: TimingApp
TIMING_APP_IOS: TimingApp
TIMING_APP_MAC: TimingApp

class UsageTally(_message.Message):
    __slots__ = ("input", "output", "cache_read", "cache_write", "turns", "active", "api_usd")
    INPUT_FIELD_NUMBER: _ClassVar[int]
    OUTPUT_FIELD_NUMBER: _ClassVar[int]
    CACHE_READ_FIELD_NUMBER: _ClassVar[int]
    CACHE_WRITE_FIELD_NUMBER: _ClassVar[int]
    TURNS_FIELD_NUMBER: _ClassVar[int]
    ACTIVE_FIELD_NUMBER: _ClassVar[int]
    API_USD_FIELD_NUMBER: _ClassVar[int]
    input: int
    output: int
    cache_read: int
    cache_write: int
    turns: int
    active: _duration_pb2.Duration
    api_usd: float
    def __init__(self, input: _Optional[int] = ..., output: _Optional[int] = ..., cache_read: _Optional[int] = ..., cache_write: _Optional[int] = ..., turns: _Optional[int] = ..., active: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ..., api_usd: _Optional[float] = ...) -> None: ...

class Usage(_message.Message):
    __slots__ = ("days", "since", "tokens", "runs", "messages", "notes", "charts")
    class Tokens(_message.Message):
        __slots__ = ("total", "by_agent", "by_model", "by_machine", "by_tool", "by_day", "by_time", "unpriced", "prices_as_of")
        TOTAL_FIELD_NUMBER: _ClassVar[int]
        BY_AGENT_FIELD_NUMBER: _ClassVar[int]
        BY_MODEL_FIELD_NUMBER: _ClassVar[int]
        BY_MACHINE_FIELD_NUMBER: _ClassVar[int]
        BY_TOOL_FIELD_NUMBER: _ClassVar[int]
        BY_DAY_FIELD_NUMBER: _ClassVar[int]
        BY_TIME_FIELD_NUMBER: _ClassVar[int]
        UNPRICED_FIELD_NUMBER: _ClassVar[int]
        PRICES_AS_OF_FIELD_NUMBER: _ClassVar[int]
        total: UsageTally
        by_agent: _containers.RepeatedCompositeFieldContainer[Usage.Row]
        by_model: _containers.RepeatedCompositeFieldContainer[Usage.Row]
        by_machine: _containers.RepeatedCompositeFieldContainer[Usage.Row]
        by_tool: _containers.RepeatedCompositeFieldContainer[Usage.Row]
        by_day: _containers.RepeatedCompositeFieldContainer[Usage.Row]
        by_time: _containers.RepeatedCompositeFieldContainer[Usage.Row]
        unpriced: _containers.RepeatedScalarFieldContainer[str]
        prices_as_of: str
        def __init__(self, total: _Optional[_Union[UsageTally, _Mapping]] = ..., by_agent: _Optional[_Iterable[_Union[Usage.Row, _Mapping]]] = ..., by_model: _Optional[_Iterable[_Union[Usage.Row, _Mapping]]] = ..., by_machine: _Optional[_Iterable[_Union[Usage.Row, _Mapping]]] = ..., by_tool: _Optional[_Iterable[_Union[Usage.Row, _Mapping]]] = ..., by_day: _Optional[_Iterable[_Union[Usage.Row, _Mapping]]] = ..., by_time: _Optional[_Iterable[_Union[Usage.Row, _Mapping]]] = ..., unpriced: _Optional[_Iterable[str]] = ..., prices_as_of: _Optional[str] = ...) -> None: ...
    class Row(_message.Message):
        __slots__ = ("key", "tally")
        KEY_FIELD_NUMBER: _ClassVar[int]
        TALLY_FIELD_NUMBER: _ClassVar[int]
        key: str
        tally: UsageTally
        def __init__(self, key: _Optional[str] = ..., tally: _Optional[_Union[UsageTally, _Mapping]] = ...) -> None: ...
    class Runs(_message.Message):
        __slots__ = ("agent", "runs", "time", "failed")
        AGENT_FIELD_NUMBER: _ClassVar[int]
        RUNS_FIELD_NUMBER: _ClassVar[int]
        TIME_FIELD_NUMBER: _ClassVar[int]
        FAILED_FIELD_NUMBER: _ClassVar[int]
        agent: _ids_pb2.MemberId
        runs: int
        time: _duration_pb2.Duration
        failed: int
        def __init__(self, agent: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., runs: _Optional[int] = ..., time: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ..., failed: _Optional[int] = ...) -> None: ...
    class Messages(_message.Message):
        __slots__ = ("flows", "posts_by_day", "posts_by_time")
        class FlowsEntry(_message.Message):
            __slots__ = ("key", "value")
            KEY_FIELD_NUMBER: _ClassVar[int]
            VALUE_FIELD_NUMBER: _ClassVar[int]
            key: str
            value: int
            def __init__(self, key: _Optional[str] = ..., value: _Optional[int] = ...) -> None: ...
        class Posts(_message.Message):
            __slots__ = ("key", "by")
            class ByEntry(_message.Message):
                __slots__ = ("key", "value")
                KEY_FIELD_NUMBER: _ClassVar[int]
                VALUE_FIELD_NUMBER: _ClassVar[int]
                key: str
                value: int
                def __init__(self, key: _Optional[str] = ..., value: _Optional[int] = ...) -> None: ...
            KEY_FIELD_NUMBER: _ClassVar[int]
            BY_FIELD_NUMBER: _ClassVar[int]
            key: str
            by: _containers.ScalarMap[str, int]
            def __init__(self, key: _Optional[str] = ..., by: _Optional[_Mapping[str, int]] = ...) -> None: ...
        FLOWS_FIELD_NUMBER: _ClassVar[int]
        POSTS_BY_DAY_FIELD_NUMBER: _ClassVar[int]
        POSTS_BY_TIME_FIELD_NUMBER: _ClassVar[int]
        flows: _containers.ScalarMap[str, int]
        posts_by_day: _containers.RepeatedCompositeFieldContainer[Usage.Messages.Posts]
        posts_by_time: _containers.RepeatedCompositeFieldContainer[Usage.Messages.Posts]
        def __init__(self, flows: _Optional[_Mapping[str, int]] = ..., posts_by_day: _Optional[_Iterable[_Union[Usage.Messages.Posts, _Mapping]]] = ..., posts_by_time: _Optional[_Iterable[_Union[Usage.Messages.Posts, _Mapping]]] = ...) -> None: ...
    class NotesSpend(_message.Message):
        __slots__ = ("total", "by_day", "batch_price", "today_usd", "daily_usd")
        class Tally(_message.Message):
            __slots__ = ("batches", "spans", "input", "output", "cache_read", "cache_write", "usd")
            BATCHES_FIELD_NUMBER: _ClassVar[int]
            SPANS_FIELD_NUMBER: _ClassVar[int]
            INPUT_FIELD_NUMBER: _ClassVar[int]
            OUTPUT_FIELD_NUMBER: _ClassVar[int]
            CACHE_READ_FIELD_NUMBER: _ClassVar[int]
            CACHE_WRITE_FIELD_NUMBER: _ClassVar[int]
            USD_FIELD_NUMBER: _ClassVar[int]
            batches: int
            spans: int
            input: int
            output: int
            cache_read: int
            cache_write: int
            usd: float
            def __init__(self, batches: _Optional[int] = ..., spans: _Optional[int] = ..., input: _Optional[int] = ..., output: _Optional[int] = ..., cache_read: _Optional[int] = ..., cache_write: _Optional[int] = ..., usd: _Optional[float] = ...) -> None: ...
        class Day(_message.Message):
            __slots__ = ("day", "tally")
            DAY_FIELD_NUMBER: _ClassVar[int]
            TALLY_FIELD_NUMBER: _ClassVar[int]
            day: str
            tally: Usage.NotesSpend.Tally
            def __init__(self, day: _Optional[str] = ..., tally: _Optional[_Union[Usage.NotesSpend.Tally, _Mapping]] = ...) -> None: ...
        TOTAL_FIELD_NUMBER: _ClassVar[int]
        BY_DAY_FIELD_NUMBER: _ClassVar[int]
        BATCH_PRICE_FIELD_NUMBER: _ClassVar[int]
        TODAY_USD_FIELD_NUMBER: _ClassVar[int]
        DAILY_USD_FIELD_NUMBER: _ClassVar[int]
        total: Usage.NotesSpend.Tally
        by_day: _containers.RepeatedCompositeFieldContainer[Usage.NotesSpend.Day]
        batch_price: float
        today_usd: float
        daily_usd: float
        def __init__(self, total: _Optional[_Union[Usage.NotesSpend.Tally, _Mapping]] = ..., by_day: _Optional[_Iterable[_Union[Usage.NotesSpend.Day, _Mapping]]] = ..., batch_price: _Optional[float] = ..., today_usd: _Optional[float] = ..., daily_usd: _Optional[float] = ...) -> None: ...
    DAYS_FIELD_NUMBER: _ClassVar[int]
    SINCE_FIELD_NUMBER: _ClassVar[int]
    TOKENS_FIELD_NUMBER: _ClassVar[int]
    RUNS_FIELD_NUMBER: _ClassVar[int]
    MESSAGES_FIELD_NUMBER: _ClassVar[int]
    NOTES_FIELD_NUMBER: _ClassVar[int]
    CHARTS_FIELD_NUMBER: _ClassVar[int]
    days: int
    since: _timestamp_pb2.Timestamp
    tokens: Usage.Tokens
    runs: _containers.RepeatedCompositeFieldContainer[Usage.Runs]
    messages: Usage.Messages
    notes: Usage.NotesSpend
    charts: _containers.RepeatedCompositeFieldContainer[_blocks_pb2.Chart]
    def __init__(self, days: _Optional[int] = ..., since: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., tokens: _Optional[_Union[Usage.Tokens, _Mapping]] = ..., runs: _Optional[_Iterable[_Union[Usage.Runs, _Mapping]]] = ..., messages: _Optional[_Union[Usage.Messages, _Mapping]] = ..., notes: _Optional[_Union[Usage.NotesSpend, _Mapping]] = ..., charts: _Optional[_Iterable[_Union[_blocks_pb2.Chart, _Mapping]]] = ...) -> None: ...

class PanelPlace(_message.Message):
    __slots__ = ("panel", "size")
    PANEL_FIELD_NUMBER: _ClassVar[int]
    SIZE_FIELD_NUMBER: _ClassVar[int]
    panel: str
    size: PanelSize
    def __init__(self, panel: _Optional[str] = ..., size: _Optional[_Union[PanelSize, str]] = ...) -> None: ...

class Telemetry(_message.Message):
    __slots__ = ("days", "panels", "layout", "available")
    class Panel(_message.Message):
        __slots__ = ("panel", "size", "chart", "drill")
        PANEL_FIELD_NUMBER: _ClassVar[int]
        SIZE_FIELD_NUMBER: _ClassVar[int]
        CHART_FIELD_NUMBER: _ClassVar[int]
        DRILL_FIELD_NUMBER: _ClassVar[int]
        panel: str
        size: PanelSize
        chart: _blocks_pb2.Chart
        drill: str
        def __init__(self, panel: _Optional[str] = ..., size: _Optional[_Union[PanelSize, str]] = ..., chart: _Optional[_Union[_blocks_pb2.Chart, _Mapping]] = ..., drill: _Optional[str] = ...) -> None: ...
    class Available(_message.Message):
        __slots__ = ("panel", "title", "description", "size")
        PANEL_FIELD_NUMBER: _ClassVar[int]
        TITLE_FIELD_NUMBER: _ClassVar[int]
        DESCRIPTION_FIELD_NUMBER: _ClassVar[int]
        SIZE_FIELD_NUMBER: _ClassVar[int]
        panel: str
        title: str
        description: str
        size: PanelSize
        def __init__(self, panel: _Optional[str] = ..., title: _Optional[str] = ..., description: _Optional[str] = ..., size: _Optional[_Union[PanelSize, str]] = ...) -> None: ...
    DAYS_FIELD_NUMBER: _ClassVar[int]
    PANELS_FIELD_NUMBER: _ClassVar[int]
    LAYOUT_FIELD_NUMBER: _ClassVar[int]
    AVAILABLE_FIELD_NUMBER: _ClassVar[int]
    days: int
    panels: _containers.RepeatedCompositeFieldContainer[Telemetry.Panel]
    layout: _containers.RepeatedCompositeFieldContainer[PanelPlace]
    available: _containers.RepeatedCompositeFieldContainer[Telemetry.Available]
    def __init__(self, days: _Optional[int] = ..., panels: _Optional[_Iterable[_Union[Telemetry.Panel, _Mapping]]] = ..., layout: _Optional[_Iterable[_Union[PanelPlace, _Mapping]]] = ..., available: _Optional[_Iterable[_Union[Telemetry.Available, _Mapping]]] = ...) -> None: ...

class TelemetryLayout(_message.Message):
    __slots__ = ("panels",)
    PANELS_FIELD_NUMBER: _ClassVar[int]
    panels: _containers.RepeatedCompositeFieldContainer[PanelPlace]
    def __init__(self, panels: _Optional[_Iterable[_Union[PanelPlace, _Mapping]]] = ...) -> None: ...

class TelemetryEvent(_message.Message):
    __slots__ = ("at", "what", "agent", "by", "how", "machine", "folder", "thread", "old")
    class What(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        WHAT_UNSPECIFIED: _ClassVar[TelemetryEvent.What]
        WHAT_JOINED: _ClassVar[TelemetryEvent.What]
        WHAT_SPAWNED: _ClassVar[TelemetryEvent.What]
        WHAT_DESPAWNED: _ClassVar[TelemetryEvent.What]
        WHAT_RENAMED: _ClassVar[TelemetryEvent.What]
    WHAT_UNSPECIFIED: TelemetryEvent.What
    WHAT_JOINED: TelemetryEvent.What
    WHAT_SPAWNED: TelemetryEvent.What
    WHAT_DESPAWNED: TelemetryEvent.What
    WHAT_RENAMED: TelemetryEvent.What
    AT_FIELD_NUMBER: _ClassVar[int]
    WHAT_FIELD_NUMBER: _ClassVar[int]
    AGENT_FIELD_NUMBER: _ClassVar[int]
    BY_FIELD_NUMBER: _ClassVar[int]
    HOW_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    FOLDER_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    OLD_FIELD_NUMBER: _ClassVar[int]
    at: _timestamp_pb2.Timestamp
    what: TelemetryEvent.What
    agent: str
    by: str
    how: str
    machine: _ids_pb2.MachineId
    folder: str
    thread: _ids_pb2.ThreadId
    old: str
    def __init__(self, at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., what: _Optional[_Union[TelemetryEvent.What, str]] = ..., agent: _Optional[str] = ..., by: _Optional[str] = ..., how: _Optional[str] = ..., machine: _Optional[_Union[_ids_pb2.MachineId, _Mapping]] = ..., folder: _Optional[str] = ..., thread: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ..., old: _Optional[str] = ...) -> None: ...

class Timing(_message.Message):
    __slots__ = ("id", "name", "took", "origin", "detail", "at", "device", "app", "build", "member")
    ID_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    TOOK_FIELD_NUMBER: _ClassVar[int]
    ORIGIN_FIELD_NUMBER: _ClassVar[int]
    DETAIL_FIELD_NUMBER: _ClassVar[int]
    AT_FIELD_NUMBER: _ClassVar[int]
    DEVICE_FIELD_NUMBER: _ClassVar[int]
    APP_FIELD_NUMBER: _ClassVar[int]
    BUILD_FIELD_NUMBER: _ClassVar[int]
    MEMBER_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.TimingId
    name: str
    took: _duration_pb2.Duration
    origin: str
    detail: str
    at: _timestamp_pb2.Timestamp
    device: str
    app: TimingApp
    build: str
    member: _ids_pb2.MemberId
    def __init__(self, id: _Optional[_Union[_ids_pb2.TimingId, _Mapping]] = ..., name: _Optional[str] = ..., took: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ..., origin: _Optional[str] = ..., detail: _Optional[str] = ..., at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., device: _Optional[str] = ..., app: _Optional[_Union[TimingApp, str]] = ..., build: _Optional[str] = ..., member: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ...) -> None: ...
