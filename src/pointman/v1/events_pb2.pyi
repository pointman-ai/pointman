import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.api import field_behavior_pb2 as _field_behavior_pb2
from google.api import resource_pb2 as _resource_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import agents_pb2 as _agents_pb2
from pointman.v1 import approvals_pb2 as _approvals_pb2
from pointman.v1 import attention_pb2 as _attention_pb2
from pointman.v1 import calls_pb2 as _calls_pb2
from pointman.v1 import config_pb2 as _config_pb2
from pointman.v1 import conversations_pb2 as _conversations_pb2
from pointman.v1 import jobs_pb2 as _jobs_pb2
from pointman.v1 import nodes_pb2 as _nodes_pb2
from pointman.v1 import panes_pb2 as _panes_pb2
from pointman.v1 import people_pb2 as _people_pb2
from pointman.v1 import permissions_pb2 as _permissions_pb2
from pointman.v1 import projects_pb2 as _projects_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from pointman.v1 import terminals_pb2 as _terminals_pb2
from pointman.v1 import traces_pb2 as _traces_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class Event(_message.Message):
    __slots__ = ("id", "time", "workspace", "channel", "in_thread", "post_created", "post_edited", "post_deleted", "reaction_changed", "question_updated", "permission_updated", "follow_updated", "pin_added", "pin_removed", "channel_updated", "channel_restored", "member_created", "member_updated", "run_updated", "agent_updated", "job_updated", "work_updated", "node_updated", "extension_updated", "item_created", "item_updated", "item_moved", "project_updated", "project_archived", "project_restored", "needs_you_changed", "today_updated", "approval_created", "approval_updated", "layout_updated", "pane_controlled", "config_updated", "themes_updated", "device_updated", "call_started", "call_updated", "call_ended", "run_events", "channel_created", "channel_read", "thread_read", "channel_present", "channel_archived", "channel_status", "thread_updated", "channel_members", "group_updated")
    class Counts(_message.Message):
        __slots__ = ("unread", "mentions", "inbox", "needs_you")
        UNREAD_FIELD_NUMBER: _ClassVar[int]
        MENTIONS_FIELD_NUMBER: _ClassVar[int]
        INBOX_FIELD_NUMBER: _ClassVar[int]
        NEEDS_YOU_FIELD_NUMBER: _ClassVar[int]
        unread: int
        mentions: int
        inbox: int
        needs_you: int
        def __init__(self, unread: _Optional[int] = ..., mentions: _Optional[int] = ..., inbox: _Optional[int] = ..., needs_you: _Optional[int] = ...) -> None: ...
    class ChannelCreated(_message.Message):
        __slots__ = ("channel", "post", "activity", "counts")
        CHANNEL_FIELD_NUMBER: _ClassVar[int]
        POST_FIELD_NUMBER: _ClassVar[int]
        ACTIVITY_FIELD_NUMBER: _ClassVar[int]
        COUNTS_FIELD_NUMBER: _ClassVar[int]
        channel: _conversations_pb2.Channel
        post: _conversations_pb2.Post
        activity: _conversations_pb2.PostActivity
        counts: Event.Counts
        def __init__(self, channel: _Optional[_Union[_conversations_pb2.Channel, _Mapping]] = ..., post: _Optional[_Union[_conversations_pb2.Post, _Mapping]] = ..., activity: _Optional[_Union[_conversations_pb2.PostActivity, _Mapping]] = ..., counts: _Optional[_Union[Event.Counts, _Mapping]] = ...) -> None: ...
    class PostCreated(_message.Message):
        __slots__ = ("post", "activity", "counts")
        POST_FIELD_NUMBER: _ClassVar[int]
        ACTIVITY_FIELD_NUMBER: _ClassVar[int]
        COUNTS_FIELD_NUMBER: _ClassVar[int]
        post: _conversations_pb2.Post
        activity: _conversations_pb2.PostActivity
        counts: Event.Counts
        def __init__(self, post: _Optional[_Union[_conversations_pb2.Post, _Mapping]] = ..., activity: _Optional[_Union[_conversations_pb2.PostActivity, _Mapping]] = ..., counts: _Optional[_Union[Event.Counts, _Mapping]] = ...) -> None: ...
    class PostEdited(_message.Message):
        __slots__ = ("post", "activity")
        POST_FIELD_NUMBER: _ClassVar[int]
        ACTIVITY_FIELD_NUMBER: _ClassVar[int]
        post: _conversations_pb2.Post
        activity: _conversations_pb2.PostActivity
        def __init__(self, post: _Optional[_Union[_conversations_pb2.Post, _Mapping]] = ..., activity: _Optional[_Union[_conversations_pb2.PostActivity, _Mapping]] = ...) -> None: ...
    class PostDeleted(_message.Message):
        __slots__ = ("post", "counts")
        POST_FIELD_NUMBER: _ClassVar[int]
        COUNTS_FIELD_NUMBER: _ClassVar[int]
        post: _refs_pb2.PostRef
        counts: Event.Counts
        def __init__(self, post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., counts: _Optional[_Union[Event.Counts, _Mapping]] = ...) -> None: ...
    class ReactionChanged(_message.Message):
        __slots__ = ("post", "activity")
        POST_FIELD_NUMBER: _ClassVar[int]
        ACTIVITY_FIELD_NUMBER: _ClassVar[int]
        post: _conversations_pb2.Post
        activity: _conversations_pb2.PostActivity
        def __init__(self, post: _Optional[_Union[_conversations_pb2.Post, _Mapping]] = ..., activity: _Optional[_Union[_conversations_pb2.PostActivity, _Mapping]] = ...) -> None: ...
    class ChannelRead(_message.Message):
        __slots__ = ("read_through", "counts")
        READ_THROUGH_FIELD_NUMBER: _ClassVar[int]
        COUNTS_FIELD_NUMBER: _ClassVar[int]
        read_through: _refs_pb2.PostRef
        counts: Event.Counts
        def __init__(self, read_through: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., counts: _Optional[_Union[Event.Counts, _Mapping]] = ...) -> None: ...
    class ThreadRead(_message.Message):
        __slots__ = ("read_through", "counts")
        READ_THROUGH_FIELD_NUMBER: _ClassVar[int]
        COUNTS_FIELD_NUMBER: _ClassVar[int]
        read_through: _refs_pb2.PostRef
        counts: Event.Counts
        def __init__(self, read_through: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., counts: _Optional[_Union[Event.Counts, _Mapping]] = ...) -> None: ...
    class ChannelPresent(_message.Message):
        __slots__ = ("present",)
        PRESENT_FIELD_NUMBER: _ClassVar[int]
        present: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.Presence]
        def __init__(self, present: _Optional[_Iterable[_Union[_conversations_pb2.Presence, _Mapping]]] = ...) -> None: ...
    class ChannelStatus(_message.Message):
        __slots__ = ("status",)
        STATUS_FIELD_NUMBER: _ClassVar[int]
        status: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.StatusLine]
        def __init__(self, status: _Optional[_Iterable[_Union[_conversations_pb2.StatusLine, _Mapping]]] = ...) -> None: ...
    class QuestionUpdated(_message.Message):
        __slots__ = ("post", "question")
        POST_FIELD_NUMBER: _ClassVar[int]
        QUESTION_FIELD_NUMBER: _ClassVar[int]
        post: _conversations_pb2.Post
        question: _terminals_pb2.Question
        def __init__(self, post: _Optional[_Union[_conversations_pb2.Post, _Mapping]] = ..., question: _Optional[_Union[_terminals_pb2.Question, _Mapping]] = ...) -> None: ...
    class PermissionUpdated(_message.Message):
        __slots__ = ("post", "permission")
        POST_FIELD_NUMBER: _ClassVar[int]
        PERMISSION_FIELD_NUMBER: _ClassVar[int]
        post: _conversations_pb2.Post
        permission: _permissions_pb2.Permission
        def __init__(self, post: _Optional[_Union[_conversations_pb2.Post, _Mapping]] = ..., permission: _Optional[_Union[_permissions_pb2.Permission, _Mapping]] = ...) -> None: ...
    class ThreadUpdated(_message.Message):
        __slots__ = ("thread",)
        THREAD_FIELD_NUMBER: _ClassVar[int]
        thread: _conversations_pb2.Thread
        def __init__(self, thread: _Optional[_Union[_conversations_pb2.Thread, _Mapping]] = ...) -> None: ...
    class FollowUpdated(_message.Message):
        __slots__ = ("root", "follow")
        ROOT_FIELD_NUMBER: _ClassVar[int]
        FOLLOW_FIELD_NUMBER: _ClassVar[int]
        root: _refs_pb2.PostRef
        follow: _attention_pb2.Follow
        def __init__(self, root: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., follow: _Optional[_Union[_attention_pb2.Follow, _Mapping]] = ...) -> None: ...
    class PinAdded(_message.Message):
        __slots__ = ("post", "pin")
        POST_FIELD_NUMBER: _ClassVar[int]
        PIN_FIELD_NUMBER: _ClassVar[int]
        post: _refs_pb2.PostRef
        pin: _conversations_pb2.PostPin
        def __init__(self, post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., pin: _Optional[_Union[_conversations_pb2.PostPin, _Mapping]] = ...) -> None: ...
    class PinRemoved(_message.Message):
        __slots__ = ("post",)
        POST_FIELD_NUMBER: _ClassVar[int]
        post: _refs_pb2.PostRef
        def __init__(self, post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ...) -> None: ...
    class ChannelUpdated(_message.Message):
        __slots__ = ("channel",)
        CHANNEL_FIELD_NUMBER: _ClassVar[int]
        channel: _conversations_pb2.Channel
        def __init__(self, channel: _Optional[_Union[_conversations_pb2.Channel, _Mapping]] = ...) -> None: ...
    class ChannelArchived(_message.Message):
        __slots__ = ("channel",)
        CHANNEL_FIELD_NUMBER: _ClassVar[int]
        channel: _conversations_pb2.Channel
        def __init__(self, channel: _Optional[_Union[_conversations_pb2.Channel, _Mapping]] = ...) -> None: ...
    class ChannelRestored(_message.Message):
        __slots__ = ("channel",)
        CHANNEL_FIELD_NUMBER: _ClassVar[int]
        channel: _conversations_pb2.Channel
        def __init__(self, channel: _Optional[_Union[_conversations_pb2.Channel, _Mapping]] = ...) -> None: ...
    class ChannelMembers(_message.Message):
        __slots__ = ("member", "joined")
        MEMBER_FIELD_NUMBER: _ClassVar[int]
        JOINED_FIELD_NUMBER: _ClassVar[int]
        member: _refs_pb2.MemberRef
        joined: bool
        def __init__(self, member: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., joined: _Optional[bool] = ...) -> None: ...
    class GroupUpdated(_message.Message):
        __slots__ = ("group", "now")
        GROUP_FIELD_NUMBER: _ClassVar[int]
        NOW_FIELD_NUMBER: _ClassVar[int]
        group: _refs_pb2.GroupRef
        now: _conversations_pb2.Group
        def __init__(self, group: _Optional[_Union[_refs_pb2.GroupRef, _Mapping]] = ..., now: _Optional[_Union[_conversations_pb2.Group, _Mapping]] = ...) -> None: ...
    class CallStarted(_message.Message):
        __slots__ = ("call",)
        CALL_FIELD_NUMBER: _ClassVar[int]
        call: _calls_pb2.Call
        def __init__(self, call: _Optional[_Union[_calls_pb2.Call, _Mapping]] = ...) -> None: ...
    class CallUpdated(_message.Message):
        __slots__ = ("call",)
        CALL_FIELD_NUMBER: _ClassVar[int]
        call: _calls_pb2.Call
        def __init__(self, call: _Optional[_Union[_calls_pb2.Call, _Mapping]] = ...) -> None: ...
    class CallEnded(_message.Message):
        __slots__ = ("call",)
        CALL_FIELD_NUMBER: _ClassVar[int]
        call: _calls_pb2.Call
        def __init__(self, call: _Optional[_Union[_calls_pb2.Call, _Mapping]] = ...) -> None: ...
    class MemberCreated(_message.Message):
        __slots__ = ("member", "now")
        MEMBER_FIELD_NUMBER: _ClassVar[int]
        NOW_FIELD_NUMBER: _ClassVar[int]
        member: _refs_pb2.MemberRef
        now: _people_pb2.Member
        def __init__(self, member: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., now: _Optional[_Union[_people_pb2.Member, _Mapping]] = ...) -> None: ...
    class MemberUpdated(_message.Message):
        __slots__ = ("member", "now")
        MEMBER_FIELD_NUMBER: _ClassVar[int]
        NOW_FIELD_NUMBER: _ClassVar[int]
        member: _refs_pb2.MemberRef
        now: _people_pb2.Member
        def __init__(self, member: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., now: _Optional[_Union[_people_pb2.Member, _Mapping]] = ...) -> None: ...
    class RunUpdated(_message.Message):
        __slots__ = ("run",)
        RUN_FIELD_NUMBER: _ClassVar[int]
        run: _agents_pb2.Run
        def __init__(self, run: _Optional[_Union[_agents_pb2.Run, _Mapping]] = ...) -> None: ...
    class RunEvents(_message.Message):
        __slots__ = ("run", "events")
        RUN_FIELD_NUMBER: _ClassVar[int]
        EVENTS_FIELD_NUMBER: _ClassVar[int]
        run: _refs_pb2.RunRef
        events: _containers.RepeatedCompositeFieldContainer[_traces_pb2.RunEvent]
        def __init__(self, run: _Optional[_Union[_refs_pb2.RunRef, _Mapping]] = ..., events: _Optional[_Iterable[_Union[_traces_pb2.RunEvent, _Mapping]]] = ...) -> None: ...
    class AgentUpdated(_message.Message):
        __slots__ = ("agent",)
        AGENT_FIELD_NUMBER: _ClassVar[int]
        agent: _agents_pb2.Agent
        def __init__(self, agent: _Optional[_Union[_agents_pb2.Agent, _Mapping]] = ...) -> None: ...
    class JobUpdated(_message.Message):
        __slots__ = ("job",)
        JOB_FIELD_NUMBER: _ClassVar[int]
        job: _jobs_pb2.Job
        def __init__(self, job: _Optional[_Union[_jobs_pb2.Job, _Mapping]] = ...) -> None: ...
    class WorkUpdated(_message.Message):
        __slots__ = ("agent", "work")
        AGENT_FIELD_NUMBER: _ClassVar[int]
        WORK_FIELD_NUMBER: _ClassVar[int]
        agent: _refs_pb2.MemberRef
        work: _containers.RepeatedCompositeFieldContainer[_agents_pb2.AtWork]
        def __init__(self, agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., work: _Optional[_Iterable[_Union[_agents_pb2.AtWork, _Mapping]]] = ...) -> None: ...
    class NodeUpdated(_message.Message):
        __slots__ = ("node", "now")
        NODE_FIELD_NUMBER: _ClassVar[int]
        NOW_FIELD_NUMBER: _ClassVar[int]
        node: _refs_pb2.NodeRef
        now: _nodes_pb2.Node
        def __init__(self, node: _Optional[_Union[_refs_pb2.NodeRef, _Mapping]] = ..., now: _Optional[_Union[_nodes_pb2.Node, _Mapping]] = ...) -> None: ...
    class ExtensionUpdated(_message.Message):
        __slots__ = ("extension", "change", "by")
        class Change(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
            __slots__ = ()
            CHANGE_UNSPECIFIED: _ClassVar[Event.ExtensionUpdated.Change]
            CHANGE_ADDED: _ClassVar[Event.ExtensionUpdated.Change]
            CHANGE_CHANGED: _ClassVar[Event.ExtensionUpdated.Change]
            CHANGE_REMOVED: _ClassVar[Event.ExtensionUpdated.Change]
            CHANGE_GRANTED: _ClassVar[Event.ExtensionUpdated.Change]
            CHANGE_REVOKED: _ClassVar[Event.ExtensionUpdated.Change]
            CHANGE_INSTALLED: _ClassVar[Event.ExtensionUpdated.Change]
            CHANGE_UNINSTALLED: _ClassVar[Event.ExtensionUpdated.Change]
            CHANGE_SIGNED_IN: _ClassVar[Event.ExtensionUpdated.Change]
        CHANGE_UNSPECIFIED: Event.ExtensionUpdated.Change
        CHANGE_ADDED: Event.ExtensionUpdated.Change
        CHANGE_CHANGED: Event.ExtensionUpdated.Change
        CHANGE_REMOVED: Event.ExtensionUpdated.Change
        CHANGE_GRANTED: Event.ExtensionUpdated.Change
        CHANGE_REVOKED: Event.ExtensionUpdated.Change
        CHANGE_INSTALLED: Event.ExtensionUpdated.Change
        CHANGE_UNINSTALLED: Event.ExtensionUpdated.Change
        CHANGE_SIGNED_IN: Event.ExtensionUpdated.Change
        EXTENSION_FIELD_NUMBER: _ClassVar[int]
        CHANGE_FIELD_NUMBER: _ClassVar[int]
        BY_FIELD_NUMBER: _ClassVar[int]
        extension: _refs_pb2.ExtensionRef
        change: Event.ExtensionUpdated.Change
        by: _refs_pb2.MemberRef
        def __init__(self, extension: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., change: _Optional[_Union[Event.ExtensionUpdated.Change, str]] = ..., by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ...) -> None: ...
    class ItemCreated(_message.Message):
        __slots__ = ("initiative", "project", "epic", "task")
        INITIATIVE_FIELD_NUMBER: _ClassVar[int]
        PROJECT_FIELD_NUMBER: _ClassVar[int]
        EPIC_FIELD_NUMBER: _ClassVar[int]
        TASK_FIELD_NUMBER: _ClassVar[int]
        initiative: _projects_pb2.Initiative
        project: _projects_pb2.Project
        epic: _projects_pb2.Epic
        task: _projects_pb2.Task
        def __init__(self, initiative: _Optional[_Union[_projects_pb2.Initiative, _Mapping]] = ..., project: _Optional[_Union[_projects_pb2.Project, _Mapping]] = ..., epic: _Optional[_Union[_projects_pb2.Epic, _Mapping]] = ..., task: _Optional[_Union[_projects_pb2.Task, _Mapping]] = ...) -> None: ...
    class ItemUpdated(_message.Message):
        __slots__ = ("initiative", "project", "epic", "task")
        INITIATIVE_FIELD_NUMBER: _ClassVar[int]
        PROJECT_FIELD_NUMBER: _ClassVar[int]
        EPIC_FIELD_NUMBER: _ClassVar[int]
        TASK_FIELD_NUMBER: _ClassVar[int]
        initiative: _projects_pb2.Initiative
        project: _projects_pb2.Project
        epic: _projects_pb2.Epic
        task: _projects_pb2.Task
        def __init__(self, initiative: _Optional[_Union[_projects_pb2.Initiative, _Mapping]] = ..., project: _Optional[_Union[_projects_pb2.Project, _Mapping]] = ..., epic: _Optional[_Union[_projects_pb2.Epic, _Mapping]] = ..., task: _Optional[_Union[_projects_pb2.Task, _Mapping]] = ...) -> None: ...
    class ItemMoved(_message.Message):
        __slots__ = ("move", "initiative", "project", "epic", "task")
        MOVE_FIELD_NUMBER: _ClassVar[int]
        INITIATIVE_FIELD_NUMBER: _ClassVar[int]
        PROJECT_FIELD_NUMBER: _ClassVar[int]
        EPIC_FIELD_NUMBER: _ClassVar[int]
        TASK_FIELD_NUMBER: _ClassVar[int]
        move: _projects_pb2.Move
        initiative: _projects_pb2.Initiative
        project: _projects_pb2.Project
        epic: _projects_pb2.Epic
        task: _projects_pb2.Task
        def __init__(self, move: _Optional[_Union[_projects_pb2.Move, _Mapping]] = ..., initiative: _Optional[_Union[_projects_pb2.Initiative, _Mapping]] = ..., project: _Optional[_Union[_projects_pb2.Project, _Mapping]] = ..., epic: _Optional[_Union[_projects_pb2.Epic, _Mapping]] = ..., task: _Optional[_Union[_projects_pb2.Task, _Mapping]] = ...) -> None: ...
    class ProjectUpdated(_message.Message):
        __slots__ = ("projects",)
        PROJECTS_FIELD_NUMBER: _ClassVar[int]
        projects: _containers.RepeatedCompositeFieldContainer[_projects_pb2.Project]
        def __init__(self, projects: _Optional[_Iterable[_Union[_projects_pb2.Project, _Mapping]]] = ...) -> None: ...
    class ProjectArchived(_message.Message):
        __slots__ = ("project", "projects")
        PROJECT_FIELD_NUMBER: _ClassVar[int]
        PROJECTS_FIELD_NUMBER: _ClassVar[int]
        project: _projects_pb2.Project
        projects: _containers.RepeatedCompositeFieldContainer[_projects_pb2.Project]
        def __init__(self, project: _Optional[_Union[_projects_pb2.Project, _Mapping]] = ..., projects: _Optional[_Iterable[_Union[_projects_pb2.Project, _Mapping]]] = ...) -> None: ...
    class ProjectRestored(_message.Message):
        __slots__ = ("project", "projects")
        PROJECT_FIELD_NUMBER: _ClassVar[int]
        PROJECTS_FIELD_NUMBER: _ClassVar[int]
        project: _projects_pb2.Project
        projects: _containers.RepeatedCompositeFieldContainer[_projects_pb2.Project]
        def __init__(self, project: _Optional[_Union[_projects_pb2.Project, _Mapping]] = ..., projects: _Optional[_Iterable[_Union[_projects_pb2.Project, _Mapping]]] = ...) -> None: ...
    class NeedsYouChanged(_message.Message):
        __slots__ = ("items", "records", "asked")
        ITEMS_FIELD_NUMBER: _ClassVar[int]
        RECORDS_FIELD_NUMBER: _ClassVar[int]
        ASKED_FIELD_NUMBER: _ClassVar[int]
        items: _containers.RepeatedCompositeFieldContainer[_attention_pb2.NeedsYouItem]
        records: _containers.RepeatedCompositeFieldContainer[_attention_pb2.NeedRecord]
        asked: _containers.RepeatedCompositeFieldContainer[_attention_pb2.AskedItem]
        def __init__(self, items: _Optional[_Iterable[_Union[_attention_pb2.NeedsYouItem, _Mapping]]] = ..., records: _Optional[_Iterable[_Union[_attention_pb2.NeedRecord, _Mapping]]] = ..., asked: _Optional[_Iterable[_Union[_attention_pb2.AskedItem, _Mapping]]] = ...) -> None: ...
    class TodayUpdated(_message.Message):
        __slots__ = ("sections",)
        SECTIONS_FIELD_NUMBER: _ClassVar[int]
        sections: _containers.RepeatedScalarFieldContainer[str]
        def __init__(self, sections: _Optional[_Iterable[str]] = ...) -> None: ...
    class ApprovalCreated(_message.Message):
        __slots__ = ("approval",)
        APPROVAL_FIELD_NUMBER: _ClassVar[int]
        approval: _approvals_pb2.Approval
        def __init__(self, approval: _Optional[_Union[_approvals_pb2.Approval, _Mapping]] = ...) -> None: ...
    class ApprovalUpdated(_message.Message):
        __slots__ = ("approval",)
        APPROVAL_FIELD_NUMBER: _ClassVar[int]
        approval: _approvals_pb2.Approval
        def __init__(self, approval: _Optional[_Union[_approvals_pb2.Approval, _Mapping]] = ...) -> None: ...
    class LayoutUpdated(_message.Message):
        __slots__ = ("layout",)
        LAYOUT_FIELD_NUMBER: _ClassVar[int]
        layout: _panes_pb2.PaneLayout
        def __init__(self, layout: _Optional[_Union[_panes_pb2.PaneLayout, _Mapping]] = ...) -> None: ...
    class PaneControlled(_message.Message):
        __slots__ = ("pane", "machine", "extension", "by", "device", "until", "reason")
        PANE_FIELD_NUMBER: _ClassVar[int]
        MACHINE_FIELD_NUMBER: _ClassVar[int]
        EXTENSION_FIELD_NUMBER: _ClassVar[int]
        BY_FIELD_NUMBER: _ClassVar[int]
        DEVICE_FIELD_NUMBER: _ClassVar[int]
        UNTIL_FIELD_NUMBER: _ClassVar[int]
        REASON_FIELD_NUMBER: _ClassVar[int]
        pane: _refs_pb2.PaneRef
        machine: _refs_pb2.MachineRef
        extension: _refs_pb2.ExtensionRef
        by: _refs_pb2.MemberRef
        device: _refs_pb2.DeviceRef
        until: _timestamp_pb2.Timestamp
        reason: str
        def __init__(self, pane: _Optional[_Union[_refs_pb2.PaneRef, _Mapping]] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., extension: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., device: _Optional[_Union[_refs_pb2.DeviceRef, _Mapping]] = ..., until: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., reason: _Optional[str] = ...) -> None: ...
    class ConfigUpdated(_message.Message):
        __slots__ = ("config",)
        CONFIG_FIELD_NUMBER: _ClassVar[int]
        config: _config_pb2.Config
        def __init__(self, config: _Optional[_Union[_config_pb2.Config, _Mapping]] = ...) -> None: ...
    class ThemesUpdated(_message.Message):
        __slots__ = ("version",)
        VERSION_FIELD_NUMBER: _ClassVar[int]
        version: int
        def __init__(self, version: _Optional[int] = ...) -> None: ...
    class DeviceUpdated(_message.Message):
        __slots__ = ("device",)
        DEVICE_FIELD_NUMBER: _ClassVar[int]
        device: _refs_pb2.DeviceRef
        def __init__(self, device: _Optional[_Union[_refs_pb2.DeviceRef, _Mapping]] = ...) -> None: ...
    ID_FIELD_NUMBER: _ClassVar[int]
    TIME_FIELD_NUMBER: _ClassVar[int]
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    IN_THREAD_FIELD_NUMBER: _ClassVar[int]
    POST_CREATED_FIELD_NUMBER: _ClassVar[int]
    POST_EDITED_FIELD_NUMBER: _ClassVar[int]
    POST_DELETED_FIELD_NUMBER: _ClassVar[int]
    REACTION_CHANGED_FIELD_NUMBER: _ClassVar[int]
    QUESTION_UPDATED_FIELD_NUMBER: _ClassVar[int]
    PERMISSION_UPDATED_FIELD_NUMBER: _ClassVar[int]
    FOLLOW_UPDATED_FIELD_NUMBER: _ClassVar[int]
    PIN_ADDED_FIELD_NUMBER: _ClassVar[int]
    PIN_REMOVED_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_UPDATED_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_RESTORED_FIELD_NUMBER: _ClassVar[int]
    MEMBER_CREATED_FIELD_NUMBER: _ClassVar[int]
    MEMBER_UPDATED_FIELD_NUMBER: _ClassVar[int]
    RUN_UPDATED_FIELD_NUMBER: _ClassVar[int]
    AGENT_UPDATED_FIELD_NUMBER: _ClassVar[int]
    JOB_UPDATED_FIELD_NUMBER: _ClassVar[int]
    WORK_UPDATED_FIELD_NUMBER: _ClassVar[int]
    NODE_UPDATED_FIELD_NUMBER: _ClassVar[int]
    EXTENSION_UPDATED_FIELD_NUMBER: _ClassVar[int]
    ITEM_CREATED_FIELD_NUMBER: _ClassVar[int]
    ITEM_UPDATED_FIELD_NUMBER: _ClassVar[int]
    ITEM_MOVED_FIELD_NUMBER: _ClassVar[int]
    PROJECT_UPDATED_FIELD_NUMBER: _ClassVar[int]
    PROJECT_ARCHIVED_FIELD_NUMBER: _ClassVar[int]
    PROJECT_RESTORED_FIELD_NUMBER: _ClassVar[int]
    NEEDS_YOU_CHANGED_FIELD_NUMBER: _ClassVar[int]
    TODAY_UPDATED_FIELD_NUMBER: _ClassVar[int]
    APPROVAL_CREATED_FIELD_NUMBER: _ClassVar[int]
    APPROVAL_UPDATED_FIELD_NUMBER: _ClassVar[int]
    LAYOUT_UPDATED_FIELD_NUMBER: _ClassVar[int]
    PANE_CONTROLLED_FIELD_NUMBER: _ClassVar[int]
    CONFIG_UPDATED_FIELD_NUMBER: _ClassVar[int]
    THEMES_UPDATED_FIELD_NUMBER: _ClassVar[int]
    DEVICE_UPDATED_FIELD_NUMBER: _ClassVar[int]
    CALL_STARTED_FIELD_NUMBER: _ClassVar[int]
    CALL_UPDATED_FIELD_NUMBER: _ClassVar[int]
    CALL_ENDED_FIELD_NUMBER: _ClassVar[int]
    RUN_EVENTS_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_CREATED_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_READ_FIELD_NUMBER: _ClassVar[int]
    THREAD_READ_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_PRESENT_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_ARCHIVED_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_STATUS_FIELD_NUMBER: _ClassVar[int]
    THREAD_UPDATED_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_MEMBERS_FIELD_NUMBER: _ClassVar[int]
    GROUP_UPDATED_FIELD_NUMBER: _ClassVar[int]
    id: str
    time: _timestamp_pb2.Timestamp
    workspace: _refs_pb2.WorkspaceRef
    channel: _refs_pb2.ChannelRef
    in_thread: _refs_pb2.PostRef
    post_created: Event.PostCreated
    post_edited: Event.PostEdited
    post_deleted: Event.PostDeleted
    reaction_changed: Event.ReactionChanged
    question_updated: Event.QuestionUpdated
    permission_updated: Event.PermissionUpdated
    follow_updated: Event.FollowUpdated
    pin_added: Event.PinAdded
    pin_removed: Event.PinRemoved
    channel_updated: Event.ChannelUpdated
    channel_restored: Event.ChannelRestored
    member_created: Event.MemberCreated
    member_updated: Event.MemberUpdated
    run_updated: Event.RunUpdated
    agent_updated: Event.AgentUpdated
    job_updated: Event.JobUpdated
    work_updated: Event.WorkUpdated
    node_updated: Event.NodeUpdated
    extension_updated: Event.ExtensionUpdated
    item_created: Event.ItemCreated
    item_updated: Event.ItemUpdated
    item_moved: Event.ItemMoved
    project_updated: Event.ProjectUpdated
    project_archived: Event.ProjectArchived
    project_restored: Event.ProjectRestored
    needs_you_changed: Event.NeedsYouChanged
    today_updated: Event.TodayUpdated
    approval_created: Event.ApprovalCreated
    approval_updated: Event.ApprovalUpdated
    layout_updated: Event.LayoutUpdated
    pane_controlled: Event.PaneControlled
    config_updated: Event.ConfigUpdated
    themes_updated: Event.ThemesUpdated
    device_updated: Event.DeviceUpdated
    call_started: Event.CallStarted
    call_updated: Event.CallUpdated
    call_ended: Event.CallEnded
    run_events: Event.RunEvents
    channel_created: Event.ChannelCreated
    channel_read: Event.ChannelRead
    thread_read: Event.ThreadRead
    channel_present: Event.ChannelPresent
    channel_archived: Event.ChannelArchived
    channel_status: Event.ChannelStatus
    thread_updated: Event.ThreadUpdated
    channel_members: Event.ChannelMembers
    group_updated: Event.GroupUpdated
    def __init__(self, id: _Optional[str] = ..., time: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ..., in_thread: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., post_created: _Optional[_Union[Event.PostCreated, _Mapping]] = ..., post_edited: _Optional[_Union[Event.PostEdited, _Mapping]] = ..., post_deleted: _Optional[_Union[Event.PostDeleted, _Mapping]] = ..., reaction_changed: _Optional[_Union[Event.ReactionChanged, _Mapping]] = ..., question_updated: _Optional[_Union[Event.QuestionUpdated, _Mapping]] = ..., permission_updated: _Optional[_Union[Event.PermissionUpdated, _Mapping]] = ..., follow_updated: _Optional[_Union[Event.FollowUpdated, _Mapping]] = ..., pin_added: _Optional[_Union[Event.PinAdded, _Mapping]] = ..., pin_removed: _Optional[_Union[Event.PinRemoved, _Mapping]] = ..., channel_updated: _Optional[_Union[Event.ChannelUpdated, _Mapping]] = ..., channel_restored: _Optional[_Union[Event.ChannelRestored, _Mapping]] = ..., member_created: _Optional[_Union[Event.MemberCreated, _Mapping]] = ..., member_updated: _Optional[_Union[Event.MemberUpdated, _Mapping]] = ..., run_updated: _Optional[_Union[Event.RunUpdated, _Mapping]] = ..., agent_updated: _Optional[_Union[Event.AgentUpdated, _Mapping]] = ..., job_updated: _Optional[_Union[Event.JobUpdated, _Mapping]] = ..., work_updated: _Optional[_Union[Event.WorkUpdated, _Mapping]] = ..., node_updated: _Optional[_Union[Event.NodeUpdated, _Mapping]] = ..., extension_updated: _Optional[_Union[Event.ExtensionUpdated, _Mapping]] = ..., item_created: _Optional[_Union[Event.ItemCreated, _Mapping]] = ..., item_updated: _Optional[_Union[Event.ItemUpdated, _Mapping]] = ..., item_moved: _Optional[_Union[Event.ItemMoved, _Mapping]] = ..., project_updated: _Optional[_Union[Event.ProjectUpdated, _Mapping]] = ..., project_archived: _Optional[_Union[Event.ProjectArchived, _Mapping]] = ..., project_restored: _Optional[_Union[Event.ProjectRestored, _Mapping]] = ..., needs_you_changed: _Optional[_Union[Event.NeedsYouChanged, _Mapping]] = ..., today_updated: _Optional[_Union[Event.TodayUpdated, _Mapping]] = ..., approval_created: _Optional[_Union[Event.ApprovalCreated, _Mapping]] = ..., approval_updated: _Optional[_Union[Event.ApprovalUpdated, _Mapping]] = ..., layout_updated: _Optional[_Union[Event.LayoutUpdated, _Mapping]] = ..., pane_controlled: _Optional[_Union[Event.PaneControlled, _Mapping]] = ..., config_updated: _Optional[_Union[Event.ConfigUpdated, _Mapping]] = ..., themes_updated: _Optional[_Union[Event.ThemesUpdated, _Mapping]] = ..., device_updated: _Optional[_Union[Event.DeviceUpdated, _Mapping]] = ..., call_started: _Optional[_Union[Event.CallStarted, _Mapping]] = ..., call_updated: _Optional[_Union[Event.CallUpdated, _Mapping]] = ..., call_ended: _Optional[_Union[Event.CallEnded, _Mapping]] = ..., run_events: _Optional[_Union[Event.RunEvents, _Mapping]] = ..., channel_created: _Optional[_Union[Event.ChannelCreated, _Mapping]] = ..., channel_read: _Optional[_Union[Event.ChannelRead, _Mapping]] = ..., thread_read: _Optional[_Union[Event.ThreadRead, _Mapping]] = ..., channel_present: _Optional[_Union[Event.ChannelPresent, _Mapping]] = ..., channel_archived: _Optional[_Union[Event.ChannelArchived, _Mapping]] = ..., channel_status: _Optional[_Union[Event.ChannelStatus, _Mapping]] = ..., thread_updated: _Optional[_Union[Event.ThreadUpdated, _Mapping]] = ..., channel_members: _Optional[_Union[Event.ChannelMembers, _Mapping]] = ..., group_updated: _Optional[_Union[Event.GroupUpdated, _Mapping]] = ...) -> None: ...
