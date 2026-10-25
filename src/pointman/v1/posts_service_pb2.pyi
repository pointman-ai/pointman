import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.protobuf import duration_pb2 as _duration_pb2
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

class CreatePostRequest(_message.Message):
    __slots__ = ("workspace", "thread", "blocks", "reply_to", "task", "side_of", "side", "also_in_thread", "request_id", "needs", "expect", "waiting_on", "about", "as_extension")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    BLOCKS_FIELD_NUMBER: _ClassVar[int]
    REPLY_TO_FIELD_NUMBER: _ClassVar[int]
    TASK_FIELD_NUMBER: _ClassVar[int]
    SIDE_OF_FIELD_NUMBER: _ClassVar[int]
    SIDE_FIELD_NUMBER: _ClassVar[int]
    ALSO_IN_THREAD_FIELD_NUMBER: _ClassVar[int]
    REQUEST_ID_FIELD_NUMBER: _ClassVar[int]
    NEEDS_FIELD_NUMBER: _ClassVar[int]
    EXPECT_FIELD_NUMBER: _ClassVar[int]
    WAITING_ON_FIELD_NUMBER: _ClassVar[int]
    ABOUT_FIELD_NUMBER: _ClassVar[int]
    AS_EXTENSION_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    thread: _ids_pb2.ThreadId
    blocks: _containers.RepeatedCompositeFieldContainer[_blocks_pb2.Block]
    reply_to: _ids_pb2.PostId
    task: _projects_pb2.TaskRef
    side_of: _ids_pb2.PostId
    side: bool
    also_in_thread: bool
    request_id: str
    needs: _containers.RepeatedCompositeFieldContainer[_people_pb2.MemberRef]
    expect: _duration_pb2.Duration
    waiting_on: _containers.RepeatedCompositeFieldContainer[_people_pb2.MemberRef]
    about: _containers.RepeatedCompositeFieldContainer[PostAbout]
    as_extension: _ids_pb2.ExtensionId
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., thread: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ..., blocks: _Optional[_Iterable[_Union[_blocks_pb2.Block, _Mapping]]] = ..., reply_to: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ..., task: _Optional[_Union[_projects_pb2.TaskRef, _Mapping]] = ..., side_of: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ..., side: _Optional[bool] = ..., also_in_thread: _Optional[bool] = ..., request_id: _Optional[str] = ..., needs: _Optional[_Iterable[_Union[_people_pb2.MemberRef, _Mapping]]] = ..., expect: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ..., waiting_on: _Optional[_Iterable[_Union[_people_pb2.MemberRef, _Mapping]]] = ..., about: _Optional[_Iterable[_Union[PostAbout, _Mapping]]] = ..., as_extension: _Optional[_Union[_ids_pb2.ExtensionId, _Mapping]] = ...) -> None: ...

class PostAbout(_message.Message):
    __slots__ = ("task", "url")
    TASK_FIELD_NUMBER: _ClassVar[int]
    URL_FIELD_NUMBER: _ClassVar[int]
    task: _projects_pb2.TaskRef
    url: str
    def __init__(self, task: _Optional[_Union[_projects_pb2.TaskRef, _Mapping]] = ..., url: _Optional[str] = ...) -> None: ...

class ListPostsRequest(_message.Message):
    __slots__ = ("workspace", "thread", "task", "page", "order", "side_of", "elsewhere")
    class Order(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        ORDER_UNSPECIFIED: _ClassVar[ListPostsRequest.Order]
        ORDER_OLDEST: _ClassVar[ListPostsRequest.Order]
        ORDER_NEWEST: _ClassVar[ListPostsRequest.Order]
    ORDER_UNSPECIFIED: ListPostsRequest.Order
    ORDER_OLDEST: ListPostsRequest.Order
    ORDER_NEWEST: ListPostsRequest.Order
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    TASK_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    ORDER_FIELD_NUMBER: _ClassVar[int]
    SIDE_OF_FIELD_NUMBER: _ClassVar[int]
    ELSEWHERE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    thread: _ids_pb2.ThreadId
    task: _projects_pb2.TaskRef
    page: _common_pb2.PageRequest
    order: ListPostsRequest.Order
    side_of: _ids_pb2.PostId
    elsewhere: bool
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., thread: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ..., task: _Optional[_Union[_projects_pb2.TaskRef, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ..., order: _Optional[_Union[ListPostsRequest.Order, str]] = ..., side_of: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ..., elsewhere: _Optional[bool] = ...) -> None: ...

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
    __slots__ = ("workspace", "post", "blocks")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    BLOCKS_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    post: _ids_pb2.PostId
    blocks: _containers.RepeatedCompositeFieldContainer[_blocks_pb2.Block]
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., post: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ..., blocks: _Optional[_Iterable[_Union[_blocks_pb2.Block, _Mapping]]] = ...) -> None: ...

class SearchPostsRequest(_message.Message):
    __slots__ = ("workspace", "query", "limit")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    QUERY_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    query: str
    limit: int
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., query: _Optional[str] = ..., limit: _Optional[int] = ...) -> None: ...

