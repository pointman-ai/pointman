import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.api import field_behavior_pb2 as _field_behavior_pb2
from google.api import resource_pb2 as _resource_pb2
from google.protobuf import struct_pb2 as _struct_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import ids_pb2 as _ids_pb2
from pointman.v1 import options_pb2 as _options_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class WorkflowTriggerKind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    WORKFLOW_TRIGGER_KIND_UNSPECIFIED: _ClassVar[WorkflowTriggerKind]
    WORKFLOW_TRIGGER_KIND_WEBHOOK: _ClassVar[WorkflowTriggerKind]
    WORKFLOW_TRIGGER_KIND_CANARY: _ClassVar[WorkflowTriggerKind]
    WORKFLOW_TRIGGER_KIND_SCHEDULE: _ClassVar[WorkflowTriggerKind]
    WORKFLOW_TRIGGER_KIND_EVENT: _ClassVar[WorkflowTriggerKind]
    WORKFLOW_TRIGGER_KIND_MANUAL: _ClassVar[WorkflowTriggerKind]

class WorkflowStepKind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    WORKFLOW_STEP_KIND_UNSPECIFIED: _ClassVar[WorkflowStepKind]
    WORKFLOW_STEP_KIND_POST: _ClassVar[WorkflowStepKind]
    WORKFLOW_STEP_KIND_WAKE: _ClassVar[WorkflowStepKind]
    WORKFLOW_STEP_KIND_PANEL: _ClassVar[WorkflowStepKind]
    WORKFLOW_STEP_KIND_NEEDS_YOU: _ClassVar[WorkflowStepKind]
    WORKFLOW_STEP_KIND_ASK: _ClassVar[WorkflowStepKind]
    WORKFLOW_STEP_KIND_WAIT: _ClassVar[WorkflowStepKind]
    WORKFLOW_STEP_KIND_STOP: _ClassVar[WorkflowStepKind]
WORKFLOW_TRIGGER_KIND_UNSPECIFIED: WorkflowTriggerKind
WORKFLOW_TRIGGER_KIND_WEBHOOK: WorkflowTriggerKind
WORKFLOW_TRIGGER_KIND_CANARY: WorkflowTriggerKind
WORKFLOW_TRIGGER_KIND_SCHEDULE: WorkflowTriggerKind
WORKFLOW_TRIGGER_KIND_EVENT: WorkflowTriggerKind
WORKFLOW_TRIGGER_KIND_MANUAL: WorkflowTriggerKind
WORKFLOW_STEP_KIND_UNSPECIFIED: WorkflowStepKind
WORKFLOW_STEP_KIND_POST: WorkflowStepKind
WORKFLOW_STEP_KIND_WAKE: WorkflowStepKind
WORKFLOW_STEP_KIND_PANEL: WorkflowStepKind
WORKFLOW_STEP_KIND_NEEDS_YOU: WorkflowStepKind
WORKFLOW_STEP_KIND_ASK: WorkflowStepKind
WORKFLOW_STEP_KIND_WAIT: WorkflowStepKind
WORKFLOW_STEP_KIND_STOP: WorkflowStepKind

class WorkflowRef(_message.Message):
    __slots__ = ("id", "name")
    ID_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.WorkflowId
    name: str
    def __init__(self, id: _Optional[_Union[_ids_pb2.WorkflowId, _Mapping]] = ..., name: _Optional[str] = ...) -> None: ...

