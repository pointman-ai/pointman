from buf.validate import validate_pb2 as _validate_pb2
from google.protobuf import field_mask_pb2 as _field_mask_pb2
from google.type import date_pb2 as _date_pb2
from pointman.v1 import common_pb2 as _common_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from pointman.v1 import today_pb2 as _today_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class ListTodosRequest(_message.Message):
    __slots__ = ("tz", "day")
    TZ_FIELD_NUMBER: _ClassVar[int]
    DAY_FIELD_NUMBER: _ClassVar[int]
    tz: str
    day: _date_pb2.Date
    def __init__(self, tz: _Optional[str] = ..., day: _Optional[_Union[_date_pb2.Date, _Mapping]] = ...) -> None: ...

class ListTodosResponse(_message.Message):
    __slots__ = ("day", "open", "done")
    DAY_FIELD_NUMBER: _ClassVar[int]
    OPEN_FIELD_NUMBER: _ClassVar[int]
    DONE_FIELD_NUMBER: _ClassVar[int]
    day: _date_pb2.Date
    open: _containers.RepeatedCompositeFieldContainer[_today_pb2.Todo]
    done: _containers.RepeatedCompositeFieldContainer[_today_pb2.Todo]
    def __init__(self, day: _Optional[_Union[_date_pb2.Date, _Mapping]] = ..., open: _Optional[_Iterable[_Union[_today_pb2.Todo, _Mapping]]] = ..., done: _Optional[_Iterable[_Union[_today_pb2.Todo, _Mapping]]] = ...) -> None: ...

class CreateTodoRequest(_message.Message):
    __slots__ = ("todo", "after")
    TODO_FIELD_NUMBER: _ClassVar[int]
    AFTER_FIELD_NUMBER: _ClassVar[int]
    todo: _today_pb2.Todo
    after: _refs_pb2.TodoRef
    def __init__(self, todo: _Optional[_Union[_today_pb2.Todo, _Mapping]] = ..., after: _Optional[_Union[_refs_pb2.TodoRef, _Mapping]] = ...) -> None: ...

class CreateTodoResponse(_message.Message):
    __slots__ = ("todo",)
    TODO_FIELD_NUMBER: _ClassVar[int]
    todo: _today_pb2.Todo
    def __init__(self, todo: _Optional[_Union[_today_pb2.Todo, _Mapping]] = ...) -> None: ...

class UpdateTodoRequest(_message.Message):
    __slots__ = ("todo", "changes", "update_mask", "done", "before", "after")
    TODO_FIELD_NUMBER: _ClassVar[int]
    CHANGES_FIELD_NUMBER: _ClassVar[int]
    UPDATE_MASK_FIELD_NUMBER: _ClassVar[int]
    DONE_FIELD_NUMBER: _ClassVar[int]
    BEFORE_FIELD_NUMBER: _ClassVar[int]
    AFTER_FIELD_NUMBER: _ClassVar[int]
    todo: _refs_pb2.TodoRef
    changes: _today_pb2.Todo
    update_mask: _field_mask_pb2.FieldMask
    done: bool
    before: _refs_pb2.TodoRef
    after: _refs_pb2.TodoRef
    def __init__(self, todo: _Optional[_Union[_refs_pb2.TodoRef, _Mapping]] = ..., changes: _Optional[_Union[_today_pb2.Todo, _Mapping]] = ..., update_mask: _Optional[_Union[_field_mask_pb2.FieldMask, _Mapping]] = ..., done: _Optional[bool] = ..., before: _Optional[_Union[_refs_pb2.TodoRef, _Mapping]] = ..., after: _Optional[_Union[_refs_pb2.TodoRef, _Mapping]] = ...) -> None: ...

class UpdateTodoResponse(_message.Message):
    __slots__ = ("todo",)
    TODO_FIELD_NUMBER: _ClassVar[int]
    todo: _today_pb2.Todo
    def __init__(self, todo: _Optional[_Union[_today_pb2.Todo, _Mapping]] = ...) -> None: ...

class DeleteTodoRequest(_message.Message):
    __slots__ = ("todo",)
    TODO_FIELD_NUMBER: _ClassVar[int]
    todo: _refs_pb2.TodoRef
    def __init__(self, todo: _Optional[_Union[_refs_pb2.TodoRef, _Mapping]] = ...) -> None: ...

class DeleteTodoResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class ListTodoDaysRequest(_message.Message):
    __slots__ = ("tz", "page")
    TZ_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    tz: str
    page: _common_pb2.PageRequest
    def __init__(self, tz: _Optional[str] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListTodoDaysResponse(_message.Message):
    __slots__ = ("todo_days", "page")
    TODO_DAYS_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    todo_days: _containers.RepeatedCompositeFieldContainer[_today_pb2.TodoDay]
    page: _common_pb2.PageInfo
    def __init__(self, todo_days: _Optional[_Iterable[_Union[_today_pb2.TodoDay, _Mapping]]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class GetTodayRequest(_message.Message):
    __slots__ = ("workspace", "tz", "sections", "available")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    TZ_FIELD_NUMBER: _ClassVar[int]
    SECTIONS_FIELD_NUMBER: _ClassVar[int]
    AVAILABLE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    tz: str
    sections: _containers.RepeatedScalarFieldContainer[str]
    available: bool
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., tz: _Optional[str] = ..., sections: _Optional[_Iterable[str]] = ..., available: _Optional[bool] = ...) -> None: ...

class GetTodayResponse(_message.Message):
    __slots__ = ("today", "available", "linked")
    TODAY_FIELD_NUMBER: _ClassVar[int]
    AVAILABLE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    today: _today_pb2.Today
    available: _containers.RepeatedCompositeFieldContainer[_today_pb2.TodayAvailable]
    linked: _common_pb2.Linked
    def __init__(self, today: _Optional[_Union[_today_pb2.Today, _Mapping]] = ..., available: _Optional[_Iterable[_Union[_today_pb2.TodayAvailable, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class InputTodaySectionRequest(_message.Message):
    __slots__ = ("workspace", "today_section", "tz", "block", "input")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    TODAY_SECTION_FIELD_NUMBER: _ClassVar[int]
    TZ_FIELD_NUMBER: _ClassVar[int]
    BLOCK_FIELD_NUMBER: _ClassVar[int]
    INPUT_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    today_section: str
    tz: str
    block: str
    input: TodayInput
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., today_section: _Optional[str] = ..., tz: _Optional[str] = ..., block: _Optional[str] = ..., input: _Optional[_Union[TodayInput, _Mapping]] = ...) -> None: ...

class InputTodaySectionResponse(_message.Message):
    __slots__ = ("today_section", "linked")
    TODAY_SECTION_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    today_section: _today_pb2.TodaySection
    linked: _common_pb2.Linked
    def __init__(self, today_section: _Optional[_Union[_today_pb2.TodaySection, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class TodayInput(_message.Message):
    __slots__ = ("check", "uncheck", "add", "edit", "move", "delete", "swipe")
    class Row(_message.Message):
        __slots__ = ("item",)
        ITEM_FIELD_NUMBER: _ClassVar[int]
        item: str
        def __init__(self, item: _Optional[str] = ...) -> None: ...
    class Add(_message.Message):
        __slots__ = ("text", "after")
        TEXT_FIELD_NUMBER: _ClassVar[int]
        AFTER_FIELD_NUMBER: _ClassVar[int]
        text: str
        after: str
        def __init__(self, text: _Optional[str] = ..., after: _Optional[str] = ...) -> None: ...
    class Edit(_message.Message):
        __slots__ = ("item", "text")
        ITEM_FIELD_NUMBER: _ClassVar[int]
        TEXT_FIELD_NUMBER: _ClassVar[int]
        item: str
        text: str
        def __init__(self, item: _Optional[str] = ..., text: _Optional[str] = ...) -> None: ...
    class Move(_message.Message):
        __slots__ = ("item", "before", "after")
        ITEM_FIELD_NUMBER: _ClassVar[int]
        BEFORE_FIELD_NUMBER: _ClassVar[int]
        AFTER_FIELD_NUMBER: _ClassVar[int]
        item: str
        before: str
        after: str
        def __init__(self, item: _Optional[str] = ..., before: _Optional[str] = ..., after: _Optional[str] = ...) -> None: ...
    class Swipe(_message.Message):
        __slots__ = ("item", "action")
        ITEM_FIELD_NUMBER: _ClassVar[int]
        ACTION_FIELD_NUMBER: _ClassVar[int]
        item: str
        action: str
        def __init__(self, item: _Optional[str] = ..., action: _Optional[str] = ...) -> None: ...
    CHECK_FIELD_NUMBER: _ClassVar[int]
    UNCHECK_FIELD_NUMBER: _ClassVar[int]
    ADD_FIELD_NUMBER: _ClassVar[int]
    EDIT_FIELD_NUMBER: _ClassVar[int]
    MOVE_FIELD_NUMBER: _ClassVar[int]
    DELETE_FIELD_NUMBER: _ClassVar[int]
    SWIPE_FIELD_NUMBER: _ClassVar[int]
    check: TodayInput.Row
    uncheck: TodayInput.Row
    add: TodayInput.Add
    edit: TodayInput.Edit
    move: TodayInput.Move
    delete: TodayInput.Row
    swipe: TodayInput.Swipe
    def __init__(self, check: _Optional[_Union[TodayInput.Row, _Mapping]] = ..., uncheck: _Optional[_Union[TodayInput.Row, _Mapping]] = ..., add: _Optional[_Union[TodayInput.Add, _Mapping]] = ..., edit: _Optional[_Union[TodayInput.Edit, _Mapping]] = ..., move: _Optional[_Union[TodayInput.Move, _Mapping]] = ..., delete: _Optional[_Union[TodayInput.Row, _Mapping]] = ..., swipe: _Optional[_Union[TodayInput.Swipe, _Mapping]] = ...) -> None: ...
