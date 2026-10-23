import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.api import field_behavior_pb2 as _field_behavior_pb2
from google.api import resource_pb2 as _resource_pb2
from google.protobuf import struct_pb2 as _struct_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import agents_pb2 as _agents_pb2
from pointman.v1 import github_pb2 as _github_pb2
from pointman.v1 import ids_pb2 as _ids_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class Package(_message.Message):
    __slots__ = ("id", "name", "version", "summary", "platforms", "commands", "tools", "settings", "source", "panes", "detect")
    class Command(_message.Message):
        __slots__ = ("kind", "title", "outputs", "cancellable")
        KIND_FIELD_NUMBER: _ClassVar[int]
        TITLE_FIELD_NUMBER: _ClassVar[int]
        OUTPUTS_FIELD_NUMBER: _ClassVar[int]
        CANCELLABLE_FIELD_NUMBER: _ClassVar[int]
        kind: str
        title: str
        outputs: _containers.RepeatedScalarFieldContainer[str]
        cancellable: bool
        def __init__(self, kind: _Optional[str] = ..., title: _Optional[str] = ..., outputs: _Optional[_Iterable[str]] = ..., cancellable: _Optional[bool] = ...) -> None: ...
    class Source(_message.Message):
        __slots__ = ("repo", "tag", "commit", "sha256", "builds", "added_at")
        class BuildsEntry(_message.Message):
            __slots__ = ("key", "value")
            KEY_FIELD_NUMBER: _ClassVar[int]
            VALUE_FIELD_NUMBER: _ClassVar[int]
            key: str
            value: str
            def __init__(self, key: _Optional[str] = ..., value: _Optional[str] = ...) -> None: ...
        REPO_FIELD_NUMBER: _ClassVar[int]
        TAG_FIELD_NUMBER: _ClassVar[int]
        COMMIT_FIELD_NUMBER: _ClassVar[int]
        SHA256_FIELD_NUMBER: _ClassVar[int]
        BUILDS_FIELD_NUMBER: _ClassVar[int]
        ADDED_AT_FIELD_NUMBER: _ClassVar[int]
        repo: str
        tag: str
        commit: str
        sha256: str
        builds: _containers.ScalarMap[str, str]
        added_at: _timestamp_pb2.Timestamp
        def __init__(self, repo: _Optional[str] = ..., tag: _Optional[str] = ..., commit: _Optional[str] = ..., sha256: _Optional[str] = ..., builds: _Optional[_Mapping[str, str]] = ..., added_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...
    class Pane(_message.Message):
        __slots__ = ("id", "title", "format", "opens", "targets")
        class Format(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
            __slots__ = ()
            FORMAT_UNSPECIFIED: _ClassVar[Package.Pane.Format]
            FORMAT_BLOCKS: _ClassVar[Package.Pane.Format]
            FORMAT_BOARD: _ClassVar[Package.Pane.Format]
            FORMAT_PAGE: _ClassVar[Package.Pane.Format]
            FORMAT_VIDEO: _ClassVar[Package.Pane.Format]
            FORMAT_CALL: _ClassVar[Package.Pane.Format]
        FORMAT_UNSPECIFIED: Package.Pane.Format
        FORMAT_BLOCKS: Package.Pane.Format
        FORMAT_BOARD: Package.Pane.Format
        FORMAT_PAGE: Package.Pane.Format
        FORMAT_VIDEO: Package.Pane.Format
        FORMAT_CALL: Package.Pane.Format
        class Opens(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
            __slots__ = ()
            OPENS_UNSPECIFIED: _ClassVar[Package.Pane.Opens]
            OPENS_LINK: _ClassVar[Package.Pane.Opens]
            OPENS_ITEM: _ClassVar[Package.Pane.Opens]
            OPENS_COMMAND: _ClassVar[Package.Pane.Opens]
            OPENS_MENU: _ClassVar[Package.Pane.Opens]
        OPENS_UNSPECIFIED: Package.Pane.Opens
        OPENS_LINK: Package.Pane.Opens
        OPENS_ITEM: Package.Pane.Opens
        OPENS_COMMAND: Package.Pane.Opens
        OPENS_MENU: Package.Pane.Opens
        ID_FIELD_NUMBER: _ClassVar[int]
        TITLE_FIELD_NUMBER: _ClassVar[int]
        FORMAT_FIELD_NUMBER: _ClassVar[int]
        OPENS_FIELD_NUMBER: _ClassVar[int]
        TARGETS_FIELD_NUMBER: _ClassVar[int]
        id: str
        title: str
        format: Package.Pane.Format
        opens: _containers.RepeatedScalarFieldContainer[Package.Pane.Opens]
        targets: str
        def __init__(self, id: _Optional[str] = ..., title: _Optional[str] = ..., format: _Optional[_Union[Package.Pane.Format, str]] = ..., opens: _Optional[_Iterable[_Union[Package.Pane.Opens, str]]] = ..., targets: _Optional[str] = ...) -> None: ...
    class Detect(_message.Message):
        __slots__ = ("macos", "linux", "windows")
        MACOS_FIELD_NUMBER: _ClassVar[int]
        LINUX_FIELD_NUMBER: _ClassVar[int]
        WINDOWS_FIELD_NUMBER: _ClassVar[int]
        macos: _containers.RepeatedScalarFieldContainer[str]
        linux: _containers.RepeatedScalarFieldContainer[str]
        windows: _containers.RepeatedScalarFieldContainer[str]
        def __init__(self, macos: _Optional[_Iterable[str]] = ..., linux: _Optional[_Iterable[str]] = ..., windows: _Optional[_Iterable[str]] = ...) -> None: ...
    ID_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    SUMMARY_FIELD_NUMBER: _ClassVar[int]
    PLATFORMS_FIELD_NUMBER: _ClassVar[int]
    COMMANDS_FIELD_NUMBER: _ClassVar[int]
    TOOLS_FIELD_NUMBER: _ClassVar[int]
    SETTINGS_FIELD_NUMBER: _ClassVar[int]
    SOURCE_FIELD_NUMBER: _ClassVar[int]
    PANES_FIELD_NUMBER: _ClassVar[int]
    DETECT_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.ExtensionId
    name: str
    version: str
    summary: str
    platforms: _containers.RepeatedScalarFieldContainer[str]
    commands: _containers.RepeatedCompositeFieldContainer[Package.Command]
    tools: _containers.RepeatedScalarFieldContainer[str]
    settings: _struct_pb2.Struct
    source: Package.Source
    panes: _containers.RepeatedCompositeFieldContainer[Package.Pane]
    detect: Package.Detect
    def __init__(self, id: _Optional[_Union[_ids_pb2.ExtensionId, _Mapping]] = ..., name: _Optional[str] = ..., version: _Optional[str] = ..., summary: _Optional[str] = ..., platforms: _Optional[_Iterable[str]] = ..., commands: _Optional[_Iterable[_Union[Package.Command, _Mapping]]] = ..., tools: _Optional[_Iterable[str]] = ..., settings: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ..., source: _Optional[_Union[Package.Source, _Mapping]] = ..., panes: _Optional[_Iterable[_Union[Package.Pane, _Mapping]]] = ..., detect: _Optional[_Union[Package.Detect, _Mapping]] = ...) -> None: ...

class PackageVersion(_message.Message):
    __slots__ = ("version", "state", "added", "persona_changed")
    class State(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STATE_UNSPECIFIED: _ClassVar[PackageVersion.State]
        STATE_APPROVED: _ClassVar[PackageVersion.State]
        STATE_PENDING: _ClassVar[PackageVersion.State]
    STATE_UNSPECIFIED: PackageVersion.State
    STATE_APPROVED: PackageVersion.State
    STATE_PENDING: PackageVersion.State
    class Added(_message.Message):
        __slots__ = ("dependencies", "rules", "capabilities")
        DEPENDENCIES_FIELD_NUMBER: _ClassVar[int]
        RULES_FIELD_NUMBER: _ClassVar[int]
        CAPABILITIES_FIELD_NUMBER: _ClassVar[int]
        dependencies: _containers.RepeatedScalarFieldContainer[str]
        rules: _containers.RepeatedScalarFieldContainer[str]
        capabilities: _containers.RepeatedScalarFieldContainer[str]
        def __init__(self, dependencies: _Optional[_Iterable[str]] = ..., rules: _Optional[_Iterable[str]] = ..., capabilities: _Optional[_Iterable[str]] = ...) -> None: ...
    VERSION_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    ADDED_FIELD_NUMBER: _ClassVar[int]
    PERSONA_CHANGED_FIELD_NUMBER: _ClassVar[int]
    version: str
    state: PackageVersion.State
    added: PackageVersion.Added
    persona_changed: bool
    def __init__(self, version: _Optional[str] = ..., state: _Optional[_Union[PackageVersion.State, str]] = ..., added: _Optional[_Union[PackageVersion.Added, _Mapping]] = ..., persona_changed: _Optional[bool] = ...) -> None: ...

class Extension(_message.Message):
    __slots__ = ("id", "name", "version", "summary", "platforms", "commands", "tools", "settings", "source", "panes", "kind", "scope", "runs_in", "adds", "state", "sign_in", "nodes", "could_add", "agents", "outputs", "files", "links", "github", "mcp_server", "profile", "npm")
    class Kind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        KIND_UNSPECIFIED: _ClassVar[Extension.Kind]
        KIND_EXTENSION: _ClassVar[Extension.Kind]
        KIND_BEHAVIOUR: _ClassVar[Extension.Kind]
        KIND_MCP: _ClassVar[Extension.Kind]
        KIND_CLIENT: _ClassVar[Extension.Kind]
        KIND_PROFILE: _ClassVar[Extension.Kind]
    KIND_UNSPECIFIED: Extension.Kind
    KIND_EXTENSION: Extension.Kind
    KIND_BEHAVIOUR: Extension.Kind
    KIND_MCP: Extension.Kind
    KIND_CLIENT: Extension.Kind
    KIND_PROFILE: Extension.Kind
    class RunsIn(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        RUNS_IN_UNSPECIFIED: _ClassVar[Extension.RunsIn]
        RUNS_IN_CORE: _ClassVar[Extension.RunsIn]
        RUNS_IN_NODE: _ClassVar[Extension.RunsIn]
    RUNS_IN_UNSPECIFIED: Extension.RunsIn
    RUNS_IN_CORE: Extension.RunsIn
    RUNS_IN_NODE: Extension.RunsIn
    class Adds(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        ADDS_UNSPECIFIED: _ClassVar[Extension.Adds]
        ADDS_COMMANDS: _ClassVar[Extension.Adds]
        ADDS_TOOLS: _ClassVar[Extension.Adds]
        ADDS_EVENTS: _ClassVar[Extension.Adds]
        ADDS_MCP: _ClassVar[Extension.Adds]
        ADDS_GUIDANCE: _ClassVar[Extension.Adds]
        ADDS_LINKS: _ClassVar[Extension.Adds]
        ADDS_ACCOUNTS: _ClassVar[Extension.Adds]
        ADDS_AGENT: _ClassVar[Extension.Adds]
    ADDS_UNSPECIFIED: Extension.Adds
    ADDS_COMMANDS: Extension.Adds
    ADDS_TOOLS: Extension.Adds
    ADDS_EVENTS: Extension.Adds
    ADDS_MCP: Extension.Adds
    ADDS_GUIDANCE: Extension.Adds
    ADDS_LINKS: Extension.Adds
    ADDS_ACCOUNTS: Extension.Adds
    ADDS_AGENT: Extension.Adds
    class State(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STATE_UNSPECIFIED: _ClassVar[Extension.State]
        STATE_READY: _ClassVar[Extension.State]
        STATE_AVAILABLE: _ClassVar[Extension.State]
        STATE_NEEDS_SIGN_IN: _ClassVar[Extension.State]
    STATE_UNSPECIFIED: Extension.State
    STATE_READY: Extension.State
    STATE_AVAILABLE: Extension.State
    STATE_NEEDS_SIGN_IN: Extension.State
    class Scope(_message.Message):
        __slots__ = ("all", "machines")
        ALL_FIELD_NUMBER: _ClassVar[int]
        MACHINES_FIELD_NUMBER: _ClassVar[int]
        all: bool
        machines: _containers.RepeatedCompositeFieldContainer[_ids_pb2.MachineId]
        def __init__(self, all: _Optional[bool] = ..., machines: _Optional[_Iterable[_Union[_ids_pb2.MachineId, _Mapping]]] = ...) -> None: ...
    class SignInState(_message.Message):
        __slots__ = ("per", "signed_in", "machines")
        class Per(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
            __slots__ = ()
            PER_UNSPECIFIED: _ClassVar[Extension.SignInState.Per]
            PER_WORKSPACE: _ClassVar[Extension.SignInState.Per]
            PER_PERSON: _ClassVar[Extension.SignInState.Per]
        PER_UNSPECIFIED: Extension.SignInState.Per
        PER_WORKSPACE: Extension.SignInState.Per
        PER_PERSON: Extension.SignInState.Per
        PER_FIELD_NUMBER: _ClassVar[int]
        SIGNED_IN_FIELD_NUMBER: _ClassVar[int]
        MACHINES_FIELD_NUMBER: _ClassVar[int]
        per: Extension.SignInState.Per
        signed_in: bool
        machines: _containers.RepeatedCompositeFieldContainer[_ids_pb2.MachineId]
        def __init__(self, per: _Optional[_Union[Extension.SignInState.Per, str]] = ..., signed_in: _Optional[bool] = ..., machines: _Optional[_Iterable[_Union[_ids_pb2.MachineId, _Mapping]]] = ...) -> None: ...
    class OnNode(_message.Message):
        __slots__ = ("node", "machine", "via", "version", "state", "how", "status", "events")
        class Via(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
            __slots__ = ()
            VIA_UNSPECIFIED: _ClassVar[Extension.OnNode.Via]
            VIA_STREAM: _ClassVar[Extension.OnNode.Via]
            VIA_HEARTBEAT: _ClassVar[Extension.OnNode.Via]
        VIA_UNSPECIFIED: Extension.OnNode.Via
        VIA_STREAM: Extension.OnNode.Via
        VIA_HEARTBEAT: Extension.OnNode.Via
        class EventsEntry(_message.Message):
            __slots__ = ("key", "value")
            KEY_FIELD_NUMBER: _ClassVar[int]
            VALUE_FIELD_NUMBER: _ClassVar[int]
            key: str
            value: _struct_pb2.Struct
            def __init__(self, key: _Optional[str] = ..., value: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ...) -> None: ...
        NODE_FIELD_NUMBER: _ClassVar[int]
        MACHINE_FIELD_NUMBER: _ClassVar[int]
        VIA_FIELD_NUMBER: _ClassVar[int]
        VERSION_FIELD_NUMBER: _ClassVar[int]
        STATE_FIELD_NUMBER: _ClassVar[int]
        HOW_FIELD_NUMBER: _ClassVar[int]
        STATUS_FIELD_NUMBER: _ClassVar[int]
        EVENTS_FIELD_NUMBER: _ClassVar[int]
        node: _ids_pb2.NodeId
        machine: _ids_pb2.MachineId
        via: Extension.OnNode.Via
        version: str
        state: str
        how: str
        status: _struct_pb2.Struct
        events: _containers.MessageMap[str, _struct_pb2.Struct]
        def __init__(self, node: _Optional[_Union[_ids_pb2.NodeId, _Mapping]] = ..., machine: _Optional[_Union[_ids_pb2.MachineId, _Mapping]] = ..., via: _Optional[_Union[Extension.OnNode.Via, str]] = ..., version: _Optional[str] = ..., state: _Optional[str] = ..., how: _Optional[str] = ..., status: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ..., events: _Optional[_Mapping[str, _struct_pb2.Struct]] = ...) -> None: ...
    class Files(_message.Message):
        __slots__ = ("extensions", "open_with", "preview")
        EXTENSIONS_FIELD_NUMBER: _ClassVar[int]
        OPEN_WITH_FIELD_NUMBER: _ClassVar[int]
        PREVIEW_FIELD_NUMBER: _ClassVar[int]
        extensions: _containers.RepeatedScalarFieldContainer[str]
        open_with: str
        preview: str
        def __init__(self, extensions: _Optional[_Iterable[str]] = ..., open_with: _Optional[str] = ..., preview: _Optional[str] = ...) -> None: ...
    class Link(_message.Message):
        __slots__ = ("kind", "match", "show")
        KIND_FIELD_NUMBER: _ClassVar[int]
        MATCH_FIELD_NUMBER: _ClassVar[int]
        SHOW_FIELD_NUMBER: _ClassVar[int]
        kind: str
        match: str
        show: _containers.RepeatedScalarFieldContainer[_github_pb2.GithubLink.Part]
        def __init__(self, kind: _Optional[str] = ..., match: _Optional[str] = ..., show: _Optional[_Iterable[_Union[_github_pb2.GithubLink.Part, str]]] = ...) -> None: ...
    class GithubDetail(_message.Message):
        __slots__ = ("connected", "hook_url", "follows", "installations", "app")
        CONNECTED_FIELD_NUMBER: _ClassVar[int]
        HOOK_URL_FIELD_NUMBER: _ClassVar[int]
        FOLLOWS_FIELD_NUMBER: _ClassVar[int]
        INSTALLATIONS_FIELD_NUMBER: _ClassVar[int]
        APP_FIELD_NUMBER: _ClassVar[int]
        connected: bool
        hook_url: str
        follows: _containers.RepeatedCompositeFieldContainer[_github_pb2.GithubFollow]
        installations: _containers.RepeatedCompositeFieldContainer[_github_pb2.GithubInstallation]
        app: _github_pb2.GithubApp
        def __init__(self, connected: _Optional[bool] = ..., hook_url: _Optional[str] = ..., follows: _Optional[_Iterable[_Union[_github_pb2.GithubFollow, _Mapping]]] = ..., installations: _Optional[_Iterable[_Union[_github_pb2.GithubInstallation, _Mapping]]] = ..., app: _Optional[_Union[_github_pb2.GithubApp, _Mapping]] = ...) -> None: ...
    class Profile(_message.Message):
        __slots__ = ("description", "clients", "client", "model")
        DESCRIPTION_FIELD_NUMBER: _ClassVar[int]
        CLIENTS_FIELD_NUMBER: _ClassVar[int]
        CLIENT_FIELD_NUMBER: _ClassVar[int]
        MODEL_FIELD_NUMBER: _ClassVar[int]
        description: str
        clients: _containers.RepeatedCompositeFieldContainer[_ids_pb2.ExtensionId]
        client: _ids_pb2.ExtensionId
        model: str
        def __init__(self, description: _Optional[str] = ..., clients: _Optional[_Iterable[_Union[_ids_pb2.ExtensionId, _Mapping]]] = ..., client: _Optional[_Union[_ids_pb2.ExtensionId, _Mapping]] = ..., model: _Optional[str] = ...) -> None: ...
    ID_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    SUMMARY_FIELD_NUMBER: _ClassVar[int]
    PLATFORMS_FIELD_NUMBER: _ClassVar[int]
    COMMANDS_FIELD_NUMBER: _ClassVar[int]
    TOOLS_FIELD_NUMBER: _ClassVar[int]
    SETTINGS_FIELD_NUMBER: _ClassVar[int]
    SOURCE_FIELD_NUMBER: _ClassVar[int]
    PANES_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    SCOPE_FIELD_NUMBER: _ClassVar[int]
    RUNS_IN_FIELD_NUMBER: _ClassVar[int]
    ADDS_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    SIGN_IN_FIELD_NUMBER: _ClassVar[int]
    NODES_FIELD_NUMBER: _ClassVar[int]
    COULD_ADD_FIELD_NUMBER: _ClassVar[int]
    AGENTS_FIELD_NUMBER: _ClassVar[int]
    OUTPUTS_FIELD_NUMBER: _ClassVar[int]
    FILES_FIELD_NUMBER: _ClassVar[int]
    LINKS_FIELD_NUMBER: _ClassVar[int]
    GITHUB_FIELD_NUMBER: _ClassVar[int]
    MCP_SERVER_FIELD_NUMBER: _ClassVar[int]
    PROFILE_FIELD_NUMBER: _ClassVar[int]
    NPM_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.ExtensionId
    name: str
    version: str
    summary: str
    platforms: _containers.RepeatedScalarFieldContainer[str]
    commands: _containers.RepeatedCompositeFieldContainer[Package.Command]
    tools: _containers.RepeatedScalarFieldContainer[str]
    settings: _struct_pb2.Struct
    source: Package.Source
    panes: _containers.RepeatedCompositeFieldContainer[Package.Pane]
    kind: Extension.Kind
    scope: Extension.Scope
    runs_in: Extension.RunsIn
    adds: _containers.RepeatedScalarFieldContainer[Extension.Adds]
    state: Extension.State
    sign_in: Extension.SignInState
    nodes: _containers.RepeatedCompositeFieldContainer[Extension.OnNode]
    could_add: _containers.RepeatedCompositeFieldContainer[_ids_pb2.MachineId]
    agents: _containers.RepeatedCompositeFieldContainer[_ids_pb2.MemberId]
    outputs: _containers.RepeatedScalarFieldContainer[str]
    files: _containers.RepeatedCompositeFieldContainer[Extension.Files]
    links: _containers.RepeatedCompositeFieldContainer[Extension.Link]
    github: Extension.GithubDetail
    mcp_server: McpServer
    profile: Extension.Profile
    npm: str
    def __init__(self, id: _Optional[_Union[_ids_pb2.ExtensionId, _Mapping]] = ..., name: _Optional[str] = ..., version: _Optional[str] = ..., summary: _Optional[str] = ..., platforms: _Optional[_Iterable[str]] = ..., commands: _Optional[_Iterable[_Union[Package.Command, _Mapping]]] = ..., tools: _Optional[_Iterable[str]] = ..., settings: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ..., source: _Optional[_Union[Package.Source, _Mapping]] = ..., panes: _Optional[_Iterable[_Union[Package.Pane, _Mapping]]] = ..., kind: _Optional[_Union[Extension.Kind, str]] = ..., scope: _Optional[_Union[Extension.Scope, _Mapping]] = ..., runs_in: _Optional[_Union[Extension.RunsIn, str]] = ..., adds: _Optional[_Iterable[_Union[Extension.Adds, str]]] = ..., state: _Optional[_Union[Extension.State, str]] = ..., sign_in: _Optional[_Union[Extension.SignInState, _Mapping]] = ..., nodes: _Optional[_Iterable[_Union[Extension.OnNode, _Mapping]]] = ..., could_add: _Optional[_Iterable[_Union[_ids_pb2.MachineId, _Mapping]]] = ..., agents: _Optional[_Iterable[_Union[_ids_pb2.MemberId, _Mapping]]] = ..., outputs: _Optional[_Iterable[str]] = ..., files: _Optional[_Iterable[_Union[Extension.Files, _Mapping]]] = ..., links: _Optional[_Iterable[_Union[Extension.Link, _Mapping]]] = ..., github: _Optional[_Union[Extension.GithubDetail, _Mapping]] = ..., mcp_server: _Optional[_Union[McpServer, _Mapping]] = ..., profile: _Optional[_Union[Extension.Profile, _Mapping]] = ..., npm: _Optional[str] = ...) -> None: ...

class McpServer(_message.Message):
    __slots__ = ("name", "transport", "url", "command", "args", "oauth", "headers", "env", "nodes", "agents", "signed_in")
    class Transport(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        TRANSPORT_UNSPECIFIED: _ClassVar[McpServer.Transport]
        TRANSPORT_HTTP: _ClassVar[McpServer.Transport]
        TRANSPORT_STDIO: _ClassVar[McpServer.Transport]
    TRANSPORT_UNSPECIFIED: McpServer.Transport
    TRANSPORT_HTTP: McpServer.Transport
    TRANSPORT_STDIO: McpServer.Transport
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
    NAME_FIELD_NUMBER: _ClassVar[int]
    TRANSPORT_FIELD_NUMBER: _ClassVar[int]
    URL_FIELD_NUMBER: _ClassVar[int]
    COMMAND_FIELD_NUMBER: _ClassVar[int]
    ARGS_FIELD_NUMBER: _ClassVar[int]
    OAUTH_FIELD_NUMBER: _ClassVar[int]
    HEADERS_FIELD_NUMBER: _ClassVar[int]
    ENV_FIELD_NUMBER: _ClassVar[int]
    NODES_FIELD_NUMBER: _ClassVar[int]
    AGENTS_FIELD_NUMBER: _ClassVar[int]
    SIGNED_IN_FIELD_NUMBER: _ClassVar[int]
    name: _ids_pb2.ExtensionId
    transport: McpServer.Transport
    url: str
    command: str
    args: _containers.RepeatedScalarFieldContainer[str]
    oauth: bool
    headers: _containers.ScalarMap[str, str]
    env: _containers.ScalarMap[str, str]
    nodes: _containers.RepeatedCompositeFieldContainer[_ids_pb2.MachineId]
    agents: _containers.RepeatedCompositeFieldContainer[_ids_pb2.MemberId]
    signed_in: _containers.RepeatedCompositeFieldContainer[_ids_pb2.MachineId]
    def __init__(self, name: _Optional[_Union[_ids_pb2.ExtensionId, _Mapping]] = ..., transport: _Optional[_Union[McpServer.Transport, str]] = ..., url: _Optional[str] = ..., command: _Optional[str] = ..., args: _Optional[_Iterable[str]] = ..., oauth: _Optional[bool] = ..., headers: _Optional[_Mapping[str, str]] = ..., env: _Optional[_Mapping[str, str]] = ..., nodes: _Optional[_Iterable[_Union[_ids_pb2.MachineId, _Mapping]]] = ..., agents: _Optional[_Iterable[_Union[_ids_pb2.MemberId, _Mapping]]] = ..., signed_in: _Optional[_Iterable[_Union[_ids_pb2.MachineId, _Mapping]]] = ...) -> None: ...

class SignIn(_message.Message):
    __slots__ = ("id", "state", "job", "url", "prompt", "code", "waits", "item", "version", "error")
    class State(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STATE_UNSPECIFIED: _ClassVar[SignIn.State]
        STATE_STARTING: _ClassVar[SignIn.State]
        STATE_CODE: _ClassVar[SignIn.State]
        STATE_WAITING: _ClassVar[SignIn.State]
        STATE_OPEN: _ClassVar[SignIn.State]
        STATE_STORING: _ClassVar[SignIn.State]
        STATE_DONE: _ClassVar[SignIn.State]
        STATE_FAILED: _ClassVar[SignIn.State]
    STATE_UNSPECIFIED: SignIn.State
    STATE_STARTING: SignIn.State
    STATE_CODE: SignIn.State
    STATE_WAITING: SignIn.State
    STATE_OPEN: SignIn.State
    STATE_STORING: SignIn.State
    STATE_DONE: SignIn.State
    STATE_FAILED: SignIn.State
    ID_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    JOB_FIELD_NUMBER: _ClassVar[int]
    URL_FIELD_NUMBER: _ClassVar[int]
    PROMPT_FIELD_NUMBER: _ClassVar[int]
    CODE_FIELD_NUMBER: _ClassVar[int]
    WAITS_FIELD_NUMBER: _ClassVar[int]
    ITEM_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    ERROR_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.SignInId
    state: SignIn.State
    job: _ids_pb2.JobId
    url: str
    prompt: str
    code: str
    waits: bool
    item: str
    version: int
    error: str
    def __init__(self, id: _Optional[_Union[_ids_pb2.SignInId, _Mapping]] = ..., state: _Optional[_Union[SignIn.State, str]] = ..., job: _Optional[_Union[_ids_pb2.JobId, _Mapping]] = ..., url: _Optional[str] = ..., prompt: _Optional[str] = ..., code: _Optional[str] = ..., waits: _Optional[bool] = ..., item: _Optional[str] = ..., version: _Optional[int] = ..., error: _Optional[str] = ...) -> None: ...

class AgentExtension(_message.Message):
    __slots__ = ("name", "kind")
    class Kind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        KIND_UNSPECIFIED: _ClassVar[AgentExtension.Kind]
        KIND_BEHAVIOUR: _ClassVar[AgentExtension.Kind]
        KIND_MCP_SERVER: _ClassVar[AgentExtension.Kind]
        KIND_CONNECTOR: _ClassVar[AgentExtension.Kind]
    KIND_UNSPECIFIED: AgentExtension.Kind
    KIND_BEHAVIOUR: AgentExtension.Kind
    KIND_MCP_SERVER: AgentExtension.Kind
    KIND_CONNECTOR: AgentExtension.Kind
    NAME_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    name: str
    kind: AgentExtension.Kind
    def __init__(self, name: _Optional[str] = ..., kind: _Optional[_Union[AgentExtension.Kind, str]] = ...) -> None: ...

class ExtensionJob(_message.Message):
    __slots__ = ("machine", "job")
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    JOB_FIELD_NUMBER: _ClassVar[int]
    machine: _ids_pb2.MachineId
    job: _ids_pb2.JobId
    def __init__(self, machine: _Optional[_Union[_ids_pb2.MachineId, _Mapping]] = ..., job: _Optional[_Union[_ids_pb2.JobId, _Mapping]] = ...) -> None: ...

class Dependency(_message.Message):
    __slots__ = ("id", "kind", "required", "why", "version", "state", "tier", "action", "name", "machines", "added", "jobs", "error")
    class State(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STATE_UNSPECIFIED: _ClassVar[Dependency.State]
        STATE_OK: _ClassVar[Dependency.State]
        STATE_MISSING: _ClassVar[Dependency.State]
        STATE_OUTDATED: _ClassVar[Dependency.State]
        STATE_NOT_IN_CATALOGUE: _ClassVar[Dependency.State]
        STATE_UNSUPPORTED: _ClassVar[Dependency.State]
        STATE_UNCONNECTED: _ClassVar[Dependency.State]
    STATE_UNSPECIFIED: Dependency.State
    STATE_OK: Dependency.State
    STATE_MISSING: Dependency.State
    STATE_OUTDATED: Dependency.State
    STATE_NOT_IN_CATALOGUE: Dependency.State
    STATE_UNSUPPORTED: Dependency.State
    STATE_UNCONNECTED: Dependency.State
    class Action(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        ACTION_UNSPECIFIED: _ClassVar[Dependency.Action]
        ACTION_ADD: _ClassVar[Dependency.Action]
        ACTION_INSTALL: _ClassVar[Dependency.Action]
        ACTION_UPGRADE: _ClassVar[Dependency.Action]
        ACTION_GRANT: _ClassVar[Dependency.Action]
        ACTION_CONNECT: _ClassVar[Dependency.Action]
    ACTION_UNSPECIFIED: Dependency.Action
    ACTION_ADD: Dependency.Action
    ACTION_INSTALL: Dependency.Action
    ACTION_UPGRADE: Dependency.Action
    ACTION_GRANT: Dependency.Action
    ACTION_CONNECT: Dependency.Action
    ID_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    REQUIRED_FIELD_NUMBER: _ClassVar[int]
    WHY_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    TIER_FIELD_NUMBER: _ClassVar[int]
    ACTION_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    MACHINES_FIELD_NUMBER: _ClassVar[int]
    ADDED_FIELD_NUMBER: _ClassVar[int]
    JOBS_FIELD_NUMBER: _ClassVar[int]
    ERROR_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.ExtensionId
    kind: str
    required: bool
    why: str
    version: str
    state: Dependency.State
    tier: str
    action: Dependency.Action
    name: str
    machines: _containers.RepeatedCompositeFieldContainer[_ids_pb2.MachineId]
    added: bool
    jobs: _containers.RepeatedCompositeFieldContainer[ExtensionJob]
    error: str
    def __init__(self, id: _Optional[_Union[_ids_pb2.ExtensionId, _Mapping]] = ..., kind: _Optional[str] = ..., required: _Optional[bool] = ..., why: _Optional[str] = ..., version: _Optional[str] = ..., state: _Optional[_Union[Dependency.State, str]] = ..., tier: _Optional[str] = ..., action: _Optional[_Union[Dependency.Action, str]] = ..., name: _Optional[str] = ..., machines: _Optional[_Iterable[_Union[_ids_pb2.MachineId, _Mapping]]] = ..., added: _Optional[bool] = ..., jobs: _Optional[_Iterable[_Union[ExtensionJob, _Mapping]]] = ..., error: _Optional[str] = ...) -> None: ...
