import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.api import field_behavior_pb2 as _field_behavior_pb2
from google.api import resource_pb2 as _resource_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import ids_pb2 as _ids_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class Github(_message.Message):
    __slots__ = ("connected", "hook_url", "events", "app")
    CONNECTED_FIELD_NUMBER: _ClassVar[int]
    HOOK_URL_FIELD_NUMBER: _ClassVar[int]
    EVENTS_FIELD_NUMBER: _ClassVar[int]
    APP_FIELD_NUMBER: _ClassVar[int]
    connected: bool
    hook_url: str
    events: _containers.RepeatedScalarFieldContainer[str]
    app: GithubApp
    def __init__(self, connected: _Optional[bool] = ..., hook_url: _Optional[str] = ..., events: _Optional[_Iterable[str]] = ..., app: _Optional[_Union[GithubApp, _Mapping]] = ...) -> None: ...

class GithubApp(_message.Message):
    __slots__ = ("slug", "owner", "url")
    SLUG_FIELD_NUMBER: _ClassVar[int]
    OWNER_FIELD_NUMBER: _ClassVar[int]
    URL_FIELD_NUMBER: _ClassVar[int]
    slug: str
    owner: str
    url: str
    def __init__(self, slug: _Optional[str] = ..., owner: _Optional[str] = ..., url: _Optional[str] = ...) -> None: ...

