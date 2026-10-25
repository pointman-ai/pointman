import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.protobuf import duration_pb2 as _duration_pb2
from pointman.v1 import agents_pb2 as _agents_pb2
from pointman.v1 import blocks_pb2 as _blocks_pb2
from pointman.v1 import common_pb2 as _common_pb2
from pointman.v1 import conversations_pb2 as _conversations_pb2
from pointman.v1 import ids_pb2 as _ids_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import people_pb2 as _people_pb2
from pointman.v1 import projects_pb2 as _projects_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class ListChannelsRequest(_message.Message):
    __slots__ = ("workspace", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListChannelsResponse(_message.Message):
    __slots__ = ("channels", "linked", "page")
    CHANNELS_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    channels: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.Channel]
    linked: _common_pb2.Linked
    page: _common_pb2.PageInfo
    def __init__(self, channels: _Optional[_Iterable[_Union[_conversations_pb2.Channel, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class GetChannelRequest(_message.Message):
    __slots__ = ("workspace", "channel")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    channel: _ids_pb2.ChannelId
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., channel: _Optional[_Union[_ids_pb2.ChannelId, _Mapping]] = ...) -> None: ...

class CreateChannelRequest(_message.Message):
    __slots__ = ("workspace", "name", "topic")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    TOPIC_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    name: str
    topic: str
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., name: _Optional[str] = ..., topic: _Optional[str] = ...) -> None: ...

class UpdateChannelRequest(_message.Message):
    __slots__ = ("workspace", "channel", "name")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    channel: _ids_pb2.ChannelId
    name: str
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., channel: _Optional[_Union[_ids_pb2.ChannelId, _Mapping]] = ..., name: _Optional[str] = ...) -> None: ...

class DeleteChannelRequest(_message.Message):
    __slots__ = ("workspace", "channel")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    channel: _ids_pb2.ChannelId
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., channel: _Optional[_Union[_ids_pb2.ChannelId, _Mapping]] = ...) -> None: ...

class DeleteChannelResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class RestoreChannelRequest(_message.Message):
    __slots__ = ("workspace", "channel")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    channel: _ids_pb2.ChannelId
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., channel: _Optional[_Union[_ids_pb2.ChannelId, _Mapping]] = ...) -> None: ...

class OpenDmRequest(_message.Message):
    __slots__ = ("workspace", "members")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    MEMBERS_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    members: _containers.RepeatedCompositeFieldContainer[_people_pb2.MemberRef]
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., members: _Optional[_Iterable[_Union[_people_pb2.MemberRef, _Mapping]]] = ...) -> None: ...

