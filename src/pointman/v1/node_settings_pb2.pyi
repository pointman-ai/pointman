import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.api import resource_pb2 as _resource_pb2
from google.protobuf import duration_pb2 as _duration_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class NodeSettings(_message.Message):
    __slots__ = ("disk_warn_gb", "disk_fail_gb", "keep_awake", "live_posts", "calls_warm", "calls_pictures")
    class CallsWarm(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        CALLS_WARM_UNSPECIFIED: _ClassVar[NodeSettings.CallsWarm]
        CALLS_WARM_INSTALLED: _ClassVar[NodeSettings.CallsWarm]
        CALLS_WARM_ALWAYS: _ClassVar[NodeSettings.CallsWarm]
        CALLS_WARM_NEVER: _ClassVar[NodeSettings.CallsWarm]
    CALLS_WARM_UNSPECIFIED: NodeSettings.CallsWarm
    CALLS_WARM_INSTALLED: NodeSettings.CallsWarm
    CALLS_WARM_ALWAYS: NodeSettings.CallsWarm
    CALLS_WARM_NEVER: NodeSettings.CallsWarm
    DISK_WARN_GB_FIELD_NUMBER: _ClassVar[int]
    DISK_FAIL_GB_FIELD_NUMBER: _ClassVar[int]
    KEEP_AWAKE_FIELD_NUMBER: _ClassVar[int]
    LIVE_POSTS_FIELD_NUMBER: _ClassVar[int]
    CALLS_WARM_FIELD_NUMBER: _ClassVar[int]
    CALLS_PICTURES_FIELD_NUMBER: _ClassVar[int]
    disk_warn_gb: float
    disk_fail_gb: float
    keep_awake: KeepAwake
    live_posts: bool
    calls_warm: NodeSettings.CallsWarm
    calls_pictures: _duration_pb2.Duration
    def __init__(self, disk_warn_gb: _Optional[float] = ..., disk_fail_gb: _Optional[float] = ..., keep_awake: _Optional[_Union[KeepAwake, _Mapping]] = ..., live_posts: _Optional[bool] = ..., calls_warm: _Optional[_Union[NodeSettings.CallsWarm, str]] = ..., calls_pictures: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ...) -> None: ...

class KeepAwake(_message.Message):
    __slots__ = ("mode", "linger", "windows", "on_battery", "stop_below_percent", "display", "session")
    class Mode(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        MODE_UNSPECIFIED: _ClassVar[KeepAwake.Mode]
        MODE_OFF: _ClassVar[KeepAwake.Mode]
        MODE_WORKING: _ClassVar[KeepAwake.Mode]
        MODE_ALWAYS: _ClassVar[KeepAwake.Mode]
        MODE_SCHEDULE: _ClassVar[KeepAwake.Mode]
    MODE_UNSPECIFIED: KeepAwake.Mode
    MODE_OFF: KeepAwake.Mode
    MODE_WORKING: KeepAwake.Mode
    MODE_ALWAYS: KeepAwake.Mode
    MODE_SCHEDULE: KeepAwake.Mode
    class Weekday(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        WEEKDAY_UNSPECIFIED: _ClassVar[KeepAwake.Weekday]
        WEEKDAY_MON: _ClassVar[KeepAwake.Weekday]
        WEEKDAY_TUE: _ClassVar[KeepAwake.Weekday]
        WEEKDAY_WED: _ClassVar[KeepAwake.Weekday]
        WEEKDAY_THU: _ClassVar[KeepAwake.Weekday]
        WEEKDAY_FRI: _ClassVar[KeepAwake.Weekday]
        WEEKDAY_SAT: _ClassVar[KeepAwake.Weekday]
        WEEKDAY_SUN: _ClassVar[KeepAwake.Weekday]
    WEEKDAY_UNSPECIFIED: KeepAwake.Weekday
    WEEKDAY_MON: KeepAwake.Weekday
    WEEKDAY_TUE: KeepAwake.Weekday
    WEEKDAY_WED: KeepAwake.Weekday
    WEEKDAY_THU: KeepAwake.Weekday
    WEEKDAY_FRI: KeepAwake.Weekday
    WEEKDAY_SAT: KeepAwake.Weekday
    WEEKDAY_SUN: KeepAwake.Weekday
    class Window(_message.Message):
        __slots__ = ("days", "to")
        DAYS_FIELD_NUMBER: _ClassVar[int]
        FROM_FIELD_NUMBER: _ClassVar[int]
        TO_FIELD_NUMBER: _ClassVar[int]
        days: _containers.RepeatedScalarFieldContainer[KeepAwake.Weekday]
        to: str
        def __init__(self, days: _Optional[_Iterable[_Union[KeepAwake.Weekday, str]]] = ..., to: _Optional[str] = ..., **kwargs) -> None: ...
    class Session(_message.Message):
        __slots__ = ("awake", "until", "by", "why")
        AWAKE_FIELD_NUMBER: _ClassVar[int]
        UNTIL_FIELD_NUMBER: _ClassVar[int]
        BY_FIELD_NUMBER: _ClassVar[int]
        WHY_FIELD_NUMBER: _ClassVar[int]
        awake: bool
        until: _timestamp_pb2.Timestamp
        by: _refs_pb2.MemberRef
        why: str
        def __init__(self, awake: _Optional[bool] = ..., until: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., why: _Optional[str] = ...) -> None: ...
    MODE_FIELD_NUMBER: _ClassVar[int]
    LINGER_FIELD_NUMBER: _ClassVar[int]
    WINDOWS_FIELD_NUMBER: _ClassVar[int]
    ON_BATTERY_FIELD_NUMBER: _ClassVar[int]
    STOP_BELOW_PERCENT_FIELD_NUMBER: _ClassVar[int]
    DISPLAY_FIELD_NUMBER: _ClassVar[int]
    SESSION_FIELD_NUMBER: _ClassVar[int]
    mode: KeepAwake.Mode
    linger: _duration_pb2.Duration
    windows: _containers.RepeatedCompositeFieldContainer[KeepAwake.Window]
    on_battery: bool
    stop_below_percent: int
    display: bool
    session: KeepAwake.Session
    def __init__(self, mode: _Optional[_Union[KeepAwake.Mode, str]] = ..., linger: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ..., windows: _Optional[_Iterable[_Union[KeepAwake.Window, _Mapping]]] = ..., on_battery: _Optional[bool] = ..., stop_below_percent: _Optional[int] = ..., display: _Optional[bool] = ..., session: _Optional[_Union[KeepAwake.Session, _Mapping]] = ...) -> None: ...

class KeepAwakeStatus(_message.Message):
    __slots__ = ("holding", "mode", "why", "blocked", "until", "assertions", "others", "hint")
    HOLDING_FIELD_NUMBER: _ClassVar[int]
    MODE_FIELD_NUMBER: _ClassVar[int]
    WHY_FIELD_NUMBER: _ClassVar[int]
    BLOCKED_FIELD_NUMBER: _ClassVar[int]
    UNTIL_FIELD_NUMBER: _ClassVar[int]
    ASSERTIONS_FIELD_NUMBER: _ClassVar[int]
    OTHERS_FIELD_NUMBER: _ClassVar[int]
    HINT_FIELD_NUMBER: _ClassVar[int]
    holding: bool
    mode: KeepAwake.Mode
    why: str
    blocked: str
    until: _timestamp_pb2.Timestamp
    assertions: _containers.RepeatedScalarFieldContainer[str]
    others: _containers.RepeatedScalarFieldContainer[str]
    hint: str
    def __init__(self, holding: _Optional[bool] = ..., mode: _Optional[_Union[KeepAwake.Mode, str]] = ..., why: _Optional[str] = ..., blocked: _Optional[str] = ..., until: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., assertions: _Optional[_Iterable[str]] = ..., others: _Optional[_Iterable[str]] = ..., hint: _Optional[str] = ...) -> None: ...
