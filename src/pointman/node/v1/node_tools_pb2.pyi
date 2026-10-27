from buf.validate import validate_pb2 as _validate_pb2
from google.api import field_behavior_pb2 as _field_behavior_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class LookRequest(_message.Message):
    __slots__ = ("share", "region")
    SHARE_FIELD_NUMBER: _ClassVar[int]
    REGION_FIELD_NUMBER: _ClassVar[int]
    share: _refs_pb2.CallShareRef
    region: LookRegion
    def __init__(self, share: _Optional[_Union[_refs_pb2.CallShareRef, _Mapping]] = ..., region: _Optional[_Union[LookRegion, _Mapping]] = ...) -> None: ...

class LookRegion(_message.Message):
    __slots__ = ("x", "y", "w", "h")
    X_FIELD_NUMBER: _ClassVar[int]
    Y_FIELD_NUMBER: _ClassVar[int]
    W_FIELD_NUMBER: _ClassVar[int]
    H_FIELD_NUMBER: _ClassVar[int]
    x: float
    y: float
    w: float
    h: float
    def __init__(self, x: _Optional[float] = ..., y: _Optional[float] = ..., w: _Optional[float] = ..., h: _Optional[float] = ...) -> None: ...

class LookResponse(_message.Message):
    __slots__ = ("shown",)
    SHOWN_FIELD_NUMBER: _ClassVar[int]
    shown: _containers.RepeatedCompositeFieldContainer[LookShown]
    def __init__(self, shown: _Optional[_Iterable[_Union[LookShown, _Mapping]]] = ...) -> None: ...

class LookShown(_message.Message):
    __slots__ = ("caption", "jpeg")
    CAPTION_FIELD_NUMBER: _ClassVar[int]
    JPEG_FIELD_NUMBER: _ClassVar[int]
    caption: str
    jpeg: bytes
    def __init__(self, caption: _Optional[str] = ..., jpeg: _Optional[bytes] = ...) -> None: ...
