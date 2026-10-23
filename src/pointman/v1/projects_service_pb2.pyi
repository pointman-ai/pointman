from buf.validate import validate_pb2 as _validate_pb2
from google.protobuf import field_mask_pb2 as _field_mask_pb2
from pointman.v1 import common_pb2 as _common_pb2
from pointman.v1 import ids_pb2 as _ids_pb2
from pointman.v1 import people_pb2 as _people_pb2
from pointman.v1 import projects_pb2 as _projects_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class ListProjectsRequest(_message.Message):
    __slots__ = ("workspace", "archived")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    ARCHIVED_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    archived: bool
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., archived: _Optional[bool] = ...) -> None: ...

class ListProjectsResponse(_message.Message):
    __slots__ = ("projects",)
    PROJECTS_FIELD_NUMBER: _ClassVar[int]
    projects: _containers.RepeatedCompositeFieldContainer[_projects_pb2.Project]
    def __init__(self, projects: _Optional[_Iterable[_Union[_projects_pb2.Project, _Mapping]]] = ...) -> None: ...

class GetProjectRequest(_message.Message):
    __slots__ = ("workspace", "project")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    project: _projects_pb2.ProjectRef
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., project: _Optional[_Union[_projects_pb2.ProjectRef, _Mapping]] = ...) -> None: ...

class ListTasksRequest(_message.Message):
    __slots__ = ("workspace", "query", "project", "member", "category", "closed", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    QUERY_FIELD_NUMBER: _ClassVar[int]
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    MEMBER_FIELD_NUMBER: _ClassVar[int]
    CATEGORY_FIELD_NUMBER: _ClassVar[int]
    CLOSED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    query: str
    project: _projects_pb2.ProjectRef
    member: _people_pb2.MemberRef
    category: _projects_pb2.Category
    closed: bool
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., query: _Optional[str] = ..., project: _Optional[_Union[_projects_pb2.ProjectRef, _Mapping]] = ..., member: _Optional[_Union[_people_pb2.MemberRef, _Mapping]] = ..., category: _Optional[_Union[_projects_pb2.Category, str]] = ..., closed: _Optional[bool] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListTasksResponse(_message.Message):
    __slots__ = ("tasks", "page")
    TASKS_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    tasks: _containers.RepeatedCompositeFieldContainer[_projects_pb2.TaskSummary]
    page: _common_pb2.PageInfo
    def __init__(self, tasks: _Optional[_Iterable[_Union[_projects_pb2.TaskSummary, _Mapping]]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class GetTaskRequest(_message.Message):
    __slots__ = ("workspace", "task")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    TASK_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    task: _projects_pb2.TaskRef
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., task: _Optional[_Union[_projects_pb2.TaskRef, _Mapping]] = ...) -> None: ...

class CreateTaskRequest(_message.Message):
    __slots__ = ("workspace", "project", "task")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    TASK_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    project: _projects_pb2.ProjectRef
    task: _projects_pb2.Task
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., project: _Optional[_Union[_projects_pb2.ProjectRef, _Mapping]] = ..., task: _Optional[_Union[_projects_pb2.Task, _Mapping]] = ...) -> None: ...

class UpdateTaskRequest(_message.Message):
    __slots__ = ("workspace", "task", "changes", "update_mask", "links_add", "links_remove", "labels_add", "labels_remove", "doers_add", "doers_remove", "reviewers_add", "reviewers_remove", "needs_add", "needs_remove", "relates_add", "relates_remove")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    TASK_FIELD_NUMBER: _ClassVar[int]
    CHANGES_FIELD_NUMBER: _ClassVar[int]
    UPDATE_MASK_FIELD_NUMBER: _ClassVar[int]
    LINKS_ADD_FIELD_NUMBER: _ClassVar[int]
    LINKS_REMOVE_FIELD_NUMBER: _ClassVar[int]
    LABELS_ADD_FIELD_NUMBER: _ClassVar[int]
    LABELS_REMOVE_FIELD_NUMBER: _ClassVar[int]
    DOERS_ADD_FIELD_NUMBER: _ClassVar[int]
    DOERS_REMOVE_FIELD_NUMBER: _ClassVar[int]
    REVIEWERS_ADD_FIELD_NUMBER: _ClassVar[int]
    REVIEWERS_REMOVE_FIELD_NUMBER: _ClassVar[int]
    NEEDS_ADD_FIELD_NUMBER: _ClassVar[int]
    NEEDS_REMOVE_FIELD_NUMBER: _ClassVar[int]
    RELATES_ADD_FIELD_NUMBER: _ClassVar[int]
    RELATES_REMOVE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    task: _projects_pb2.TaskRef
    changes: _projects_pb2.Task
    update_mask: _field_mask_pb2.FieldMask
    links_add: _containers.RepeatedScalarFieldContainer[str]
    links_remove: _containers.RepeatedScalarFieldContainer[str]
    labels_add: _containers.RepeatedScalarFieldContainer[str]
    labels_remove: _containers.RepeatedScalarFieldContainer[str]
    doers_add: _containers.RepeatedCompositeFieldContainer[_people_pb2.MemberRef]
    doers_remove: _containers.RepeatedCompositeFieldContainer[_people_pb2.MemberRef]
    reviewers_add: _containers.RepeatedCompositeFieldContainer[_people_pb2.MemberRef]
    reviewers_remove: _containers.RepeatedCompositeFieldContainer[_people_pb2.MemberRef]
    needs_add: _containers.RepeatedCompositeFieldContainer[_projects_pb2.ItemRef]
    needs_remove: _containers.RepeatedCompositeFieldContainer[_projects_pb2.ItemRef]
    relates_add: _containers.RepeatedCompositeFieldContainer[_projects_pb2.ItemRef]
    relates_remove: _containers.RepeatedCompositeFieldContainer[_projects_pb2.ItemRef]
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., task: _Optional[_Union[_projects_pb2.TaskRef, _Mapping]] = ..., changes: _Optional[_Union[_projects_pb2.Task, _Mapping]] = ..., update_mask: _Optional[_Union[_field_mask_pb2.FieldMask, _Mapping]] = ..., links_add: _Optional[_Iterable[str]] = ..., links_remove: _Optional[_Iterable[str]] = ..., labels_add: _Optional[_Iterable[str]] = ..., labels_remove: _Optional[_Iterable[str]] = ..., doers_add: _Optional[_Iterable[_Union[_people_pb2.MemberRef, _Mapping]]] = ..., doers_remove: _Optional[_Iterable[_Union[_people_pb2.MemberRef, _Mapping]]] = ..., reviewers_add: _Optional[_Iterable[_Union[_people_pb2.MemberRef, _Mapping]]] = ..., reviewers_remove: _Optional[_Iterable[_Union[_people_pb2.MemberRef, _Mapping]]] = ..., needs_add: _Optional[_Iterable[_Union[_projects_pb2.ItemRef, _Mapping]]] = ..., needs_remove: _Optional[_Iterable[_Union[_projects_pb2.ItemRef, _Mapping]]] = ..., relates_add: _Optional[_Iterable[_Union[_projects_pb2.ItemRef, _Mapping]]] = ..., relates_remove: _Optional[_Iterable[_Union[_projects_pb2.ItemRef, _Mapping]]] = ...) -> None: ...

