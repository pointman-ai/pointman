import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.protobuf import field_mask_pb2 as _field_mask_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import common_pb2 as _common_pb2
from pointman.v1 import ids_pb2 as _ids_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import people_pb2 as _people_pb2
from pointman.v1 import projects_pb2 as _projects_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class MoveTaskRequest(_message.Message):
    __slots__ = ("workspace", "task", "to", "epic", "revision")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    TASK_FIELD_NUMBER: _ClassVar[int]
    TO_FIELD_NUMBER: _ClassVar[int]
    EPIC_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    task: _projects_pb2.TaskRef
    to: _projects_pb2.ProjectRef
    epic: _projects_pb2.EpicRef
    revision: int
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., task: _Optional[_Union[_projects_pb2.TaskRef, _Mapping]] = ..., to: _Optional[_Union[_projects_pb2.ProjectRef, _Mapping]] = ..., epic: _Optional[_Union[_projects_pb2.EpicRef, _Mapping]] = ..., revision: _Optional[int] = ...) -> None: ...

class MoveTaskResponse(_message.Message):
    __slots__ = ("task", "linked")
    TASK_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    task: _projects_pb2.Task
    linked: _common_pb2.Linked
    def __init__(self, task: _Optional[_Union[_projects_pb2.Task, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class MoveEpicRequest(_message.Message):
    __slots__ = ("workspace", "epic", "to", "revision")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    EPIC_FIELD_NUMBER: _ClassVar[int]
    TO_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    epic: _projects_pb2.EpicRef
    to: _projects_pb2.ProjectRef
    revision: int
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., epic: _Optional[_Union[_projects_pb2.EpicRef, _Mapping]] = ..., to: _Optional[_Union[_projects_pb2.ProjectRef, _Mapping]] = ..., revision: _Optional[int] = ...) -> None: ...

class MoveEpicResponse(_message.Message):
    __slots__ = ("epic", "linked")
    EPIC_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    epic: _projects_pb2.Epic
    linked: _common_pb2.Linked
    def __init__(self, epic: _Optional[_Union[_projects_pb2.Epic, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class ArchiveProjectRequest(_message.Message):
    __slots__ = ("workspace", "project")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    project: _projects_pb2.ProjectRef
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., project: _Optional[_Union[_projects_pb2.ProjectRef, _Mapping]] = ...) -> None: ...

class ArchiveProjectResponse(_message.Message):
    __slots__ = ("project", "linked")
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    project: _projects_pb2.Project
    linked: _common_pb2.Linked
    def __init__(self, project: _Optional[_Union[_projects_pb2.Project, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class RestoreProjectRequest(_message.Message):
    __slots__ = ("workspace", "project")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    project: _projects_pb2.ProjectRef
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., project: _Optional[_Union[_projects_pb2.ProjectRef, _Mapping]] = ...) -> None: ...

class RestoreProjectResponse(_message.Message):
    __slots__ = ("project", "linked")
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    project: _projects_pb2.Project
    linked: _common_pb2.Linked
    def __init__(self, project: _Optional[_Union[_projects_pb2.Project, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class ListMovesRequest(_message.Message):
    __slots__ = ("workspace", "task", "epic", "project", "initiative")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    TASK_FIELD_NUMBER: _ClassVar[int]
    EPIC_FIELD_NUMBER: _ClassVar[int]
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    INITIATIVE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    task: _projects_pb2.TaskRef
    epic: _projects_pb2.EpicRef
    project: _projects_pb2.ProjectRef
    initiative: _ids_pb2.InitiativeId
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., task: _Optional[_Union[_projects_pb2.TaskRef, _Mapping]] = ..., epic: _Optional[_Union[_projects_pb2.EpicRef, _Mapping]] = ..., project: _Optional[_Union[_projects_pb2.ProjectRef, _Mapping]] = ..., initiative: _Optional[_Union[_ids_pb2.InitiativeId, _Mapping]] = ...) -> None: ...

class ListMovesResponse(_message.Message):
    __slots__ = ("moves", "linked")
    MOVES_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    moves: _containers.RepeatedCompositeFieldContainer[_projects_pb2.Move]
    linked: _common_pb2.Linked
    def __init__(self, moves: _Optional[_Iterable[_Union[_projects_pb2.Move, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class UndoMoveRequest(_message.Message):
    __slots__ = ("workspace", "move")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    MOVE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    move: _ids_pb2.MoveId
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., move: _Optional[_Union[_ids_pb2.MoveId, _Mapping]] = ...) -> None: ...

class UndoMoveResponse(_message.Message):
    __slots__ = ("move", "linked")
    MOVE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    move: _projects_pb2.Move
    linked: _common_pb2.Linked
    def __init__(self, move: _Optional[_Union[_projects_pb2.Move, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class ListSprintsRequest(_message.Message):
    __slots__ = ("workspace", "team")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    TEAM_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    team: str
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., team: _Optional[str] = ...) -> None: ...

class ListSprintsResponse(_message.Message):
    __slots__ = ("sprints",)
    SPRINTS_FIELD_NUMBER: _ClassVar[int]
    sprints: _containers.RepeatedCompositeFieldContainer[_projects_pb2.Sprint]
    def __init__(self, sprints: _Optional[_Iterable[_Union[_projects_pb2.Sprint, _Mapping]]] = ...) -> None: ...

class CreateSprintRequest(_message.Message):
    __slots__ = ("workspace", "sprint")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    SPRINT_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    sprint: _projects_pb2.Sprint
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., sprint: _Optional[_Union[_projects_pb2.Sprint, _Mapping]] = ...) -> None: ...

class CreateSprintResponse(_message.Message):
    __slots__ = ("sprint", "linked")
    SPRINT_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    sprint: _projects_pb2.Sprint
    linked: _common_pb2.Linked
    def __init__(self, sprint: _Optional[_Union[_projects_pb2.Sprint, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class ListMilestonesRequest(_message.Message):
    __slots__ = ("workspace", "project")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    project: _projects_pb2.ProjectRef
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., project: _Optional[_Union[_projects_pb2.ProjectRef, _Mapping]] = ...) -> None: ...

class ListMilestonesResponse(_message.Message):
    __slots__ = ("milestones", "linked")
    MILESTONES_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    milestones: _containers.RepeatedCompositeFieldContainer[_projects_pb2.Milestone]
    linked: _common_pb2.Linked
    def __init__(self, milestones: _Optional[_Iterable[_Union[_projects_pb2.Milestone, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class CreateMilestoneRequest(_message.Message):
    __slots__ = ("workspace", "project", "milestone")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    MILESTONE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    project: _projects_pb2.ProjectRef
    milestone: _projects_pb2.Milestone
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., project: _Optional[_Union[_projects_pb2.ProjectRef, _Mapping]] = ..., milestone: _Optional[_Union[_projects_pb2.Milestone, _Mapping]] = ...) -> None: ...

class CreateMilestoneResponse(_message.Message):
    __slots__ = ("milestone", "linked")
    MILESTONE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    milestone: _projects_pb2.Milestone
    linked: _common_pb2.Linked
    def __init__(self, milestone: _Optional[_Union[_projects_pb2.Milestone, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class GetProjectFileRequest(_message.Message):
    __slots__ = ("workspace", "project")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    project: _projects_pb2.ProjectRef
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., project: _Optional[_Union[_projects_pb2.ProjectRef, _Mapping]] = ...) -> None: ...

class GetProjectFileResponse(_message.Message):
    __slots__ = ("file", "linked")
    FILE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    file: _projects_pb2.ProjectFile
    linked: _common_pb2.Linked
    def __init__(self, file: _Optional[_Union[_projects_pb2.ProjectFile, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class UpdateProjectFileRequest(_message.Message):
    __slots__ = ("workspace", "project", "text", "revision", "dry_run")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    DRY_RUN_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    project: _projects_pb2.ProjectRef
    text: str
    revision: int
    dry_run: bool
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., project: _Optional[_Union[_projects_pb2.ProjectRef, _Mapping]] = ..., text: _Optional[str] = ..., revision: _Optional[int] = ..., dry_run: _Optional[bool] = ...) -> None: ...

class UpdateProjectFileResponse(_message.Message):
    __slots__ = ("file", "linked", "changes", "created", "saved")
    class CreatedEntry(_message.Message):
        __slots__ = ("key", "value")
        KEY_FIELD_NUMBER: _ClassVar[int]
        VALUE_FIELD_NUMBER: _ClassVar[int]
        key: str
        value: str
        def __init__(self, key: _Optional[str] = ..., value: _Optional[str] = ...) -> None: ...
    FILE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    CHANGES_FIELD_NUMBER: _ClassVar[int]
    CREATED_FIELD_NUMBER: _ClassVar[int]
    SAVED_FIELD_NUMBER: _ClassVar[int]
    file: _projects_pb2.ProjectFile
    linked: _common_pb2.Linked
    changes: _containers.RepeatedCompositeFieldContainer[_projects_pb2.FileChange]
    created: _containers.ScalarMap[str, str]
    saved: bool
    def __init__(self, file: _Optional[_Union[_projects_pb2.ProjectFile, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., changes: _Optional[_Iterable[_Union[_projects_pb2.FileChange, _Mapping]]] = ..., created: _Optional[_Mapping[str, str]] = ..., saved: _Optional[bool] = ...) -> None: ...

class GetWorkspaceFileRequest(_message.Message):
    __slots__ = ("workspace",)
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ...) -> None: ...

class GetWorkspaceFileResponse(_message.Message):
    __slots__ = ("file", "linked")
    FILE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    file: _projects_pb2.WorkspaceFile
    linked: _common_pb2.Linked
    def __init__(self, file: _Optional[_Union[_projects_pb2.WorkspaceFile, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class UpdateWorkspaceFileRequest(_message.Message):
    __slots__ = ("workspace", "text", "revision", "dry_run")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    DRY_RUN_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    text: str
    revision: int
    dry_run: bool
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., text: _Optional[str] = ..., revision: _Optional[int] = ..., dry_run: _Optional[bool] = ...) -> None: ...

class UpdateWorkspaceFileResponse(_message.Message):
    __slots__ = ("file", "linked", "changes", "created", "saved")
    class CreatedEntry(_message.Message):
        __slots__ = ("key", "value")
        KEY_FIELD_NUMBER: _ClassVar[int]
        VALUE_FIELD_NUMBER: _ClassVar[int]
        key: str
        value: str
        def __init__(self, key: _Optional[str] = ..., value: _Optional[str] = ...) -> None: ...
    FILE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    CHANGES_FIELD_NUMBER: _ClassVar[int]
    CREATED_FIELD_NUMBER: _ClassVar[int]
    SAVED_FIELD_NUMBER: _ClassVar[int]
    file: _projects_pb2.WorkspaceFile
    linked: _common_pb2.Linked
    changes: _containers.RepeatedCompositeFieldContainer[_projects_pb2.FileChange]
    created: _containers.ScalarMap[str, str]
    saved: bool
    def __init__(self, file: _Optional[_Union[_projects_pb2.WorkspaceFile, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., changes: _Optional[_Iterable[_Union[_projects_pb2.FileChange, _Mapping]]] = ..., created: _Optional[_Mapping[str, str]] = ..., saved: _Optional[bool] = ...) -> None: ...

class ListTasksRequest(_message.Message):
    __slots__ = ("workspace", "query", "project", "member", "category", "closed", "page", "epic", "parent_task", "sprint", "milestone", "kind", "ready", "closed_since")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    QUERY_FIELD_NUMBER: _ClassVar[int]
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    MEMBER_FIELD_NUMBER: _ClassVar[int]
    CATEGORY_FIELD_NUMBER: _ClassVar[int]
    CLOSED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    EPIC_FIELD_NUMBER: _ClassVar[int]
    PARENT_TASK_FIELD_NUMBER: _ClassVar[int]
    SPRINT_FIELD_NUMBER: _ClassVar[int]
    MILESTONE_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    READY_FIELD_NUMBER: _ClassVar[int]
    CLOSED_SINCE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    query: str
    project: _projects_pb2.ProjectRef
    member: _people_pb2.MemberRef
    category: _projects_pb2.Category
    closed: bool
    page: _common_pb2.PageRequest
    epic: _projects_pb2.EpicRef
    parent_task: _projects_pb2.TaskRef
    sprint: _ids_pb2.SprintId
    milestone: _ids_pb2.MilestoneId
    kind: str
    ready: bool
    closed_since: _timestamp_pb2.Timestamp
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., query: _Optional[str] = ..., project: _Optional[_Union[_projects_pb2.ProjectRef, _Mapping]] = ..., member: _Optional[_Union[_people_pb2.MemberRef, _Mapping]] = ..., category: _Optional[_Union[_projects_pb2.Category, str]] = ..., closed: _Optional[bool] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ..., epic: _Optional[_Union[_projects_pb2.EpicRef, _Mapping]] = ..., parent_task: _Optional[_Union[_projects_pb2.TaskRef, _Mapping]] = ..., sprint: _Optional[_Union[_ids_pb2.SprintId, _Mapping]] = ..., milestone: _Optional[_Union[_ids_pb2.MilestoneId, _Mapping]] = ..., kind: _Optional[str] = ..., ready: _Optional[bool] = ..., closed_since: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...

class ListTasksResponse(_message.Message):
    __slots__ = ("tasks", "page", "linked")
    TASKS_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    tasks: _containers.RepeatedCompositeFieldContainer[_projects_pb2.Task]
    page: _common_pb2.PageInfo
    linked: _common_pb2.Linked
    def __init__(self, tasks: _Optional[_Iterable[_Union[_projects_pb2.Task, _Mapping]]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class GetTaskRequest(_message.Message):
    __slots__ = ("workspace", "task")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    TASK_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    task: _projects_pb2.TaskRef
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., task: _Optional[_Union[_projects_pb2.TaskRef, _Mapping]] = ...) -> None: ...

class CreateTaskRequest(_message.Message):
    __slots__ = ("workspace", "project", "task", "state")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    TASK_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    project: _projects_pb2.ProjectRef
    task: _projects_pb2.Task
    state: str
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., project: _Optional[_Union[_projects_pb2.ProjectRef, _Mapping]] = ..., task: _Optional[_Union[_projects_pb2.Task, _Mapping]] = ..., state: _Optional[str] = ...) -> None: ...

class UpdateTaskRequest(_message.Message):
    __slots__ = ("workspace", "task", "changes", "update_mask", "revision", "links_add", "links_remove", "labels_add", "labels_remove", "doers_add", "doers_remove", "reviewers_add", "reviewers_remove", "needs_add", "needs_remove", "relates_add", "relates_remove")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    TASK_FIELD_NUMBER: _ClassVar[int]
    CHANGES_FIELD_NUMBER: _ClassVar[int]
    UPDATE_MASK_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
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
    revision: int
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
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., task: _Optional[_Union[_projects_pb2.TaskRef, _Mapping]] = ..., changes: _Optional[_Union[_projects_pb2.Task, _Mapping]] = ..., update_mask: _Optional[_Union[_field_mask_pb2.FieldMask, _Mapping]] = ..., revision: _Optional[int] = ..., links_add: _Optional[_Iterable[str]] = ..., links_remove: _Optional[_Iterable[str]] = ..., labels_add: _Optional[_Iterable[str]] = ..., labels_remove: _Optional[_Iterable[str]] = ..., doers_add: _Optional[_Iterable[_Union[_people_pb2.MemberRef, _Mapping]]] = ..., doers_remove: _Optional[_Iterable[_Union[_people_pb2.MemberRef, _Mapping]]] = ..., reviewers_add: _Optional[_Iterable[_Union[_people_pb2.MemberRef, _Mapping]]] = ..., reviewers_remove: _Optional[_Iterable[_Union[_people_pb2.MemberRef, _Mapping]]] = ..., needs_add: _Optional[_Iterable[_Union[_projects_pb2.ItemRef, _Mapping]]] = ..., needs_remove: _Optional[_Iterable[_Union[_projects_pb2.ItemRef, _Mapping]]] = ..., relates_add: _Optional[_Iterable[_Union[_projects_pb2.ItemRef, _Mapping]]] = ..., relates_remove: _Optional[_Iterable[_Union[_projects_pb2.ItemRef, _Mapping]]] = ...) -> None: ...

class DeleteTaskRequest(_message.Message):
    __slots__ = ("workspace", "task")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    TASK_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    task: _projects_pb2.TaskRef
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., task: _Optional[_Union[_projects_pb2.TaskRef, _Mapping]] = ...) -> None: ...

class DeleteTaskResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class TransitionTaskRequest(_message.Message):
    __slots__ = ("workspace", "task", "to", "reason", "evidence", "outcome", "duplicate_of")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    TASK_FIELD_NUMBER: _ClassVar[int]
    TO_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    EVIDENCE_FIELD_NUMBER: _ClassVar[int]
    OUTCOME_FIELD_NUMBER: _ClassVar[int]
    DUPLICATE_OF_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    task: _projects_pb2.TaskRef
    to: str
    reason: str
    evidence: str
    outcome: _projects_pb2.Outcome
    duplicate_of: _projects_pb2.TaskRef
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., task: _Optional[_Union[_projects_pb2.TaskRef, _Mapping]] = ..., to: _Optional[str] = ..., reason: _Optional[str] = ..., evidence: _Optional[str] = ..., outcome: _Optional[_Union[_projects_pb2.Outcome, str]] = ..., duplicate_of: _Optional[_Union[_projects_pb2.TaskRef, _Mapping]] = ...) -> None: ...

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

class DiscussTaskRequest(_message.Message):
    __slots__ = ("workspace", "task")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    TASK_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    task: _projects_pb2.TaskRef
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., task: _Optional[_Union[_projects_pb2.TaskRef, _Mapping]] = ...) -> None: ...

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

class RankTaskResponse(_message.Message):
    __slots__ = ("task", "linked")
    TASK_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    task: _projects_pb2.Task
    linked: _common_pb2.Linked
    def __init__(self, task: _Optional[_Union[_projects_pb2.Task, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class DiscussTaskResponse(_message.Message):
    __slots__ = ("task", "linked")
    TASK_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    task: _projects_pb2.Task
    linked: _common_pb2.Linked
    def __init__(self, task: _Optional[_Union[_projects_pb2.Task, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class TransitionTaskResponse(_message.Message):
    __slots__ = ("task", "linked", "move")
    TASK_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    MOVE_FIELD_NUMBER: _ClassVar[int]
    task: _projects_pb2.Task
    linked: _common_pb2.Linked
    move: _projects_pb2.Move
    def __init__(self, task: _Optional[_Union[_projects_pb2.Task, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., move: _Optional[_Union[_projects_pb2.Move, _Mapping]] = ...) -> None: ...

class ListEpicsRequest(_message.Message):
    __slots__ = ("workspace", "query", "project", "member", "category", "closed", "page", "parent_epic", "milestone")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    QUERY_FIELD_NUMBER: _ClassVar[int]
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    MEMBER_FIELD_NUMBER: _ClassVar[int]
    CATEGORY_FIELD_NUMBER: _ClassVar[int]
    CLOSED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    PARENT_EPIC_FIELD_NUMBER: _ClassVar[int]
    MILESTONE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    query: str
    project: _projects_pb2.ProjectRef
    member: _people_pb2.MemberRef
    category: _projects_pb2.Category
    closed: bool
    page: _common_pb2.PageRequest
    parent_epic: _projects_pb2.EpicRef
    milestone: _ids_pb2.MilestoneId
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., query: _Optional[str] = ..., project: _Optional[_Union[_projects_pb2.ProjectRef, _Mapping]] = ..., member: _Optional[_Union[_people_pb2.MemberRef, _Mapping]] = ..., category: _Optional[_Union[_projects_pb2.Category, str]] = ..., closed: _Optional[bool] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ..., parent_epic: _Optional[_Union[_projects_pb2.EpicRef, _Mapping]] = ..., milestone: _Optional[_Union[_ids_pb2.MilestoneId, _Mapping]] = ...) -> None: ...

class ListEpicsResponse(_message.Message):
    __slots__ = ("epics", "page", "linked")
    EPICS_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    epics: _containers.RepeatedCompositeFieldContainer[_projects_pb2.Epic]
    page: _common_pb2.PageInfo
    linked: _common_pb2.Linked
    def __init__(self, epics: _Optional[_Iterable[_Union[_projects_pb2.Epic, _Mapping]]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class GetEpicRequest(_message.Message):
    __slots__ = ("workspace", "epic")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    EPIC_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    epic: _projects_pb2.EpicRef
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., epic: _Optional[_Union[_projects_pb2.EpicRef, _Mapping]] = ...) -> None: ...

class CreateEpicRequest(_message.Message):
    __slots__ = ("workspace", "project", "epic", "state")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    EPIC_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    project: _projects_pb2.ProjectRef
    epic: _projects_pb2.Epic
    state: str
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., project: _Optional[_Union[_projects_pb2.ProjectRef, _Mapping]] = ..., epic: _Optional[_Union[_projects_pb2.Epic, _Mapping]] = ..., state: _Optional[str] = ...) -> None: ...

class UpdateEpicRequest(_message.Message):
    __slots__ = ("workspace", "epic", "changes", "update_mask", "revision", "links_add", "links_remove", "labels_add", "labels_remove", "doers_add", "doers_remove", "reviewers_add", "reviewers_remove", "needs_add", "needs_remove", "relates_add", "relates_remove")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    EPIC_FIELD_NUMBER: _ClassVar[int]
    CHANGES_FIELD_NUMBER: _ClassVar[int]
    UPDATE_MASK_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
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
    epic: _projects_pb2.EpicRef
    changes: _projects_pb2.Epic
    update_mask: _field_mask_pb2.FieldMask
    revision: int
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
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., epic: _Optional[_Union[_projects_pb2.EpicRef, _Mapping]] = ..., changes: _Optional[_Union[_projects_pb2.Epic, _Mapping]] = ..., update_mask: _Optional[_Union[_field_mask_pb2.FieldMask, _Mapping]] = ..., revision: _Optional[int] = ..., links_add: _Optional[_Iterable[str]] = ..., links_remove: _Optional[_Iterable[str]] = ..., labels_add: _Optional[_Iterable[str]] = ..., labels_remove: _Optional[_Iterable[str]] = ..., doers_add: _Optional[_Iterable[_Union[_people_pb2.MemberRef, _Mapping]]] = ..., doers_remove: _Optional[_Iterable[_Union[_people_pb2.MemberRef, _Mapping]]] = ..., reviewers_add: _Optional[_Iterable[_Union[_people_pb2.MemberRef, _Mapping]]] = ..., reviewers_remove: _Optional[_Iterable[_Union[_people_pb2.MemberRef, _Mapping]]] = ..., needs_add: _Optional[_Iterable[_Union[_projects_pb2.ItemRef, _Mapping]]] = ..., needs_remove: _Optional[_Iterable[_Union[_projects_pb2.ItemRef, _Mapping]]] = ..., relates_add: _Optional[_Iterable[_Union[_projects_pb2.ItemRef, _Mapping]]] = ..., relates_remove: _Optional[_Iterable[_Union[_projects_pb2.ItemRef, _Mapping]]] = ...) -> None: ...

class DeleteEpicRequest(_message.Message):
    __slots__ = ("workspace", "epic")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    EPIC_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    epic: _projects_pb2.EpicRef
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., epic: _Optional[_Union[_projects_pb2.EpicRef, _Mapping]] = ...) -> None: ...

class DeleteEpicResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class TransitionEpicRequest(_message.Message):
    __slots__ = ("workspace", "epic", "to", "reason", "evidence", "outcome", "duplicate_of")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    EPIC_FIELD_NUMBER: _ClassVar[int]
    TO_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    EVIDENCE_FIELD_NUMBER: _ClassVar[int]
    OUTCOME_FIELD_NUMBER: _ClassVar[int]
    DUPLICATE_OF_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    epic: _projects_pb2.EpicRef
    to: str
    reason: str
    evidence: str
    outcome: _projects_pb2.Outcome
    duplicate_of: _projects_pb2.EpicRef
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., epic: _Optional[_Union[_projects_pb2.EpicRef, _Mapping]] = ..., to: _Optional[str] = ..., reason: _Optional[str] = ..., evidence: _Optional[str] = ..., outcome: _Optional[_Union[_projects_pb2.Outcome, str]] = ..., duplicate_of: _Optional[_Union[_projects_pb2.EpicRef, _Mapping]] = ...) -> None: ...

class RankEpicRequest(_message.Message):
    __slots__ = ("workspace", "epic", "before", "after")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    EPIC_FIELD_NUMBER: _ClassVar[int]
    BEFORE_FIELD_NUMBER: _ClassVar[int]
    AFTER_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    epic: _projects_pb2.EpicRef
    before: _projects_pb2.EpicRef
    after: _projects_pb2.EpicRef
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., epic: _Optional[_Union[_projects_pb2.EpicRef, _Mapping]] = ..., before: _Optional[_Union[_projects_pb2.EpicRef, _Mapping]] = ..., after: _Optional[_Union[_projects_pb2.EpicRef, _Mapping]] = ...) -> None: ...

class DiscussEpicRequest(_message.Message):
    __slots__ = ("workspace", "epic")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    EPIC_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    epic: _projects_pb2.EpicRef
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., epic: _Optional[_Union[_projects_pb2.EpicRef, _Mapping]] = ...) -> None: ...

class GetEpicResponse(_message.Message):
    __slots__ = ("epic", "linked")
    EPIC_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    epic: _projects_pb2.Epic
    linked: _common_pb2.Linked
    def __init__(self, epic: _Optional[_Union[_projects_pb2.Epic, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class CreateEpicResponse(_message.Message):
    __slots__ = ("epic", "linked")
    EPIC_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    epic: _projects_pb2.Epic
    linked: _common_pb2.Linked
    def __init__(self, epic: _Optional[_Union[_projects_pb2.Epic, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class UpdateEpicResponse(_message.Message):
    __slots__ = ("epic", "linked")
    EPIC_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    epic: _projects_pb2.Epic
    linked: _common_pb2.Linked
    def __init__(self, epic: _Optional[_Union[_projects_pb2.Epic, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class RankEpicResponse(_message.Message):
    __slots__ = ("epic", "linked")
    EPIC_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    epic: _projects_pb2.Epic
    linked: _common_pb2.Linked
    def __init__(self, epic: _Optional[_Union[_projects_pb2.Epic, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class DiscussEpicResponse(_message.Message):
    __slots__ = ("epic", "linked")
    EPIC_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    epic: _projects_pb2.Epic
    linked: _common_pb2.Linked
    def __init__(self, epic: _Optional[_Union[_projects_pb2.Epic, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class TransitionEpicResponse(_message.Message):
    __slots__ = ("epic", "linked", "move")
    EPIC_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    MOVE_FIELD_NUMBER: _ClassVar[int]
    epic: _projects_pb2.Epic
    linked: _common_pb2.Linked
    move: _projects_pb2.Move
    def __init__(self, epic: _Optional[_Union[_projects_pb2.Epic, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., move: _Optional[_Union[_projects_pb2.Move, _Mapping]] = ...) -> None: ...

class ListProjectsRequest(_message.Message):
    __slots__ = ("workspace", "archived")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    ARCHIVED_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    archived: bool
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., archived: _Optional[bool] = ...) -> None: ...

class ListProjectsResponse(_message.Message):
    __slots__ = ("projects", "linked")
    PROJECTS_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    projects: _containers.RepeatedCompositeFieldContainer[_projects_pb2.Project]
    linked: _common_pb2.Linked
    def __init__(self, projects: _Optional[_Iterable[_Union[_projects_pb2.Project, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class GetProjectRequest(_message.Message):
    __slots__ = ("workspace", "project")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    project: _projects_pb2.ProjectRef
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., project: _Optional[_Union[_projects_pb2.ProjectRef, _Mapping]] = ...) -> None: ...

class CreateProjectRequest(_message.Message):
    __slots__ = ("workspace", "project", "state")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    project: _projects_pb2.Project
    state: str
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., project: _Optional[_Union[_projects_pb2.Project, _Mapping]] = ..., state: _Optional[str] = ...) -> None: ...

class UpdateProjectRequest(_message.Message):
    __slots__ = ("workspace", "project", "changes", "update_mask", "revision", "links_add", "links_remove", "labels_add", "labels_remove", "doers_add", "doers_remove", "reviewers_add", "reviewers_remove", "needs_add", "needs_remove", "relates_add", "relates_remove")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    CHANGES_FIELD_NUMBER: _ClassVar[int]
    UPDATE_MASK_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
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
    project: _projects_pb2.ProjectRef
    changes: _projects_pb2.Project
    update_mask: _field_mask_pb2.FieldMask
    revision: int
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
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., project: _Optional[_Union[_projects_pb2.ProjectRef, _Mapping]] = ..., changes: _Optional[_Union[_projects_pb2.Project, _Mapping]] = ..., update_mask: _Optional[_Union[_field_mask_pb2.FieldMask, _Mapping]] = ..., revision: _Optional[int] = ..., links_add: _Optional[_Iterable[str]] = ..., links_remove: _Optional[_Iterable[str]] = ..., labels_add: _Optional[_Iterable[str]] = ..., labels_remove: _Optional[_Iterable[str]] = ..., doers_add: _Optional[_Iterable[_Union[_people_pb2.MemberRef, _Mapping]]] = ..., doers_remove: _Optional[_Iterable[_Union[_people_pb2.MemberRef, _Mapping]]] = ..., reviewers_add: _Optional[_Iterable[_Union[_people_pb2.MemberRef, _Mapping]]] = ..., reviewers_remove: _Optional[_Iterable[_Union[_people_pb2.MemberRef, _Mapping]]] = ..., needs_add: _Optional[_Iterable[_Union[_projects_pb2.ItemRef, _Mapping]]] = ..., needs_remove: _Optional[_Iterable[_Union[_projects_pb2.ItemRef, _Mapping]]] = ..., relates_add: _Optional[_Iterable[_Union[_projects_pb2.ItemRef, _Mapping]]] = ..., relates_remove: _Optional[_Iterable[_Union[_projects_pb2.ItemRef, _Mapping]]] = ...) -> None: ...

class DeleteProjectRequest(_message.Message):
    __slots__ = ("workspace", "project")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    project: _projects_pb2.ProjectRef
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., project: _Optional[_Union[_projects_pb2.ProjectRef, _Mapping]] = ...) -> None: ...

class DeleteProjectResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class TransitionProjectRequest(_message.Message):
    __slots__ = ("workspace", "project", "to", "reason", "evidence", "outcome", "duplicate_of")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    TO_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    EVIDENCE_FIELD_NUMBER: _ClassVar[int]
    OUTCOME_FIELD_NUMBER: _ClassVar[int]
    DUPLICATE_OF_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    project: _projects_pb2.ProjectRef
    to: str
    reason: str
    evidence: str
    outcome: _projects_pb2.Outcome
    duplicate_of: _projects_pb2.ProjectRef
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., project: _Optional[_Union[_projects_pb2.ProjectRef, _Mapping]] = ..., to: _Optional[str] = ..., reason: _Optional[str] = ..., evidence: _Optional[str] = ..., outcome: _Optional[_Union[_projects_pb2.Outcome, str]] = ..., duplicate_of: _Optional[_Union[_projects_pb2.ProjectRef, _Mapping]] = ...) -> None: ...

class RankProjectRequest(_message.Message):
    __slots__ = ("workspace", "project", "before", "after")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    BEFORE_FIELD_NUMBER: _ClassVar[int]
    AFTER_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    project: _projects_pb2.ProjectRef
    before: _projects_pb2.ProjectRef
    after: _projects_pb2.ProjectRef
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., project: _Optional[_Union[_projects_pb2.ProjectRef, _Mapping]] = ..., before: _Optional[_Union[_projects_pb2.ProjectRef, _Mapping]] = ..., after: _Optional[_Union[_projects_pb2.ProjectRef, _Mapping]] = ...) -> None: ...

class DiscussProjectRequest(_message.Message):
    __slots__ = ("workspace", "project")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    project: _projects_pb2.ProjectRef
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., project: _Optional[_Union[_projects_pb2.ProjectRef, _Mapping]] = ...) -> None: ...

class GetProjectResponse(_message.Message):
    __slots__ = ("project", "linked")
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    project: _projects_pb2.Project
    linked: _common_pb2.Linked
    def __init__(self, project: _Optional[_Union[_projects_pb2.Project, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class CreateProjectResponse(_message.Message):
    __slots__ = ("project", "linked")
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    project: _projects_pb2.Project
    linked: _common_pb2.Linked
    def __init__(self, project: _Optional[_Union[_projects_pb2.Project, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class UpdateProjectResponse(_message.Message):
    __slots__ = ("project", "linked")
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    project: _projects_pb2.Project
    linked: _common_pb2.Linked
    def __init__(self, project: _Optional[_Union[_projects_pb2.Project, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class RankProjectResponse(_message.Message):
    __slots__ = ("project", "linked")
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    project: _projects_pb2.Project
    linked: _common_pb2.Linked
    def __init__(self, project: _Optional[_Union[_projects_pb2.Project, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class DiscussProjectResponse(_message.Message):
    __slots__ = ("project", "linked")
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    project: _projects_pb2.Project
    linked: _common_pb2.Linked
    def __init__(self, project: _Optional[_Union[_projects_pb2.Project, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class TransitionProjectResponse(_message.Message):
    __slots__ = ("project", "linked", "move")
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    MOVE_FIELD_NUMBER: _ClassVar[int]
    project: _projects_pb2.Project
    linked: _common_pb2.Linked
    move: _projects_pb2.Move
    def __init__(self, project: _Optional[_Union[_projects_pb2.Project, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., move: _Optional[_Union[_projects_pb2.Move, _Mapping]] = ...) -> None: ...

class ListInitiativesRequest(_message.Message):
    __slots__ = ("workspace", "query", "member", "category", "closed", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    QUERY_FIELD_NUMBER: _ClassVar[int]
    MEMBER_FIELD_NUMBER: _ClassVar[int]
    CATEGORY_FIELD_NUMBER: _ClassVar[int]
    CLOSED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    query: str
    member: _people_pb2.MemberRef
    category: _projects_pb2.Category
    closed: bool
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., query: _Optional[str] = ..., member: _Optional[_Union[_people_pb2.MemberRef, _Mapping]] = ..., category: _Optional[_Union[_projects_pb2.Category, str]] = ..., closed: _Optional[bool] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListInitiativesResponse(_message.Message):
    __slots__ = ("initiatives", "page", "linked")
    INITIATIVES_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    initiatives: _containers.RepeatedCompositeFieldContainer[_projects_pb2.Initiative]
    page: _common_pb2.PageInfo
    linked: _common_pb2.Linked
    def __init__(self, initiatives: _Optional[_Iterable[_Union[_projects_pb2.Initiative, _Mapping]]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class GetInitiativeRequest(_message.Message):
    __slots__ = ("workspace", "initiative")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    INITIATIVE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    initiative: _ids_pb2.InitiativeId
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., initiative: _Optional[_Union[_ids_pb2.InitiativeId, _Mapping]] = ...) -> None: ...

class CreateInitiativeRequest(_message.Message):
    __slots__ = ("workspace", "initiative", "state")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    INITIATIVE_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    initiative: _projects_pb2.Initiative
    state: str
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., initiative: _Optional[_Union[_projects_pb2.Initiative, _Mapping]] = ..., state: _Optional[str] = ...) -> None: ...

class UpdateInitiativeRequest(_message.Message):
    __slots__ = ("workspace", "initiative", "changes", "update_mask", "revision", "links_add", "links_remove", "labels_add", "labels_remove", "doers_add", "doers_remove", "reviewers_add", "reviewers_remove", "needs_add", "needs_remove", "relates_add", "relates_remove")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    INITIATIVE_FIELD_NUMBER: _ClassVar[int]
    CHANGES_FIELD_NUMBER: _ClassVar[int]
    UPDATE_MASK_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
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
    initiative: _ids_pb2.InitiativeId
    changes: _projects_pb2.Initiative
    update_mask: _field_mask_pb2.FieldMask
    revision: int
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
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., initiative: _Optional[_Union[_ids_pb2.InitiativeId, _Mapping]] = ..., changes: _Optional[_Union[_projects_pb2.Initiative, _Mapping]] = ..., update_mask: _Optional[_Union[_field_mask_pb2.FieldMask, _Mapping]] = ..., revision: _Optional[int] = ..., links_add: _Optional[_Iterable[str]] = ..., links_remove: _Optional[_Iterable[str]] = ..., labels_add: _Optional[_Iterable[str]] = ..., labels_remove: _Optional[_Iterable[str]] = ..., doers_add: _Optional[_Iterable[_Union[_people_pb2.MemberRef, _Mapping]]] = ..., doers_remove: _Optional[_Iterable[_Union[_people_pb2.MemberRef, _Mapping]]] = ..., reviewers_add: _Optional[_Iterable[_Union[_people_pb2.MemberRef, _Mapping]]] = ..., reviewers_remove: _Optional[_Iterable[_Union[_people_pb2.MemberRef, _Mapping]]] = ..., needs_add: _Optional[_Iterable[_Union[_projects_pb2.ItemRef, _Mapping]]] = ..., needs_remove: _Optional[_Iterable[_Union[_projects_pb2.ItemRef, _Mapping]]] = ..., relates_add: _Optional[_Iterable[_Union[_projects_pb2.ItemRef, _Mapping]]] = ..., relates_remove: _Optional[_Iterable[_Union[_projects_pb2.ItemRef, _Mapping]]] = ...) -> None: ...

class DeleteInitiativeRequest(_message.Message):
    __slots__ = ("workspace", "initiative")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    INITIATIVE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    initiative: _ids_pb2.InitiativeId
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., initiative: _Optional[_Union[_ids_pb2.InitiativeId, _Mapping]] = ...) -> None: ...

class DeleteInitiativeResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class TransitionInitiativeRequest(_message.Message):
    __slots__ = ("workspace", "initiative", "to", "reason", "evidence", "outcome", "duplicate_of")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    INITIATIVE_FIELD_NUMBER: _ClassVar[int]
    TO_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    EVIDENCE_FIELD_NUMBER: _ClassVar[int]
    OUTCOME_FIELD_NUMBER: _ClassVar[int]
    DUPLICATE_OF_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    initiative: _ids_pb2.InitiativeId
    to: str
    reason: str
    evidence: str
    outcome: _projects_pb2.Outcome
    duplicate_of: _ids_pb2.InitiativeId
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., initiative: _Optional[_Union[_ids_pb2.InitiativeId, _Mapping]] = ..., to: _Optional[str] = ..., reason: _Optional[str] = ..., evidence: _Optional[str] = ..., outcome: _Optional[_Union[_projects_pb2.Outcome, str]] = ..., duplicate_of: _Optional[_Union[_ids_pb2.InitiativeId, _Mapping]] = ...) -> None: ...

class RankInitiativeRequest(_message.Message):
    __slots__ = ("workspace", "initiative", "before", "after")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    INITIATIVE_FIELD_NUMBER: _ClassVar[int]
    BEFORE_FIELD_NUMBER: _ClassVar[int]
    AFTER_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    initiative: _ids_pb2.InitiativeId
    before: _ids_pb2.InitiativeId
    after: _ids_pb2.InitiativeId
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., initiative: _Optional[_Union[_ids_pb2.InitiativeId, _Mapping]] = ..., before: _Optional[_Union[_ids_pb2.InitiativeId, _Mapping]] = ..., after: _Optional[_Union[_ids_pb2.InitiativeId, _Mapping]] = ...) -> None: ...

class DiscussInitiativeRequest(_message.Message):
    __slots__ = ("workspace", "initiative")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    INITIATIVE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    initiative: _ids_pb2.InitiativeId
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., initiative: _Optional[_Union[_ids_pb2.InitiativeId, _Mapping]] = ...) -> None: ...

class GetInitiativeResponse(_message.Message):
    __slots__ = ("initiative", "linked")
    INITIATIVE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    initiative: _projects_pb2.Initiative
    linked: _common_pb2.Linked
    def __init__(self, initiative: _Optional[_Union[_projects_pb2.Initiative, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class CreateInitiativeResponse(_message.Message):
    __slots__ = ("initiative", "linked")
    INITIATIVE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    initiative: _projects_pb2.Initiative
    linked: _common_pb2.Linked
    def __init__(self, initiative: _Optional[_Union[_projects_pb2.Initiative, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class UpdateInitiativeResponse(_message.Message):
    __slots__ = ("initiative", "linked")
    INITIATIVE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    initiative: _projects_pb2.Initiative
    linked: _common_pb2.Linked
    def __init__(self, initiative: _Optional[_Union[_projects_pb2.Initiative, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class RankInitiativeResponse(_message.Message):
    __slots__ = ("initiative", "linked")
    INITIATIVE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    initiative: _projects_pb2.Initiative
    linked: _common_pb2.Linked
    def __init__(self, initiative: _Optional[_Union[_projects_pb2.Initiative, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class DiscussInitiativeResponse(_message.Message):
    __slots__ = ("initiative", "linked")
    INITIATIVE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    initiative: _projects_pb2.Initiative
    linked: _common_pb2.Linked
    def __init__(self, initiative: _Optional[_Union[_projects_pb2.Initiative, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class TransitionInitiativeResponse(_message.Message):
    __slots__ = ("initiative", "linked", "move")
    INITIATIVE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    MOVE_FIELD_NUMBER: _ClassVar[int]
    initiative: _projects_pb2.Initiative
    linked: _common_pb2.Linked
    move: _projects_pb2.Move
    def __init__(self, initiative: _Optional[_Union[_projects_pb2.Initiative, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., move: _Optional[_Union[_projects_pb2.Move, _Mapping]] = ...) -> None: ...
