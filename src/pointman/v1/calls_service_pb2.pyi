import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import blocks_pb2 as _blocks_pb2
from pointman.v1 import calls_pb2 as _calls_pb2
from pointman.v1 import common_pb2 as _common_pb2
from pointman.v1 import conversations_pb2 as _conversations_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class StartCallRequest(_message.Message):
    __slots__ = ("workspace", "agents", "machine", "channel")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    AGENTS_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    agents: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
    machine: _refs_pb2.MachineRef
    channel: _refs_pb2.ChannelRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., agents: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ...) -> None: ...

class StartCallResponse(_message.Message):
    __slots__ = ("call", "linked")
    CALL_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    call: _calls_pb2.Call
    linked: _common_pb2.Linked
    def __init__(self, call: _Optional[_Union[_calls_pb2.Call, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class JoinCallRequest(_message.Message):
    __slots__ = ("workspace", "call")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CALL_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    call: _refs_pb2.CallRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., call: _Optional[_Union[_refs_pb2.CallRef, _Mapping]] = ...) -> None: ...

class JoinCallResponse(_message.Message):
    __slots__ = ("call", "linked")
    CALL_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    call: _calls_pb2.Call
    linked: _common_pb2.Linked
    def __init__(self, call: _Optional[_Union[_calls_pb2.Call, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class LeaveCallRequest(_message.Message):
    __slots__ = ("workspace", "call")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CALL_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    call: _refs_pb2.CallRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., call: _Optional[_Union[_refs_pb2.CallRef, _Mapping]] = ...) -> None: ...

class LeaveCallResponse(_message.Message):
    __slots__ = ("call", "linked")
    CALL_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    call: _calls_pb2.Call
    linked: _common_pb2.Linked
    def __init__(self, call: _Optional[_Union[_calls_pb2.Call, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class UpdateCallMemberRequest(_message.Message):
    __slots__ = ("workspace", "call", "member", "muted", "hand")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CALL_FIELD_NUMBER: _ClassVar[int]
    MEMBER_FIELD_NUMBER: _ClassVar[int]
    MUTED_FIELD_NUMBER: _ClassVar[int]
    HAND_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    call: _refs_pb2.CallRef
    member: _refs_pb2.MemberRef
    muted: bool
    hand: bool
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., call: _Optional[_Union[_refs_pb2.CallRef, _Mapping]] = ..., member: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., muted: _Optional[bool] = ..., hand: _Optional[bool] = ...) -> None: ...

class UpdateCallMemberResponse(_message.Message):
    __slots__ = ("call", "linked")
    CALL_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    call: _calls_pb2.Call
    linked: _common_pb2.Linked
    def __init__(self, call: _Optional[_Union[_calls_pb2.Call, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class InviteCallRequest(_message.Message):
    __slots__ = ("workspace", "call", "agents", "force")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CALL_FIELD_NUMBER: _ClassVar[int]
    AGENTS_FIELD_NUMBER: _ClassVar[int]
    FORCE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    call: _refs_pb2.CallRef
    agents: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
    force: bool
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., call: _Optional[_Union[_refs_pb2.CallRef, _Mapping]] = ..., agents: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ..., force: _Optional[bool] = ...) -> None: ...

class InviteCallResponse(_message.Message):
    __slots__ = ("call", "linked")
    CALL_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    call: _calls_pb2.Call
    linked: _common_pb2.Linked
    def __init__(self, call: _Optional[_Union[_calls_pb2.Call, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class ShowCallRequest(_message.Message):
    __slots__ = ("workspace", "call", "blocks", "text")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CALL_FIELD_NUMBER: _ClassVar[int]
    BLOCKS_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    call: _refs_pb2.CallRef
    blocks: _containers.RepeatedCompositeFieldContainer[_blocks_pb2.Block]
    text: str
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., call: _Optional[_Union[_refs_pb2.CallRef, _Mapping]] = ..., blocks: _Optional[_Iterable[_Union[_blocks_pb2.Block, _Mapping]]] = ..., text: _Optional[str] = ...) -> None: ...

class ShowCallResponse(_message.Message):
    __slots__ = ("post", "linked")
    POST_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    post: _conversations_pb2.Post
    linked: _common_pb2.Linked
    def __init__(self, post: _Optional[_Union[_conversations_pb2.Post, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class EndCallRequest(_message.Message):
    __slots__ = ("workspace", "call")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CALL_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    call: _refs_pb2.CallRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., call: _Optional[_Union[_refs_pb2.CallRef, _Mapping]] = ...) -> None: ...

class EndCallResponse(_message.Message):
    __slots__ = ("call", "linked")
    CALL_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    call: _calls_pb2.Call
    linked: _common_pb2.Linked
    def __init__(self, call: _Optional[_Union[_calls_pb2.Call, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class StartCallShareRequest(_message.Message):
    __slots__ = ("workspace", "call", "kind", "title", "pane")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CALL_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    PANE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    call: _refs_pb2.CallRef
    kind: _calls_pb2.CallShare.Kind
    title: str
    pane: _refs_pb2.PaneRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., call: _Optional[_Union[_refs_pb2.CallRef, _Mapping]] = ..., kind: _Optional[_Union[_calls_pb2.CallShare.Kind, str]] = ..., title: _Optional[str] = ..., pane: _Optional[_Union[_refs_pb2.PaneRef, _Mapping]] = ...) -> None: ...

class StartCallShareResponse(_message.Message):
    __slots__ = ("share", "call", "linked")
    SHARE_FIELD_NUMBER: _ClassVar[int]
    CALL_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    share: _calls_pb2.CallShare
    call: _calls_pb2.Call
    linked: _common_pb2.Linked
    def __init__(self, share: _Optional[_Union[_calls_pb2.CallShare, _Mapping]] = ..., call: _Optional[_Union[_calls_pb2.Call, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class StopCallShareRequest(_message.Message):
    __slots__ = ("workspace", "call", "share")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CALL_FIELD_NUMBER: _ClassVar[int]
    SHARE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    call: _refs_pb2.CallRef
    share: _refs_pb2.CallShareRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., call: _Optional[_Union[_refs_pb2.CallRef, _Mapping]] = ..., share: _Optional[_Union[_refs_pb2.CallShareRef, _Mapping]] = ...) -> None: ...

class StopCallShareResponse(_message.Message):
    __slots__ = ("call", "linked")
    CALL_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    call: _calls_pb2.Call
    linked: _common_pb2.Linked
    def __init__(self, call: _Optional[_Union[_calls_pb2.Call, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class GetCallRequest(_message.Message):
    __slots__ = ("workspace", "call")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CALL_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    call: _refs_pb2.CallRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., call: _Optional[_Union[_refs_pb2.CallRef, _Mapping]] = ...) -> None: ...

class GetCallResponse(_message.Message):
    __slots__ = ("call", "linked")
    CALL_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    call: _calls_pb2.Call
    linked: _common_pb2.Linked
    def __init__(self, call: _Optional[_Union[_calls_pb2.Call, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class ListCallsRequest(_message.Message):
    __slots__ = ("workspace", "live", "page", "channel")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    LIVE_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    live: bool
    page: _common_pb2.PageRequest
    channel: _refs_pb2.ChannelRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., live: _Optional[bool] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ...) -> None: ...

class ListCallsResponse(_message.Message):
    __slots__ = ("calls", "linked", "page")
    CALLS_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    calls: _containers.RepeatedCompositeFieldContainer[_calls_pb2.Call]
    linked: _common_pb2.Linked
    page: _common_pb2.PageInfo
    def __init__(self, calls: _Optional[_Iterable[_Union[_calls_pb2.Call, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class ReportCallRequest(_message.Message):
    __slots__ = ("workspace", "call", "members")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CALL_FIELD_NUMBER: _ClassVar[int]
    MEMBERS_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    call: _refs_pb2.CallRef
    members: _containers.RepeatedCompositeFieldContainer[_calls_pb2.CallMember]
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., call: _Optional[_Union[_refs_pb2.CallRef, _Mapping]] = ..., members: _Optional[_Iterable[_Union[_calls_pb2.CallMember, _Mapping]]] = ...) -> None: ...

class ReportCallResponse(_message.Message):
    __slots__ = ("call",)
    CALL_FIELD_NUMBER: _ClassVar[int]
    call: _calls_pb2.Call
    def __init__(self, call: _Optional[_Union[_calls_pb2.Call, _Mapping]] = ...) -> None: ...

class ReportCallShareRequest(_message.Message):
    __slots__ = ("workspace", "call", "share", "live_at", "ended")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CALL_FIELD_NUMBER: _ClassVar[int]
    SHARE_FIELD_NUMBER: _ClassVar[int]
    LIVE_AT_FIELD_NUMBER: _ClassVar[int]
    ENDED_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    call: _refs_pb2.CallRef
    share: _refs_pb2.CallShareRef
    live_at: _timestamp_pb2.Timestamp
    ended: bool
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., call: _Optional[_Union[_refs_pb2.CallRef, _Mapping]] = ..., share: _Optional[_Union[_refs_pb2.CallShareRef, _Mapping]] = ..., live_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., ended: _Optional[bool] = ...) -> None: ...

class ReportCallShareResponse(_message.Message):
    __slots__ = ("call",)
    CALL_FIELD_NUMBER: _ClassVar[int]
    call: _calls_pb2.Call
    def __init__(self, call: _Optional[_Union[_calls_pb2.Call, _Mapping]] = ...) -> None: ...

class CaptionCallRequest(_message.Message):
    __slots__ = ("workspace", "call", "captions")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CALL_FIELD_NUMBER: _ClassVar[int]
    CAPTIONS_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    call: _refs_pb2.CallRef
    captions: _containers.RepeatedCompositeFieldContainer[_calls_pb2.Caption]
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., call: _Optional[_Union[_refs_pb2.CallRef, _Mapping]] = ..., captions: _Optional[_Iterable[_Union[_calls_pb2.Caption, _Mapping]]] = ...) -> None: ...

class CaptionCallResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class CloseCallRequest(_message.Message):
    __slots__ = ("workspace", "call", "reason", "detail")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CALL_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    DETAIL_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    call: _refs_pb2.CallRef
    reason: _calls_pb2.Call.EndReason
    detail: str
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., call: _Optional[_Union[_refs_pb2.CallRef, _Mapping]] = ..., reason: _Optional[_Union[_calls_pb2.Call.EndReason, str]] = ..., detail: _Optional[str] = ...) -> None: ...

class CloseCallResponse(_message.Message):
    __slots__ = ("call",)
    CALL_FIELD_NUMBER: _ClassVar[int]
    call: _calls_pb2.Call
    def __init__(self, call: _Optional[_Union[_calls_pb2.Call, _Mapping]] = ...) -> None: ...