class ListThreadsRequest(_message.Message):
    __slots__ = ("workspace", "channel", "project", "page", "archived")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    ARCHIVED_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    channel: _ids_pb2.ChannelId
    project: _projects_pb2.ProjectRef
    page: _common_pb2.PageRequest
    archived: bool
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., channel: _Optional[_Union[_ids_pb2.ChannelId, _Mapping]] = ..., project: _Optional[_Union[_projects_pb2.ProjectRef, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ..., archived: _Optional[bool] = ...) -> None: ...

class ListThreadsResponse(_message.Message):
    __slots__ = ("threads", "linked", "page")
    THREADS_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    threads: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.Thread]
    linked: _common_pb2.Linked
    page: _common_pb2.PageInfo
    def __init__(self, threads: _Optional[_Iterable[_Union[_conversations_pb2.Thread, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class GetThreadRequest(_message.Message):
    __slots__ = ("workspace", "thread", "include_posts", "include_pins", "limit", "include_runs", "include_available")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    INCLUDE_POSTS_FIELD_NUMBER: _ClassVar[int]
    INCLUDE_PINS_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    INCLUDE_RUNS_FIELD_NUMBER: _ClassVar[int]
    INCLUDE_AVAILABLE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    thread: _ids_pb2.ThreadId
    include_posts: bool
    include_pins: bool
    limit: int
    include_runs: bool
    include_available: bool
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., thread: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ..., include_posts: _Optional[bool] = ..., include_pins: _Optional[bool] = ..., limit: _Optional[int] = ..., include_runs: _Optional[bool] = ..., include_available: _Optional[bool] = ...) -> None: ...

class CreateThreadRequest(_message.Message):
    __slots__ = ("workspace", "channel", "title", "blocks", "task", "request_id", "needs", "expect", "waiting_on")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    BLOCKS_FIELD_NUMBER: _ClassVar[int]
    TASK_FIELD_NUMBER: _ClassVar[int]
    REQUEST_ID_FIELD_NUMBER: _ClassVar[int]
    NEEDS_FIELD_NUMBER: _ClassVar[int]
    EXPECT_FIELD_NUMBER: _ClassVar[int]
    WAITING_ON_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    channel: _ids_pb2.ChannelId
    title: str
    blocks: _containers.RepeatedCompositeFieldContainer[_blocks_pb2.Block]
    task: _projects_pb2.TaskRef
    request_id: str
    needs: _containers.RepeatedCompositeFieldContainer[_people_pb2.MemberRef]
    expect: _duration_pb2.Duration
    waiting_on: _containers.RepeatedCompositeFieldContainer[_people_pb2.MemberRef]
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., channel: _Optional[_Union[_ids_pb2.ChannelId, _Mapping]] = ..., title: _Optional[str] = ..., blocks: _Optional[_Iterable[_Union[_blocks_pb2.Block, _Mapping]]] = ..., task: _Optional[_Union[_projects_pb2.TaskRef, _Mapping]] = ..., request_id: _Optional[str] = ..., needs: _Optional[_Iterable[_Union[_people_pb2.MemberRef, _Mapping]]] = ..., expect: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ..., waiting_on: _Optional[_Iterable[_Union[_people_pb2.MemberRef, _Mapping]]] = ...) -> None: ...

class UpdateThreadRequest(_message.Message):
    __slots__ = ("workspace", "thread", "title")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    thread: _ids_pb2.ThreadId
    title: str
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., thread: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ..., title: _Optional[str] = ...) -> None: ...

class SearchThreadsRequest(_message.Message):
    __slots__ = ("workspace", "query", "limit", "kinds")
    class Kind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        KIND_UNSPECIFIED: _ClassVar[SearchThreadsRequest.Kind]
        KIND_THREAD: _ClassVar[SearchThreadsRequest.Kind]
        KIND_ITEM: _ClassVar[SearchThreadsRequest.Kind]
    KIND_UNSPECIFIED: SearchThreadsRequest.Kind
    KIND_THREAD: SearchThreadsRequest.Kind
    KIND_ITEM: SearchThreadsRequest.Kind
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    QUERY_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    KINDS_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    query: str
    limit: int
    kinds: _containers.RepeatedScalarFieldContainer[SearchThreadsRequest.Kind]
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., query: _Optional[str] = ..., limit: _Optional[int] = ..., kinds: _Optional[_Iterable[_Union[SearchThreadsRequest.Kind, str]]] = ...) -> None: ...

