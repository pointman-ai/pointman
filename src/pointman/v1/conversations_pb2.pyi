import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.api import field_behavior_pb2 as _field_behavior_pb2
from google.api import resource_pb2 as _resource_pb2
from google.protobuf import duration_pb2 as _duration_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import blocks_pb2 as _blocks_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import people_pb2 as _people_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from pointman.v1 import text_pb2 as _text_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class Workspace(_message.Message):
    __slots__ = ("id", "slug", "name", "role", "trace_days")
    ID_FIELD_NUMBER: _ClassVar[int]
    SLUG_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    ROLE_FIELD_NUMBER: _ClassVar[int]
    TRACE_DAYS_FIELD_NUMBER: _ClassVar[int]
    id: str
    slug: str
    name: str
    role: _people_pb2.Member.Role
    trace_days: int
    def __init__(self, id: _Optional[str] = ..., slug: _Optional[str] = ..., name: _Optional[str] = ..., role: _Optional[_Union[_people_pb2.Member.Role, str]] = ..., trace_days: _Optional[int] = ...) -> None: ...

class Channel(_message.Message):
    __slots__ = ("id", "workspace", "kind", "name", "topic", "members", "last_post_at", "archived_at", "unread", "mentions", "thread_count", "latest_thread", "last_post")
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
    UNREAD_FIELD_NUMBER: _ClassVar[int]
    MENTIONS_FIELD_NUMBER: _ClassVar[int]
    THREAD_COUNT_FIELD_NUMBER: _ClassVar[int]
    LATEST_THREAD_FIELD_NUMBER: _ClassVar[int]
    LAST_POST_FIELD_NUMBER: _ClassVar[int]
    id: str
    workspace: _refs_pb2.WorkspaceRef
    kind: Channel.Kind
    name: str
    topic: str
    members: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
    last_post_at: _timestamp_pb2.Timestamp
    archived_at: _timestamp_pb2.Timestamp
    unread: int
    mentions: int
    thread_count: int
    latest_thread: _refs_pb2.ThreadRef
    last_post: _refs_pb2.PostRef
    def __init__(self, id: _Optional[str] = ..., workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., kind: _Optional[_Union[Channel.Kind, str]] = ..., name: _Optional[str] = ..., topic: _Optional[str] = ..., members: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ..., last_post_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., archived_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., unread: _Optional[int] = ..., mentions: _Optional[int] = ..., thread_count: _Optional[int] = ..., latest_thread: _Optional[_Union[_refs_pb2.ThreadRef, _Mapping]] = ..., last_post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ...) -> None: ...

class Dm(_message.Message):
    __slots__ = ("id", "members")
    ID_FIELD_NUMBER: _ClassVar[int]
    MEMBERS_FIELD_NUMBER: _ClassVar[int]
    id: str
    members: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
    def __init__(self, id: _Optional[str] = ..., members: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ...) -> None: ...

class ChannelSummary(_message.Message):
    __slots__ = ("id", "kind", "name")
    ID_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    id: str
    kind: Channel.Kind
    name: str
    def __init__(self, id: _Optional[str] = ..., kind: _Optional[_Union[Channel.Kind, str]] = ..., name: _Optional[str] = ...) -> None: ...

