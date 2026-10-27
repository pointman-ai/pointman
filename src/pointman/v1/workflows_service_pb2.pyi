from buf.validate import validate_pb2 as _validate_pb2
from google.protobuf import struct_pb2 as _struct_pb2
from pointman.v1 import common_pb2 as _common_pb2
from pointman.v1 import ids_pb2 as _ids_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import people_pb2 as _people_pb2
from pointman.v1 import workflows_pb2 as _workflows_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class ListWorkflowsRequest(_message.Message):
    __slots__ = ("workspace", "archived")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    ARCHIVED_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    archived: bool
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., archived: _Optional[bool] = ...) -> None: ...

class ListWorkflowsResponse(_message.Message):
    __slots__ = ("workflows",)
    WORKFLOWS_FIELD_NUMBER: _ClassVar[int]
    workflows: _containers.RepeatedCompositeFieldContainer[_workflows_pb2.Workflow]
    def __init__(self, workflows: _Optional[_Iterable[_Union[_workflows_pb2.Workflow, _Mapping]]] = ...) -> None: ...

class GetWorkflowRequest(_message.Message):
    __slots__ = ("workspace", "workflow", "revision")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    WORKFLOW_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    workflow: _workflows_pb2.WorkflowRef
    revision: int
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., workflow: _Optional[_Union[_workflows_pb2.WorkflowRef, _Mapping]] = ..., revision: _Optional[int] = ...) -> None: ...

class GetWorkflowResponse(_message.Message):
    __slots__ = ("workflow", "file", "linked", "graph", "diff")
    WORKFLOW_FIELD_NUMBER: _ClassVar[int]
    FILE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    GRAPH_FIELD_NUMBER: _ClassVar[int]
    DIFF_FIELD_NUMBER: _ClassVar[int]
    workflow: _workflows_pb2.Workflow
    file: _workflows_pb2.WorkflowFile
    linked: _common_pb2.Linked
    graph: _workflows_pb2.WorkflowGraph
    diff: _workflows_pb2.WorkflowDiff
    def __init__(self, workflow: _Optional[_Union[_workflows_pb2.Workflow, _Mapping]] = ..., file: _Optional[_Union[_workflows_pb2.WorkflowFile, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., graph: _Optional[_Union[_workflows_pb2.WorkflowGraph, _Mapping]] = ..., diff: _Optional[_Union[_workflows_pb2.WorkflowDiff, _Mapping]] = ...) -> None: ...

class SaveWorkflowRequest(_message.Message):
    __slots__ = ("workspace", "workflow", "text", "revision", "dry_run", "steps")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    WORKFLOW_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    DRY_RUN_FIELD_NUMBER: _ClassVar[int]
    STEPS_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    workflow: _workflows_pb2.WorkflowRef
    text: str
    revision: int
    dry_run: bool
    steps: _workflows_pb2.WorkflowSteps
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., workflow: _Optional[_Union[_workflows_pb2.WorkflowRef, _Mapping]] = ..., text: _Optional[str] = ..., revision: _Optional[int] = ..., dry_run: _Optional[bool] = ..., steps: _Optional[_Union[_workflows_pb2.WorkflowSteps, _Mapping]] = ...) -> None: ...

class SaveWorkflowResponse(_message.Message):
    __slots__ = ("workflow", "draft", "saved", "warnings", "diff")
    WORKFLOW_FIELD_NUMBER: _ClassVar[int]
    DRAFT_FIELD_NUMBER: _ClassVar[int]
    SAVED_FIELD_NUMBER: _ClassVar[int]
    WARNINGS_FIELD_NUMBER: _ClassVar[int]
    DIFF_FIELD_NUMBER: _ClassVar[int]
    workflow: _workflows_pb2.Workflow
    draft: bool
    saved: bool
    warnings: _containers.RepeatedCompositeFieldContainer[_workflows_pb2.WorkflowProblem]
    diff: _workflows_pb2.WorkflowDiff
    def __init__(self, workflow: _Optional[_Union[_workflows_pb2.Workflow, _Mapping]] = ..., draft: _Optional[bool] = ..., saved: _Optional[bool] = ..., warnings: _Optional[_Iterable[_Union[_workflows_pb2.WorkflowProblem, _Mapping]]] = ..., diff: _Optional[_Union[_workflows_pb2.WorkflowDiff, _Mapping]] = ...) -> None: ...

class DeleteWorkflowRequest(_message.Message):
    __slots__ = ("workspace", "workflow")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    WORKFLOW_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    workflow: _workflows_pb2.WorkflowRef
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., workflow: _Optional[_Union[_workflows_pb2.WorkflowRef, _Mapping]] = ...) -> None: ...

class DeleteWorkflowResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class TestWorkflowRequest(_message.Message):
    __slots__ = ("workspace", "workflow", "event", "text")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    WORKFLOW_FIELD_NUMBER: _ClassVar[int]
    EVENT_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    workflow: _workflows_pb2.WorkflowRef
    event: _struct_pb2.Struct
    text: str
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., workflow: _Optional[_Union[_workflows_pb2.WorkflowRef, _Mapping]] = ..., event: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ..., text: _Optional[str] = ...) -> None: ...

class TestWorkflowResponse(_message.Message):
    __slots__ = ("event", "steps", "wires", "nodes")
    class StepPreview(_message.Message):
        __slots__ = ("step", "kind", "would")
        STEP_FIELD_NUMBER: _ClassVar[int]
        KIND_FIELD_NUMBER: _ClassVar[int]
        WOULD_FIELD_NUMBER: _ClassVar[int]
        step: str
        kind: _workflows_pb2.WorkflowStepKind
        would: str
        def __init__(self, step: _Optional[str] = ..., kind: _Optional[_Union[_workflows_pb2.WorkflowStepKind, str]] = ..., would: _Optional[str] = ...) -> None: ...
    EVENT_FIELD_NUMBER: _ClassVar[int]
    STEPS_FIELD_NUMBER: _ClassVar[int]
    WIRES_FIELD_NUMBER: _ClassVar[int]
    NODES_FIELD_NUMBER: _ClassVar[int]
    event: _struct_pb2.Struct
    steps: _containers.RepeatedCompositeFieldContainer[TestWorkflowResponse.StepPreview]
    wires: _containers.RepeatedCompositeFieldContainer[_workflows_pb2.WorkflowGraph.WireValue]
    nodes: _containers.RepeatedCompositeFieldContainer[_workflows_pb2.WorkflowGraph.NodeOutcome]
    def __init__(self, event: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ..., steps: _Optional[_Iterable[_Union[TestWorkflowResponse.StepPreview, _Mapping]]] = ..., wires: _Optional[_Iterable[_Union[_workflows_pb2.WorkflowGraph.WireValue, _Mapping]]] = ..., nodes: _Optional[_Iterable[_Union[_workflows_pb2.WorkflowGraph.NodeOutcome, _Mapping]]] = ...) -> None: ...

class ProposeWorkflowRequest(_message.Message):
    __slots__ = ("workspace", "workflow", "person")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    WORKFLOW_FIELD_NUMBER: _ClassVar[int]
    PERSON_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    workflow: _workflows_pb2.WorkflowRef
    person: _people_pb2.MemberRef
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., workflow: _Optional[_Union[_workflows_pb2.WorkflowRef, _Mapping]] = ..., person: _Optional[_Union[_people_pb2.MemberRef, _Mapping]] = ...) -> None: ...

class ProposeWorkflowResponse(_message.Message):
    __slots__ = ("post", "linked", "person")
    POST_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    PERSON_FIELD_NUMBER: _ClassVar[int]
    post: _ids_pb2.PostId
    linked: _common_pb2.Linked
    person: _ids_pb2.MemberId
    def __init__(self, post: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., person: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ...) -> None: ...

class RekeyWorkflowRequest(_message.Message):
    __slots__ = ("workspace", "workflow")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    WORKFLOW_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    workflow: _workflows_pb2.WorkflowRef
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., workflow: _Optional[_Union[_workflows_pb2.WorkflowRef, _Mapping]] = ...) -> None: ...

class RekeyWorkflowResponse(_message.Message):
    __slots__ = ("workflow_secret",)
    WORKFLOW_SECRET_FIELD_NUMBER: _ClassVar[int]
    workflow_secret: _workflows_pb2.WorkflowSecret
    def __init__(self, workflow_secret: _Optional[_Union[_workflows_pb2.WorkflowSecret, _Mapping]] = ...) -> None: ...

class UpdateWorkflowSenderKeyRequest(_message.Message):
    __slots__ = ("workspace", "workflow", "sender_key")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    WORKFLOW_FIELD_NUMBER: _ClassVar[int]
    SENDER_KEY_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    workflow: _workflows_pb2.WorkflowRef
    sender_key: _workflows_pb2.WorkflowSenderKey
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., workflow: _Optional[_Union[_workflows_pb2.WorkflowRef, _Mapping]] = ..., sender_key: _Optional[_Union[_workflows_pb2.WorkflowSenderKey, _Mapping]] = ...) -> None: ...

