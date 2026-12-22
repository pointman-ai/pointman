import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.protobuf import duration_pb2 as _duration_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import common_pb2 as _common_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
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
    workspace: _refs_pb2.WorkspaceRef
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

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
    workspace: _refs_pb2.WorkspaceRef
    secret: _refs_pb2.SecretRef
    log_limit: int
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., secret: _Optional[_Union[_refs_pb2.SecretRef, _Mapping]] = ..., log_limit: _Optional[int] = ...) -> None: ...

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
    workspace: _refs_pb2.WorkspaceRef
    secret: _refs_pb2.SecretRef
    access_add: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
    access_remove: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., secret: _Optional[_Union[_refs_pb2.SecretRef, _Mapping]] = ..., access_add: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ..., access_remove: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ...) -> None: ...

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
    workspace: _refs_pb2.WorkspaceRef
    secret: _refs_pb2.SecretRef
    member: _refs_pb2.MemberRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., secret: _Optional[_Union[_refs_pb2.SecretRef, _Mapping]] = ..., member: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ...) -> None: ...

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
    workspace: _refs_pb2.WorkspaceRef
    secret: _refs_pb2.SecretRef
    signed: _signed_pb2.Signed
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., secret: _Optional[_Union[_refs_pb2.SecretRef, _Mapping]] = ..., signed: _Optional[_Union[_signed_pb2.Signed, _Mapping]] = ...) -> None: ...

class RevealSecretResponse(_message.Message):
    __slots__ = ("sealed", "machine")
    SEALED_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    sealed: str
    machine: _refs_pb2.MachineRef
    def __init__(self, sealed: _Optional[str] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ...) -> None: ...

class AskSecretRequest(_message.Message):
    __slots__ = ("workspace", "secret", "why", "fields", "title", "channel")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    SECRET_FIELD_NUMBER: _ClassVar[int]
    WHY_FIELD_NUMBER: _ClassVar[int]
    FIELDS_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    secret: _refs_pb2.SecretRef
    why: str
    fields: _containers.RepeatedCompositeFieldContainer[_secrets_pb2.SecretField]
    title: str
    channel: _refs_pb2.ChannelRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., secret: _Optional[_Union[_refs_pb2.SecretRef, _Mapping]] = ..., why: _Optional[str] = ..., fields: _Optional[_Iterable[_Union[_secrets_pb2.SecretField, _Mapping]]] = ..., title: _Optional[str] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ...) -> None: ...

class AskSecretResponse(_message.Message):
    __slots__ = ("post", "stored")
    POST_FIELD_NUMBER: _ClassVar[int]
    STORED_FIELD_NUMBER: _ClassVar[int]
    post: _refs_pb2.PostRef
    stored: bool
    def __init__(self, post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., stored: _Optional[bool] = ...) -> None: ...

class CreateSecretVersionRequest(_message.Message):
    __slots__ = ("workspace", "secret", "access", "expires_in", "note", "request", "channel", "post")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    SECRET_FIELD_NUMBER: _ClassVar[int]
    ACCESS_FIELD_NUMBER: _ClassVar[int]
    EXPIRES_IN_FIELD_NUMBER: _ClassVar[int]
    NOTE_FIELD_NUMBER: _ClassVar[int]
    REQUEST_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    secret: _refs_pb2.SecretRef
    access: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
    expires_in: _duration_pb2.Duration
    note: str
    request: _refs_pb2.PostRef
    channel: _refs_pb2.ChannelRef
    post: _refs_pb2.PostRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., secret: _Optional[_Union[_refs_pb2.SecretRef, _Mapping]] = ..., access: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ..., expires_in: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ..., note: _Optional[str] = ..., request: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ...) -> None: ...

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
    workspace: _refs_pb2.WorkspaceRef
    secret: _refs_pb2.SecretRef
    secret_version: _refs_pb2.SecretVersionRef
    seals: _containers.RepeatedCompositeFieldContainer[_secrets_pb2.Seal]
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., secret: _Optional[_Union[_refs_pb2.SecretRef, _Mapping]] = ..., secret_version: _Optional[_Union[_refs_pb2.SecretVersionRef, _Mapping]] = ..., seals: _Optional[_Iterable[_Union[_secrets_pb2.Seal, _Mapping]]] = ...) -> None: ...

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
    workspace: _refs_pb2.WorkspaceRef
    sign_in: _refs_pb2.SignInRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., sign_in: _Optional[_Union[_refs_pb2.SignInRef, _Mapping]] = ...) -> None: ...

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
    workspace: _refs_pb2.WorkspaceRef
    sign_in: _refs_pb2.SignInRef
    code: str
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., sign_in: _Optional[_Union[_refs_pb2.SignInRef, _Mapping]] = ..., code: _Optional[str] = ...) -> None: ...

