import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.protobuf import empty_pb2 as _empty_pb2
from google.protobuf import struct_pb2 as _struct_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import blocks_pb2 as _blocks_pb2
from pointman.v1 import nodes_pb2 as _nodes_pb2
from pointman.v1 import panes_pb2 as _panes_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class Protocol(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    PROTOCOL_UNSPECIFIED: _ClassVar[Protocol]
    PROTOCOL_TYPED: _ClassVar[Protocol]
PROTOCOL_UNSPECIFIED: Protocol
PROTOCOL_TYPED: Protocol

class InitializeRequest(_message.Message):
    __slots__ = ("protocol", "node", "machine", "settings", "work_dir", "state_dir", "config_dir", "roots")
    PROTOCOL_FIELD_NUMBER: _ClassVar[int]
    NODE_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    SETTINGS_FIELD_NUMBER: _ClassVar[int]
    WORK_DIR_FIELD_NUMBER: _ClassVar[int]
    STATE_DIR_FIELD_NUMBER: _ClassVar[int]
    CONFIG_DIR_FIELD_NUMBER: _ClassVar[int]
    ROOTS_FIELD_NUMBER: _ClassVar[int]
    protocol: Protocol
    node: str
    machine: _refs_pb2.MachineRef
    settings: _struct_pb2.Struct
    work_dir: str
    state_dir: str
    config_dir: str
    roots: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, protocol: _Optional[_Union[Protocol, str]] = ..., node: _Optional[str] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., settings: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ..., work_dir: _Optional[str] = ..., state_dir: _Optional[str] = ..., config_dir: _Optional[str] = ..., roots: _Optional[_Iterable[str]] = ...) -> None: ...

class InitializeResponse(_message.Message):
    __slots__ = ("protocol", "id", "version")
    PROTOCOL_FIELD_NUMBER: _ClassVar[int]
    ID_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    protocol: Protocol
    id: str
    version: str
    def __init__(self, protocol: _Optional[_Union[Protocol, str]] = ..., id: _Optional[str] = ..., version: _Optional[str] = ...) -> None: ...

