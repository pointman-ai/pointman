from pointman.v1 import conversations_pb2 as _conversations_pb2
from pointman.v1 import files_pb2 as _files_pb2
from pointman.v1 import people_pb2 as _people_pb2
from pointman.v1 import projects_pb2 as _projects_pb2
from pointman.v1 import workflows_pb2 as _workflows_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class Error(_message.Message):
    __slots__ = ("code", "message", "field", "more")
    class Code(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        CODE_UNSPECIFIED: _ClassVar[Error.Code]
        CODE_INVALID: _ClassVar[Error.Code]
        CODE_UNAUTHENTICATED: _ClassVar[Error.Code]
        CODE_FORBIDDEN: _ClassVar[Error.Code]
        CODE_NOT_FOUND: _ClassVar[Error.Code]
        CODE_CONFLICT: _ClassVar[Error.Code]
        CODE_PENDING_APPROVAL: _ClassVar[Error.Code]
        CODE_TOO_LARGE: _ClassVar[Error.Code]
        CODE_RATE_LIMITED: _ClassVar[Error.Code]
        CODE_NOT_CONNECTED: _ClassVar[Error.Code]
        CODE_UPSTREAM: _ClassVar[Error.Code]
        CODE_TIMEOUT: _ClassVar[Error.Code]
    CODE_UNSPECIFIED: Error.Code
    CODE_INVALID: Error.Code
    CODE_UNAUTHENTICATED: Error.Code
    CODE_FORBIDDEN: Error.Code
    CODE_NOT_FOUND: Error.Code
    CODE_CONFLICT: Error.Code
    CODE_PENDING_APPROVAL: Error.Code
    CODE_TOO_LARGE: Error.Code
    CODE_RATE_LIMITED: Error.Code
    CODE_NOT_CONNECTED: Error.Code
    CODE_UPSTREAM: Error.Code
    CODE_TIMEOUT: Error.Code
    class MoreEntry(_message.Message):
        __slots__ = ("key", "value")
        KEY_FIELD_NUMBER: _ClassVar[int]
        VALUE_FIELD_NUMBER: _ClassVar[int]
        key: str
        value: str
        def __init__(self, key: _Optional[str] = ..., value: _Optional[str] = ...) -> None: ...
    CODE_FIELD_NUMBER: _ClassVar[int]
    MESSAGE_FIELD_NUMBER: _ClassVar[int]
    FIELD_FIELD_NUMBER: _ClassVar[int]
    MORE_FIELD_NUMBER: _ClassVar[int]
    code: Error.Code
    message: str
    field: str
    more: _containers.ScalarMap[str, str]
    def __init__(self, code: _Optional[_Union[Error.Code, str]] = ..., message: _Optional[str] = ..., field: _Optional[str] = ..., more: _Optional[_Mapping[str, str]] = ...) -> None: ...

class PageRequest(_message.Message):
    __slots__ = ("after", "limit")
    AFTER_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    after: str
    limit: int
    def __init__(self, after: _Optional[str] = ..., limit: _Optional[int] = ...) -> None: ...

class PageInfo(_message.Message):
    __slots__ = ("next",)
    NEXT_FIELD_NUMBER: _ClassVar[int]
    next: str
    def __init__(self, next: _Optional[str] = ...) -> None: ...

class Linked(_message.Message):
    __slots__ = ("members", "channels", "threads", "posts", "files", "projects", "epics", "tasks", "workflows", "workflow_runs")
    MEMBERS_FIELD_NUMBER: _ClassVar[int]
    CHANNELS_FIELD_NUMBER: _ClassVar[int]
    THREADS_FIELD_NUMBER: _ClassVar[int]
    POSTS_FIELD_NUMBER: _ClassVar[int]
    FILES_FIELD_NUMBER: _ClassVar[int]
    PROJECTS_FIELD_NUMBER: _ClassVar[int]
    EPICS_FIELD_NUMBER: _ClassVar[int]
    TASKS_FIELD_NUMBER: _ClassVar[int]
    WORKFLOWS_FIELD_NUMBER: _ClassVar[int]
    WORKFLOW_RUNS_FIELD_NUMBER: _ClassVar[int]
    members: _containers.RepeatedCompositeFieldContainer[_people_pb2.MemberSummary]
    channels: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.ChannelSummary]
    threads: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.ThreadSummary]
    posts: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.PostSummary]
    files: _containers.RepeatedCompositeFieldContainer[_files_pb2.FileSummary]
    projects: _containers.RepeatedCompositeFieldContainer[_projects_pb2.ProjectSummary]
    epics: _containers.RepeatedCompositeFieldContainer[_projects_pb2.EpicSummary]
    tasks: _containers.RepeatedCompositeFieldContainer[_projects_pb2.TaskSummary]
    workflows: _containers.RepeatedCompositeFieldContainer[_workflows_pb2.WorkflowSummary]
    workflow_runs: _containers.RepeatedCompositeFieldContainer[_workflows_pb2.WorkflowRunSummary]
    def __init__(self, members: _Optional[_Iterable[_Union[_people_pb2.MemberSummary, _Mapping]]] = ..., channels: _Optional[_Iterable[_Union[_conversations_pb2.ChannelSummary, _Mapping]]] = ..., threads: _Optional[_Iterable[_Union[_conversations_pb2.ThreadSummary, _Mapping]]] = ..., posts: _Optional[_Iterable[_Union[_conversations_pb2.PostSummary, _Mapping]]] = ..., files: _Optional[_Iterable[_Union[_files_pb2.FileSummary, _Mapping]]] = ..., projects: _Optional[_Iterable[_Union[_projects_pb2.ProjectSummary, _Mapping]]] = ..., epics: _Optional[_Iterable[_Union[_projects_pb2.EpicSummary, _Mapping]]] = ..., tasks: _Optional[_Iterable[_Union[_projects_pb2.TaskSummary, _Mapping]]] = ..., workflows: _Optional[_Iterable[_Union[_workflows_pb2.WorkflowSummary, _Mapping]]] = ..., workflow_runs: _Optional[_Iterable[_Union[_workflows_pb2.WorkflowRunSummary, _Mapping]]] = ...) -> None: ...
