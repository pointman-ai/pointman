import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.protobuf import duration_pb2 as _duration_pb2
from pointman.v1 import blocks_pb2 as _blocks_pb2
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

class CreatePostRequest(_message.Message):
    __slots__ = ("workspace", "channel", "in_thread", "blocks", "reply_to", "task", "request_id", "needs", "expect", "waiting_on", "tasks", "as_extension", "links", "also_in_channel")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    IN_THREAD_FIELD_NUMBER: _ClassVar[int]
    BLOCKS_FIELD_NUMBER: _ClassVar[int]
    REPLY_TO_FIELD_NUMBER: _ClassVar[int]
    TASK_FIELD_NUMBER: _ClassVar[int]
    REQUEST_ID_FIELD_NUMBER: _ClassVar[int]
    NEEDS_FIELD_NUMBER: _ClassVar[int]
    EXPECT_FIELD_NUMBER: _ClassVar[int]
    WAITING_ON_FIELD_NUMBER: _ClassVar[int]
    TASKS_FIELD_NUMBER: _ClassVar[int]
    AS_EXTENSION_FIELD_NUMBER: _ClassVar[int]
    LINKS_FIELD_NUMBER: _ClassVar[int]
    ALSO_IN_CHANNEL_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    channel: _refs_pb2.ChannelRef
    in_thread: _refs_pb2.PostRef
    blocks: _containers.RepeatedCompositeFieldContainer[_blocks_pb2.Block]
    reply_to: _refs_pb2.PostRef
    task: _refs_pb2.TaskRef
    request_id: str
    needs: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
    expect: _duration_pb2.Duration
    waiting_on: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
    tasks: _containers.RepeatedCompositeFieldContainer[_refs_pb2.TaskRef]
    as_extension: _refs_pb2.ExtensionRef
    links: _containers.RepeatedScalarFieldContainer[str]
    also_in_channel: bool
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ..., in_thread: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., blocks: _Optional[_Iterable[_Union[_blocks_pb2.Block, _Mapping]]] = ..., reply_to: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., task: _Optional[_Union[_refs_pb2.TaskRef, _Mapping]] = ..., request_id: _Optional[str] = ..., needs: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ..., expect: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ..., waiting_on: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ..., tasks: _Optional[_Iterable[_Union[_refs_pb2.TaskRef, _Mapping]]] = ..., as_extension: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., links: _Optional[_Iterable[str]] = ..., also_in_channel: _Optional[bool] = ...) -> None: ...

