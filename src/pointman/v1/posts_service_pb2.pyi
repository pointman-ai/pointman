from buf.validate import validate_pb2 as _validate_pb2
from pointman.v1 import blocks_pb2 as _blocks_pb2
from pointman.v1 import common_pb2 as _common_pb2
from pointman.v1 import conversations_pb2 as _conversations_pb2
from pointman.v1 import ids_pb2 as _ids_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import projects_pb2 as _projects_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class CreatePostRequest(_message.Message):
    __slots__ = ("workspace", "thread", "blocks", "reply_to", "task")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    BLOCKS_FIELD_NUMBER: _ClassVar[int]
    REPLY_TO_FIELD_NUMBER: _ClassVar[int]
    TASK_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    thread: _ids_pb2.ThreadId
    blocks: _containers.RepeatedCompositeFieldContainer[_blocks_pb2.Block]
    reply_to: _ids_pb2.PostId
    task: _projects_pb2.TaskRef
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., thread: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ..., blocks: _Optional[_Iterable[_Union[_blocks_pb2.Block, _Mapping]]] = ..., reply_to: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ..., task: _Optional[_Union[_projects_pb2.TaskRef, _Mapping]] = ...) -> None: ...

class ListPostsRequest(_message.Message):
    __slots__ = ("workspace", "thread", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    thread: _ids_pb2.ThreadId
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., thread: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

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