class TransitionTaskRequest(_message.Message):
    __slots__ = ("workspace", "task", "to", "reason", "evidence", "outcome")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    TASK_FIELD_NUMBER: _ClassVar[int]
    TO_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    EVIDENCE_FIELD_NUMBER: _ClassVar[int]
    OUTCOME_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    task: _projects_pb2.TaskRef
    to: str
    reason: str
    evidence: str
    outcome: _projects_pb2.Outcome
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., task: _Optional[_Union[_projects_pb2.TaskRef, _Mapping]] = ..., to: _Optional[str] = ..., reason: _Optional[str] = ..., evidence: _Optional[str] = ..., outcome: _Optional[_Union[_projects_pb2.Outcome, str]] = ...) -> None: ...

class MoveTaskRequest(_message.Message):
    __slots__ = ("workspace", "task", "to", "epic")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    TASK_FIELD_NUMBER: _ClassVar[int]
    TO_FIELD_NUMBER: _ClassVar[int]
    EPIC_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    task: _projects_pb2.TaskRef
    to: _projects_pb2.ProjectRef
    epic: _projects_pb2.EpicRef
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., task: _Optional[_Union[_projects_pb2.TaskRef, _Mapping]] = ..., to: _Optional[_Union[_projects_pb2.ProjectRef, _Mapping]] = ..., epic: _Optional[_Union[_projects_pb2.EpicRef, _Mapping]] = ...) -> None: ...

class RankTaskRequest(_message.Message):
    __slots__ = ("workspace", "task", "before", "after")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    TASK_FIELD_NUMBER: _ClassVar[int]
    BEFORE_FIELD_NUMBER: _ClassVar[int]
    AFTER_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    task: _projects_pb2.TaskRef
    before: _projects_pb2.TaskRef
    after: _projects_pb2.TaskRef
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., task: _Optional[_Union[_projects_pb2.TaskRef, _Mapping]] = ..., before: _Optional[_Union[_projects_pb2.TaskRef, _Mapping]] = ..., after: _Optional[_Union[_projects_pb2.TaskRef, _Mapping]] = ...) -> None: ...

class GetProjectResponse(_message.Message):
    __slots__ = ("project", "linked")
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    project: _projects_pb2.Project
    linked: _common_pb2.Linked
    def __init__(self, project: _Optional[_Union[_projects_pb2.Project, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class GetTaskResponse(_message.Message):
    __slots__ = ("task", "linked")
    TASK_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    task: _projects_pb2.Task
    linked: _common_pb2.Linked
    def __init__(self, task: _Optional[_Union[_projects_pb2.Task, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class CreateTaskResponse(_message.Message):
    __slots__ = ("task", "linked")
    TASK_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    task: _projects_pb2.Task
    linked: _common_pb2.Linked
    def __init__(self, task: _Optional[_Union[_projects_pb2.Task, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class UpdateTaskResponse(_message.Message):
    __slots__ = ("task", "linked")
    TASK_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    task: _projects_pb2.Task
    linked: _common_pb2.Linked
    def __init__(self, task: _Optional[_Union[_projects_pb2.Task, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class TransitionTaskResponse(_message.Message):
    __slots__ = ("task", "linked")
    TASK_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    task: _projects_pb2.Task
    linked: _common_pb2.Linked
    def __init__(self, task: _Optional[_Union[_projects_pb2.Task, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class MoveTaskResponse(_message.Message):
    __slots__ = ("task", "linked")
    TASK_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    task: _projects_pb2.Task
    linked: _common_pb2.Linked
    def __init__(self, task: _Optional[_Union[_projects_pb2.Task, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class RankTaskResponse(_message.Message):
    __slots__ = ("task", "linked")
    TASK_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    task: _projects_pb2.Task
    linked: _common_pb2.Linked
    def __init__(self, task: _Optional[_Union[_projects_pb2.Task, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...
