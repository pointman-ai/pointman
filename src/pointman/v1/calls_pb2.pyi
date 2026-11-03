import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.api import field_behavior_pb2 as _field_behavior_pb2
from google.api import resource_pb2 as _resource_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class Call(_message.Message):
    __slots__ = ("id", "machine", "state", "started_by", "started_at", "ended_at", "end_reason", "ended_by", "members", "joined", "agents", "post", "shares", "waiting", "channel")
    class State(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STATE_UNSPECIFIED: _ClassVar[Call.State]
        STATE_STARTING: _ClassVar[Call.State]
        STATE_LIVE: _ClassVar[Call.State]
        STATE_ENDED: _ClassVar[Call.State]
    STATE_UNSPECIFIED: Call.State
    STATE_STARTING: Call.State
    STATE_LIVE: Call.State
    STATE_ENDED: Call.State
    class EndReason(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        END_REASON_UNSPECIFIED: _ClassVar[Call.EndReason]
        END_REASON_ENDED: _ClassVar[Call.EndReason]
        END_REASON_EMPTY: _ClassVar[Call.EndReason]
        END_REASON_ERROR: _ClassVar[Call.EndReason]
        END_REASON_SHUTDOWN: _ClassVar[Call.EndReason]
    END_REASON_UNSPECIFIED: Call.EndReason
    END_REASON_ENDED: Call.EndReason
    END_REASON_EMPTY: Call.EndReason
    END_REASON_ERROR: Call.EndReason
    END_REASON_SHUTDOWN: Call.EndReason
    ID_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    STARTED_BY_FIELD_NUMBER: _ClassVar[int]
    STARTED_AT_FIELD_NUMBER: _ClassVar[int]
    ENDED_AT_FIELD_NUMBER: _ClassVar[int]
    END_REASON_FIELD_NUMBER: _ClassVar[int]
    ENDED_BY_FIELD_NUMBER: _ClassVar[int]
    MEMBERS_FIELD_NUMBER: _ClassVar[int]
    JOINED_FIELD_NUMBER: _ClassVar[int]
    AGENTS_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    SHARES_FIELD_NUMBER: _ClassVar[int]
    WAITING_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    id: str
    machine: _refs_pb2.MachineRef
    state: Call.State
    started_by: _refs_pb2.MemberRef
    started_at: _timestamp_pb2.Timestamp
    ended_at: _timestamp_pb2.Timestamp
    end_reason: Call.EndReason
    ended_by: _refs_pb2.MemberRef
    members: _containers.RepeatedCompositeFieldContainer[CallMember]
    joined: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
    agents: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
    post: _refs_pb2.PostRef
    shares: _containers.RepeatedCompositeFieldContainer[CallShare]
    waiting: _containers.RepeatedCompositeFieldContainer[CallWait]
    channel: _refs_pb2.ChannelRef
    def __init__(self, id: _Optional[str] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., state: _Optional[_Union[Call.State, str]] = ..., started_by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., started_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., ended_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., end_reason: _Optional[_Union[Call.EndReason, str]] = ..., ended_by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., members: _Optional[_Iterable[_Union[CallMember, _Mapping]]] = ..., joined: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ..., agents: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., shares: _Optional[_Iterable[_Union[CallShare, _Mapping]]] = ..., waiting: _Optional[_Iterable[_Union[CallWait, _Mapping]]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ...) -> None: ...

class CallSummary(_message.Message):
    __slots__ = ("id", "state", "end_reason", "members", "started_at", "ended_at", "channel")
    ID_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    END_REASON_FIELD_NUMBER: _ClassVar[int]
    MEMBERS_FIELD_NUMBER: _ClassVar[int]
    STARTED_AT_FIELD_NUMBER: _ClassVar[int]
    ENDED_AT_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    id: str
    state: Call.State
    end_reason: Call.EndReason
    members: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
    started_at: _timestamp_pb2.Timestamp
    ended_at: _timestamp_pb2.Timestamp
    channel: _refs_pb2.ChannelRef
    def __init__(self, id: _Optional[str] = ..., state: _Optional[_Union[Call.State, str]] = ..., end_reason: _Optional[_Union[Call.EndReason, str]] = ..., members: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ..., started_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., ended_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ...) -> None: ...

class CallMember(_message.Message):
    __slots__ = ("member", "agent", "joined_at", "muted", "hand")
    MEMBER_FIELD_NUMBER: _ClassVar[int]
    AGENT_FIELD_NUMBER: _ClassVar[int]
    JOINED_AT_FIELD_NUMBER: _ClassVar[int]
    MUTED_FIELD_NUMBER: _ClassVar[int]
    HAND_FIELD_NUMBER: _ClassVar[int]
    member: _refs_pb2.MemberRef
    agent: bool
    joined_at: _timestamp_pb2.Timestamp
    muted: bool
    hand: bool
    def __init__(self, member: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., agent: _Optional[bool] = ..., joined_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., muted: _Optional[bool] = ..., hand: _Optional[bool] = ...) -> None: ...

class CallWait(_message.Message):
    __slots__ = ("agent", "run", "since", "channel")
    AGENT_FIELD_NUMBER: _ClassVar[int]
    RUN_FIELD_NUMBER: _ClassVar[int]
    SINCE_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    agent: _refs_pb2.MemberRef
    run: _refs_pb2.RunRef
    since: _timestamp_pb2.Timestamp
    channel: _refs_pb2.ChannelRef
    def __init__(self, agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., run: _Optional[_Union[_refs_pb2.RunRef, _Mapping]] = ..., since: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ...) -> None: ...

class CallShare(_message.Message):
    __slots__ = ("id", "no", "member", "kind", "title", "pane", "started_at", "live_at", "ended_at", "end_reason")
    class Kind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        KIND_UNSPECIFIED: _ClassVar[CallShare.Kind]
        KIND_CAMERA: _ClassVar[CallShare.Kind]
        KIND_SCREEN: _ClassVar[CallShare.Kind]
        KIND_PANE: _ClassVar[CallShare.Kind]
    KIND_UNSPECIFIED: CallShare.Kind
    KIND_CAMERA: CallShare.Kind
    KIND_SCREEN: CallShare.Kind
    KIND_PANE: CallShare.Kind
    class EndReason(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        END_REASON_UNSPECIFIED: _ClassVar[CallShare.EndReason]
        END_REASON_STOPPED: _ClassVar[CallShare.EndReason]
        END_REASON_LEFT: _ClassVar[CallShare.EndReason]
        END_REASON_PANE_CLOSED: _ClassVar[CallShare.EndReason]
        END_REASON_CALL_ENDED: _ClassVar[CallShare.EndReason]
        END_REASON_NO_FRAMES: _ClassVar[CallShare.EndReason]
    END_REASON_UNSPECIFIED: CallShare.EndReason
    END_REASON_STOPPED: CallShare.EndReason
    END_REASON_LEFT: CallShare.EndReason
    END_REASON_PANE_CLOSED: CallShare.EndReason
    END_REASON_CALL_ENDED: CallShare.EndReason
    END_REASON_NO_FRAMES: CallShare.EndReason
    ID_FIELD_NUMBER: _ClassVar[int]
    NO_FIELD_NUMBER: _ClassVar[int]
    MEMBER_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    PANE_FIELD_NUMBER: _ClassVar[int]
    STARTED_AT_FIELD_NUMBER: _ClassVar[int]
    LIVE_AT_FIELD_NUMBER: _ClassVar[int]
    ENDED_AT_FIELD_NUMBER: _ClassVar[int]
    END_REASON_FIELD_NUMBER: _ClassVar[int]
    id: str
    no: int
    member: _refs_pb2.MemberRef
    kind: CallShare.Kind
    title: str
    pane: _refs_pb2.PaneRef
    started_at: _timestamp_pb2.Timestamp
    live_at: _timestamp_pb2.Timestamp
    ended_at: _timestamp_pb2.Timestamp
    end_reason: CallShare.EndReason
    def __init__(self, id: _Optional[str] = ..., no: _Optional[int] = ..., member: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., kind: _Optional[_Union[CallShare.Kind, str]] = ..., title: _Optional[str] = ..., pane: _Optional[_Union[_refs_pb2.PaneRef, _Mapping]] = ..., started_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., live_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., ended_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., end_reason: _Optional[_Union[CallShare.EndReason, str]] = ...) -> None: ...

class Caption(_message.Message):
    __slots__ = ("speaker", "text", "at")
    SPEAKER_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    AT_FIELD_NUMBER: _ClassVar[int]
    speaker: _refs_pb2.MemberRef
    text: str
    at: _timestamp_pb2.Timestamp
    def __init__(self, speaker: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., text: _Optional[str] = ..., at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...
