import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import common_pb2 as _common_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from pointman.v1 import themes_pb2 as _themes_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class ListThemesRequest(_message.Message):
    __slots__ = ("page",)
    PAGE_FIELD_NUMBER: _ClassVar[int]
    page: _common_pb2.PageRequest
    def __init__(self, page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListThemesResponse(_message.Message):
    __slots__ = ("themes", "version", "updated_at", "updated_by", "linked", "page")
    THEMES_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    UPDATED_AT_FIELD_NUMBER: _ClassVar[int]
    UPDATED_BY_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    themes: _containers.RepeatedCompositeFieldContainer[_themes_pb2.Theme]
    version: int
    updated_at: _timestamp_pb2.Timestamp
    updated_by: _refs_pb2.MemberRef
    linked: _common_pb2.Linked
    page: _common_pb2.PageInfo
    def __init__(self, themes: _Optional[_Iterable[_Union[_themes_pb2.Theme, _Mapping]]] = ..., version: _Optional[int] = ..., updated_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., updated_by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class UpdateThemeRequest(_message.Message):
    __slots__ = ("theme", "version", "toml")
    THEME_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    TOML_FIELD_NUMBER: _ClassVar[int]
    theme: _refs_pb2.ThemeRef
    version: int
    toml: str
    def __init__(self, theme: _Optional[_Union[_refs_pb2.ThemeRef, _Mapping]] = ..., version: _Optional[int] = ..., toml: _Optional[str] = ...) -> None: ...

class UpdateThemeResponse(_message.Message):
    __slots__ = ("theme", "version", "linked")
    THEME_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    theme: _themes_pb2.Theme
    version: int
    linked: _common_pb2.Linked
    def __init__(self, theme: _Optional[_Union[_themes_pb2.Theme, _Mapping]] = ..., version: _Optional[int] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class DeleteThemeRequest(_message.Message):
    __slots__ = ("theme", "version")
    THEME_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    theme: _refs_pb2.ThemeRef
    version: int
    def __init__(self, theme: _Optional[_Union[_refs_pb2.ThemeRef, _Mapping]] = ..., version: _Optional[int] = ...) -> None: ...

class DeleteThemeResponse(_message.Message):
    __slots__ = ("version",)
    VERSION_FIELD_NUMBER: _ClassVar[int]
    version: int
    def __init__(self, version: _Optional[int] = ...) -> None: ...
