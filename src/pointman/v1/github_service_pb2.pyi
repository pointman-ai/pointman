from buf.validate import validate_pb2 as _validate_pb2
from pointman.v1 import common_pb2 as _common_pb2
from pointman.v1 import github_pb2 as _github_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class GetGithubRequest(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class GetGithubResponse(_message.Message):
    __slots__ = ("github", "linked")
    GITHUB_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    github: _github_pb2.Github
    linked: _common_pb2.Linked
    def __init__(self, github: _Optional[_Union[_github_pb2.Github, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class OfferGithubAppRequest(_message.Message):
    __slots__ = ("workspace", "org", "name")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    ORG_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    org: str
    name: str
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., org: _Optional[str] = ..., name: _Optional[str] = ...) -> None: ...

class OfferGithubAppResponse(_message.Message):
    __slots__ = ("sent_to", "linked", "channel")
    SENT_TO_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    sent_to: _refs_pb2.MemberRef
    linked: _common_pb2.Linked
    channel: _refs_pb2.ChannelRef
    def __init__(self, sent_to: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ...) -> None: ...

class GetGithubLinkRequest(_message.Message):
    __slots__ = ("workspace", "url")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    URL_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    url: str
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., url: _Optional[str] = ...) -> None: ...

class GetGithubLinkResponse(_message.Message):
    __slots__ = ("link", "linked")
    LINK_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    link: _github_pb2.GithubLink
    linked: _common_pb2.Linked
    def __init__(self, link: _Optional[_Union[_github_pb2.GithubLink, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class CreateGithubIssueRequest(_message.Message):
    __slots__ = ("workspace", "task", "repo")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    TASK_FIELD_NUMBER: _ClassVar[int]
    REPO_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    task: _refs_pb2.TaskRef
    repo: str
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., task: _Optional[_Union[_refs_pb2.TaskRef, _Mapping]] = ..., repo: _Optional[str] = ...) -> None: ...

class CreateGithubIssueResponse(_message.Message):
    __slots__ = ("issue", "linked")
    ISSUE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    issue: _github_pb2.GithubIssue
    linked: _common_pb2.Linked
    def __init__(self, issue: _Optional[_Union[_github_pb2.GithubIssue, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class ListGithubFollowsRequest(_message.Message):
    __slots__ = ("workspace", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListGithubFollowsResponse(_message.Message):
    __slots__ = ("follows", "linked", "page")
    FOLLOWS_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    follows: _containers.RepeatedCompositeFieldContainer[_github_pb2.GithubFollow]
    linked: _common_pb2.Linked
    page: _common_pb2.PageInfo
    def __init__(self, follows: _Optional[_Iterable[_Union[_github_pb2.GithubFollow, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class CreateGithubFollowRequest(_message.Message):
    __slots__ = ("workspace", "follow")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    FOLLOW_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    follow: _github_pb2.GithubFollow
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., follow: _Optional[_Union[_github_pb2.GithubFollow, _Mapping]] = ...) -> None: ...

class CreateGithubFollowResponse(_message.Message):
    __slots__ = ("follow", "linked")
    FOLLOW_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    follow: _github_pb2.GithubFollow
    linked: _common_pb2.Linked
    def __init__(self, follow: _Optional[_Union[_github_pb2.GithubFollow, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class DeleteGithubFollowRequest(_message.Message):
    __slots__ = ("workspace", "github_follow")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    GITHUB_FOLLOW_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    github_follow: _refs_pb2.GithubFollowRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., github_follow: _Optional[_Union[_refs_pb2.GithubFollowRef, _Mapping]] = ...) -> None: ...

class DeleteGithubFollowResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class ListGithubReposRequest(_message.Message):
    __slots__ = ("workspace", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListGithubReposResponse(_message.Message):
    __slots__ = ("repos", "linked", "page")
    REPOS_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    repos: _containers.RepeatedCompositeFieldContainer[_github_pb2.GithubRepo]
    linked: _common_pb2.Linked
    page: _common_pb2.PageInfo
    def __init__(self, repos: _Optional[_Iterable[_Union[_github_pb2.GithubRepo, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class RenameGithubRepoRequest(_message.Message):
    __slots__ = ("workspace", "from_repo", "to_repo")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    FROM_REPO_FIELD_NUMBER: _ClassVar[int]
    TO_REPO_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    from_repo: str
    to_repo: str
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., from_repo: _Optional[str] = ..., to_repo: _Optional[str] = ...) -> None: ...

class RenameGithubRepoResponse(_message.Message):
    __slots__ = ("moved",)
    class MovedEntry(_message.Message):
        __slots__ = ("key", "value")
        KEY_FIELD_NUMBER: _ClassVar[int]
        VALUE_FIELD_NUMBER: _ClassVar[int]
        key: str
        value: int
        def __init__(self, key: _Optional[str] = ..., value: _Optional[int] = ...) -> None: ...
    MOVED_FIELD_NUMBER: _ClassVar[int]
    moved: _containers.ScalarMap[str, int]
    def __init__(self, moved: _Optional[_Mapping[str, int]] = ...) -> None: ...

class ConnectGithubInstallationsRequest(_message.Message):
    __slots__ = ("workspace",)
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ...) -> None: ...

class ConnectGithubInstallationsResponse(_message.Message):
    __slots__ = ("links",)
    LINKS_FIELD_NUMBER: _ClassVar[int]
    links: _github_pb2.GithubConnectLinks
    def __init__(self, links: _Optional[_Union[_github_pb2.GithubConnectLinks, _Mapping]] = ...) -> None: ...

class ListGithubInstallationsRequest(_message.Message):
    __slots__ = ("workspace", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListGithubInstallationsResponse(_message.Message):
    __slots__ = ("installations", "linked", "page")
    INSTALLATIONS_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    installations: _containers.RepeatedCompositeFieldContainer[_github_pb2.GithubInstallation]
    linked: _common_pb2.Linked
    page: _common_pb2.PageInfo
    def __init__(self, installations: _Optional[_Iterable[_Union[_github_pb2.GithubInstallation, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class DeleteGithubInstallationRequest(_message.Message):
    __slots__ = ("workspace", "github_installation")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    GITHUB_INSTALLATION_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    github_installation: _refs_pb2.GithubInstallationRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., github_installation: _Optional[_Union[_refs_pb2.GithubInstallationRef, _Mapping]] = ...) -> None: ...

class DeleteGithubInstallationResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...
