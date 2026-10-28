import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.protobuf import duration_pb2 as _duration_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import common_pb2 as _common_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from pointman.v1 import signed_pb2 as _signed_pb2
from pointman.v1 import terminals_pb2 as _terminals_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class GetQuestionRequest(_message.Message):
    __slots__ = ("workspace", "question")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    QUESTION_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    question: _refs_pb2.QuestionRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., question: _Optional[_Union[_refs_pb2.QuestionRef, _Mapping]] = ...) -> None: ...

class GetQuestionResponse(_message.Message):
    __slots__ = ("question", "linked")
    QUESTION_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    question: _terminals_pb2.Question
    linked: _common_pb2.Linked
    def __init__(self, question: _Optional[_Union[_terminals_pb2.Question, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class AnswerQuestionRequest(_message.Message):
    __slots__ = ("workspace", "question", "key", "signed")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    QUESTION_FIELD_NUMBER: _ClassVar[int]
    KEY_FIELD_NUMBER: _ClassVar[int]
    SIGNED_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    question: _refs_pb2.QuestionRef
    key: str
    signed: _signed_pb2.Signed
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., question: _Optional[_Union[_refs_pb2.QuestionRef, _Mapping]] = ..., key: _Optional[str] = ..., signed: _Optional[_Union[_signed_pb2.Signed, _Mapping]] = ...) -> None: ...

class AnswerQuestionResponse(_message.Message):
    __slots__ = ("question", "linked")
    QUESTION_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    question: _terminals_pb2.Question
    linked: _common_pb2.Linked
    def __init__(self, question: _Optional[_Union[_terminals_pb2.Question, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class CreateTerminalRequest(_message.Message):
    __slots__ = ("workspace", "machine", "kind", "agent", "folder", "command", "cols", "rows", "sealed_key", "open_id", "signed", "driver", "driver_until", "driver_mode", "pane_ref")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    AGENT_FIELD_NUMBER: _ClassVar[int]
    FOLDER_FIELD_NUMBER: _ClassVar[int]
    COMMAND_FIELD_NUMBER: _ClassVar[int]
    COLS_FIELD_NUMBER: _ClassVar[int]
    ROWS_FIELD_NUMBER: _ClassVar[int]
    SEALED_KEY_FIELD_NUMBER: _ClassVar[int]
    OPEN_ID_FIELD_NUMBER: _ClassVar[int]
    SIGNED_FIELD_NUMBER: _ClassVar[int]
    DRIVER_FIELD_NUMBER: _ClassVar[int]
    DRIVER_UNTIL_FIELD_NUMBER: _ClassVar[int]
    DRIVER_MODE_FIELD_NUMBER: _ClassVar[int]
    PANE_REF_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    machine: _refs_pb2.MachineRef
    kind: _terminals_pb2.Terminal.Kind
    agent: _refs_pb2.MemberRef
    folder: str
    command: str
    cols: int
    rows: int
    sealed_key: str
    open_id: str
    signed: _signed_pb2.Signed
    driver: _refs_pb2.MemberRef
    driver_until: _timestamp_pb2.Timestamp
    driver_mode: _terminals_pb2.Terminal.DriverMode
    pane_ref: str
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., kind: _Optional[_Union[_terminals_pb2.Terminal.Kind, str]] = ..., agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., folder: _Optional[str] = ..., command: _Optional[str] = ..., cols: _Optional[int] = ..., rows: _Optional[int] = ..., sealed_key: _Optional[str] = ..., open_id: _Optional[str] = ..., signed: _Optional[_Union[_signed_pb2.Signed, _Mapping]] = ..., driver: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., driver_until: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., driver_mode: _Optional[_Union[_terminals_pb2.Terminal.DriverMode, str]] = ..., pane_ref: _Optional[str] = ...) -> None: ...

class CreateTerminalResponse(_message.Message):
    __slots__ = ("terminal", "linked")
    TERMINAL_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    terminal: _terminals_pb2.Terminal
    linked: _common_pb2.Linked
    def __init__(self, terminal: _Optional[_Union[_terminals_pb2.Terminal, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class ListTerminalsRequest(_message.Message):
    __slots__ = ("workspace", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListTerminalsResponse(_message.Message):
    __slots__ = ("terminals", "linked", "page")
    TERMINALS_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    terminals: _containers.RepeatedCompositeFieldContainer[_terminals_pb2.Terminal]
    linked: _common_pb2.Linked
    page: _common_pb2.PageInfo
    def __init__(self, terminals: _Optional[_Iterable[_Union[_terminals_pb2.Terminal, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class DeleteTerminalRequest(_message.Message):
    __slots__ = ("workspace", "terminal")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    TERMINAL_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    terminal: _refs_pb2.TerminalRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., terminal: _Optional[_Union[_refs_pb2.TerminalRef, _Mapping]] = ...) -> None: ...

class DeleteTerminalResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class SendTerminalRequest(_message.Message):
    __slots__ = ("workspace", "address", "text", "keys")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    ADDRESS_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    KEYS_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    address: str
    text: str
    keys: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., address: _Optional[str] = ..., text: _Optional[str] = ..., keys: _Optional[_Iterable[str]] = ...) -> None: ...

class SendTerminalResponse(_message.Message):
    __slots__ = ("screen",)
    SCREEN_FIELD_NUMBER: _ClassVar[int]
    screen: str
    def __init__(self, screen: _Optional[str] = ...) -> None: ...

class ReadTerminalRequest(_message.Message):
    __slots__ = ("workspace", "address", "lines")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    ADDRESS_FIELD_NUMBER: _ClassVar[int]
    LINES_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    address: str
    lines: int
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., address: _Optional[str] = ..., lines: _Optional[int] = ...) -> None: ...

class ReadTerminalResponse(_message.Message):
    __slots__ = ("screen",)
    SCREEN_FIELD_NUMBER: _ClassVar[int]
    screen: str
    def __init__(self, screen: _Optional[str] = ...) -> None: ...

class WaitTerminalRequest(_message.Message):
    __slots__ = ("workspace", "address", "pattern", "timeout")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    ADDRESS_FIELD_NUMBER: _ClassVar[int]
    PATTERN_FIELD_NUMBER: _ClassVar[int]
    TIMEOUT_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    address: str
    pattern: str
    timeout: _duration_pb2.Duration
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., address: _Optional[str] = ..., pattern: _Optional[str] = ..., timeout: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ...) -> None: ...

class WaitTerminalResponse(_message.Message):
    __slots__ = ("seen", "screen")
    SEEN_FIELD_NUMBER: _ClassVar[int]
    SCREEN_FIELD_NUMBER: _ClassVar[int]
    seen: bool
    screen: str
    def __init__(self, seen: _Optional[bool] = ..., screen: _Optional[str] = ...) -> None: ...
