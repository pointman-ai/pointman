import datetime

from google.api import field_behavior_pb2 as _field_behavior_pb2
from google.api import resource_pb2 as _resource_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import blocks_pb2 as _blocks_pb2
from pointman.v1 import ids_pb2 as _ids_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import people_pb2 as _people_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class Workspace(_message.Message):
    __slots__ = ("id", "slug", "name", "role")
    ID_FIELD_NUMBER: _ClassVar[int]
    SLUG_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    ROLE_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.WorkspaceId
    slug: str
    name: str
    role: _people_pb2.Member.Role
    def __init__(self, id: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., slug: _Optional[str] = ..., name: _Optional[str] = ..., role: _Optional[_Union[_people_pb2.Member.Role, str]] = ...) -> None: ...

class Channel(_message.Message):
    __slots__ = ("id", "workspace", "kind", "name", "topic", "members", "last_post_at", "archived_at")
    class Kind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        KIND_UNSPECIFIED: _ClassVar[Channel.Kind]
        KIND_CHANNEL: _ClassVar[Channel.Kind]
        KIND_DM: _ClassVar[Channel.Kind]
    KIND_UNSPECIFIED: Channel.Kind
    KIND_CHANNEL: Channel.Kind
    KIND_DM: Channel.Kind
    ID_FIELD_NUMBER: _ClassVar[int]
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    TOPIC_FIELD_NUMBER: _ClassVar[int]
    MEMBERS_FIELD_NUMBER: _ClassVar[int]
    LAST_POST_AT_FIELD_NUMBER: _ClassVar[int]
    ARCHIVED_AT_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.ChannelId
    workspace: _ids_pb2.WorkspaceId
    kind: Channel.Kind
    name: str
    topic: str
    members: _containers.RepeatedCompositeFieldContainer[_ids_pb2.MemberId]
    last_post_at: _timestamp_pb2.Timestamp
    archived_at: _timestamp_pb2.Timestamp
    def __init__(self, id: _Optional[_Union[_ids_pb2.ChannelId, _Mapping]] = ..., workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., kind: _Optional[_Union[Channel.Kind, str]] = ..., name: _Optional[str] = ..., topic: _Optional[str] = ..., members: _Optional[_Iterable[_Union[_ids_pb2.MemberId, _Mapping]]] = ..., last_post_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., archived_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...

class ChannelSummary(_message.Message):
    __slots__ = ("id", "kind", "name")
    ID_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.ChannelId
    kind: Channel.Kind
    name: str
    def __init__(self, id: _Optional[_Union[_ids_pb2.ChannelId, _Mapping]] = ..., kind: _Optional[_Union[Channel.Kind, str]] = ..., name: _Optional[str] = ...) -> None: ...

class Thread(_message.Message):
    __slots__ = ("id", "channel", "title", "started_by", "created_at", "last_post_at", "replies", "task")
    ID_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    STARTED_BY_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_FIELD_NUMBER: _ClassVar[int]
    LAST_POST_AT_FIELD_NUMBER: _ClassVar[int]
    REPLIES_FIELD_NUMBER: _ClassVar[int]
    TASK_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.ThreadId
    channel: _ids_pb2.ChannelId
    title: str
    started_by: _ids_pb2.MemberId
    created_at: _timestamp_pb2.Timestamp
    last_post_at: _timestamp_pb2.Timestamp
    replies: int
    task: _ids_pb2.TaskId
    def __init__(self, id: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ..., channel: _Optional[_Union[_ids_pb2.ChannelId, _Mapping]] = ..., title: _Optional[str] = ..., started_by: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., created_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., last_post_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., replies: _Optional[int] = ..., task: _Optional[_Union[_ids_pb2.TaskId, _Mapping]] = ...) -> None: ...

class ThreadSummary(_message.Message):
    __slots__ = ("id", "title", "channel")
    ID_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.ThreadId
    title: str
    channel: _ids_pb2.ChannelId
    def __init__(self, id: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ..., title: _Optional[str] = ..., channel: _Optional[_Union[_ids_pb2.ChannelId, _Mapping]] = ...) -> None: ...

class Post(_message.Message):
    __slots__ = ("id", "thread", "author", "created_at", "edited_at", "reply_to", "side_of", "also_in_thread", "blocks", "about")
    ID_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    AUTHOR_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_FIELD_NUMBER: _ClassVar[int]
    EDITED_AT_FIELD_NUMBER: _ClassVar[int]
    REPLY_TO_FIELD_NUMBER: _ClassVar[int]
    SIDE_OF_FIELD_NUMBER: _ClassVar[int]
    ALSO_IN_THREAD_FIELD_NUMBER: _ClassVar[int]
    BLOCKS_FIELD_NUMBER: _ClassVar[int]
    ABOUT_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.PostId
    thread: _ids_pb2.ThreadId
    author: _ids_pb2.MemberId
    created_at: _timestamp_pb2.Timestamp
    edited_at: _timestamp_pb2.Timestamp
    reply_to: _ids_pb2.PostId
    side_of: _ids_pb2.PostId
    also_in_thread: bool
    blocks: _containers.RepeatedCompositeFieldContainer[_blocks_pb2.Block]
    about: _containers.RepeatedCompositeFieldContainer[_ids_pb2.ObjectId]
    def __init__(self, id: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ..., thread: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ..., author: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., created_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., edited_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., reply_to: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ..., side_of: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ..., also_in_thread: _Optional[bool] = ..., blocks: _Optional[_Iterable[_Union[_blocks_pb2.Block, _Mapping]]] = ..., about: _Optional[_Iterable[_Union[_ids_pb2.ObjectId, _Mapping]]] = ...) -> None: ...

class PostSummary(_message.Message):
    __slots__ = ("id", "thread", "author", "preview")
    ID_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    AUTHOR_FIELD_NUMBER: _ClassVar[int]
    PREVIEW_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.PostId
    thread: _ids_pb2.ThreadId
    author: _ids_pb2.MemberId
    preview: str
    def __init__(self, id: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ..., thread: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ..., author: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., preview: _Optional[str] = ...) -> None: ...

class PostActivity(_message.Message):
    __slots__ = ("post", "reactions", "side")
    POST_FIELD_NUMBER: _ClassVar[int]
    REACTIONS_FIELD_NUMBER: _ClassVar[int]
    SIDE_FIELD_NUMBER: _ClassVar[int]
    post: _ids_pb2.PostId
    reactions: _containers.RepeatedCompositeFieldContainer[Reaction]
    side: SideThread
    def __init__(self, post: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ..., reactions: _Optional[_Iterable[_Union[Reaction, _Mapping]]] = ..., side: _Optional[_Union[SideThread, _Mapping]] = ...) -> None: ...

class Reaction(_message.Message):
    __slots__ = ("emoji", "by")
    EMOJI_FIELD_NUMBER: _ClassVar[int]
    BY_FIELD_NUMBER: _ClassVar[int]
    emoji: str
    by: _containers.RepeatedCompositeFieldContainer[_ids_pb2.MemberId]
    def __init__(self, emoji: _Optional[str] = ..., by: _Optional[_Iterable[_Union[_ids_pb2.MemberId, _Mapping]]] = ...) -> None: ...

class SideThread(_message.Message):
    __slots__ = ("count", "last", "last_at", "people", "unread")
    COUNT_FIELD_NUMBER: _ClassVar[int]
    LAST_FIELD_NUMBER: _ClassVar[int]
    LAST_AT_FIELD_NUMBER: _ClassVar[int]
    PEOPLE_FIELD_NUMBER: _ClassVar[int]
    UNREAD_FIELD_NUMBER: _ClassVar[int]
    count: int
    last: _ids_pb2.PostId
    last_at: _timestamp_pb2.Timestamp
    people: _containers.RepeatedCompositeFieldContainer[_ids_pb2.MemberId]
    unread: int
    def __init__(self, count: _Optional[int] = ..., last: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ..., last_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., people: _Optional[_Iterable[_Union[_ids_pb2.MemberId, _Mapping]]] = ..., unread: _Optional[int] = ...) -> None: ...