class AnswerSignInResponse(_message.Message):
    __slots__ = ("sign_in",)
    SIGN_IN_FIELD_NUMBER: _ClassVar[int]
    sign_in: _secrets_pb2.SignIn
    def __init__(self, sign_in: _Optional[_Union[_secrets_pb2.SignIn, _Mapping]] = ...) -> None: ...

class FinishSignInRequest(_message.Message):
    __slots__ = ("workspace", "token")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    TOKEN_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    token: str
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., token: _Optional[str] = ...) -> None: ...

class FinishSignInResponse(_message.Message):
    __slots__ = ("sign_in",)
    SIGN_IN_FIELD_NUMBER: _ClassVar[int]
    sign_in: _secrets_pb2.SignIn
    def __init__(self, sign_in: _Optional[_Union[_secrets_pb2.SignIn, _Mapping]] = ...) -> None: ...

class CheckSignInRequest(_message.Message):
    __slots__ = ("workspace", "hash")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    HASH_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    hash: str
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., hash: _Optional[str] = ...) -> None: ...

class CheckSignInResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class OpenSignInRequest(_message.Message):
    __slots__ = ("workspace", "hash")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    HASH_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    hash: str
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., hash: _Optional[str] = ...) -> None: ...

class OpenSignInResponse(_message.Message):
    __slots__ = ("url",)
    URL_FIELD_NUMBER: _ClassVar[int]
    url: str
    def __init__(self, url: _Optional[str] = ...) -> None: ...

class ShareSecretRequest(_message.Message):
    __slots__ = ("workspace", "path", "to", "keys", "channel", "text", "expires_in", "wait", "in_thread")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    TO_FIELD_NUMBER: _ClassVar[int]
    KEYS_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    EXPIRES_IN_FIELD_NUMBER: _ClassVar[int]
    WAIT_FIELD_NUMBER: _ClassVar[int]
    IN_THREAD_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    path: str
    to: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
    keys: _containers.RepeatedScalarFieldContainer[str]
    channel: _refs_pb2.ChannelRef
    text: str
    expires_in: _duration_pb2.Duration
    wait: _duration_pb2.Duration
    in_thread: _refs_pb2.PostRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., path: _Optional[str] = ..., to: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ..., keys: _Optional[_Iterable[str]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ..., text: _Optional[str] = ..., expires_in: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ..., wait: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ..., in_thread: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ...) -> None: ...

