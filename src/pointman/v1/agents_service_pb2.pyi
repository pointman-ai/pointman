import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.protobuf import field_mask_pb2 as _field_mask_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import agents_pb2 as _agents_pb2
from pointman.v1 import common_pb2 as _common_pb2
from pointman.v1 import jobs_pb2 as _jobs_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import people_pb2 as _people_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from pointman.v1 import signed_pb2 as _signed_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class ListAgentsRequest(_message.Message):
    __slots__ = ("workspace", "page", "harness", "model", "machine", "profile", "all")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    HARNESS_FIELD_NUMBER: _ClassVar[int]
    MODEL_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    PROFILE_FIELD_NUMBER: _ClassVar[int]
    ALL_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    page: _common_pb2.PageRequest
    harness: _refs_pb2.ExtensionRef
    model: str
    machine: _refs_pb2.MachineRef
    profile: _refs_pb2.ExtensionRef
    all: bool
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ..., harness: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., model: _Optional[str] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., profile: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., all: _Optional[bool] = ...) -> None: ...

class ListAgentsResponse(_message.Message):
    __slots__ = ("agents", "linked", "page")
    AGENTS_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    agents: _containers.RepeatedCompositeFieldContainer[_agents_pb2.Agent]
    linked: _common_pb2.Linked
    page: _common_pb2.PageInfo
    def __init__(self, agents: _Optional[_Iterable[_Union[_agents_pb2.Agent, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class CountAgentsRequest(_message.Message):
    __slots__ = ("workspace", "by", "harness", "model", "machine", "profile", "all")
    class AgentField(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        AGENT_FIELD_UNSPECIFIED: _ClassVar[CountAgentsRequest.AgentField]
        AGENT_FIELD_HARNESS: _ClassVar[CountAgentsRequest.AgentField]
        AGENT_FIELD_MODEL: _ClassVar[CountAgentsRequest.AgentField]
        AGENT_FIELD_MACHINE: _ClassVar[CountAgentsRequest.AgentField]
        AGENT_FIELD_PROFILE: _ClassVar[CountAgentsRequest.AgentField]
    AGENT_FIELD_UNSPECIFIED: CountAgentsRequest.AgentField
    AGENT_FIELD_HARNESS: CountAgentsRequest.AgentField
    AGENT_FIELD_MODEL: CountAgentsRequest.AgentField
    AGENT_FIELD_MACHINE: CountAgentsRequest.AgentField
    AGENT_FIELD_PROFILE: CountAgentsRequest.AgentField
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    BY_FIELD_NUMBER: _ClassVar[int]
    HARNESS_FIELD_NUMBER: _ClassVar[int]
    MODEL_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    PROFILE_FIELD_NUMBER: _ClassVar[int]
    ALL_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    by: CountAgentsRequest.AgentField
    harness: _refs_pb2.ExtensionRef
    model: str
    machine: _refs_pb2.MachineRef
    profile: _refs_pb2.ExtensionRef
    all: bool
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., by: _Optional[_Union[CountAgentsRequest.AgentField, str]] = ..., harness: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., model: _Optional[str] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., profile: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., all: _Optional[bool] = ...) -> None: ...

class CountAgentsResponse(_message.Message):
    __slots__ = ("counts", "total")
    COUNTS_FIELD_NUMBER: _ClassVar[int]
    TOTAL_FIELD_NUMBER: _ClassVar[int]
    counts: _containers.RepeatedCompositeFieldContainer[AgentCount]
    total: int
    def __init__(self, counts: _Optional[_Iterable[_Union[AgentCount, _Mapping]]] = ..., total: _Optional[int] = ...) -> None: ...

class AgentCount(_message.Message):
    __slots__ = ("value", "agents")
    VALUE_FIELD_NUMBER: _ClassVar[int]
    AGENTS_FIELD_NUMBER: _ClassVar[int]
    value: str
    agents: int
    def __init__(self, value: _Optional[str] = ..., agents: _Optional[int] = ...) -> None: ...

class GetAgentRequest(_message.Message):
    __slots__ = ("workspace", "agent")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    AGENT_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    agent: _refs_pb2.MemberRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ...) -> None: ...

class GetAgentResponse(_message.Message):
    __slots__ = ("agent", "linked")
    AGENT_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    agent: _agents_pb2.Agent
    linked: _common_pb2.Linked
    def __init__(self, agent: _Optional[_Union[_agents_pb2.Agent, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class UpdateAgentRequest(_message.Message):
    __slots__ = ("workspace", "agent", "changes", "update_mask", "permissions_add", "permissions_remove")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    AGENT_FIELD_NUMBER: _ClassVar[int]
    CHANGES_FIELD_NUMBER: _ClassVar[int]
    UPDATE_MASK_FIELD_NUMBER: _ClassVar[int]
    PERMISSIONS_ADD_FIELD_NUMBER: _ClassVar[int]
    PERMISSIONS_REMOVE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    agent: _refs_pb2.MemberRef
    changes: _agents_pb2.Agent
    update_mask: _field_mask_pb2.FieldMask
    permissions_add: _containers.RepeatedScalarFieldContainer[str]
    permissions_remove: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., changes: _Optional[_Union[_agents_pb2.Agent, _Mapping]] = ..., update_mask: _Optional[_Union[_field_mask_pb2.FieldMask, _Mapping]] = ..., permissions_add: _Optional[_Iterable[str]] = ..., permissions_remove: _Optional[_Iterable[str]] = ...) -> None: ...

class UpdateAgentResponse(_message.Message):
    __slots__ = ("agent", "linked")
    AGENT_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    agent: _agents_pb2.Agent
    linked: _common_pb2.Linked
    def __init__(self, agent: _Optional[_Union[_agents_pb2.Agent, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class RegisterAgentRequest(_message.Message):
    __slots__ = ("workspace", "agent", "machine", "folder", "harness", "model", "resident", "session_id")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    AGENT_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    FOLDER_FIELD_NUMBER: _ClassVar[int]
    HARNESS_FIELD_NUMBER: _ClassVar[int]
    MODEL_FIELD_NUMBER: _ClassVar[int]
    RESIDENT_FIELD_NUMBER: _ClassVar[int]
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    agent: _refs_pb2.MemberRef
    machine: _refs_pb2.MachineRef
    folder: str
    harness: _refs_pb2.ExtensionRef
    model: str
    resident: bool
    session_id: str
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., folder: _Optional[str] = ..., harness: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., model: _Optional[str] = ..., resident: _Optional[bool] = ..., session_id: _Optional[str] = ...) -> None: ...

class RegisterAgentResponse(_message.Message):
    __slots__ = ("agent", "linked")
    AGENT_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    agent: _agents_pb2.Agent
    linked: _common_pb2.Linked
    def __init__(self, agent: _Optional[_Union[_agents_pb2.Agent, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class MoveAgentRequest(_message.Message):
    __slots__ = ("workspace", "agent", "from_machine", "to_machine", "folder", "dry_run", "signed")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    AGENT_FIELD_NUMBER: _ClassVar[int]
    FROM_MACHINE_FIELD_NUMBER: _ClassVar[int]
    TO_MACHINE_FIELD_NUMBER: _ClassVar[int]
    FOLDER_FIELD_NUMBER: _ClassVar[int]
    DRY_RUN_FIELD_NUMBER: _ClassVar[int]
    SIGNED_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    agent: _refs_pb2.MemberRef
    from_machine: _refs_pb2.MachineRef
    to_machine: _refs_pb2.MachineRef
    folder: str
    dry_run: bool
    signed: _signed_pb2.Signed
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., from_machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., to_machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., folder: _Optional[str] = ..., dry_run: _Optional[bool] = ..., signed: _Optional[_Union[_signed_pb2.Signed, _Mapping]] = ...) -> None: ...

class MoveAgentResponse(_message.Message):
    __slots__ = ("job", "linked")
    JOB_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    job: _jobs_pb2.Job
    linked: _common_pb2.Linked
    def __init__(self, job: _Optional[_Union[_jobs_pb2.Job, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class GetAgentSessionRequest(_message.Message):
    __slots__ = ("workspace", "agent")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    AGENT_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    agent: _refs_pb2.MemberRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ...) -> None: ...

class GetAgentSessionResponse(_message.Message):
    __slots__ = ("session", "linked")
    SESSION_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    session: _people_pb2.AgentSession
    linked: _common_pb2.Linked
    def __init__(self, session: _Optional[_Union[_people_pb2.AgentSession, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class ListUnregisteredAgentsRequest(_message.Message):
    __slots__ = ("workspace", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListUnregisteredAgentsResponse(_message.Message):
    __slots__ = ("agents", "page")
    AGENTS_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    agents: _containers.RepeatedCompositeFieldContainer[_agents_pb2.UnregisteredAgent]
    page: _common_pb2.PageInfo
    def __init__(self, agents: _Optional[_Iterable[_Union[_agents_pb2.UnregisteredAgent, _Mapping]]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class ListRunsRequest(_message.Message):
    __slots__ = ("workspace", "active", "channel", "agent", "since", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    ACTIVE_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    AGENT_FIELD_NUMBER: _ClassVar[int]
    SINCE_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    active: bool
    channel: _refs_pb2.ChannelRef
    agent: _refs_pb2.MemberRef
    since: _timestamp_pb2.Timestamp
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., active: _Optional[bool] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ..., agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., since: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListRunsResponse(_message.Message):
    __slots__ = ("runs", "linked", "page")
    RUNS_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    runs: _containers.RepeatedCompositeFieldContainer[_agents_pb2.Run]
    linked: _common_pb2.Linked
    page: _common_pb2.PageInfo
    def __init__(self, runs: _Optional[_Iterable[_Union[_agents_pb2.Run, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class GetRunRequest(_message.Message):
    __slots__ = ("workspace", "run")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    RUN_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    run: _refs_pb2.RunRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., run: _Optional[_Union[_refs_pb2.RunRef, _Mapping]] = ...) -> None: ...

class GetRunResponse(_message.Message):
    __slots__ = ("run", "linked")
    RUN_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    run: _agents_pb2.Run
    linked: _common_pb2.Linked
    def __init__(self, run: _Optional[_Union[_agents_pb2.Run, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class StopRunRequest(_message.Message):
    __slots__ = ("workspace", "run")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    RUN_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    run: _refs_pb2.RunRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., run: _Optional[_Union[_refs_pb2.RunRef, _Mapping]] = ...) -> None: ...

class StopRunResponse(_message.Message):
    __slots__ = ("run", "linked")
    RUN_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    run: _agents_pb2.Run
    linked: _common_pb2.Linked
    def __init__(self, run: _Optional[_Union[_agents_pb2.Run, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class ListRunActivityRequest(_message.Message):
    __slots__ = ("workspace", "run", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    RUN_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    run: _refs_pb2.RunRef
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., run: _Optional[_Union[_refs_pb2.RunRef, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListRunActivityResponse(_message.Message):
    __slots__ = ("activity", "page")
    ACTIVITY_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    activity: _containers.RepeatedCompositeFieldContainer[_agents_pb2.RunActivity]
    page: _common_pb2.PageInfo
    def __init__(self, activity: _Optional[_Iterable[_Union[_agents_pb2.RunActivity, _Mapping]]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class ListAtWorkRequest(_message.Message):
    __slots__ = ("workspace", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListAtWorkResponse(_message.Message):
    __slots__ = ("at_work", "linked", "page")
    AT_WORK_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    at_work: _containers.RepeatedCompositeFieldContainer[_agents_pb2.AtWork]
    linked: _common_pb2.Linked
    page: _common_pb2.PageInfo
    def __init__(self, at_work: _Optional[_Iterable[_Union[_agents_pb2.AtWork, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class GetAtWorkRequest(_message.Message):
    __slots__ = ("workspace", "agent")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    AGENT_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    agent: _refs_pb2.MemberRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ...) -> None: ...

class GetAtWorkResponse(_message.Message):
    __slots__ = ("at_work", "linked")
    AT_WORK_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    at_work: _agents_pb2.AtWork
    linked: _common_pb2.Linked
    def __init__(self, at_work: _Optional[_Union[_agents_pb2.AtWork, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class ListAvailableRequest(_message.Message):
    __slots__ = ("workspace", "channel", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    channel: _refs_pb2.ChannelRef
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListAvailableResponse(_message.Message):
    __slots__ = ("available", "linked", "page")
    AVAILABLE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    available: _containers.RepeatedCompositeFieldContainer[_agents_pb2.Available]
    linked: _common_pb2.Linked
    page: _common_pb2.PageInfo
    def __init__(self, available: _Optional[_Iterable[_Union[_agents_pb2.Available, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...
