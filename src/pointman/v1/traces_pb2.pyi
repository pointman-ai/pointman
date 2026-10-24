import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import ids_pb2 as _ids_pb2
from pointman.v1 import people_pb2 as _people_pb2
from pointman.v1 import waterfall_pb2 as _waterfall_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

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
