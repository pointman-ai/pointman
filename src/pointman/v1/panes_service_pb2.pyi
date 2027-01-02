from buf.validate import validate_pb2 as _validate_pb2
from google.protobuf import struct_pb2 as _struct_pb2
from pointman.v1 import common_pb2 as _common_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import panes_pb2 as _panes_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from pointman.v1 import signed_pb2 as _signed_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class PaneList(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    PANE_LIST_UNSPECIFIED: _ClassVar[PaneList]
    PANE_LIST_INBOX: _ClassVar[PaneList]
    PANE_LIST_NEEDS_YOU: _ClassVar[PaneList]
    PANE_LIST_MACHINES: _ClassVar[PaneList]
    PANE_LIST_USAGE: _ClassVar[PaneList]
    PANE_LIST_PINNED: _ClassVar[PaneList]
    PANE_LIST_WORKFLOWS: _ClassVar[PaneList]
    PANE_LIST_TRACES: _ClassVar[PaneList]
    PANE_LIST_TODOS: _ClassVar[PaneList]
PANE_LIST_UNSPECIFIED: PaneList
PANE_LIST_INBOX: PaneList
PANE_LIST_NEEDS_YOU: PaneList
PANE_LIST_MACHINES: PaneList
PANE_LIST_USAGE: PaneList
PANE_LIST_PINNED: PaneList
PANE_LIST_WORKFLOWS: PaneList
PANE_LIST_TRACES: PaneList
PANE_LIST_TODOS: PaneList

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

class OpenPaneRequest(_message.Message):
    __slots__ = ("workspace", "extension", "open", "target", "machine", "terminal_of", "project", "list", "page", "shell", "device", "at", "split", "new_tab", "channel", "trace")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    EXTENSION_FIELD_NUMBER: _ClassVar[int]
    OPEN_FIELD_NUMBER: _ClassVar[int]
    TARGET_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    TERMINAL_OF_FIELD_NUMBER: _ClassVar[int]
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    LIST_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    SHELL_FIELD_NUMBER: _ClassVar[int]
    DEVICE_FIELD_NUMBER: _ClassVar[int]
    AT_FIELD_NUMBER: _ClassVar[int]
    SPLIT_FIELD_NUMBER: _ClassVar[int]
    NEW_TAB_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    TRACE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    extension: _refs_pb2.ExtensionRef
    open: str
    target: _struct_pb2.Struct
    machine: _refs_pb2.MachineRef
    terminal_of: _refs_pb2.MemberRef
    project: _refs_pb2.ProjectRef
    list: PaneList
    page: str
    shell: ShellPane
    device: _refs_pb2.DeviceRef
    at: str
    split: _panes_pb2.PaneLayout.Split.Axis
    new_tab: str
    channel: _refs_pb2.ChannelRef
    trace: _refs_pb2.ChannelRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., extension: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., open: _Optional[str] = ..., target: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., terminal_of: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., project: _Optional[_Union[_refs_pb2.ProjectRef, _Mapping]] = ..., list: _Optional[_Union[PaneList, str]] = ..., page: _Optional[str] = ..., shell: _Optional[_Union[ShellPane, _Mapping]] = ..., device: _Optional[_Union[_refs_pb2.DeviceRef, _Mapping]] = ..., at: _Optional[str] = ..., split: _Optional[_Union[_panes_pb2.PaneLayout.Split.Axis, str]] = ..., new_tab: _Optional[str] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ..., trace: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ...) -> None: ...

class ShellPane(_message.Message):
    __slots__ = ("folder", "command")
    FOLDER_FIELD_NUMBER: _ClassVar[int]
    COMMAND_FIELD_NUMBER: _ClassVar[int]
    folder: str
    command: str
    def __init__(self, folder: _Optional[str] = ..., command: _Optional[str] = ...) -> None: ...

class OpenPaneResponse(_message.Message):
    __slots__ = ("address", "version", "person", "device", "open_now", "linked", "already_open")
    ADDRESS_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    PERSON_FIELD_NUMBER: _ClassVar[int]
    DEVICE_FIELD_NUMBER: _ClassVar[int]
    OPEN_NOW_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    ALREADY_OPEN_FIELD_NUMBER: _ClassVar[int]
    address: str
    version: int
    person: _refs_pb2.MemberRef
    device: _refs_pb2.DeviceRef
    open_now: bool
    linked: _common_pb2.Linked
    already_open: bool
    def __init__(self, address: _Optional[str] = ..., version: _Optional[int] = ..., person: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., device: _Optional[_Union[_refs_pb2.DeviceRef, _Mapping]] = ..., open_now: _Optional[bool] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., already_open: _Optional[bool] = ...) -> None: ...

class MovePaneRequest(_message.Message):
    __slots__ = ("workspace", "address", "to", "split")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    ADDRESS_FIELD_NUMBER: _ClassVar[int]
    TO_FIELD_NUMBER: _ClassVar[int]
    SPLIT_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    address: str
    to: str
    split: _panes_pb2.PaneLayout.Split.Axis
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., address: _Optional[str] = ..., to: _Optional[str] = ..., split: _Optional[_Union[_panes_pb2.PaneLayout.Split.Axis, str]] = ...) -> None: ...

