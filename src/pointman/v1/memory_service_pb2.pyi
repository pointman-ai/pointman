from buf.validate import validate_pb2 as _validate_pb2
from pointman.v1 import common_pb2 as _common_pb2
from pointman.v1 import memory_pb2 as _memory_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class ListMemoriesRequest(_message.Message):
    __slots__ = ("workspace", "kind", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    kind: _memory_pb2.Memory.Kind
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., kind: _Optional[_Union[_memory_pb2.Memory.Kind, str]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListMemoriesResponse(_message.Message):
    __slots__ = ("memories", "linked", "page")
    MEMORIES_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    memories: _containers.RepeatedCompositeFieldContainer[_memory_pb2.Memory]
    linked: _common_pb2.Linked
    page: _common_pb2.PageInfo
    def __init__(self, memories: _Optional[_Iterable[_Union[_memory_pb2.Memory, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class CreateMemoryRequest(_message.Message):
    __slots__ = ("workspace", "text", "kind", "posts")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    POSTS_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    text: str
    kind: _memory_pb2.Memory.Kind
    posts: _containers.RepeatedCompositeFieldContainer[_refs_pb2.PostRef]
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., text: _Optional[str] = ..., kind: _Optional[_Union[_memory_pb2.Memory.Kind, str]] = ..., posts: _Optional[_Iterable[_Union[_refs_pb2.PostRef, _Mapping]]] = ...) -> None: ...

class CreateMemoryResponse(_message.Message):
    __slots__ = ("memory", "linked")
    MEMORY_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    memory: _memory_pb2.Memory
    linked: _common_pb2.Linked
    def __init__(self, memory: _Optional[_Union[_memory_pb2.Memory, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class UpdateMemoryRequest(_message.Message):
    __slots__ = ("workspace", "memory", "text", "kind", "posts_add", "posts_remove")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    MEMORY_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    POSTS_ADD_FIELD_NUMBER: _ClassVar[int]
    POSTS_REMOVE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    memory: _refs_pb2.MemoryRef
    text: str
    kind: _memory_pb2.Memory.Kind
    posts_add: _containers.RepeatedCompositeFieldContainer[_refs_pb2.PostRef]
    posts_remove: _containers.RepeatedCompositeFieldContainer[_refs_pb2.PostRef]
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., memory: _Optional[_Union[_refs_pb2.MemoryRef, _Mapping]] = ..., text: _Optional[str] = ..., kind: _Optional[_Union[_memory_pb2.Memory.Kind, str]] = ..., posts_add: _Optional[_Iterable[_Union[_refs_pb2.PostRef, _Mapping]]] = ..., posts_remove: _Optional[_Iterable[_Union[_refs_pb2.PostRef, _Mapping]]] = ...) -> None: ...

class UpdateMemoryResponse(_message.Message):
    __slots__ = ("memory", "linked")
    MEMORY_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    memory: _memory_pb2.Memory
    linked: _common_pb2.Linked
    def __init__(self, memory: _Optional[_Union[_memory_pb2.Memory, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class DeleteMemoryRequest(_message.Message):
    __slots__ = ("workspace", "memory")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    MEMORY_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    memory: _refs_pb2.MemoryRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., memory: _Optional[_Union[_refs_pb2.MemoryRef, _Mapping]] = ...) -> None: ...

class DeleteMemoryResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class RecallMemoriesRequest(_message.Message):
    __slots__ = ("workspace", "query", "scope", "limit")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    QUERY_FIELD_NUMBER: _ClassVar[int]
    SCOPE_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    query: str
    scope: _memory_pb2.RecallScope
    limit: int
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., query: _Optional[str] = ..., scope: _Optional[_Union[_memory_pb2.RecallScope, str]] = ..., limit: _Optional[int] = ...) -> None: ...

class RecallMemoriesResponse(_message.Message):
    __slots__ = ("notes", "hits", "unanswered", "linked")
    NOTES_FIELD_NUMBER: _ClassVar[int]
    HITS_FIELD_NUMBER: _ClassVar[int]
    UNANSWERED_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    notes: _containers.RepeatedCompositeFieldContainer[_memory_pb2.RecallNote]
    hits: _containers.RepeatedCompositeFieldContainer[_memory_pb2.RecallHit]
    unanswered: _containers.RepeatedScalarFieldContainer[str]
    linked: _common_pb2.Linked
    def __init__(self, notes: _Optional[_Iterable[_Union[_memory_pb2.RecallNote, _Mapping]]] = ..., hits: _Optional[_Iterable[_Union[_memory_pb2.RecallHit, _Mapping]]] = ..., unanswered: _Optional[_Iterable[str]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...
