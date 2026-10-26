import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.api import field_behavior_pb2 as _field_behavior_pb2
from google.api import resource_pb2 as _resource_pb2
from google.protobuf import struct_pb2 as _struct_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import blocks_pb2 as _blocks_pb2
from pointman.v1 import ids_pb2 as _ids_pb2
from pointman.v1 import people_pb2 as _people_pb2
from pointman.v1 import traces_pb2 as _traces_pb2
from pointman.v1 import waterfall_pb2 as _waterfall_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class PaneFormat(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    PANE_FORMAT_UNSPECIFIED: _ClassVar[PaneFormat]
    PANE_FORMAT_BLOCKS: _ClassVar[PaneFormat]
    PANE_FORMAT_BOARD: _ClassVar[PaneFormat]
    PANE_FORMAT_PAGE: _ClassVar[PaneFormat]
    PANE_FORMAT_VIDEO: _ClassVar[PaneFormat]
    PANE_FORMAT_CALL: _ClassVar[PaneFormat]
PANE_FORMAT_UNSPECIFIED: PaneFormat
PANE_FORMAT_BLOCKS: PaneFormat
PANE_FORMAT_BOARD: PaneFormat
PANE_FORMAT_PAGE: PaneFormat
PANE_FORMAT_VIDEO: PaneFormat
PANE_FORMAT_CALL: PaneFormat

class Pane(_message.Message):
    __slots__ = ("id", "extension", "open", "machine", "state", "format", "title", "opened_by", "opened_at", "closed_at", "close_reason", "snapshot", "group")
    class State(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STATE_UNSPECIFIED: _ClassVar[Pane.State]
        STATE_OPENING: _ClassVar[Pane.State]
        STATE_OPEN: _ClassVar[Pane.State]
        STATE_AWAY: _ClassVar[Pane.State]
        STATE_CLOSED: _ClassVar[Pane.State]
    STATE_UNSPECIFIED: Pane.State
    STATE_OPENING: Pane.State
    STATE_OPEN: Pane.State
    STATE_AWAY: Pane.State
    STATE_CLOSED: Pane.State
    class Snapshot(_message.Message):
        __slots__ = ("format", "title", "as_of", "blocks", "board")
        FORMAT_FIELD_NUMBER: _ClassVar[int]
        TITLE_FIELD_NUMBER: _ClassVar[int]
        AS_OF_FIELD_NUMBER: _ClassVar[int]
        BLOCKS_FIELD_NUMBER: _ClassVar[int]
        BOARD_FIELD_NUMBER: _ClassVar[int]
        format: PaneFormat
        title: str
        as_of: _timestamp_pb2.Timestamp
        blocks: _containers.RepeatedCompositeFieldContainer[_blocks_pb2.Block]
        board: _struct_pb2.Struct
        def __init__(self, format: _Optional[_Union[PaneFormat, str]] = ..., title: _Optional[str] = ..., as_of: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., blocks: _Optional[_Iterable[_Union[_blocks_pb2.Block, _Mapping]]] = ..., board: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ...) -> None: ...
    ID_FIELD_NUMBER: _ClassVar[int]
    EXTENSION_FIELD_NUMBER: _ClassVar[int]
    OPEN_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    FORMAT_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    OPENED_BY_FIELD_NUMBER: _ClassVar[int]
    OPENED_AT_FIELD_NUMBER: _ClassVar[int]
    CLOSED_AT_FIELD_NUMBER: _ClassVar[int]
    CLOSE_REASON_FIELD_NUMBER: _ClassVar[int]
    SNAPSHOT_FIELD_NUMBER: _ClassVar[int]
    GROUP_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.PaneId
    extension: str
    open: str
    machine: _ids_pb2.MachineId
    state: Pane.State
    format: PaneFormat
    title: str
    opened_by: _ids_pb2.MemberId
    opened_at: _timestamp_pb2.Timestamp
    closed_at: _timestamp_pb2.Timestamp
    close_reason: str
    snapshot: Pane.Snapshot
    group: _containers.RepeatedCompositeFieldContainer[Pane]
    def __init__(self, id: _Optional[_Union[_ids_pb2.PaneId, _Mapping]] = ..., extension: _Optional[str] = ..., open: _Optional[str] = ..., machine: _Optional[_Union[_ids_pb2.MachineId, _Mapping]] = ..., state: _Optional[_Union[Pane.State, str]] = ..., format: _Optional[_Union[PaneFormat, str]] = ..., title: _Optional[str] = ..., opened_by: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., opened_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., closed_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., close_reason: _Optional[str] = ..., snapshot: _Optional[_Union[Pane.Snapshot, _Mapping]] = ..., group: _Optional[_Iterable[_Union[Pane, _Mapping]]] = ...) -> None: ...

class PaneSummary(_message.Message):
    __slots__ = ("id", "extension", "open", "title", "state", "machine")
    ID_FIELD_NUMBER: _ClassVar[int]
    EXTENSION_FIELD_NUMBER: _ClassVar[int]
    OPEN_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.PaneId
    extension: _ids_pb2.ExtensionId
    open: str
    title: str
    state: Pane.State
    machine: _ids_pb2.MachineId
    def __init__(self, id: _Optional[_Union[_ids_pb2.PaneId, _Mapping]] = ..., extension: _Optional[_Union[_ids_pb2.ExtensionId, _Mapping]] = ..., open: _Optional[str] = ..., title: _Optional[str] = ..., state: _Optional[_Union[Pane.State, str]] = ..., machine: _Optional[_Union[_ids_pb2.MachineId, _Mapping]] = ...) -> None: ...

class PaneContext(_message.Message):
    __slots__ = ("thread", "item", "agent", "post", "file", "path", "line", "end")
    THREAD_FIELD_NUMBER: _ClassVar[int]
    ITEM_FIELD_NUMBER: _ClassVar[int]
    AGENT_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    FILE_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    LINE_FIELD_NUMBER: _ClassVar[int]
    END_FIELD_NUMBER: _ClassVar[int]
    thread: _ids_pb2.ThreadId
    item: str
    agent: _people_pb2.MemberRef
    post: _ids_pb2.PostId
    file: _ids_pb2.FileId
    path: str
    line: int
    end: int
    def __init__(self, thread: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ..., item: _Optional[str] = ..., agent: _Optional[_Union[_people_pb2.MemberRef, _Mapping]] = ..., post: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ..., file: _Optional[_Union[_ids_pb2.FileId, _Mapping]] = ..., path: _Optional[str] = ..., line: _Optional[int] = ..., end: _Optional[int] = ...) -> None: ...

class PaneDevice(_message.Message):
    __slots__ = ("id", "name", "shares")
    ID_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    SHARES_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.DeviceId
    name: str
    shares: bool
    def __init__(self, id: _Optional[_Union[_ids_pb2.DeviceId, _Mapping]] = ..., name: _Optional[str] = ..., shares: _Optional[bool] = ...) -> None: ...

class PaneLayout(_message.Message):
    __slots__ = ("version", "windows", "updated_at", "updated_by", "device")
    class Window(_message.Message):
        __slots__ = ("tabs", "tab")
        TABS_FIELD_NUMBER: _ClassVar[int]
        TAB_FIELD_NUMBER: _ClassVar[int]
        tabs: _containers.RepeatedCompositeFieldContainer[PaneLayout.Tab]
        tab: int
        def __init__(self, tabs: _Optional[_Iterable[_Union[PaneLayout.Tab, _Mapping]]] = ..., tab: _Optional[int] = ...) -> None: ...
    class Tab(_message.Message):
        __slots__ = ("title", "root")
        TITLE_FIELD_NUMBER: _ClassVar[int]
        ROOT_FIELD_NUMBER: _ClassVar[int]
        title: str
        root: PaneLayout.Node
        def __init__(self, title: _Optional[str] = ..., root: _Optional[_Union[PaneLayout.Node, _Mapping]] = ...) -> None: ...
    class Node(_message.Message):
        __slots__ = ("split", "pane")
        SPLIT_FIELD_NUMBER: _ClassVar[int]
        PANE_FIELD_NUMBER: _ClassVar[int]
        split: PaneLayout.Split
        pane: _struct_pb2.Struct
        def __init__(self, split: _Optional[_Union[PaneLayout.Split, _Mapping]] = ..., pane: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ...) -> None: ...
    class Split(_message.Message):
        __slots__ = ("axis", "ratio", "children")
        class Axis(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
            __slots__ = ()
            AXIS_UNSPECIFIED: _ClassVar[PaneLayout.Split.Axis]
            AXIS_H: _ClassVar[PaneLayout.Split.Axis]
            AXIS_V: _ClassVar[PaneLayout.Split.Axis]
        AXIS_UNSPECIFIED: PaneLayout.Split.Axis
        AXIS_H: PaneLayout.Split.Axis
        AXIS_V: PaneLayout.Split.Axis
        AXIS_FIELD_NUMBER: _ClassVar[int]
        RATIO_FIELD_NUMBER: _ClassVar[int]
        CHILDREN_FIELD_NUMBER: _ClassVar[int]
        axis: PaneLayout.Split.Axis
        ratio: float
        children: _containers.RepeatedCompositeFieldContainer[PaneLayout.Node]
        def __init__(self, axis: _Optional[_Union[PaneLayout.Split.Axis, str]] = ..., ratio: _Optional[float] = ..., children: _Optional[_Iterable[_Union[PaneLayout.Node, _Mapping]]] = ...) -> None: ...
    VERSION_FIELD_NUMBER: _ClassVar[int]
    WINDOWS_FIELD_NUMBER: _ClassVar[int]
    UPDATED_AT_FIELD_NUMBER: _ClassVar[int]
    UPDATED_BY_FIELD_NUMBER: _ClassVar[int]
    DEVICE_FIELD_NUMBER: _ClassVar[int]
    version: int
    windows: _containers.RepeatedCompositeFieldContainer[PaneLayout.Window]
    updated_at: _timestamp_pb2.Timestamp
    updated_by: _ids_pb2.MemberId
    device: PaneDevice
    def __init__(self, version: _Optional[int] = ..., windows: _Optional[_Iterable[_Union[PaneLayout.Window, _Mapping]]] = ..., updated_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., updated_by: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., device: _Optional[_Union[PaneDevice, _Mapping]] = ...) -> None: ...

class PaneContent(_message.Message):
    __slots__ = ("blocks", "board")
    BLOCKS_FIELD_NUMBER: _ClassVar[int]
    BOARD_FIELD_NUMBER: _ClassVar[int]
    blocks: _containers.RepeatedCompositeFieldContainer[_blocks_pb2.Block]
    board: _struct_pb2.Struct
    def __init__(self, blocks: _Optional[_Iterable[_Union[_blocks_pb2.Block, _Mapping]]] = ..., board: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ...) -> None: ...

class PaneEdit(_message.Message):
    __slots__ = ("insert", "replace", "remove", "move", "put_items", "remove_items")
    class Insert(_message.Message):
        __slots__ = ("block", "parent", "after")
        BLOCK_FIELD_NUMBER: _ClassVar[int]
        PARENT_FIELD_NUMBER: _ClassVar[int]
        AFTER_FIELD_NUMBER: _ClassVar[int]
        block: _blocks_pb2.Block
        parent: str
        after: str
        def __init__(self, block: _Optional[_Union[_blocks_pb2.Block, _Mapping]] = ..., parent: _Optional[str] = ..., after: _Optional[str] = ...) -> None: ...
    class Replace(_message.Message):
        __slots__ = ("block", "keep_items")
        BLOCK_FIELD_NUMBER: _ClassVar[int]
        KEEP_ITEMS_FIELD_NUMBER: _ClassVar[int]
        block: _blocks_pb2.Block
        keep_items: bool
        def __init__(self, block: _Optional[_Union[_blocks_pb2.Block, _Mapping]] = ..., keep_items: _Optional[bool] = ...) -> None: ...
    class Move(_message.Message):
        __slots__ = ("block", "parent", "after")
        BLOCK_FIELD_NUMBER: _ClassVar[int]
        PARENT_FIELD_NUMBER: _ClassVar[int]
        AFTER_FIELD_NUMBER: _ClassVar[int]
        block: str
        parent: str
        after: str
        def __init__(self, block: _Optional[str] = ..., parent: _Optional[str] = ..., after: _Optional[str] = ...) -> None: ...
    class Items(_message.Message):
        __slots__ = ("block", "items")
        BLOCK_FIELD_NUMBER: _ClassVar[int]
        ITEMS_FIELD_NUMBER: _ClassVar[int]
        block: str
        items: _containers.RepeatedCompositeFieldContainer[PaneEdit.Item]
        def __init__(self, block: _Optional[str] = ..., items: _Optional[_Iterable[_Union[PaneEdit.Item, _Mapping]]] = ...) -> None: ...
    class ItemIds(_message.Message):
        __slots__ = ("block", "ids")
        BLOCK_FIELD_NUMBER: _ClassVar[int]
        IDS_FIELD_NUMBER: _ClassVar[int]
        block: str
        ids: _containers.RepeatedScalarFieldContainer[str]
        def __init__(self, block: _Optional[str] = ..., ids: _Optional[_Iterable[str]] = ...) -> None: ...
    class Item(_message.Message):
        __slots__ = ("list", "row", "span", "trace", "board")
        LIST_FIELD_NUMBER: _ClassVar[int]
        ROW_FIELD_NUMBER: _ClassVar[int]
        SPAN_FIELD_NUMBER: _ClassVar[int]
        TRACE_FIELD_NUMBER: _ClassVar[int]
        BOARD_FIELD_NUMBER: _ClassVar[int]
        list: _blocks_pb2.List.Item
        row: PaneEdit.Row
        span: _waterfall_pb2.WaterfallView.Span
        trace: _traces_pb2.TracesView.Row
        board: _struct_pb2.Struct
        def __init__(self, list: _Optional[_Union[_blocks_pb2.List.Item, _Mapping]] = ..., row: _Optional[_Union[PaneEdit.Row, _Mapping]] = ..., span: _Optional[_Union[_waterfall_pb2.WaterfallView.Span, _Mapping]] = ..., trace: _Optional[_Union[_traces_pb2.TracesView.Row, _Mapping]] = ..., board: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ...) -> None: ...
    class Row(_message.Message):
        __slots__ = ("id", "cells")
        ID_FIELD_NUMBER: _ClassVar[int]
        CELLS_FIELD_NUMBER: _ClassVar[int]
        id: str
        cells: _struct_pb2.ListValue
        def __init__(self, id: _Optional[str] = ..., cells: _Optional[_Union[_struct_pb2.ListValue, _Mapping]] = ...) -> None: ...
    INSERT_FIELD_NUMBER: _ClassVar[int]
    REPLACE_FIELD_NUMBER: _ClassVar[int]
    REMOVE_FIELD_NUMBER: _ClassVar[int]
    MOVE_FIELD_NUMBER: _ClassVar[int]
    PUT_ITEMS_FIELD_NUMBER: _ClassVar[int]
    REMOVE_ITEMS_FIELD_NUMBER: _ClassVar[int]
    insert: PaneEdit.Insert
    replace: PaneEdit.Replace
    remove: str
    move: PaneEdit.Move
    put_items: PaneEdit.Items
    remove_items: PaneEdit.ItemIds
    def __init__(self, insert: _Optional[_Union[PaneEdit.Insert, _Mapping]] = ..., replace: _Optional[_Union[PaneEdit.Replace, _Mapping]] = ..., remove: _Optional[str] = ..., move: _Optional[_Union[PaneEdit.Move, _Mapping]] = ..., put_items: _Optional[_Union[PaneEdit.Items, _Mapping]] = ..., remove_items: _Optional[_Union[PaneEdit.ItemIds, _Mapping]] = ...) -> None: ...

class PaneInput(_message.Message):
    __slots__ = ("kind", "fields")
    KIND_FIELD_NUMBER: _ClassVar[int]
    FIELDS_FIELD_NUMBER: _ClassVar[int]
    kind: str
    fields: _struct_pb2.Struct
    def __init__(self, kind: _Optional[str] = ..., fields: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ...) -> None: ...
