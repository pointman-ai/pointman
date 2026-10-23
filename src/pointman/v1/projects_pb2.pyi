import datetime

from google.api import resource_pb2 as _resource_pb2
from buf.validate import validate_pb2 as _validate_pb2
from google.api import field_behavior_pb2 as _field_behavior_pb2
from google.protobuf import duration_pb2 as _duration_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from google.type import date_pb2 as _date_pb2
from pointman.v1 import ids_pb2 as _ids_pb2
from pointman.v1 import options_pb2 as _options_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class Category(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    CATEGORY_UNSPECIFIED: _ClassVar[Category]
    CATEGORY_TRIAGE: _ClassVar[Category]
    CATEGORY_BACKLOG: _ClassVar[Category]
    CATEGORY_TODO: _ClassVar[Category]
    CATEGORY_ACTIVE: _ClassVar[Category]
    CATEGORY_REVIEW: _ClassVar[Category]
    CATEGORY_DONE: _ClassVar[Category]
    CATEGORY_DROPPED: _ClassVar[Category]

class Outcome(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    OUTCOME_UNSPECIFIED: _ClassVar[Outcome]
    OUTCOME_COMPLETED: _ClassVar[Outcome]
    OUTCOME_NOT_PLANNED: _ClassVar[Outcome]
    OUTCOME_DUPLICATE: _ClassVar[Outcome]
CATEGORY_UNSPECIFIED: Category
CATEGORY_TRIAGE: Category
CATEGORY_BACKLOG: Category
CATEGORY_TODO: Category
CATEGORY_ACTIVE: Category
CATEGORY_REVIEW: Category
CATEGORY_DONE: Category
CATEGORY_DROPPED: Category
OUTCOME_UNSPECIFIED: Outcome
OUTCOME_COMPLETED: Outcome
OUTCOME_NOT_PLANNED: Outcome
OUTCOME_DUPLICATE: Outcome

class Kind(_message.Message):
    __slots__ = ("name", "like", "level", "states", "done_when", "stale_after")
    class Level(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        LEVEL_UNSPECIFIED: _ClassVar[Kind.Level]
        LEVEL_INITIATIVE: _ClassVar[Kind.Level]
        LEVEL_PROJECT: _ClassVar[Kind.Level]
        LEVEL_EPIC: _ClassVar[Kind.Level]
        LEVEL_TASK: _ClassVar[Kind.Level]
    LEVEL_UNSPECIFIED: Kind.Level
    LEVEL_INITIATIVE: Kind.Level
    LEVEL_PROJECT: Kind.Level
    LEVEL_EPIC: Kind.Level
    LEVEL_TASK: Kind.Level
    class StateDef(_message.Message):
        __slots__ = ("name", "category")
        NAME_FIELD_NUMBER: _ClassVar[int]
        CATEGORY_FIELD_NUMBER: _ClassVar[int]
        name: str
        category: Category
        def __init__(self, name: _Optional[str] = ..., category: _Optional[_Union[Category, str]] = ...) -> None: ...
    NAME_FIELD_NUMBER: _ClassVar[int]
    LIKE_FIELD_NUMBER: _ClassVar[int]
    LEVEL_FIELD_NUMBER: _ClassVar[int]
    STATES_FIELD_NUMBER: _ClassVar[int]
    DONE_WHEN_FIELD_NUMBER: _ClassVar[int]
    STALE_AFTER_FIELD_NUMBER: _ClassVar[int]
    name: str
    like: str
    level: Kind.Level
    states: _containers.RepeatedCompositeFieldContainer[Kind.StateDef]
    done_when: _containers.RepeatedScalarFieldContainer[str]
    stale_after: _duration_pb2.Duration
    def __init__(self, name: _Optional[str] = ..., like: _Optional[str] = ..., level: _Optional[_Union[Kind.Level, str]] = ..., states: _Optional[_Iterable[_Union[Kind.StateDef, _Mapping]]] = ..., done_when: _Optional[_Iterable[str]] = ..., stale_after: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ...) -> None: ...

class State(_message.Message):
    __slots__ = ("kind", "name", "category")
    KIND_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    CATEGORY_FIELD_NUMBER: _ClassVar[int]
    kind: str
    name: str
    category: Category
    def __init__(self, kind: _Optional[str] = ..., name: _Optional[str] = ..., category: _Optional[_Union[Category, str]] = ...) -> None: ...

class ItemRef(_message.Message):
    __slots__ = ("initiative", "project", "epic", "task")
    INITIATIVE_FIELD_NUMBER: _ClassVar[int]
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    EPIC_FIELD_NUMBER: _ClassVar[int]
    TASK_FIELD_NUMBER: _ClassVar[int]
    initiative: _ids_pb2.InitiativeId
    project: _ids_pb2.ProjectId
    epic: _ids_pb2.EpicId
    task: _ids_pb2.TaskId
    def __init__(self, initiative: _Optional[_Union[_ids_pb2.InitiativeId, _Mapping]] = ..., project: _Optional[_Union[_ids_pb2.ProjectId, _Mapping]] = ..., epic: _Optional[_Union[_ids_pb2.EpicId, _Mapping]] = ..., task: _Optional[_Union[_ids_pb2.TaskId, _Mapping]] = ...) -> None: ...

class TaskRef(_message.Message):
    __slots__ = ("id", "ref")
    ID_FIELD_NUMBER: _ClassVar[int]
    REF_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.TaskId
    ref: str
    def __init__(self, id: _Optional[_Union[_ids_pb2.TaskId, _Mapping]] = ..., ref: _Optional[str] = ...) -> None: ...

class EpicRef(_message.Message):
    __slots__ = ("id", "ref")
    ID_FIELD_NUMBER: _ClassVar[int]
    REF_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.EpicId
    ref: str
    def __init__(self, id: _Optional[_Union[_ids_pb2.EpicId, _Mapping]] = ..., ref: _Optional[str] = ...) -> None: ...

class ProjectRef(_message.Message):
    __slots__ = ("id", "key")
    ID_FIELD_NUMBER: _ClassVar[int]
    KEY_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.ProjectId
    key: str
    def __init__(self, id: _Optional[_Union[_ids_pb2.ProjectId, _Mapping]] = ..., key: _Optional[str] = ...) -> None: ...

class Work(_message.Message):
    __slots__ = ("title", "body", "kind", "state", "outcome", "owner", "doers", "reviewers", "labels", "needs", "relates", "links", "done_when", "start", "target", "deadline", "why", "created_at", "updated_at", "closed_at", "thread", "revision")
    TITLE_FIELD_NUMBER: _ClassVar[int]
    BODY_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    OUTCOME_FIELD_NUMBER: _ClassVar[int]
    OWNER_FIELD_NUMBER: _ClassVar[int]
    DOERS_FIELD_NUMBER: _ClassVar[int]
    REVIEWERS_FIELD_NUMBER: _ClassVar[int]
    LABELS_FIELD_NUMBER: _ClassVar[int]
    NEEDS_FIELD_NUMBER: _ClassVar[int]
    RELATES_FIELD_NUMBER: _ClassVar[int]
    LINKS_FIELD_NUMBER: _ClassVar[int]
    DONE_WHEN_FIELD_NUMBER: _ClassVar[int]
    START_FIELD_NUMBER: _ClassVar[int]
    TARGET_FIELD_NUMBER: _ClassVar[int]
    DEADLINE_FIELD_NUMBER: _ClassVar[int]
    WHY_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_FIELD_NUMBER: _ClassVar[int]
    UPDATED_AT_FIELD_NUMBER: _ClassVar[int]
    CLOSED_AT_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    title: str
    body: str
    kind: str
    state: State
    outcome: Outcome
    owner: _ids_pb2.MemberId
    doers: _containers.RepeatedCompositeFieldContainer[_ids_pb2.MemberId]
    reviewers: _containers.RepeatedCompositeFieldContainer[_ids_pb2.MemberId]
    labels: _containers.RepeatedScalarFieldContainer[str]
    needs: _containers.RepeatedCompositeFieldContainer[ItemRef]
    relates: _containers.RepeatedCompositeFieldContainer[ItemRef]
    links: _containers.RepeatedScalarFieldContainer[str]
    done_when: _containers.RepeatedScalarFieldContainer[str]
    start: _date_pb2.Date
    target: _date_pb2.Date
    deadline: _date_pb2.Date
    why: str
    created_at: _timestamp_pb2.Timestamp
    updated_at: _timestamp_pb2.Timestamp
    closed_at: _timestamp_pb2.Timestamp
    thread: _ids_pb2.ThreadId
    revision: int
    def __init__(self, title: _Optional[str] = ..., body: _Optional[str] = ..., kind: _Optional[str] = ..., state: _Optional[_Union[State, _Mapping]] = ..., outcome: _Optional[_Union[Outcome, str]] = ..., owner: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., doers: _Optional[_Iterable[_Union[_ids_pb2.MemberId, _Mapping]]] = ..., reviewers: _Optional[_Iterable[_Union[_ids_pb2.MemberId, _Mapping]]] = ..., labels: _Optional[_Iterable[str]] = ..., needs: _Optional[_Iterable[_Union[ItemRef, _Mapping]]] = ..., relates: _Optional[_Iterable[_Union[ItemRef, _Mapping]]] = ..., links: _Optional[_Iterable[str]] = ..., done_when: _Optional[_Iterable[str]] = ..., start: _Optional[_Union[_date_pb2.Date, _Mapping]] = ..., target: _Optional[_Union[_date_pb2.Date, _Mapping]] = ..., deadline: _Optional[_Union[_date_pb2.Date, _Mapping]] = ..., why: _Optional[str] = ..., created_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., updated_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., closed_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., thread: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ..., revision: _Optional[int] = ...) -> None: ...

class Initiative(_message.Message):
    __slots__ = ("id", "work", "projects")
    ID_FIELD_NUMBER: _ClassVar[int]
    WORK_FIELD_NUMBER: _ClassVar[int]
    PROJECTS_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.InitiativeId
    work: Work
    projects: _containers.RepeatedCompositeFieldContainer[_ids_pb2.ProjectId]
    def __init__(self, id: _Optional[_Union[_ids_pb2.InitiativeId, _Mapping]] = ..., work: _Optional[_Union[Work, _Mapping]] = ..., projects: _Optional[_Iterable[_Union[_ids_pb2.ProjectId, _Mapping]]] = ...) -> None: ...

class Project(_message.Message):
    __slots__ = ("id", "key", "work", "lead", "channel", "goal", "auto", "initiative", "archived_at")
    ID_FIELD_NUMBER: _ClassVar[int]
    KEY_FIELD_NUMBER: _ClassVar[int]
    WORK_FIELD_NUMBER: _ClassVar[int]
    LEAD_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    GOAL_FIELD_NUMBER: _ClassVar[int]
    AUTO_FIELD_NUMBER: _ClassVar[int]
    INITIATIVE_FIELD_NUMBER: _ClassVar[int]
    ARCHIVED_AT_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.ProjectId
    key: str
    work: Work
    lead: _ids_pb2.MemberId
    channel: _ids_pb2.ChannelId
    goal: str
    auto: bool
    initiative: _ids_pb2.InitiativeId
    archived_at: _timestamp_pb2.Timestamp
    def __init__(self, id: _Optional[_Union[_ids_pb2.ProjectId, _Mapping]] = ..., key: _Optional[str] = ..., work: _Optional[_Union[Work, _Mapping]] = ..., lead: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., channel: _Optional[_Union[_ids_pb2.ChannelId, _Mapping]] = ..., goal: _Optional[str] = ..., auto: _Optional[bool] = ..., initiative: _Optional[_Union[_ids_pb2.InitiativeId, _Mapping]] = ..., archived_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...

class ProjectSummary(_message.Message):
    __slots__ = ("id", "key", "title")
    ID_FIELD_NUMBER: _ClassVar[int]
    KEY_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.ProjectId
    key: str
    title: str
    def __init__(self, id: _Optional[_Union[_ids_pb2.ProjectId, _Mapping]] = ..., key: _Optional[str] = ..., title: _Optional[str] = ...) -> None: ...

class Epic(_message.Message):
    __slots__ = ("id", "ref", "past_refs", "project", "work", "milestone")
    ID_FIELD_NUMBER: _ClassVar[int]
    REF_FIELD_NUMBER: _ClassVar[int]
    PAST_REFS_FIELD_NUMBER: _ClassVar[int]
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    WORK_FIELD_NUMBER: _ClassVar[int]
    MILESTONE_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.EpicId
    ref: str
    past_refs: _containers.RepeatedScalarFieldContainer[str]
    project: _ids_pb2.ProjectId
    work: Work
    milestone: _ids_pb2.MilestoneId
    def __init__(self, id: _Optional[_Union[_ids_pb2.EpicId, _Mapping]] = ..., ref: _Optional[str] = ..., past_refs: _Optional[_Iterable[str]] = ..., project: _Optional[_Union[_ids_pb2.ProjectId, _Mapping]] = ..., work: _Optional[_Union[Work, _Mapping]] = ..., milestone: _Optional[_Union[_ids_pb2.MilestoneId, _Mapping]] = ...) -> None: ...

class EpicSummary(_message.Message):
    __slots__ = ("id", "ref", "title", "state")
    ID_FIELD_NUMBER: _ClassVar[int]
    REF_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.EpicId
    ref: str
    title: str
    state: State
    def __init__(self, id: _Optional[_Union[_ids_pb2.EpicId, _Mapping]] = ..., ref: _Optional[str] = ..., title: _Optional[str] = ..., state: _Optional[_Union[State, _Mapping]] = ...) -> None: ...

class Task(_message.Message):
    __slots__ = ("id", "ref", "past_refs", "project", "epic", "work", "sprint", "milestone", "duplicate_of", "priority", "estimate", "rank")
    class Priority(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        PRIORITY_UNSPECIFIED: _ClassVar[Task.Priority]
        PRIORITY_URGENT: _ClassVar[Task.Priority]
        PRIORITY_HIGH: _ClassVar[Task.Priority]
        PRIORITY_NORMAL: _ClassVar[Task.Priority]
        PRIORITY_LOW: _ClassVar[Task.Priority]
    PRIORITY_UNSPECIFIED: Task.Priority
    PRIORITY_URGENT: Task.Priority
    PRIORITY_HIGH: Task.Priority
    PRIORITY_NORMAL: Task.Priority
    PRIORITY_LOW: Task.Priority
    ID_FIELD_NUMBER: _ClassVar[int]
    REF_FIELD_NUMBER: _ClassVar[int]
    PAST_REFS_FIELD_NUMBER: _ClassVar[int]
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    EPIC_FIELD_NUMBER: _ClassVar[int]
    WORK_FIELD_NUMBER: _ClassVar[int]
    SPRINT_FIELD_NUMBER: _ClassVar[int]
    MILESTONE_FIELD_NUMBER: _ClassVar[int]
    DUPLICATE_OF_FIELD_NUMBER: _ClassVar[int]
    PRIORITY_FIELD_NUMBER: _ClassVar[int]
    ESTIMATE_FIELD_NUMBER: _ClassVar[int]
    RANK_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.TaskId
    ref: str
    past_refs: _containers.RepeatedScalarFieldContainer[str]
    project: _ids_pb2.ProjectId
    epic: _ids_pb2.EpicId
    work: Work
    sprint: _ids_pb2.SprintId
    milestone: _ids_pb2.MilestoneId
    duplicate_of: _ids_pb2.TaskId
    priority: Task.Priority
    estimate: float
    rank: str
    def __init__(self, id: _Optional[_Union[_ids_pb2.TaskId, _Mapping]] = ..., ref: _Optional[str] = ..., past_refs: _Optional[_Iterable[str]] = ..., project: _Optional[_Union[_ids_pb2.ProjectId, _Mapping]] = ..., epic: _Optional[_Union[_ids_pb2.EpicId, _Mapping]] = ..., work: _Optional[_Union[Work, _Mapping]] = ..., sprint: _Optional[_Union[_ids_pb2.SprintId, _Mapping]] = ..., milestone: _Optional[_Union[_ids_pb2.MilestoneId, _Mapping]] = ..., duplicate_of: _Optional[_Union[_ids_pb2.TaskId, _Mapping]] = ..., priority: _Optional[_Union[Task.Priority, str]] = ..., estimate: _Optional[float] = ..., rank: _Optional[str] = ...) -> None: ...

class TaskSummary(_message.Message):
    __slots__ = ("id", "ref", "title", "state")
    ID_FIELD_NUMBER: _ClassVar[int]
    REF_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.TaskId
    ref: str
    title: str
    state: State
    def __init__(self, id: _Optional[_Union[_ids_pb2.TaskId, _Mapping]] = ..., ref: _Optional[str] = ..., title: _Optional[str] = ..., state: _Optional[_Union[State, _Mapping]] = ...) -> None: ...

class Milestone(_message.Message):
    __slots__ = ("id", "project", "title", "target", "deadline")
    ID_FIELD_NUMBER: _ClassVar[int]
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    TARGET_FIELD_NUMBER: _ClassVar[int]
    DEADLINE_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.MilestoneId
    project: _ids_pb2.ProjectId
    title: str
    target: _date_pb2.Date
    deadline: _date_pb2.Date
    def __init__(self, id: _Optional[_Union[_ids_pb2.MilestoneId, _Mapping]] = ..., project: _Optional[_Union[_ids_pb2.ProjectId, _Mapping]] = ..., title: _Optional[str] = ..., target: _Optional[_Union[_date_pb2.Date, _Mapping]] = ..., deadline: _Optional[_Union[_date_pb2.Date, _Mapping]] = ...) -> None: ...

class Sprint(_message.Message):
    __slots__ = ("id", "name", "start", "finish")
    ID_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    START_FIELD_NUMBER: _ClassVar[int]
    FINISH_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.SprintId
    name: str
    start: _date_pb2.Date
    finish: _date_pb2.Date
    def __init__(self, id: _Optional[_Union[_ids_pb2.SprintId, _Mapping]] = ..., name: _Optional[str] = ..., start: _Optional[_Union[_date_pb2.Date, _Mapping]] = ..., finish: _Optional[_Union[_date_pb2.Date, _Mapping]] = ...) -> None: ...

class Move(_message.Message):
    __slots__ = ("id", "item", "from_state", "to_state", "from_project", "to_project", "old_ref", "by", "reason", "evidence", "at", "undo_of")
    ID_FIELD_NUMBER: _ClassVar[int]
    ITEM_FIELD_NUMBER: _ClassVar[int]
    FROM_STATE_FIELD_NUMBER: _ClassVar[int]
    TO_STATE_FIELD_NUMBER: _ClassVar[int]
    FROM_PROJECT_FIELD_NUMBER: _ClassVar[int]
    TO_PROJECT_FIELD_NUMBER: _ClassVar[int]
    OLD_REF_FIELD_NUMBER: _ClassVar[int]
    BY_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    EVIDENCE_FIELD_NUMBER: _ClassVar[int]
    AT_FIELD_NUMBER: _ClassVar[int]
    UNDO_OF_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.MoveId
    item: ItemRef
    from_state: State
    to_state: State
    from_project: _ids_pb2.ProjectId
    to_project: _ids_pb2.ProjectId
    old_ref: str
    by: _ids_pb2.MemberId
    reason: str
    evidence: str
    at: _timestamp_pb2.Timestamp
    undo_of: _ids_pb2.MoveId
    def __init__(self, id: _Optional[_Union[_ids_pb2.MoveId, _Mapping]] = ..., item: _Optional[_Union[ItemRef, _Mapping]] = ..., from_state: _Optional[_Union[State, _Mapping]] = ..., to_state: _Optional[_Union[State, _Mapping]] = ..., from_project: _Optional[_Union[_ids_pb2.ProjectId, _Mapping]] = ..., to_project: _Optional[_Union[_ids_pb2.ProjectId, _Mapping]] = ..., old_ref: _Optional[str] = ..., by: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., reason: _Optional[str] = ..., evidence: _Optional[str] = ..., at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., undo_of: _Optional[_Union[_ids_pb2.MoveId, _Mapping]] = ...) -> None: ...