class GithubFollow(_message.Message):
    __slots__ = ("id", "repo", "channel", "created_at")
    ID_FIELD_NUMBER: _ClassVar[int]
    REPO_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.GithubFollowId
    repo: str
    channel: _ids_pb2.ChannelId
    created_at: _timestamp_pb2.Timestamp
    def __init__(self, id: _Optional[_Union[_ids_pb2.GithubFollowId, _Mapping]] = ..., repo: _Optional[str] = ..., channel: _Optional[_Union[_ids_pb2.ChannelId, _Mapping]] = ..., created_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...

class GithubInstallation(_message.Message):
    __slots__ = ("id", "account", "account_kind", "repos", "suspended", "created_at")
    class AccountKind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        ACCOUNT_KIND_UNSPECIFIED: _ClassVar[GithubInstallation.AccountKind]
        ACCOUNT_KIND_USER: _ClassVar[GithubInstallation.AccountKind]
        ACCOUNT_KIND_ORGANIZATION: _ClassVar[GithubInstallation.AccountKind]
    ACCOUNT_KIND_UNSPECIFIED: GithubInstallation.AccountKind
    ACCOUNT_KIND_USER: GithubInstallation.AccountKind
    ACCOUNT_KIND_ORGANIZATION: GithubInstallation.AccountKind
    class Repos(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        REPOS_UNSPECIFIED: _ClassVar[GithubInstallation.Repos]
        REPOS_ALL: _ClassVar[GithubInstallation.Repos]
        REPOS_SELECTED: _ClassVar[GithubInstallation.Repos]
    REPOS_UNSPECIFIED: GithubInstallation.Repos
    REPOS_ALL: GithubInstallation.Repos
    REPOS_SELECTED: GithubInstallation.Repos
    ID_FIELD_NUMBER: _ClassVar[int]
    ACCOUNT_FIELD_NUMBER: _ClassVar[int]
    ACCOUNT_KIND_FIELD_NUMBER: _ClassVar[int]
    REPOS_FIELD_NUMBER: _ClassVar[int]
    SUSPENDED_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.GithubInstallationId
    account: str
    account_kind: GithubInstallation.AccountKind
    repos: GithubInstallation.Repos
    suspended: bool
    created_at: _timestamp_pb2.Timestamp
    def __init__(self, id: _Optional[_Union[_ids_pb2.GithubInstallationId, _Mapping]] = ..., account: _Optional[str] = ..., account_kind: _Optional[_Union[GithubInstallation.AccountKind, str]] = ..., repos: _Optional[_Union[GithubInstallation.Repos, str]] = ..., suspended: _Optional[bool] = ..., created_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...

class GithubConnectLinks(_message.Message):
    __slots__ = ("install_url", "connect_url")
    INSTALL_URL_FIELD_NUMBER: _ClassVar[int]
    CONNECT_URL_FIELD_NUMBER: _ClassVar[int]
    install_url: str
    connect_url: str
    def __init__(self, install_url: _Optional[str] = ..., connect_url: _Optional[str] = ...) -> None: ...

class GithubRepo(_message.Message):
    __slots__ = ("repo", "private", "account", "followed_in")
    REPO_FIELD_NUMBER: _ClassVar[int]
    PRIVATE_FIELD_NUMBER: _ClassVar[int]
    ACCOUNT_FIELD_NUMBER: _ClassVar[int]
    FOLLOWED_IN_FIELD_NUMBER: _ClassVar[int]
    repo: str
    private: bool
    account: str
    followed_in: _containers.RepeatedCompositeFieldContainer[_ids_pb2.ChannelId]
    def __init__(self, repo: _Optional[str] = ..., private: _Optional[bool] = ..., account: _Optional[str] = ..., followed_in: _Optional[_Iterable[_Union[_ids_pb2.ChannelId, _Mapping]]] = ...) -> None: ...

class GithubLink(_message.Message):
    __slots__ = ("repo", "kind", "state", "title", "number", "checks", "sha", "additions", "deletions", "changed_files", "show")
    class Kind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        KIND_UNSPECIFIED: _ClassVar[GithubLink.Kind]
        KIND_PULL: _ClassVar[GithubLink.Kind]
        KIND_ISSUE: _ClassVar[GithubLink.Kind]
        KIND_COMMIT: _ClassVar[GithubLink.Kind]
    KIND_UNSPECIFIED: GithubLink.Kind
    KIND_PULL: GithubLink.Kind
    KIND_ISSUE: GithubLink.Kind
    KIND_COMMIT: GithubLink.Kind
    class State(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STATE_UNSPECIFIED: _ClassVar[GithubLink.State]
        STATE_OPEN: _ClassVar[GithubLink.State]
        STATE_DRAFT: _ClassVar[GithubLink.State]
        STATE_MERGED: _ClassVar[GithubLink.State]
        STATE_CLOSED: _ClassVar[GithubLink.State]
        STATE_NOT_PLANNED: _ClassVar[GithubLink.State]
    STATE_UNSPECIFIED: GithubLink.State
    STATE_OPEN: GithubLink.State
    STATE_DRAFT: GithubLink.State
    STATE_MERGED: GithubLink.State
    STATE_CLOSED: GithubLink.State
    STATE_NOT_PLANNED: GithubLink.State
    class Checks(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        CHECKS_UNSPECIFIED: _ClassVar[GithubLink.Checks]
        CHECKS_PASSING: _ClassVar[GithubLink.Checks]
        CHECKS_FAILING: _ClassVar[GithubLink.Checks]
        CHECKS_PENDING: _ClassVar[GithubLink.Checks]
    CHECKS_UNSPECIFIED: GithubLink.Checks
    CHECKS_PASSING: GithubLink.Checks
    CHECKS_FAILING: GithubLink.Checks
    CHECKS_PENDING: GithubLink.Checks
    class Part(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        PART_UNSPECIFIED: _ClassVar[GithubLink.Part]
        PART_STATE: _ClassVar[GithubLink.Part]
        PART_NUMBER: _ClassVar[GithubLink.Part]
        PART_SHA: _ClassVar[GithubLink.Part]
        PART_TITLE: _ClassVar[GithubLink.Part]
        PART_CHECKS: _ClassVar[GithubLink.Part]
        PART_LINES: _ClassVar[GithubLink.Part]
        PART_REPO: _ClassVar[GithubLink.Part]
    PART_UNSPECIFIED: GithubLink.Part
    PART_STATE: GithubLink.Part
    PART_NUMBER: GithubLink.Part
    PART_SHA: GithubLink.Part
    PART_TITLE: GithubLink.Part
    PART_CHECKS: GithubLink.Part
    PART_LINES: GithubLink.Part
    PART_REPO: GithubLink.Part
    REPO_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    NUMBER_FIELD_NUMBER: _ClassVar[int]
    CHECKS_FIELD_NUMBER: _ClassVar[int]
    SHA_FIELD_NUMBER: _ClassVar[int]
    ADDITIONS_FIELD_NUMBER: _ClassVar[int]
    DELETIONS_FIELD_NUMBER: _ClassVar[int]
    CHANGED_FILES_FIELD_NUMBER: _ClassVar[int]
    SHOW_FIELD_NUMBER: _ClassVar[int]
    repo: str
    kind: GithubLink.Kind
    state: GithubLink.State
    title: str
    number: int
    checks: GithubLink.Checks
    sha: str
    additions: int
    deletions: int
    changed_files: int
    show: _containers.RepeatedScalarFieldContainer[GithubLink.Part]
    def __init__(self, repo: _Optional[str] = ..., kind: _Optional[_Union[GithubLink.Kind, str]] = ..., state: _Optional[_Union[GithubLink.State, str]] = ..., title: _Optional[str] = ..., number: _Optional[int] = ..., checks: _Optional[_Union[GithubLink.Checks, str]] = ..., sha: _Optional[str] = ..., additions: _Optional[int] = ..., deletions: _Optional[int] = ..., changed_files: _Optional[int] = ..., show: _Optional[_Iterable[_Union[GithubLink.Part, str]]] = ...) -> None: ...

class GithubIssue(_message.Message):
    __slots__ = ("url", "number", "repo")
    URL_FIELD_NUMBER: _ClassVar[int]
    NUMBER_FIELD_NUMBER: _ClassVar[int]
    REPO_FIELD_NUMBER: _ClassVar[int]
    url: str
    number: int
    repo: str
    def __init__(self, url: _Optional[str] = ..., number: _Optional[int] = ..., repo: _Optional[str] = ...) -> None: ...
