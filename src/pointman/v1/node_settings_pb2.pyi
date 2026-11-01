from buf.validate import validate_pb2 as _validate_pb2
from pointman.v1 import options_pb2 as _options_pb2
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from typing import ClassVar as _ClassVar, Optional as _Optional

DESCRIPTOR: _descriptor.FileDescriptor

class NodeSettings(_message.Message):
    __slots__ = ("keep_awake", "disk_warn_gb", "disk_fail_gb")
    KEEP_AWAKE_FIELD_NUMBER: _ClassVar[int]
    DISK_WARN_GB_FIELD_NUMBER: _ClassVar[int]
    DISK_FAIL_GB_FIELD_NUMBER: _ClassVar[int]
    keep_awake: bool
    disk_warn_gb: float
    disk_fail_gb: float
    def __init__(self, keep_awake: _Optional[bool] = ..., disk_warn_gb: _Optional[float] = ..., disk_fail_gb: _Optional[float] = ...) -> None: ...
