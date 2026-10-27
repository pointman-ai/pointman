import datetime

from google.api import field_behavior_pb2 as _field_behavior_pb2
from google.api import resource_pb2 as _resource_pb2
from google.protobuf import struct_pb2 as _struct_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class Config(_message.Message):
    __slots__ = ("version", "device", "values", "sources", "groups", "updated_at", "updated_by", "layers", "devices")
    class ValuesEntry(_message.Message):
        __slots__ = ("key", "value")
        KEY_FIELD_NUMBER: _ClassVar[int]
        VALUE_FIELD_NUMBER: _ClassVar[int]
        key: str
        value: _struct_pb2.Value
        def __init__(self, key: _Optional[str] = ..., value: _Optional[_Union[_struct_pb2.Value, _Mapping]] = ...) -> None: ...
    class SourcesEntry(_message.Message):
        __slots__ = ("key", "value")
        KEY_FIELD_NUMBER: _ClassVar[int]
        VALUE_FIELD_NUMBER: _ClassVar[int]
        key: str
        value: str
        def __init__(self, key: _Optional[str] = ..., value: _Optional[str] = ...) -> None: ...
    class Group(_message.Message):
        __slots__ = ("name", "devices")
        NAME_FIELD_NUMBER: _ClassVar[int]
        DEVICES_FIELD_NUMBER: _ClassVar[int]
        name: str
        devices: _containers.RepeatedCompositeFieldContainer[_refs_pb2.DeviceRef]
        def __init__(self, name: _Optional[str] = ..., devices: _Optional[_Iterable[_Union[_refs_pb2.DeviceRef, _Mapping]]] = ...) -> None: ...
    class Layer(_message.Message):
        __slots__ = ("on", "values")
        class ValuesEntry(_message.Message):
            __slots__ = ("key", "value")
            KEY_FIELD_NUMBER: _ClassVar[int]
            VALUE_FIELD_NUMBER: _ClassVar[int]
            key: str
            value: _struct_pb2.Value
            def __init__(self, key: _Optional[str] = ..., value: _Optional[_Union[_struct_pb2.Value, _Mapping]] = ...) -> None: ...
        ON_FIELD_NUMBER: _ClassVar[int]
        VALUES_FIELD_NUMBER: _ClassVar[int]
        on: str
        values: _containers.MessageMap[str, _struct_pb2.Value]
        def __init__(self, on: _Optional[str] = ..., values: _Optional[_Mapping[str, _struct_pb2.Value]] = ...) -> None: ...
    class Device(_message.Message):
        __slots__ = ("name", "kind")
        class Kind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
            __slots__ = ()
            KIND_UNSPECIFIED: _ClassVar[Config.Device.Kind]
            KIND_MOBILE: _ClassVar[Config.Device.Kind]
            KIND_DESKTOP: _ClassVar[Config.Device.Kind]
        KIND_UNSPECIFIED: Config.Device.Kind
        KIND_MOBILE: Config.Device.Kind
        KIND_DESKTOP: Config.Device.Kind
        NAME_FIELD_NUMBER: _ClassVar[int]
        KIND_FIELD_NUMBER: _ClassVar[int]
        name: str
        kind: Config.Device.Kind
        def __init__(self, name: _Optional[str] = ..., kind: _Optional[_Union[Config.Device.Kind, str]] = ...) -> None: ...
    VERSION_FIELD_NUMBER: _ClassVar[int]
    DEVICE_FIELD_NUMBER: _ClassVar[int]
    VALUES_FIELD_NUMBER: _ClassVar[int]
    SOURCES_FIELD_NUMBER: _ClassVar[int]
    GROUPS_FIELD_NUMBER: _ClassVar[int]
    UPDATED_AT_FIELD_NUMBER: _ClassVar[int]
    UPDATED_BY_FIELD_NUMBER: _ClassVar[int]
    LAYERS_FIELD_NUMBER: _ClassVar[int]
    DEVICES_FIELD_NUMBER: _ClassVar[int]
    version: int
    device: _refs_pb2.DeviceRef
    values: _containers.MessageMap[str, _struct_pb2.Value]
    sources: _containers.ScalarMap[str, str]
    groups: _containers.RepeatedCompositeFieldContainer[Config.Group]
    updated_at: _timestamp_pb2.Timestamp
    updated_by: _refs_pb2.MemberRef
    layers: _containers.RepeatedCompositeFieldContainer[Config.Layer]
    devices: _containers.RepeatedCompositeFieldContainer[Config.Device]
    def __init__(self, version: _Optional[int] = ..., device: _Optional[_Union[_refs_pb2.DeviceRef, _Mapping]] = ..., values: _Optional[_Mapping[str, _struct_pb2.Value]] = ..., sources: _Optional[_Mapping[str, str]] = ..., groups: _Optional[_Iterable[_Union[Config.Group, _Mapping]]] = ..., updated_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., updated_by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., layers: _Optional[_Iterable[_Union[Config.Layer, _Mapping]]] = ..., devices: _Optional[_Iterable[_Union[Config.Device, _Mapping]]] = ...) -> None: ...
