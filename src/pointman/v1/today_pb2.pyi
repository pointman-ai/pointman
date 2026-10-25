import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.api import field_behavior_pb2 as _field_behavior_pb2
from google.api import resource_pb2 as _resource_pb2
from google.protobuf import struct_pb2 as _struct_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from google.type import date_pb2 as _date_pb2
from pointman.v1 import blocks_pb2 as _blocks_pb2
from pointman.v1 import ids_pb2 as _ids_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class Todo(_message.Message):
    __slots__ = ("id", "text", "link", "position", "created_at", "done_at")
    ID_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    LINK_FIELD_NUMBER: _ClassVar[int]
    POSITION_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_FIELD_NUMBER: _ClassVar[int]
    DONE_AT_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.TodoId
    text: str
    link: str
    position: float
    created_at: _timestamp_pb2.Timestamp
    done_at: _timestamp_pb2.Timestamp
    def __init__(self, id: _Optional[_Union[_ids_pb2.TodoId, _Mapping]] = ..., text: _Optional[str] = ..., link: _Optional[str] = ..., position: _Optional[float] = ..., created_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., done_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...

class TodoDay(_message.Message):
    __slots__ = ("day", "done", "open")
    DAY_FIELD_NUMBER: _ClassVar[int]
    DONE_FIELD_NUMBER: _ClassVar[int]
    OPEN_FIELD_NUMBER: _ClassVar[int]
    day: _date_pb2.Date
    done: int
    open: int
    def __init__(self, day: _Optional[_Union[_date_pb2.Date, _Mapping]] = ..., done: _Optional[int] = ..., open: _Optional[int] = ...) -> None: ...

class Today(_message.Message):
    __slots__ = ("day", "version", "sections")
    DAY_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    SECTIONS_FIELD_NUMBER: _ClassVar[int]
    day: _date_pb2.Date
    version: _ids_pb2.EventId
    sections: _containers.RepeatedCompositeFieldContainer[TodaySection]
    def __init__(self, day: _Optional[_Union[_date_pb2.Date, _Mapping]] = ..., version: _Optional[_Union[_ids_pb2.EventId, _Mapping]] = ..., sections: _Optional[_Iterable[_Union[TodaySection, _Mapping]]] = ...) -> None: ...

class TodaySection(_message.Message):
    __slots__ = ("id", "title", "blocks", "pane")
    ID_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    BLOCKS_FIELD_NUMBER: _ClassVar[int]
    PANE_FIELD_NUMBER: _ClassVar[int]
    id: str
    title: str
    blocks: _containers.RepeatedCompositeFieldContainer[_blocks_pb2.Block]
    pane: TodayPane
    def __init__(self, id: _Optional[str] = ..., title: _Optional[str] = ..., blocks: _Optional[_Iterable[_Union[_blocks_pb2.Block, _Mapping]]] = ..., pane: _Optional[_Union[TodayPane, _Mapping]] = ...) -> None: ...

class TodayPane(_message.Message):
    __slots__ = ("extension", "pane", "target")
    EXTENSION_FIELD_NUMBER: _ClassVar[int]
    PANE_FIELD_NUMBER: _ClassVar[int]
    TARGET_FIELD_NUMBER: _ClassVar[int]
    extension: _ids_pb2.ExtensionId
    pane: str
    target: _struct_pb2.Struct
    def __init__(self, extension: _Optional[_Union[_ids_pb2.ExtensionId, _Mapping]] = ..., pane: _Optional[str] = ..., target: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ...) -> None: ...

class TodayAvailable(_message.Message):
    __slots__ = ("id", "title", "extension")
    ID_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    EXTENSION_FIELD_NUMBER: _ClassVar[int]
    id: str
    title: str
    extension: _ids_pb2.ExtensionId
    def __init__(self, id: _Optional[str] = ..., title: _Optional[str] = ..., extension: _Optional[_Union[_ids_pb2.ExtensionId, _Mapping]] = ...) -> None: ...
