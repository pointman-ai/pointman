from buf.validate import validate_pb2 as _validate_pb2
from google.protobuf import struct_pb2 as _struct_pb2
from pointman.v1 import common_pb2 as _common_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import panes_pb2 as _panes_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from pointman.v1 import signed_pb2 as _signed_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class CreatePaneRequest(_message.Message):
    __slots__ = ("workspace", "extension", "open", "target", "machine", "context", "sealed_key", "open_id", "signed", "call")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    EXTENSION_FIELD_NUMBER: _ClassVar[int]
    OPEN_FIELD_NUMBER: _ClassVar[int]
    TARGET_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    CONTEXT_FIELD_NUMBER: _ClassVar[int]
    SEALED_KEY_FIELD_NUMBER: _ClassVar[int]
    OPEN_ID_FIELD_NUMBER: _ClassVar[int]
    SIGNED_FIELD_NUMBER: _ClassVar[int]
    CALL_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    extension: _refs_pb2.ExtensionRef
    open: str
    target: _struct_pb2.Struct
    machine: _refs_pb2.MachineRef
    context: _panes_pb2.PaneContext
    sealed_key: str
    open_id: str
    signed: _signed_pb2.Signed
    call: _refs_pb2.CallRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., extension: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., open: _Optional[str] = ..., target: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., context: _Optional[_Union[_panes_pb2.PaneContext, _Mapping]] = ..., sealed_key: _Optional[str] = ..., open_id: _Optional[str] = ..., signed: _Optional[_Union[_signed_pb2.Signed, _Mapping]] = ..., call: _Optional[_Union[_refs_pb2.CallRef, _Mapping]] = ...) -> None: ...

class CreatePaneResponse(_message.Message):
    __slots__ = ("pane", "linked")
    PANE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    pane: _panes_pb2.Pane
    linked: _common_pb2.Linked
    def __init__(self, pane: _Optional[_Union[_panes_pb2.Pane, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class ListPanesRequest(_message.Message):
    __slots__ = ("workspace", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListPanesResponse(_message.Message):
    __slots__ = ("panes", "linked", "page")
    PANES_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    panes: _containers.RepeatedCompositeFieldContainer[_panes_pb2.Pane]
    linked: _common_pb2.Linked
    page: _common_pb2.PageInfo
    def __init__(self, panes: _Optional[_Iterable[_Union[_panes_pb2.Pane, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class GetPaneRequest(_message.Message):
    __slots__ = ("workspace", "pane")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PANE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    pane: _refs_pb2.PaneRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., pane: _Optional[_Union[_refs_pb2.PaneRef, _Mapping]] = ...) -> None: ...

class GetPaneResponse(_message.Message):
    __slots__ = ("pane", "linked")
    PANE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    pane: _panes_pb2.Pane
    linked: _common_pb2.Linked
    def __init__(self, pane: _Optional[_Union[_panes_pb2.Pane, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class DeletePaneRequest(_message.Message):
    __slots__ = ("workspace", "pane")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PANE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    pane: _refs_pb2.PaneRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., pane: _Optional[_Union[_refs_pb2.PaneRef, _Mapping]] = ...) -> None: ...

class DeletePaneResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class ControlPaneRequest(_message.Message):
    __slots__ = ("workspace", "pane", "signed")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PANE_FIELD_NUMBER: _ClassVar[int]
    SIGNED_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    pane: _refs_pb2.PaneRef
    signed: _signed_pb2.Signed
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., pane: _Optional[_Union[_refs_pb2.PaneRef, _Mapping]] = ..., signed: _Optional[_Union[_signed_pb2.Signed, _Mapping]] = ...) -> None: ...

class ControlPaneResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class GetPaneLayoutRequest(_message.Message):
    __slots__ = ("workspace",)
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ...) -> None: ...

class GetPaneLayoutResponse(_message.Message):
    __slots__ = ("layout", "linked")
    LAYOUT_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    layout: _panes_pb2.PaneLayout
    linked: _common_pb2.Linked
    def __init__(self, layout: _Optional[_Union[_panes_pb2.PaneLayout, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class UpdatePaneLayoutRequest(_message.Message):
    __slots__ = ("workspace", "version", "windows")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    WINDOWS_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    version: int
    windows: _containers.RepeatedCompositeFieldContainer[_panes_pb2.PaneLayout.Window]
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., version: _Optional[int] = ..., windows: _Optional[_Iterable[_Union[_panes_pb2.PaneLayout.Window, _Mapping]]] = ...) -> None: ...

class UpdatePaneLayoutResponse(_message.Message):
    __slots__ = ("layout", "linked")
    LAYOUT_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    layout: _panes_pb2.PaneLayout
    linked: _common_pb2.Linked
    def __init__(self, layout: _Optional[_Union[_panes_pb2.PaneLayout, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...
