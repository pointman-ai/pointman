from buf.validate import validate_pb2 as _validate_pb2
from google.api import field_behavior_pb2 as _field_behavior_pb2
from google.protobuf import field_mask_pb2 as _field_mask_pb2
from pointman.v1 import common_pb2 as _common_pb2
from pointman.v1 import jobs_pb2 as _jobs_pb2
from pointman.v1 import node_settings_pb2 as _node_settings_pb2
from pointman.v1 import nodes_pb2 as _nodes_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class ListNodesRequest(_message.Message):
    __slots__ = ("workspace", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListNodesResponse(_message.Message):
    __slots__ = ("nodes", "linked", "page")
    NODES_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    nodes: _containers.RepeatedCompositeFieldContainer[_nodes_pb2.Node]
    linked: _common_pb2.Linked
    page: _common_pb2.PageInfo
    def __init__(self, nodes: _Optional[_Iterable[_Union[_nodes_pb2.Node, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class UpdateNodeSettingsRequest(_message.Message):
    __slots__ = ("workspace", "machine", "settings", "update_mask", "version")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    SETTINGS_FIELD_NUMBER: _ClassVar[int]
    UPDATE_MASK_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    machine: _refs_pb2.MachineRef
    settings: _node_settings_pb2.NodeSettings
    update_mask: _field_mask_pb2.FieldMask
    version: str
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., settings: _Optional[_Union[_node_settings_pb2.NodeSettings, _Mapping]] = ..., update_mask: _Optional[_Union[_field_mask_pb2.FieldMask, _Mapping]] = ..., version: _Optional[str] = ...) -> None: ...

class UpdateNodeSettingsResponse(_message.Message):
    __slots__ = ("job", "node", "linked")
    JOB_FIELD_NUMBER: _ClassVar[int]
    NODE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    job: _jobs_pb2.Job
    node: _nodes_pb2.Node
    linked: _common_pb2.Linked
    def __init__(self, job: _Optional[_Union[_jobs_pb2.Job, _Mapping]] = ..., node: _Optional[_Union[_nodes_pb2.Node, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class KeepAwakeSessionRequest(_message.Message):
    __slots__ = ("workspace", "machine", "hours", "why")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    HOURS_FIELD_NUMBER: _ClassVar[int]
    WHY_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    machine: _refs_pb2.MachineRef
    hours: float
    why: str
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., hours: _Optional[float] = ..., why: _Optional[str] = ...) -> None: ...

class KeepAwakeSessionResponse(_message.Message):
    __slots__ = ("session", "job", "node", "linked")
    SESSION_FIELD_NUMBER: _ClassVar[int]
    JOB_FIELD_NUMBER: _ClassVar[int]
    NODE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    session: _nodes_pb2.AwakeSession
    job: _jobs_pb2.Job
    node: _nodes_pb2.Node
    linked: _common_pb2.Linked
    def __init__(self, session: _Optional[_Union[_nodes_pb2.AwakeSession, _Mapping]] = ..., job: _Optional[_Union[_jobs_pb2.Job, _Mapping]] = ..., node: _Optional[_Union[_nodes_pb2.Node, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class ListMachinesRequest(_message.Message):
    __slots__ = ("workspace", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListMachinesResponse(_message.Message):
    __slots__ = ("machines", "linked", "page")
    MACHINES_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    machines: _containers.RepeatedCompositeFieldContainer[_nodes_pb2.Machine]
    linked: _common_pb2.Linked
    page: _common_pb2.PageInfo
    def __init__(self, machines: _Optional[_Iterable[_Union[_nodes_pb2.Machine, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class ApproveMachineRequest(_message.Message):
    __slots__ = ("workspace", "machine", "fingerprint")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    FINGERPRINT_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    machine: _refs_pb2.MachineRef
    fingerprint: str
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., fingerprint: _Optional[str] = ...) -> None: ...

class ApproveMachineResponse(_message.Message):
    __slots__ = ("machine", "linked")
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    machine: _nodes_pb2.Machine
    linked: _common_pb2.Linked
    def __init__(self, machine: _Optional[_Union[_nodes_pb2.Machine, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class RejectMachineRequest(_message.Message):
    __slots__ = ("workspace", "machine")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    machine: _refs_pb2.MachineRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ...) -> None: ...

class RejectMachineResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class ListHealthRequest(_message.Message):
    __slots__ = ("workspace", "machine", "all", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    ALL_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    machine: _refs_pb2.MachineRef
    all: bool
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., all: _Optional[bool] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListHealthResponse(_message.Message):
    __slots__ = ("health", "linked", "page")
    HEALTH_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    health: _containers.RepeatedCompositeFieldContainer[_nodes_pb2.Health]
    linked: _common_pb2.Linked
    page: _common_pb2.PageInfo
    def __init__(self, health: _Optional[_Iterable[_Union[_nodes_pb2.Health, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class FixHealthRequest(_message.Message):
    __slots__ = ("workspace", "fixes")
    class Fix(_message.Message):
        __slots__ = ("machine", "part", "action", "force")
        MACHINE_FIELD_NUMBER: _ClassVar[int]
        PART_FIELD_NUMBER: _ClassVar[int]
        ACTION_FIELD_NUMBER: _ClassVar[int]
        FORCE_FIELD_NUMBER: _ClassVar[int]
        machine: _refs_pb2.MachineRef
        part: str
        action: _nodes_pb2.Health.Action
        force: bool
        def __init__(self, machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., part: _Optional[str] = ..., action: _Optional[_Union[_nodes_pb2.Health.Action, str]] = ..., force: _Optional[bool] = ...) -> None: ...
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    FIXES_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    fixes: _containers.RepeatedCompositeFieldContainer[FixHealthRequest.Fix]
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., fixes: _Optional[_Iterable[_Union[FixHealthRequest.Fix, _Mapping]]] = ...) -> None: ...

class FixHealthResponse(_message.Message):
    __slots__ = ("jobs", "linked")
    JOBS_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    jobs: _containers.RepeatedCompositeFieldContainer[_nodes_pb2.HealthJob]
    linked: _common_pb2.Linked
    def __init__(self, jobs: _Optional[_Iterable[_Union[_nodes_pb2.HealthJob, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class CheckHealthRequest(_message.Message):
    __slots__ = ("workspace", "machine")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    machine: _refs_pb2.MachineRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ...) -> None: ...

class CheckHealthResponse(_message.Message):
    __slots__ = ("jobs", "linked")
    JOBS_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    jobs: _containers.RepeatedCompositeFieldContainer[_nodes_pb2.HealthJob]
    linked: _common_pb2.Linked
    def __init__(self, jobs: _Optional[_Iterable[_Union[_nodes_pb2.HealthJob, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...
