import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.protobuf import duration_pb2 as _duration_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from google.type import date_pb2 as _date_pb2
from pointman.v1 import common_pb2 as _common_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from pointman.v1 import usage_pb2 as _usage_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class GetUsageRequest(_message.Message):
    __slots__ = ("workspace", "days", "tz")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    DAYS_FIELD_NUMBER: _ClassVar[int]
    TZ_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    days: int
    tz: int
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., days: _Optional[int] = ..., tz: _Optional[int] = ...) -> None: ...

class GetUsageResponse(_message.Message):
    __slots__ = ("usage", "linked")
    USAGE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    usage: _usage_pb2.Usage
    linked: _common_pb2.Linked
    def __init__(self, usage: _Optional[_Union[_usage_pb2.Usage, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class GetTelemetryRequest(_message.Message):
    __slots__ = ("workspace", "days", "tz", "group_by")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    DAYS_FIELD_NUMBER: _ClassVar[int]
    TZ_FIELD_NUMBER: _ClassVar[int]
    GROUP_BY_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    days: int
    tz: int
    group_by: str
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., days: _Optional[int] = ..., tz: _Optional[int] = ..., group_by: _Optional[str] = ...) -> None: ...

class GetTelemetryResponse(_message.Message):
    __slots__ = ("telemetry",)
    TELEMETRY_FIELD_NUMBER: _ClassVar[int]
    telemetry: _usage_pb2.Telemetry
    def __init__(self, telemetry: _Optional[_Union[_usage_pb2.Telemetry, _Mapping]] = ...) -> None: ...

class UpdateTelemetryLayoutRequest(_message.Message):
    __slots__ = ("workspace", "panels")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PANELS_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    panels: _containers.RepeatedCompositeFieldContainer[_usage_pb2.PanelPlace]
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., panels: _Optional[_Iterable[_Union[_usage_pb2.PanelPlace, _Mapping]]] = ...) -> None: ...

class UpdateTelemetryLayoutResponse(_message.Message):
    __slots__ = ("telemetry_layout",)
    TELEMETRY_LAYOUT_FIELD_NUMBER: _ClassVar[int]
    telemetry_layout: _usage_pb2.TelemetryLayout
    def __init__(self, telemetry_layout: _Optional[_Union[_usage_pb2.TelemetryLayout, _Mapping]] = ...) -> None: ...

class ListTelemetryEventsRequest(_message.Message):
    __slots__ = ("workspace", "events", "from_day", "to_day", "tz")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    EVENTS_FIELD_NUMBER: _ClassVar[int]
    FROM_DAY_FIELD_NUMBER: _ClassVar[int]
    TO_DAY_FIELD_NUMBER: _ClassVar[int]
    TZ_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    events: str
    from_day: _date_pb2.Date
    to_day: _date_pb2.Date
    tz: int
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., events: _Optional[str] = ..., from_day: _Optional[_Union[_date_pb2.Date, _Mapping]] = ..., to_day: _Optional[_Union[_date_pb2.Date, _Mapping]] = ..., tz: _Optional[int] = ...) -> None: ...

class ListTelemetryEventsResponse(_message.Message):
    __slots__ = ("telemetry_events",)
    TELEMETRY_EVENTS_FIELD_NUMBER: _ClassVar[int]
    telemetry_events: _containers.RepeatedCompositeFieldContainer[_usage_pb2.TelemetryEvent]
    def __init__(self, telemetry_events: _Optional[_Iterable[_Union[_usage_pb2.TelemetryEvent, _Mapping]]] = ...) -> None: ...

class RecordTimingsRequest(_message.Message):
    __slots__ = ("workspace", "device", "app", "build", "items")
    class Item(_message.Message):
        __slots__ = ("name", "took", "origin", "detail", "at")
        NAME_FIELD_NUMBER: _ClassVar[int]
        TOOK_FIELD_NUMBER: _ClassVar[int]
        ORIGIN_FIELD_NUMBER: _ClassVar[int]
        DETAIL_FIELD_NUMBER: _ClassVar[int]
        AT_FIELD_NUMBER: _ClassVar[int]
        name: str
        took: _duration_pb2.Duration
        origin: str
        detail: str
        at: _timestamp_pb2.Timestamp
        def __init__(self, name: _Optional[str] = ..., took: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ..., origin: _Optional[str] = ..., detail: _Optional[str] = ..., at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    DEVICE_FIELD_NUMBER: _ClassVar[int]
    APP_FIELD_NUMBER: _ClassVar[int]
    BUILD_FIELD_NUMBER: _ClassVar[int]
    ITEMS_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    device: str
    app: _usage_pb2.TimingApp
    build: str
    items: _containers.RepeatedCompositeFieldContainer[RecordTimingsRequest.Item]
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., device: _Optional[str] = ..., app: _Optional[_Union[_usage_pb2.TimingApp, str]] = ..., build: _Optional[str] = ..., items: _Optional[_Iterable[_Union[RecordTimingsRequest.Item, _Mapping]]] = ...) -> None: ...

class RecordTimingsResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class ListTimingsRequest(_message.Message):
    __slots__ = ("workspace", "name", "since", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    SINCE_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    name: str
    since: _timestamp_pb2.Timestamp
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., name: _Optional[str] = ..., since: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListTimingsResponse(_message.Message):
    __slots__ = ("timings", "linked", "page")
    TIMINGS_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    timings: _containers.RepeatedCompositeFieldContainer[_usage_pb2.Timing]
    linked: _common_pb2.Linked
    page: _common_pb2.PageInfo
    def __init__(self, timings: _Optional[_Iterable[_Union[_usage_pb2.Timing, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...