class ShareSecretResponse(_message.Message):
    __slots__ = ("share", "post", "job", "to", "unsealed", "linked")
    SHARE_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    JOB_FIELD_NUMBER: _ClassVar[int]
    TO_FIELD_NUMBER: _ClassVar[int]
    UNSEALED_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    share: _refs_pb2.SecretVersionRef
    post: _refs_pb2.PostRef
    job: _refs_pb2.JobRef
    to: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
    unsealed: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MachineRef]
    linked: _common_pb2.Linked
    def __init__(self, share: _Optional[_Union[_refs_pb2.SecretVersionRef, _Mapping]] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., job: _Optional[_Union[_refs_pb2.JobRef, _Mapping]] = ..., to: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ..., unsealed: _Optional[_Iterable[_Union[_refs_pb2.MachineRef, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class StoreSecretRequest(_message.Message):
    __slots__ = ("workspace", "secret", "path", "keys", "access", "expires_in", "note", "wait", "channel")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    SECRET_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    KEYS_FIELD_NUMBER: _ClassVar[int]
    ACCESS_FIELD_NUMBER: _ClassVar[int]
    EXPIRES_IN_FIELD_NUMBER: _ClassVar[int]
    NOTE_FIELD_NUMBER: _ClassVar[int]
    WAIT_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    secret: _refs_pb2.SecretRef
    path: str
    keys: _containers.RepeatedScalarFieldContainer[str]
    access: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
    expires_in: _duration_pb2.Duration
    note: str
    wait: _duration_pb2.Duration
    channel: _refs_pb2.ChannelRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., secret: _Optional[_Union[_refs_pb2.SecretRef, _Mapping]] = ..., path: _Optional[str] = ..., keys: _Optional[_Iterable[str]] = ..., access: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ..., expires_in: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ..., note: _Optional[str] = ..., wait: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ...) -> None: ...

class StoreSecretResponse(_message.Message):
    __slots__ = ("secret", "stored", "job", "saved_before", "unsealed", "linked")
    SECRET_FIELD_NUMBER: _ClassVar[int]
    STORED_FIELD_NUMBER: _ClassVar[int]
    JOB_FIELD_NUMBER: _ClassVar[int]
    SAVED_BEFORE_FIELD_NUMBER: _ClassVar[int]
    UNSEALED_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    secret: _secrets_pb2.Secret
    stored: _refs_pb2.SecretVersionRef
    job: _refs_pb2.JobRef
    saved_before: _containers.RepeatedScalarFieldContainer[str]
    unsealed: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MachineRef]
    linked: _common_pb2.Linked
    def __init__(self, secret: _Optional[_Union[_secrets_pb2.Secret, _Mapping]] = ..., stored: _Optional[_Union[_refs_pb2.SecretVersionRef, _Mapping]] = ..., job: _Optional[_Union[_refs_pb2.JobRef, _Mapping]] = ..., saved_before: _Optional[_Iterable[str]] = ..., unsealed: _Optional[_Iterable[_Union[_refs_pb2.MachineRef, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class SaveSecretRequest(_message.Message):
    __slots__ = ("workspace", "item", "share", "path", "overwrite", "wait")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    ITEM_FIELD_NUMBER: _ClassVar[int]
    SHARE_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    OVERWRITE_FIELD_NUMBER: _ClassVar[int]
    WAIT_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    item: _refs_pb2.SecretRef
    share: _refs_pb2.SecretVersionRef
    path: str
    overwrite: bool
    wait: _duration_pb2.Duration
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., item: _Optional[_Union[_refs_pb2.SecretRef, _Mapping]] = ..., share: _Optional[_Union[_refs_pb2.SecretVersionRef, _Mapping]] = ..., path: _Optional[str] = ..., overwrite: _Optional[bool] = ..., wait: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ...) -> None: ...

class SaveSecretResponse(_message.Message):
    __slots__ = ("saved", "share", "job", "linked")
    SAVED_FIELD_NUMBER: _ClassVar[int]
    SHARE_FIELD_NUMBER: _ClassVar[int]
    JOB_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    saved: str
    share: _refs_pb2.SecretVersionRef
    job: _refs_pb2.JobRef
    linked: _common_pb2.Linked
    def __init__(self, saved: _Optional[str] = ..., share: _Optional[_Union[_refs_pb2.SecretVersionRef, _Mapping]] = ..., job: _Optional[_Union[_refs_pb2.JobRef, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class UseSecretRequest(_message.Message):
    __slots__ = ("workspace", "item", "share", "wait")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    ITEM_FIELD_NUMBER: _ClassVar[int]
    SHARE_FIELD_NUMBER: _ClassVar[int]
    WAIT_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    item: _refs_pb2.SecretRef
    share: _refs_pb2.SecretVersionRef
    wait: _duration_pb2.Duration
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., item: _Optional[_Union[_refs_pb2.SecretRef, _Mapping]] = ..., share: _Optional[_Union[_refs_pb2.SecretVersionRef, _Mapping]] = ..., wait: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ...) -> None: ...

class UseSecretResponse(_message.Message):
    __slots__ = ("ticket", "machine", "sets", "expires_at", "linked")
    TICKET_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    SETS_FIELD_NUMBER: _ClassVar[int]
    EXPIRES_AT_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    ticket: str
    machine: _refs_pb2.MachineRef
    sets: _containers.RepeatedScalarFieldContainer[str]
    expires_at: _timestamp_pb2.Timestamp
    linked: _common_pb2.Linked
    def __init__(self, ticket: _Optional[str] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., sets: _Optional[_Iterable[str]] = ..., expires_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...