class SearchPostsResponse(_message.Message):
    __slots__ = ("posts", "activity", "threads", "files", "items", "linked")
    POSTS_FIELD_NUMBER: _ClassVar[int]
    ACTIVITY_FIELD_NUMBER: _ClassVar[int]
    THREADS_FIELD_NUMBER: _ClassVar[int]
    FILES_FIELD_NUMBER: _ClassVar[int]
    ITEMS_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    posts: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.Post]
    activity: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.PostActivity]
    threads: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.Thread]
    files: _containers.RepeatedCompositeFieldContainer[_ids_pb2.FileId]
    items: _containers.RepeatedCompositeFieldContainer[_projects_pb2.ItemRef]
    linked: _common_pb2.Linked
    def __init__(self, posts: _Optional[_Iterable[_Union[_conversations_pb2.Post, _Mapping]]] = ..., activity: _Optional[_Iterable[_Union[_conversations_pb2.PostActivity, _Mapping]]] = ..., threads: _Optional[_Iterable[_Union[_conversations_pb2.Thread, _Mapping]]] = ..., files: _Optional[_Iterable[_Union[_ids_pb2.FileId, _Mapping]]] = ..., items: _Optional[_Iterable[_Union[_projects_pb2.ItemRef, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class PinPostRequest(_message.Message):
    __slots__ = ("workspace", "post", "side")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    SIDE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    post: _ids_pb2.PostId
    side: bool
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., post: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ..., side: _Optional[bool] = ...) -> None: ...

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
    workspace: _ids_pb2.WorkspaceId
    post: _ids_pb2.PostId
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., post: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ...) -> None: ...

class UnpinPostResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class ListPostPinsRequest(_message.Message):
    __slots__ = ("workspace", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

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
    workspace: _ids_pb2.WorkspaceId
    post: _ids_pb2.PostId
    emoji: str
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., post: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ..., emoji: _Optional[str] = ...) -> None: ...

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
    workspace: _ids_pb2.WorkspaceId
    post: _ids_pb2.PostId
    emoji: str
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., post: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ..., emoji: _Optional[str] = ...) -> None: ...

class DeleteReactionResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class AnswerDecisionRequest(_message.Message):
    __slots__ = ("workspace", "decision", "choice", "text")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    DECISION_FIELD_NUMBER: _ClassVar[int]
    CHOICE_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    decision: _ids_pb2.PostId
    choice: int
    text: str
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., decision: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ..., choice: _Optional[int] = ..., text: _Optional[str] = ...) -> None: ...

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
    workspace: _ids_pb2.WorkspaceId
    decision: _ids_pb2.PostId
    choice: int
    text: str
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., decision: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ..., choice: _Optional[int] = ..., text: _Optional[str] = ...) -> None: ...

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
    workspace: _ids_pb2.WorkspaceId
    post: _ids_pb2.PostId
    action: int
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., post: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ..., action: _Optional[int] = ...) -> None: ...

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
    workspace: _ids_pb2.WorkspaceId
    post: _ids_pb2.PostId
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., post: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ...) -> None: ...

class DeletePostRequest(_message.Message):
    __slots__ = ("workspace", "post")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    post: _ids_pb2.PostId
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., post: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ...) -> None: ...

class DeletePostResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class CreateBlockRequest(_message.Message):
    __slots__ = ("workspace", "post", "after", "block")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    AFTER_FIELD_NUMBER: _ClassVar[int]
    BLOCK_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    post: _ids_pb2.PostId
    after: _ids_pb2.BlockId
    block: _blocks_pb2.Block
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., post: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ..., after: _Optional[_Union[_ids_pb2.BlockId, _Mapping]] = ..., block: _Optional[_Union[_blocks_pb2.Block, _Mapping]] = ...) -> None: ...

class UpdateBlockRequest(_message.Message):
    __slots__ = ("workspace", "post", "block")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    BLOCK_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    post: _ids_pb2.PostId
    block: _blocks_pb2.Block
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., post: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ..., block: _Optional[_Union[_blocks_pb2.Block, _Mapping]] = ...) -> None: ...

class DeleteBlockRequest(_message.Message):
    __slots__ = ("workspace", "post", "block")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    BLOCK_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    post: _ids_pb2.PostId
    block: _ids_pb2.BlockId
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., post: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ..., block: _Optional[_Union[_ids_pb2.BlockId, _Mapping]] = ...) -> None: ...

class MoveBlockRequest(_message.Message):
    __slots__ = ("workspace", "post", "block", "after")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    BLOCK_FIELD_NUMBER: _ClassVar[int]
    AFTER_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    post: _ids_pb2.PostId
    block: _ids_pb2.BlockId
    after: _ids_pb2.BlockId
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., post: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ..., block: _Optional[_Union[_ids_pb2.BlockId, _Mapping]] = ..., after: _Optional[_Union[_ids_pb2.BlockId, _Mapping]] = ...) -> None: ...

class CreatePostResponse(_message.Message):
    __slots__ = ("post", "linked")
    POST_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    post: _conversations_pb2.Post
    linked: _common_pb2.Linked
    def __init__(self, post: _Optional[_Union[_conversations_pb2.Post, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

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