class SearchThreadsResponse(_message.Message):
    __slots__ = ("hits", "linked")
    class Hit(_message.Message):
        __slots__ = ("score", "thread", "item")
        SCORE_FIELD_NUMBER: _ClassVar[int]
        THREAD_FIELD_NUMBER: _ClassVar[int]
        ITEM_FIELD_NUMBER: _ClassVar[int]
        score: float
        thread: _conversations_pb2.Thread
        item: _projects_pb2.ItemRef
        def __init__(self, score: _Optional[float] = ..., thread: _Optional[_Union[_conversations_pb2.Thread, _Mapping]] = ..., item: _Optional[_Union[_projects_pb2.ItemRef, _Mapping]] = ...) -> None: ...
    HITS_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    hits: _containers.RepeatedCompositeFieldContainer[SearchThreadsResponse.Hit]
    linked: _common_pb2.Linked
    def __init__(self, hits: _Optional[_Iterable[_Union[SearchThreadsResponse.Hit, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class ListThreadPinsRequest(_message.Message):
    __slots__ = ("workspace", "thread")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    thread: _ids_pb2.ThreadId
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., thread: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ...) -> None: ...

class ListThreadPinsResponse(_message.Message):
    __slots__ = ("thread_pins", "linked")
    THREAD_PINS_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    thread_pins: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.ThreadPin]
    linked: _common_pb2.Linked
    def __init__(self, thread_pins: _Optional[_Iterable[_Union[_conversations_pb2.ThreadPin, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class ListThreadFilesRequest(_message.Message):
    __slots__ = ("workspace", "thread")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    thread: _ids_pb2.ThreadId
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., thread: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ...) -> None: ...

class ListThreadFilesResponse(_message.Message):
    __slots__ = ("thread_files", "linked")
    THREAD_FILES_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    thread_files: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.ThreadFile]
    linked: _common_pb2.Linked
    def __init__(self, thread_files: _Optional[_Iterable[_Union[_conversations_pb2.ThreadFile, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class CreateGithubWatchRequest(_message.Message):
    __slots__ = ("workspace", "thread", "pr")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    PR_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    thread: _ids_pb2.ThreadId
    pr: str
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., thread: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ..., pr: _Optional[str] = ...) -> None: ...

class CreateGithubWatchResponse(_message.Message):
    __slots__ = ("github_watch", "post", "linked")
    GITHUB_WATCH_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    github_watch: _conversations_pb2.GithubWatch
    post: _ids_pb2.PostId
    linked: _common_pb2.Linked
    def __init__(self, github_watch: _Optional[_Union[_conversations_pb2.GithubWatch, _Mapping]] = ..., post: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class ListGithubWatchesRequest(_message.Message):
    __slots__ = ("workspace", "thread")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    thread: _ids_pb2.ThreadId
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., thread: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ...) -> None: ...

class ListGithubWatchesResponse(_message.Message):
    __slots__ = ("github_watches", "linked")
    GITHUB_WATCHES_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    github_watches: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.GithubWatch]
    linked: _common_pb2.Linked
    def __init__(self, github_watches: _Optional[_Iterable[_Union[_conversations_pb2.GithubWatch, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class DeleteGithubWatchRequest(_message.Message):
    __slots__ = ("workspace", "thread", "github_watch")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    GITHUB_WATCH_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    thread: _ids_pb2.ThreadId
    github_watch: _ids_pb2.GithubWatchId
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., thread: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ..., github_watch: _Optional[_Union[_ids_pb2.GithubWatchId, _Mapping]] = ...) -> None: ...

class DeleteGithubWatchResponse(_message.Message):
    __slots__ = ("post",)
    POST_FIELD_NUMBER: _ClassVar[int]
    post: _ids_pb2.PostId
    def __init__(self, post: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ...) -> None: ...

class ListCommandsRequest(_message.Message):
    __slots__ = ("workspace",)
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ...) -> None: ...

class ListCommandsResponse(_message.Message):
    __slots__ = ("commands",)
    COMMANDS_FIELD_NUMBER: _ClassVar[int]
    commands: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.Command]
    def __init__(self, commands: _Optional[_Iterable[_Union[_conversations_pb2.Command, _Mapping]]] = ...) -> None: ...

class RunCommandRequest(_message.Message):
    __slots__ = ("workspace", "command", "args", "thread")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    COMMAND_FIELD_NUMBER: _ClassVar[int]
    ARGS_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    command: str
    args: str
    thread: _ids_pb2.ThreadId
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., command: _Optional[str] = ..., args: _Optional[str] = ..., thread: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ...) -> None: ...

class RunCommandResponse(_message.Message):
    __slots__ = ("reply", "post", "setup")
    class Setup(_message.Message):
        __slots__ = ("approval", "decides")
        APPROVAL_FIELD_NUMBER: _ClassVar[int]
        DECIDES_FIELD_NUMBER: _ClassVar[int]
        approval: _ids_pb2.ApprovalId
        decides: _containers.RepeatedCompositeFieldContainer[_ids_pb2.MemberId]
        def __init__(self, approval: _Optional[_Union[_ids_pb2.ApprovalId, _Mapping]] = ..., decides: _Optional[_Iterable[_Union[_ids_pb2.MemberId, _Mapping]]] = ...) -> None: ...
    REPLY_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    SETUP_FIELD_NUMBER: _ClassVar[int]
    reply: str
    post: _ids_pb2.PostId
    setup: RunCommandResponse.Setup
    def __init__(self, reply: _Optional[str] = ..., post: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ..., setup: _Optional[_Union[RunCommandResponse.Setup, _Mapping]] = ...) -> None: ...

class GetChannelResponse(_message.Message):
    __slots__ = ("channel", "linked")
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    channel: _conversations_pb2.Channel
    linked: _common_pb2.Linked
    def __init__(self, channel: _Optional[_Union[_conversations_pb2.Channel, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class CreateChannelResponse(_message.Message):
    __slots__ = ("channel", "linked")
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    channel: _conversations_pb2.Channel
    linked: _common_pb2.Linked
    def __init__(self, channel: _Optional[_Union[_conversations_pb2.Channel, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class UpdateChannelResponse(_message.Message):
    __slots__ = ("channel", "linked")
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    channel: _conversations_pb2.Channel
    linked: _common_pb2.Linked
    def __init__(self, channel: _Optional[_Union[_conversations_pb2.Channel, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class RestoreChannelResponse(_message.Message):
    __slots__ = ("channel", "linked")
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    channel: _conversations_pb2.Channel
    linked: _common_pb2.Linked
    def __init__(self, channel: _Optional[_Union[_conversations_pb2.Channel, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class OpenDmResponse(_message.Message):
    __slots__ = ("channel", "linked")
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    channel: _conversations_pb2.Channel
    linked: _common_pb2.Linked
    def __init__(self, channel: _Optional[_Union[_conversations_pb2.Channel, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class GetThreadResponse(_message.Message):
    __slots__ = ("thread", "linked", "present", "status", "posts", "activity", "earlier", "pins", "runs", "available")
    THREAD_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    PRESENT_FIELD_NUMBER: _ClassVar[int]
    STATUS_FIELD_NUMBER: _ClassVar[int]
    POSTS_FIELD_NUMBER: _ClassVar[int]
    ACTIVITY_FIELD_NUMBER: _ClassVar[int]
    EARLIER_FIELD_NUMBER: _ClassVar[int]
    PINS_FIELD_NUMBER: _ClassVar[int]
    RUNS_FIELD_NUMBER: _ClassVar[int]
    AVAILABLE_FIELD_NUMBER: _ClassVar[int]
    thread: _conversations_pb2.Thread
    linked: _common_pb2.Linked
    present: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.Presence]
    status: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.StatusLine]
    posts: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.Post]
    activity: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.PostActivity]
    earlier: str
    pins: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.ThreadPin]
    runs: _containers.RepeatedCompositeFieldContainer[_agents_pb2.Run]
    available: _containers.RepeatedCompositeFieldContainer[_agents_pb2.Available]
    def __init__(self, thread: _Optional[_Union[_conversations_pb2.Thread, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., present: _Optional[_Iterable[_Union[_conversations_pb2.Presence, _Mapping]]] = ..., status: _Optional[_Iterable[_Union[_conversations_pb2.StatusLine, _Mapping]]] = ..., posts: _Optional[_Iterable[_Union[_conversations_pb2.Post, _Mapping]]] = ..., activity: _Optional[_Iterable[_Union[_conversations_pb2.PostActivity, _Mapping]]] = ..., earlier: _Optional[str] = ..., pins: _Optional[_Iterable[_Union[_conversations_pb2.ThreadPin, _Mapping]]] = ..., runs: _Optional[_Iterable[_Union[_agents_pb2.Run, _Mapping]]] = ..., available: _Optional[_Iterable[_Union[_agents_pb2.Available, _Mapping]]] = ...) -> None: ...

class CreateThreadResponse(_message.Message):
    __slots__ = ("thread", "linked")
    THREAD_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    thread: _conversations_pb2.Thread
    linked: _common_pb2.Linked
    def __init__(self, thread: _Optional[_Union[_conversations_pb2.Thread, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class UpdateThreadResponse(_message.Message):
    __slots__ = ("thread", "linked")
    THREAD_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    thread: _conversations_pb2.Thread
    linked: _common_pb2.Linked
    def __init__(self, thread: _Optional[_Union[_conversations_pb2.Thread, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class ArchiveThreadRequest(_message.Message):
    __slots__ = ("workspace", "thread")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    thread: _ids_pb2.ThreadId
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., thread: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ...) -> None: ...

class ArchiveThreadResponse(_message.Message):
    __slots__ = ("thread", "linked")
    THREAD_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    thread: _conversations_pb2.Thread
    linked: _common_pb2.Linked
    def __init__(self, thread: _Optional[_Union[_conversations_pb2.Thread, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class RestoreThreadRequest(_message.Message):
    __slots__ = ("workspace", "thread")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    thread: _ids_pb2.ThreadId
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., thread: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ...) -> None: ...

class RestoreThreadResponse(_message.Message):
    __slots__ = ("thread", "linked")
    THREAD_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    thread: _conversations_pb2.Thread
    linked: _common_pb2.Linked
    def __init__(self, thread: _Optional[_Union[_conversations_pb2.Thread, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...
