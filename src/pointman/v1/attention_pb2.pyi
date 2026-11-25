import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.api import field_behavior_pb2 as _field_behavior_pb2
from google.api import resource_pb2 as _resource_pb2
from google.protobuf import struct_pb2 as _struct_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import conversations_pb2 as _conversations_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class InboxItem(_message.Message):
    __slots__ = ("post", "why", "unread", "alert")
    class Why(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        WHY_UNSPECIFIED: _ClassVar[InboxItem.Why]
        WHY_JOB: _ClassVar[InboxItem.Why]
        WHY_NEEDS: _ClassVar[InboxItem.Why]
        WHY_MENTION: _ClassVar[InboxItem.Why]
        WHY_DM: _ClassVar[InboxItem.Why]
        WHY_REPLY: _ClassVar[InboxItem.Why]
        WHY_FOLLOW: _ClassVar[InboxItem.Why]
        WHY_CHANNEL: _ClassVar[InboxItem.Why]
    WHY_UNSPECIFIED: InboxItem.Why
    WHY_JOB: InboxItem.Why
    WHY_NEEDS: InboxItem.Why
    WHY_MENTION: InboxItem.Why
    WHY_DM: InboxItem.Why
    WHY_REPLY: InboxItem.Why
    WHY_FOLLOW: InboxItem.Why
    WHY_CHANNEL: InboxItem.Why
    POST_FIELD_NUMBER: _ClassVar[int]
    WHY_FIELD_NUMBER: _ClassVar[int]
    UNREAD_FIELD_NUMBER: _ClassVar[int]
    ALERT_FIELD_NUMBER: _ClassVar[int]
    post: _conversations_pb2.Post
    why: InboxItem.Why
    unread: bool
    alert: bool
    def __init__(self, post: _Optional[_Union[_conversations_pb2.Post, _Mapping]] = ..., why: _Optional[_Union[InboxItem.Why, str]] = ..., unread: _Optional[bool] = ..., alert: _Optional[bool] = ...) -> None: ...

class NeedsYouItem(_message.Message):
    __slots__ = ("kind", "post")
    class Kind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        KIND_UNSPECIFIED: _ClassVar[NeedsYouItem.Kind]
        KIND_DECISION: _ClassVar[NeedsYouItem.Kind]
        KIND_QUESTION: _ClassVar[NeedsYouItem.Kind]
        KIND_REQUEST: _ClassVar[NeedsYouItem.Kind]
        KIND_STUCK: _ClassVar[NeedsYouItem.Kind]
        KIND_OFFLINE: _ClassVar[NeedsYouItem.Kind]
    KIND_UNSPECIFIED: NeedsYouItem.Kind
    KIND_DECISION: NeedsYouItem.Kind
    KIND_QUESTION: NeedsYouItem.Kind
    KIND_REQUEST: NeedsYouItem.Kind
    KIND_STUCK: NeedsYouItem.Kind
    KIND_OFFLINE: NeedsYouItem.Kind
    KIND_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    kind: NeedsYouItem.Kind
    post: _conversations_pb2.Post
    def __init__(self, kind: _Optional[_Union[NeedsYouItem.Kind, str]] = ..., post: _Optional[_Union[_conversations_pb2.Post, _Mapping]] = ...) -> None: ...

class AskedItem(_message.Message):
    __slots__ = ("kind", "post")
    KIND_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    kind: NeedsYouItem.Kind
    post: _conversations_pb2.Post
    def __init__(self, kind: _Optional[_Union[NeedsYouItem.Kind, str]] = ..., post: _Optional[_Union[_conversations_pb2.Post, _Mapping]] = ...) -> None: ...

class UnreadMention(_message.Message):
    __slots__ = ("post", "channel", "in_thread")
    POST_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    IN_THREAD_FIELD_NUMBER: _ClassVar[int]
    post: _refs_pb2.PostRef
    channel: _refs_pb2.ChannelRef
    in_thread: _refs_pb2.PostRef
    def __init__(self, post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ..., in_thread: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ...) -> None: ...

class ThreadReadState(_message.Message):
    __slots__ = ("post", "through")
    POST_FIELD_NUMBER: _ClassVar[int]
    THROUGH_FIELD_NUMBER: _ClassVar[int]
    post: _refs_pb2.PostRef
    through: _refs_pb2.PostRef
    def __init__(self, post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., through: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ...) -> None: ...

class ChannelReadState(_message.Message):
    __slots__ = ("channel", "read_through")
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    READ_THROUGH_FIELD_NUMBER: _ClassVar[int]
    channel: _refs_pb2.ChannelRef
    read_through: _refs_pb2.PostRef
    def __init__(self, channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ..., read_through: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ...) -> None: ...

class InboxReadState(_message.Message):
    __slots__ = ("through", "unread")
    THROUGH_FIELD_NUMBER: _ClassVar[int]
    UNREAD_FIELD_NUMBER: _ClassVar[int]
    through: _refs_pb2.PostRef
    unread: int
    def __init__(self, through: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., unread: _Optional[int] = ...) -> None: ...

class Follow(_message.Message):
    __slots__ = ("post", "channel", "latest", "unread", "done", "reason", "followed_at")
    class Reason(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        REASON_UNSPECIFIED: _ClassVar[Follow.Reason]
        REASON_STARTED: _ClassVar[Follow.Reason]
        REASON_REPLIED: _ClassVar[Follow.Reason]
        REASON_MENTIONED: _ClassVar[Follow.Reason]
        REASON_MANUAL: _ClassVar[Follow.Reason]
    REASON_UNSPECIFIED: Follow.Reason
    REASON_STARTED: Follow.Reason
    REASON_REPLIED: Follow.Reason
    REASON_MENTIONED: Follow.Reason
    REASON_MANUAL: Follow.Reason
    POST_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    LATEST_FIELD_NUMBER: _ClassVar[int]
    UNREAD_FIELD_NUMBER: _ClassVar[int]
    DONE_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    FOLLOWED_AT_FIELD_NUMBER: _ClassVar[int]
    post: _refs_pb2.PostRef
    channel: _refs_pb2.ChannelRef
    latest: _refs_pb2.PostRef
    unread: int
    done: bool
    reason: Follow.Reason
    followed_at: _timestamp_pb2.Timestamp
    def __init__(self, post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ..., latest: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., unread: _Optional[int] = ..., done: _Optional[bool] = ..., reason: _Optional[_Union[Follow.Reason, str]] = ..., followed_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...

class NeedRecord(_message.Message):
    __slots__ = ("id", "state", "kind", "app", "title", "msg", "progress", "action", "version", "alert", "updated_at", "agent", "node", "channel", "post", "workflow")
    class State(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STATE_UNSPECIFIED: _ClassVar[NeedRecord.State]
        STATE_IDLE: _ClassVar[NeedRecord.State]
        STATE_WORKING: _ClassVar[NeedRecord.State]
        STATE_DONE: _ClassVar[NeedRecord.State]
        STATE_BLOCKED: _ClassVar[NeedRecord.State]
        STATE_ERROR: _ClassVar[NeedRecord.State]
    STATE_UNSPECIFIED: NeedRecord.State
    STATE_IDLE: NeedRecord.State
    STATE_WORKING: NeedRecord.State
    STATE_DONE: NeedRecord.State
    STATE_BLOCKED: NeedRecord.State
    STATE_ERROR: NeedRecord.State
    class Kind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        KIND_UNSPECIFIED: _ClassVar[NeedRecord.Kind]
        KIND_PERMISSION: _ClassVar[NeedRecord.Kind]
        KIND_QUESTION: _ClassVar[NeedRecord.Kind]
        KIND_AUTH: _ClassVar[NeedRecord.Kind]
        KIND_SETUP: _ClassVar[NeedRecord.Kind]
        KIND_DECISION: _ClassVar[NeedRecord.Kind]
    KIND_UNSPECIFIED: NeedRecord.Kind
    KIND_PERMISSION: NeedRecord.Kind
    KIND_QUESTION: NeedRecord.Kind
    KIND_AUTH: NeedRecord.Kind
    KIND_SETUP: NeedRecord.Kind
    KIND_DECISION: NeedRecord.Kind
    class Action(_message.Message):
        __slots__ = ("label", "open", "command")
        LABEL_FIELD_NUMBER: _ClassVar[int]
        OPEN_FIELD_NUMBER: _ClassVar[int]
        COMMAND_FIELD_NUMBER: _ClassVar[int]
        label: str
        open: str
        command: NeedRecord.Command
        def __init__(self, label: _Optional[str] = ..., open: _Optional[str] = ..., command: _Optional[_Union[NeedRecord.Command, _Mapping]] = ...) -> None: ...
    class Command(_message.Message):
        __slots__ = ("command", "machine", "params")
        COMMAND_FIELD_NUMBER: _ClassVar[int]
        MACHINE_FIELD_NUMBER: _ClassVar[int]
        PARAMS_FIELD_NUMBER: _ClassVar[int]
        command: str
        machine: _refs_pb2.MachineRef
        params: _struct_pb2.Struct
        def __init__(self, command: _Optional[str] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., params: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ...) -> None: ...
    ID_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    APP_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    MSG_FIELD_NUMBER: _ClassVar[int]
    PROGRESS_FIELD_NUMBER: _ClassVar[int]
    ACTION_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    ALERT_FIELD_NUMBER: _ClassVar[int]
    UPDATED_AT_FIELD_NUMBER: _ClassVar[int]
    AGENT_FIELD_NUMBER: _ClassVar[int]
    NODE_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    WORKFLOW_FIELD_NUMBER: _ClassVar[int]
    id: str
    state: NeedRecord.State
    kind: NeedRecord.Kind
    app: str
    title: str
    msg: str
    progress: int
    action: NeedRecord.Action
    version: int
    alert: bool
    updated_at: _timestamp_pb2.Timestamp
    agent: _refs_pb2.MemberRef
    node: _refs_pb2.MachineRef
    channel: _refs_pb2.ChannelRef
    post: _refs_pb2.PostRef
    workflow: _refs_pb2.WorkflowRef
    def __init__(self, id: _Optional[str] = ..., state: _Optional[_Union[NeedRecord.State, str]] = ..., kind: _Optional[_Union[NeedRecord.Kind, str]] = ..., app: _Optional[str] = ..., title: _Optional[str] = ..., msg: _Optional[str] = ..., progress: _Optional[int] = ..., action: _Optional[_Union[NeedRecord.Action, _Mapping]] = ..., version: _Optional[int] = ..., alert: _Optional[bool] = ..., updated_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., node: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., workflow: _Optional[_Union[_refs_pb2.WorkflowRef, _Mapping]] = ...) -> None: ...

class NeedRecordSummary(_message.Message):
    __slots__ = ("id", "state", "title", "app", "dismissed")
    ID_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    APP_FIELD_NUMBER: _ClassVar[int]
    DISMISSED_FIELD_NUMBER: _ClassVar[int]
    id: str
    state: NeedRecord.State
    title: str
    app: str
    dismissed: bool
    def __init__(self, id: _Optional[str] = ..., state: _Optional[_Union[NeedRecord.State, str]] = ..., title: _Optional[str] = ..., app: _Optional[str] = ..., dismissed: _Optional[bool] = ...) -> None: ...

class Engagement(_message.Message):
    __slots__ = ("id", "channel", "task", "source", "query")
    class Source(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        SOURCE_UNSPECIFIED: _ClassVar[Engagement.Source]
        SOURCE_MENTION: _ClassVar[Engagement.Source]
        SOURCE_SEARCH: _ClassVar[Engagement.Source]
        SOURCE_LIST: _ClassVar[Engagement.Source]
        SOURCE_PUSH: _ClassVar[Engagement.Source]
        SOURCE_LINK: _ClassVar[Engagement.Source]
        SOURCE_OTHER: _ClassVar[Engagement.Source]
    SOURCE_UNSPECIFIED: Engagement.Source
    SOURCE_MENTION: Engagement.Source
    SOURCE_SEARCH: Engagement.Source
    SOURCE_LIST: Engagement.Source
    SOURCE_PUSH: Engagement.Source
    SOURCE_LINK: Engagement.Source
    SOURCE_OTHER: Engagement.Source
    ID_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    TASK_FIELD_NUMBER: _ClassVar[int]
    SOURCE_FIELD_NUMBER: _ClassVar[int]
    QUERY_FIELD_NUMBER: _ClassVar[int]
    id: str
    channel: _refs_pb2.ChannelRef
    task: _refs_pb2.TaskRef
    source: Engagement.Source
    query: str
    def __init__(self, id: _Optional[str] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ..., task: _Optional[_Union[_refs_pb2.TaskRef, _Mapping]] = ..., source: _Optional[_Union[Engagement.Source, str]] = ..., query: _Optional[str] = ...) -> None: ...