class Thread(_message.Message):
    __slots__ = ("id", "channel", "title", "started_by", "created_at", "last_post_at", "replies", "item", "preview", "last_post", "file_count", "first_file", "unread", "mentions", "read_through", "sync", "archived_at", "archived_by")
    class Sync(_message.Message):
        __slots__ = ("id", "path", "paused")
        ID_FIELD_NUMBER: _ClassVar[int]
        PATH_FIELD_NUMBER: _ClassVar[int]
        PAUSED_FIELD_NUMBER: _ClassVar[int]
        id: str
        path: str
        paused: bool
        def __init__(self, id: _Optional[str] = ..., path: _Optional[str] = ..., paused: _Optional[bool] = ...) -> None: ...
    ID_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    STARTED_BY_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_FIELD_NUMBER: _ClassVar[int]
    LAST_POST_AT_FIELD_NUMBER: _ClassVar[int]
    REPLIES_FIELD_NUMBER: _ClassVar[int]
    ITEM_FIELD_NUMBER: _ClassVar[int]
    PREVIEW_FIELD_NUMBER: _ClassVar[int]
    LAST_POST_FIELD_NUMBER: _ClassVar[int]
    FILE_COUNT_FIELD_NUMBER: _ClassVar[int]
    FIRST_FILE_FIELD_NUMBER: _ClassVar[int]
    UNREAD_FIELD_NUMBER: _ClassVar[int]
    MENTIONS_FIELD_NUMBER: _ClassVar[int]
    READ_THROUGH_FIELD_NUMBER: _ClassVar[int]
    SYNC_FIELD_NUMBER: _ClassVar[int]
    ARCHIVED_AT_FIELD_NUMBER: _ClassVar[int]
    ARCHIVED_BY_FIELD_NUMBER: _ClassVar[int]
    id: str
    channel: _refs_pb2.ChannelRef
    title: str
    started_by: _refs_pb2.MemberRef
    created_at: _timestamp_pb2.Timestamp
    last_post_at: _timestamp_pb2.Timestamp
    replies: int
    item: _refs_pb2.ObjectRef
    preview: str
    last_post: _refs_pb2.PostRef
    file_count: int
    first_file: _refs_pb2.FileRef
    unread: int
    mentions: int
    read_through: _refs_pb2.PostRef
    sync: Thread.Sync
    archived_at: _timestamp_pb2.Timestamp
    archived_by: _refs_pb2.MemberRef
    def __init__(self, id: _Optional[str] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ..., title: _Optional[str] = ..., started_by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., created_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., last_post_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., replies: _Optional[int] = ..., item: _Optional[_Union[_refs_pb2.ObjectRef, _Mapping]] = ..., preview: _Optional[str] = ..., last_post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., file_count: _Optional[int] = ..., first_file: _Optional[_Union[_refs_pb2.FileRef, _Mapping]] = ..., unread: _Optional[int] = ..., mentions: _Optional[int] = ..., read_through: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., sync: _Optional[_Union[Thread.Sync, _Mapping]] = ..., archived_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., archived_by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ...) -> None: ...

class ThreadSummary(_message.Message):
    __slots__ = ("id", "title", "channel")
    ID_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    id: str
    title: str
    channel: _refs_pb2.ChannelRef
    def __init__(self, id: _Optional[str] = ..., title: _Optional[str] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ...) -> None: ...

class Post(_message.Message):
    __slots__ = ("id", "thread", "author", "created_at", "edited_at", "reply_to", "side_of", "also_in_thread", "blocks", "machine", "item", "tasks", "links", "call")
    ID_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    AUTHOR_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_FIELD_NUMBER: _ClassVar[int]
    EDITED_AT_FIELD_NUMBER: _ClassVar[int]
    REPLY_TO_FIELD_NUMBER: _ClassVar[int]
    SIDE_OF_FIELD_NUMBER: _ClassVar[int]
    ALSO_IN_THREAD_FIELD_NUMBER: _ClassVar[int]
    BLOCKS_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    ITEM_FIELD_NUMBER: _ClassVar[int]
    TASKS_FIELD_NUMBER: _ClassVar[int]
    LINKS_FIELD_NUMBER: _ClassVar[int]
    CALL_FIELD_NUMBER: _ClassVar[int]
    id: str
    thread: _refs_pb2.ThreadRef
    author: _refs_pb2.MemberRef
    created_at: _timestamp_pb2.Timestamp
    edited_at: _timestamp_pb2.Timestamp
    reply_to: _refs_pb2.PostRef
    side_of: _refs_pb2.PostRef
    also_in_thread: bool
    blocks: _containers.RepeatedCompositeFieldContainer[_blocks_pb2.Block]
    machine: _refs_pb2.MachineRef
    item: _refs_pb2.ObjectRef
    tasks: _containers.RepeatedCompositeFieldContainer[_refs_pb2.TaskRef]
    links: _containers.RepeatedScalarFieldContainer[str]
    call: _refs_pb2.CallRef
    def __init__(self, id: _Optional[str] = ..., thread: _Optional[_Union[_refs_pb2.ThreadRef, _Mapping]] = ..., author: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., created_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., edited_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., reply_to: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., side_of: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., also_in_thread: _Optional[bool] = ..., blocks: _Optional[_Iterable[_Union[_blocks_pb2.Block, _Mapping]]] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., item: _Optional[_Union[_refs_pb2.ObjectRef, _Mapping]] = ..., tasks: _Optional[_Iterable[_Union[_refs_pb2.TaskRef, _Mapping]]] = ..., links: _Optional[_Iterable[str]] = ..., call: _Optional[_Union[_refs_pb2.CallRef, _Mapping]] = ...) -> None: ...