class Workflow(_message.Message):
    __slots__ = ("id", "name", "title", "on", "trigger", "revision", "live_revision", "has_secret", "updated_at", "last_run", "last_run_at", "rejected_revision", "manual", "switched_on_by", "archived_at")
    ID_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    ON_FIELD_NUMBER: _ClassVar[int]
    TRIGGER_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    LIVE_REVISION_FIELD_NUMBER: _ClassVar[int]
    HAS_SECRET_FIELD_NUMBER: _ClassVar[int]
    UPDATED_AT_FIELD_NUMBER: _ClassVar[int]
    LAST_RUN_FIELD_NUMBER: _ClassVar[int]
    LAST_RUN_AT_FIELD_NUMBER: _ClassVar[int]
    REJECTED_REVISION_FIELD_NUMBER: _ClassVar[int]
    MANUAL_FIELD_NUMBER: _ClassVar[int]
    SWITCHED_ON_BY_FIELD_NUMBER: _ClassVar[int]
    ARCHIVED_AT_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.WorkflowId
    name: str
    title: str
    on: bool
    trigger: WorkflowTriggerKind
    revision: int
    live_revision: int
    has_secret: bool
    updated_at: _timestamp_pb2.Timestamp
    last_run: WorkflowRun.State
    last_run_at: _timestamp_pb2.Timestamp
    rejected_revision: int
    manual: WorkflowManualStart
    switched_on_by: _ids_pb2.MemberId
    archived_at: _timestamp_pb2.Timestamp
    def __init__(self, id: _Optional[_Union[_ids_pb2.WorkflowId, _Mapping]] = ..., name: _Optional[str] = ..., title: _Optional[str] = ..., on: _Optional[bool] = ..., trigger: _Optional[_Union[WorkflowTriggerKind, str]] = ..., revision: _Optional[int] = ..., live_revision: _Optional[int] = ..., has_secret: _Optional[bool] = ..., updated_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., last_run: _Optional[_Union[WorkflowRun.State, str]] = ..., last_run_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., rejected_revision: _Optional[int] = ..., manual: _Optional[_Union[WorkflowManualStart, _Mapping]] = ..., switched_on_by: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., archived_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...

class WorkflowManualStart(_message.Message):
    __slots__ = ("inputs", "starters", "can_start")
    class Input(_message.Message):
        __slots__ = ("name", "type", "required", "help")
        class Type(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
            __slots__ = ()
            TYPE_UNSPECIFIED: _ClassVar[WorkflowManualStart.Input.Type]
            TYPE_TEXT: _ClassVar[WorkflowManualStart.Input.Type]
            TYPE_NUMBER: _ClassVar[WorkflowManualStart.Input.Type]
            TYPE_BOOL: _ClassVar[WorkflowManualStart.Input.Type]
        TYPE_UNSPECIFIED: WorkflowManualStart.Input.Type
        TYPE_TEXT: WorkflowManualStart.Input.Type
        TYPE_NUMBER: WorkflowManualStart.Input.Type
        TYPE_BOOL: WorkflowManualStart.Input.Type
        NAME_FIELD_NUMBER: _ClassVar[int]
        TYPE_FIELD_NUMBER: _ClassVar[int]
        REQUIRED_FIELD_NUMBER: _ClassVar[int]
        HELP_FIELD_NUMBER: _ClassVar[int]
        name: str
        type: WorkflowManualStart.Input.Type
        required: bool
        help: str
        def __init__(self, name: _Optional[str] = ..., type: _Optional[_Union[WorkflowManualStart.Input.Type, str]] = ..., required: _Optional[bool] = ..., help: _Optional[str] = ...) -> None: ...
    INPUTS_FIELD_NUMBER: _ClassVar[int]
    STARTERS_FIELD_NUMBER: _ClassVar[int]
    CAN_START_FIELD_NUMBER: _ClassVar[int]
    inputs: _containers.RepeatedCompositeFieldContainer[WorkflowManualStart.Input]
    starters: _containers.RepeatedCompositeFieldContainer[_ids_pb2.MemberId]
    can_start: bool
    def __init__(self, inputs: _Optional[_Iterable[_Union[WorkflowManualStart.Input, _Mapping]]] = ..., starters: _Optional[_Iterable[_Union[_ids_pb2.MemberId, _Mapping]]] = ..., can_start: _Optional[bool] = ...) -> None: ...

class WorkflowSummary(_message.Message):
    __slots__ = ("id", "name", "title", "on", "draft", "last_run", "last_run_at")
    ID_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    ON_FIELD_NUMBER: _ClassVar[int]
    DRAFT_FIELD_NUMBER: _ClassVar[int]
    LAST_RUN_FIELD_NUMBER: _ClassVar[int]
    LAST_RUN_AT_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.WorkflowId
    name: str
    title: str
    on: bool
    draft: bool
    last_run: WorkflowRun.State
    last_run_at: _timestamp_pb2.Timestamp
    def __init__(self, id: _Optional[_Union[_ids_pb2.WorkflowId, _Mapping]] = ..., name: _Optional[str] = ..., title: _Optional[str] = ..., on: _Optional[bool] = ..., draft: _Optional[bool] = ..., last_run: _Optional[_Union[WorkflowRun.State, str]] = ..., last_run_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...

class WorkflowRunSummary(_message.Message):
    __slots__ = ("id", "workflow", "title", "state", "at")
    ID_FIELD_NUMBER: _ClassVar[int]
    WORKFLOW_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    AT_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.WorkflowRunId
    workflow: _ids_pb2.WorkflowId
    title: str
    state: WorkflowRun.State
    at: _timestamp_pb2.Timestamp
    def __init__(self, id: _Optional[_Union[_ids_pb2.WorkflowRunId, _Mapping]] = ..., workflow: _Optional[_Union[_ids_pb2.WorkflowId, _Mapping]] = ..., title: _Optional[str] = ..., state: _Optional[_Union[WorkflowRun.State, str]] = ..., at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...

class WorkflowFile(_message.Message):
    __slots__ = ("revision", "text", "saved_by")
    REVISION_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    SAVED_BY_FIELD_NUMBER: _ClassVar[int]
    revision: int
    text: str
    saved_by: _ids_pb2.MemberId
    def __init__(self, revision: _Optional[int] = ..., text: _Optional[str] = ..., saved_by: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ...) -> None: ...

class WorkflowSchema(_message.Message):
    __slots__ = ("triggers", "steps", "tests", "board_events", "nodes")
    class Field(_message.Message):
        __slots__ = ("name", "required", "help")
        NAME_FIELD_NUMBER: _ClassVar[int]
        REQUIRED_FIELD_NUMBER: _ClassVar[int]
        HELP_FIELD_NUMBER: _ClassVar[int]
        name: str
        required: bool
        help: str
        def __init__(self, name: _Optional[str] = ..., required: _Optional[bool] = ..., help: _Optional[str] = ...) -> None: ...
    class Trigger(_message.Message):
        __slots__ = ("kind", "fields", "gives")
        KIND_FIELD_NUMBER: _ClassVar[int]
        FIELDS_FIELD_NUMBER: _ClassVar[int]
        GIVES_FIELD_NUMBER: _ClassVar[int]
        kind: WorkflowTriggerKind
        fields: _containers.RepeatedCompositeFieldContainer[WorkflowSchema.Field]
        gives: _containers.RepeatedScalarFieldContainer[str]
        def __init__(self, kind: _Optional[_Union[WorkflowTriggerKind, str]] = ..., fields: _Optional[_Iterable[_Union[WorkflowSchema.Field, _Mapping]]] = ..., gives: _Optional[_Iterable[str]] = ...) -> None: ...
    class Step(_message.Message):
        __slots__ = ("kind", "fields", "gives")
        KIND_FIELD_NUMBER: _ClassVar[int]
        FIELDS_FIELD_NUMBER: _ClassVar[int]
        GIVES_FIELD_NUMBER: _ClassVar[int]
        kind: WorkflowStepKind
        fields: _containers.RepeatedCompositeFieldContainer[WorkflowSchema.Field]
        gives: _containers.RepeatedScalarFieldContainer[str]
        def __init__(self, kind: _Optional[_Union[WorkflowStepKind, str]] = ..., fields: _Optional[_Iterable[_Union[WorkflowSchema.Field, _Mapping]]] = ..., gives: _Optional[_Iterable[str]] = ...) -> None: ...
    class NodeKind(_message.Message):
        __slots__ = ("kind", "ports", "pure", "example", "help")
        KIND_FIELD_NUMBER: _ClassVar[int]
        PORTS_FIELD_NUMBER: _ClassVar[int]
        PURE_FIELD_NUMBER: _ClassVar[int]
        EXAMPLE_FIELD_NUMBER: _ClassVar[int]
        HELP_FIELD_NUMBER: _ClassVar[int]
        kind: str
        ports: _containers.RepeatedCompositeFieldContainer[WorkflowPort]
        pure: bool
        example: str
        help: str
        def __init__(self, kind: _Optional[str] = ..., ports: _Optional[_Iterable[_Union[WorkflowPort, _Mapping]]] = ..., pure: _Optional[bool] = ..., example: _Optional[str] = ..., help: _Optional[str] = ...) -> None: ...
    TRIGGERS_FIELD_NUMBER: _ClassVar[int]
    STEPS_FIELD_NUMBER: _ClassVar[int]
    TESTS_FIELD_NUMBER: _ClassVar[int]
    BOARD_EVENTS_FIELD_NUMBER: _ClassVar[int]
    NODES_FIELD_NUMBER: _ClassVar[int]
    triggers: _containers.RepeatedCompositeFieldContainer[WorkflowSchema.Trigger]
    steps: _containers.RepeatedCompositeFieldContainer[WorkflowSchema.Step]
    tests: _containers.RepeatedScalarFieldContainer[str]
    board_events: _containers.RepeatedScalarFieldContainer[str]
    nodes: _containers.RepeatedCompositeFieldContainer[WorkflowSchema.NodeKind]
    def __init__(self, triggers: _Optional[_Iterable[_Union[WorkflowSchema.Trigger, _Mapping]]] = ..., steps: _Optional[_Iterable[_Union[WorkflowSchema.Step, _Mapping]]] = ..., tests: _Optional[_Iterable[str]] = ..., board_events: _Optional[_Iterable[str]] = ..., nodes: _Optional[_Iterable[_Union[WorkflowSchema.NodeKind, _Mapping]]] = ...) -> None: ...

class WorkflowGraph(_message.Message):
    __slots__ = ("nodes", "wires")
    class Node(_message.Message):
        __slots__ = ("id", "kind")
        ID_FIELD_NUMBER: _ClassVar[int]
        KIND_FIELD_NUMBER: _ClassVar[int]
        WITH_FIELD_NUMBER: _ClassVar[int]
        id: str
        kind: str
        def __init__(self, id: _Optional[str] = ..., kind: _Optional[str] = ..., **kwargs) -> None: ...
    class Wire(_message.Message):
        __slots__ = ("to", "data", "derived")
        FROM_FIELD_NUMBER: _ClassVar[int]
        TO_FIELD_NUMBER: _ClassVar[int]
        DATA_FIELD_NUMBER: _ClassVar[int]
        DERIVED_FIELD_NUMBER: _ClassVar[int]
        to: str
        data: bool
        derived: bool
        def __init__(self, to: _Optional[str] = ..., data: _Optional[bool] = ..., derived: _Optional[bool] = ..., **kwargs) -> None: ...
    class WireValue(_message.Message):
        __slots__ = ("wire", "iteration", "value")
        WIRE_FIELD_NUMBER: _ClassVar[int]
        ITERATION_FIELD_NUMBER: _ClassVar[int]
        VALUE_FIELD_NUMBER: _ClassVar[int]
        wire: WorkflowGraph.Wire
        iteration: int
        value: _struct_pb2.Value
        def __init__(self, wire: _Optional[_Union[WorkflowGraph.Wire, _Mapping]] = ..., iteration: _Optional[int] = ..., value: _Optional[_Union[_struct_pb2.Value, _Mapping]] = ...) -> None: ...
    class NodeOutcome(_message.Message):
        __slots__ = ("node", "iteration", "outcome")
        NODE_FIELD_NUMBER: _ClassVar[int]
        ITERATION_FIELD_NUMBER: _ClassVar[int]
        OUTCOME_FIELD_NUMBER: _ClassVar[int]
        node: str
        iteration: int
        outcome: str
        def __init__(self, node: _Optional[str] = ..., iteration: _Optional[int] = ..., outcome: _Optional[str] = ...) -> None: ...
    NODES_FIELD_NUMBER: _ClassVar[int]
    WIRES_FIELD_NUMBER: _ClassVar[int]
    nodes: _containers.RepeatedCompositeFieldContainer[WorkflowGraph.Node]
    wires: _containers.RepeatedCompositeFieldContainer[WorkflowGraph.Wire]
    def __init__(self, nodes: _Optional[_Iterable[_Union[WorkflowGraph.Node, _Mapping]]] = ..., wires: _Optional[_Iterable[_Union[WorkflowGraph.Wire, _Mapping]]] = ...) -> None: ...

class WorkflowPort(_message.Message):
    __slots__ = ("name", "out", "order", "type", "required", "literal_only", "help")
    NAME_FIELD_NUMBER: _ClassVar[int]
    OUT_FIELD_NUMBER: _ClassVar[int]
    ORDER_FIELD_NUMBER: _ClassVar[int]
    TYPE_FIELD_NUMBER: _ClassVar[int]
    REQUIRED_FIELD_NUMBER: _ClassVar[int]
    LITERAL_ONLY_FIELD_NUMBER: _ClassVar[int]
    HELP_FIELD_NUMBER: _ClassVar[int]
    name: str
    out: bool
    order: bool
    type: str
    required: bool
    literal_only: bool
    help: str
    def __init__(self, name: _Optional[str] = ..., out: _Optional[bool] = ..., order: _Optional[bool] = ..., type: _Optional[str] = ..., required: _Optional[bool] = ..., literal_only: _Optional[bool] = ..., help: _Optional[str] = ...) -> None: ...

class WorkflowDiff(_message.Message):
    __slots__ = ("against", "nodes_added", "nodes_removed", "nodes_changed", "wires_added", "wires_removed")
    AGAINST_FIELD_NUMBER: _ClassVar[int]
    NODES_ADDED_FIELD_NUMBER: _ClassVar[int]
    NODES_REMOVED_FIELD_NUMBER: _ClassVar[int]
    NODES_CHANGED_FIELD_NUMBER: _ClassVar[int]
    WIRES_ADDED_FIELD_NUMBER: _ClassVar[int]
    WIRES_REMOVED_FIELD_NUMBER: _ClassVar[int]
    against: int
    nodes_added: _containers.RepeatedCompositeFieldContainer[WorkflowGraph.Node]
    nodes_removed: _containers.RepeatedCompositeFieldContainer[WorkflowGraph.Node]
    nodes_changed: _containers.RepeatedCompositeFieldContainer[WorkflowGraph.Node]
    wires_added: _containers.RepeatedCompositeFieldContainer[WorkflowGraph.Wire]
    wires_removed: _containers.RepeatedCompositeFieldContainer[WorkflowGraph.Wire]
    def __init__(self, against: _Optional[int] = ..., nodes_added: _Optional[_Iterable[_Union[WorkflowGraph.Node, _Mapping]]] = ..., nodes_removed: _Optional[_Iterable[_Union[WorkflowGraph.Node, _Mapping]]] = ..., nodes_changed: _Optional[_Iterable[_Union[WorkflowGraph.Node, _Mapping]]] = ..., wires_added: _Optional[_Iterable[_Union[WorkflowGraph.Wire, _Mapping]]] = ..., wires_removed: _Optional[_Iterable[_Union[WorkflowGraph.Wire, _Mapping]]] = ...) -> None: ...

class WorkflowProblem(_message.Message):
    __slots__ = ("code", "at", "message", "fix", "warning")
    CODE_FIELD_NUMBER: _ClassVar[int]
    AT_FIELD_NUMBER: _ClassVar[int]
    MESSAGE_FIELD_NUMBER: _ClassVar[int]
    FIX_FIELD_NUMBER: _ClassVar[int]
    WARNING_FIELD_NUMBER: _ClassVar[int]
    code: str
    at: str
    message: str
    fix: str
    warning: bool
    def __init__(self, code: _Optional[str] = ..., at: _Optional[str] = ..., message: _Optional[str] = ..., fix: _Optional[str] = ..., warning: _Optional[bool] = ...) -> None: ...

class WorkflowSteps(_message.Message):
    __slots__ = ("name", "on", "trigger", "steps")
    class Step(_message.Message):
        __slots__ = ("id", "kind", "conditions", "after")
        ID_FIELD_NUMBER: _ClassVar[int]
        KIND_FIELD_NUMBER: _ClassVar[int]
        WITH_FIELD_NUMBER: _ClassVar[int]
        CONDITIONS_FIELD_NUMBER: _ClassVar[int]
        AFTER_FIELD_NUMBER: _ClassVar[int]
        id: str
        kind: str
        conditions: _containers.RepeatedCompositeFieldContainer[_struct_pb2.Struct]
        after: str
        def __init__(self, id: _Optional[str] = ..., kind: _Optional[str] = ..., conditions: _Optional[_Iterable[_Union[_struct_pb2.Struct, _Mapping]]] = ..., after: _Optional[str] = ..., **kwargs) -> None: ...
    NAME_FIELD_NUMBER: _ClassVar[int]
    ON_FIELD_NUMBER: _ClassVar[int]
    TRIGGER_FIELD_NUMBER: _ClassVar[int]
    STEPS_FIELD_NUMBER: _ClassVar[int]
    name: str
    on: bool
    trigger: WorkflowSteps.Step
    steps: _containers.RepeatedCompositeFieldContainer[WorkflowSteps.Step]
    def __init__(self, name: _Optional[str] = ..., on: _Optional[bool] = ..., trigger: _Optional[_Union[WorkflowSteps.Step, _Mapping]] = ..., steps: _Optional[_Iterable[_Union[WorkflowSteps.Step, _Mapping]]] = ...) -> None: ...

class WorkflowLayout(_message.Message):
    __slots__ = ("nodes", "updated_by", "updated_at")
    class NodesEntry(_message.Message):
        __slots__ = ("key", "value")
        KEY_FIELD_NUMBER: _ClassVar[int]
        VALUE_FIELD_NUMBER: _ClassVar[int]
        key: str
        value: WorkflowLayout.Point
        def __init__(self, key: _Optional[str] = ..., value: _Optional[_Union[WorkflowLayout.Point, _Mapping]] = ...) -> None: ...
    class Point(_message.Message):
        __slots__ = ("x", "y")
        X_FIELD_NUMBER: _ClassVar[int]
        Y_FIELD_NUMBER: _ClassVar[int]
        x: float
        y: float
        def __init__(self, x: _Optional[float] = ..., y: _Optional[float] = ...) -> None: ...
    NODES_FIELD_NUMBER: _ClassVar[int]
    UPDATED_BY_FIELD_NUMBER: _ClassVar[int]
    UPDATED_AT_FIELD_NUMBER: _ClassVar[int]
    nodes: _containers.MessageMap[str, WorkflowLayout.Point]
    updated_by: _ids_pb2.MemberId
    updated_at: _timestamp_pb2.Timestamp
    def __init__(self, nodes: _Optional[_Mapping[str, WorkflowLayout.Point]] = ..., updated_by: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., updated_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...

class WorkflowSecret(_message.Message):
    __slots__ = ("secret", "url")
    SECRET_FIELD_NUMBER: _ClassVar[int]
    URL_FIELD_NUMBER: _ClassVar[int]
    secret: str
    url: str
    def __init__(self, secret: _Optional[str] = ..., url: _Optional[str] = ...) -> None: ...

class WorkflowSenderKey(_message.Message):
    __slots__ = ("key", "set")
    KEY_FIELD_NUMBER: _ClassVar[int]
    SET_FIELD_NUMBER: _ClassVar[int]
    key: str
    set: bool
    def __init__(self, key: _Optional[str] = ..., set: _Optional[bool] = ...) -> None: ...

class WorkflowEvent(_message.Message):
    __slots__ = ("id", "at", "matched", "run", "event")
    ID_FIELD_NUMBER: _ClassVar[int]
    AT_FIELD_NUMBER: _ClassVar[int]
    MATCHED_FIELD_NUMBER: _ClassVar[int]
    RUN_FIELD_NUMBER: _ClassVar[int]
    EVENT_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.WorkflowEventId
    at: _timestamp_pb2.Timestamp
    matched: bool
    run: _ids_pb2.WorkflowRunId
    event: _struct_pb2.Struct
    def __init__(self, id: _Optional[_Union[_ids_pb2.WorkflowEventId, _Mapping]] = ..., at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., matched: _Optional[bool] = ..., run: _Optional[_Union[_ids_pb2.WorkflowRunId, _Mapping]] = ..., event: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ...) -> None: ...

class WorkflowRun(_message.Message):
    __slots__ = ("id", "state", "step", "revision", "started_at", "updated_at", "error", "skipped", "waiting", "log", "event", "wires", "nodes", "acts_as")
    class State(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STATE_UNSPECIFIED: _ClassVar[WorkflowRun.State]
        STATE_QUEUED: _ClassVar[WorkflowRun.State]
        STATE_RUNNING: _ClassVar[WorkflowRun.State]
        STATE_WAITING: _ClassVar[WorkflowRun.State]
        STATE_DONE: _ClassVar[WorkflowRun.State]
        STATE_FAILED: _ClassVar[WorkflowRun.State]
    STATE_UNSPECIFIED: WorkflowRun.State
    STATE_QUEUED: WorkflowRun.State
    STATE_RUNNING: WorkflowRun.State
    STATE_WAITING: WorkflowRun.State
    STATE_DONE: WorkflowRun.State
    STATE_FAILED: WorkflowRun.State
    class Wait(_message.Message):
        __slots__ = ("step", "ask", "reply", "until")
        STEP_FIELD_NUMBER: _ClassVar[int]
        ASK_FIELD_NUMBER: _ClassVar[int]
        REPLY_FIELD_NUMBER: _ClassVar[int]
        FROM_FIELD_NUMBER: _ClassVar[int]
        UNTIL_FIELD_NUMBER: _ClassVar[int]
        step: str
        ask: _ids_pb2.PostId
        reply: _ids_pb2.PostId
        until: _timestamp_pb2.Timestamp
        def __init__(self, step: _Optional[str] = ..., ask: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ..., reply: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ..., until: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., **kwargs) -> None: ...
    class Ran(_message.Message):
        __slots__ = ("step", "kind", "at", "did", "error")
        STEP_FIELD_NUMBER: _ClassVar[int]
        KIND_FIELD_NUMBER: _ClassVar[int]
        AT_FIELD_NUMBER: _ClassVar[int]
        DID_FIELD_NUMBER: _ClassVar[int]
        ERROR_FIELD_NUMBER: _ClassVar[int]
        step: str
        kind: WorkflowStepKind
        at: _timestamp_pb2.Timestamp
        did: str
        error: str
        def __init__(self, step: _Optional[str] = ..., kind: _Optional[_Union[WorkflowStepKind, str]] = ..., at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., did: _Optional[str] = ..., error: _Optional[str] = ...) -> None: ...
    ID_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    STEP_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    STARTED_AT_FIELD_NUMBER: _ClassVar[int]
    UPDATED_AT_FIELD_NUMBER: _ClassVar[int]
    ERROR_FIELD_NUMBER: _ClassVar[int]
    SKIPPED_FIELD_NUMBER: _ClassVar[int]
    WAITING_FIELD_NUMBER: _ClassVar[int]
    LOG_FIELD_NUMBER: _ClassVar[int]
    EVENT_FIELD_NUMBER: _ClassVar[int]
    WIRES_FIELD_NUMBER: _ClassVar[int]
    NODES_FIELD_NUMBER: _ClassVar[int]
    ACTS_AS_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.WorkflowRunId
    state: WorkflowRun.State
    step: int
    revision: int
    started_at: _timestamp_pb2.Timestamp
    updated_at: _timestamp_pb2.Timestamp
    error: str
    skipped: int
    waiting: WorkflowRun.Wait
    log: _containers.RepeatedCompositeFieldContainer[WorkflowRun.Ran]
    event: _struct_pb2.Struct
    wires: _containers.RepeatedCompositeFieldContainer[WorkflowGraph.WireValue]
    nodes: _containers.RepeatedCompositeFieldContainer[WorkflowGraph.NodeOutcome]
    acts_as: _ids_pb2.MemberId
    def __init__(self, id: _Optional[_Union[_ids_pb2.WorkflowRunId, _Mapping]] = ..., state: _Optional[_Union[WorkflowRun.State, str]] = ..., step: _Optional[int] = ..., revision: _Optional[int] = ..., started_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., updated_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., error: _Optional[str] = ..., skipped: _Optional[int] = ..., waiting: _Optional[_Union[WorkflowRun.Wait, _Mapping]] = ..., log: _Optional[_Iterable[_Union[WorkflowRun.Ran, _Mapping]]] = ..., event: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ..., wires: _Optional[_Iterable[_Union[WorkflowGraph.WireValue, _Mapping]]] = ..., nodes: _Optional[_Iterable[_Union[WorkflowGraph.NodeOutcome, _Mapping]]] = ..., acts_as: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ...) -> None: ...
