import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.protobuf import duration_pb2 as _duration_pb2
from google.protobuf import field_mask_pb2 as _field_mask_pb2
from pointman.v1 import agents_pb2 as _agents_pb2
from pointman.v1 import blocks_pb2 as _blocks_pb2
from pointman.v1 import common_pb2 as _common_pb2
from pointman.v1 import conversations_pb2 as _conversations_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class ListChannelsRequest(_message.Message):
    __slots__ = ("workspace", "page", "group", "item", "kind", "archived")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    GROUP_FIELD_NUMBER: _ClassVar[int]
    ITEM_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    ARCHIVED_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    page: _common_pb2.PageRequest
    group: _refs_pb2.GroupRef
    item: _refs_pb2.ItemRef
    kind: _conversations_pb2.Channel.Kind
    archived: bool
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ..., group: _Optional[_Union[_refs_pb2.GroupRef, _Mapping]] = ..., item: _Optional[_Union[_refs_pb2.ItemRef, _Mapping]] = ..., kind: _Optional[_Union[_conversations_pb2.Channel.Kind, str]] = ..., archived: _Optional[bool] = ...) -> None: ...

class ListChannelsResponse(_message.Message):
    __slots__ = ("channels", "linked", "page")
    CHANNELS_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    channels: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.Channel]
    linked: _common_pb2.Linked
    page: _common_pb2.PageInfo
    def __init__(self, channels: _Optional[_Iterable[_Union[_conversations_pb2.Channel, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class BrowseChannelsRequest(_message.Message):
    __slots__ = ("workspace", "query", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    QUERY_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    query: str
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., query: _Optional[str] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class BrowseChannelsResponse(_message.Message):
    __slots__ = ("channels", "linked", "page")
    CHANNELS_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    channels: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.Channel]
    linked: _common_pb2.Linked
    page: _common_pb2.PageInfo
    def __init__(self, channels: _Optional[_Iterable[_Union[_conversations_pb2.Channel, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class GetChannelRequest(_message.Message):
    __slots__ = ("workspace", "channel", "include_posts", "include_pins", "limit", "include_runs", "include_available")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    INCLUDE_POSTS_FIELD_NUMBER: _ClassVar[int]
    INCLUDE_PINS_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    INCLUDE_RUNS_FIELD_NUMBER: _ClassVar[int]
    INCLUDE_AVAILABLE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    channel: _refs_pb2.ChannelRef
    include_posts: bool
    include_pins: bool
    limit: int
    include_runs: bool
    include_available: bool
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ..., include_posts: _Optional[bool] = ..., include_pins: _Optional[bool] = ..., limit: _Optional[int] = ..., include_runs: _Optional[bool] = ..., include_available: _Optional[bool] = ...) -> None: ...

class GetChannelResponse(_message.Message):
    __slots__ = ("channel", "linked", "present", "status", "posts", "activity", "earlier", "pins", "runs", "available")
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    PRESENT_FIELD_NUMBER: _ClassVar[int]
    STATUS_FIELD_NUMBER: _ClassVar[int]
    POSTS_FIELD_NUMBER: _ClassVar[int]
    ACTIVITY_FIELD_NUMBER: _ClassVar[int]
    EARLIER_FIELD_NUMBER: _ClassVar[int]
    PINS_FIELD_NUMBER: _ClassVar[int]
    RUNS_FIELD_NUMBER: _ClassVar[int]
    AVAILABLE_FIELD_NUMBER: _ClassVar[int]
    channel: _conversations_pb2.Channel
    linked: _common_pb2.Linked
    present: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.Presence]
    status: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.StatusLine]
    posts: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.Post]
    activity: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.PostActivity]
    earlier: str
    pins: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.ChannelPin]
    runs: _containers.RepeatedCompositeFieldContainer[_agents_pb2.Run]
    available: _containers.RepeatedCompositeFieldContainer[_agents_pb2.Available]
    def __init__(self, channel: _Optional[_Union[_conversations_pb2.Channel, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., present: _Optional[_Iterable[_Union[_conversations_pb2.Presence, _Mapping]]] = ..., status: _Optional[_Iterable[_Union[_conversations_pb2.StatusLine, _Mapping]]] = ..., posts: _Optional[_Iterable[_Union[_conversations_pb2.Post, _Mapping]]] = ..., activity: _Optional[_Iterable[_Union[_conversations_pb2.PostActivity, _Mapping]]] = ..., earlier: _Optional[str] = ..., pins: _Optional[_Iterable[_Union[_conversations_pb2.ChannelPin, _Mapping]]] = ..., runs: _Optional[_Iterable[_Union[_agents_pb2.Run, _Mapping]]] = ..., available: _Optional[_Iterable[_Union[_agents_pb2.Available, _Mapping]]] = ...) -> None: ...

class CreateChannelRequest(_message.Message):
    __slots__ = ("workspace", "name", "topic", "item", "blocks", "request_id", "needs", "expect", "waiting_on")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    TOPIC_FIELD_NUMBER: _ClassVar[int]
    ITEM_FIELD_NUMBER: _ClassVar[int]
    BLOCKS_FIELD_NUMBER: _ClassVar[int]
    REQUEST_ID_FIELD_NUMBER: _ClassVar[int]
    NEEDS_FIELD_NUMBER: _ClassVar[int]
    EXPECT_FIELD_NUMBER: _ClassVar[int]
    WAITING_ON_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    name: str
    topic: str
    item: _refs_pb2.ItemRef
    blocks: _containers.RepeatedCompositeFieldContainer[_blocks_pb2.Block]
    request_id: str
    needs: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
    expect: _duration_pb2.Duration
    waiting_on: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., name: _Optional[str] = ..., topic: _Optional[str] = ..., item: _Optional[_Union[_refs_pb2.ItemRef, _Mapping]] = ..., blocks: _Optional[_Iterable[_Union[_blocks_pb2.Block, _Mapping]]] = ..., request_id: _Optional[str] = ..., needs: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ..., expect: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ..., waiting_on: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ...) -> None: ...

class CreateChannelResponse(_message.Message):
    __slots__ = ("channel", "linked")
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    channel: _conversations_pb2.Channel
    linked: _common_pb2.Linked
    def __init__(self, channel: _Optional[_Union[_conversations_pb2.Channel, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class UpdateChannelRequest(_message.Message):
    __slots__ = ("workspace", "channel", "name", "topic", "item", "update_mask")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    TOPIC_FIELD_NUMBER: _ClassVar[int]
    ITEM_FIELD_NUMBER: _ClassVar[int]
    UPDATE_MASK_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    channel: _refs_pb2.ChannelRef
    name: str
    topic: str
    item: _refs_pb2.ItemRef
    update_mask: _field_mask_pb2.FieldMask
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ..., name: _Optional[str] = ..., topic: _Optional[str] = ..., item: _Optional[_Union[_refs_pb2.ItemRef, _Mapping]] = ..., update_mask: _Optional[_Union[_field_mask_pb2.FieldMask, _Mapping]] = ...) -> None: ...

class UpdateChannelResponse(_message.Message):
    __slots__ = ("channel", "linked")
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    channel: _conversations_pb2.Channel
    linked: _common_pb2.Linked
    def __init__(self, channel: _Optional[_Union[_conversations_pb2.Channel, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class ArchiveChannelRequest(_message.Message):
    __slots__ = ("workspace", "channel")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    channel: _refs_pb2.ChannelRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ...) -> None: ...

class ArchiveChannelResponse(_message.Message):
    __slots__ = ("channel", "linked")
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    channel: _conversations_pb2.Channel
    linked: _common_pb2.Linked
    def __init__(self, channel: _Optional[_Union[_conversations_pb2.Channel, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class RestoreChannelRequest(_message.Message):
    __slots__ = ("workspace", "channel")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    channel: _refs_pb2.ChannelRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ...) -> None: ...

class RestoreChannelResponse(_message.Message):
    __slots__ = ("channel", "linked")
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    channel: _conversations_pb2.Channel
    linked: _common_pb2.Linked
    def __init__(self, channel: _Optional[_Union[_conversations_pb2.Channel, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class JoinChannelRequest(_message.Message):
    __slots__ = ("workspace", "channel")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    channel: _refs_pb2.ChannelRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ...) -> None: ...

class JoinChannelResponse(_message.Message):
    __slots__ = ("channel", "linked")
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    channel: _conversations_pb2.Channel
    linked: _common_pb2.Linked
    def __init__(self, channel: _Optional[_Union[_conversations_pb2.Channel, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class LeaveChannelRequest(_message.Message):
    __slots__ = ("workspace", "channel")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    channel: _refs_pb2.ChannelRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ...) -> None: ...

class LeaveChannelResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class ListChannelMembersRequest(_message.Message):
    __slots__ = ("workspace", "channel", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    channel: _refs_pb2.ChannelRef
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListChannelMembersResponse(_message.Message):
    __slots__ = ("members", "linked", "page")
    MEMBERS_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    members: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.ChannelMember]
    linked: _common_pb2.Linked
    page: _common_pb2.PageInfo
    def __init__(self, members: _Optional[_Iterable[_Union[_conversations_pb2.ChannelMember, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class OpenDmRequest(_message.Message):
    __slots__ = ("workspace", "members")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    MEMBERS_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    members: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., members: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ...) -> None: ...

class OpenDmResponse(_message.Message):
    __slots__ = ("channel", "linked")
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    channel: _conversations_pb2.Channel
    linked: _common_pb2.Linked
    def __init__(self, channel: _Optional[_Union[_conversations_pb2.Channel, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class GetThreadRequest(_message.Message):
    __slots__ = ("workspace", "post")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    post: _refs_pb2.PostRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ...) -> None: ...

class GetThreadResponse(_message.Message):
    __slots__ = ("thread", "linked")
    THREAD_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    thread: _conversations_pb2.Thread
    linked: _common_pb2.Linked
    def __init__(self, thread: _Optional[_Union[_conversations_pb2.Thread, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class ListGroupsRequest(_message.Message):
    __slots__ = ("workspace",)
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ...) -> None: ...

class ListGroupsResponse(_message.Message):
    __slots__ = ("groups", "linked")
    GROUPS_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    groups: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.Group]
    linked: _common_pb2.Linked
    def __init__(self, groups: _Optional[_Iterable[_Union[_conversations_pb2.Group, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class CreateGroupRequest(_message.Message):
    __slots__ = ("workspace", "name")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    name: str
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., name: _Optional[str] = ...) -> None: ...

class CreateGroupResponse(_message.Message):
    __slots__ = ("group", "linked")
    GROUP_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    group: _conversations_pb2.Group
    linked: _common_pb2.Linked
    def __init__(self, group: _Optional[_Union[_conversations_pb2.Group, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class UpdateGroupRequest(_message.Message):
    __slots__ = ("workspace", "group", "name", "folded", "after", "update_mask")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    GROUP_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    FOLDED_FIELD_NUMBER: _ClassVar[int]
    AFTER_FIELD_NUMBER: _ClassVar[int]
    UPDATE_MASK_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    group: _refs_pb2.GroupRef
    name: str
    folded: bool
    after: _refs_pb2.GroupRef
    update_mask: _field_mask_pb2.FieldMask
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., group: _Optional[_Union[_refs_pb2.GroupRef, _Mapping]] = ..., name: _Optional[str] = ..., folded: _Optional[bool] = ..., after: _Optional[_Union[_refs_pb2.GroupRef, _Mapping]] = ..., update_mask: _Optional[_Union[_field_mask_pb2.FieldMask, _Mapping]] = ...) -> None: ...

class UpdateGroupResponse(_message.Message):
    __slots__ = ("group", "linked")
    GROUP_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    group: _conversations_pb2.Group
    linked: _common_pb2.Linked
    def __init__(self, group: _Optional[_Union[_conversations_pb2.Group, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class DeleteGroupRequest(_message.Message):
    __slots__ = ("workspace", "group")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    GROUP_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    group: _refs_pb2.GroupRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., group: _Optional[_Union[_refs_pb2.GroupRef, _Mapping]] = ...) -> None: ...

class DeleteGroupResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class MoveChannelRequest(_message.Message):
    __slots__ = ("workspace", "channel", "group", "after")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    GROUP_FIELD_NUMBER: _ClassVar[int]
    AFTER_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    channel: _refs_pb2.ChannelRef
    group: _refs_pb2.GroupRef
    after: _refs_pb2.ChannelRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ..., group: _Optional[_Union[_refs_pb2.GroupRef, _Mapping]] = ..., after: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ...) -> None: ...

class MoveChannelResponse(_message.Message):
    __slots__ = ("group", "linked")
    GROUP_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    group: _conversations_pb2.Group
    linked: _common_pb2.Linked
    def __init__(self, group: _Optional[_Union[_conversations_pb2.Group, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class ListChannelPinsRequest(_message.Message):
    __slots__ = ("workspace", "channel")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    channel: _refs_pb2.ChannelRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ...) -> None: ...

class ListChannelPinsResponse(_message.Message):
    __slots__ = ("channel_pins", "linked")
    CHANNEL_PINS_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    channel_pins: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.ChannelPin]
    linked: _common_pb2.Linked
    def __init__(self, channel_pins: _Optional[_Iterable[_Union[_conversations_pb2.ChannelPin, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class ListChannelFilesRequest(_message.Message):
    __slots__ = ("workspace", "channel")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    channel: _refs_pb2.ChannelRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ...) -> None: ...

class ListChannelFilesResponse(_message.Message):
    __slots__ = ("channel_files", "linked")
    CHANNEL_FILES_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    channel_files: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.ChannelFile]
    linked: _common_pb2.Linked
    def __init__(self, channel_files: _Optional[_Iterable[_Union[_conversations_pb2.ChannelFile, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class CreateGithubWatchRequest(_message.Message):
    __slots__ = ("workspace", "pr", "channel", "in_thread")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PR_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    IN_THREAD_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    pr: str
    channel: _refs_pb2.ChannelRef
    in_thread: _refs_pb2.PostRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., pr: _Optional[str] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ..., in_thread: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ...) -> None: ...

class CreateGithubWatchResponse(_message.Message):
    __slots__ = ("github_watch", "post", "linked")
    GITHUB_WATCH_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    github_watch: _conversations_pb2.GithubWatch
    post: _refs_pb2.PostRef
    linked: _common_pb2.Linked
    def __init__(self, github_watch: _Optional[_Union[_conversations_pb2.GithubWatch, _Mapping]] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class ListGithubWatchesRequest(_message.Message):
    __slots__ = ("workspace", "channel")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    channel: _refs_pb2.ChannelRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ...) -> None: ...

class ListGithubWatchesResponse(_message.Message):
    __slots__ = ("github_watches", "linked")
    GITHUB_WATCHES_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    github_watches: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.GithubWatch]
    linked: _common_pb2.Linked
    def __init__(self, github_watches: _Optional[_Iterable[_Union[_conversations_pb2.GithubWatch, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class DeleteGithubWatchRequest(_message.Message):
    __slots__ = ("workspace", "github_watch", "channel")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    GITHUB_WATCH_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    github_watch: _refs_pb2.GithubWatchRef
    channel: _refs_pb2.ChannelRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., github_watch: _Optional[_Union[_refs_pb2.GithubWatchRef, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ...) -> None: ...

class DeleteGithubWatchResponse(_message.Message):
    __slots__ = ("post",)
    POST_FIELD_NUMBER: _ClassVar[int]
    post: _refs_pb2.PostRef
    def __init__(self, post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ...) -> None: ...

class ListCommandsRequest(_message.Message):
    __slots__ = ("workspace",)
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ...) -> None: ...

class ListCommandsResponse(_message.Message):
    __slots__ = ("commands",)
    COMMANDS_FIELD_NUMBER: _ClassVar[int]
    commands: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.Command]
    def __init__(self, commands: _Optional[_Iterable[_Union[_conversations_pb2.Command, _Mapping]]] = ...) -> None: ...

class RunCommandRequest(_message.Message):
    __slots__ = ("workspace", "command", "args", "channel", "in_thread")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    COMMAND_FIELD_NUMBER: _ClassVar[int]
    ARGS_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    IN_THREAD_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    command: str
    args: str
    channel: _refs_pb2.ChannelRef
    in_thread: _refs_pb2.PostRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., command: _Optional[str] = ..., args: _Optional[str] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ..., in_thread: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ...) -> None: ...

class CancelCommandRequest(_message.Message):
    __slots__ = ("workspace", "post")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    post: _refs_pb2.PostRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ...) -> None: ...

class CancelCommandResponse(_message.Message):
    __slots__ = ("post",)
    POST_FIELD_NUMBER: _ClassVar[int]
    post: _refs_pb2.PostRef
    def __init__(self, post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ...) -> None: ...

class RunCommandResponse(_message.Message):
    __slots__ = ("reply", "post", "setup")
    class Setup(_message.Message):
        __slots__ = ("approval", "decides")
        APPROVAL_FIELD_NUMBER: _ClassVar[int]
        DECIDES_FIELD_NUMBER: _ClassVar[int]
        approval: _refs_pb2.ApprovalRef
        decides: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
        def __init__(self, approval: _Optional[_Union[_refs_pb2.ApprovalRef, _Mapping]] = ..., decides: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ...) -> None: ...
    REPLY_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    SETUP_FIELD_NUMBER: _ClassVar[int]
    reply: str
    post: _refs_pb2.PostRef
    setup: RunCommandResponse.Setup
    def __init__(self, reply: _Optional[str] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., setup: _Optional[_Union[RunCommandResponse.Setup, _Mapping]] = ...) -> None: ...
