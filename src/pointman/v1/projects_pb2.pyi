import datetime

from google.api import resource_pb2 as _resource_pb2
from buf.validate import validate_pb2 as _validate_pb2
from google.api import field_behavior_pb2 as _field_behavior_pb2
from google.protobuf import duration_pb2 as _duration_pb2
from google.protobuf import struct_pb2 as _struct_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from google.type import date_pb2 as _date_pb2
from pointman.v1 import ids_pb2 as _ids_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import text_pb2 as _text_pb2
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

class Hill(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    HILL_UNSPECIFIED: _ClassVar[Hill]
    HILL_UPHILL: _ClassVar[Hill]
    HILL_CREST: _ClassVar[Hill]
    HILL_DOWNHILL: _ClassVar[Hill]

class Attention(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    ATTENTION_UNSPECIFIED: _ClassVar[Attention]
    ATTENTION_HELD: _ClassVar[Attention]
    ATTENTION_BLOCKED: _ClassVar[Attention]
    ATTENTION_WAITING: _ClassVar[Attention]
    ATTENTION_STALE: _ClassVar[Attention]
    ATTENTION_WORKING: _ClassVar[Attention]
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
HILL_UNSPECIFIED: Hill
HILL_UPHILL: Hill
HILL_CREST: Hill
HILL_DOWNHILL: Hill
ATTENTION_UNSPECIFIED: Attention
ATTENTION_HELD: Attention
ATTENTION_BLOCKED: Attention
ATTENTION_WAITING: Attention
ATTENTION_STALE: Attention
ATTENTION_WORKING: Attention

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
    __slots__ = ("title", "body", "kind", "state", "outcome", "owner", "doers", "reviewers", "labels", "needs", "relates", "links", "done_when", "start", "target", "deadline", "why", "created_at", "updated_at", "closed_at", "thread", "revision", "held", "slug", "appetite", "hill", "x", "attention", "ready", "working", "post_count", "started_at", "body_refs")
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
    HELD_FIELD_NUMBER: _ClassVar[int]
    SLUG_FIELD_NUMBER: _ClassVar[int]
    APPETITE_FIELD_NUMBER: _ClassVar[int]
    HILL_FIELD_NUMBER: _ClassVar[int]
    X_FIELD_NUMBER: _ClassVar[int]
    ATTENTION_FIELD_NUMBER: _ClassVar[int]
    READY_FIELD_NUMBER: _ClassVar[int]
    WORKING_FIELD_NUMBER: _ClassVar[int]
    POST_COUNT_FIELD_NUMBER: _ClassVar[int]
    STARTED_AT_FIELD_NUMBER: _ClassVar[int]
    BODY_REFS_FIELD_NUMBER: _ClassVar[int]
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
    held: str
    slug: str
    appetite: str
    hill: Hill
    x: _struct_pb2.Struct
    attention: _containers.RepeatedScalarFieldContainer[Attention]
    ready: bool
    working: _containers.RepeatedCompositeFieldContainer[_ids_pb2.MemberId]
    post_count: int
    started_at: _timestamp_pb2.Timestamp
    body_refs: _containers.RepeatedCompositeFieldContainer[_text_pb2.TextRef]
    def __init__(self, title: _Optional[str] = ..., body: _Optional[str] = ..., kind: _Optional[str] = ..., state: _Optional[_Union[State, _Mapping]] = ..., outcome: _Optional[_Union[Outcome, str]] = ..., owner: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., doers: _Optional[_Iterable[_Union[_ids_pb2.MemberId, _Mapping]]] = ..., reviewers: _Optional[_Iterable[_Union[_ids_pb2.MemberId, _Mapping]]] = ..., labels: _Optional[_Iterable[str]] = ..., needs: _Optional[_Iterable[_Union[ItemRef, _Mapping]]] = ..., relates: _Optional[_Iterable[_Union[ItemRef, _Mapping]]] = ..., links: _Optional[_Iterable[str]] = ..., done_when: _Optional[_Iterable[str]] = ..., start: _Optional[_Union[_date_pb2.Date, _Mapping]] = ..., target: _Optional[_Union[_date_pb2.Date, _Mapping]] = ..., deadline: _Optional[_Union[_date_pb2.Date, _Mapping]] = ..., why: _Optional[str] = ..., created_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., updated_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., closed_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., thread: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ..., revision: _Optional[int] = ..., held: _Optional[str] = ..., slug: _Optional[str] = ..., appetite: _Optional[str] = ..., hill: _Optional[_Union[Hill, str]] = ..., x: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ..., attention: _Optional[_Iterable[_Union[Attention, str]]] = ..., ready: _Optional[bool] = ..., working: _Optional[_Iterable[_Union[_ids_pb2.MemberId, _Mapping]]] = ..., post_count: _Optional[int] = ..., started_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., body_refs: _Optional[_Iterable[_Union[_text_pb2.TextRef, _Mapping]]] = ...) -> None: ...

class Progress(_message.Message):
    __slots__ = ("triage", "backlog", "todo", "active", "review", "done", "dropped")
    TRIAGE_FIELD_NUMBER: _ClassVar[int]
    BACKLOG_FIELD_NUMBER: _ClassVar[int]
    TODO_FIELD_NUMBER: _ClassVar[int]
    ACTIVE_FIELD_NUMBER: _ClassVar[int]
    REVIEW_FIELD_NUMBER: _ClassVar[int]
    DONE_FIELD_NUMBER: _ClassVar[int]
    DROPPED_FIELD_NUMBER: _ClassVar[int]
    triage: int
    backlog: int
    todo: int
    active: int
    review: int
    done: int
    dropped: int
    def __init__(self, triage: _Optional[int] = ..., backlog: _Optional[int] = ..., todo: _Optional[int] = ..., active: _Optional[int] = ..., review: _Optional[int] = ..., done: _Optional[int] = ..., dropped: _Optional[int] = ...) -> None: ...

class Initiative(_message.Message):
    __slots__ = ("id", "work", "projects", "goal", "priority", "rank", "progress")
    ID_FIELD_NUMBER: _ClassVar[int]
    WORK_FIELD_NUMBER: _ClassVar[int]
    PROJECTS_FIELD_NUMBER: _ClassVar[int]
    GOAL_FIELD_NUMBER: _ClassVar[int]
    PRIORITY_FIELD_NUMBER: _ClassVar[int]
    RANK_FIELD_NUMBER: _ClassVar[int]
    PROGRESS_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.InitiativeId
    work: Work
    projects: _containers.RepeatedCompositeFieldContainer[_ids_pb2.ProjectId]
    goal: str
    priority: Task.Priority
    rank: str
    progress: Progress
    def __init__(self, id: _Optional[_Union[_ids_pb2.InitiativeId, _Mapping]] = ..., work: _Optional[_Union[Work, _Mapping]] = ..., projects: _Optional[_Iterable[_Union[_ids_pb2.ProjectId, _Mapping]]] = ..., goal: _Optional[str] = ..., priority: _Optional[_Union[Task.Priority, str]] = ..., rank: _Optional[str] = ..., progress: _Optional[_Union[Progress, _Mapping]] = ...) -> None: ...

class Project(_message.Message):
    __slots__ = ("id", "key", "work", "lead", "channel", "goal", "auto", "initiative", "archived_at", "team", "priority", "rank", "progress", "source")
    ID_FIELD_NUMBER: _ClassVar[int]
    KEY_FIELD_NUMBER: _ClassVar[int]
    WORK_FIELD_NUMBER: _ClassVar[int]
    LEAD_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    GOAL_FIELD_NUMBER: _ClassVar[int]
    AUTO_FIELD_NUMBER: _ClassVar[int]
    INITIATIVE_FIELD_NUMBER: _ClassVar[int]
    ARCHIVED_AT_FIELD_NUMBER: _ClassVar[int]
    TEAM_FIELD_NUMBER: _ClassVar[int]
    PRIORITY_FIELD_NUMBER: _ClassVar[int]
    RANK_FIELD_NUMBER: _ClassVar[int]
    PROGRESS_FIELD_NUMBER: _ClassVar[int]
    SOURCE_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.ProjectId
    key: str
    work: Work
    lead: _ids_pb2.MemberId
    channel: _ids_pb2.ChannelId
    goal: str
    auto: bool
    initiative: _ids_pb2.InitiativeId
    archived_at: _timestamp_pb2.Timestamp
    team: str
    priority: Task.Priority
    rank: str
    progress: Progress
    source: ProjectSource
    def __init__(self, id: _Optional[_Union[_ids_pb2.ProjectId, _Mapping]] = ..., key: _Optional[str] = ..., work: _Optional[_Union[Work, _Mapping]] = ..., lead: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., channel: _Optional[_Union[_ids_pb2.ChannelId, _Mapping]] = ..., goal: _Optional[str] = ..., auto: _Optional[bool] = ..., initiative: _Optional[_Union[_ids_pb2.InitiativeId, _Mapping]] = ..., archived_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., team: _Optional[str] = ..., priority: _Optional[_Union[Task.Priority, str]] = ..., rank: _Optional[str] = ..., progress: _Optional[_Union[Progress, _Mapping]] = ..., source: _Optional[_Union[ProjectSource, _Mapping]] = ...) -> None: ...

class ProjectSource(_message.Message):
    __slots__ = ("extension", "open", "target")
    EXTENSION_FIELD_NUMBER: _ClassVar[int]
    OPEN_FIELD_NUMBER: _ClassVar[int]
    TARGET_FIELD_NUMBER: _ClassVar[int]
    extension: str
    open: str
    target: _struct_pb2.Struct
    def __init__(self, extension: _Optional[str] = ..., open: _Optional[str] = ..., target: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ...) -> None: ...

class ProjectSummary(_message.Message):
    __slots__ = ("id", "key", "title", "archived")
    ID_FIELD_NUMBER: _ClassVar[int]
    KEY_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    ARCHIVED_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.ProjectId
    key: str
    title: str
    archived: bool
    def __init__(self, id: _Optional[_Union[_ids_pb2.ProjectId, _Mapping]] = ..., key: _Optional[str] = ..., title: _Optional[str] = ..., archived: _Optional[bool] = ...) -> None: ...

class InitiativeSummary(_message.Message):
    __slots__ = ("id", "ref", "title", "state")
    ID_FIELD_NUMBER: _ClassVar[int]
    REF_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.InitiativeId
    ref: str
    title: str
    state: State
    def __init__(self, id: _Optional[_Union[_ids_pb2.InitiativeId, _Mapping]] = ..., ref: _Optional[str] = ..., title: _Optional[str] = ..., state: _Optional[_Union[State, _Mapping]] = ...) -> None: ...

class MilestoneSummary(_message.Message):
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

class SprintSummary(_message.Message):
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

class Epic(_message.Message):
    __slots__ = ("id", "ref", "past_refs", "project", "work", "milestone", "parent_epic", "sprint", "priority", "estimate", "rank", "progress")
    ID_FIELD_NUMBER: _ClassVar[int]
    REF_FIELD_NUMBER: _ClassVar[int]
    PAST_REFS_FIELD_NUMBER: _ClassVar[int]
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    WORK_FIELD_NUMBER: _ClassVar[int]
    MILESTONE_FIELD_NUMBER: _ClassVar[int]
    PARENT_EPIC_FIELD_NUMBER: _ClassVar[int]
    SPRINT_FIELD_NUMBER: _ClassVar[int]
    PRIORITY_FIELD_NUMBER: _ClassVar[int]
    ESTIMATE_FIELD_NUMBER: _ClassVar[int]
    RANK_FIELD_NUMBER: _ClassVar[int]
    PROGRESS_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.EpicId
    ref: str
    past_refs: _containers.RepeatedScalarFieldContainer[str]
    project: _ids_pb2.ProjectId
    work: Work
    milestone: _ids_pb2.MilestoneId
    parent_epic: _ids_pb2.EpicId
    sprint: _ids_pb2.SprintId
    priority: Task.Priority
    estimate: float
    rank: str
    progress: Progress
    def __init__(self, id: _Optional[_Union[_ids_pb2.EpicId, _Mapping]] = ..., ref: _Optional[str] = ..., past_refs: _Optional[_Iterable[str]] = ..., project: _Optional[_Union[_ids_pb2.ProjectId, _Mapping]] = ..., work: _Optional[_Union[Work, _Mapping]] = ..., milestone: _Optional[_Union[_ids_pb2.MilestoneId, _Mapping]] = ..., parent_epic: _Optional[_Union[_ids_pb2.EpicId, _Mapping]] = ..., sprint: _Optional[_Union[_ids_pb2.SprintId, _Mapping]] = ..., priority: _Optional[_Union[Task.Priority, str]] = ..., estimate: _Optional[float] = ..., rank: _Optional[str] = ..., progress: _Optional[_Union[Progress, _Mapping]] = ...) -> None: ...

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
    __slots__ = ("id", "ref", "past_refs", "project", "epic", "work", "sprint", "milestone", "duplicate_of", "priority", "estimate", "rank", "parent_task")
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
    PARENT_TASK_FIELD_NUMBER: _ClassVar[int]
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
    parent_task: _ids_pb2.TaskId
    def __init__(self, id: _Optional[_Union[_ids_pb2.TaskId, _Mapping]] = ..., ref: _Optional[str] = ..., past_refs: _Optional[_Iterable[str]] = ..., project: _Optional[_Union[_ids_pb2.ProjectId, _Mapping]] = ..., epic: _Optional[_Union[_ids_pb2.EpicId, _Mapping]] = ..., work: _Optional[_Union[Work, _Mapping]] = ..., sprint: _Optional[_Union[_ids_pb2.SprintId, _Mapping]] = ..., milestone: _Optional[_Union[_ids_pb2.MilestoneId, _Mapping]] = ..., duplicate_of: _Optional[_Union[_ids_pb2.TaskId, _Mapping]] = ..., priority: _Optional[_Union[Task.Priority, str]] = ..., estimate: _Optional[float] = ..., rank: _Optional[str] = ..., parent_task: _Optional[_Union[_ids_pb2.TaskId, _Mapping]] = ...) -> None: ...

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
    __slots__ = ("id", "project", "title", "target", "deadline", "slug", "why", "body")
    ID_FIELD_NUMBER: _ClassVar[int]
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    TARGET_FIELD_NUMBER: _ClassVar[int]
    DEADLINE_FIELD_NUMBER: _ClassVar[int]
    SLUG_FIELD_NUMBER: _ClassVar[int]
    WHY_FIELD_NUMBER: _ClassVar[int]
    BODY_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.MilestoneId
    project: _ids_pb2.ProjectId
    title: str
    target: _date_pb2.Date
    deadline: _date_pb2.Date
    slug: str
    why: str
    body: str
    def __init__(self, id: _Optional[_Union[_ids_pb2.MilestoneId, _Mapping]] = ..., project: _Optional[_Union[_ids_pb2.ProjectId, _Mapping]] = ..., title: _Optional[str] = ..., target: _Optional[_Union[_date_pb2.Date, _Mapping]] = ..., deadline: _Optional[_Union[_date_pb2.Date, _Mapping]] = ..., slug: _Optional[str] = ..., why: _Optional[str] = ..., body: _Optional[str] = ...) -> None: ...

class Sprint(_message.Message):
    __slots__ = ("id", "name", "start", "finish", "team")
    ID_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    START_FIELD_NUMBER: _ClassVar[int]
    FINISH_FIELD_NUMBER: _ClassVar[int]
    TEAM_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.SprintId
    name: str
    start: _date_pb2.Date
    finish: _date_pb2.Date
    team: str
    def __init__(self, id: _Optional[_Union[_ids_pb2.SprintId, _Mapping]] = ..., name: _Optional[str] = ..., start: _Optional[_Union[_date_pb2.Date, _Mapping]] = ..., finish: _Optional[_Union[_date_pb2.Date, _Mapping]] = ..., team: _Optional[str] = ...) -> None: ...

class Move(_message.Message):
    __slots__ = ("id", "item", "from_state", "to_state", "from_project", "to_project", "old_ref", "by", "reason", "evidence", "at", "undo_of", "undone_at", "event", "detail")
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
    UNDONE_AT_FIELD_NUMBER: _ClassVar[int]
    EVENT_FIELD_NUMBER: _ClassVar[int]
    DETAIL_FIELD_NUMBER: _ClassVar[int]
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
    undone_at: _timestamp_pb2.Timestamp
    event: str
    detail: _struct_pb2.Struct
    def __init__(self, id: _Optional[_Union[_ids_pb2.MoveId, _Mapping]] = ..., item: _Optional[_Union[ItemRef, _Mapping]] = ..., from_state: _Optional[_Union[State, _Mapping]] = ..., to_state: _Optional[_Union[State, _Mapping]] = ..., from_project: _Optional[_Union[_ids_pb2.ProjectId, _Mapping]] = ..., to_project: _Optional[_Union[_ids_pb2.ProjectId, _Mapping]] = ..., old_ref: _Optional[str] = ..., by: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., reason: _Optional[str] = ..., evidence: _Optional[str] = ..., at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., undo_of: _Optional[_Union[_ids_pb2.MoveId, _Mapping]] = ..., undone_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., event: _Optional[str] = ..., detail: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ...) -> None: ...

class ProjectFile(_message.Message):
    __slots__ = ("key", "text", "revision")
    KEY_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    key: str
    text: str
    revision: int
    def __init__(self, key: _Optional[str] = ..., text: _Optional[str] = ..., revision: _Optional[int] = ...) -> None: ...

class WorkspaceFile(_message.Message):
    __slots__ = ("text", "revision")
    TEXT_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    text: str
    revision: int
    def __init__(self, text: _Optional[str] = ..., revision: _Optional[int] = ...) -> None: ...

class FileChange(_message.Message):
    __slots__ = ("op", "ref", "slug", "name", "level", "to", "outcome", "fields", "sprints")
    class Op(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        OP_UNSPECIFIED: _ClassVar[FileChange.Op]
        OP_CREATE: _ClassVar[FileChange.Op]
        OP_UPDATE: _ClassVar[FileChange.Op]
        OP_MOVE: _ClassVar[FileChange.Op]
        OP_DROP: _ClassVar[FileChange.Op]
        OP_MILESTONE_CREATE: _ClassVar[FileChange.Op]
        OP_MILESTONE_UPDATE: _ClassVar[FileChange.Op]
        OP_MILESTONE_DELETE: _ClassVar[FileChange.Op]
        OP_KIND_SET: _ClassVar[FileChange.Op]
        OP_KIND_REMOVE: _ClassVar[FileChange.Op]
        OP_TEAM_SET: _ClassVar[FileChange.Op]
        OP_TEAM_REMOVE: _ClassVar[FileChange.Op]
        OP_SPRINTS_REDATE: _ClassVar[FileChange.Op]
    OP_UNSPECIFIED: FileChange.Op
    OP_CREATE: FileChange.Op
    OP_UPDATE: FileChange.Op
    OP_MOVE: FileChange.Op
    OP_DROP: FileChange.Op
    OP_MILESTONE_CREATE: FileChange.Op
    OP_MILESTONE_UPDATE: FileChange.Op
    OP_MILESTONE_DELETE: FileChange.Op
    OP_KIND_SET: FileChange.Op
    OP_KIND_REMOVE: FileChange.Op
    OP_TEAM_SET: FileChange.Op
    OP_TEAM_REMOVE: FileChange.Op
    OP_SPRINTS_REDATE: FileChange.Op
    OP_FIELD_NUMBER: _ClassVar[int]
    REF_FIELD_NUMBER: _ClassVar[int]
    SLUG_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    LEVEL_FIELD_NUMBER: _ClassVar[int]
    TO_FIELD_NUMBER: _ClassVar[int]
    OUTCOME_FIELD_NUMBER: _ClassVar[int]
    FIELDS_FIELD_NUMBER: _ClassVar[int]
    SPRINTS_FIELD_NUMBER: _ClassVar[int]
    op: FileChange.Op
    ref: str
    slug: str
    name: str
    level: Kind.Level
    to: str
    outcome: Outcome
    fields: _struct_pb2.Struct
    sprints: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, op: _Optional[_Union[FileChange.Op, str]] = ..., ref: _Optional[str] = ..., slug: _Optional[str] = ..., name: _Optional[str] = ..., level: _Optional[_Union[Kind.Level, str]] = ..., to: _Optional[str] = ..., outcome: _Optional[_Union[Outcome, str]] = ..., fields: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ..., sprints: _Optional[_Iterable[str]] = ...) -> None: ...
