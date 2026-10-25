import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.protobuf import duration_pb2 as _duration_pb2
from pointman.v1 import common_pb2 as _common_pb2
from pointman.v1 import ids_pb2 as _ids_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import people_pb2 as _people_pb2
from pointman.v1 import secrets_pb2 as _secrets_pb2
from pointman.v1 import signed_pb2 as _signed_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class ListSecretsRequest(_message.Message):
    __slots__ = ("workspace", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListSecretsResponse(_message.Message):
    __slots__ = ("secrets", "linked", "page")
    SECRETS_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    secrets: _containers.RepeatedCompositeFieldContainer[_secrets_pb2.Secret]
    linked: _common_pb2.Linked
    page: _common_pb2.PageInfo
    def __init__(self, secrets: _Optional[_Iterable[_Union[_secrets_pb2.Secret, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class GetSecretRequest(_message.Message):
    __slots__ = ("workspace", "secret", "log_limit")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    SECRET_FIELD_NUMBER: _ClassVar[int]
    LOG_LIMIT_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    secret: str
    log_limit: int
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., secret: _Optional[str] = ..., log_limit: _Optional[int] = ...) -> None: ...

class GetSecretResponse(_message.Message):
    __slots__ = ("secret", "linked")
    SECRET_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    secret: _secrets_pb2.Secret
    linked: _common_pb2.Linked
    def __init__(self, secret: _Optional[_Union[_secrets_pb2.Secret, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class UpdateSecretRequest(_message.Message):
    __slots__ = ("workspace", "secret", "access_add", "access_remove")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    SECRET_FIELD_NUMBER: _ClassVar[int]
    ACCESS_ADD_FIELD_NUMBER: _ClassVar[int]
    ACCESS_REMOVE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    secret: str
    access_add: _containers.RepeatedCompositeFieldContainer[_people_pb2.MemberRef]
    access_remove: _containers.RepeatedCompositeFieldContainer[_people_pb2.MemberRef]
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., secret: _Optional[str] = ..., access_add: _Optional[_Iterable[_Union[_people_pb2.MemberRef, _Mapping]]] = ..., access_remove: _Optional[_Iterable[_Union[_people_pb2.MemberRef, _Mapping]]] = ...) -> None: ...

class UpdateSecretResponse(_message.Message):
    __slots__ = ("secret", "linked")
    SECRET_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    secret: _secrets_pb2.Secret
    linked: _common_pb2.Linked
    def __init__(self, secret: _Optional[_Union[_secrets_pb2.Secret, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class RevokeSecretRequest(_message.Message):
    __slots__ = ("workspace", "secret", "member")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    SECRET_FIELD_NUMBER: _ClassVar[int]
    MEMBER_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    secret: str
    member: _people_pb2.MemberRef
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., secret: _Optional[str] = ..., member: _Optional[_Union[_people_pb2.MemberRef, _Mapping]] = ...) -> None: ...

class RevokeSecretResponse(_message.Message):
    __slots__ = ("saved",)
    SAVED_FIELD_NUMBER: _ClassVar[int]
    saved: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, saved: _Optional[_Iterable[str]] = ...) -> None: ...

class RevealSecretRequest(_message.Message):
    __slots__ = ("workspace", "secret", "signed")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    SECRET_FIELD_NUMBER: _ClassVar[int]
    SIGNED_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    secret: str
    signed: _signed_pb2.Signed
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., secret: _Optional[str] = ..., signed: _Optional[_Union[_signed_pb2.Signed, _Mapping]] = ...) -> None: ...

class RevealSecretResponse(_message.Message):
    __slots__ = ("sealed", "machine")
    SEALED_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    sealed: str
    machine: _ids_pb2.MachineId
    def __init__(self, sealed: _Optional[str] = ..., machine: _Optional[_Union[_ids_pb2.MachineId, _Mapping]] = ...) -> None: ...

class AskSecretRequest(_message.Message):
    __slots__ = ("workspace", "secret", "why", "thread")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    SECRET_FIELD_NUMBER: _ClassVar[int]
    WHY_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    secret: str
    why: str
    thread: _ids_pb2.ThreadId
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., secret: _Optional[str] = ..., why: _Optional[str] = ..., thread: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ...) -> None: ...

class AskSecretResponse(_message.Message):
    __slots__ = ("post", "stored")
    POST_FIELD_NUMBER: _ClassVar[int]
    STORED_FIELD_NUMBER: _ClassVar[int]
    post: _ids_pb2.PostId
    stored: bool
    def __init__(self, post: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ..., stored: _Optional[bool] = ...) -> None: ...

class CreateSecretVersionRequest(_message.Message):
    __slots__ = ("workspace", "secret", "access", "expires_in", "note", "request", "thread")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    SECRET_FIELD_NUMBER: _ClassVar[int]
    ACCESS_FIELD_NUMBER: _ClassVar[int]
    EXPIRES_IN_FIELD_NUMBER: _ClassVar[int]
    NOTE_FIELD_NUMBER: _ClassVar[int]
    REQUEST_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    secret: str
    access: _containers.RepeatedCompositeFieldContainer[_people_pb2.MemberRef]
    expires_in: _duration_pb2.Duration
    note: str
    request: _ids_pb2.PostId
    thread: _ids_pb2.ThreadId
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., secret: _Optional[str] = ..., access: _Optional[_Iterable[_Union[_people_pb2.MemberRef, _Mapping]]] = ..., expires_in: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ..., note: _Optional[str] = ..., request: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ..., thread: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ...) -> None: ...

class CreateSecretVersionResponse(_message.Message):
    __slots__ = ("secret_version", "seal_to")
    SECRET_VERSION_FIELD_NUMBER: _ClassVar[int]
    SEAL_TO_FIELD_NUMBER: _ClassVar[int]
    secret_version: _secrets_pb2.SecretVersion
    seal_to: _containers.RepeatedCompositeFieldContainer[_secrets_pb2.SealTarget]
    def __init__(self, secret_version: _Optional[_Union[_secrets_pb2.SecretVersion, _Mapping]] = ..., seal_to: _Optional[_Iterable[_Union[_secrets_pb2.SealTarget, _Mapping]]] = ...) -> None: ...

class SealSecretVersionRequest(_message.Message):
    __slots__ = ("workspace", "secret", "secret_version", "seals")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    SECRET_FIELD_NUMBER: _ClassVar[int]
    SECRET_VERSION_FIELD_NUMBER: _ClassVar[int]
    SEALS_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    secret: str
    secret_version: _ids_pb2.SecretId
    seals: _containers.RepeatedCompositeFieldContainer[_secrets_pb2.Seal]
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., secret: _Optional[str] = ..., secret_version: _Optional[_Union[_ids_pb2.SecretId, _Mapping]] = ..., seals: _Optional[_Iterable[_Union[_secrets_pb2.Seal, _Mapping]]] = ...) -> None: ...

class SealSecretVersionResponse(_message.Message):
    __slots__ = ("secret", "linked")
    SECRET_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    secret: _secrets_pb2.Secret
    linked: _common_pb2.Linked
    def __init__(self, secret: _Optional[_Union[_secrets_pb2.Secret, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class GetSignInRequest(_message.Message):
    __slots__ = ("workspace", "sign_in")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    SIGN_IN_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    sign_in: _ids_pb2.SignInId
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., sign_in: _Optional[_Union[_ids_pb2.SignInId, _Mapping]] = ...) -> None: ...

class GetSignInResponse(_message.Message):
    __slots__ = ("sign_in",)
    SIGN_IN_FIELD_NUMBER: _ClassVar[int]
    sign_in: _secrets_pb2.SignIn
    def __init__(self, sign_in: _Optional[_Union[_secrets_pb2.SignIn, _Mapping]] = ...) -> None: ...

class AnswerSignInRequest(_message.Message):
    __slots__ = ("workspace", "sign_in", "code")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    SIGN_IN_FIELD_NUMBER: _ClassVar[int]
    CODE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    sign_in: _ids_pb2.SignInId
    code: str
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., sign_in: _Optional[_Union[_ids_pb2.SignInId, _Mapping]] = ..., code: _Optional[str] = ...) -> None: ...

class AnswerSignInResponse(_message.Message):
    __slots__ = ("sign_in",)
    SIGN_IN_FIELD_NUMBER: _ClassVar[int]
    sign_in: _secrets_pb2.SignIn
    def __init__(self, sign_in: _Optional[_Union[_secrets_pb2.SignIn, _Mapping]] = ...) -> None: ...
