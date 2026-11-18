from google.protobuf import descriptor_pb2 as _descriptor_pb2
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class TextKind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    TEXT_KIND_UNSPECIFIED: _ClassVar[TextKind]
    TEXT_KIND_MARKDOWN: _ClassVar[TextKind]
    TEXT_KIND_TITLE: _ClassVar[TextKind]

class BlockPlace(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    BLOCK_PLACE_UNSPECIFIED: _ClassVar[BlockPlace]
    BLOCK_PLACE_PANEL_ONLY: _ClassVar[BlockPlace]

class Caller(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    CALLER_UNSPECIFIED: _ClassVar[Caller]
    CALLER_PERSON: _ClassVar[Caller]
    CALLER_AGENT: _ClassVar[Caller]
    CALLER_NODE: _ClassVar[Caller]
    CALLER_ANYONE: _ClassVar[Caller]

class V1Form(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    V1_FORM_UNSPECIFIED: _ClassVar[V1Form]
    V1_FORM_NUMBER: _ClassVar[V1Form]
    V1_FORM_UNIX_SECONDS: _ClassVar[V1Form]
    V1_FORM_MILLISECONDS: _ClassVar[V1Form]

class SettingKind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    SETTING_KIND_UNSPECIFIED: _ClassVar[SettingKind]
    SETTING_KIND_HANDLES: _ClassVar[SettingKind]
    SETTING_KIND_THEME: _ClassVar[SettingKind]
    SETTING_KIND_SECTIONS: _ClassVar[SettingKind]
TEXT_KIND_UNSPECIFIED: TextKind
TEXT_KIND_MARKDOWN: TextKind
TEXT_KIND_TITLE: TextKind
BLOCK_PLACE_UNSPECIFIED: BlockPlace
BLOCK_PLACE_PANEL_ONLY: BlockPlace
CALLER_UNSPECIFIED: Caller
CALLER_PERSON: Caller
CALLER_AGENT: Caller
CALLER_NODE: Caller
CALLER_ANYONE: Caller
V1_FORM_UNSPECIFIED: V1Form
V1_FORM_NUMBER: V1Form
V1_FORM_UNIX_SECONDS: V1Form
V1_FORM_MILLISECONDS: V1Form
SETTING_KIND_UNSPECIFIED: SettingKind
SETTING_KIND_HANDLES: SettingKind
SETTING_KIND_THEME: SettingKind
SETTING_KIND_SECTIONS: SettingKind
TEXT_FIELD_NUMBER: _ClassVar[int]
text: _descriptor.FieldDescriptor
V1_FORM_FIELD_NUMBER: _ClassVar[int]
v1_form: _descriptor.FieldDescriptor
SET_BY_FIELD_NUMBER: _ClassVar[int]
set_by: _descriptor.FieldDescriptor
SETTING_FIELD_NUMBER: _ClassVar[int]
setting: _descriptor.FieldDescriptor
V1_KEY_FIELD_NUMBER: _ClassVar[int]
v1_key: _descriptor.FieldDescriptor
MEDIA_FIELD_NUMBER: _ClassVar[int]
media: _descriptor.FieldDescriptor
BOARD_FILE_FIELD_NUMBER: _ClassVar[int]
board_file: _descriptor.FieldDescriptor
PLACE_FIELD_NUMBER: _ClassVar[int]
place: _descriptor.FieldDescriptor
STRICT_FIELD_NUMBER: _ClassVar[int]
strict: _descriptor.FieldDescriptor
ID_PREFIX_FIELD_NUMBER: _ClassVar[int]
id_prefix: _descriptor.FieldDescriptor
CALLERS_FIELD_NUMBER: _ClassVar[int]
callers: _descriptor.FieldDescriptor
ALWAYS_LOAD_FIELD_NUMBER: _ClassVar[int]
always_load: _descriptor.FieldDescriptor
FROM_MACHINE_FIELD_NUMBER: _ClassVar[int]
from_machine: _descriptor.FieldDescriptor

class SettingOptions(_message.Message):
    __slots__ = ("default", "kind")
    DEFAULT_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    default: str
    kind: SettingKind
    def __init__(self, default: _Optional[str] = ..., kind: _Optional[_Union[SettingKind, str]] = ...) -> None: ...
