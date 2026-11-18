import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.protobuf import duration_pb2 as _duration_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import attention_pb2 as _attention_pb2
from pointman.v1 import common_pb2 as _common_pb2
from pointman.v1 import conversations_pb2 as _conversations_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class ListInboxRequest(_message.Message):
    __slots__ = ("workspace", "since", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    SINCE_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    since: _timestamp_pb2.Timestamp
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., since: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListInboxResponse(_message.Message):
    __slots__ = ("items", "unread", "linked", "page", "activity")
    ITEMS_FIELD_NUMBER: _ClassVar[int]
    UNREAD_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    ACTIVITY_FIELD_NUMBER: _ClassVar[int]
    items: _containers.RepeatedCompositeFieldContainer[_attention_pb2.InboxItem]
    unread: int
    linked: _common_pb2.Linked
    page: _common_pb2.PageInfo
    activity: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.PostActivity]
    def __init__(self, items: _Optional[_Iterable[_Union[_attention_pb2.InboxItem, _Mapping]]] = ..., unread: _Optional[int] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ..., activity: _Optional[_Iterable[_Union[_conversations_pb2.PostActivity, _Mapping]]] = ...) -> None: ...

class TakeInboxRequest(_message.Message):
    __slots__ = ("workspace", "limit", "wait")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    WAIT_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    limit: int
    wait: _duration_pb2.Duration
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., limit: _Optional[int] = ..., wait: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ...) -> None: ...