class ListPostsRequest(_message.Message):
    __slots__ = ("workspace", "channel", "in_thread", "task", "page", "order", "elsewhere")
    class Order(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        ORDER_UNSPECIFIED: _ClassVar[ListPostsRequest.Order]
        ORDER_OLDEST: _ClassVar[ListPostsRequest.Order]
        ORDER_NEWEST: _ClassVar[ListPostsRequest.Order]
    ORDER_UNSPECIFIED: ListPostsRequest.Order
    ORDER_OLDEST: ListPostsRequest.Order
    ORDER_NEWEST: ListPostsRequest.Order
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    IN_THREAD_FIELD_NUMBER: _ClassVar[int]
    TASK_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    ORDER_FIELD_NUMBER: _ClassVar[int]
    ELSEWHERE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    channel: _refs_pb2.ChannelRef
    in_thread: _refs_pb2.PostRef
    task: _refs_pb2.TaskRef
    page: _common_pb2.PageRequest
    order: ListPostsRequest.Order
    elsewhere: bool
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ..., in_thread: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., task: _Optional[_Union[_refs_pb2.TaskRef, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ..., order: _Optional[_Union[ListPostsRequest.Order, str]] = ..., elsewhere: _Optional[bool] = ...) -> None: ...

class ListPostsResponse(_message.Message):
    __slots__ = ("posts", "activity", "linked", "page")
    POSTS_FIELD_NUMBER: _ClassVar[int]
    ACTIVITY_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    posts: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.Post]
    activity: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.PostActivity]
    linked: _common_pb2.Linked
    page: _common_pb2.PageInfo
    def __init__(self, posts: _Optional[_Iterable[_Union[_conversations_pb2.Post, _Mapping]]] = ..., activity: _Optional[_Iterable[_Union[_conversations_pb2.PostActivity, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class UpdatePostRequest(_message.Message):
    __slots__ = ("workspace", "post", "blocks", "as_extension", "links")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    BLOCKS_FIELD_NUMBER: _ClassVar[int]
    AS_EXTENSION_FIELD_NUMBER: _ClassVar[int]
    LINKS_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    post: _refs_pb2.PostRef
    blocks: _containers.RepeatedCompositeFieldContainer[_blocks_pb2.Block]
    as_extension: _refs_pb2.ExtensionRef
    links: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., blocks: _Optional[_Iterable[_Union[_blocks_pb2.Block, _Mapping]]] = ..., as_extension: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., links: _Optional[_Iterable[str]] = ...) -> None: ...

class SearchPostsRequest(_message.Message):
    __slots__ = ("workspace", "query", "limit", "channel")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    QUERY_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    query: str
    limit: int
    channel: _refs_pb2.ChannelRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., query: _Optional[str] = ..., limit: _Optional[int] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ...) -> None: ...

class SearchPostsResponse(_message.Message):
    __slots__ = ("posts", "activity", "channels", "files", "items", "linked")
    POSTS_FIELD_NUMBER: _ClassVar[int]
    ACTIVITY_FIELD_NUMBER: _ClassVar[int]
    CHANNELS_FIELD_NUMBER: _ClassVar[int]
    FILES_FIELD_NUMBER: _ClassVar[int]
    ITEMS_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    posts: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.Post]
    activity: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.PostActivity]
    channels: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.Channel]
    files: _containers.RepeatedCompositeFieldContainer[_refs_pb2.FileRef]
    items: _containers.RepeatedCompositeFieldContainer[_refs_pb2.ItemRef]
    linked: _common_pb2.Linked
    def __init__(self, posts: _Optional[_Iterable[_Union[_conversations_pb2.Post, _Mapping]]] = ..., activity: _Optional[_Iterable[_Union[_conversations_pb2.PostActivity, _Mapping]]] = ..., channels: _Optional[_Iterable[_Union[_conversations_pb2.Channel, _Mapping]]] = ..., files: _Optional[_Iterable[_Union[_refs_pb2.FileRef, _Mapping]]] = ..., items: _Optional[_Iterable[_Union[_refs_pb2.ItemRef, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class PinPostRequest(_message.Message):
    __slots__ = ("workspace", "post", "with_thread")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    WITH_THREAD_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    post: _refs_pb2.PostRef
    with_thread: bool
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., with_thread: _Optional[bool] = ...) -> None: ...

class PinPostResponse(_message.Message):
    __slots__ = ("pin", "linked")
    PIN_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    pin: _conversations_pb2.PostPin
    linked: _common_pb2.Linked
    def __init__(self, pin: _Optional[_Union[_conversations_pb2.PostPin, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class UnpinPostRequest(_message.Message):
    __slots__ = ("workspace", "post")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    post: _refs_pb2.PostRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ...) -> None: ...

class UnpinPostResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class LinkPostRequest(_message.Message):
    __slots__ = ("workspace", "post", "task", "own")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    TASK_FIELD_NUMBER: _ClassVar[int]
    OWN_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    post: _refs_pb2.PostRef
    task: _refs_pb2.TaskRef
    own: bool
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., task: _Optional[_Union[_refs_pb2.TaskRef, _Mapping]] = ..., own: _Optional[bool] = ...) -> None: ...

class LinkPostResponse(_message.Message):
    __slots__ = ("post", "linked")
    POST_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    post: _conversations_pb2.Post
    linked: _common_pb2.Linked
    def __init__(self, post: _Optional[_Union[_conversations_pb2.Post, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class UnlinkPostRequest(_message.Message):
    __slots__ = ("workspace", "post", "task")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    TASK_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    post: _refs_pb2.PostRef
    task: _refs_pb2.TaskRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., task: _Optional[_Union[_refs_pb2.TaskRef, _Mapping]] = ...) -> None: ...

class UnlinkPostResponse(_message.Message):
    __slots__ = ("post", "linked")
    POST_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    post: _conversations_pb2.Post
    linked: _common_pb2.Linked
    def __init__(self, post: _Optional[_Union[_conversations_pb2.Post, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class SuggestTasksRequest(_message.Message):
    __slots__ = ("workspace", "post", "limit")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    post: _refs_pb2.PostRef
    limit: int
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., limit: _Optional[int] = ...) -> None: ...

class SuggestTasksResponse(_message.Message):
    __slots__ = ("suggestions", "linked")
    SUGGESTIONS_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    suggestions: _containers.RepeatedCompositeFieldContainer[TaskSuggestion]
    linked: _common_pb2.Linked
    def __init__(self, suggestions: _Optional[_Iterable[_Union[TaskSuggestion, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class TaskSuggestion(_message.Message):
    __slots__ = ("task", "score", "why")
    TASK_FIELD_NUMBER: _ClassVar[int]
    SCORE_FIELD_NUMBER: _ClassVar[int]
    WHY_FIELD_NUMBER: _ClassVar[int]
    task: _refs_pb2.TaskRef
    score: float
    why: str
    def __init__(self, task: _Optional[_Union[_refs_pb2.TaskRef, _Mapping]] = ..., score: _Optional[float] = ..., why: _Optional[str] = ...) -> None: ...

class ListPostPinsRequest(_message.Message):
    __slots__ = ("workspace", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListPostPinsResponse(_message.Message):
    __slots__ = ("post_pins", "linked", "page")
    POST_PINS_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    post_pins: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.PostPin]
    linked: _common_pb2.Linked
    page: _common_pb2.PageInfo
    def __init__(self, post_pins: _Optional[_Iterable[_Union[_conversations_pb2.PostPin, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class CreateReactionRequest(_message.Message):
    __slots__ = ("workspace", "post", "emoji")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    EMOJI_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    post: _refs_pb2.PostRef
    emoji: str
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., emoji: _Optional[str] = ...) -> None: ...

class CreateReactionResponse(_message.Message):
    __slots__ = ("reaction", "linked")
    REACTION_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    reaction: _conversations_pb2.Reaction
    linked: _common_pb2.Linked
    def __init__(self, reaction: _Optional[_Union[_conversations_pb2.Reaction, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class DeleteReactionRequest(_message.Message):
    __slots__ = ("workspace", "post", "emoji")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    EMOJI_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    post: _refs_pb2.PostRef
    emoji: str
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., emoji: _Optional[str] = ...) -> None: ...

class DeleteReactionResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class AnswerDecisionRequest(_message.Message):
    __slots__ = ("workspace", "decision", "choice", "text")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    DECISION_FIELD_NUMBER: _ClassVar[int]
    CHOICE_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    decision: _refs_pb2.PostRef
    choice: int
    text: str
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., decision: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., choice: _Optional[int] = ..., text: _Optional[str] = ...) -> None: ...

class AnswerDecisionResponse(_message.Message):
    __slots__ = ("reply", "ask", "linked")
    REPLY_FIELD_NUMBER: _ClassVar[int]
    ASK_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    reply: _conversations_pb2.Post
    ask: _blocks_pb2.Ask
    linked: _common_pb2.Linked
    def __init__(self, reply: _Optional[_Union[_conversations_pb2.Post, _Mapping]] = ..., ask: _Optional[_Union[_blocks_pb2.Ask, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class SettleDecisionRequest(_message.Message):
    __slots__ = ("workspace", "decision", "choice", "text")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    DECISION_FIELD_NUMBER: _ClassVar[int]
    CHOICE_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    decision: _refs_pb2.PostRef
    choice: int
    text: str
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., decision: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., choice: _Optional[int] = ..., text: _Optional[str] = ...) -> None: ...

class SettleDecisionResponse(_message.Message):
    __slots__ = ("ask", "linked")
    ASK_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    ask: _blocks_pb2.Ask
    linked: _common_pb2.Linked
    def __init__(self, ask: _Optional[_Union[_blocks_pb2.Ask, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class TapActionRequest(_message.Message):
    __slots__ = ("workspace", "post", "action")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    ACTION_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    post: _refs_pb2.PostRef
    action: int
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., action: _Optional[int] = ...) -> None: ...

class TapActionResponse(_message.Message):
    __slots__ = ("post", "linked")
    POST_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    post: _conversations_pb2.Post
    linked: _common_pb2.Linked
    def __init__(self, post: _Optional[_Union[_conversations_pb2.Post, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class GetPostRequest(_message.Message):
    __slots__ = ("workspace", "post")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    post: _refs_pb2.PostRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ...) -> None: ...

class DeletePostRequest(_message.Message):
    __slots__ = ("workspace", "post")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    post: _refs_pb2.PostRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ...) -> None: ...

class DeletePostResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class CreateBlockRequest(_message.Message):
    __slots__ = ("workspace", "post", "after", "block")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    AFTER_FIELD_NUMBER: _ClassVar[int]
    BLOCK_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    post: _refs_pb2.PostRef
    after: _refs_pb2.BlockRef
    block: _blocks_pb2.Block
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., after: _Optional[_Union[_refs_pb2.BlockRef, _Mapping]] = ..., block: _Optional[_Union[_blocks_pb2.Block, _Mapping]] = ...) -> None: ...

class UpdateBlockRequest(_message.Message):
    __slots__ = ("workspace", "post", "block")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    BLOCK_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    post: _refs_pb2.PostRef
    block: _blocks_pb2.Block
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., block: _Optional[_Union[_blocks_pb2.Block, _Mapping]] = ...) -> None: ...

class DeleteBlockRequest(_message.Message):
    __slots__ = ("workspace", "post", "block")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    BLOCK_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    post: _refs_pb2.PostRef
    block: _refs_pb2.BlockRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., block: _Optional[_Union[_refs_pb2.BlockRef, _Mapping]] = ...) -> None: ...

class MoveBlockRequest(_message.Message):
    __slots__ = ("workspace", "post", "block", "after")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    BLOCK_FIELD_NUMBER: _ClassVar[int]
    AFTER_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    post: _refs_pb2.PostRef
    block: _refs_pb2.BlockRef
    after: _refs_pb2.BlockRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., block: _Optional[_Union[_refs_pb2.BlockRef, _Mapping]] = ..., after: _Optional[_Union[_refs_pb2.BlockRef, _Mapping]] = ...) -> None: ...

class CreatePostResponse(_message.Message):
    __slots__ = ("post", "linked", "refused")
    POST_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    REFUSED_FIELD_NUMBER: _ClassVar[int]
    post: _conversations_pb2.Post
    linked: _common_pb2.Linked
    refused: str
    def __init__(self, post: _Optional[_Union[_conversations_pb2.Post, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., refused: _Optional[str] = ...) -> None: ...

class GetPostResponse(_message.Message):
    __slots__ = ("post", "linked", "activity")
    POST_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    ACTIVITY_FIELD_NUMBER: _ClassVar[int]
    post: _conversations_pb2.Post
    linked: _common_pb2.Linked
    activity: _conversations_pb2.PostActivity
    def __init__(self, post: _Optional[_Union[_conversations_pb2.Post, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., activity: _Optional[_Union[_conversations_pb2.PostActivity, _Mapping]] = ...) -> None: ...

class UpdatePostResponse(_message.Message):
    __slots__ = ("post", "linked")
    POST_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    post: _conversations_pb2.Post
    linked: _common_pb2.Linked
    def __init__(self, post: _Optional[_Union[_conversations_pb2.Post, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class CreateBlockResponse(_message.Message):
    __slots__ = ("post", "linked")
    POST_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    post: _conversations_pb2.Post
    linked: _common_pb2.Linked
    def __init__(self, post: _Optional[_Union[_conversations_pb2.Post, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class UpdateBlockResponse(_message.Message):
    __slots__ = ("post", "linked")
    POST_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    post: _conversations_pb2.Post
    linked: _common_pb2.Linked
    def __init__(self, post: _Optional[_Union[_conversations_pb2.Post, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class DeleteBlockResponse(_message.Message):
    __slots__ = ("post", "linked")
    POST_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    post: _conversations_pb2.Post
    linked: _common_pb2.Linked
    def __init__(self, post: _Optional[_Union[_conversations_pb2.Post, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class MoveBlockResponse(_message.Message):
    __slots__ = ("post", "linked")
    POST_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    post: _conversations_pb2.Post
    linked: _common_pb2.Linked
    def __init__(self, post: _Optional[_Union[_conversations_pb2.Post, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...
