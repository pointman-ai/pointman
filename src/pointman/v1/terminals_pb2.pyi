import datetime

from google.api import field_behavior_pb2 as _field_behavior_pb2
from google.api import resource_pb2 as _resource_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import ids_pb2 as _ids_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class Question(_message.Message):
    __slots__ = ("id", "text", "kind", "options", "state", "answered_by", "answer", "answered_at", "machine", "pane")
    class Kind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        KIND_UNSPECIFIED: _ClassVar[Question.Kind]
        KIND_PERMISSION: _ClassVar[Question.Kind]
        KIND_QUESTION: _ClassVar[Question.Kind]
    KIND_UNSPECIFIED: Question.Kind
    KIND_PERMISSION: Question.Kind
    KIND_QUESTION: Question.Kind
    class State(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STATE_UNSPECIFIED: _ClassVar[Question.State]
        STATE_OPEN: _ClassVar[Question.State]
        STATE_ANSWERED: _ClassVar[Question.State]
        STATE_GONE: _ClassVar[Question.State]
    STATE_UNSPECIFIED: Question.State
    STATE_OPEN: Question.State
    STATE_ANSWERED: Question.State
    STATE_GONE: Question.State
    class Option(_message.Message):
        __slots__ = ("key", "label")
        KEY_FIELD_NUMBER: _ClassVar[int]
        LABEL_FIELD_NUMBER: _ClassVar[int]
        key: str
        label: str
        def __init__(self, key: _Optional[str] = ..., label: _Optional[str] = ...) -> None: ...
    ID_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    OPTIONS_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    ANSWERED_BY_FIELD_NUMBER: _ClassVar[int]
    ANSWER_FIELD_NUMBER: _ClassVar[int]
    ANSWERED_AT_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    PANE_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.QuestionId
    text: str
    kind: Question.Kind
    options: _containers.RepeatedCompositeFieldContainer[Question.Option]
    state: Question.State
    answered_by: _ids_pb2.MemberId
    answer: str
    answered_at: _timestamp_pb2.Timestamp
    machine: _ids_pb2.MachineId
    pane: str
    def __init__(self, id: _Optional[_Union[_ids_pb2.QuestionId, _Mapping]] = ..., text: _Optional[str] = ..., kind: _Optional[_Union[Question.Kind, str]] = ..., options: _Optional[_Iterable[_Union[Question.Option, _Mapping]]] = ..., state: _Optional[_Union[Question.State, str]] = ..., answered_by: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., answer: _Optional[str] = ..., answered_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., machine: _Optional[_Union[_ids_pb2.MachineId, _Mapping]] = ..., pane: _Optional[str] = ...) -> None: ...

class Terminal(_message.Message):
    __slots__ = ("id", "machine", "kind", "agent", "folder", "command", "opened_at", "device")
    class Kind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        KIND_UNSPECIFIED: _ClassVar[Terminal.Kind]
        KIND_SESSION: _ClassVar[Terminal.Kind]
        KIND_SHELL: _ClassVar[Terminal.Kind]
    KIND_UNSPECIFIED: Terminal.Kind
    KIND_SESSION: Terminal.Kind
    KIND_SHELL: Terminal.Kind
    class DriverMode(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        DRIVER_MODE_UNSPECIFIED: _ClassVar[Terminal.DriverMode]
        DRIVER_MODE_READ: _ClassVar[Terminal.DriverMode]
        DRIVER_MODE_TYPE: _ClassVar[Terminal.DriverMode]
    DRIVER_MODE_UNSPECIFIED: Terminal.DriverMode
    DRIVER_MODE_READ: Terminal.DriverMode
    DRIVER_MODE_TYPE: Terminal.DriverMode
    class Device(_message.Message):
        __slots__ = ("id", "name", "current")
        ID_FIELD_NUMBER: _ClassVar[int]
        NAME_FIELD_NUMBER: _ClassVar[int]
        CURRENT_FIELD_NUMBER: _ClassVar[int]
        id: _ids_pb2.DeviceId
        name: str
        current: bool
        def __init__(self, id: _Optional[_Union[_ids_pb2.DeviceId, _Mapping]] = ..., name: _Optional[str] = ..., current: _Optional[bool] = ...) -> None: ...
    ID_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    AGENT_FIELD_NUMBER: _ClassVar[int]
    FOLDER_FIELD_NUMBER: _ClassVar[int]
    COMMAND_FIELD_NUMBER: _ClassVar[int]
    OPENED_AT_FIELD_NUMBER: _ClassVar[int]
    DEVICE_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.TerminalId
    machine: _ids_pb2.MachineId
    kind: Terminal.Kind
    agent: _ids_pb2.MemberId
    folder: str
    command: str
    opened_at: _timestamp_pb2.Timestamp
    device: Terminal.Device
    def __init__(self, id: _Optional[_Union[_ids_pb2.TerminalId, _Mapping]] = ..., machine: _Optional[_Union[_ids_pb2.MachineId, _Mapping]] = ..., kind: _Optional[_Union[Terminal.Kind, str]] = ..., agent: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., folder: _Optional[str] = ..., command: _Optional[str] = ..., opened_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., device: _Optional[_Union[Terminal.Device, _Mapping]] = ...) -> None: ...

class TerminalSummary(_message.Message):
    __slots__ = ("id", "machine", "kind", "agent", "folder", "live", "device")
    ID_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    AGENT_FIELD_NUMBER: _ClassVar[int]
    FOLDER_FIELD_NUMBER: _ClassVar[int]
    LIVE_FIELD_NUMBER: _ClassVar[int]
    DEVICE_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.TerminalId
    machine: _ids_pb2.MachineId
    kind: Terminal.Kind
    agent: _ids_pb2.MemberId
    folder: str
    live: bool
    device: Terminal.Device
    def __init__(self, id: _Optional[_Union[_ids_pb2.TerminalId, _Mapping]] = ..., machine: _Optional[_Union[_ids_pb2.MachineId, _Mapping]] = ..., kind: _Optional[_Union[Terminal.Kind, str]] = ..., agent: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., folder: _Optional[str] = ..., live: _Optional[bool] = ..., device: _Optional[_Union[Terminal.Device, _Mapping]] = ...) -> None: ...