class UpdateWorkflowSenderKeyResponse(_message.Message):
    __slots__ = ("sender_key",)
    SENDER_KEY_FIELD_NUMBER: _ClassVar[int]
    sender_key: _workflows_pb2.WorkflowSenderKey
    def __init__(self, sender_key: _Optional[_Union[_workflows_pb2.WorkflowSenderKey, _Mapping]] = ...) -> None: ...

class ListWorkflowEventsRequest(_message.Message):
    __slots__ = ("workspace", "workflow", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    WORKFLOW_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    workflow: _workflows_pb2.WorkflowRef
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., workflow: _Optional[_Union[_workflows_pb2.WorkflowRef, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListWorkflowEventsResponse(_message.Message):
    __slots__ = ("events", "page")
    EVENTS_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    events: _containers.RepeatedCompositeFieldContainer[_workflows_pb2.WorkflowEvent]
    page: _common_pb2.PageInfo
    def __init__(self, events: _Optional[_Iterable[_Union[_workflows_pb2.WorkflowEvent, _Mapping]]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class ListWorkflowRunsRequest(_message.Message):
    __slots__ = ("workspace", "workflow", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    WORKFLOW_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    workflow: _workflows_pb2.WorkflowRef
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., workflow: _Optional[_Union[_workflows_pb2.WorkflowRef, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListWorkflowRunsResponse(_message.Message):
    __slots__ = ("runs", "page", "linked")
    RUNS_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    runs: _containers.RepeatedCompositeFieldContainer[_workflows_pb2.WorkflowRun]
    page: _common_pb2.PageInfo
    linked: _common_pb2.Linked
    def __init__(self, runs: _Optional[_Iterable[_Union[_workflows_pb2.WorkflowRun, _Mapping]]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class GetWorkflowSchemaRequest(_message.Message):
    __slots__ = ("workspace",)
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ...) -> None: ...

class GetWorkflowSchemaResponse(_message.Message):
    __slots__ = ("workflow_schema",)
    WORKFLOW_SCHEMA_FIELD_NUMBER: _ClassVar[int]
    workflow_schema: _workflows_pb2.WorkflowSchema
    def __init__(self, workflow_schema: _Optional[_Union[_workflows_pb2.WorkflowSchema, _Mapping]] = ...) -> None: ...

class ValidateWorkflowRequest(_message.Message):
    __slots__ = ("workspace", "text", "steps")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    STEPS_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    text: str
    steps: _workflows_pb2.WorkflowSteps
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., text: _Optional[str] = ..., steps: _Optional[_Union[_workflows_pb2.WorkflowSteps, _Mapping]] = ...) -> None: ...

class ValidateWorkflowResponse(_message.Message):
    __slots__ = ("problems", "graph", "text")
    PROBLEMS_FIELD_NUMBER: _ClassVar[int]
    GRAPH_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    problems: _containers.RepeatedCompositeFieldContainer[_workflows_pb2.WorkflowProblem]
    graph: _workflows_pb2.WorkflowGraph
    text: str
    def __init__(self, problems: _Optional[_Iterable[_Union[_workflows_pb2.WorkflowProblem, _Mapping]]] = ..., graph: _Optional[_Union[_workflows_pb2.WorkflowGraph, _Mapping]] = ..., text: _Optional[str] = ...) -> None: ...

class GetWorkflowLayoutRequest(_message.Message):
    __slots__ = ("workspace", "workflow")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    WORKFLOW_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    workflow: _workflows_pb2.WorkflowRef
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., workflow: _Optional[_Union[_workflows_pb2.WorkflowRef, _Mapping]] = ...) -> None: ...

class GetWorkflowLayoutResponse(_message.Message):
    __slots__ = ("layout", "linked")
    LAYOUT_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    layout: _workflows_pb2.WorkflowLayout
    linked: _common_pb2.Linked
    def __init__(self, layout: _Optional[_Union[_workflows_pb2.WorkflowLayout, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class UpdateWorkflowLayoutRequest(_message.Message):
    __slots__ = ("workspace", "workflow", "layout")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    WORKFLOW_FIELD_NUMBER: _ClassVar[int]
    LAYOUT_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    workflow: _workflows_pb2.WorkflowRef
    layout: _workflows_pb2.WorkflowLayout
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., workflow: _Optional[_Union[_workflows_pb2.WorkflowRef, _Mapping]] = ..., layout: _Optional[_Union[_workflows_pb2.WorkflowLayout, _Mapping]] = ...) -> None: ...

class UpdateWorkflowLayoutResponse(_message.Message):
    __slots__ = ("layout", "linked")
    LAYOUT_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    layout: _workflows_pb2.WorkflowLayout
    linked: _common_pb2.Linked
    def __init__(self, layout: _Optional[_Union[_workflows_pb2.WorkflowLayout, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class RejectWorkflowRequest(_message.Message):
    __slots__ = ("workspace", "workflow", "revision", "why")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    WORKFLOW_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    WHY_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    workflow: _workflows_pb2.WorkflowRef
    revision: int
    why: str
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., workflow: _Optional[_Union[_workflows_pb2.WorkflowRef, _Mapping]] = ..., revision: _Optional[int] = ..., why: _Optional[str] = ...) -> None: ...

class RejectWorkflowResponse(_message.Message):
    __slots__ = ("workflow",)
    WORKFLOW_FIELD_NUMBER: _ClassVar[int]
    workflow: _workflows_pb2.Workflow
    def __init__(self, workflow: _Optional[_Union[_workflows_pb2.Workflow, _Mapping]] = ...) -> None: ...

class StartWorkflowRequest(_message.Message):
    __slots__ = ("workspace", "workflow", "inputs", "request_id")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    WORKFLOW_FIELD_NUMBER: _ClassVar[int]
    INPUTS_FIELD_NUMBER: _ClassVar[int]
    REQUEST_ID_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    workflow: _workflows_pb2.WorkflowRef
    inputs: _struct_pb2.Struct
    request_id: str
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., workflow: _Optional[_Union[_workflows_pb2.WorkflowRef, _Mapping]] = ..., inputs: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ..., request_id: _Optional[str] = ...) -> None: ...

class StartWorkflowResponse(_message.Message):
    __slots__ = ("run",)
    RUN_FIELD_NUMBER: _ClassVar[int]
    run: _workflows_pb2.WorkflowRun
    def __init__(self, run: _Optional[_Union[_workflows_pb2.WorkflowRun, _Mapping]] = ...) -> None: ...

class SwitchWorkflowRequest(_message.Message):
    __slots__ = ("workspace", "workflow", "on", "revision")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    WORKFLOW_FIELD_NUMBER: _ClassVar[int]
    ON_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    workflow: _workflows_pb2.WorkflowRef
    on: bool
    revision: int
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., workflow: _Optional[_Union[_workflows_pb2.WorkflowRef, _Mapping]] = ..., on: _Optional[bool] = ..., revision: _Optional[int] = ...) -> None: ...

class SwitchWorkflowResponse(_message.Message):
    __slots__ = ("workflow",)
    WORKFLOW_FIELD_NUMBER: _ClassVar[int]
    workflow: _workflows_pb2.Workflow
    def __init__(self, workflow: _Optional[_Union[_workflows_pb2.Workflow, _Mapping]] = ...) -> None: ...

class ArchiveWorkflowRequest(_message.Message):
    __slots__ = ("workspace", "workflow")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    WORKFLOW_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    workflow: _workflows_pb2.WorkflowRef
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., workflow: _Optional[_Union[_workflows_pb2.WorkflowRef, _Mapping]] = ...) -> None: ...

class ArchiveWorkflowResponse(_message.Message):
    __slots__ = ("workflow",)
    WORKFLOW_FIELD_NUMBER: _ClassVar[int]
    workflow: _workflows_pb2.Workflow
    def __init__(self, workflow: _Optional[_Union[_workflows_pb2.Workflow, _Mapping]] = ...) -> None: ...

class RestoreWorkflowRequest(_message.Message):
    __slots__ = ("workspace", "workflow")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    WORKFLOW_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    workflow: _workflows_pb2.WorkflowRef
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., workflow: _Optional[_Union[_workflows_pb2.WorkflowRef, _Mapping]] = ...) -> None: ...

class RestoreWorkflowResponse(_message.Message):
    __slots__ = ("workflow",)
    WORKFLOW_FIELD_NUMBER: _ClassVar[int]
    workflow: _workflows_pb2.Workflow
    def __init__(self, workflow: _Optional[_Union[_workflows_pb2.Workflow, _Mapping]] = ...) -> None: ...
