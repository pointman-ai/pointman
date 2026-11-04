from google.api import resource_pb2 as _resource_pb2
from pointman.v1 import agents_service_pb2 as _agents_service_pb2
from pointman.v1 import attention_service_pb2 as _attention_service_pb2
from pointman.v1 import config_service_pb2 as _config_service_pb2
from pointman.v1 import conversations_service_pb2 as _conversations_service_pb2
from pointman.v1 import docs_service_pb2 as _docs_service_pb2
from pointman.v1 import extensions_service_pb2 as _extensions_service_pb2
from pointman.v1 import nodes_service_pb2 as _nodes_service_pb2
from pointman.v1 import panes_service_pb2 as _panes_service_pb2
from pointman.v1 import people_service_pb2 as _people_service_pb2
from pointman.v1 import projects_service_pb2 as _projects_service_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from pointman.v1 import today_service_pb2 as _today_service_pb2
from pointman.v1 import workspaces_service_pb2 as _workspaces_service_pb2
from pointman.v1 import you_service_pb2 as _you_service_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class Launch(_message.Message):
    __slots__ = ("cursor", "me", "members", "agents", "channels", "needs_you", "inbox", "runs", "closed", "nodes", "status", "machines", "config", "themes_version", "layout", "docs", "extensions", "projects", "today", "errors", "asked")
    class Part(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        PART_UNSPECIFIED: _ClassVar[Launch.Part]
        PART_ME: _ClassVar[Launch.Part]
        PART_MEMBERS: _ClassVar[Launch.Part]
        PART_AGENTS: _ClassVar[Launch.Part]
        PART_CHANNELS: _ClassVar[Launch.Part]
        PART_NEEDS_YOU: _ClassVar[Launch.Part]
        PART_INBOX: _ClassVar[Launch.Part]
        PART_RUNS: _ClassVar[Launch.Part]
        PART_CLOSED: _ClassVar[Launch.Part]
        PART_NODES: _ClassVar[Launch.Part]
        PART_STATUS: _ClassVar[Launch.Part]
        PART_MACHINES: _ClassVar[Launch.Part]
        PART_CONFIG: _ClassVar[Launch.Part]
        PART_THEMES: _ClassVar[Launch.Part]
        PART_LAYOUT: _ClassVar[Launch.Part]
        PART_DOCS: _ClassVar[Launch.Part]
        PART_EXTENSIONS: _ClassVar[Launch.Part]
        PART_PROJECTS: _ClassVar[Launch.Part]
        PART_TODAY: _ClassVar[Launch.Part]
        PART_ASKED: _ClassVar[Launch.Part]
    PART_UNSPECIFIED: Launch.Part
    PART_ME: Launch.Part
    PART_MEMBERS: Launch.Part
    PART_AGENTS: Launch.Part
    PART_CHANNELS: Launch.Part
    PART_NEEDS_YOU: Launch.Part
    PART_INBOX: Launch.Part
    PART_RUNS: Launch.Part
    PART_CLOSED: Launch.Part
    PART_NODES: Launch.Part
    PART_STATUS: Launch.Part
    PART_MACHINES: Launch.Part
    PART_CONFIG: Launch.Part
    PART_THEMES: Launch.Part
    PART_LAYOUT: Launch.Part
    PART_DOCS: Launch.Part
    PART_EXTENSIONS: Launch.Part
    PART_PROJECTS: Launch.Part
    PART_TODAY: Launch.Part
    PART_ASKED: Launch.Part
    class Failure(_message.Message):
        __slots__ = ("part", "message")
        PART_FIELD_NUMBER: _ClassVar[int]
        MESSAGE_FIELD_NUMBER: _ClassVar[int]
        part: Launch.Part
        message: str
        def __init__(self, part: _Optional[_Union[Launch.Part, str]] = ..., message: _Optional[str] = ...) -> None: ...
    CURSOR_FIELD_NUMBER: _ClassVar[int]
    ME_FIELD_NUMBER: _ClassVar[int]
    MEMBERS_FIELD_NUMBER: _ClassVar[int]
    AGENTS_FIELD_NUMBER: _ClassVar[int]
    CHANNELS_FIELD_NUMBER: _ClassVar[int]
    NEEDS_YOU_FIELD_NUMBER: _ClassVar[int]
    INBOX_FIELD_NUMBER: _ClassVar[int]
    RUNS_FIELD_NUMBER: _ClassVar[int]
    CLOSED_FIELD_NUMBER: _ClassVar[int]
    NODES_FIELD_NUMBER: _ClassVar[int]
    STATUS_FIELD_NUMBER: _ClassVar[int]
    MACHINES_FIELD_NUMBER: _ClassVar[int]
    CONFIG_FIELD_NUMBER: _ClassVar[int]
    THEMES_VERSION_FIELD_NUMBER: _ClassVar[int]
    LAYOUT_FIELD_NUMBER: _ClassVar[int]
    DOCS_FIELD_NUMBER: _ClassVar[int]
    EXTENSIONS_FIELD_NUMBER: _ClassVar[int]
    PROJECTS_FIELD_NUMBER: _ClassVar[int]
    TODAY_FIELD_NUMBER: _ClassVar[int]
    ERRORS_FIELD_NUMBER: _ClassVar[int]
    ASKED_FIELD_NUMBER: _ClassVar[int]
    cursor: _refs_pb2.EventRef
    me: _you_service_pb2.GetMeResponse
    members: _people_service_pb2.ListMembersResponse
    agents: _agents_service_pb2.ListAgentsResponse
    channels: _conversations_service_pb2.ListChannelsResponse
    needs_you: _attention_service_pb2.ListNeedsYouResponse
    inbox: _attention_service_pb2.ListInboxResponse
    runs: _agents_service_pb2.ListRunsResponse
    closed: _projects_service_pb2.ListTasksResponse
    nodes: _nodes_service_pb2.ListNodesResponse
    status: _workspaces_service_pb2.GetWorkspaceStatusResponse
    machines: _nodes_service_pb2.ListMachinesResponse
    config: _config_service_pb2.GetConfigResponse
    themes_version: int
    layout: _panes_service_pb2.GetPaneLayoutResponse
    docs: _docs_service_pb2.ListDocsResponse
    extensions: _extensions_service_pb2.ListExtensionsResponse
    projects: _projects_service_pb2.ListProjectsResponse
    today: _today_service_pb2.GetTodayResponse
    errors: _containers.RepeatedCompositeFieldContainer[Launch.Failure]
    asked: _attention_service_pb2.ListAskedResponse
    def __init__(self, cursor: _Optional[_Union[_refs_pb2.EventRef, _Mapping]] = ..., me: _Optional[_Union[_you_service_pb2.GetMeResponse, _Mapping]] = ..., members: _Optional[_Union[_people_service_pb2.ListMembersResponse, _Mapping]] = ..., agents: _Optional[_Union[_agents_service_pb2.ListAgentsResponse, _Mapping]] = ..., channels: _Optional[_Union[_conversations_service_pb2.ListChannelsResponse, _Mapping]] = ..., needs_you: _Optional[_Union[_attention_service_pb2.ListNeedsYouResponse, _Mapping]] = ..., inbox: _Optional[_Union[_attention_service_pb2.ListInboxResponse, _Mapping]] = ..., runs: _Optional[_Union[_agents_service_pb2.ListRunsResponse, _Mapping]] = ..., closed: _Optional[_Union[_projects_service_pb2.ListTasksResponse, _Mapping]] = ..., nodes: _Optional[_Union[_nodes_service_pb2.ListNodesResponse, _Mapping]] = ..., status: _Optional[_Union[_workspaces_service_pb2.GetWorkspaceStatusResponse, _Mapping]] = ..., machines: _Optional[_Union[_nodes_service_pb2.ListMachinesResponse, _Mapping]] = ..., config: _Optional[_Union[_config_service_pb2.GetConfigResponse, _Mapping]] = ..., themes_version: _Optional[int] = ..., layout: _Optional[_Union[_panes_service_pb2.GetPaneLayoutResponse, _Mapping]] = ..., docs: _Optional[_Union[_docs_service_pb2.ListDocsResponse, _Mapping]] = ..., extensions: _Optional[_Union[_extensions_service_pb2.ListExtensionsResponse, _Mapping]] = ..., projects: _Optional[_Union[_projects_service_pb2.ListProjectsResponse, _Mapping]] = ..., today: _Optional[_Union[_today_service_pb2.GetTodayResponse, _Mapping]] = ..., errors: _Optional[_Iterable[_Union[Launch.Failure, _Mapping]]] = ..., asked: _Optional[_Union[_attention_service_pb2.ListAskedResponse, _Mapping]] = ...) -> None: ...