class PostSummary(_message.Message):
    __slots__ = ("id", "thread", "author", "preview", "created_at")
    ID_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    AUTHOR_FIELD_NUMBER: _ClassVar[int]
    PREVIEW_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_FIELD_NUMBER: _ClassVar[int]
    id: str
    thread: _refs_pb2.ThreadRef
    author: _refs_pb2.MemberRef
    preview: str
    created_at: _timestamp_pb2.Timestamp
    def __init__(self, id: _Optional[str] = ..., thread: _Optional[_Union[_refs_pb2.ThreadRef, _Mapping]] = ..., author: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., preview: _Optional[str] = ..., created_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...

class PostActivity(_message.Message):
    __slots__ = ("post", "reactions", "side", "pinned", "refs")
    class Pinned(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        PINNED_UNSPECIFIED: _ClassVar[PostActivity.Pinned]
        PINNED_POST: _ClassVar[PostActivity.Pinned]
        PINNED_SIDE: _ClassVar[PostActivity.Pinned]
    PINNED_UNSPECIFIED: PostActivity.Pinned
    PINNED_POST: PostActivity.Pinned
    PINNED_SIDE: PostActivity.Pinned
    POST_FIELD_NUMBER: _ClassVar[int]
    REACTIONS_FIELD_NUMBER: _ClassVar[int]
    SIDE_FIELD_NUMBER: _ClassVar[int]
    PINNED_FIELD_NUMBER: _ClassVar[int]
    REFS_FIELD_NUMBER: _ClassVar[int]
    post: _refs_pb2.PostRef
    reactions: _containers.RepeatedCompositeFieldContainer[Reaction]
    side: SideThread
    pinned: PostActivity.Pinned
    refs: _containers.RepeatedCompositeFieldContainer[_text_pb2.TextRef]
    def __init__(self, post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., reactions: _Optional[_Iterable[_Union[Reaction, _Mapping]]] = ..., side: _Optional[_Union[SideThread, _Mapping]] = ..., pinned: _Optional[_Union[PostActivity.Pinned, str]] = ..., refs: _Optional[_Iterable[_Union[_text_pb2.TextRef, _Mapping]]] = ...) -> None: ...

class Reaction(_message.Message):
    __slots__ = ("emoji", "by")
    EMOJI_FIELD_NUMBER: _ClassVar[int]
    BY_FIELD_NUMBER: _ClassVar[int]
    emoji: str
    by: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
    def __init__(self, emoji: _Optional[str] = ..., by: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ...) -> None: ...

class SideThread(_message.Message):
    __slots__ = ("count", "last", "last_at", "people", "unread")
    COUNT_FIELD_NUMBER: _ClassVar[int]
    LAST_FIELD_NUMBER: _ClassVar[int]
    LAST_AT_FIELD_NUMBER: _ClassVar[int]
    PEOPLE_FIELD_NUMBER: _ClassVar[int]
    UNREAD_FIELD_NUMBER: _ClassVar[int]
    count: int
    last: _refs_pb2.PostRef
    last_at: _timestamp_pb2.Timestamp
    people: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
    unread: int
    def __init__(self, count: _Optional[int] = ..., last: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., last_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., people: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ..., unread: _Optional[int] = ...) -> None: ...

class Presence(_message.Message):
    __slots__ = ("member", "state", "doing", "working", "until")
    class State(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STATE_UNSPECIFIED: _ClassVar[Presence.State]
        STATE_ACTIVE: _ClassVar[Presence.State]
        STATE_WATCHING: _ClassVar[Presence.State]
    STATE_UNSPECIFIED: Presence.State
    STATE_ACTIVE: Presence.State
    STATE_WATCHING: Presence.State
    MEMBER_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    DOING_FIELD_NUMBER: _ClassVar[int]
    WORKING_FIELD_NUMBER: _ClassVar[int]
    UNTIL_FIELD_NUMBER: _ClassVar[int]
    member: _refs_pb2.MemberRef
    state: Presence.State
    doing: str
    working: bool
    until: _timestamp_pb2.Timestamp
    def __init__(self, member: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., state: _Optional[_Union[Presence.State, str]] = ..., doing: _Optional[str] = ..., working: _Optional[bool] = ..., until: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...

class StatusLine(_message.Message):
    __slots__ = ("member", "state", "doing", "since", "last_active_at", "waiting_on", "expect_by", "run", "thread")
    class State(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STATE_UNSPECIFIED: _ClassVar[StatusLine.State]
        STATE_WORKING: _ClassVar[StatusLine.State]
        STATE_QUIET: _ClassVar[StatusLine.State]
        STATE_WAITING: _ClassVar[StatusLine.State]
        STATE_OVERDUE: _ClassVar[StatusLine.State]
        STATE_OFFLINE: _ClassVar[StatusLine.State]
    STATE_UNSPECIFIED: StatusLine.State
    STATE_WORKING: StatusLine.State
    STATE_QUIET: StatusLine.State
    STATE_WAITING: StatusLine.State
    STATE_OVERDUE: StatusLine.State
    STATE_OFFLINE: StatusLine.State
    MEMBER_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    DOING_FIELD_NUMBER: _ClassVar[int]
    SINCE_FIELD_NUMBER: _ClassVar[int]
    LAST_ACTIVE_AT_FIELD_NUMBER: _ClassVar[int]
    WAITING_ON_FIELD_NUMBER: _ClassVar[int]
    EXPECT_BY_FIELD_NUMBER: _ClassVar[int]
    RUN_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    member: _refs_pb2.MemberRef
    state: StatusLine.State
    doing: str
    since: _timestamp_pb2.Timestamp
    last_active_at: _timestamp_pb2.Timestamp
    waiting_on: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
    expect_by: _timestamp_pb2.Timestamp
    run: _refs_pb2.RunRef
    thread: _refs_pb2.ThreadRef
    def __init__(self, member: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., state: _Optional[_Union[StatusLine.State, str]] = ..., doing: _Optional[str] = ..., since: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., last_active_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., waiting_on: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ..., expect_by: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., run: _Optional[_Union[_refs_pb2.RunRef, _Mapping]] = ..., thread: _Optional[_Union[_refs_pb2.ThreadRef, _Mapping]] = ...) -> None: ...

class ThreadPin(_message.Message):
    __slots__ = ("url", "title", "pinned_by", "pinned_at")
    URL_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    PINNED_BY_FIELD_NUMBER: _ClassVar[int]
    PINNED_AT_FIELD_NUMBER: _ClassVar[int]
    url: str
    title: str
    pinned_by: _refs_pb2.MemberRef
    pinned_at: _timestamp_pb2.Timestamp
    def __init__(self, url: _Optional[str] = ..., title: _Optional[str] = ..., pinned_by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., pinned_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...

class ThreadFile(_message.Message):
    __slots__ = ("post", "file", "version", "number", "timecode")
    POST_FIELD_NUMBER: _ClassVar[int]
    FILE_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    NUMBER_FIELD_NUMBER: _ClassVar[int]
    TIMECODE_FIELD_NUMBER: _ClassVar[int]
    post: _refs_pb2.PostRef
    file: _refs_pb2.FileRef
    version: _refs_pb2.FileVersionRef
    number: int
    timecode: _duration_pb2.Duration
    def __init__(self, post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., file: _Optional[_Union[_refs_pb2.FileRef, _Mapping]] = ..., version: _Optional[_Union[_refs_pb2.FileVersionRef, _Mapping]] = ..., number: _Optional[int] = ..., timecode: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ...) -> None: ...

class GithubWatch(_message.Message):
    __slots__ = ("id", "thread", "repo", "number", "sha", "asked_by", "created_at", "checked_at")
    ID_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    REPO_FIELD_NUMBER: _ClassVar[int]
    NUMBER_FIELD_NUMBER: _ClassVar[int]
    SHA_FIELD_NUMBER: _ClassVar[int]
    ASKED_BY_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_FIELD_NUMBER: _ClassVar[int]
    CHECKED_AT_FIELD_NUMBER: _ClassVar[int]
    id: str
    thread: _refs_pb2.ThreadRef
    repo: str
    number: int
    sha: str
    asked_by: _refs_pb2.MemberRef
    created_at: _timestamp_pb2.Timestamp
    checked_at: _timestamp_pb2.Timestamp
    def __init__(self, id: _Optional[str] = ..., thread: _Optional[_Union[_refs_pb2.ThreadRef, _Mapping]] = ..., repo: _Optional[str] = ..., number: _Optional[int] = ..., sha: _Optional[str] = ..., asked_by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., created_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., checked_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...

class PostPin(_message.Message):
    __slots__ = ("post", "thread", "channel", "side", "pinned_at", "author", "excerpt", "missing", "active_at", "unread")
    POST_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    SIDE_FIELD_NUMBER: _ClassVar[int]
    PINNED_AT_FIELD_NUMBER: _ClassVar[int]
    AUTHOR_FIELD_NUMBER: _ClassVar[int]
    EXCERPT_FIELD_NUMBER: _ClassVar[int]
    MISSING_FIELD_NUMBER: _ClassVar[int]
    ACTIVE_AT_FIELD_NUMBER: _ClassVar[int]
    UNREAD_FIELD_NUMBER: _ClassVar[int]
    post: _refs_pb2.PostRef
    thread: _refs_pb2.ThreadRef
    channel: _refs_pb2.ChannelRef
    side: bool
    pinned_at: _timestamp_pb2.Timestamp
    author: _refs_pb2.MemberRef
    excerpt: str
    missing: bool
    active_at: _timestamp_pb2.Timestamp
    unread: int
    def __init__(self, post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., thread: _Optional[_Union[_refs_pb2.ThreadRef, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ..., side: _Optional[bool] = ..., pinned_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., author: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., excerpt: _Optional[str] = ..., missing: _Optional[bool] = ..., active_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., unread: _Optional[int] = ...) -> None: ...

class Decision(_message.Message):
    __slots__ = ("post", "ask")
    POST_FIELD_NUMBER: _ClassVar[int]
    ASK_FIELD_NUMBER: _ClassVar[int]
    post: _refs_pb2.PostRef
    ask: _blocks_pb2.Ask
    def __init__(self, post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., ask: _Optional[_Union[_blocks_pb2.Ask, _Mapping]] = ...) -> None: ...

class Action(_message.Message):
    __slots__ = ("post", "action")
    POST_FIELD_NUMBER: _ClassVar[int]
    ACTION_FIELD_NUMBER: _ClassVar[int]
    post: _refs_pb2.PostRef
    action: int
    def __init__(self, post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., action: _Optional[int] = ...) -> None: ...

class Command(_message.Message):
    __slots__ = ("name", "usage", "summary", "args", "private", "extension", "verbs")
    class Arg(_message.Message):
        __slots__ = ("name", "hint", "omittable", "rest", "choices", "prefixes", "flag", "choices_by", "verbs")
        NAME_FIELD_NUMBER: _ClassVar[int]
        HINT_FIELD_NUMBER: _ClassVar[int]
        OMITTABLE_FIELD_NUMBER: _ClassVar[int]
        REST_FIELD_NUMBER: _ClassVar[int]
        CHOICES_FIELD_NUMBER: _ClassVar[int]
        PREFIXES_FIELD_NUMBER: _ClassVar[int]
        FLAG_FIELD_NUMBER: _ClassVar[int]
        CHOICES_BY_FIELD_NUMBER: _ClassVar[int]
        VERBS_FIELD_NUMBER: _ClassVar[int]
        name: str
        hint: str
        omittable: bool
        rest: bool
        choices: _containers.RepeatedScalarFieldContainer[str]
        prefixes: _containers.RepeatedScalarFieldContainer[str]
        flag: str
        choices_by: Command.ChoicesBy
        verbs: _containers.RepeatedScalarFieldContainer[str]
        def __init__(self, name: _Optional[str] = ..., hint: _Optional[str] = ..., omittable: _Optional[bool] = ..., rest: _Optional[bool] = ..., choices: _Optional[_Iterable[str]] = ..., prefixes: _Optional[_Iterable[str]] = ..., flag: _Optional[str] = ..., choices_by: _Optional[_Union[Command.ChoicesBy, _Mapping]] = ..., verbs: _Optional[_Iterable[str]] = ...) -> None: ...
    class ChoicesBy(_message.Message):
        __slots__ = ("arg", "values")
        class ValuesEntry(_message.Message):
            __slots__ = ("key", "value")
            KEY_FIELD_NUMBER: _ClassVar[int]
            VALUE_FIELD_NUMBER: _ClassVar[int]
            key: str
            value: Command.Choices
            def __init__(self, key: _Optional[str] = ..., value: _Optional[_Union[Command.Choices, _Mapping]] = ...) -> None: ...
        ARG_FIELD_NUMBER: _ClassVar[int]
        VALUES_FIELD_NUMBER: _ClassVar[int]
        arg: str
        values: _containers.MessageMap[str, Command.Choices]
        def __init__(self, arg: _Optional[str] = ..., values: _Optional[_Mapping[str, Command.Choices]] = ...) -> None: ...
    class Choices(_message.Message):
        __slots__ = ("values",)
        VALUES_FIELD_NUMBER: _ClassVar[int]
        values: _containers.RepeatedScalarFieldContainer[str]
        def __init__(self, values: _Optional[_Iterable[str]] = ...) -> None: ...
    class Verb(_message.Message):
        __slots__ = ("name", "summary", "form")
        NAME_FIELD_NUMBER: _ClassVar[int]
        SUMMARY_FIELD_NUMBER: _ClassVar[int]
        FORM_FIELD_NUMBER: _ClassVar[int]
        name: str
        summary: str
        form: str
        def __init__(self, name: _Optional[str] = ..., summary: _Optional[str] = ..., form: _Optional[str] = ...) -> None: ...
    NAME_FIELD_NUMBER: _ClassVar[int]
    USAGE_FIELD_NUMBER: _ClassVar[int]
    SUMMARY_FIELD_NUMBER: _ClassVar[int]
    ARGS_FIELD_NUMBER: _ClassVar[int]
    PRIVATE_FIELD_NUMBER: _ClassVar[int]
    EXTENSION_FIELD_NUMBER: _ClassVar[int]
    VERBS_FIELD_NUMBER: _ClassVar[int]
    name: str
    usage: str
    summary: str
    args: _containers.RepeatedCompositeFieldContainer[Command.Arg]
    private: bool
    extension: _refs_pb2.ExtensionRef
    verbs: _containers.RepeatedCompositeFieldContainer[Command.Verb]
    def __init__(self, name: _Optional[str] = ..., usage: _Optional[str] = ..., summary: _Optional[str] = ..., args: _Optional[_Iterable[_Union[Command.Arg, _Mapping]]] = ..., private: _Optional[bool] = ..., extension: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., verbs: _Optional[_Iterable[_Union[Command.Verb, _Mapping]]] = ...) -> None: ...

class Doc(_message.Message):
    __slots__ = ("name", "title", "source", "github_url", "page_url", "commit", "published_at")
    NAME_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    SOURCE_FIELD_NUMBER: _ClassVar[int]
    GITHUB_URL_FIELD_NUMBER: _ClassVar[int]
    PAGE_URL_FIELD_NUMBER: _ClassVar[int]
    COMMIT_FIELD_NUMBER: _ClassVar[int]
    PUBLISHED_AT_FIELD_NUMBER: _ClassVar[int]
    name: str
    title: str
    source: str
    github_url: str
    page_url: str
    commit: str
    published_at: _timestamp_pb2.Timestamp
    def __init__(self, name: _Optional[str] = ..., title: _Optional[str] = ..., source: _Optional[str] = ..., github_url: _Optional[str] = ..., page_url: _Optional[str] = ..., commit: _Optional[str] = ..., published_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...

class Relay(_message.Message):
    __slots__ = ("url", "quic_port")
    URL_FIELD_NUMBER: _ClassVar[int]
    QUIC_PORT_FIELD_NUMBER: _ClassVar[int]
    url: str
    quic_port: int
    def __init__(self, url: _Optional[str] = ..., quic_port: _Optional[int] = ...) -> None: ...
