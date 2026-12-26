import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.api import field_behavior_pb2 as _field_behavior_pb2
from google.api import resource_pb2 as _resource_pb2
from google.protobuf import duration_pb2 as _duration_pb2
from google.protobuf import struct_pb2 as _struct_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import agents_pb2 as _agents_pb2
from pointman.v1 import blocks_pb2 as _blocks_pb2
from pointman.v1 import calls_pb2 as _calls_pb2
from pointman.v1 import extensions_pb2 as _extensions_pb2
from pointman.v1 import node_settings_pb2 as _node_settings_pb2
from pointman.v1 import nodes_pb2 as _nodes_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from pointman.v1 import secrets_pb2 as _secrets_pb2
from pointman.v1 import signed_pb2 as _signed_pb2
from pointman.v1 import terminals_pb2 as _terminals_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class Job(_message.Message):
    __slots__ = ("id", "kind", "params", "state", "progress", "message", "result", "file", "machine", "requested_by", "taken_by", "created_at", "updated_at")
    class State(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STATE_UNSPECIFIED: _ClassVar[Job.State]
        STATE_QUEUED: _ClassVar[Job.State]
        STATE_RUNNING: _ClassVar[Job.State]
        STATE_DONE: _ClassVar[Job.State]
        STATE_FAILED: _ClassVar[Job.State]
        STATE_CANCELLED: _ClassVar[Job.State]
    STATE_UNSPECIFIED: Job.State
    STATE_QUEUED: Job.State
    STATE_RUNNING: Job.State
    STATE_DONE: Job.State
    STATE_FAILED: Job.State
    STATE_CANCELLED: Job.State
    ID_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    PARAMS_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    PROGRESS_FIELD_NUMBER: _ClassVar[int]
    MESSAGE_FIELD_NUMBER: _ClassVar[int]
    RESULT_FIELD_NUMBER: _ClassVar[int]
    FILE_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    REQUESTED_BY_FIELD_NUMBER: _ClassVar[int]
    TAKEN_BY_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_FIELD_NUMBER: _ClassVar[int]
    UPDATED_AT_FIELD_NUMBER: _ClassVar[int]
    id: str
    kind: str
    params: JobParams
    state: Job.State
    progress: float
    message: str
    result: JobResult
    file: _refs_pb2.FileRef
    machine: _refs_pb2.MachineRef
    requested_by: _refs_pb2.MemberRef
    taken_by: _refs_pb2.NodeRef
    created_at: _timestamp_pb2.Timestamp
    updated_at: _timestamp_pb2.Timestamp
    def __init__(self, id: _Optional[str] = ..., kind: _Optional[str] = ..., params: _Optional[_Union[JobParams, _Mapping]] = ..., state: _Optional[_Union[Job.State, str]] = ..., progress: _Optional[float] = ..., message: _Optional[str] = ..., result: _Optional[_Union[JobResult, _Mapping]] = ..., file: _Optional[_Union[_refs_pb2.FileRef, _Mapping]] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., requested_by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., taken_by: _Optional[_Union[_refs_pb2.NodeRef, _Mapping]] = ..., created_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., updated_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...

class JobSummary(_message.Message):
    __slots__ = ("id", "kind", "state", "progress", "message", "machine", "updated_at")
    ID_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    PROGRESS_FIELD_NUMBER: _ClassVar[int]
    MESSAGE_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    UPDATED_AT_FIELD_NUMBER: _ClassVar[int]
    id: str
    kind: str
    state: Job.State
    progress: float
    message: str
    machine: _refs_pb2.MachineRef
    updated_at: _timestamp_pb2.Timestamp
    def __init__(self, id: _Optional[str] = ..., kind: _Optional[str] = ..., state: _Optional[_Union[Job.State, str]] = ..., progress: _Optional[float] = ..., message: _Optional[str] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., updated_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...

class JobParams(_message.Message):
    __slots__ = ("node_ping", "secret_read", "secret_save", "secret_reseal", "secret_reveal", "agent_wake", "agent_prompt", "agent_stop", "terminal_open", "terminal_drive", "session_answer", "permission_add", "permission_list", "spawn", "despawn", "rename_agent", "health_check", "health_fix", "extension_install", "extension_remove", "agents_register", "agents_move", "mcp_changed", "file_offer", "file_fetch", "file_upload", "pane_open", "oauth_start", "oauth_code", "credential_sign_in", "credential_code", "credential_wait", "publish", "rescan", "docs_publish", "render_join", "call_start", "call_invite", "call_show", "call_member", "call_end", "call_share", "call_unshare", "workflow_run", "node_settings_update", "harness_command", "extension")
    NODE_PING_FIELD_NUMBER: _ClassVar[int]
    SECRET_READ_FIELD_NUMBER: _ClassVar[int]
    SECRET_SAVE_FIELD_NUMBER: _ClassVar[int]
    SECRET_RESEAL_FIELD_NUMBER: _ClassVar[int]
    SECRET_REVEAL_FIELD_NUMBER: _ClassVar[int]
    AGENT_WAKE_FIELD_NUMBER: _ClassVar[int]
    AGENT_PROMPT_FIELD_NUMBER: _ClassVar[int]
    AGENT_STOP_FIELD_NUMBER: _ClassVar[int]
    TERMINAL_OPEN_FIELD_NUMBER: _ClassVar[int]
    TERMINAL_DRIVE_FIELD_NUMBER: _ClassVar[int]
    SESSION_ANSWER_FIELD_NUMBER: _ClassVar[int]
    PERMISSION_ADD_FIELD_NUMBER: _ClassVar[int]
    PERMISSION_LIST_FIELD_NUMBER: _ClassVar[int]
    SPAWN_FIELD_NUMBER: _ClassVar[int]
    DESPAWN_FIELD_NUMBER: _ClassVar[int]
    RENAME_AGENT_FIELD_NUMBER: _ClassVar[int]
    HEALTH_CHECK_FIELD_NUMBER: _ClassVar[int]
    HEALTH_FIX_FIELD_NUMBER: _ClassVar[int]
    EXTENSION_INSTALL_FIELD_NUMBER: _ClassVar[int]
    EXTENSION_REMOVE_FIELD_NUMBER: _ClassVar[int]
    AGENTS_REGISTER_FIELD_NUMBER: _ClassVar[int]
    AGENTS_MOVE_FIELD_NUMBER: _ClassVar[int]
    MCP_CHANGED_FIELD_NUMBER: _ClassVar[int]
    FILE_OFFER_FIELD_NUMBER: _ClassVar[int]
    FILE_FETCH_FIELD_NUMBER: _ClassVar[int]
    FILE_UPLOAD_FIELD_NUMBER: _ClassVar[int]
    PANE_OPEN_FIELD_NUMBER: _ClassVar[int]
    OAUTH_START_FIELD_NUMBER: _ClassVar[int]
    OAUTH_CODE_FIELD_NUMBER: _ClassVar[int]
    CREDENTIAL_SIGN_IN_FIELD_NUMBER: _ClassVar[int]
    CREDENTIAL_CODE_FIELD_NUMBER: _ClassVar[int]
    CREDENTIAL_WAIT_FIELD_NUMBER: _ClassVar[int]
    PUBLISH_FIELD_NUMBER: _ClassVar[int]
    RESCAN_FIELD_NUMBER: _ClassVar[int]
    DOCS_PUBLISH_FIELD_NUMBER: _ClassVar[int]
    RENDER_JOIN_FIELD_NUMBER: _ClassVar[int]
    CALL_START_FIELD_NUMBER: _ClassVar[int]
    CALL_INVITE_FIELD_NUMBER: _ClassVar[int]
    CALL_SHOW_FIELD_NUMBER: _ClassVar[int]
    CALL_MEMBER_FIELD_NUMBER: _ClassVar[int]
    CALL_END_FIELD_NUMBER: _ClassVar[int]
    CALL_SHARE_FIELD_NUMBER: _ClassVar[int]
    CALL_UNSHARE_FIELD_NUMBER: _ClassVar[int]
    WORKFLOW_RUN_FIELD_NUMBER: _ClassVar[int]
    NODE_SETTINGS_UPDATE_FIELD_NUMBER: _ClassVar[int]
    HARNESS_COMMAND_FIELD_NUMBER: _ClassVar[int]
    EXTENSION_FIELD_NUMBER: _ClassVar[int]
    node_ping: NodePingParams
    secret_read: SecretReadParams
    secret_save: SecretSaveParams
    secret_reseal: SecretResealParams
    secret_reveal: SecretRevealParams
    agent_wake: AgentWakeParams
    agent_prompt: AgentPromptParams
    agent_stop: AgentStopParams
    terminal_open: TerminalOpenParams
    terminal_drive: TerminalDriveParams
    session_answer: SessionAnswerParams
    permission_add: PermissionAddParams
    permission_list: PermissionListParams
    spawn: SpawnParams
    despawn: DespawnParams
    rename_agent: RenameAgentParams
    health_check: HealthCheckParams
    health_fix: HealthFixParams
    extension_install: ExtensionInstallParams
    extension_remove: ExtensionRemoveParams
    agents_register: AgentsRegisterParams
    agents_move: AgentsMoveParams
    mcp_changed: McpChangedParams
    file_offer: FileOfferParams
    file_fetch: FileFetchParams
    file_upload: FileUploadParams
    pane_open: PaneOpenParams
    oauth_start: OauthStartParams
    oauth_code: OauthCodeParams
    credential_sign_in: CredentialSignInParams
    credential_code: CredentialCodeParams
    credential_wait: CredentialWaitParams
    publish: PublishParams
    rescan: RescanParams
    docs_publish: DocsPublishParams
    render_join: RenderJoinParams
    call_start: CallStartParams
    call_invite: CallInviteParams
    call_show: CallShowParams
    call_member: CallMemberParams
    call_end: CallEndParams
    call_share: CallShareParams
    call_unshare: CallUnshareParams
    workflow_run: WorkflowRunParams
    node_settings_update: NodeSettingsUpdateParams
    harness_command: HarnessCommandParams
    extension: _struct_pb2.Struct
    def __init__(self, node_ping: _Optional[_Union[NodePingParams, _Mapping]] = ..., secret_read: _Optional[_Union[SecretReadParams, _Mapping]] = ..., secret_save: _Optional[_Union[SecretSaveParams, _Mapping]] = ..., secret_reseal: _Optional[_Union[SecretResealParams, _Mapping]] = ..., secret_reveal: _Optional[_Union[SecretRevealParams, _Mapping]] = ..., agent_wake: _Optional[_Union[AgentWakeParams, _Mapping]] = ..., agent_prompt: _Optional[_Union[AgentPromptParams, _Mapping]] = ..., agent_stop: _Optional[_Union[AgentStopParams, _Mapping]] = ..., terminal_open: _Optional[_Union[TerminalOpenParams, _Mapping]] = ..., terminal_drive: _Optional[_Union[TerminalDriveParams, _Mapping]] = ..., session_answer: _Optional[_Union[SessionAnswerParams, _Mapping]] = ..., permission_add: _Optional[_Union[PermissionAddParams, _Mapping]] = ..., permission_list: _Optional[_Union[PermissionListParams, _Mapping]] = ..., spawn: _Optional[_Union[SpawnParams, _Mapping]] = ..., despawn: _Optional[_Union[DespawnParams, _Mapping]] = ..., rename_agent: _Optional[_Union[RenameAgentParams, _Mapping]] = ..., health_check: _Optional[_Union[HealthCheckParams, _Mapping]] = ..., health_fix: _Optional[_Union[HealthFixParams, _Mapping]] = ..., extension_install: _Optional[_Union[ExtensionInstallParams, _Mapping]] = ..., extension_remove: _Optional[_Union[ExtensionRemoveParams, _Mapping]] = ..., agents_register: _Optional[_Union[AgentsRegisterParams, _Mapping]] = ..., agents_move: _Optional[_Union[AgentsMoveParams, _Mapping]] = ..., mcp_changed: _Optional[_Union[McpChangedParams, _Mapping]] = ..., file_offer: _Optional[_Union[FileOfferParams, _Mapping]] = ..., file_fetch: _Optional[_Union[FileFetchParams, _Mapping]] = ..., file_upload: _Optional[_Union[FileUploadParams, _Mapping]] = ..., pane_open: _Optional[_Union[PaneOpenParams, _Mapping]] = ..., oauth_start: _Optional[_Union[OauthStartParams, _Mapping]] = ..., oauth_code: _Optional[_Union[OauthCodeParams, _Mapping]] = ..., credential_sign_in: _Optional[_Union[CredentialSignInParams, _Mapping]] = ..., credential_code: _Optional[_Union[CredentialCodeParams, _Mapping]] = ..., credential_wait: _Optional[_Union[CredentialWaitParams, _Mapping]] = ..., publish: _Optional[_Union[PublishParams, _Mapping]] = ..., rescan: _Optional[_Union[RescanParams, _Mapping]] = ..., docs_publish: _Optional[_Union[DocsPublishParams, _Mapping]] = ..., render_join: _Optional[_Union[RenderJoinParams, _Mapping]] = ..., call_start: _Optional[_Union[CallStartParams, _Mapping]] = ..., call_invite: _Optional[_Union[CallInviteParams, _Mapping]] = ..., call_show: _Optional[_Union[CallShowParams, _Mapping]] = ..., call_member: _Optional[_Union[CallMemberParams, _Mapping]] = ..., call_end: _Optional[_Union[CallEndParams, _Mapping]] = ..., call_share: _Optional[_Union[CallShareParams, _Mapping]] = ..., call_unshare: _Optional[_Union[CallUnshareParams, _Mapping]] = ..., workflow_run: _Optional[_Union[WorkflowRunParams, _Mapping]] = ..., node_settings_update: _Optional[_Union[NodeSettingsUpdateParams, _Mapping]] = ..., harness_command: _Optional[_Union[HarnessCommandParams, _Mapping]] = ..., extension: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ...) -> None: ...

class JobResult(_message.Message):
    __slots__ = ("node_ping", "secret_read", "secret_save", "secret_reseal", "secret_reveal", "agent_wake", "agent_prompt", "agent_stop", "terminal_open", "terminal_drive", "session_answer", "permission_add", "permission_list", "spawn", "health_check", "health_fix", "agents_register", "agents_move", "mcp_changed", "file_offer", "file_fetch", "file_upload", "pane_open", "oauth_start", "oauth_code", "credential_sign_in", "credential_code", "credential_wait", "publish", "rescan", "docs_publish", "render_join", "workflow_run", "node_settings_update", "harness_command", "extension")
    NODE_PING_FIELD_NUMBER: _ClassVar[int]
    SECRET_READ_FIELD_NUMBER: _ClassVar[int]
    SECRET_SAVE_FIELD_NUMBER: _ClassVar[int]
    SECRET_RESEAL_FIELD_NUMBER: _ClassVar[int]
    SECRET_REVEAL_FIELD_NUMBER: _ClassVar[int]
    AGENT_WAKE_FIELD_NUMBER: _ClassVar[int]
    AGENT_PROMPT_FIELD_NUMBER: _ClassVar[int]
    AGENT_STOP_FIELD_NUMBER: _ClassVar[int]
    TERMINAL_OPEN_FIELD_NUMBER: _ClassVar[int]
    TERMINAL_DRIVE_FIELD_NUMBER: _ClassVar[int]
    SESSION_ANSWER_FIELD_NUMBER: _ClassVar[int]
    PERMISSION_ADD_FIELD_NUMBER: _ClassVar[int]
    PERMISSION_LIST_FIELD_NUMBER: _ClassVar[int]
    SPAWN_FIELD_NUMBER: _ClassVar[int]
    HEALTH_CHECK_FIELD_NUMBER: _ClassVar[int]
    HEALTH_FIX_FIELD_NUMBER: _ClassVar[int]
    AGENTS_REGISTER_FIELD_NUMBER: _ClassVar[int]
    AGENTS_MOVE_FIELD_NUMBER: _ClassVar[int]
    MCP_CHANGED_FIELD_NUMBER: _ClassVar[int]
    FILE_OFFER_FIELD_NUMBER: _ClassVar[int]
    FILE_FETCH_FIELD_NUMBER: _ClassVar[int]
    FILE_UPLOAD_FIELD_NUMBER: _ClassVar[int]
    PANE_OPEN_FIELD_NUMBER: _ClassVar[int]
    OAUTH_START_FIELD_NUMBER: _ClassVar[int]
    OAUTH_CODE_FIELD_NUMBER: _ClassVar[int]
    CREDENTIAL_SIGN_IN_FIELD_NUMBER: _ClassVar[int]
    CREDENTIAL_CODE_FIELD_NUMBER: _ClassVar[int]
    CREDENTIAL_WAIT_FIELD_NUMBER: _ClassVar[int]
    PUBLISH_FIELD_NUMBER: _ClassVar[int]
    RESCAN_FIELD_NUMBER: _ClassVar[int]
    DOCS_PUBLISH_FIELD_NUMBER: _ClassVar[int]
    RENDER_JOIN_FIELD_NUMBER: _ClassVar[int]
    WORKFLOW_RUN_FIELD_NUMBER: _ClassVar[int]
    NODE_SETTINGS_UPDATE_FIELD_NUMBER: _ClassVar[int]
    HARNESS_COMMAND_FIELD_NUMBER: _ClassVar[int]
    EXTENSION_FIELD_NUMBER: _ClassVar[int]
    node_ping: NodePingResult
    secret_read: SecretReadResult
    secret_save: SecretSaveResult
    secret_reseal: SecretResealResult
    secret_reveal: SecretRevealResult
    agent_wake: AgentWakeResult
    agent_prompt: AgentPromptResult
    agent_stop: AgentStopResult
    terminal_open: TerminalOpenResult
    terminal_drive: TerminalDriveResult
    session_answer: SessionAnswerResult
    permission_add: PermissionAddResult
    permission_list: PermissionListResult
    spawn: SpawnResult
    health_check: HealthCheckResult
    health_fix: HealthFixResult
    agents_register: AgentsRegisterResult
    agents_move: AgentsMoveResult
    mcp_changed: McpChangedResult
    file_offer: FileOfferResult
    file_fetch: FileFetchResult
    file_upload: FileUploadResult
    pane_open: PaneOpenResult
    oauth_start: OauthStartResult
    oauth_code: OauthCodeResult
    credential_sign_in: CredentialSignInResult
    credential_code: CredentialCodeResult
    credential_wait: CredentialWaitResult
    publish: PublishResult
    rescan: RescanResult
    docs_publish: DocsPublishResult
    render_join: RenderJoinResult
    workflow_run: WorkflowRunResult
    node_settings_update: NodeSettingsUpdateResult
    harness_command: HarnessCommandResult
    extension: _struct_pb2.Struct
    def __init__(self, node_ping: _Optional[_Union[NodePingResult, _Mapping]] = ..., secret_read: _Optional[_Union[SecretReadResult, _Mapping]] = ..., secret_save: _Optional[_Union[SecretSaveResult, _Mapping]] = ..., secret_reseal: _Optional[_Union[SecretResealResult, _Mapping]] = ..., secret_reveal: _Optional[_Union[SecretRevealResult, _Mapping]] = ..., agent_wake: _Optional[_Union[AgentWakeResult, _Mapping]] = ..., agent_prompt: _Optional[_Union[AgentPromptResult, _Mapping]] = ..., agent_stop: _Optional[_Union[AgentStopResult, _Mapping]] = ..., terminal_open: _Optional[_Union[TerminalOpenResult, _Mapping]] = ..., terminal_drive: _Optional[_Union[TerminalDriveResult, _Mapping]] = ..., session_answer: _Optional[_Union[SessionAnswerResult, _Mapping]] = ..., permission_add: _Optional[_Union[PermissionAddResult, _Mapping]] = ..., permission_list: _Optional[_Union[PermissionListResult, _Mapping]] = ..., spawn: _Optional[_Union[SpawnResult, _Mapping]] = ..., health_check: _Optional[_Union[HealthCheckResult, _Mapping]] = ..., health_fix: _Optional[_Union[HealthFixResult, _Mapping]] = ..., agents_register: _Optional[_Union[AgentsRegisterResult, _Mapping]] = ..., agents_move: _Optional[_Union[AgentsMoveResult, _Mapping]] = ..., mcp_changed: _Optional[_Union[McpChangedResult, _Mapping]] = ..., file_offer: _Optional[_Union[FileOfferResult, _Mapping]] = ..., file_fetch: _Optional[_Union[FileFetchResult, _Mapping]] = ..., file_upload: _Optional[_Union[FileUploadResult, _Mapping]] = ..., pane_open: _Optional[_Union[PaneOpenResult, _Mapping]] = ..., oauth_start: _Optional[_Union[OauthStartResult, _Mapping]] = ..., oauth_code: _Optional[_Union[OauthCodeResult, _Mapping]] = ..., credential_sign_in: _Optional[_Union[CredentialSignInResult, _Mapping]] = ..., credential_code: _Optional[_Union[CredentialCodeResult, _Mapping]] = ..., credential_wait: _Optional[_Union[CredentialWaitResult, _Mapping]] = ..., publish: _Optional[_Union[PublishResult, _Mapping]] = ..., rescan: _Optional[_Union[RescanResult, _Mapping]] = ..., docs_publish: _Optional[_Union[DocsPublishResult, _Mapping]] = ..., render_join: _Optional[_Union[RenderJoinResult, _Mapping]] = ..., workflow_run: _Optional[_Union[WorkflowRunResult, _Mapping]] = ..., node_settings_update: _Optional[_Union[NodeSettingsUpdateResult, _Mapping]] = ..., harness_command: _Optional[_Union[HarnessCommandResult, _Mapping]] = ..., extension: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ...) -> None: ...

class NodePingParams(_message.Message):
    __slots__ = ("delay_ms",)
    DELAY_MS_FIELD_NUMBER: _ClassVar[int]
    delay_ms: _duration_pb2.Duration
    def __init__(self, delay_ms: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ...) -> None: ...

class NodePingResult(_message.Message):
    __slots__ = ("node", "version")
    NODE_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    node: str
    version: str
    def __init__(self, node: _Optional[str] = ..., version: _Optional[str] = ...) -> None: ...

class SecretReadParams(_message.Message):
    __slots__ = ("secret_version", "path", "cwd", "keys", "machines")
    SECRET_VERSION_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    CWD_FIELD_NUMBER: _ClassVar[int]
    KEYS_FIELD_NUMBER: _ClassVar[int]
    MACHINES_FIELD_NUMBER: _ClassVar[int]
    secret_version: _refs_pb2.SecretVersionRef
    path: str
    cwd: str
    keys: _containers.RepeatedScalarFieldContainer[str]
    machines: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MachineRef]
    def __init__(self, secret_version: _Optional[_Union[_refs_pb2.SecretVersionRef, _Mapping]] = ..., path: _Optional[str] = ..., cwd: _Optional[str] = ..., keys: _Optional[_Iterable[str]] = ..., machines: _Optional[_Iterable[_Union[_refs_pb2.MachineRef, _Mapping]]] = ...) -> None: ...

class SecretReadResult(_message.Message):
    __slots__ = ("post",)
    POST_FIELD_NUMBER: _ClassVar[int]
    post: _refs_pb2.PostRef
    def __init__(self, post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ...) -> None: ...

class SecretSaveParams(_message.Message):
    __slots__ = ("secret_version", "path", "cwd", "overwrite")
    SECRET_VERSION_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    CWD_FIELD_NUMBER: _ClassVar[int]
    OVERWRITE_FIELD_NUMBER: _ClassVar[int]
    secret_version: _refs_pb2.SecretVersionRef
    path: str
    cwd: str
    overwrite: bool
    def __init__(self, secret_version: _Optional[_Union[_refs_pb2.SecretVersionRef, _Mapping]] = ..., path: _Optional[str] = ..., cwd: _Optional[str] = ..., overwrite: _Optional[bool] = ...) -> None: ...

class SecretSaveResult(_message.Message):
    __slots__ = ("path",)
    PATH_FIELD_NUMBER: _ClassVar[int]
    path: str
    def __init__(self, path: _Optional[str] = ...) -> None: ...

class SecretResealParams(_message.Message):
    __slots__ = ("secret_version", "machines")
    SECRET_VERSION_FIELD_NUMBER: _ClassVar[int]
    MACHINES_FIELD_NUMBER: _ClassVar[int]
    secret_version: _refs_pb2.SecretVersionRef
    machines: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MachineRef]
    def __init__(self, secret_version: _Optional[_Union[_refs_pb2.SecretVersionRef, _Mapping]] = ..., machines: _Optional[_Iterable[_Union[_refs_pb2.MachineRef, _Mapping]]] = ...) -> None: ...

class SecretResealResult(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class SecretRevealParams(_message.Message):
    __slots__ = ("secret", "secret_version", "version", "sealed", "signed")
    SECRET_FIELD_NUMBER: _ClassVar[int]
    SECRET_VERSION_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    SEALED_FIELD_NUMBER: _ClassVar[int]
    SIGNED_FIELD_NUMBER: _ClassVar[int]
    secret: _refs_pb2.SecretRef
    secret_version: _refs_pb2.SecretVersionRef
    version: int
    sealed: str
    signed: _signed_pb2.Signed
    def __init__(self, secret: _Optional[_Union[_refs_pb2.SecretRef, _Mapping]] = ..., secret_version: _Optional[_Union[_refs_pb2.SecretVersionRef, _Mapping]] = ..., version: _Optional[int] = ..., sealed: _Optional[str] = ..., signed: _Optional[_Union[_signed_pb2.Signed, _Mapping]] = ...) -> None: ...

class SecretRevealResult(_message.Message):
    __slots__ = ("sealed", "device")
    SEALED_FIELD_NUMBER: _ClassVar[int]
    DEVICE_FIELD_NUMBER: _ClassVar[int]
    sealed: str
    device: str
    def __init__(self, sealed: _Optional[str] = ..., device: _Optional[str] = ...) -> None: ...

class McpRecord(_message.Message):
    __slots__ = ("name", "transport", "url", "command", "args", "headers", "env", "auth", "secrets", "agents")
    class Auth(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        AUTH_UNSPECIFIED: _ClassVar[McpRecord.Auth]
        AUTH_NONE: _ClassVar[McpRecord.Auth]
        AUTH_HEADER: _ClassVar[McpRecord.Auth]
        AUTH_OAUTH: _ClassVar[McpRecord.Auth]
    AUTH_UNSPECIFIED: McpRecord.Auth
    AUTH_NONE: McpRecord.Auth
    AUTH_HEADER: McpRecord.Auth
    AUTH_OAUTH: McpRecord.Auth
    class HeadersEntry(_message.Message):
        __slots__ = ("key", "value")
        KEY_FIELD_NUMBER: _ClassVar[int]
        VALUE_FIELD_NUMBER: _ClassVar[int]
        key: str
        value: str
        def __init__(self, key: _Optional[str] = ..., value: _Optional[str] = ...) -> None: ...
    class EnvEntry(_message.Message):
        __slots__ = ("key", "value")
        KEY_FIELD_NUMBER: _ClassVar[int]
        VALUE_FIELD_NUMBER: _ClassVar[int]
        key: str
        value: str
        def __init__(self, key: _Optional[str] = ..., value: _Optional[str] = ...) -> None: ...
    class SecretsEntry(_message.Message):
        __slots__ = ("key", "value")
        KEY_FIELD_NUMBER: _ClassVar[int]
        VALUE_FIELD_NUMBER: _ClassVar[int]
        key: str
        value: McpRecord.Seal
        def __init__(self, key: _Optional[str] = ..., value: _Optional[_Union[McpRecord.Seal, _Mapping]] = ...) -> None: ...
    class Seal(_message.Message):
        __slots__ = ("secret_version", "sealed")
        SECRET_VERSION_FIELD_NUMBER: _ClassVar[int]
        SEALED_FIELD_NUMBER: _ClassVar[int]
        secret_version: _refs_pb2.SecretVersionRef
        sealed: str
        def __init__(self, secret_version: _Optional[_Union[_refs_pb2.SecretVersionRef, _Mapping]] = ..., sealed: _Optional[str] = ...) -> None: ...
    NAME_FIELD_NUMBER: _ClassVar[int]
    TRANSPORT_FIELD_NUMBER: _ClassVar[int]
    URL_FIELD_NUMBER: _ClassVar[int]
    COMMAND_FIELD_NUMBER: _ClassVar[int]
    ARGS_FIELD_NUMBER: _ClassVar[int]
    HEADERS_FIELD_NUMBER: _ClassVar[int]
    ENV_FIELD_NUMBER: _ClassVar[int]
    AUTH_FIELD_NUMBER: _ClassVar[int]
    SECRETS_FIELD_NUMBER: _ClassVar[int]
    AGENTS_FIELD_NUMBER: _ClassVar[int]
    name: str
    transport: _extensions_pb2.McpServer.Transport
    url: str
    command: str
    args: _containers.RepeatedScalarFieldContainer[str]
    headers: _containers.ScalarMap[str, str]
    env: _containers.ScalarMap[str, str]
    auth: McpRecord.Auth
    secrets: _containers.MessageMap[str, McpRecord.Seal]
    agents: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
    def __init__(self, name: _Optional[str] = ..., transport: _Optional[_Union[_extensions_pb2.McpServer.Transport, str]] = ..., url: _Optional[str] = ..., command: _Optional[str] = ..., args: _Optional[_Iterable[str]] = ..., headers: _Optional[_Mapping[str, str]] = ..., env: _Optional[_Mapping[str, str]] = ..., auth: _Optional[_Union[McpRecord.Auth, str]] = ..., secrets: _Optional[_Mapping[str, McpRecord.Seal]] = ..., agents: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ...) -> None: ...

class MissingDependency(_message.Message):
    __slots__ = ("id", "why", "how")
    ID_FIELD_NUMBER: _ClassVar[int]
    WHY_FIELD_NUMBER: _ClassVar[int]
    HOW_FIELD_NUMBER: _ClassVar[int]
    id: str
    why: str
    how: str
    def __init__(self, id: _Optional[str] = ..., why: _Optional[str] = ..., how: _Optional[str] = ...) -> None: ...

class AgentWakeParams(_message.Message):
    __slots__ = ("run", "agent", "folder", "harness", "model", "mcp", "session", "behaviors", "mcp_servers", "mcp_records", "permissions", "profile", "notes", "missing", "prompt", "resident", "permission_mode", "allowed_tools", "eyes", "person", "channel")
    class Session(_message.Message):
        __slots__ = ("id", "how")
        class How(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
            __slots__ = ()
            HOW_UNSPECIFIED: _ClassVar[AgentWakeParams.Session.How]
            HOW_NEW: _ClassVar[AgentWakeParams.Session.How]
            HOW_RESUME: _ClassVar[AgentWakeParams.Session.How]
        HOW_UNSPECIFIED: AgentWakeParams.Session.How
        HOW_NEW: AgentWakeParams.Session.How
        HOW_RESUME: AgentWakeParams.Session.How
        ID_FIELD_NUMBER: _ClassVar[int]
        HOW_FIELD_NUMBER: _ClassVar[int]
        id: str
        how: AgentWakeParams.Session.How
        def __init__(self, id: _Optional[str] = ..., how: _Optional[_Union[AgentWakeParams.Session.How, str]] = ...) -> None: ...
    RUN_FIELD_NUMBER: _ClassVar[int]
    AGENT_FIELD_NUMBER: _ClassVar[int]
    FOLDER_FIELD_NUMBER: _ClassVar[int]
    HARNESS_FIELD_NUMBER: _ClassVar[int]
    MODEL_FIELD_NUMBER: _ClassVar[int]
    MCP_FIELD_NUMBER: _ClassVar[int]
    SESSION_FIELD_NUMBER: _ClassVar[int]
    BEHAVIORS_FIELD_NUMBER: _ClassVar[int]
    MCP_SERVERS_FIELD_NUMBER: _ClassVar[int]
    MCP_RECORDS_FIELD_NUMBER: _ClassVar[int]
    PERMISSIONS_FIELD_NUMBER: _ClassVar[int]
    PROFILE_FIELD_NUMBER: _ClassVar[int]
    NOTES_FIELD_NUMBER: _ClassVar[int]
    MISSING_FIELD_NUMBER: _ClassVar[int]
    PROMPT_FIELD_NUMBER: _ClassVar[int]
    RESIDENT_FIELD_NUMBER: _ClassVar[int]
    PERMISSION_MODE_FIELD_NUMBER: _ClassVar[int]
    ALLOWED_TOOLS_FIELD_NUMBER: _ClassVar[int]
    EYES_FIELD_NUMBER: _ClassVar[int]
    PERSON_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    run: _refs_pb2.RunRef
    agent: _refs_pb2.MemberRef
    folder: str
    harness: str
    model: str
    mcp: _agents_pb2.Agent.Tools
    session: AgentWakeParams.Session
    behaviors: _containers.RepeatedCompositeFieldContainer[_refs_pb2.ExtensionRef]
    mcp_servers: _containers.RepeatedScalarFieldContainer[str]
    mcp_records: _containers.RepeatedCompositeFieldContainer[McpRecord]
    permissions: _containers.RepeatedScalarFieldContainer[str]
    profile: _refs_pb2.ExtensionRef
    notes: str
    missing: _containers.RepeatedCompositeFieldContainer[MissingDependency]
    prompt: str
    resident: bool
    permission_mode: str
    allowed_tools: _containers.RepeatedScalarFieldContainer[str]
    eyes: _refs_pb2.PostRef
    person: _refs_pb2.MemberRef
    channel: _refs_pb2.ChannelRef
    def __init__(self, run: _Optional[_Union[_refs_pb2.RunRef, _Mapping]] = ..., agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., folder: _Optional[str] = ..., harness: _Optional[str] = ..., model: _Optional[str] = ..., mcp: _Optional[_Union[_agents_pb2.Agent.Tools, str]] = ..., session: _Optional[_Union[AgentWakeParams.Session, _Mapping]] = ..., behaviors: _Optional[_Iterable[_Union[_refs_pb2.ExtensionRef, _Mapping]]] = ..., mcp_servers: _Optional[_Iterable[str]] = ..., mcp_records: _Optional[_Iterable[_Union[McpRecord, _Mapping]]] = ..., permissions: _Optional[_Iterable[str]] = ..., profile: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., notes: _Optional[str] = ..., missing: _Optional[_Iterable[_Union[MissingDependency, _Mapping]]] = ..., prompt: _Optional[str] = ..., resident: _Optional[bool] = ..., permission_mode: _Optional[str] = ..., allowed_tools: _Optional[_Iterable[str]] = ..., eyes: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., person: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ...) -> None: ...

class AgentWakeResult(_message.Message):
    __slots__ = ("state", "pane", "pid", "into_run")
    STATE_FIELD_NUMBER: _ClassVar[int]
    PANE_FIELD_NUMBER: _ClassVar[int]
    PID_FIELD_NUMBER: _ClassVar[int]
    INTO_RUN_FIELD_NUMBER: _ClassVar[int]
    state: str
    pane: str
    pid: int
    into_run: _refs_pb2.RunRef
    def __init__(self, state: _Optional[str] = ..., pane: _Optional[str] = ..., pid: _Optional[int] = ..., into_run: _Optional[_Union[_refs_pb2.RunRef, _Mapping]] = ...) -> None: ...

class AgentPromptParams(_message.Message):
    __slots__ = ("run", "agent", "text", "eyes", "person", "channel")
    RUN_FIELD_NUMBER: _ClassVar[int]
    AGENT_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    EYES_FIELD_NUMBER: _ClassVar[int]
    PERSON_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    run: _refs_pb2.RunRef
    agent: _refs_pb2.MemberRef
    text: str
    eyes: _refs_pb2.PostRef
    person: _refs_pb2.MemberRef
    channel: _refs_pb2.ChannelRef
    def __init__(self, run: _Optional[_Union[_refs_pb2.RunRef, _Mapping]] = ..., agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., text: _Optional[str] = ..., eyes: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., person: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ...) -> None: ...

class AgentPromptResult(_message.Message):
    __slots__ = ("state", "reason")
    STATE_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    state: str
    reason: str
    def __init__(self, state: _Optional[str] = ..., reason: _Optional[str] = ...) -> None: ...

class AgentStopParams(_message.Message):
    __slots__ = ("agent",)
    AGENT_FIELD_NUMBER: _ClassVar[int]
    agent: _refs_pb2.MemberRef
    def __init__(self, agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ...) -> None: ...

class AgentStopResult(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class SpawnParams(_message.Message):
    __slots__ = ("agent", "harness", "dir", "channel", "spawned_by", "card", "model", "profile", "profile_version", "resident", "task", "setup")
    class Setup(_message.Message):
        __slots__ = ("approvals", "ran")
        APPROVALS_FIELD_NUMBER: _ClassVar[int]
        RAN_FIELD_NUMBER: _ClassVar[int]
        approvals: _containers.RepeatedCompositeFieldContainer[_refs_pb2.ApprovalRef]
        ran: bool
        def __init__(self, approvals: _Optional[_Iterable[_Union[_refs_pb2.ApprovalRef, _Mapping]]] = ..., ran: _Optional[bool] = ...) -> None: ...
    AGENT_FIELD_NUMBER: _ClassVar[int]
    HARNESS_FIELD_NUMBER: _ClassVar[int]
    DIR_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    SPAWNED_BY_FIELD_NUMBER: _ClassVar[int]
    CARD_FIELD_NUMBER: _ClassVar[int]
    MODEL_FIELD_NUMBER: _ClassVar[int]
    PROFILE_FIELD_NUMBER: _ClassVar[int]
    PROFILE_VERSION_FIELD_NUMBER: _ClassVar[int]
    RESIDENT_FIELD_NUMBER: _ClassVar[int]
    TASK_FIELD_NUMBER: _ClassVar[int]
    SETUP_FIELD_NUMBER: _ClassVar[int]
    agent: _refs_pb2.MemberRef
    harness: str
    dir: str
    channel: _refs_pb2.ChannelRef
    spawned_by: _refs_pb2.MemberRef
    card: _refs_pb2.PostRef
    model: str
    profile: _refs_pb2.ExtensionRef
    profile_version: str
    resident: bool
    task: str
    setup: SpawnParams.Setup
    def __init__(self, agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., harness: _Optional[str] = ..., dir: _Optional[str] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ..., spawned_by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., card: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., model: _Optional[str] = ..., profile: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., profile_version: _Optional[str] = ..., resident: _Optional[bool] = ..., task: _Optional[str] = ..., setup: _Optional[_Union[SpawnParams.Setup, _Mapping]] = ...) -> None: ...

class SpawnResult(_message.Message):
    __slots__ = ("post", "profile_missing")
    POST_FIELD_NUMBER: _ClassVar[int]
    PROFILE_MISSING_FIELD_NUMBER: _ClassVar[int]
    post: _refs_pb2.PostRef
    profile_missing: str
    def __init__(self, post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., profile_missing: _Optional[str] = ...) -> None: ...

class DespawnParams(_message.Message):
    __slots__ = ("agent",)
    AGENT_FIELD_NUMBER: _ClassVar[int]
    agent: _refs_pb2.MemberRef
    def __init__(self, agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ...) -> None: ...

class RenameAgentParams(_message.Message):
    __slots__ = ("agent", "new")
    AGENT_FIELD_NUMBER: _ClassVar[int]
    NEW_FIELD_NUMBER: _ClassVar[int]
    agent: _refs_pb2.MemberRef
    new: str
    def __init__(self, agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., new: _Optional[str] = ...) -> None: ...

class AgentsRegisterParams(_message.Message):
    __slots__ = ("agents", "folders")
    class FoldersEntry(_message.Message):
        __slots__ = ("key", "value")
        KEY_FIELD_NUMBER: _ClassVar[int]
        VALUE_FIELD_NUMBER: _ClassVar[int]
        key: str
        value: str
        def __init__(self, key: _Optional[str] = ..., value: _Optional[str] = ...) -> None: ...
    AGENTS_FIELD_NUMBER: _ClassVar[int]
    FOLDERS_FIELD_NUMBER: _ClassVar[int]
    agents: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
    folders: _containers.ScalarMap[str, str]
    def __init__(self, agents: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ..., folders: _Optional[_Mapping[str, str]] = ...) -> None: ...

class AgentsRegisterResult(_message.Message):
    __slots__ = ("registered", "refused")
    class RefusedEntry(_message.Message):
        __slots__ = ("key", "value")
        KEY_FIELD_NUMBER: _ClassVar[int]
        VALUE_FIELD_NUMBER: _ClassVar[int]
        key: str
        value: str
        def __init__(self, key: _Optional[str] = ..., value: _Optional[str] = ...) -> None: ...
    REGISTERED_FIELD_NUMBER: _ClassVar[int]
    REFUSED_FIELD_NUMBER: _ClassVar[int]
    registered: _containers.RepeatedScalarFieldContainer[str]
    refused: _containers.ScalarMap[str, str]
    def __init__(self, registered: _Optional[_Iterable[str]] = ..., refused: _Optional[_Mapping[str, str]] = ...) -> None: ...

class AgentsMoveParams(_message.Message):
    __slots__ = ("agent", "session_id", "folder", "dry_run", "model", "mcp", "mcp_servers", "mcp_records", "permissions", "signed", "to", "to_key", "to_folder", "from_machine", "conversation", "from_folder", "from_home", "back_from")
    AGENT_FIELD_NUMBER: _ClassVar[int]
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    FOLDER_FIELD_NUMBER: _ClassVar[int]
    DRY_RUN_FIELD_NUMBER: _ClassVar[int]
    MODEL_FIELD_NUMBER: _ClassVar[int]
    MCP_FIELD_NUMBER: _ClassVar[int]
    MCP_SERVERS_FIELD_NUMBER: _ClassVar[int]
    MCP_RECORDS_FIELD_NUMBER: _ClassVar[int]
    PERMISSIONS_FIELD_NUMBER: _ClassVar[int]
    SIGNED_FIELD_NUMBER: _ClassVar[int]
    TO_FIELD_NUMBER: _ClassVar[int]
    TO_KEY_FIELD_NUMBER: _ClassVar[int]
    TO_FOLDER_FIELD_NUMBER: _ClassVar[int]
    FROM_MACHINE_FIELD_NUMBER: _ClassVar[int]
    CONVERSATION_FIELD_NUMBER: _ClassVar[int]
    FROM_FOLDER_FIELD_NUMBER: _ClassVar[int]
    FROM_HOME_FIELD_NUMBER: _ClassVar[int]
    BACK_FROM_FIELD_NUMBER: _ClassVar[int]
    agent: _refs_pb2.MemberRef
    session_id: str
    folder: str
    dry_run: bool
    model: str
    mcp: _agents_pb2.Agent.Tools
    mcp_servers: _containers.RepeatedScalarFieldContainer[str]
    mcp_records: _containers.RepeatedCompositeFieldContainer[McpRecord]
    permissions: _containers.RepeatedScalarFieldContainer[str]
    signed: _signed_pb2.Signed
    to: _refs_pb2.MachineRef
    to_key: str
    to_folder: str
    from_machine: _refs_pb2.MachineRef
    conversation: Conversation
    from_folder: str
    from_home: str
    back_from: _refs_pb2.JobRef
    def __init__(self, agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., session_id: _Optional[str] = ..., folder: _Optional[str] = ..., dry_run: _Optional[bool] = ..., model: _Optional[str] = ..., mcp: _Optional[_Union[_agents_pb2.Agent.Tools, str]] = ..., mcp_servers: _Optional[_Iterable[str]] = ..., mcp_records: _Optional[_Iterable[_Union[McpRecord, _Mapping]]] = ..., permissions: _Optional[_Iterable[str]] = ..., signed: _Optional[_Union[_signed_pb2.Signed, _Mapping]] = ..., to: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., to_key: _Optional[str] = ..., to_folder: _Optional[str] = ..., from_machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., conversation: _Optional[_Union[Conversation, _Mapping]] = ..., from_folder: _Optional[str] = ..., from_home: _Optional[str] = ..., back_from: _Optional[_Union[_refs_pb2.JobRef, _Mapping]] = ...) -> None: ...

class Conversation(_message.Message):
    __slots__ = ("sha256", "size", "iroh", "relay", "addrs")
    SHA256_FIELD_NUMBER: _ClassVar[int]
    SIZE_FIELD_NUMBER: _ClassVar[int]
    IROH_FIELD_NUMBER: _ClassVar[int]
    RELAY_FIELD_NUMBER: _ClassVar[int]
    ADDRS_FIELD_NUMBER: _ClassVar[int]
    sha256: str
    size: int
    iroh: str
    relay: str
    addrs: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, sha256: _Optional[str] = ..., size: _Optional[int] = ..., iroh: _Optional[str] = ..., relay: _Optional[str] = ..., addrs: _Optional[_Iterable[str]] = ...) -> None: ...

class AgentsMoveResult(_message.Message):
    __slots__ = ("state", "machine", "lives", "pid", "new_pane", "folder", "home", "session_id", "sealed", "size", "offer", "next")
    class Offer(_message.Message):
        __slots__ = ("iroh", "relay", "addrs")
        IROH_FIELD_NUMBER: _ClassVar[int]
        RELAY_FIELD_NUMBER: _ClassVar[int]
        ADDRS_FIELD_NUMBER: _ClassVar[int]
        iroh: str
        relay: str
        addrs: _containers.RepeatedScalarFieldContainer[str]
        def __init__(self, iroh: _Optional[str] = ..., relay: _Optional[str] = ..., addrs: _Optional[_Iterable[str]] = ...) -> None: ...
    STATE_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    LIVES_FIELD_NUMBER: _ClassVar[int]
    PID_FIELD_NUMBER: _ClassVar[int]
    NEW_PANE_FIELD_NUMBER: _ClassVar[int]
    FOLDER_FIELD_NUMBER: _ClassVar[int]
    HOME_FIELD_NUMBER: _ClassVar[int]
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    SEALED_FIELD_NUMBER: _ClassVar[int]
    SIZE_FIELD_NUMBER: _ClassVar[int]
    OFFER_FIELD_NUMBER: _ClassVar[int]
    NEXT_FIELD_NUMBER: _ClassVar[int]
    state: str
    machine: _refs_pb2.MachineRef
    lives: bool
    pid: int
    new_pane: str
    folder: str
    home: str
    session_id: str
    sealed: str
    size: int
    offer: AgentsMoveResult.Offer
    next: _refs_pb2.JobRef
    def __init__(self, state: _Optional[str] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., lives: _Optional[bool] = ..., pid: _Optional[int] = ..., new_pane: _Optional[str] = ..., folder: _Optional[str] = ..., home: _Optional[str] = ..., session_id: _Optional[str] = ..., sealed: _Optional[str] = ..., size: _Optional[int] = ..., offer: _Optional[_Union[AgentsMoveResult.Offer, _Mapping]] = ..., next: _Optional[_Union[_refs_pb2.JobRef, _Mapping]] = ...) -> None: ...

class SessionAnswerParams(_message.Message):
    __slots__ = ("question", "agent", "key", "signed", "pane")
    QUESTION_FIELD_NUMBER: _ClassVar[int]
    AGENT_FIELD_NUMBER: _ClassVar[int]
    KEY_FIELD_NUMBER: _ClassVar[int]
    SIGNED_FIELD_NUMBER: _ClassVar[int]
    PANE_FIELD_NUMBER: _ClassVar[int]
    question: _refs_pb2.QuestionRef
    agent: _refs_pb2.MemberRef
    key: str
    signed: _signed_pb2.Signed
    pane: str
    def __init__(self, question: _Optional[_Union[_refs_pb2.QuestionRef, _Mapping]] = ..., agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., key: _Optional[str] = ..., signed: _Optional[_Union[_signed_pb2.Signed, _Mapping]] = ..., pane: _Optional[str] = ...) -> None: ...

class SessionAnswerResult(_message.Message):
    __slots__ = ("question", "key", "label")
    QUESTION_FIELD_NUMBER: _ClassVar[int]
    KEY_FIELD_NUMBER: _ClassVar[int]
    LABEL_FIELD_NUMBER: _ClassVar[int]
    question: _refs_pb2.QuestionRef
    key: str
    label: str
    def __init__(self, question: _Optional[_Union[_refs_pb2.QuestionRef, _Mapping]] = ..., key: _Optional[str] = ..., label: _Optional[str] = ...) -> None: ...

class McpChangedParams(_message.Message):
    __slots__ = ("agents",)
    AGENTS_FIELD_NUMBER: _ClassVar[int]
    agents: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
    def __init__(self, agents: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ...) -> None: ...

class McpChangedResult(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class TerminalOpenParams(_message.Message):
    __slots__ = ("terminal", "kind", "agent", "folder", "cols", "rows", "sealed_key", "keys", "open_id", "signed", "driver", "driver_until", "driver_mode", "command")
    TERMINAL_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    AGENT_FIELD_NUMBER: _ClassVar[int]
    FOLDER_FIELD_NUMBER: _ClassVar[int]
    COLS_FIELD_NUMBER: _ClassVar[int]
    ROWS_FIELD_NUMBER: _ClassVar[int]
    SEALED_KEY_FIELD_NUMBER: _ClassVar[int]
    KEYS_FIELD_NUMBER: _ClassVar[int]
    OPEN_ID_FIELD_NUMBER: _ClassVar[int]
    SIGNED_FIELD_NUMBER: _ClassVar[int]
    DRIVER_FIELD_NUMBER: _ClassVar[int]
    DRIVER_UNTIL_FIELD_NUMBER: _ClassVar[int]
    DRIVER_MODE_FIELD_NUMBER: _ClassVar[int]
    COMMAND_FIELD_NUMBER: _ClassVar[int]
    terminal: _refs_pb2.TerminalRef
    kind: _terminals_pb2.Terminal.Kind
    agent: _refs_pb2.MemberRef
    folder: str
    cols: int
    rows: int
    sealed_key: str
    keys: bool
    open_id: str
    signed: _signed_pb2.Signed
    driver: str
    driver_until: _timestamp_pb2.Timestamp
    driver_mode: _terminals_pb2.Terminal.DriverMode
    command: str
    def __init__(self, terminal: _Optional[_Union[_refs_pb2.TerminalRef, _Mapping]] = ..., kind: _Optional[_Union[_terminals_pb2.Terminal.Kind, str]] = ..., agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., folder: _Optional[str] = ..., cols: _Optional[int] = ..., rows: _Optional[int] = ..., sealed_key: _Optional[str] = ..., keys: _Optional[bool] = ..., open_id: _Optional[str] = ..., signed: _Optional[_Union[_signed_pb2.Signed, _Mapping]] = ..., driver: _Optional[str] = ..., driver_until: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., driver_mode: _Optional[_Union[_terminals_pb2.Terminal.DriverMode, str]] = ..., command: _Optional[str] = ...) -> None: ...

class TerminalOpenResult(_message.Message):
    __slots__ = ("terminal", "kind", "agent", "pane", "folder", "cols", "rows", "seconds", "bytes_in", "bytes_out")
    TERMINAL_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    AGENT_FIELD_NUMBER: _ClassVar[int]
    PANE_FIELD_NUMBER: _ClassVar[int]
    FOLDER_FIELD_NUMBER: _ClassVar[int]
    COLS_FIELD_NUMBER: _ClassVar[int]
    ROWS_FIELD_NUMBER: _ClassVar[int]
    SECONDS_FIELD_NUMBER: _ClassVar[int]
    BYTES_IN_FIELD_NUMBER: _ClassVar[int]
    BYTES_OUT_FIELD_NUMBER: _ClassVar[int]
    terminal: _refs_pb2.TerminalRef
    kind: _terminals_pb2.Terminal.Kind
    agent: _refs_pb2.MemberRef
    pane: str
    folder: str
    cols: int
    rows: int
    seconds: _duration_pb2.Duration
    bytes_in: int
    bytes_out: int
    def __init__(self, terminal: _Optional[_Union[_refs_pb2.TerminalRef, _Mapping]] = ..., kind: _Optional[_Union[_terminals_pb2.Terminal.Kind, str]] = ..., agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., pane: _Optional[str] = ..., folder: _Optional[str] = ..., cols: _Optional[int] = ..., rows: _Optional[int] = ..., seconds: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ..., bytes_in: _Optional[int] = ..., bytes_out: _Optional[int] = ...) -> None: ...

class TerminalDriveParams(_message.Message):
    __slots__ = ("terminal", "driver", "op", "text", "keys", "lines", "pattern", "timeout")
    class Op(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        OP_UNSPECIFIED: _ClassVar[TerminalDriveParams.Op]
        OP_SEND: _ClassVar[TerminalDriveParams.Op]
        OP_READ: _ClassVar[TerminalDriveParams.Op]
        OP_WAIT: _ClassVar[TerminalDriveParams.Op]
    OP_UNSPECIFIED: TerminalDriveParams.Op
    OP_SEND: TerminalDriveParams.Op
    OP_READ: TerminalDriveParams.Op
    OP_WAIT: TerminalDriveParams.Op
    TERMINAL_FIELD_NUMBER: _ClassVar[int]
    DRIVER_FIELD_NUMBER: _ClassVar[int]
    OP_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    KEYS_FIELD_NUMBER: _ClassVar[int]
    LINES_FIELD_NUMBER: _ClassVar[int]
    PATTERN_FIELD_NUMBER: _ClassVar[int]
    TIMEOUT_FIELD_NUMBER: _ClassVar[int]
    terminal: _refs_pb2.TerminalRef
    driver: _refs_pb2.MemberRef
    op: TerminalDriveParams.Op
    text: str
    keys: _containers.RepeatedScalarFieldContainer[str]
    lines: int
    pattern: str
    timeout: _duration_pb2.Duration
    def __init__(self, terminal: _Optional[_Union[_refs_pb2.TerminalRef, _Mapping]] = ..., driver: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., op: _Optional[_Union[TerminalDriveParams.Op, str]] = ..., text: _Optional[str] = ..., keys: _Optional[_Iterable[str]] = ..., lines: _Optional[int] = ..., pattern: _Optional[str] = ..., timeout: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ...) -> None: ...

class TerminalDriveResult(_message.Message):
    __slots__ = ("text", "sent", "matched")
    TEXT_FIELD_NUMBER: _ClassVar[int]
    SENT_FIELD_NUMBER: _ClassVar[int]
    MATCHED_FIELD_NUMBER: _ClassVar[int]
    text: str
    sent: int
    matched: bool
    def __init__(self, text: _Optional[str] = ..., sent: _Optional[int] = ..., matched: _Optional[bool] = ...) -> None: ...

class PaneOpenParams(_message.Message):
    __slots__ = ("pane", "extension", "open", "target", "context", "viewer", "sealed_key", "open_id", "signed", "call")
    class Context(_message.Message):
        __slots__ = ("item", "agent", "post", "file", "path", "line", "end", "channel")
        ITEM_FIELD_NUMBER: _ClassVar[int]
        AGENT_FIELD_NUMBER: _ClassVar[int]
        POST_FIELD_NUMBER: _ClassVar[int]
        FILE_FIELD_NUMBER: _ClassVar[int]
        PATH_FIELD_NUMBER: _ClassVar[int]
        LINE_FIELD_NUMBER: _ClassVar[int]
        END_FIELD_NUMBER: _ClassVar[int]
        CHANNEL_FIELD_NUMBER: _ClassVar[int]
        item: _refs_pb2.ItemRef
        agent: _refs_pb2.MemberRef
        post: _refs_pb2.PostRef
        file: _refs_pb2.FileRef
        path: str
        line: int
        end: int
        channel: _refs_pb2.ChannelRef
        def __init__(self, item: _Optional[_Union[_refs_pb2.ItemRef, _Mapping]] = ..., agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., file: _Optional[_Union[_refs_pb2.FileRef, _Mapping]] = ..., path: _Optional[str] = ..., line: _Optional[int] = ..., end: _Optional[int] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ...) -> None: ...
    class Viewer(_message.Message):
        __slots__ = ("person", "device")
        PERSON_FIELD_NUMBER: _ClassVar[int]
        DEVICE_FIELD_NUMBER: _ClassVar[int]
        person: _refs_pb2.MemberRef
        device: str
        def __init__(self, person: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., device: _Optional[str] = ...) -> None: ...
    PANE_FIELD_NUMBER: _ClassVar[int]
    EXTENSION_FIELD_NUMBER: _ClassVar[int]
    OPEN_FIELD_NUMBER: _ClassVar[int]
    TARGET_FIELD_NUMBER: _ClassVar[int]
    CONTEXT_FIELD_NUMBER: _ClassVar[int]
    VIEWER_FIELD_NUMBER: _ClassVar[int]
    SEALED_KEY_FIELD_NUMBER: _ClassVar[int]
    OPEN_ID_FIELD_NUMBER: _ClassVar[int]
    SIGNED_FIELD_NUMBER: _ClassVar[int]
    CALL_FIELD_NUMBER: _ClassVar[int]
    pane: _refs_pb2.PaneRef
    extension: _refs_pb2.ExtensionRef
    open: str
    target: _struct_pb2.Struct
    context: PaneOpenParams.Context
    viewer: PaneOpenParams.Viewer
    sealed_key: str
    open_id: str
    signed: _signed_pb2.Signed
    call: _refs_pb2.CallRef
    def __init__(self, pane: _Optional[_Union[_refs_pb2.PaneRef, _Mapping]] = ..., extension: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., open: _Optional[str] = ..., target: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ..., context: _Optional[_Union[PaneOpenParams.Context, _Mapping]] = ..., viewer: _Optional[_Union[PaneOpenParams.Viewer, _Mapping]] = ..., sealed_key: _Optional[str] = ..., open_id: _Optional[str] = ..., signed: _Optional[_Union[_signed_pb2.Signed, _Mapping]] = ..., call: _Optional[_Union[_refs_pb2.CallRef, _Mapping]] = ...) -> None: ...

class PaneOpenResult(_message.Message):
    __slots__ = ("seconds", "inputs", "sent", "dropped", "bytes_down", "bytes_up", "sound_dropped")
    SECONDS_FIELD_NUMBER: _ClassVar[int]
    INPUTS_FIELD_NUMBER: _ClassVar[int]
    SENT_FIELD_NUMBER: _ClassVar[int]
    DROPPED_FIELD_NUMBER: _ClassVar[int]
    BYTES_DOWN_FIELD_NUMBER: _ClassVar[int]
    BYTES_UP_FIELD_NUMBER: _ClassVar[int]
    SOUND_DROPPED_FIELD_NUMBER: _ClassVar[int]
    seconds: _duration_pb2.Duration
    inputs: int
    sent: int
    dropped: int
    bytes_down: int
    bytes_up: int
    sound_dropped: int
    def __init__(self, seconds: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ..., inputs: _Optional[int] = ..., sent: _Optional[int] = ..., dropped: _Optional[int] = ..., bytes_down: _Optional[int] = ..., bytes_up: _Optional[int] = ..., sound_dropped: _Optional[int] = ...) -> None: ...

class PermissionAddParams(_message.Message):
    __slots__ = ("request", "rule", "list", "file", "asked_by", "signed", "channel")
    REQUEST_FIELD_NUMBER: _ClassVar[int]
    RULE_FIELD_NUMBER: _ClassVar[int]
    LIST_FIELD_NUMBER: _ClassVar[int]
    FILE_FIELD_NUMBER: _ClassVar[int]
    ASKED_BY_FIELD_NUMBER: _ClassVar[int]
    SIGNED_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    request: _refs_pb2.PermissionRef
    rule: str
    list: str
    file: str
    asked_by: _refs_pb2.MemberRef
    signed: _signed_pb2.Signed
    channel: _refs_pb2.ChannelRef
    def __init__(self, request: _Optional[_Union[_refs_pb2.PermissionRef, _Mapping]] = ..., rule: _Optional[str] = ..., list: _Optional[str] = ..., file: _Optional[str] = ..., asked_by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., signed: _Optional[_Union[_signed_pb2.Signed, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ...) -> None: ...

class PermissionAddResult(_message.Message):
    __slots__ = ("request", "rule", "list", "file", "added", "device", "again")
    REQUEST_FIELD_NUMBER: _ClassVar[int]
    RULE_FIELD_NUMBER: _ClassVar[int]
    LIST_FIELD_NUMBER: _ClassVar[int]
    FILE_FIELD_NUMBER: _ClassVar[int]
    ADDED_FIELD_NUMBER: _ClassVar[int]
    DEVICE_FIELD_NUMBER: _ClassVar[int]
    AGAIN_FIELD_NUMBER: _ClassVar[int]
    request: _refs_pb2.PermissionRef
    rule: str
    list: str
    file: str
    added: bool
    device: str
    again: bool
    def __init__(self, request: _Optional[_Union[_refs_pb2.PermissionRef, _Mapping]] = ..., rule: _Optional[str] = ..., list: _Optional[str] = ..., file: _Optional[str] = ..., added: _Optional[bool] = ..., device: _Optional[str] = ..., again: _Optional[bool] = ...) -> None: ...

class PermissionListParams(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class PermissionListResult(_message.Message):
    __slots__ = ("machine", "file", "lists")
    class ListsEntry(_message.Message):
        __slots__ = ("key", "value")
        KEY_FIELD_NUMBER: _ClassVar[int]
        VALUE_FIELD_NUMBER: _ClassVar[int]
        key: str
        value: _struct_pb2.ListValue
        def __init__(self, key: _Optional[str] = ..., value: _Optional[_Union[_struct_pb2.ListValue, _Mapping]] = ...) -> None: ...
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    FILE_FIELD_NUMBER: _ClassVar[int]
    LISTS_FIELD_NUMBER: _ClassVar[int]
    machine: _refs_pb2.MachineRef
    file: str
    lists: _containers.MessageMap[str, _struct_pb2.ListValue]
    def __init__(self, machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., file: _Optional[str] = ..., lists: _Optional[_Mapping[str, _struct_pb2.ListValue]] = ...) -> None: ...

class NodeSettingsUpdateParams(_message.Message):
    __slots__ = ("settings", "update_mask", "version")
    SETTINGS_FIELD_NUMBER: _ClassVar[int]
    UPDATE_MASK_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    settings: _node_settings_pb2.NodeSettings
    update_mask: _containers.RepeatedScalarFieldContainer[str]
    version: str
    def __init__(self, settings: _Optional[_Union[_node_settings_pb2.NodeSettings, _Mapping]] = ..., update_mask: _Optional[_Iterable[str]] = ..., version: _Optional[str] = ...) -> None: ...

class NodeSettingsUpdateResult(_message.Message):
    __slots__ = ("settings", "version", "awake", "conflict")
    SETTINGS_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    AWAKE_FIELD_NUMBER: _ClassVar[int]
    CONFLICT_FIELD_NUMBER: _ClassVar[int]
    settings: _node_settings_pb2.NodeSettings
    version: str
    awake: _node_settings_pb2.KeepAwakeStatus
    conflict: bool
    def __init__(self, settings: _Optional[_Union[_node_settings_pb2.NodeSettings, _Mapping]] = ..., version: _Optional[str] = ..., awake: _Optional[_Union[_node_settings_pb2.KeepAwakeStatus, _Mapping]] = ..., conflict: _Optional[bool] = ...) -> None: ...

class HealthCheckParams(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class HealthCheckResult(_message.Message):
    __slots__ = ("parts",)
    class State(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STATE_UNSPECIFIED: _ClassVar[HealthCheckResult.State]
        STATE_OK: _ClassVar[HealthCheckResult.State]
        STATE_FAILING: _ClassVar[HealthCheckResult.State]
        STATE_STOPPED: _ClassVar[HealthCheckResult.State]
        STATE_UNKNOWN: _ClassVar[HealthCheckResult.State]
    STATE_UNSPECIFIED: HealthCheckResult.State
    STATE_OK: HealthCheckResult.State
    STATE_FAILING: HealthCheckResult.State
    STATE_STOPPED: HealthCheckResult.State
    STATE_UNKNOWN: HealthCheckResult.State
    class Part(_message.Message):
        __slots__ = ("id", "kind", "name", "parent", "version", "latest", "state", "needs", "why", "person", "want", "platform")
        ID_FIELD_NUMBER: _ClassVar[int]
        KIND_FIELD_NUMBER: _ClassVar[int]
        NAME_FIELD_NUMBER: _ClassVar[int]
        PARENT_FIELD_NUMBER: _ClassVar[int]
        VERSION_FIELD_NUMBER: _ClassVar[int]
        LATEST_FIELD_NUMBER: _ClassVar[int]
        STATE_FIELD_NUMBER: _ClassVar[int]
        NEEDS_FIELD_NUMBER: _ClassVar[int]
        WHY_FIELD_NUMBER: _ClassVar[int]
        PERSON_FIELD_NUMBER: _ClassVar[int]
        WANT_FIELD_NUMBER: _ClassVar[int]
        PLATFORM_FIELD_NUMBER: _ClassVar[int]
        id: str
        kind: str
        name: str
        parent: str
        version: str
        latest: str
        state: HealthCheckResult.State
        needs: _containers.RepeatedScalarFieldContainer[_nodes_pb2.Health.Action]
        why: str
        person: _refs_pb2.MemberRef
        want: str
        platform: str
        def __init__(self, id: _Optional[str] = ..., kind: _Optional[str] = ..., name: _Optional[str] = ..., parent: _Optional[str] = ..., version: _Optional[str] = ..., latest: _Optional[str] = ..., state: _Optional[_Union[HealthCheckResult.State, str]] = ..., needs: _Optional[_Iterable[_Union[_nodes_pb2.Health.Action, str]]] = ..., why: _Optional[str] = ..., person: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., want: _Optional[str] = ..., platform: _Optional[str] = ...) -> None: ...
    PARTS_FIELD_NUMBER: _ClassVar[int]
    parts: _containers.RepeatedCompositeFieldContainer[HealthCheckResult.Part]
    def __init__(self, parts: _Optional[_Iterable[_Union[HealthCheckResult.Part, _Mapping]]] = ...) -> None: ...

class HealthFixParams(_message.Message):
    __slots__ = ("part", "action", "kind", "parent", "person", "force")
    PART_FIELD_NUMBER: _ClassVar[int]
    ACTION_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    PARENT_FIELD_NUMBER: _ClassVar[int]
    PERSON_FIELD_NUMBER: _ClassVar[int]
    FORCE_FIELD_NUMBER: _ClassVar[int]
    part: str
    action: _nodes_pb2.Health.Action
    kind: str
    parent: str
    person: _refs_pb2.MemberRef
    force: bool
    def __init__(self, part: _Optional[str] = ..., action: _Optional[_Union[_nodes_pb2.Health.Action, str]] = ..., kind: _Optional[str] = ..., parent: _Optional[str] = ..., person: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., force: _Optional[bool] = ...) -> None: ...

class HealthFixResult(_message.Message):
    __slots__ = ("form", "url", "signed_in", "on_machine", "version")
    FORM_FIELD_NUMBER: _ClassVar[int]
    URL_FIELD_NUMBER: _ClassVar[int]
    SIGNED_IN_FIELD_NUMBER: _ClassVar[int]
    ON_MACHINE_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    form: str
    url: str
    signed_in: bool
    on_machine: _refs_pb2.MachineRef
    version: str
    def __init__(self, form: _Optional[str] = ..., url: _Optional[str] = ..., signed_in: _Optional[bool] = ..., on_machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., version: _Optional[str] = ...) -> None: ...

class ExtensionInstallParams(_message.Message):
    __slots__ = ("extension", "version", "want")
    EXTENSION_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    WANT_FIELD_NUMBER: _ClassVar[int]
    extension: _refs_pb2.ExtensionRef
    version: str
    want: str
    def __init__(self, extension: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., version: _Optional[str] = ..., want: _Optional[str] = ...) -> None: ...

class ExtensionRemoveParams(_message.Message):
    __slots__ = ("extension",)
    EXTENSION_FIELD_NUMBER: _ClassVar[int]
    extension: _refs_pb2.ExtensionRef
    def __init__(self, extension: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ...) -> None: ...

class HarnessCommandParams(_message.Message):
    __slots__ = ("harness", "command", "args", "makes", "params")
    HARNESS_FIELD_NUMBER: _ClassVar[int]
    COMMAND_FIELD_NUMBER: _ClassVar[int]
    ARGS_FIELD_NUMBER: _ClassVar[int]
    MAKES_FIELD_NUMBER: _ClassVar[int]
    PARAMS_FIELD_NUMBER: _ClassVar[int]
    harness: _refs_pb2.ExtensionRef
    command: str
    args: _containers.RepeatedScalarFieldContainer[str]
    makes: str
    params: _struct_pb2.Struct
    def __init__(self, harness: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., command: _Optional[str] = ..., args: _Optional[_Iterable[str]] = ..., makes: _Optional[str] = ..., params: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ...) -> None: ...

class HarnessCommandResult(_message.Message):
    __slots__ = ("text", "file", "version")
    TEXT_FIELD_NUMBER: _ClassVar[int]
    FILE_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    text: str
    file: _refs_pb2.FileRef
    version: _refs_pb2.FileVersionRef
    def __init__(self, text: _Optional[str] = ..., file: _Optional[_Union[_refs_pb2.FileRef, _Mapping]] = ..., version: _Optional[_Union[_refs_pb2.FileVersionRef, _Mapping]] = ...) -> None: ...

class OauthStartParams(_message.Message):
    __slots__ = ("extension", "person", "started_by")
    EXTENSION_FIELD_NUMBER: _ClassVar[int]
    PERSON_FIELD_NUMBER: _ClassVar[int]
    STARTED_BY_FIELD_NUMBER: _ClassVar[int]
    extension: _refs_pb2.ExtensionRef
    person: _refs_pb2.MemberRef
    started_by: _refs_pb2.MemberRef
    def __init__(self, extension: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., person: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., started_by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ...) -> None: ...

class OauthStartResult(_message.Message):
    __slots__ = ("url", "signed_in")
    URL_FIELD_NUMBER: _ClassVar[int]
    SIGNED_IN_FIELD_NUMBER: _ClassVar[int]
    url: str
    signed_in: bool
    def __init__(self, url: _Optional[str] = ..., signed_in: _Optional[bool] = ...) -> None: ...

class OauthCodeParams(_message.Message):
    __slots__ = ("extension", "state", "person")
    EXTENSION_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    PERSON_FIELD_NUMBER: _ClassVar[int]
    extension: _refs_pb2.ExtensionRef
    state: str
    person: _refs_pb2.MemberRef
    def __init__(self, extension: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., state: _Optional[str] = ..., person: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ...) -> None: ...

class OauthCodeResult(_message.Message):
    __slots__ = ("person", "tools")
    PERSON_FIELD_NUMBER: _ClassVar[int]
    TOOLS_FIELD_NUMBER: _ClassVar[int]
    person: _struct_pb2.Value
    tools: _struct_pb2.Value
    def __init__(self, person: _Optional[_Union[_struct_pb2.Value, _Mapping]] = ..., tools: _Optional[_Union[_struct_pb2.Value, _Mapping]] = ...) -> None: ...

class CredentialSignInParams(_message.Message):
    __slots__ = ("extension", "form", "label", "person", "sign_in", "start")
    EXTENSION_FIELD_NUMBER: _ClassVar[int]
    FORM_FIELD_NUMBER: _ClassVar[int]
    LABEL_FIELD_NUMBER: _ClassVar[int]
    PERSON_FIELD_NUMBER: _ClassVar[int]
    SIGN_IN_FIELD_NUMBER: _ClassVar[int]
    START_FIELD_NUMBER: _ClassVar[int]
    extension: _refs_pb2.ExtensionRef
    form: str
    label: str
    person: _refs_pb2.MemberRef
    sign_in: _refs_pb2.SignInRef
    start: str
    def __init__(self, extension: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., form: _Optional[str] = ..., label: _Optional[str] = ..., person: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., sign_in: _Optional[_Union[_refs_pb2.SignInRef, _Mapping]] = ..., start: _Optional[str] = ...) -> None: ...

class CredentialSignInResult(_message.Message):
    __slots__ = ("url", "prompt", "secret", "code", "waits", "redirects", "state", "provider_url", "pane")
    URL_FIELD_NUMBER: _ClassVar[int]
    PROMPT_FIELD_NUMBER: _ClassVar[int]
    SECRET_FIELD_NUMBER: _ClassVar[int]
    CODE_FIELD_NUMBER: _ClassVar[int]
    WAITS_FIELD_NUMBER: _ClassVar[int]
    REDIRECTS_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    PROVIDER_URL_FIELD_NUMBER: _ClassVar[int]
    PANE_FIELD_NUMBER: _ClassVar[int]
    url: str
    prompt: str
    secret: _refs_pb2.SecretRef
    code: str
    waits: bool
    redirects: bool
    state: str
    provider_url: str
    pane: _secrets_pb2.SignIn.Pane
    def __init__(self, url: _Optional[str] = ..., prompt: _Optional[str] = ..., secret: _Optional[_Union[_refs_pb2.SecretRef, _Mapping]] = ..., code: _Optional[str] = ..., waits: _Optional[bool] = ..., redirects: _Optional[bool] = ..., state: _Optional[str] = ..., provider_url: _Optional[str] = ..., pane: _Optional[_Union[_secrets_pb2.SignIn.Pane, _Mapping]] = ...) -> None: ...

class CredentialCodeParams(_message.Message):
    __slots__ = ("extension", "form", "label", "sign_in")
    EXTENSION_FIELD_NUMBER: _ClassVar[int]
    FORM_FIELD_NUMBER: _ClassVar[int]
    LABEL_FIELD_NUMBER: _ClassVar[int]
    SIGN_IN_FIELD_NUMBER: _ClassVar[int]
    extension: _refs_pb2.ExtensionRef
    form: str
    label: str
    sign_in: _refs_pb2.SignInRef
    def __init__(self, extension: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., form: _Optional[str] = ..., label: _Optional[str] = ..., sign_in: _Optional[_Union[_refs_pb2.SignInRef, _Mapping]] = ...) -> None: ...

class CredentialCodeResult(_message.Message):
    __slots__ = ("secret", "version", "note")
    SECRET_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    NOTE_FIELD_NUMBER: _ClassVar[int]
    secret: _refs_pb2.SecretRef
    version: int
    note: str
    def __init__(self, secret: _Optional[_Union[_refs_pb2.SecretRef, _Mapping]] = ..., version: _Optional[int] = ..., note: _Optional[str] = ...) -> None: ...

class CredentialWaitParams(_message.Message):
    __slots__ = ("extension", "form", "label", "sign_in")
    EXTENSION_FIELD_NUMBER: _ClassVar[int]
    FORM_FIELD_NUMBER: _ClassVar[int]
    LABEL_FIELD_NUMBER: _ClassVar[int]
    SIGN_IN_FIELD_NUMBER: _ClassVar[int]
    extension: _refs_pb2.ExtensionRef
    form: str
    label: str
    sign_in: _refs_pb2.SignInRef
    def __init__(self, extension: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., form: _Optional[str] = ..., label: _Optional[str] = ..., sign_in: _Optional[_Union[_refs_pb2.SignInRef, _Mapping]] = ...) -> None: ...

class CredentialWaitResult(_message.Message):
    __slots__ = ("secret", "version")
    SECRET_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    secret: _refs_pb2.SecretRef
    version: int
    def __init__(self, secret: _Optional[_Union[_refs_pb2.SecretRef, _Mapping]] = ..., version: _Optional[int] = ...) -> None: ...

class Published(_message.Message):
    __slots__ = ("file", "version", "number", "deduped", "post")
    FILE_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    NUMBER_FIELD_NUMBER: _ClassVar[int]
    DEDUPED_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    file: _refs_pb2.FileRef
    version: _refs_pb2.FileVersionRef
    number: int
    deduped: bool
    post: _refs_pb2.PostRef
    def __init__(self, file: _Optional[_Union[_refs_pb2.FileRef, _Mapping]] = ..., version: _Optional[_Union[_refs_pb2.FileVersionRef, _Mapping]] = ..., number: _Optional[int] = ..., deduped: _Optional[bool] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ...) -> None: ...

class PublishParams(_message.Message):
    __slots__ = ("path", "channel", "text", "caption", "as_is", "link", "job", "by", "in_thread")
    class Link(_message.Message):
        __slots__ = ("url", "label")
        URL_FIELD_NUMBER: _ClassVar[int]
        LABEL_FIELD_NUMBER: _ClassVar[int]
        url: str
        label: str
        def __init__(self, url: _Optional[str] = ..., label: _Optional[str] = ...) -> None: ...
    PATH_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    CAPTION_FIELD_NUMBER: _ClassVar[int]
    AS_IS_FIELD_NUMBER: _ClassVar[int]
    LINK_FIELD_NUMBER: _ClassVar[int]
    JOB_FIELD_NUMBER: _ClassVar[int]
    BY_FIELD_NUMBER: _ClassVar[int]
    IN_THREAD_FIELD_NUMBER: _ClassVar[int]
    path: str
    channel: _refs_pb2.ChannelRef
    text: str
    caption: str
    as_is: bool
    link: PublishParams.Link
    job: _refs_pb2.JobRef
    by: _refs_pb2.MemberRef
    in_thread: _refs_pb2.PostRef
    def __init__(self, path: _Optional[str] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ..., text: _Optional[str] = ..., caption: _Optional[str] = ..., as_is: _Optional[bool] = ..., link: _Optional[_Union[PublishParams.Link, _Mapping]] = ..., job: _Optional[_Union[_refs_pb2.JobRef, _Mapping]] = ..., by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., in_thread: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ...) -> None: ...

class PublishResult(_message.Message):
    __slots__ = ("file", "version", "number", "deduped", "post", "message")
    FILE_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    NUMBER_FIELD_NUMBER: _ClassVar[int]
    DEDUPED_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    MESSAGE_FIELD_NUMBER: _ClassVar[int]
    file: _refs_pb2.FileRef
    version: _refs_pb2.FileVersionRef
    number: int
    deduped: bool
    post: _refs_pb2.PostRef
    message: str
    def __init__(self, file: _Optional[_Union[_refs_pb2.FileRef, _Mapping]] = ..., version: _Optional[_Union[_refs_pb2.FileVersionRef, _Mapping]] = ..., number: _Optional[int] = ..., deduped: _Optional[bool] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., message: _Optional[str] = ...) -> None: ...

class RescanParams(_message.Message):
    __slots__ = ("job", "by")
    JOB_FIELD_NUMBER: _ClassVar[int]
    BY_FIELD_NUMBER: _ClassVar[int]
    job: _refs_pb2.JobRef
    by: _refs_pb2.MemberRef
    def __init__(self, job: _Optional[_Union[_refs_pb2.JobRef, _Mapping]] = ..., by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ...) -> None: ...

class RescanResult(_message.Message):
    __slots__ = ("message",)
    MESSAGE_FIELD_NUMBER: _ClassVar[int]
    message: str
    def __init__(self, message: _Optional[str] = ...) -> None: ...

class DocsPublishParams(_message.Message):
    __slots__ = ("repo", "commit", "person", "pages")
    class PagesEntry(_message.Message):
        __slots__ = ("key", "value")
        KEY_FIELD_NUMBER: _ClassVar[int]
        VALUE_FIELD_NUMBER: _ClassVar[int]
        key: str
        value: DocsPublishParams.Page
        def __init__(self, key: _Optional[str] = ..., value: _Optional[_Union[DocsPublishParams.Page, _Mapping]] = ...) -> None: ...
    class Page(_message.Message):
        __slots__ = ("url", "space", "sha")
        URL_FIELD_NUMBER: _ClassVar[int]
        SPACE_FIELD_NUMBER: _ClassVar[int]
        SHA_FIELD_NUMBER: _ClassVar[int]
        url: str
        space: str
        sha: str
        def __init__(self, url: _Optional[str] = ..., space: _Optional[str] = ..., sha: _Optional[str] = ...) -> None: ...
    REPO_FIELD_NUMBER: _ClassVar[int]
    COMMIT_FIELD_NUMBER: _ClassVar[int]
    PERSON_FIELD_NUMBER: _ClassVar[int]
    PAGES_FIELD_NUMBER: _ClassVar[int]
    repo: str
    commit: str
    person: _refs_pb2.MemberRef
    pages: _containers.MessageMap[str, DocsPublishParams.Page]
    def __init__(self, repo: _Optional[str] = ..., commit: _Optional[str] = ..., person: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., pages: _Optional[_Mapping[str, DocsPublishParams.Page]] = ...) -> None: ...

class DocsPublishResult(_message.Message):
    __slots__ = ("commit", "pages", "changed")
    class Page(_message.Message):
        __slots__ = ("name", "title", "source", "url", "space", "sha")
        NAME_FIELD_NUMBER: _ClassVar[int]
        TITLE_FIELD_NUMBER: _ClassVar[int]
        SOURCE_FIELD_NUMBER: _ClassVar[int]
        URL_FIELD_NUMBER: _ClassVar[int]
        SPACE_FIELD_NUMBER: _ClassVar[int]
        SHA_FIELD_NUMBER: _ClassVar[int]
        name: str
        title: _struct_pb2.Value
        source: _struct_pb2.Value
        url: str
        space: str
        sha: str
        def __init__(self, name: _Optional[str] = ..., title: _Optional[_Union[_struct_pb2.Value, _Mapping]] = ..., source: _Optional[_Union[_struct_pb2.Value, _Mapping]] = ..., url: _Optional[str] = ..., space: _Optional[str] = ..., sha: _Optional[str] = ...) -> None: ...
    COMMIT_FIELD_NUMBER: _ClassVar[int]
    PAGES_FIELD_NUMBER: _ClassVar[int]
    CHANGED_FIELD_NUMBER: _ClassVar[int]
    commit: str
    pages: _containers.RepeatedCompositeFieldContainer[DocsPublishResult.Page]
    changed: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, commit: _Optional[str] = ..., pages: _Optional[_Iterable[_Union[DocsPublishResult.Page, _Mapping]]] = ..., changed: _Optional[_Iterable[str]] = ...) -> None: ...

class RenderJoinParams(_message.Message):
    __slots__ = ("render", "kind", "file", "name", "parts", "channel")
    class Part(_message.Message):
        __slots__ = ("frames", "machine", "folder", "url")
        FRAMES_FIELD_NUMBER: _ClassVar[int]
        MACHINE_FIELD_NUMBER: _ClassVar[int]
        FOLDER_FIELD_NUMBER: _ClassVar[int]
        URL_FIELD_NUMBER: _ClassVar[int]
        frames: str
        machine: _refs_pb2.MachineRef
        folder: _struct_pb2.Value
        url: str
        def __init__(self, frames: _Optional[str] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., folder: _Optional[_Union[_struct_pb2.Value, _Mapping]] = ..., url: _Optional[str] = ...) -> None: ...
    RENDER_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    FILE_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    PARTS_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    render: _refs_pb2.JobRef
    kind: str
    file: str
    name: str
    parts: _containers.RepeatedCompositeFieldContainer[RenderJoinParams.Part]
    channel: _refs_pb2.ChannelRef
    def __init__(self, render: _Optional[_Union[_refs_pb2.JobRef, _Mapping]] = ..., kind: _Optional[str] = ..., file: _Optional[str] = ..., name: _Optional[str] = ..., parts: _Optional[_Iterable[_Union[RenderJoinParams.Part, _Mapping]]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ...) -> None: ...

class RenderJoinResult(_message.Message):
    __slots__ = ("file", "version", "number", "deduped", "post")
    FILE_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    NUMBER_FIELD_NUMBER: _ClassVar[int]
    DEDUPED_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    file: _refs_pb2.FileRef
    version: _refs_pb2.FileVersionRef
    number: int
    deduped: bool
    post: _refs_pb2.PostRef
    def __init__(self, file: _Optional[_Union[_refs_pb2.FileRef, _Mapping]] = ..., version: _Optional[_Union[_refs_pb2.FileVersionRef, _Mapping]] = ..., number: _Optional[int] = ..., deduped: _Optional[bool] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ...) -> None: ...

class Delivery(_message.Message):
    __slots__ = ("to", "to_machine", "into", "post", "caption", "by", "path", "first_job", "file")
    class Post(_message.Message):
        __slots__ = ("channel", "text", "link", "in_thread")
        CHANNEL_FIELD_NUMBER: _ClassVar[int]
        TEXT_FIELD_NUMBER: _ClassVar[int]
        LINK_FIELD_NUMBER: _ClassVar[int]
        IN_THREAD_FIELD_NUMBER: _ClassVar[int]
        channel: _refs_pb2.ChannelRef
        text: str
        link: PublishParams.Link
        in_thread: _refs_pb2.PostRef
        def __init__(self, channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ..., text: _Optional[str] = ..., link: _Optional[_Union[PublishParams.Link, _Mapping]] = ..., in_thread: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ...) -> None: ...
    TO_FIELD_NUMBER: _ClassVar[int]
    TO_MACHINE_FIELD_NUMBER: _ClassVar[int]
    INTO_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    CAPTION_FIELD_NUMBER: _ClassVar[int]
    BY_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    FIRST_JOB_FIELD_NUMBER: _ClassVar[int]
    FILE_FIELD_NUMBER: _ClassVar[int]
    to: str
    to_machine: _refs_pb2.MachineRef
    into: str
    post: Delivery.Post
    caption: str
    by: _refs_pb2.MemberRef
    path: str
    first_job: _refs_pb2.JobRef
    file: OfferedFile
    def __init__(self, to: _Optional[str] = ..., to_machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., into: _Optional[str] = ..., post: _Optional[_Union[Delivery.Post, _Mapping]] = ..., caption: _Optional[str] = ..., by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., path: _Optional[str] = ..., first_job: _Optional[_Union[_refs_pb2.JobRef, _Mapping]] = ..., file: _Optional[_Union[OfferedFile, _Mapping]] = ...) -> None: ...

class OfferedFile(_message.Message):
    __slots__ = ("sha256", "size", "name", "mime", "mtime", "rel", "path")
    SHA256_FIELD_NUMBER: _ClassVar[int]
    SIZE_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    MIME_FIELD_NUMBER: _ClassVar[int]
    MTIME_FIELD_NUMBER: _ClassVar[int]
    REL_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    sha256: str
    size: int
    name: str
    mime: str
    mtime: _timestamp_pb2.Timestamp
    rel: str
    path: str
    def __init__(self, sha256: _Optional[str] = ..., size: _Optional[int] = ..., name: _Optional[str] = ..., mime: _Optional[str] = ..., mtime: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., rel: _Optional[str] = ..., path: _Optional[str] = ...) -> None: ...

class FileOffer(_message.Message):
    __slots__ = ("iroh", "relay", "addrs", "key")
    IROH_FIELD_NUMBER: _ClassVar[int]
    RELAY_FIELD_NUMBER: _ClassVar[int]
    ADDRS_FIELD_NUMBER: _ClassVar[int]
    KEY_FIELD_NUMBER: _ClassVar[int]
    iroh: str
    relay: str
    addrs: _containers.RepeatedScalarFieldContainer[str]
    key: str
    def __init__(self, iroh: _Optional[str] = ..., relay: _Optional[str] = ..., addrs: _Optional[_Iterable[str]] = ..., key: _Optional[str] = ...) -> None: ...

class FileOfferParams(_message.Message):
    __slots__ = ("path", "delivery", "followed_until")
    PATH_FIELD_NUMBER: _ClassVar[int]
    DELIVERY_FIELD_NUMBER: _ClassVar[int]
    FOLLOWED_UNTIL_FIELD_NUMBER: _ClassVar[int]
    path: str
    delivery: Delivery
    followed_until: _timestamp_pb2.Timestamp
    def __init__(self, path: _Optional[str] = ..., delivery: _Optional[_Union[Delivery, _Mapping]] = ..., followed_until: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...

class FileOfferResult(_message.Message):
    __slots__ = ("sha256", "size", "name", "mime", "rel", "path", "mtime", "offer", "board", "next")
    SHA256_FIELD_NUMBER: _ClassVar[int]
    SIZE_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    MIME_FIELD_NUMBER: _ClassVar[int]
    REL_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    MTIME_FIELD_NUMBER: _ClassVar[int]
    OFFER_FIELD_NUMBER: _ClassVar[int]
    BOARD_FIELD_NUMBER: _ClassVar[int]
    NEXT_FIELD_NUMBER: _ClassVar[int]
    sha256: str
    size: int
    name: str
    mime: str
    rel: str
    path: str
    mtime: _timestamp_pb2.Timestamp
    offer: FileOffer
    board: bool
    next: _refs_pb2.JobRef
    def __init__(self, sha256: _Optional[str] = ..., size: _Optional[int] = ..., name: _Optional[str] = ..., mime: _Optional[str] = ..., rel: _Optional[str] = ..., path: _Optional[str] = ..., mtime: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., offer: _Optional[_Union[FileOffer, _Mapping]] = ..., board: _Optional[bool] = ..., next: _Optional[_Union[_refs_pb2.JobRef, _Mapping]] = ...) -> None: ...

class FileFetchParams(_message.Message):
    __slots__ = ("sha256", "size", "name", "into", "from_machine", "offer", "url", "delivery")
    SHA256_FIELD_NUMBER: _ClassVar[int]
    SIZE_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    INTO_FIELD_NUMBER: _ClassVar[int]
    FROM_MACHINE_FIELD_NUMBER: _ClassVar[int]
    OFFER_FIELD_NUMBER: _ClassVar[int]
    URL_FIELD_NUMBER: _ClassVar[int]
    DELIVERY_FIELD_NUMBER: _ClassVar[int]
    sha256: str
    size: int
    name: str
    into: str
    from_machine: _refs_pb2.MachineRef
    offer: FileOffer
    url: str
    delivery: Delivery
    def __init__(self, sha256: _Optional[str] = ..., size: _Optional[int] = ..., name: _Optional[str] = ..., into: _Optional[str] = ..., from_machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., offer: _Optional[_Union[FileOffer, _Mapping]] = ..., url: _Optional[str] = ..., delivery: _Optional[_Union[Delivery, _Mapping]] = ...) -> None: ...

class FileFetchResult(_message.Message):
    __slots__ = ("path", "size", "sha256", "via", "seconds", "mb_s", "fetched", "ranges", "drops", "way", "board", "delivered", "next")
    class Via(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        VIA_UNSPECIFIED: _ClassVar[FileFetchResult.Via]
        VIA_DIRECT: _ClassVar[FileFetchResult.Via]
        VIA_LOCAL: _ClassVar[FileFetchResult.Via]
        VIA_BOARD: _ClassVar[FileFetchResult.Via]
        VIA_ALREADY: _ClassVar[FileFetchResult.Via]
    VIA_UNSPECIFIED: FileFetchResult.Via
    VIA_DIRECT: FileFetchResult.Via
    VIA_LOCAL: FileFetchResult.Via
    VIA_BOARD: FileFetchResult.Via
    VIA_ALREADY: FileFetchResult.Via
    class Delivered(_message.Message):
        __slots__ = ("file", "version", "post", "path", "via")
        FILE_FIELD_NUMBER: _ClassVar[int]
        VERSION_FIELD_NUMBER: _ClassVar[int]
        POST_FIELD_NUMBER: _ClassVar[int]
        PATH_FIELD_NUMBER: _ClassVar[int]
        VIA_FIELD_NUMBER: _ClassVar[int]
        file: _refs_pb2.FileRef
        version: _refs_pb2.FileVersionRef
        post: _refs_pb2.PostRef
        path: str
        via: FileFetchResult.Via
        def __init__(self, file: _Optional[_Union[_refs_pb2.FileRef, _Mapping]] = ..., version: _Optional[_Union[_refs_pb2.FileVersionRef, _Mapping]] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., path: _Optional[str] = ..., via: _Optional[_Union[FileFetchResult.Via, str]] = ...) -> None: ...
    PATH_FIELD_NUMBER: _ClassVar[int]
    SIZE_FIELD_NUMBER: _ClassVar[int]
    SHA256_FIELD_NUMBER: _ClassVar[int]
    VIA_FIELD_NUMBER: _ClassVar[int]
    SECONDS_FIELD_NUMBER: _ClassVar[int]
    MB_S_FIELD_NUMBER: _ClassVar[int]
    FETCHED_FIELD_NUMBER: _ClassVar[int]
    RANGES_FIELD_NUMBER: _ClassVar[int]
    DROPS_FIELD_NUMBER: _ClassVar[int]
    WAY_FIELD_NUMBER: _ClassVar[int]
    BOARD_FIELD_NUMBER: _ClassVar[int]
    DELIVERED_FIELD_NUMBER: _ClassVar[int]
    NEXT_FIELD_NUMBER: _ClassVar[int]
    path: str
    size: int
    sha256: str
    via: FileFetchResult.Via
    seconds: _duration_pb2.Duration
    mb_s: float
    fetched: int
    ranges: int
    drops: int
    way: str
    board: bool
    delivered: FileFetchResult.Delivered
    next: _refs_pb2.JobRef
    def __init__(self, path: _Optional[str] = ..., size: _Optional[int] = ..., sha256: _Optional[str] = ..., via: _Optional[_Union[FileFetchResult.Via, str]] = ..., seconds: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ..., mb_s: _Optional[float] = ..., fetched: _Optional[int] = ..., ranges: _Optional[int] = ..., drops: _Optional[int] = ..., way: _Optional[str] = ..., board: _Optional[bool] = ..., delivered: _Optional[_Union[FileFetchResult.Delivered, _Mapping]] = ..., next: _Optional[_Union[_refs_pb2.JobRef, _Mapping]] = ...) -> None: ...

class FileUploadParams(_message.Message):
    __slots__ = ("path", "sha256", "delivery", "followed_until")
    PATH_FIELD_NUMBER: _ClassVar[int]
    SHA256_FIELD_NUMBER: _ClassVar[int]
    DELIVERY_FIELD_NUMBER: _ClassVar[int]
    FOLLOWED_UNTIL_FIELD_NUMBER: _ClassVar[int]
    path: str
    sha256: str
    delivery: Delivery
    followed_until: _timestamp_pb2.Timestamp
    def __init__(self, path: _Optional[str] = ..., sha256: _Optional[str] = ..., delivery: _Optional[_Union[Delivery, _Mapping]] = ..., followed_until: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...

class FileUploadResult(_message.Message):
    __slots__ = ("sha256", "size", "seconds", "board", "delivered")
    SHA256_FIELD_NUMBER: _ClassVar[int]
    SIZE_FIELD_NUMBER: _ClassVar[int]
    SECONDS_FIELD_NUMBER: _ClassVar[int]
    BOARD_FIELD_NUMBER: _ClassVar[int]
    DELIVERED_FIELD_NUMBER: _ClassVar[int]
    sha256: str
    size: int
    seconds: _duration_pb2.Duration
    board: bool
    delivered: FileFetchResult.Delivered
    def __init__(self, sha256: _Optional[str] = ..., size: _Optional[int] = ..., seconds: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ..., board: _Optional[bool] = ..., delivered: _Optional[_Union[FileFetchResult.Delivered, _Mapping]] = ...) -> None: ...

class CallStartParams(_message.Message):
    __slots__ = ("call", "workspace", "agents", "started_by", "wait_for_people", "channel")
    CALL_FIELD_NUMBER: _ClassVar[int]
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    AGENTS_FIELD_NUMBER: _ClassVar[int]
    STARTED_BY_FIELD_NUMBER: _ClassVar[int]
    WAIT_FOR_PEOPLE_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    call: _refs_pb2.CallRef
    workspace: _refs_pb2.WorkspaceRef
    agents: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
    started_by: _refs_pb2.MemberRef
    wait_for_people: _duration_pb2.Duration
    channel: _refs_pb2.ChannelRef
    def __init__(self, call: _Optional[_Union[_refs_pb2.CallRef, _Mapping]] = ..., workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., agents: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ..., started_by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., wait_for_people: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ...) -> None: ...

class CallInviteParams(_message.Message):
    __slots__ = ("call", "agents")
    CALL_FIELD_NUMBER: _ClassVar[int]
    AGENTS_FIELD_NUMBER: _ClassVar[int]
    call: _refs_pb2.CallRef
    agents: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
    def __init__(self, call: _Optional[_Union[_refs_pb2.CallRef, _Mapping]] = ..., agents: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ...) -> None: ...

class CallShowParams(_message.Message):
    __slots__ = ("call", "post", "blocks", "by")
    CALL_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    BLOCKS_FIELD_NUMBER: _ClassVar[int]
    BY_FIELD_NUMBER: _ClassVar[int]
    call: _refs_pb2.CallRef
    post: _refs_pb2.PostRef
    blocks: _containers.RepeatedCompositeFieldContainer[_blocks_pb2.Block]
    by: _refs_pb2.MemberRef
    def __init__(self, call: _Optional[_Union[_refs_pb2.CallRef, _Mapping]] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., blocks: _Optional[_Iterable[_Union[_blocks_pb2.Block, _Mapping]]] = ..., by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ...) -> None: ...

class CallMemberParams(_message.Message):
    __slots__ = ("call", "member", "muted", "hand", "left")
    CALL_FIELD_NUMBER: _ClassVar[int]
    MEMBER_FIELD_NUMBER: _ClassVar[int]
    MUTED_FIELD_NUMBER: _ClassVar[int]
    HAND_FIELD_NUMBER: _ClassVar[int]
    LEFT_FIELD_NUMBER: _ClassVar[int]
    call: _refs_pb2.CallRef
    member: _refs_pb2.MemberRef
    muted: bool
    hand: bool
    left: bool
    def __init__(self, call: _Optional[_Union[_refs_pb2.CallRef, _Mapping]] = ..., member: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., muted: _Optional[bool] = ..., hand: _Optional[bool] = ..., left: _Optional[bool] = ...) -> None: ...

class CallShareParams(_message.Message):
    __slots__ = ("call", "share", "no", "member", "kind", "title")
    CALL_FIELD_NUMBER: _ClassVar[int]
    SHARE_FIELD_NUMBER: _ClassVar[int]
    NO_FIELD_NUMBER: _ClassVar[int]
    MEMBER_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    call: _refs_pb2.CallRef
    share: _refs_pb2.CallShareRef
    no: int
    member: _refs_pb2.MemberRef
    kind: _calls_pb2.CallShare.Kind
    title: str
    def __init__(self, call: _Optional[_Union[_refs_pb2.CallRef, _Mapping]] = ..., share: _Optional[_Union[_refs_pb2.CallShareRef, _Mapping]] = ..., no: _Optional[int] = ..., member: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., kind: _Optional[_Union[_calls_pb2.CallShare.Kind, str]] = ..., title: _Optional[str] = ...) -> None: ...

class CallUnshareParams(_message.Message):
    __slots__ = ("call", "share")
    CALL_FIELD_NUMBER: _ClassVar[int]
    SHARE_FIELD_NUMBER: _ClassVar[int]
    call: _refs_pb2.CallRef
    share: _refs_pb2.CallShareRef
    def __init__(self, call: _Optional[_Union[_refs_pb2.CallRef, _Mapping]] = ..., share: _Optional[_Union[_refs_pb2.CallShareRef, _Mapping]] = ...) -> None: ...

class CallEndParams(_message.Message):
    __slots__ = ("call", "by")
    CALL_FIELD_NUMBER: _ClassVar[int]
    BY_FIELD_NUMBER: _ClassVar[int]
    call: _refs_pb2.CallRef
    by: _refs_pb2.MemberRef
    def __init__(self, call: _Optional[_Union[_refs_pb2.CallRef, _Mapping]] = ..., by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ...) -> None: ...

class WorkflowRunParams(_message.Message):
    __slots__ = ("workflow", "run", "node", "shell", "script", "secrets", "input", "timeout_minutes", "revision")
    class Shell(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        SHELL_UNSPECIFIED: _ClassVar[WorkflowRunParams.Shell]
        SHELL_BASH: _ClassVar[WorkflowRunParams.Shell]
        SHELL_PYTHON3: _ClassVar[WorkflowRunParams.Shell]
    SHELL_UNSPECIFIED: WorkflowRunParams.Shell
    SHELL_BASH: WorkflowRunParams.Shell
    SHELL_PYTHON3: WorkflowRunParams.Shell
    WORKFLOW_FIELD_NUMBER: _ClassVar[int]
    RUN_FIELD_NUMBER: _ClassVar[int]
    NODE_FIELD_NUMBER: _ClassVar[int]
    SHELL_FIELD_NUMBER: _ClassVar[int]
    SCRIPT_FIELD_NUMBER: _ClassVar[int]
    SECRETS_FIELD_NUMBER: _ClassVar[int]
    INPUT_FIELD_NUMBER: _ClassVar[int]
    TIMEOUT_MINUTES_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    workflow: _refs_pb2.WorkflowRef
    run: _refs_pb2.WorkflowRunRef
    node: str
    shell: WorkflowRunParams.Shell
    script: str
    secrets: _containers.RepeatedScalarFieldContainer[str]
    input: _struct_pb2.Struct
    timeout_minutes: int
    revision: int
    def __init__(self, workflow: _Optional[_Union[_refs_pb2.WorkflowRef, _Mapping]] = ..., run: _Optional[_Union[_refs_pb2.WorkflowRunRef, _Mapping]] = ..., node: _Optional[str] = ..., shell: _Optional[_Union[WorkflowRunParams.Shell, str]] = ..., script: _Optional[str] = ..., secrets: _Optional[_Iterable[str]] = ..., input: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ..., timeout_minutes: _Optional[int] = ..., revision: _Optional[int] = ...) -> None: ...

class WorkflowRunResult(_message.Message):
    __slots__ = ("code", "answer", "text", "stderr", "timed_out", "too_long")
    CODE_FIELD_NUMBER: _ClassVar[int]
    ANSWER_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    STDERR_FIELD_NUMBER: _ClassVar[int]
    TIMED_OUT_FIELD_NUMBER: _ClassVar[int]
    TOO_LONG_FIELD_NUMBER: _ClassVar[int]
    code: int
    answer: _struct_pb2.Struct
    text: str
    stderr: str
    timed_out: bool
    too_long: bool
    def __init__(self, code: _Optional[int] = ..., answer: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ..., text: _Optional[str] = ..., stderr: _Optional[str] = ..., timed_out: _Optional[bool] = ..., too_long: _Optional[bool] = ...) -> None: ...