class ShutdownRequest(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class ShutdownResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class CommandStartRequest(_message.Message):
    __slots__ = ("command", "kind", "params", "work", "checkpoint")
    COMMAND_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    PARAMS_FIELD_NUMBER: _ClassVar[int]
    WORK_FIELD_NUMBER: _ClassVar[int]
    CHECKPOINT_FIELD_NUMBER: _ClassVar[int]
    command: _refs_pb2.CommandRef
    kind: str
    params: _struct_pb2.Struct
    work: str
    checkpoint: _struct_pb2.Value
    def __init__(self, command: _Optional[_Union[_refs_pb2.CommandRef, _Mapping]] = ..., kind: _Optional[str] = ..., params: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ..., work: _Optional[str] = ..., checkpoint: _Optional[_Union[_struct_pb2.Value, _Mapping]] = ...) -> None: ...

class CommandStartResponse(_message.Message):
    __slots__ = ("already",)
    ALREADY_FIELD_NUMBER: _ClassVar[int]
    already: bool
    def __init__(self, already: _Optional[bool] = ...) -> None: ...

class CommandCancelRequest(_message.Message):
    __slots__ = ("command",)
    COMMAND_FIELD_NUMBER: _ClassVar[int]
    command: _refs_pb2.CommandRef
    def __init__(self, command: _Optional[_Union[_refs_pb2.CommandRef, _Mapping]] = ...) -> None: ...

class CommandCancelResponse(_message.Message):
    __slots__ = ("found",)
    FOUND_FIELD_NUMBER: _ClassVar[int]
    found: bool
    def __init__(self, found: _Optional[bool] = ...) -> None: ...

class ProgressRequest(_message.Message):
    __slots__ = ("command", "fraction", "stage", "detail")
    COMMAND_FIELD_NUMBER: _ClassVar[int]
    FRACTION_FIELD_NUMBER: _ClassVar[int]
    STAGE_FIELD_NUMBER: _ClassVar[int]
    DETAIL_FIELD_NUMBER: _ClassVar[int]
    command: _refs_pb2.CommandRef
    fraction: float
    stage: str
    detail: _struct_pb2.Struct
    def __init__(self, command: _Optional[_Union[_refs_pb2.CommandRef, _Mapping]] = ..., fraction: _Optional[float] = ..., stage: _Optional[str] = ..., detail: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ...) -> None: ...

class OutputRequest(_message.Message):
    __slots__ = ("command", "path", "kind", "role", "meta")
    class Role(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        ROLE_UNSPECIFIED: _ClassVar[OutputRequest.Role]
        ROLE_MAIN: _ClassVar[OutputRequest.Role]
        ROLE_PROXY: _ClassVar[OutputRequest.Role]
        ROLE_POSTER: _ClassVar[OutputRequest.Role]
        ROLE_THUMB: _ClassVar[OutputRequest.Role]
        ROLE_CONTACT_SHEET: _ClassVar[OutputRequest.Role]
    ROLE_UNSPECIFIED: OutputRequest.Role
    ROLE_MAIN: OutputRequest.Role
    ROLE_PROXY: OutputRequest.Role
    ROLE_POSTER: OutputRequest.Role
    ROLE_THUMB: OutputRequest.Role
    ROLE_CONTACT_SHEET: OutputRequest.Role
    COMMAND_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    ROLE_FIELD_NUMBER: _ClassVar[int]
    META_FIELD_NUMBER: _ClassVar[int]
    command: _refs_pb2.CommandRef
    path: str
    kind: str
    role: OutputRequest.Role
    meta: _struct_pb2.Struct
    def __init__(self, command: _Optional[_Union[_refs_pb2.CommandRef, _Mapping]] = ..., path: _Optional[str] = ..., kind: _Optional[str] = ..., role: _Optional[_Union[OutputRequest.Role, str]] = ..., meta: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ...) -> None: ...

class DoneRequest(_message.Message):
    __slots__ = ("command", "result")
    COMMAND_FIELD_NUMBER: _ClassVar[int]
    RESULT_FIELD_NUMBER: _ClassVar[int]
    command: _refs_pb2.CommandRef
    result: _struct_pb2.Value
    def __init__(self, command: _Optional[_Union[_refs_pb2.CommandRef, _Mapping]] = ..., result: _Optional[_Union[_struct_pb2.Value, _Mapping]] = ...) -> None: ...

class FailedRequest(_message.Message):
    __slots__ = ("command", "error", "retry", "cancelled", "code")
    COMMAND_FIELD_NUMBER: _ClassVar[int]
    ERROR_FIELD_NUMBER: _ClassVar[int]
    RETRY_FIELD_NUMBER: _ClassVar[int]
    CANCELLED_FIELD_NUMBER: _ClassVar[int]
    CODE_FIELD_NUMBER: _ClassVar[int]
    command: _refs_pb2.CommandRef
    error: str
    retry: bool
    cancelled: bool
    code: str
    def __init__(self, command: _Optional[_Union[_refs_pb2.CommandRef, _Mapping]] = ..., error: _Optional[str] = ..., retry: _Optional[bool] = ..., cancelled: _Optional[bool] = ..., code: _Optional[str] = ...) -> None: ...

class CheckpointRequest(_message.Message):
    __slots__ = ("command", "state")
    COMMAND_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    command: _refs_pb2.CommandRef
    state: _struct_pb2.Value
    def __init__(self, command: _Optional[_Union[_refs_pb2.CommandRef, _Mapping]] = ..., state: _Optional[_Union[_struct_pb2.Value, _Mapping]] = ...) -> None: ...

class EventRequest(_message.Message):
    __slots__ = ("name", "data")
    NAME_FIELD_NUMBER: _ClassVar[int]
    DATA_FIELD_NUMBER: _ClassVar[int]
    name: str
    data: _struct_pb2.Struct
    def __init__(self, name: _Optional[str] = ..., data: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ...) -> None: ...

class PaneOpenRequest(_message.Message):
    __slots__ = ("pane", "open", "target", "context", "viewer")
    PANE_FIELD_NUMBER: _ClassVar[int]
    OPEN_FIELD_NUMBER: _ClassVar[int]
    TARGET_FIELD_NUMBER: _ClassVar[int]
    CONTEXT_FIELD_NUMBER: _ClassVar[int]
    VIEWER_FIELD_NUMBER: _ClassVar[int]
    pane: _refs_pb2.PaneRef
    open: str
    target: _struct_pb2.Struct
    context: _panes_pb2.PaneContext
    viewer: PaneViewer
    def __init__(self, pane: _Optional[_Union[_refs_pb2.PaneRef, _Mapping]] = ..., open: _Optional[str] = ..., target: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ..., context: _Optional[_Union[_panes_pb2.PaneContext, _Mapping]] = ..., viewer: _Optional[_Union[PaneViewer, _Mapping]] = ...) -> None: ...

class PaneViewer(_message.Message):
    __slots__ = ("person",)
    PERSON_FIELD_NUMBER: _ClassVar[int]
    person: _refs_pb2.MemberRef
    def __init__(self, person: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ...) -> None: ...

class PaneOpenResponse(_message.Message):
    __slots__ = ("format", "title", "content", "page", "video", "call", "control")
    class Page(_message.Message):
        __slots__ = ("path", "folder")
        PATH_FIELD_NUMBER: _ClassVar[int]
        FOLDER_FIELD_NUMBER: _ClassVar[int]
        path: str
        folder: str
        def __init__(self, path: _Optional[str] = ..., folder: _Optional[str] = ...) -> None: ...
    class Video(_message.Message):
        __slots__ = ("codec", "width", "height", "fps", "audio")
        class Codec(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
            __slots__ = ()
            CODEC_UNSPECIFIED: _ClassVar[PaneOpenResponse.Video.Codec]
            CODEC_MJPEG: _ClassVar[PaneOpenResponse.Video.Codec]
        CODEC_UNSPECIFIED: PaneOpenResponse.Video.Codec
        CODEC_MJPEG: PaneOpenResponse.Video.Codec
        class Audio(_message.Message):
            __slots__ = ("codec", "rate", "channels")
            class Codec(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
                __slots__ = ()
                CODEC_UNSPECIFIED: _ClassVar[PaneOpenResponse.Video.Audio.Codec]
                CODEC_AAC: _ClassVar[PaneOpenResponse.Video.Audio.Codec]
            CODEC_UNSPECIFIED: PaneOpenResponse.Video.Audio.Codec
            CODEC_AAC: PaneOpenResponse.Video.Audio.Codec
            CODEC_FIELD_NUMBER: _ClassVar[int]
            RATE_FIELD_NUMBER: _ClassVar[int]
            CHANNELS_FIELD_NUMBER: _ClassVar[int]
            codec: PaneOpenResponse.Video.Audio.Codec
            rate: int
            channels: int
            def __init__(self, codec: _Optional[_Union[PaneOpenResponse.Video.Audio.Codec, str]] = ..., rate: _Optional[int] = ..., channels: _Optional[int] = ...) -> None: ...
        CODEC_FIELD_NUMBER: _ClassVar[int]
        WIDTH_FIELD_NUMBER: _ClassVar[int]
        HEIGHT_FIELD_NUMBER: _ClassVar[int]
        FPS_FIELD_NUMBER: _ClassVar[int]
        AUDIO_FIELD_NUMBER: _ClassVar[int]
        codec: PaneOpenResponse.Video.Codec
        width: int
        height: int
        fps: float
        audio: PaneOpenResponse.Video.Audio
        def __init__(self, codec: _Optional[_Union[PaneOpenResponse.Video.Codec, str]] = ..., width: _Optional[int] = ..., height: _Optional[int] = ..., fps: _Optional[float] = ..., audio: _Optional[_Union[PaneOpenResponse.Video.Audio, _Mapping]] = ...) -> None: ...
    class Call(_message.Message):
        __slots__ = ("down", "up")
        class Sound(_message.Message):
            __slots__ = ("codec", "rate", "channels")
            class Codec(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
                __slots__ = ()
                CODEC_UNSPECIFIED: _ClassVar[PaneOpenResponse.Call.Sound.Codec]
                CODEC_OPUS: _ClassVar[PaneOpenResponse.Call.Sound.Codec]
            CODEC_UNSPECIFIED: PaneOpenResponse.Call.Sound.Codec
            CODEC_OPUS: PaneOpenResponse.Call.Sound.Codec
            CODEC_FIELD_NUMBER: _ClassVar[int]
            RATE_FIELD_NUMBER: _ClassVar[int]
            CHANNELS_FIELD_NUMBER: _ClassVar[int]
            codec: PaneOpenResponse.Call.Sound.Codec
            rate: int
            channels: int
            def __init__(self, codec: _Optional[_Union[PaneOpenResponse.Call.Sound.Codec, str]] = ..., rate: _Optional[int] = ..., channels: _Optional[int] = ...) -> None: ...
        DOWN_FIELD_NUMBER: _ClassVar[int]
        UP_FIELD_NUMBER: _ClassVar[int]
        down: PaneOpenResponse.Call.Sound
        up: PaneOpenResponse.Call.Sound
        def __init__(self, down: _Optional[_Union[PaneOpenResponse.Call.Sound, _Mapping]] = ..., up: _Optional[_Union[PaneOpenResponse.Call.Sound, _Mapping]] = ...) -> None: ...
    FORMAT_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    CONTENT_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    VIDEO_FIELD_NUMBER: _ClassVar[int]
    CALL_FIELD_NUMBER: _ClassVar[int]
    CONTROL_FIELD_NUMBER: _ClassVar[int]
    format: _panes_pb2.PaneFormat
    title: str
    content: _panes_pb2.PaneContent
    page: PaneOpenResponse.Page
    video: PaneOpenResponse.Video
    call: PaneOpenResponse.Call
    control: bool
    def __init__(self, format: _Optional[_Union[_panes_pb2.PaneFormat, str]] = ..., title: _Optional[str] = ..., content: _Optional[_Union[_panes_pb2.PaneContent, _Mapping]] = ..., page: _Optional[_Union[PaneOpenResponse.Page, _Mapping]] = ..., video: _Optional[_Union[PaneOpenResponse.Video, _Mapping]] = ..., call: _Optional[_Union[PaneOpenResponse.Call, _Mapping]] = ..., control: _Optional[bool] = ...) -> None: ...

class PaneInputRequest(_message.Message):
    __slots__ = ("pane", "seq", "event")
    PANE_FIELD_NUMBER: _ClassVar[int]
    SEQ_FIELD_NUMBER: _ClassVar[int]
    EVENT_FIELD_NUMBER: _ClassVar[int]
    pane: _refs_pb2.PaneRef
    seq: int
    event: _panes_pb2.PaneInput
    def __init__(self, pane: _Optional[_Union[_refs_pb2.PaneRef, _Mapping]] = ..., seq: _Optional[int] = ..., event: _Optional[_Union[_panes_pb2.PaneInput, _Mapping]] = ...) -> None: ...

class PaneInputResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class PaneControlRequest(_message.Message):
    __slots__ = ("pane", "until", "by", "device")
    PANE_FIELD_NUMBER: _ClassVar[int]
    UNTIL_FIELD_NUMBER: _ClassVar[int]
    BY_FIELD_NUMBER: _ClassVar[int]
    DEVICE_FIELD_NUMBER: _ClassVar[int]
    pane: _refs_pb2.PaneRef
    until: _timestamp_pb2.Timestamp
    by: _refs_pb2.MemberRef
    device: _refs_pb2.DeviceRef
    def __init__(self, pane: _Optional[_Union[_refs_pb2.PaneRef, _Mapping]] = ..., until: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., device: _Optional[_Union[_refs_pb2.DeviceRef, _Mapping]] = ...) -> None: ...

class PaneControlResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class PaneContextRequest(_message.Message):
    __slots__ = ("pane", "context")
    PANE_FIELD_NUMBER: _ClassVar[int]
    CONTEXT_FIELD_NUMBER: _ClassVar[int]
    pane: _refs_pb2.PaneRef
    context: _panes_pb2.PaneContext
    def __init__(self, pane: _Optional[_Union[_refs_pb2.PaneRef, _Mapping]] = ..., context: _Optional[_Union[_panes_pb2.PaneContext, _Mapping]] = ...) -> None: ...

class PaneCloseRequest(_message.Message):
    __slots__ = ("pane", "reason")
    PANE_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    pane: _refs_pb2.PaneRef
    reason: str
    def __init__(self, pane: _Optional[_Union[_refs_pb2.PaneRef, _Mapping]] = ..., reason: _Optional[str] = ...) -> None: ...

class PaneViewersRequest(_message.Message):
    __slots__ = ("pane", "attached")
    PANE_FIELD_NUMBER: _ClassVar[int]
    ATTACHED_FIELD_NUMBER: _ClassVar[int]
    pane: _refs_pb2.PaneRef
    attached: int
    def __init__(self, pane: _Optional[_Union[_refs_pb2.PaneRef, _Mapping]] = ..., attached: _Optional[int] = ...) -> None: ...

class PaneMicRequest(_message.Message):
    __slots__ = ("pane", "seq", "captured_ms", "opus")
    PANE_FIELD_NUMBER: _ClassVar[int]
    SEQ_FIELD_NUMBER: _ClassVar[int]
    CAPTURED_MS_FIELD_NUMBER: _ClassVar[int]
    OPUS_FIELD_NUMBER: _ClassVar[int]
    pane: _refs_pb2.PaneRef
    seq: int
    captured_ms: int
    opus: bytes
    def __init__(self, pane: _Optional[_Union[_refs_pb2.PaneRef, _Mapping]] = ..., seq: _Optional[int] = ..., captured_ms: _Optional[int] = ..., opus: _Optional[bytes] = ...) -> None: ...

class PaneSetRequest(_message.Message):
    __slots__ = ("pane", "content")
    PANE_FIELD_NUMBER: _ClassVar[int]
    CONTENT_FIELD_NUMBER: _ClassVar[int]
    pane: _refs_pb2.PaneRef
    content: _panes_pb2.PaneContent
    def __init__(self, pane: _Optional[_Union[_refs_pb2.PaneRef, _Mapping]] = ..., content: _Optional[_Union[_panes_pb2.PaneContent, _Mapping]] = ...) -> None: ...

class PaneEditRequest(_message.Message):
    __slots__ = ("pane", "edits")
    PANE_FIELD_NUMBER: _ClassVar[int]
    EDITS_FIELD_NUMBER: _ClassVar[int]
    pane: _refs_pb2.PaneRef
    edits: _containers.RepeatedCompositeFieldContainer[_panes_pb2.PaneEdit]
    def __init__(self, pane: _Optional[_Union[_refs_pb2.PaneRef, _Mapping]] = ..., edits: _Optional[_Iterable[_Union[_panes_pb2.PaneEdit, _Mapping]]] = ...) -> None: ...

class PaneTitleRequest(_message.Message):
    __slots__ = ("pane", "title")
    PANE_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    pane: _refs_pb2.PaneRef
    title: str
    def __init__(self, pane: _Optional[_Union[_refs_pb2.PaneRef, _Mapping]] = ..., title: _Optional[str] = ...) -> None: ...

class PaneMessageRequest(_message.Message):
    __slots__ = ("pane", "data")
    PANE_FIELD_NUMBER: _ClassVar[int]
    DATA_FIELD_NUMBER: _ClassVar[int]
    pane: _refs_pb2.PaneRef
    data: _struct_pb2.Value
    def __init__(self, pane: _Optional[_Union[_refs_pb2.PaneRef, _Mapping]] = ..., data: _Optional[_Union[_struct_pb2.Value, _Mapping]] = ...) -> None: ...

class PaneClosedRequest(_message.Message):
    __slots__ = ("pane", "reason")
    PANE_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    pane: _refs_pb2.PaneRef
    reason: str
    def __init__(self, pane: _Optional[_Union[_refs_pb2.PaneRef, _Mapping]] = ..., reason: _Optional[str] = ...) -> None: ...

class PaneFrameRequest(_message.Message):
    __slots__ = ("pane", "captured_ms", "width", "height", "jpeg")
    PANE_FIELD_NUMBER: _ClassVar[int]
    CAPTURED_MS_FIELD_NUMBER: _ClassVar[int]
    WIDTH_FIELD_NUMBER: _ClassVar[int]
    HEIGHT_FIELD_NUMBER: _ClassVar[int]
    JPEG_FIELD_NUMBER: _ClassVar[int]
    pane: _refs_pb2.PaneRef
    captured_ms: int
    width: int
    height: int
    jpeg: bytes
    def __init__(self, pane: _Optional[_Union[_refs_pb2.PaneRef, _Mapping]] = ..., captured_ms: _Optional[int] = ..., width: _Optional[int] = ..., height: _Optional[int] = ..., jpeg: _Optional[bytes] = ...) -> None: ...

class PaneAudioRequest(_message.Message):
    __slots__ = ("pane", "captured_ms", "aac", "opus")
    PANE_FIELD_NUMBER: _ClassVar[int]
    CAPTURED_MS_FIELD_NUMBER: _ClassVar[int]
    AAC_FIELD_NUMBER: _ClassVar[int]
    OPUS_FIELD_NUMBER: _ClassVar[int]
    pane: _refs_pb2.PaneRef
    captured_ms: int
    aac: bytes
    opus: bytes
    def __init__(self, pane: _Optional[_Union[_refs_pb2.PaneRef, _Mapping]] = ..., captured_ms: _Optional[int] = ..., aac: _Optional[bytes] = ..., opus: _Optional[bytes] = ...) -> None: ...

class PaneFlushRequest(_message.Message):
    __slots__ = ("pane",)
    PANE_FIELD_NUMBER: _ClassVar[int]
    pane: _refs_pb2.PaneRef
    def __init__(self, pane: _Optional[_Union[_refs_pb2.PaneRef, _Mapping]] = ...) -> None: ...

class PaneEventRequest(_message.Message):
    __slots__ = ("pane", "event")
    PANE_FIELD_NUMBER: _ClassVar[int]
    EVENT_FIELD_NUMBER: _ClassVar[int]
    pane: _refs_pb2.PaneRef
    event: _struct_pb2.Struct
    def __init__(self, pane: _Optional[_Union[_refs_pb2.PaneRef, _Mapping]] = ..., event: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ...) -> None: ...

class SessionPrepareRequest(_message.Message):
    __slots__ = ("run", "agent", "harness", "folder", "model", "connectors", "key_labels")
    RUN_FIELD_NUMBER: _ClassVar[int]
    AGENT_FIELD_NUMBER: _ClassVar[int]
    HARNESS_FIELD_NUMBER: _ClassVar[int]
    FOLDER_FIELD_NUMBER: _ClassVar[int]
    MODEL_FIELD_NUMBER: _ClassVar[int]
    CONNECTORS_FIELD_NUMBER: _ClassVar[int]
    KEY_LABELS_FIELD_NUMBER: _ClassVar[int]
    run: _refs_pb2.RunRef
    agent: _refs_pb2.MemberRef
    harness: str
    folder: str
    model: str
    connectors: _containers.RepeatedScalarFieldContainer[str]
    key_labels: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, run: _Optional[_Union[_refs_pb2.RunRef, _Mapping]] = ..., agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., harness: _Optional[str] = ..., folder: _Optional[str] = ..., model: _Optional[str] = ..., connectors: _Optional[_Iterable[str]] = ..., key_labels: _Optional[_Iterable[str]] = ...) -> None: ...

class SessionPrepareResponse(_message.Message):
    __slots__ = ("env", "account", "key_label")
    class EnvEntry(_message.Message):
        __slots__ = ("key", "value")
        KEY_FIELD_NUMBER: _ClassVar[int]
        VALUE_FIELD_NUMBER: _ClassVar[int]
        key: str
        value: str
        def __init__(self, key: _Optional[str] = ..., value: _Optional[str] = ...) -> None: ...
    ENV_FIELD_NUMBER: _ClassVar[int]
    ACCOUNT_FIELD_NUMBER: _ClassVar[int]
    KEY_LABEL_FIELD_NUMBER: _ClassVar[int]
    env: _containers.ScalarMap[str, str]
    account: str
    key_label: str
    def __init__(self, env: _Optional[_Mapping[str, str]] = ..., account: _Optional[str] = ..., key_label: _Optional[str] = ...) -> None: ...

class SessionEndedRequest(_message.Message):
    __slots__ = ("run", "agent", "harness", "account", "status", "error", "limits")
    class Status(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STATUS_UNSPECIFIED: _ClassVar[SessionEndedRequest.Status]
        STATUS_DONE: _ClassVar[SessionEndedRequest.Status]
        STATUS_FAILED: _ClassVar[SessionEndedRequest.Status]
        STATUS_CANCELLED: _ClassVar[SessionEndedRequest.Status]
        STATUS_LIMITED: _ClassVar[SessionEndedRequest.Status]
    STATUS_UNSPECIFIED: SessionEndedRequest.Status
    STATUS_DONE: SessionEndedRequest.Status
    STATUS_FAILED: SessionEndedRequest.Status
    STATUS_CANCELLED: SessionEndedRequest.Status
    STATUS_LIMITED: SessionEndedRequest.Status
    RUN_FIELD_NUMBER: _ClassVar[int]
    AGENT_FIELD_NUMBER: _ClassVar[int]
    HARNESS_FIELD_NUMBER: _ClassVar[int]
    ACCOUNT_FIELD_NUMBER: _ClassVar[int]
    STATUS_FIELD_NUMBER: _ClassVar[int]
    ERROR_FIELD_NUMBER: _ClassVar[int]
    LIMITS_FIELD_NUMBER: _ClassVar[int]
    run: _refs_pb2.RunRef
    agent: _refs_pb2.MemberRef
    harness: str
    account: str
    status: SessionEndedRequest.Status
    error: str
    limits: _struct_pb2.Struct
    def __init__(self, run: _Optional[_Union[_refs_pb2.RunRef, _Mapping]] = ..., agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., harness: _Optional[str] = ..., account: _Optional[str] = ..., status: _Optional[_Union[SessionEndedRequest.Status, str]] = ..., error: _Optional[str] = ..., limits: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ...) -> None: ...

class SessionEndedResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class HealthCheckRequest(_message.Message):
    __slots__ = ("people",)
    PEOPLE_FIELD_NUMBER: _ClassVar[int]
    people: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
    def __init__(self, people: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ...) -> None: ...

class HealthCheckResponse(_message.Message):
    __slots__ = ("parts",)
    PARTS_FIELD_NUMBER: _ClassVar[int]
    parts: _containers.RepeatedCompositeFieldContainer[_nodes_pb2.Health.Part]
    def __init__(self, parts: _Optional[_Iterable[_Union[_nodes_pb2.Health.Part, _Mapping]]] = ...) -> None: ...

class HealthFixRequest(_message.Message):
    __slots__ = ("part", "action", "force", "person")
    PART_FIELD_NUMBER: _ClassVar[int]
    ACTION_FIELD_NUMBER: _ClassVar[int]
    FORCE_FIELD_NUMBER: _ClassVar[int]
    PERSON_FIELD_NUMBER: _ClassVar[int]
    part: str
    action: _nodes_pb2.Health.Action
    force: bool
    person: _refs_pb2.MemberRef
    def __init__(self, part: _Optional[str] = ..., action: _Optional[_Union[_nodes_pb2.Health.Action, str]] = ..., force: _Optional[bool] = ..., person: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ...) -> None: ...

class HealthFixResponse(_message.Message):
    __slots__ = ("message", "url")
    MESSAGE_FIELD_NUMBER: _ClassVar[int]
    URL_FIELD_NUMBER: _ClassVar[int]
    message: str
    url: str
    def __init__(self, message: _Optional[str] = ..., url: _Optional[str] = ...) -> None: ...

class CredentialsSignInRequest(_message.Message):
    __slots__ = ("form", "label", "person", "session", "redirect_uri", "start")
    FORM_FIELD_NUMBER: _ClassVar[int]
    LABEL_FIELD_NUMBER: _ClassVar[int]
    PERSON_FIELD_NUMBER: _ClassVar[int]
    SESSION_FIELD_NUMBER: _ClassVar[int]
    REDIRECT_URI_FIELD_NUMBER: _ClassVar[int]
    START_FIELD_NUMBER: _ClassVar[int]
    form: str
    label: str
    person: _refs_pb2.MemberRef
    session: _refs_pb2.SignInRef
    redirect_uri: str
    start: str
    def __init__(self, form: _Optional[str] = ..., label: _Optional[str] = ..., person: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., session: _Optional[_Union[_refs_pb2.SignInRef, _Mapping]] = ..., redirect_uri: _Optional[str] = ..., start: _Optional[str] = ...) -> None: ...

class CredentialsSignInResponse(_message.Message):
    __slots__ = ("url", "prompt", "waits", "code", "state", "pane")
    class Pane(_message.Message):
        __slots__ = ("open", "target")
        OPEN_FIELD_NUMBER: _ClassVar[int]
        TARGET_FIELD_NUMBER: _ClassVar[int]
        open: str
        target: _struct_pb2.Struct
        def __init__(self, open: _Optional[str] = ..., target: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ...) -> None: ...
    URL_FIELD_NUMBER: _ClassVar[int]
    PROMPT_FIELD_NUMBER: _ClassVar[int]
    WAITS_FIELD_NUMBER: _ClassVar[int]
    CODE_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    PANE_FIELD_NUMBER: _ClassVar[int]
    url: str
    prompt: str
    waits: bool
    code: str
    state: str
    pane: CredentialsSignInResponse.Pane
    def __init__(self, url: _Optional[str] = ..., prompt: _Optional[str] = ..., waits: _Optional[bool] = ..., code: _Optional[str] = ..., state: _Optional[str] = ..., pane: _Optional[_Union[CredentialsSignInResponse.Pane, _Mapping]] = ...) -> None: ...

class CredentialsCodeRequest(_message.Message):
    __slots__ = ("form", "session", "code")
    FORM_FIELD_NUMBER: _ClassVar[int]
    SESSION_FIELD_NUMBER: _ClassVar[int]
    CODE_FIELD_NUMBER: _ClassVar[int]
    form: str
    session: _refs_pb2.SignInRef
    code: str
    def __init__(self, form: _Optional[str] = ..., session: _Optional[_Union[_refs_pb2.SignInRef, _Mapping]] = ..., code: _Optional[str] = ...) -> None: ...

class CredentialsCodeResponse(_message.Message):
    __slots__ = ("value", "note")
    VALUE_FIELD_NUMBER: _ClassVar[int]
    NOTE_FIELD_NUMBER: _ClassVar[int]
    value: str
    note: str
    def __init__(self, value: _Optional[str] = ..., note: _Optional[str] = ...) -> None: ...

class CredentialsWaitRequest(_message.Message):
    __slots__ = ("form", "session")
    FORM_FIELD_NUMBER: _ClassVar[int]
    SESSION_FIELD_NUMBER: _ClassVar[int]
    form: str
    session: _refs_pb2.SignInRef
    def __init__(self, form: _Optional[str] = ..., session: _Optional[_Union[_refs_pb2.SignInRef, _Mapping]] = ...) -> None: ...

class CredentialsWaitResponse(_message.Message):
    __slots__ = ("value",)
    VALUE_FIELD_NUMBER: _ClassVar[int]
    value: str
    def __init__(self, value: _Optional[str] = ...) -> None: ...

class OauthSharedClientRequest(_message.Message):
    __slots__ = ("provider",)
    PROVIDER_FIELD_NUMBER: _ClassVar[int]
    provider: str
    def __init__(self, provider: _Optional[str] = ...) -> None: ...

class OauthSharedClientResponse(_message.Message):
    __slots__ = ("shared", "client_id", "redirect_uri")
    SHARED_FIELD_NUMBER: _ClassVar[int]
    CLIENT_ID_FIELD_NUMBER: _ClassVar[int]
    REDIRECT_URI_FIELD_NUMBER: _ClassVar[int]
    shared: bool
    client_id: str
    redirect_uri: str
    def __init__(self, shared: _Optional[bool] = ..., client_id: _Optional[str] = ..., redirect_uri: _Optional[str] = ...) -> None: ...

class OauthTokenRequest(_message.Message):
    __slots__ = ("provider", "code", "refresh_token")
    PROVIDER_FIELD_NUMBER: _ClassVar[int]
    CODE_FIELD_NUMBER: _ClassVar[int]
    REFRESH_TOKEN_FIELD_NUMBER: _ClassVar[int]
    provider: str
    code: OauthCodeGrant
    refresh_token: str
    def __init__(self, provider: _Optional[str] = ..., code: _Optional[_Union[OauthCodeGrant, _Mapping]] = ..., refresh_token: _Optional[str] = ...) -> None: ...

class OauthCodeGrant(_message.Message):
    __slots__ = ("code", "verifier", "redirect_uri")
    CODE_FIELD_NUMBER: _ClassVar[int]
    VERIFIER_FIELD_NUMBER: _ClassVar[int]
    REDIRECT_URI_FIELD_NUMBER: _ClassVar[int]
    code: str
    verifier: str
    redirect_uri: str
    def __init__(self, code: _Optional[str] = ..., verifier: _Optional[str] = ..., redirect_uri: _Optional[str] = ...) -> None: ...

class OauthTokenResponse(_message.Message):
    __slots__ = ("access_token", "expires_in", "token_type", "scope", "refresh_token", "id_token")
    ACCESS_TOKEN_FIELD_NUMBER: _ClassVar[int]
    EXPIRES_IN_FIELD_NUMBER: _ClassVar[int]
    TOKEN_TYPE_FIELD_NUMBER: _ClassVar[int]
    SCOPE_FIELD_NUMBER: _ClassVar[int]
    REFRESH_TOKEN_FIELD_NUMBER: _ClassVar[int]
    ID_TOKEN_FIELD_NUMBER: _ClassVar[int]
    access_token: str
    expires_in: int
    token_type: str
    scope: str
    refresh_token: str
    id_token: str
    def __init__(self, access_token: _Optional[str] = ..., expires_in: _Optional[int] = ..., token_type: _Optional[str] = ..., scope: _Optional[str] = ..., refresh_token: _Optional[str] = ..., id_token: _Optional[str] = ...) -> None: ...

class McpInfoRequest(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class McpInfoResponse(_message.Message):
    __slots__ = ("name", "instructions")
    NAME_FIELD_NUMBER: _ClassVar[int]
    INSTRUCTIONS_FIELD_NUMBER: _ClassVar[int]
    name: str
    instructions: str
    def __init__(self, name: _Optional[str] = ..., instructions: _Optional[str] = ...) -> None: ...

class McpListToolsRequest(_message.Message):
    __slots__ = ("person", "fresh")
    PERSON_FIELD_NUMBER: _ClassVar[int]
    FRESH_FIELD_NUMBER: _ClassVar[int]
    person: _refs_pb2.MemberRef
    fresh: bool
    def __init__(self, person: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., fresh: _Optional[bool] = ...) -> None: ...

class McpListToolsResponse(_message.Message):
    __slots__ = ("signed_in", "tools")
    SIGNED_IN_FIELD_NUMBER: _ClassVar[int]
    TOOLS_FIELD_NUMBER: _ClassVar[int]
    signed_in: bool
    tools: _containers.RepeatedCompositeFieldContainer[_struct_pb2.Struct]
    def __init__(self, signed_in: _Optional[bool] = ..., tools: _Optional[_Iterable[_Union[_struct_pb2.Struct, _Mapping]]] = ...) -> None: ...

class McpCallToolRequest(_message.Message):
    __slots__ = ("person", "name", "arguments")
    PERSON_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    ARGUMENTS_FIELD_NUMBER: _ClassVar[int]
    person: _refs_pb2.MemberRef
    name: str
    arguments: _struct_pb2.Struct
    def __init__(self, person: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., name: _Optional[str] = ..., arguments: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ...) -> None: ...

class McpCallToolResponse(_message.Message):
    __slots__ = ("result",)
    RESULT_FIELD_NUMBER: _ClassVar[int]
    result: _struct_pb2.Struct
    def __init__(self, result: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ...) -> None: ...

class McpStatusRequest(_message.Message):
    __slots__ = ("person",)
    PERSON_FIELD_NUMBER: _ClassVar[int]
    person: _refs_pb2.MemberRef
    def __init__(self, person: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ...) -> None: ...

class McpStatusResponse(_message.Message):
    __slots__ = ("signed_in", "url")
    SIGNED_IN_FIELD_NUMBER: _ClassVar[int]
    URL_FIELD_NUMBER: _ClassVar[int]
    signed_in: bool
    url: str
    def __init__(self, signed_in: _Optional[bool] = ..., url: _Optional[str] = ...) -> None: ...

class OauthStartRequest(_message.Message):
    __slots__ = ("person", "redirect_uri")
    PERSON_FIELD_NUMBER: _ClassVar[int]
    REDIRECT_URI_FIELD_NUMBER: _ClassVar[int]
    person: _refs_pb2.MemberRef
    redirect_uri: str
    def __init__(self, person: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., redirect_uri: _Optional[str] = ...) -> None: ...

class OauthStartResponse(_message.Message):
    __slots__ = ("signed_in", "url", "state", "expires_in")
    SIGNED_IN_FIELD_NUMBER: _ClassVar[int]
    URL_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    EXPIRES_IN_FIELD_NUMBER: _ClassVar[int]
    signed_in: bool
    url: str
    state: str
    expires_in: int
    def __init__(self, signed_in: _Optional[bool] = ..., url: _Optional[str] = ..., state: _Optional[str] = ..., expires_in: _Optional[int] = ...) -> None: ...

class OauthCallbackRequest(_message.Message):
    __slots__ = ("state", "code", "iss")
    STATE_FIELD_NUMBER: _ClassVar[int]
    CODE_FIELD_NUMBER: _ClassVar[int]
    ISS_FIELD_NUMBER: _ClassVar[int]
    state: str
    code: str
    iss: str
    def __init__(self, state: _Optional[str] = ..., code: _Optional[str] = ..., iss: _Optional[str] = ...) -> None: ...

class OauthCallbackResponse(_message.Message):
    __slots__ = ("signed_in", "person", "tools")
    SIGNED_IN_FIELD_NUMBER: _ClassVar[int]
    PERSON_FIELD_NUMBER: _ClassVar[int]
    TOOLS_FIELD_NUMBER: _ClassVar[int]
    signed_in: bool
    person: _refs_pb2.MemberRef
    tools: int
    def __init__(self, signed_in: _Optional[bool] = ..., person: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., tools: _Optional[int] = ...) -> None: ...

class OauthLoadRequest(_message.Message):
    __slots__ = ("person",)
    PERSON_FIELD_NUMBER: _ClassVar[int]
    person: _refs_pb2.MemberRef
    def __init__(self, person: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ...) -> None: ...

class OauthLoadResponse(_message.Message):
    __slots__ = ("data", "refresh")
    DATA_FIELD_NUMBER: _ClassVar[int]
    REFRESH_FIELD_NUMBER: _ClassVar[int]
    data: _struct_pb2.Struct
    refresh: bool
    def __init__(self, data: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ..., refresh: _Optional[bool] = ...) -> None: ...

class OauthSaveRequest(_message.Message):
    __slots__ = ("person", "data", "state")
    PERSON_FIELD_NUMBER: _ClassVar[int]
    DATA_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    person: _refs_pb2.MemberRef
    data: _struct_pb2.Struct
    state: str
    def __init__(self, person: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., data: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ..., state: _Optional[str] = ...) -> None: ...

class OauthSaveResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class OauthPeopleRequest(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class OauthPeopleResponse(_message.Message):
    __slots__ = ("people",)
    PEOPLE_FIELD_NUMBER: _ClassVar[int]
    people: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
    def __init__(self, people: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ...) -> None: ...

class AgentsJoinRequest(_message.Message):
    __slots__ = ("agent", "pane", "instructions", "effort")
    class Effort(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        EFFORT_UNSPECIFIED: _ClassVar[AgentsJoinRequest.Effort]
        EFFORT_LOW: _ClassVar[AgentsJoinRequest.Effort]
        EFFORT_MEDIUM: _ClassVar[AgentsJoinRequest.Effort]
        EFFORT_HIGH: _ClassVar[AgentsJoinRequest.Effort]
        EFFORT_XHIGH: _ClassVar[AgentsJoinRequest.Effort]
        EFFORT_MAX: _ClassVar[AgentsJoinRequest.Effort]
    EFFORT_UNSPECIFIED: AgentsJoinRequest.Effort
    EFFORT_LOW: AgentsJoinRequest.Effort
    EFFORT_MEDIUM: AgentsJoinRequest.Effort
    EFFORT_HIGH: AgentsJoinRequest.Effort
    EFFORT_XHIGH: AgentsJoinRequest.Effort
    EFFORT_MAX: AgentsJoinRequest.Effort
    AGENT_FIELD_NUMBER: _ClassVar[int]
    PANE_FIELD_NUMBER: _ClassVar[int]
    INSTRUCTIONS_FIELD_NUMBER: _ClassVar[int]
    EFFORT_FIELD_NUMBER: _ClassVar[int]
    agent: _refs_pb2.MemberRef
    pane: _refs_pb2.PaneRef
    instructions: str
    effort: AgentsJoinRequest.Effort
    def __init__(self, agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., pane: _Optional[_Union[_refs_pb2.PaneRef, _Mapping]] = ..., instructions: _Optional[str] = ..., effort: _Optional[_Union[AgentsJoinRequest.Effort, str]] = ...) -> None: ...

class AgentsJoinResponse(_message.Message):
    __slots__ = ("live", "voice", "voice_speed")
    LIVE_FIELD_NUMBER: _ClassVar[int]
    VOICE_FIELD_NUMBER: _ClassVar[int]
    VOICE_SPEED_FIELD_NUMBER: _ClassVar[int]
    live: _refs_pb2.RunRef
    voice: str
    voice_speed: float
    def __init__(self, live: _Optional[_Union[_refs_pb2.RunRef, _Mapping]] = ..., voice: _Optional[str] = ..., voice_speed: _Optional[float] = ...) -> None: ...

class AgentsSayRequest(_message.Message):
    __slots__ = ("live", "text", "from_ms", "to_ms")
    LIVE_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    FROM_MS_FIELD_NUMBER: _ClassVar[int]
    TO_MS_FIELD_NUMBER: _ClassVar[int]
    live: _refs_pb2.RunRef
    text: str
    from_ms: int
    to_ms: int
    def __init__(self, live: _Optional[_Union[_refs_pb2.RunRef, _Mapping]] = ..., text: _Optional[str] = ..., from_ms: _Optional[int] = ..., to_ms: _Optional[int] = ...) -> None: ...

class AgentsSayResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class AgentsInterruptRequest(_message.Message):
    __slots__ = ("live",)
    LIVE_FIELD_NUMBER: _ClassVar[int]
    live: _refs_pb2.RunRef
    def __init__(self, live: _Optional[_Union[_refs_pb2.RunRef, _Mapping]] = ...) -> None: ...

class AgentsInterruptResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class AgentsLeaveRequest(_message.Message):
    __slots__ = ("live",)
    LIVE_FIELD_NUMBER: _ClassVar[int]
    live: _refs_pb2.RunRef
    def __init__(self, live: _Optional[_Union[_refs_pb2.RunRef, _Mapping]] = ...) -> None: ...

class AgentsLeaveResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class AgentsTextRequest(_message.Message):
    __slots__ = ("live", "seq", "text")
    LIVE_FIELD_NUMBER: _ClassVar[int]
    SEQ_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    live: _refs_pb2.RunRef
    seq: int
    text: str
    def __init__(self, live: _Optional[_Union[_refs_pb2.RunRef, _Mapping]] = ..., seq: _Optional[int] = ..., text: _Optional[str] = ...) -> None: ...

class AgentsToolRequest(_message.Message):
    __slots__ = ("live", "seq", "name", "state", "id", "text")
    class State(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STATE_UNSPECIFIED: _ClassVar[AgentsToolRequest.State]
        STATE_START: _ClassVar[AgentsToolRequest.State]
        STATE_END: _ClassVar[AgentsToolRequest.State]
    STATE_UNSPECIFIED: AgentsToolRequest.State
    STATE_START: AgentsToolRequest.State
    STATE_END: AgentsToolRequest.State
    LIVE_FIELD_NUMBER: _ClassVar[int]
    SEQ_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    ID_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    live: _refs_pb2.RunRef
    seq: int
    name: str
    state: AgentsToolRequest.State
    id: str
    text: str
    def __init__(self, live: _Optional[_Union[_refs_pb2.RunRef, _Mapping]] = ..., seq: _Optional[int] = ..., name: _Optional[str] = ..., state: _Optional[_Union[AgentsToolRequest.State, str]] = ..., id: _Optional[str] = ..., text: _Optional[str] = ...) -> None: ...

class AgentsTurnRequest(_message.Message):
    __slots__ = ("live", "seq", "text", "interrupted")
    LIVE_FIELD_NUMBER: _ClassVar[int]
    SEQ_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    INTERRUPTED_FIELD_NUMBER: _ClassVar[int]
    live: _refs_pb2.RunRef
    seq: int
    text: str
    interrupted: bool
    def __init__(self, live: _Optional[_Union[_refs_pb2.RunRef, _Mapping]] = ..., seq: _Optional[int] = ..., text: _Optional[str] = ..., interrupted: _Optional[bool] = ...) -> None: ...

class AgentsLeftRequest(_message.Message):
    __slots__ = ("live", "seq", "reason", "error")
    class Reason(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        REASON_UNSPECIFIED: _ClassVar[AgentsLeftRequest.Reason]
        REASON_LEFT: _ClassVar[AgentsLeftRequest.Reason]
        REASON_STOPPED: _ClassVar[AgentsLeftRequest.Reason]
        REASON_LIMIT: _ClassVar[AgentsLeftRequest.Reason]
        REASON_ERROR: _ClassVar[AgentsLeftRequest.Reason]
        REASON_ENDED: _ClassVar[AgentsLeftRequest.Reason]
    REASON_UNSPECIFIED: AgentsLeftRequest.Reason
    REASON_LEFT: AgentsLeftRequest.Reason
    REASON_STOPPED: AgentsLeftRequest.Reason
    REASON_LIMIT: AgentsLeftRequest.Reason
    REASON_ERROR: AgentsLeftRequest.Reason
    REASON_ENDED: AgentsLeftRequest.Reason
    LIVE_FIELD_NUMBER: _ClassVar[int]
    SEQ_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    ERROR_FIELD_NUMBER: _ClassVar[int]
    live: _refs_pb2.RunRef
    seq: int
    reason: AgentsLeftRequest.Reason
    error: str
    def __init__(self, live: _Optional[_Union[_refs_pb2.RunRef, _Mapping]] = ..., seq: _Optional[int] = ..., reason: _Optional[_Union[AgentsLeftRequest.Reason, str]] = ..., error: _Optional[str] = ...) -> None: ...

class NotesChangedRequest(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class SyncsChangedRequest(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class AgentRunRequest(_message.Message):
    __slots__ = ("agent", "session_id", "run", "channel", "state", "activity", "steps")
    class State(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STATE_UNSPECIFIED: _ClassVar[AgentRunRequest.State]
        STATE_WORKING: _ClassVar[AgentRunRequest.State]
        STATE_ENDED: _ClassVar[AgentRunRequest.State]
    STATE_UNSPECIFIED: AgentRunRequest.State
    STATE_WORKING: AgentRunRequest.State
    STATE_ENDED: AgentRunRequest.State
    AGENT_FIELD_NUMBER: _ClassVar[int]
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    RUN_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    ACTIVITY_FIELD_NUMBER: _ClassVar[int]
    STEPS_FIELD_NUMBER: _ClassVar[int]
    agent: _refs_pb2.MemberRef
    session_id: str
    run: _refs_pb2.RunRef
    channel: _refs_pb2.ChannelRef
    state: AgentRunRequest.State
    activity: str
    steps: int
    def __init__(self, agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., session_id: _Optional[str] = ..., run: _Optional[_Union[_refs_pb2.RunRef, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ..., state: _Optional[_Union[AgentRunRequest.State, str]] = ..., activity: _Optional[str] = ..., steps: _Optional[int] = ...) -> None: ...

class SecretGetRequest(_message.Message):
    __slots__ = ("secret",)
    SECRET_FIELD_NUMBER: _ClassVar[int]
    secret: _refs_pb2.SecretRef
    def __init__(self, secret: _Optional[_Union[_refs_pb2.SecretRef, _Mapping]] = ...) -> None: ...

class SecretGetResponse(_message.Message):
    __slots__ = ("value",)
    VALUE_FIELD_NUMBER: _ClassVar[int]
    value: str
    def __init__(self, value: _Optional[str] = ...) -> None: ...

class SecretListRequest(_message.Message):
    __slots__ = ("prefix",)
    PREFIX_FIELD_NUMBER: _ClassVar[int]
    prefix: str
    def __init__(self, prefix: _Optional[str] = ...) -> None: ...

class SecretListResponse(_message.Message):
    __slots__ = ("names",)
    NAMES_FIELD_NUMBER: _ClassVar[int]
    names: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, names: _Optional[_Iterable[str]] = ...) -> None: ...

class FilesPublishRequest(_message.Message):
    __slots__ = ("body",)
    BODY_FIELD_NUMBER: _ClassVar[int]
    body: _struct_pb2.Struct
    def __init__(self, body: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ...) -> None: ...

class FilesPublishResponse(_message.Message):
    __slots__ = ("file", "version", "post")
    FILE_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    file: _refs_pb2.FileRef
    version: _refs_pb2.FileVersionRef
    post: _refs_pb2.PostRef
    def __init__(self, file: _Optional[_Union[_refs_pb2.FileRef, _Mapping]] = ..., version: _Optional[_Union[_refs_pb2.FileVersionRef, _Mapping]] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ...) -> None: ...

class FilesPutRequest(_message.Message):
    __slots__ = ("path", "text")
    PATH_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    path: str
    text: str
    def __init__(self, path: _Optional[str] = ..., text: _Optional[str] = ...) -> None: ...

class FilesPutResponse(_message.Message):
    __slots__ = ("path", "version")
    PATH_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    path: str
    version: int
    def __init__(self, path: _Optional[str] = ..., version: _Optional[int] = ...) -> None: ...

class FilesListRequest(_message.Message):
    __slots__ = ("prefix",)
    PREFIX_FIELD_NUMBER: _ClassVar[int]
    prefix: str
    def __init__(self, prefix: _Optional[str] = ...) -> None: ...

class FilesListResponse(_message.Message):
    __slots__ = ("files",)
    FILES_FIELD_NUMBER: _ClassVar[int]
    files: _containers.RepeatedCompositeFieldContainer[OwnFile]
    def __init__(self, files: _Optional[_Iterable[_Union[OwnFile, _Mapping]]] = ...) -> None: ...

class OwnFile(_message.Message):
    __slots__ = ("path", "version", "updated_at", "by", "text")
    PATH_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    UPDATED_AT_FIELD_NUMBER: _ClassVar[int]
    BY_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    path: str
    version: int
    updated_at: _timestamp_pb2.Timestamp
    by: _refs_pb2.MachineRef
    text: str
    def __init__(self, path: _Optional[str] = ..., version: _Optional[int] = ..., updated_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., by: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., text: _Optional[str] = ...) -> None: ...

class FilesGetRequest(_message.Message):
    __slots__ = ("path", "version")
    PATH_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    path: str
    version: int
    def __init__(self, path: _Optional[str] = ..., version: _Optional[int] = ...) -> None: ...

class FilesGetResponse(_message.Message):
    __slots__ = ("file",)
    FILE_FIELD_NUMBER: _ClassVar[int]
    file: OwnFile
    def __init__(self, file: _Optional[_Union[OwnFile, _Mapping]] = ...) -> None: ...

class AgentsSessionsRequest(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class AgentsSessionsResponse(_message.Message):
    __slots__ = ("agents",)
    AGENTS_FIELD_NUMBER: _ClassVar[int]
    agents: _containers.RepeatedCompositeFieldContainer[AgentSessionOnMachine]
    def __init__(self, agents: _Optional[_Iterable[_Union[AgentSessionOnMachine, _Mapping]]] = ...) -> None: ...

class AgentSessionOnMachine(_message.Message):
    __slots__ = ("agent", "harness", "session_id", "folder", "channel")
    AGENT_FIELD_NUMBER: _ClassVar[int]
    HARNESS_FIELD_NUMBER: _ClassVar[int]
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    FOLDER_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    agent: _refs_pb2.MemberRef
    harness: str
    session_id: str
    folder: str
    channel: _refs_pb2.ChannelRef
    def __init__(self, agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., harness: _Optional[str] = ..., session_id: _Optional[str] = ..., folder: _Optional[str] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ...) -> None: ...

class BoardPostRequest(_message.Message):
    __slots__ = ("text", "blocks", "tasks", "links", "channel", "in_thread")
    TEXT_FIELD_NUMBER: _ClassVar[int]
    BLOCKS_FIELD_NUMBER: _ClassVar[int]
    TASKS_FIELD_NUMBER: _ClassVar[int]
    LINKS_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    IN_THREAD_FIELD_NUMBER: _ClassVar[int]
    text: str
    blocks: _containers.RepeatedCompositeFieldContainer[_blocks_pb2.Block]
    tasks: _containers.RepeatedCompositeFieldContainer[_refs_pb2.TaskRef]
    links: _containers.RepeatedScalarFieldContainer[str]
    channel: _refs_pb2.ChannelRef
    in_thread: _refs_pb2.PostRef
    def __init__(self, text: _Optional[str] = ..., blocks: _Optional[_Iterable[_Union[_blocks_pb2.Block, _Mapping]]] = ..., tasks: _Optional[_Iterable[_Union[_refs_pb2.TaskRef, _Mapping]]] = ..., links: _Optional[_Iterable[str]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ..., in_thread: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ...) -> None: ...

class BoardPostResponse(_message.Message):
    __slots__ = ("post",)
    POST_FIELD_NUMBER: _ClassVar[int]
    post: _refs_pb2.PostRef
    def __init__(self, post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ...) -> None: ...

class BoardUpdateRequest(_message.Message):
    __slots__ = ("post", "text", "blocks", "links")
    POST_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    BLOCKS_FIELD_NUMBER: _ClassVar[int]
    LINKS_FIELD_NUMBER: _ClassVar[int]
    post: _refs_pb2.PostRef
    text: str
    blocks: _containers.RepeatedCompositeFieldContainer[_blocks_pb2.Block]
    links: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., text: _Optional[str] = ..., blocks: _Optional[_Iterable[_Union[_blocks_pb2.Block, _Mapping]]] = ..., links: _Optional[_Iterable[str]] = ...) -> None: ...

class BoardUpdateResponse(_message.Message):
    __slots__ = ("post",)
    POST_FIELD_NUMBER: _ClassVar[int]
    post: _refs_pb2.PostRef
    def __init__(self, post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ...) -> None: ...

class CoreCallRequest(_message.Message):
    __slots__ = ("method", "path", "query", "body", "gzip")
    METHOD_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    QUERY_FIELD_NUMBER: _ClassVar[int]
    BODY_FIELD_NUMBER: _ClassVar[int]
    GZIP_FIELD_NUMBER: _ClassVar[int]
    method: str
    path: str
    query: _struct_pb2.Struct
    body: _struct_pb2.Value
    gzip: bool
    def __init__(self, method: _Optional[str] = ..., path: _Optional[str] = ..., query: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ..., body: _Optional[_Union[_struct_pb2.Value, _Mapping]] = ..., gzip: _Optional[bool] = ...) -> None: ...

class CoreCallResponse(_message.Message):
    __slots__ = ("status", "body")
    STATUS_FIELD_NUMBER: _ClassVar[int]
    BODY_FIELD_NUMBER: _ClassVar[int]
    status: int
    body: _struct_pb2.Value
    def __init__(self, status: _Optional[int] = ..., body: _Optional[_Union[_struct_pb2.Value, _Mapping]] = ...) -> None: ...
