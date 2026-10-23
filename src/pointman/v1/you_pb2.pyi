import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.api import field_behavior_pb2 as _field_behavior_pb2
from google.api import resource_pb2 as _resource_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import conversations_pb2 as _conversations_pb2
from pointman.v1 import ids_pb2 as _ids_pb2
from pointman.v1 import people_pb2 as _people_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class Me(_message.Message):
    __slots__ = ("id", "kind", "handle", "name", "description", "avatar_url", "workspaces", "app")
    ID_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    HANDLE_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    DESCRIPTION_FIELD_NUMBER: _ClassVar[int]
    AVATAR_URL_FIELD_NUMBER: _ClassVar[int]
    WORKSPACES_FIELD_NUMBER: _ClassVar[int]
    APP_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.MemberId
    kind: _people_pb2.Member.Kind
    handle: str
    name: str
    description: str
    avatar_url: str
    workspaces: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.Workspace]
    app: App
    def __init__(self, id: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., kind: _Optional[_Union[_people_pb2.Member.Kind, str]] = ..., handle: _Optional[str] = ..., name: _Optional[str] = ..., description: _Optional[str] = ..., avatar_url: _Optional[str] = ..., workspaces: _Optional[_Iterable[_Union[_conversations_pb2.Workspace, _Mapping]]] = ..., app: _Optional[_Union[App, _Mapping]] = ...) -> None: ...

class Avatar(_message.Message):
    __slots__ = ("image", "url")
    IMAGE_FIELD_NUMBER: _ClassVar[int]
    URL_FIELD_NUMBER: _ClassVar[int]
    image: bytes
    url: str
    def __init__(self, image: _Optional[bytes] = ..., url: _Optional[str] = ...) -> None: ...

class PushToken(_message.Message):
    __slots__ = ("token", "device_name", "environment", "topic")
    class Environment(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        ENVIRONMENT_UNSPECIFIED: _ClassVar[PushToken.Environment]
        ENVIRONMENT_PRODUCTION: _ClassVar[PushToken.Environment]
        ENVIRONMENT_DEVELOPMENT: _ClassVar[PushToken.Environment]
    ENVIRONMENT_UNSPECIFIED: PushToken.Environment
    ENVIRONMENT_PRODUCTION: PushToken.Environment
    ENVIRONMENT_DEVELOPMENT: PushToken.Environment
    TOKEN_FIELD_NUMBER: _ClassVar[int]
    DEVICE_NAME_FIELD_NUMBER: _ClassVar[int]
    ENVIRONMENT_FIELD_NUMBER: _ClassVar[int]
    TOPIC_FIELD_NUMBER: _ClassVar[int]
    token: str
    device_name: str
    environment: PushToken.Environment
    topic: str
    def __init__(self, token: _Optional[str] = ..., device_name: _Optional[str] = ..., environment: _Optional[_Union[PushToken.Environment, str]] = ..., topic: _Optional[str] = ...) -> None: ...

class Pairing(_message.Message):
    __slots__ = ("code", "link", "expires_at", "name")
    CODE_FIELD_NUMBER: _ClassVar[int]
    LINK_FIELD_NUMBER: _ClassVar[int]
    EXPIRES_AT_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    code: str
    link: str
    expires_at: _timestamp_pb2.Timestamp
    name: str
    def __init__(self, code: _Optional[str] = ..., link: _Optional[str] = ..., expires_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., name: _Optional[str] = ...) -> None: ...

class MyProgress(_message.Message):
    __slots__ = ("days_on_board", "days_in_a_row", "decisions_answered", "posts", "invite_url", "joined", "unlock_all")
    DAYS_ON_BOARD_FIELD_NUMBER: _ClassVar[int]
    DAYS_IN_A_ROW_FIELD_NUMBER: _ClassVar[int]
    DECISIONS_ANSWERED_FIELD_NUMBER: _ClassVar[int]
    POSTS_FIELD_NUMBER: _ClassVar[int]
    INVITE_URL_FIELD_NUMBER: _ClassVar[int]
    JOINED_FIELD_NUMBER: _ClassVar[int]
    UNLOCK_ALL_FIELD_NUMBER: _ClassVar[int]
    days_on_board: int
    days_in_a_row: int
    decisions_answered: int
    posts: int
    invite_url: str
    joined: int
    unlock_all: bool
    def __init__(self, days_on_board: _Optional[int] = ..., days_in_a_row: _Optional[int] = ..., decisions_answered: _Optional[int] = ..., posts: _Optional[int] = ..., invite_url: _Optional[str] = ..., joined: _Optional[int] = ..., unlock_all: _Optional[bool] = ...) -> None: ...

class App(_message.Message):
    __slots__ = ("id", "name", "created_at", "last_used_at", "current", "device")
    ID_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_FIELD_NUMBER: _ClassVar[int]
    LAST_USED_AT_FIELD_NUMBER: _ClassVar[int]
    CURRENT_FIELD_NUMBER: _ClassVar[int]
    DEVICE_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.AppId
    name: str
    created_at: _timestamp_pb2.Timestamp
    last_used_at: _timestamp_pb2.Timestamp
    current: bool
    device: bool
    def __init__(self, id: _Optional[_Union[_ids_pb2.AppId, _Mapping]] = ..., name: _Optional[str] = ..., created_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., last_used_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., current: _Optional[bool] = ..., device: _Optional[bool] = ...) -> None: ...

class MyMachine(_message.Message):
    __slots__ = ("machine", "created_at", "app", "last_seen_at")
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_FIELD_NUMBER: _ClassVar[int]
    APP_FIELD_NUMBER: _ClassVar[int]
    LAST_SEEN_AT_FIELD_NUMBER: _ClassVar[int]
    machine: _ids_pb2.MachineId
    created_at: _timestamp_pb2.Timestamp
    app: _ids_pb2.AppId
    last_seen_at: _timestamp_pb2.Timestamp
    def __init__(self, machine: _Optional[_Union[_ids_pb2.MachineId, _Mapping]] = ..., created_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., app: _Optional[_Union[_ids_pb2.AppId, _Mapping]] = ..., last_seen_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...
