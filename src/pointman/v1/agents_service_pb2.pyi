import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.protobuf import field_mask_pb2 as _field_mask_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import agents_pb2 as _agents_pb2
from pointman.v1 import common_pb2 as _common_pb2
from pointman.v1 import ids_pb2 as _ids_pb2
from pointman.v1 import jobs_pb2 as _jobs_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import people_pb2 as _people_pb2
from pointman.v1 import signed_pb2 as _signed_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class ListAgentsRequest(_message.Message):
    __slots__ = ("workspace", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListAgentsResponse(_message.Message):
    __slots__ = ("agents", "linked", "page")
    AGENTS_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    agents: _containers.RepeatedCompositeFieldContainer[_agents_pb2.Agent]
    linked: _common_pb2.Linked
    page: _common_pb2.PageInfo
    def __init__(self, agents: _Optional[_Iterable[_Union[_agents_pb2.Agent, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class GetAgentRequest(_message.Message):
    __slots__ = ("workspace", "agent")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    AGENT_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    agent: _people_pb2.MemberRef
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., agent: _Optional[_Union[_people_pb2.MemberRef, _Mapping]] = ...) -> None: ...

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
    workspace: _ids_pb2.WorkspaceId
    agent: _people_pb2.MemberRef
    changes: _agents_pb2.Agent
    update_mask: _field_mask_pb2.FieldMask
    permissions_add: _containers.RepeatedScalarFieldContainer[str]
    permissions_remove: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., agent: _Optional[_Union[_people_pb2.MemberRef, _Mapping]] = ..., changes: _Optional[_Union[_agents_pb2.Agent, _Mapping]] = ..., update_mask: _Optional[_Union[_field_mask_pb2.FieldMask, _Mapping]] = ..., permissions_add: _Optional[_Iterable[str]] = ..., permissions_remove: _Optional[_Iterable[str]] = ...) -> None: ...

class UpdateAgentResponse(_message.Message):
    __slots__ = ("agent", "linked")
    AGENT_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    agent: _agents_pb2.Agent
    linked: _common_pb2.Linked
    def __init__(self, agent: _Optional[_Union[_agents_pb2.Agent, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class RegisterAgentRequest(_message.Message):
    __slots__ = ("workspace", "agent", "machine", "folder", "client", "model", "resident", "session_id")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    AGENT_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    FOLDER_FIELD_NUMBER: _ClassVar[int]
    CLIENT_FIELD_NUMBER: _ClassVar[int]
    MODEL_FIELD_NUMBER: _ClassVar[int]
    RESIDENT_FIELD_NUMBER: _ClassVar[int]
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    agent: _people_pb2.MemberRef
    machine: _ids_pb2.MachineId
    folder: str
    client: _agents_pb2.Client
    model: str
    resident: bool
    session_id: str
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., agent: _Optional[_Union[_people_pb2.MemberRef, _Mapping]] = ..., machine: _Optional[_Union[_ids_pb2.MachineId, _Mapping]] = ..., folder: _Optional[str] = ..., client: _Optional[_Union[_agents_pb2.Client, str]] = ..., model: _Optional[str] = ..., resident: _Optional[bool] = ..., session_id: _Optional[str] = ...) -> None: ...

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
    workspace: _ids_pb2.WorkspaceId
    agent: _people_pb2.MemberRef
    from_machine: _ids_pb2.MachineId
    to_machine: _ids_pb2.MachineId
    folder: str
    dry_run: bool
    signed: _signed_pb2.Signed
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., agent: _Optional[_Union[_people_pb2.MemberRef, _Mapping]] = ..., from_machine: _Optional[_Union[_ids_pb2.MachineId, _Mapping]] = ..., to_machine: _Optional[_Union[_ids_pb2.MachineId, _Mapping]] = ..., folder: _Optional[str] = ..., dry_run: _Optional[bool] = ..., signed: _Optional[_Union[_signed_pb2.Signed, _Mapping]] = ...) -> None: ...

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
    workspace: _ids_pb2.WorkspaceId
    agent: _people_pb2.MemberRef
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., agent: _Optional[_Union[_people_pb2.MemberRef, _Mapping]] = ...) -> None: ...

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
    workspace: _ids_pb2.WorkspaceId
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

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
    workspace: _ids_pb2.WorkspaceId
    active: bool
    channel: _ids_pb2.ChannelId
    agent: _people_pb2.MemberRef
    since: _timestamp_pb2.Timestamp
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., active: _Optional[bool] = ..., channel: _Optional[_Union[_ids_pb2.ChannelId, _Mapping]] = ..., agent: _Optional[_Union[_people_pb2.MemberRef, _Mapping]] = ..., since: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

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
    workspace: _ids_pb2.WorkspaceId
    run: _ids_pb2.RunId
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., run: _Optional[_Union[_ids_pb2.RunId, _Mapping]] = ...) -> None: ...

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
    workspace: _ids_pb2.WorkspaceId
    run: _ids_pb2.RunId
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., run: _Optional[_Union[_ids_pb2.RunId, _Mapping]] = ...) -> None: ...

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
    workspace: _ids_pb2.WorkspaceId
    run: _ids_pb2.RunId
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., run: _Optional[_Union[_ids_pb2.RunId, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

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
    workspace: _ids_pb2.WorkspaceId
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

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
    workspace: _ids_pb2.WorkspaceId
    agent: _people_pb2.MemberRef
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., agent: _Optional[_Union[_people_pb2.MemberRef, _Mapping]] = ...) -> None: ...

class GetAtWorkResponse(_message.Message):
    __slots__ = ("at_work", "linked")
    AT_WORK_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    at_work: _agents_pb2.AtWork
    linked: _common_pb2.Linked
    def __init__(self, at_work: _Optional[_Union[_agents_pb2.AtWork, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class ListAvailableRequest(_message.Message):
    __slots__ = ("workspace", "thread", "channel", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    thread: _ids_pb2.ThreadId
    channel: _ids_pb2.ChannelId
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., thread: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ..., channel: _Optional[_Union[_ids_pb2.ChannelId, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListAvailableResponse(_message.Message):
    __slots__ = ("available", "linked", "page")
    AVAILABLE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    available: _containers.RepeatedCompositeFieldContainer[_agents_pb2.Available]
    linked: _common_pb2.Linked
    page: _common_pb2.PageInfo
    def __init__(self, available: _Optional[_Iterable[_Union[_agents_pb2.Available, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...