class TakeInboxResponse(_message.Message):
    __slots__ = ("items", "unread", "linked")
    ITEMS_FIELD_NUMBER: _ClassVar[int]
    UNREAD_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    items: _containers.RepeatedCompositeFieldContainer[_attention_pb2.InboxItem]
    unread: int
    linked: _common_pb2.Linked
    def __init__(self, items: _Optional[_Iterable[_Union[_attention_pb2.InboxItem, _Mapping]]] = ..., unread: _Optional[int] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class ListUnreadMentionsRequest(_message.Message):
    __slots__ = ("workspace", "channel", "thread", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    channel: _refs_pb2.ChannelRef
    thread: _refs_pb2.ThreadRef
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ..., thread: _Optional[_Union[_refs_pb2.ThreadRef, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListUnreadMentionsResponse(_message.Message):
    __slots__ = ("unread_mentions", "page")
    UNREAD_MENTIONS_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    unread_mentions: _containers.RepeatedCompositeFieldContainer[_attention_pb2.UnreadMention]
    page: _common_pb2.PageInfo
    def __init__(self, unread_mentions: _Optional[_Iterable[_Union[_attention_pb2.UnreadMention, _Mapping]]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class UpdateInboxReadStateRequest(_message.Message):
    __slots__ = ("workspace", "through")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    THROUGH_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    through: _refs_pb2.PostRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., through: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ...) -> None: ...

class UpdateInboxReadStateResponse(_message.Message):
    __slots__ = ("read_state",)
    READ_STATE_FIELD_NUMBER: _ClassVar[int]
    read_state: _attention_pb2.InboxReadState
    def __init__(self, read_state: _Optional[_Union[_attention_pb2.InboxReadState, _Mapping]] = ...) -> None: ...

class UpdateThreadReadStateRequest(_message.Message):
    __slots__ = ("workspace", "thread", "through")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    THROUGH_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    thread: _refs_pb2.ThreadRef
    through: _refs_pb2.PostRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., thread: _Optional[_Union[_refs_pb2.ThreadRef, _Mapping]] = ..., through: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ...) -> None: ...

class UpdateThreadReadStateResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class UpdateChannelReadStateRequest(_message.Message):
    __slots__ = ("workspace", "channel", "through")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    THROUGH_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    channel: _refs_pb2.ChannelRef
    through: _refs_pb2.ThreadRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ..., through: _Optional[_Union[_refs_pb2.ThreadRef, _Mapping]] = ...) -> None: ...

class UpdateChannelReadStateResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class ListNeedsYouRequest(_message.Message):
    __slots__ = ("workspace",)
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ...) -> None: ...

class ListNeedsYouResponse(_message.Message):
    __slots__ = ("items", "linked", "activity")
    ITEMS_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    ACTIVITY_FIELD_NUMBER: _ClassVar[int]
    items: _containers.RepeatedCompositeFieldContainer[_attention_pb2.NeedsYouItem]
    linked: _common_pb2.Linked
    activity: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.PostActivity]
    def __init__(self, items: _Optional[_Iterable[_Union[_attention_pb2.NeedsYouItem, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., activity: _Optional[_Iterable[_Union[_conversations_pb2.PostActivity, _Mapping]]] = ...) -> None: ...

class ClearNeedsYouRequest(_message.Message):
    __slots__ = ("workspace", "post", "reason")
    class Reason(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        REASON_UNSPECIFIED: _ClassVar[ClearNeedsYouRequest.Reason]
        REASON_COMPLETE: _ClassVar[ClearNeedsYouRequest.Reason]
        REASON_DISMISSED: _ClassVar[ClearNeedsYouRequest.Reason]
    REASON_UNSPECIFIED: ClearNeedsYouRequest.Reason
    REASON_COMPLETE: ClearNeedsYouRequest.Reason
    REASON_DISMISSED: ClearNeedsYouRequest.Reason
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    post: _refs_pb2.PostRef
    reason: ClearNeedsYouRequest.Reason
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., reason: _Optional[_Union[ClearNeedsYouRequest.Reason, str]] = ...) -> None: ...

class ClearNeedsYouResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class ListAskedRequest(_message.Message):
    __slots__ = ("workspace",)
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ...) -> None: ...

class ListAskedResponse(_message.Message):
    __slots__ = ("items", "linked", "activity")
    ITEMS_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    ACTIVITY_FIELD_NUMBER: _ClassVar[int]
    items: _containers.RepeatedCompositeFieldContainer[_attention_pb2.AskedItem]
    linked: _common_pb2.Linked
    activity: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.PostActivity]
    def __init__(self, items: _Optional[_Iterable[_Union[_attention_pb2.AskedItem, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., activity: _Optional[_Iterable[_Union[_conversations_pb2.PostActivity, _Mapping]]] = ...) -> None: ...

class ListNeedRecordsRequest(_message.Message):
    __slots__ = ("workspace",)
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ...) -> None: ...

class ListNeedRecordsResponse(_message.Message):
    __slots__ = ("need_records", "linked")
    NEED_RECORDS_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    need_records: _containers.RepeatedCompositeFieldContainer[_attention_pb2.NeedRecord]
    linked: _common_pb2.Linked
    def __init__(self, need_records: _Optional[_Iterable[_Union[_attention_pb2.NeedRecord, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class AcknowledgeNeedRecordRequest(_message.Message):
    __slots__ = ("workspace", "record", "version")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    RECORD_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    record: _refs_pb2.NeedRecordRef
    version: int
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., record: _Optional[_Union[_refs_pb2.NeedRecordRef, _Mapping]] = ..., version: _Optional[int] = ...) -> None: ...

class AcknowledgeNeedRecordResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class DismissNeedRecordRequest(_message.Message):
    __slots__ = ("workspace", "record", "version")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    RECORD_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    record: _refs_pb2.NeedRecordRef
    version: int
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., record: _Optional[_Union[_refs_pb2.NeedRecordRef, _Mapping]] = ..., version: _Optional[int] = ...) -> None: ...

class DismissNeedRecordResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class RaiseNeedRecordRequest(_message.Message):
    __slots__ = ("workspace", "id", "title", "state", "msg", "kind", "people", "link", "label")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    ID_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    MSG_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    PEOPLE_FIELD_NUMBER: _ClassVar[int]
    LINK_FIELD_NUMBER: _ClassVar[int]
    LABEL_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    id: str
    title: str
    state: _attention_pb2.NeedRecord.State
    msg: str
    kind: _attention_pb2.NeedRecord.Kind
    people: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
    link: str
    label: str
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., id: _Optional[str] = ..., title: _Optional[str] = ..., state: _Optional[_Union[_attention_pb2.NeedRecord.State, str]] = ..., msg: _Optional[str] = ..., kind: _Optional[_Union[_attention_pb2.NeedRecord.Kind, str]] = ..., people: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ..., link: _Optional[str] = ..., label: _Optional[str] = ...) -> None: ...

class RaiseNeedRecordResponse(_message.Message):
    __slots__ = ("need_record", "people", "linked")
    NEED_RECORD_FIELD_NUMBER: _ClassVar[int]
    PEOPLE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    need_record: _attention_pb2.NeedRecord
    people: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
    linked: _common_pb2.Linked
    def __init__(self, need_record: _Optional[_Union[_attention_pb2.NeedRecord, _Mapping]] = ..., people: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class ClearNeedRecordRequest(_message.Message):
    __slots__ = ("workspace", "id")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    ID_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    id: str
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., id: _Optional[str] = ...) -> None: ...

class ClearNeedRecordResponse(_message.Message):
    __slots__ = ("record", "cleared")
    RECORD_FIELD_NUMBER: _ClassVar[int]
    CLEARED_FIELD_NUMBER: _ClassVar[int]
    record: _refs_pb2.NeedRecordRef
    cleared: bool
    def __init__(self, record: _Optional[_Union[_refs_pb2.NeedRecordRef, _Mapping]] = ..., cleared: _Optional[bool] = ...) -> None: ...

class ListFollowsRequest(_message.Message):
    __slots__ = ("workspace", "unread")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    UNREAD_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    unread: bool
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., unread: _Optional[bool] = ...) -> None: ...

class ListFollowsResponse(_message.Message):
    __slots__ = ("follows", "linked")
    FOLLOWS_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    follows: _containers.RepeatedCompositeFieldContainer[_attention_pb2.Follow]
    linked: _common_pb2.Linked
    def __init__(self, follows: _Optional[_Iterable[_Union[_attention_pb2.Follow, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class CreateFollowRequest(_message.Message):
    __slots__ = ("workspace", "post")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    post: _refs_pb2.PostRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ...) -> None: ...

class CreateFollowResponse(_message.Message):
    __slots__ = ("follow", "linked")
    FOLLOW_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    follow: _attention_pb2.Follow
    linked: _common_pb2.Linked
    def __init__(self, follow: _Optional[_Union[_attention_pb2.Follow, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class DeleteFollowRequest(_message.Message):
    __slots__ = ("workspace", "post")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    post: _refs_pb2.PostRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ...) -> None: ...

class DeleteFollowResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class CompleteFollowRequest(_message.Message):
    __slots__ = ("workspace", "post")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    post: _refs_pb2.PostRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ...) -> None: ...

class CompleteFollowResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class CreateEngagementRequest(_message.Message):
    __slots__ = ("workspace", "thread", "task", "source", "query")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    TASK_FIELD_NUMBER: _ClassVar[int]
    SOURCE_FIELD_NUMBER: _ClassVar[int]
    QUERY_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    thread: _refs_pb2.ThreadRef
    task: _refs_pb2.TaskRef
    source: _attention_pb2.Engagement.Source
    query: str
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., thread: _Optional[_Union[_refs_pb2.ThreadRef, _Mapping]] = ..., task: _Optional[_Union[_refs_pb2.TaskRef, _Mapping]] = ..., source: _Optional[_Union[_attention_pb2.Engagement.Source, str]] = ..., query: _Optional[str] = ...) -> None: ...

class CreateEngagementResponse(_message.Message):
    __slots__ = ("engagement",)
    ENGAGEMENT_FIELD_NUMBER: _ClassVar[int]
    engagement: _attention_pb2.Engagement
    def __init__(self, engagement: _Optional[_Union[_attention_pb2.Engagement, _Mapping]] = ...) -> None: ...

class CloseEngagementRequest(_message.Message):
    __slots__ = ("workspace", "engagement", "dwell", "read_to_end")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    ENGAGEMENT_FIELD_NUMBER: _ClassVar[int]
    DWELL_FIELD_NUMBER: _ClassVar[int]
    READ_TO_END_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    engagement: _refs_pb2.EngagementRef
    dwell: _duration_pb2.Duration
    read_to_end: bool
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., engagement: _Optional[_Union[_refs_pb2.EngagementRef, _Mapping]] = ..., dwell: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ..., read_to_end: _Optional[bool] = ...) -> None: ...

class CloseEngagementResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...
