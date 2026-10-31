from buf.validate import validate_pb2 as _validate_pb2
from pointman.v1 import approvals_pb2 as _approvals_pb2
from pointman.v1 import common_pb2 as _common_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from pointman.v1 import signed_pb2 as _signed_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class ListApprovalsRequest(_message.Message):
    __slots__ = ("workspace", "state")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    state: _approvals_pb2.Approval.State
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., state: _Optional[_Union[_approvals_pb2.Approval.State, str]] = ...) -> None: ...

class ListApprovalsResponse(_message.Message):
    __slots__ = ("approvals", "linked")
    APPROVALS_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    approvals: _containers.RepeatedCompositeFieldContainer[_approvals_pb2.Approval]
    linked: _common_pb2.Linked
    def __init__(self, approvals: _Optional[_Iterable[_Union[_approvals_pb2.Approval, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class GetApprovalRequest(_message.Message):
    __slots__ = ("workspace", "approval")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    APPROVAL_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    approval: _refs_pb2.ApprovalRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., approval: _Optional[_Union[_refs_pb2.ApprovalRef, _Mapping]] = ...) -> None: ...

class GetApprovalResponse(_message.Message):
    __slots__ = ("approval", "linked")
    APPROVAL_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    approval: _approvals_pb2.Approval
    linked: _common_pb2.Linked
    def __init__(self, approval: _Optional[_Union[_approvals_pb2.Approval, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class ApproveApprovalRequest(_message.Message):
    __slots__ = ("workspace", "approval", "signed")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    APPROVAL_FIELD_NUMBER: _ClassVar[int]
    SIGNED_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    approval: _refs_pb2.ApprovalRef
    signed: _signed_pb2.Signed
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., approval: _Optional[_Union[_refs_pb2.ApprovalRef, _Mapping]] = ..., signed: _Optional[_Union[_signed_pb2.Signed, _Mapping]] = ...) -> None: ...

class ApproveApprovalResponse(_message.Message):
    __slots__ = ("approval", "linked")
    APPROVAL_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    approval: _approvals_pb2.Approval
    linked: _common_pb2.Linked
    def __init__(self, approval: _Optional[_Union[_approvals_pb2.Approval, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class DenyApprovalRequest(_message.Message):
    __slots__ = ("workspace", "approval")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    APPROVAL_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    approval: _refs_pb2.ApprovalRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., approval: _Optional[_Union[_refs_pb2.ApprovalRef, _Mapping]] = ...) -> None: ...

class DenyApprovalResponse(_message.Message):
    __slots__ = ("approval", "linked")
    APPROVAL_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    approval: _approvals_pb2.Approval
    linked: _common_pb2.Linked
    def __init__(self, approval: _Optional[_Union[_approvals_pb2.Approval, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...
