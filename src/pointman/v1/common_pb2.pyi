from pointman.v1 import agents_pb2 as _agents_pb2
from pointman.v1 import approvals_pb2 as _approvals_pb2
from pointman.v1 import attention_pb2 as _attention_pb2
from pointman.v1 import calls_pb2 as _calls_pb2
from pointman.v1 import conversations_pb2 as _conversations_pb2
from pointman.v1 import extensions_pb2 as _extensions_pb2
from pointman.v1 import files_pb2 as _files_pb2
from pointman.v1 import jobs_pb2 as _jobs_pb2
from pointman.v1 import nodes_pb2 as _nodes_pb2
from pointman.v1 import panes_pb2 as _panes_pb2
from pointman.v1 import people_pb2 as _people_pb2
from pointman.v1 import projects_pb2 as _projects_pb2
from pointman.v1 import secrets_pb2 as _secrets_pb2
from pointman.v1 import terminals_pb2 as _terminals_pb2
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
    __slots__ = ("members", "channels", "threads", "posts", "files", "projects", "epics", "tasks", "workflows", "workflow_runs", "initiatives", "milestones", "sprints", "machines", "runs", "extensions", "panes", "calls", "jobs", "approvals", "need_records", "terminals", "secrets")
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
    INITIATIVES_FIELD_NUMBER: _ClassVar[int]
    MILESTONES_FIELD_NUMBER: _ClassVar[int]
    SPRINTS_FIELD_NUMBER: _ClassVar[int]
    MACHINES_FIELD_NUMBER: _ClassVar[int]
    RUNS_FIELD_NUMBER: _ClassVar[int]
    EXTENSIONS_FIELD_NUMBER: _ClassVar[int]
    PANES_FIELD_NUMBER: _ClassVar[int]
    CALLS_FIELD_NUMBER: _ClassVar[int]
    JOBS_FIELD_NUMBER: _ClassVar[int]
    APPROVALS_FIELD_NUMBER: _ClassVar[int]
    NEED_RECORDS_FIELD_NUMBER: _ClassVar[int]
    TERMINALS_FIELD_NUMBER: _ClassVar[int]
    SECRETS_FIELD_NUMBER: _ClassVar[int]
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
    initiatives: _containers.RepeatedCompositeFieldContainer[_projects_pb2.InitiativeSummary]
    milestones: _containers.RepeatedCompositeFieldContainer[_projects_pb2.MilestoneSummary]
    sprints: _containers.RepeatedCompositeFieldContainer[_projects_pb2.SprintSummary]
    machines: _containers.RepeatedCompositeFieldContainer[_nodes_pb2.MachineSummary]
    runs: _containers.RepeatedCompositeFieldContainer[_agents_pb2.RunSummary]
    extensions: _containers.RepeatedCompositeFieldContainer[_extensions_pb2.ExtensionSummary]
    panes: _containers.RepeatedCompositeFieldContainer[_panes_pb2.PaneSummary]
    calls: _containers.RepeatedCompositeFieldContainer[_calls_pb2.CallSummary]
    jobs: _containers.RepeatedCompositeFieldContainer[_jobs_pb2.JobSummary]
    approvals: _containers.RepeatedCompositeFieldContainer[_approvals_pb2.ApprovalSummary]
    need_records: _containers.RepeatedCompositeFieldContainer[_attention_pb2.NeedRecordSummary]
    terminals: _containers.RepeatedCompositeFieldContainer[_terminals_pb2.TerminalSummary]
    secrets: _containers.RepeatedCompositeFieldContainer[_secrets_pb2.SecretSummary]
    def __init__(self, members: _Optional[_Iterable[_Union[_people_pb2.MemberSummary, _Mapping]]] = ..., channels: _Optional[_Iterable[_Union[_conversations_pb2.ChannelSummary, _Mapping]]] = ..., threads: _Optional[_Iterable[_Union[_conversations_pb2.ThreadSummary, _Mapping]]] = ..., posts: _Optional[_Iterable[_Union[_conversations_pb2.PostSummary, _Mapping]]] = ..., files: _Optional[_Iterable[_Union[_files_pb2.FileSummary, _Mapping]]] = ..., projects: _Optional[_Iterable[_Union[_projects_pb2.ProjectSummary, _Mapping]]] = ..., epics: _Optional[_Iterable[_Union[_projects_pb2.EpicSummary, _Mapping]]] = ..., tasks: _Optional[_Iterable[_Union[_projects_pb2.TaskSummary, _Mapping]]] = ..., workflows: _Optional[_Iterable[_Union[_workflows_pb2.WorkflowSummary, _Mapping]]] = ..., workflow_runs: _Optional[_Iterable[_Union[_workflows_pb2.WorkflowRunSummary, _Mapping]]] = ..., initiatives: _Optional[_Iterable[_Union[_projects_pb2.InitiativeSummary, _Mapping]]] = ..., milestones: _Optional[_Iterable[_Union[_projects_pb2.MilestoneSummary, _Mapping]]] = ..., sprints: _Optional[_Iterable[_Union[_projects_pb2.SprintSummary, _Mapping]]] = ..., machines: _Optional[_Iterable[_Union[_nodes_pb2.MachineSummary, _Mapping]]] = ..., runs: _Optional[_Iterable[_Union[_agents_pb2.RunSummary, _Mapping]]] = ..., extensions: _Optional[_Iterable[_Union[_extensions_pb2.ExtensionSummary, _Mapping]]] = ..., panes: _Optional[_Iterable[_Union[_panes_pb2.PaneSummary, _Mapping]]] = ..., calls: _Optional[_Iterable[_Union[_calls_pb2.CallSummary, _Mapping]]] = ..., jobs: _Optional[_Iterable[_Union[_jobs_pb2.JobSummary, _Mapping]]] = ..., approvals: _Optional[_Iterable[_Union[_approvals_pb2.ApprovalSummary, _Mapping]]] = ..., need_records: _Optional[_Iterable[_Union[_attention_pb2.NeedRecordSummary, _Mapping]]] = ..., terminals: _Optional[_Iterable[_Union[_terminals_pb2.TerminalSummary, _Mapping]]] = ..., secrets: _Optional[_Iterable[_Union[_secrets_pb2.SecretSummary, _Mapping]]] = ...) -> None: ...
