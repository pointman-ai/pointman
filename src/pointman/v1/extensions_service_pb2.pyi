from buf.validate import validate_pb2 as _validate_pb2
from google.protobuf import field_mask_pb2 as _field_mask_pb2
from pointman.v1 import common_pb2 as _common_pb2
from pointman.v1 import extensions_pb2 as _extensions_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from pointman.v1 import secrets_pb2 as _secrets_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class ListPackagesRequest(_message.Message):
    __slots__ = ("page",)
    PAGE_FIELD_NUMBER: _ClassVar[int]
    page: _common_pb2.PageRequest
    def __init__(self, page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListPackagesResponse(_message.Message):
    __slots__ = ("packages", "page")
    PACKAGES_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    packages: _containers.RepeatedCompositeFieldContainer[_extensions_pb2.Package]
    page: _common_pb2.PageInfo
    def __init__(self, packages: _Optional[_Iterable[_Union[_extensions_pb2.Package, _Mapping]]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class ListPackageVersionsRequest(_message.Message):
    __slots__ = ("package", "page")
    PACKAGE_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    package: _refs_pb2.ExtensionRef
    page: _common_pb2.PageRequest
    def __init__(self, package: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListPackageVersionsResponse(_message.Message):
    __slots__ = ("versions", "page")
    VERSIONS_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    versions: _containers.RepeatedCompositeFieldContainer[_extensions_pb2.PackageVersion]
    page: _common_pb2.PageInfo
    def __init__(self, versions: _Optional[_Iterable[_Union[_extensions_pb2.PackageVersion, _Mapping]]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class ListExtensionsRequest(_message.Message):
    __slots__ = ("workspace", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListExtensionsResponse(_message.Message):
    __slots__ = ("extensions", "linked", "page")
    EXTENSIONS_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    extensions: _containers.RepeatedCompositeFieldContainer[_extensions_pb2.Extension]
    linked: _common_pb2.Linked
    page: _common_pb2.PageInfo
    def __init__(self, extensions: _Optional[_Iterable[_Union[_extensions_pb2.Extension, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class CreateExtensionRequest(_message.Message):
    __slots__ = ("workspace", "repo", "tag", "allow_unverified")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    REPO_FIELD_NUMBER: _ClassVar[int]
    TAG_FIELD_NUMBER: _ClassVar[int]
    ALLOW_UNVERIFIED_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    repo: str
    tag: str
    allow_unverified: bool
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., repo: _Optional[str] = ..., tag: _Optional[str] = ..., allow_unverified: _Optional[bool] = ...) -> None: ...

class CreateExtensionResponse(_message.Message):
    __slots__ = ("extension", "linked")
    EXTENSION_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    extension: _extensions_pb2.Extension
    linked: _common_pb2.Linked
    def __init__(self, extension: _Optional[_Union[_extensions_pb2.Extension, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class DeleteExtensionRequest(_message.Message):
    __slots__ = ("workspace", "extension")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    EXTENSION_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    extension: _refs_pb2.ExtensionRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., extension: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ...) -> None: ...

class DeleteExtensionResponse(_message.Message):
    __slots__ = ("versions",)
    VERSIONS_FIELD_NUMBER: _ClassVar[int]
    versions: int
    def __init__(self, versions: _Optional[int] = ...) -> None: ...

class FindExtensionsRequest(_message.Message):
    __slots__ = ("workspace", "need")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    NEED_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    need: str
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., need: _Optional[str] = ...) -> None: ...

class FindExtensionsResponse(_message.Message):
    __slots__ = ("matches",)
    class Source(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        SOURCE_UNSPECIFIED: _ClassVar[FindExtensionsResponse.Source]
        SOURCE_CONNECTED: _ClassVar[FindExtensionsResponse.Source]
        SOURCE_CATALOGUE: _ClassVar[FindExtensionsResponse.Source]
        SOURCE_WORKSPACE_MCP: _ClassVar[FindExtensionsResponse.Source]
        SOURCE_CLAUDE_CONNECTOR: _ClassVar[FindExtensionsResponse.Source]
        SOURCE_REGISTRY: _ClassVar[FindExtensionsResponse.Source]
    SOURCE_UNSPECIFIED: FindExtensionsResponse.Source
    SOURCE_CONNECTED: FindExtensionsResponse.Source
    SOURCE_CATALOGUE: FindExtensionsResponse.Source
    SOURCE_WORKSPACE_MCP: FindExtensionsResponse.Source
    SOURCE_CLAUDE_CONNECTOR: FindExtensionsResponse.Source
    SOURCE_REGISTRY: FindExtensionsResponse.Source
    class Auth(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        AUTH_UNSPECIFIED: _ClassVar[FindExtensionsResponse.Auth]
        AUTH_NONE: _ClassVar[FindExtensionsResponse.Auth]
        AUTH_KEY: _ClassVar[FindExtensionsResponse.Auth]
        AUTH_OAUTH: _ClassVar[FindExtensionsResponse.Auth]
    AUTH_UNSPECIFIED: FindExtensionsResponse.Auth
    AUTH_NONE: FindExtensionsResponse.Auth
    AUTH_KEY: FindExtensionsResponse.Auth
    AUTH_OAUTH: FindExtensionsResponse.Auth
    class Trust(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        TRUST_UNSPECIFIED: _ClassVar[FindExtensionsResponse.Trust]
        TRUST_VERIFIED: _ClassVar[FindExtensionsResponse.Trust]
        TRUST_COMMUNITY: _ClassVar[FindExtensionsResponse.Trust]
        TRUST_UNKNOWN: _ClassVar[FindExtensionsResponse.Trust]
    TRUST_UNSPECIFIED: FindExtensionsResponse.Trust
    TRUST_VERIFIED: FindExtensionsResponse.Trust
    TRUST_COMMUNITY: FindExtensionsResponse.Trust
    TRUST_UNKNOWN: FindExtensionsResponse.Trust
    class Match(_message.Message):
        __slots__ = ("name", "summary", "source", "auth", "trust", "ref", "next")
        NAME_FIELD_NUMBER: _ClassVar[int]
        SUMMARY_FIELD_NUMBER: _ClassVar[int]
        SOURCE_FIELD_NUMBER: _ClassVar[int]
        AUTH_FIELD_NUMBER: _ClassVar[int]
        TRUST_FIELD_NUMBER: _ClassVar[int]
        REF_FIELD_NUMBER: _ClassVar[int]
        NEXT_FIELD_NUMBER: _ClassVar[int]
        name: str
        summary: str
        source: FindExtensionsResponse.Source
        auth: FindExtensionsResponse.Auth
        trust: FindExtensionsResponse.Trust
        ref: str
        next: str
        def __init__(self, name: _Optional[str] = ..., summary: _Optional[str] = ..., source: _Optional[_Union[FindExtensionsResponse.Source, str]] = ..., auth: _Optional[_Union[FindExtensionsResponse.Auth, str]] = ..., trust: _Optional[_Union[FindExtensionsResponse.Trust, str]] = ..., ref: _Optional[str] = ..., next: _Optional[str] = ...) -> None: ...
    MATCHES_FIELD_NUMBER: _ClassVar[int]
    matches: _containers.RepeatedCompositeFieldContainer[FindExtensionsResponse.Match]
    def __init__(self, matches: _Optional[_Iterable[_Union[FindExtensionsResponse.Match, _Mapping]]] = ...) -> None: ...

class InstallExtensionRequest(_message.Message):
    __slots__ = ("workspace", "extension", "nodes", "want", "allow_unverified")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    EXTENSION_FIELD_NUMBER: _ClassVar[int]
    NODES_FIELD_NUMBER: _ClassVar[int]
    WANT_FIELD_NUMBER: _ClassVar[int]
    ALLOW_UNVERIFIED_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    extension: _refs_pb2.ExtensionRef
    nodes: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MachineRef]
    want: str
    allow_unverified: bool
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., extension: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., nodes: _Optional[_Iterable[_Union[_refs_pb2.MachineRef, _Mapping]]] = ..., want: _Optional[str] = ..., allow_unverified: _Optional[bool] = ...) -> None: ...

class InstallExtensionResponse(_message.Message):
    __slots__ = ("extension", "scope", "jobs", "needs")
    EXTENSION_FIELD_NUMBER: _ClassVar[int]
    SCOPE_FIELD_NUMBER: _ClassVar[int]
    JOBS_FIELD_NUMBER: _ClassVar[int]
    NEEDS_FIELD_NUMBER: _ClassVar[int]
    extension: _refs_pb2.ExtensionRef
    scope: _extensions_pb2.Extension.Scope
    jobs: _containers.RepeatedCompositeFieldContainer[_extensions_pb2.ExtensionJob]
    needs: _containers.RepeatedCompositeFieldContainer[_extensions_pb2.Dependency]
    def __init__(self, extension: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., scope: _Optional[_Union[_extensions_pb2.Extension.Scope, _Mapping]] = ..., jobs: _Optional[_Iterable[_Union[_extensions_pb2.ExtensionJob, _Mapping]]] = ..., needs: _Optional[_Iterable[_Union[_extensions_pb2.Dependency, _Mapping]]] = ...) -> None: ...

class UninstallExtensionRequest(_message.Message):
    __slots__ = ("workspace", "extension", "nodes")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    EXTENSION_FIELD_NUMBER: _ClassVar[int]
    NODES_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    extension: _refs_pb2.ExtensionRef
    nodes: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MachineRef]
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., extension: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., nodes: _Optional[_Iterable[_Union[_refs_pb2.MachineRef, _Mapping]]] = ...) -> None: ...

class UninstallExtensionResponse(_message.Message):
    __slots__ = ("extension", "scope", "jobs")
    EXTENSION_FIELD_NUMBER: _ClassVar[int]
    SCOPE_FIELD_NUMBER: _ClassVar[int]
    JOBS_FIELD_NUMBER: _ClassVar[int]
    extension: _refs_pb2.ExtensionRef
    scope: _extensions_pb2.Extension.Scope
    jobs: _containers.RepeatedCompositeFieldContainer[_extensions_pb2.ExtensionJob]
    def __init__(self, extension: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., scope: _Optional[_Union[_extensions_pb2.Extension.Scope, _Mapping]] = ..., jobs: _Optional[_Iterable[_Union[_extensions_pb2.ExtensionJob, _Mapping]]] = ...) -> None: ...

class ApproveExtensionRequest(_message.Message):
    __slots__ = ("workspace", "extension", "version")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    EXTENSION_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    extension: _refs_pb2.ExtensionRef
    version: str
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., extension: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., version: _Optional[str] = ...) -> None: ...

class ApproveExtensionResponse(_message.Message):
    __slots__ = ("extension", "version", "was")
    EXTENSION_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    WAS_FIELD_NUMBER: _ClassVar[int]
    extension: _refs_pb2.ExtensionRef
    version: str
    was: str
    def __init__(self, extension: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., version: _Optional[str] = ..., was: _Optional[str] = ...) -> None: ...

class CreateMcpServerRequest(_message.Message):
    __slots__ = ("workspace", "name", "mcp_server")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    MCP_SERVER_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    name: str
    mcp_server: _extensions_pb2.McpServer
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., name: _Optional[str] = ..., mcp_server: _Optional[_Union[_extensions_pb2.McpServer, _Mapping]] = ...) -> None: ...

class CreateMcpServerResponse(_message.Message):
    __slots__ = ("mcp_server", "linked")
    MCP_SERVER_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    mcp_server: _extensions_pb2.McpServer
    linked: _common_pb2.Linked
    def __init__(self, mcp_server: _Optional[_Union[_extensions_pb2.McpServer, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class UpdateMcpServerRequest(_message.Message):
    __slots__ = ("workspace", "mcp_server", "changes", "update_mask")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    MCP_SERVER_FIELD_NUMBER: _ClassVar[int]
    CHANGES_FIELD_NUMBER: _ClassVar[int]
    UPDATE_MASK_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    mcp_server: _refs_pb2.ExtensionRef
    changes: _extensions_pb2.McpServer
    update_mask: _field_mask_pb2.FieldMask
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., mcp_server: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., changes: _Optional[_Union[_extensions_pb2.McpServer, _Mapping]] = ..., update_mask: _Optional[_Union[_field_mask_pb2.FieldMask, _Mapping]] = ...) -> None: ...

class UpdateMcpServerResponse(_message.Message):
    __slots__ = ("mcp_server", "linked")
    MCP_SERVER_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    mcp_server: _extensions_pb2.McpServer
    linked: _common_pb2.Linked
    def __init__(self, mcp_server: _Optional[_Union[_extensions_pb2.McpServer, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class DeleteMcpServerRequest(_message.Message):
    __slots__ = ("workspace", "mcp_server")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    MCP_SERVER_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    mcp_server: _refs_pb2.ExtensionRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., mcp_server: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ...) -> None: ...

class DeleteMcpServerResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class AskMcpServerRequest(_message.Message):
    __slots__ = ("workspace", "server", "why", "channel")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    SERVER_FIELD_NUMBER: _ClassVar[int]
    WHY_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    server: str
    why: str
    channel: _refs_pb2.ChannelRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., server: _Optional[str] = ..., why: _Optional[str] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ...) -> None: ...

class AskMcpServerResponse(_message.Message):
    __slots__ = ("post", "server")
    POST_FIELD_NUMBER: _ClassVar[int]
    SERVER_FIELD_NUMBER: _ClassVar[int]
    post: _refs_pb2.PostRef
    server: str
    def __init__(self, post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., server: _Optional[str] = ...) -> None: ...

class CreateSignInRequest(_message.Message):
    __slots__ = ("workspace", "extension", "nodes", "form", "label", "start", "channel", "post")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    EXTENSION_FIELD_NUMBER: _ClassVar[int]
    NODES_FIELD_NUMBER: _ClassVar[int]
    FORM_FIELD_NUMBER: _ClassVar[int]
    LABEL_FIELD_NUMBER: _ClassVar[int]
    START_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    extension: _refs_pb2.ExtensionRef
    nodes: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MachineRef]
    form: str
    label: str
    start: str
    channel: _refs_pb2.ChannelRef
    post: _refs_pb2.PostRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., extension: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., nodes: _Optional[_Iterable[_Union[_refs_pb2.MachineRef, _Mapping]]] = ..., form: _Optional[str] = ..., label: _Optional[str] = ..., start: _Optional[str] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ...) -> None: ...

class CreateSignInResponse(_message.Message):
    __slots__ = ("sign_in", "linked")
    SIGN_IN_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    sign_in: _secrets_pb2.SignIn
    linked: _common_pb2.Linked
    def __init__(self, sign_in: _Optional[_Union[_secrets_pb2.SignIn, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class GrantAgentExtensionRequest(_message.Message):
    __slots__ = ("workspace", "agent", "name")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    AGENT_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    agent: _refs_pb2.MemberRef
    name: str
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., name: _Optional[str] = ...) -> None: ...

class GrantAgentExtensionResponse(_message.Message):
    __slots__ = ("extension", "linked")
    EXTENSION_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    extension: _extensions_pb2.AgentExtension
    linked: _common_pb2.Linked
    def __init__(self, extension: _Optional[_Union[_extensions_pb2.AgentExtension, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class RevokeAgentExtensionRequest(_message.Message):
    __slots__ = ("workspace", "agent", "name")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    AGENT_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    agent: _refs_pb2.MemberRef
    name: str
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., name: _Optional[str] = ...) -> None: ...

class RevokeAgentExtensionResponse(_message.Message):
    __slots__ = ("extension", "linked")
    EXTENSION_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    extension: _extensions_pb2.AgentExtension
    linked: _common_pb2.Linked
    def __init__(self, extension: _Optional[_Union[_extensions_pb2.AgentExtension, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...
