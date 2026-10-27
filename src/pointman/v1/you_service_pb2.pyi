from buf.validate import validate_pb2 as _validate_pb2
from google.protobuf import field_mask_pb2 as _field_mask_pb2
from pointman.v1 import common_pb2 as _common_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import people_pb2 as _people_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from pointman.v1 import signed_pb2 as _signed_pb2
from pointman.v1 import you_pb2 as _you_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class GetMeRequest(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class GetMeResponse(_message.Message):
    __slots__ = ("me",)
    ME_FIELD_NUMBER: _ClassVar[int]
    me: _you_pb2.Me
    def __init__(self, me: _Optional[_Union[_you_pb2.Me, _Mapping]] = ...) -> None: ...

class UpdateMeRequest(_message.Message):
    __slots__ = ("changes", "update_mask")
    CHANGES_FIELD_NUMBER: _ClassVar[int]
    UPDATE_MASK_FIELD_NUMBER: _ClassVar[int]
    changes: _you_pb2.Me
    update_mask: _field_mask_pb2.FieldMask
    def __init__(self, changes: _Optional[_Union[_you_pb2.Me, _Mapping]] = ..., update_mask: _Optional[_Union[_field_mask_pb2.FieldMask, _Mapping]] = ...) -> None: ...

class UpdateMeResponse(_message.Message):
    __slots__ = ("me",)
    ME_FIELD_NUMBER: _ClassVar[int]
    me: _you_pb2.Me
    def __init__(self, me: _Optional[_Union[_you_pb2.Me, _Mapping]] = ...) -> None: ...

class UpdateAvatarRequest(_message.Message):
    __slots__ = ("changes",)
    CHANGES_FIELD_NUMBER: _ClassVar[int]
    changes: _you_pb2.Avatar
    def __init__(self, changes: _Optional[_Union[_you_pb2.Avatar, _Mapping]] = ...) -> None: ...

class UpdateAvatarResponse(_message.Message):
    __slots__ = ("avatar",)
    AVATAR_FIELD_NUMBER: _ClassVar[int]
    avatar: _you_pb2.Avatar
    def __init__(self, avatar: _Optional[_Union[_you_pb2.Avatar, _Mapping]] = ...) -> None: ...

class DeleteAvatarRequest(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class DeleteAvatarResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class GenerateAvatarRequest(_message.Message):
    __slots__ = ("description",)
    DESCRIPTION_FIELD_NUMBER: _ClassVar[int]
    description: str
    def __init__(self, description: _Optional[str] = ...) -> None: ...

class GenerateAvatarResponse(_message.Message):
    __slots__ = ("avatar",)
    AVATAR_FIELD_NUMBER: _ClassVar[int]
    avatar: _you_pb2.Avatar
    def __init__(self, avatar: _Optional[_Union[_you_pb2.Avatar, _Mapping]] = ...) -> None: ...

class GetMyProgressRequest(_message.Message):
    __slots__ = ("utc_offset_minutes",)
    UTC_OFFSET_MINUTES_FIELD_NUMBER: _ClassVar[int]
    utc_offset_minutes: int
    def __init__(self, utc_offset_minutes: _Optional[int] = ...) -> None: ...

class GetMyProgressResponse(_message.Message):
    __slots__ = ("my_progress",)
    MY_PROGRESS_FIELD_NUMBER: _ClassVar[int]
    my_progress: _you_pb2.MyProgress
    def __init__(self, my_progress: _Optional[_Union[_you_pb2.MyProgress, _Mapping]] = ...) -> None: ...

class CreatePushTokenRequest(_message.Message):
    __slots__ = ("push_token",)
    PUSH_TOKEN_FIELD_NUMBER: _ClassVar[int]
    push_token: _you_pb2.PushToken
    def __init__(self, push_token: _Optional[_Union[_you_pb2.PushToken, _Mapping]] = ...) -> None: ...

class CreatePushTokenResponse(_message.Message):
    __slots__ = ("push_token", "enabled")
    PUSH_TOKEN_FIELD_NUMBER: _ClassVar[int]
    ENABLED_FIELD_NUMBER: _ClassVar[int]
    push_token: _you_pb2.PushToken
    enabled: bool
    def __init__(self, push_token: _Optional[_Union[_you_pb2.PushToken, _Mapping]] = ..., enabled: _Optional[bool] = ...) -> None: ...

class CreatePairingRequest(_message.Message):
    __slots__ = ("pairing",)
    PAIRING_FIELD_NUMBER: _ClassVar[int]
    pairing: _you_pb2.Pairing
    def __init__(self, pairing: _Optional[_Union[_you_pb2.Pairing, _Mapping]] = ...) -> None: ...

class CreatePairingResponse(_message.Message):
    __slots__ = ("pairing",)
    PAIRING_FIELD_NUMBER: _ClassVar[int]
    pairing: _you_pb2.Pairing
    def __init__(self, pairing: _Optional[_Union[_you_pb2.Pairing, _Mapping]] = ...) -> None: ...

class CreateAppRequest(_message.Message):
    __slots__ = ("app", "pairing_code", "grant", "device_kind")
    APP_FIELD_NUMBER: _ClassVar[int]
    PAIRING_CODE_FIELD_NUMBER: _ClassVar[int]
    GRANT_FIELD_NUMBER: _ClassVar[int]
    DEVICE_KIND_FIELD_NUMBER: _ClassVar[int]
    app: _you_pb2.App
    pairing_code: str
    grant: str
    device_kind: _people_pb2.Device.Kind
    def __init__(self, app: _Optional[_Union[_you_pb2.App, _Mapping]] = ..., pairing_code: _Optional[str] = ..., grant: _Optional[str] = ..., device_kind: _Optional[_Union[_people_pb2.Device.Kind, str]] = ...) -> None: ...

class CreateAppResponse(_message.Message):
    __slots__ = ("app", "token", "member", "workspace")
    APP_FIELD_NUMBER: _ClassVar[int]
    TOKEN_FIELD_NUMBER: _ClassVar[int]
    MEMBER_FIELD_NUMBER: _ClassVar[int]
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    app: _you_pb2.App
    token: str
    member: _people_pb2.MemberSummary
    workspace: _refs_pb2.WorkspaceRef
    def __init__(self, app: _Optional[_Union[_you_pb2.App, _Mapping]] = ..., token: _Optional[str] = ..., member: _Optional[_Union[_people_pb2.MemberSummary, _Mapping]] = ..., workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ...) -> None: ...

class ListAppsRequest(_message.Message):
    __slots__ = ("page",)
    PAGE_FIELD_NUMBER: _ClassVar[int]
    page: _common_pb2.PageRequest
    def __init__(self, page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListAppsResponse(_message.Message):
    __slots__ = ("apps", "page")
    APPS_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    apps: _containers.RepeatedCompositeFieldContainer[_you_pb2.App]
    page: _common_pb2.PageInfo
    def __init__(self, apps: _Optional[_Iterable[_Union[_you_pb2.App, _Mapping]]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class DeleteAppRequest(_message.Message):
    __slots__ = ("app",)
    APP_FIELD_NUMBER: _ClassVar[int]
    app: _refs_pb2.AppRef
    def __init__(self, app: _Optional[_Union[_refs_pb2.AppRef, _Mapping]] = ...) -> None: ...

class DeleteAppResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class ListDevicesRequest(_message.Message):
    __slots__ = ("page",)
    PAGE_FIELD_NUMBER: _ClassVar[int]
    page: _common_pb2.PageRequest
    def __init__(self, page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListDevicesResponse(_message.Message):
    __slots__ = ("devices", "page")
    DEVICES_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    devices: _containers.RepeatedCompositeFieldContainer[_people_pb2.Device]
    page: _common_pb2.PageInfo
    def __init__(self, devices: _Optional[_Iterable[_Union[_people_pb2.Device, _Mapping]]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class CreateDeviceRequest(_message.Message):
    __slots__ = ("device",)
    DEVICE_FIELD_NUMBER: _ClassVar[int]
    device: _people_pb2.Device
    def __init__(self, device: _Optional[_Union[_people_pb2.Device, _Mapping]] = ...) -> None: ...

class CreateDeviceResponse(_message.Message):
    __slots__ = ("device", "existed")
    DEVICE_FIELD_NUMBER: _ClassVar[int]
    EXISTED_FIELD_NUMBER: _ClassVar[int]
    device: _people_pb2.Device
    existed: bool
    def __init__(self, device: _Optional[_Union[_people_pb2.Device, _Mapping]] = ..., existed: _Optional[bool] = ...) -> None: ...

class UpdateDeviceRequest(_message.Message):
    __slots__ = ("device", "changes", "update_mask")
    DEVICE_FIELD_NUMBER: _ClassVar[int]
    CHANGES_FIELD_NUMBER: _ClassVar[int]
    UPDATE_MASK_FIELD_NUMBER: _ClassVar[int]
    device: _refs_pb2.DeviceRef
    changes: _people_pb2.Device
    update_mask: _field_mask_pb2.FieldMask
    def __init__(self, device: _Optional[_Union[_refs_pb2.DeviceRef, _Mapping]] = ..., changes: _Optional[_Union[_people_pb2.Device, _Mapping]] = ..., update_mask: _Optional[_Union[_field_mask_pb2.FieldMask, _Mapping]] = ...) -> None: ...

class UpdateDeviceResponse(_message.Message):
    __slots__ = ("device",)
    DEVICE_FIELD_NUMBER: _ClassVar[int]
    device: _people_pb2.Device
    def __init__(self, device: _Optional[_Union[_people_pb2.Device, _Mapping]] = ...) -> None: ...

class DeleteDeviceRequest(_message.Message):
    __slots__ = ("device",)
    DEVICE_FIELD_NUMBER: _ClassVar[int]
    device: _refs_pb2.DeviceRef
    def __init__(self, device: _Optional[_Union[_refs_pb2.DeviceRef, _Mapping]] = ...) -> None: ...

class DeleteDeviceResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class JoinDeviceRequest(_message.Message):
    __slots__ = ("device", "signed")
    DEVICE_FIELD_NUMBER: _ClassVar[int]
    SIGNED_FIELD_NUMBER: _ClassVar[int]
    device: _refs_pb2.DeviceRef
    signed: _signed_pb2.Signed
    def __init__(self, device: _Optional[_Union[_refs_pb2.DeviceRef, _Mapping]] = ..., signed: _Optional[_Union[_signed_pb2.Signed, _Mapping]] = ...) -> None: ...

class JoinDeviceResponse(_message.Message):
    __slots__ = ("device",)
    DEVICE_FIELD_NUMBER: _ClassVar[int]
    device: _people_pb2.Device
    def __init__(self, device: _Optional[_Union[_people_pb2.Device, _Mapping]] = ...) -> None: ...

class LeaveDeviceRequest(_message.Message):
    __slots__ = ("device", "signed")
    DEVICE_FIELD_NUMBER: _ClassVar[int]
    SIGNED_FIELD_NUMBER: _ClassVar[int]
    device: _refs_pb2.DeviceRef
    signed: _signed_pb2.Signed
    def __init__(self, device: _Optional[_Union[_refs_pb2.DeviceRef, _Mapping]] = ..., signed: _Optional[_Union[_signed_pb2.Signed, _Mapping]] = ...) -> None: ...

class LeaveDeviceResponse(_message.Message):
    __slots__ = ("device",)
    DEVICE_FIELD_NUMBER: _ClassVar[int]
    device: _people_pb2.Device
    def __init__(self, device: _Optional[_Union[_people_pb2.Device, _Mapping]] = ...) -> None: ...

class ListMyMachinesRequest(_message.Message):
    __slots__ = ("page",)
    PAGE_FIELD_NUMBER: _ClassVar[int]
    page: _common_pb2.PageRequest
    def __init__(self, page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListMyMachinesResponse(_message.Message):
    __slots__ = ("my_machines", "page")
    MY_MACHINES_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    my_machines: _containers.RepeatedCompositeFieldContainer[_you_pb2.MyMachine]
    page: _common_pb2.PageInfo
    def __init__(self, my_machines: _Optional[_Iterable[_Union[_you_pb2.MyMachine, _Mapping]]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class CreateMyMachineRequest(_message.Message):
    __slots__ = ("my_machine",)
    MY_MACHINE_FIELD_NUMBER: _ClassVar[int]
    my_machine: _you_pb2.MyMachine
    def __init__(self, my_machine: _Optional[_Union[_you_pb2.MyMachine, _Mapping]] = ...) -> None: ...

class CreateMyMachineResponse(_message.Message):
    __slots__ = ("my_machine", "token")
    MY_MACHINE_FIELD_NUMBER: _ClassVar[int]
    TOKEN_FIELD_NUMBER: _ClassVar[int]
    my_machine: _you_pb2.MyMachine
    token: str
    def __init__(self, my_machine: _Optional[_Union[_you_pb2.MyMachine, _Mapping]] = ..., token: _Optional[str] = ...) -> None: ...

class DeleteMyMachineRequest(_message.Message):
    __slots__ = ("machine",)
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    machine: _refs_pb2.MachineRef
    def __init__(self, machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ...) -> None: ...

class DeleteMyMachineResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...