class MovePaneResponse(_message.Message):
    __slots__ = ("version", "person", "linked")
    VERSION_FIELD_NUMBER: _ClassVar[int]
    PERSON_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    version: int
    person: _refs_pb2.MemberRef
    linked: _common_pb2.Linked
    def __init__(self, version: _Optional[int] = ..., person: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class ClosePaneRequest(_message.Message):
    __slots__ = ("workspace", "address")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    ADDRESS_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    address: str
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., address: _Optional[str] = ...) -> None: ...

class ClosePaneResponse(_message.Message):
    __slots__ = ("version", "person", "linked")
    VERSION_FIELD_NUMBER: _ClassVar[int]
    PERSON_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    version: int
    person: _refs_pb2.MemberRef
    linked: _common_pb2.Linked
    def __init__(self, version: _Optional[int] = ..., person: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class SetPaneRequest(_message.Message):
    __slots__ = ("workspace", "address", "state")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    ADDRESS_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    address: str
    state: _struct_pb2.Struct
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., address: _Optional[str] = ..., state: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ...) -> None: ...

class SetPaneResponse(_message.Message):
    __slots__ = ("state", "version", "person", "device", "open_now", "linked")
    STATE_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    PERSON_FIELD_NUMBER: _ClassVar[int]
    DEVICE_FIELD_NUMBER: _ClassVar[int]
    OPEN_NOW_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    state: _struct_pb2.Struct
    version: int
    person: _refs_pb2.MemberRef
    device: _refs_pb2.DeviceRef
    open_now: bool
    linked: _common_pb2.Linked
    def __init__(self, state: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ..., version: _Optional[int] = ..., person: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., device: _Optional[_Union[_refs_pb2.DeviceRef, _Mapping]] = ..., open_now: _Optional[bool] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class ReadPaneLayoutRequest(_message.Message):
    __slots__ = ("workspace",)
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ...) -> None: ...

class ReadPaneLayoutResponse(_message.Message):
    __slots__ = ("person", "screens", "version", "panes", "open_now", "linked")
    class Screen(_message.Message):
        __slots__ = ("device", "open_now", "shares", "same_as", "version", "panes")
        DEVICE_FIELD_NUMBER: _ClassVar[int]
        OPEN_NOW_FIELD_NUMBER: _ClassVar[int]
        SHARES_FIELD_NUMBER: _ClassVar[int]
        SAME_AS_FIELD_NUMBER: _ClassVar[int]
        VERSION_FIELD_NUMBER: _ClassVar[int]
        PANES_FIELD_NUMBER: _ClassVar[int]
        device: _refs_pb2.DeviceRef
        open_now: bool
        shares: bool
        same_as: _refs_pb2.DeviceRef
        version: int
        panes: _containers.RepeatedCompositeFieldContainer[PlacedPane]
        def __init__(self, device: _Optional[_Union[_refs_pb2.DeviceRef, _Mapping]] = ..., open_now: _Optional[bool] = ..., shares: _Optional[bool] = ..., same_as: _Optional[_Union[_refs_pb2.DeviceRef, _Mapping]] = ..., version: _Optional[int] = ..., panes: _Optional[_Iterable[_Union[PlacedPane, _Mapping]]] = ...) -> None: ...
    PERSON_FIELD_NUMBER: _ClassVar[int]
    SCREENS_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    PANES_FIELD_NUMBER: _ClassVar[int]
    OPEN_NOW_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    person: _refs_pb2.MemberRef
    screens: _containers.RepeatedCompositeFieldContainer[ReadPaneLayoutResponse.Screen]
    version: int
    panes: _containers.RepeatedCompositeFieldContainer[PlacedPane]
    open_now: bool
    linked: _common_pb2.Linked
    def __init__(self, person: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., screens: _Optional[_Iterable[_Union[ReadPaneLayoutResponse.Screen, _Mapping]]] = ..., version: _Optional[int] = ..., panes: _Optional[_Iterable[_Union[PlacedPane, _Mapping]]] = ..., open_now: _Optional[bool] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class PlacedPane(_message.Message):
    __slots__ = ("address", "tab", "front", "pane", "state", "opened_by", "shell")
    class Shell(_message.Message):
        __slots__ = ("open", "driver", "mode")
        OPEN_FIELD_NUMBER: _ClassVar[int]
        DRIVER_FIELD_NUMBER: _ClassVar[int]
        MODE_FIELD_NUMBER: _ClassVar[int]
        open: bool
        driver: _refs_pb2.MemberRef
        mode: str
        def __init__(self, open: _Optional[bool] = ..., driver: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., mode: _Optional[str] = ...) -> None: ...
    ADDRESS_FIELD_NUMBER: _ClassVar[int]
    TAB_FIELD_NUMBER: _ClassVar[int]
    FRONT_FIELD_NUMBER: _ClassVar[int]
    PANE_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    OPENED_BY_FIELD_NUMBER: _ClassVar[int]
    SHELL_FIELD_NUMBER: _ClassVar[int]
    address: str
    tab: str
    front: bool
    pane: _struct_pb2.Struct
    state: _struct_pb2.Struct
    opened_by: _refs_pb2.MemberRef
    shell: PlacedPane.Shell
    def __init__(self, address: _Optional[str] = ..., tab: _Optional[str] = ..., front: _Optional[bool] = ..., pane: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ..., state: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ..., opened_by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., shell: _Optional[_Union[PlacedPane.Shell, _Mapping]] = ...) -> None: ...
