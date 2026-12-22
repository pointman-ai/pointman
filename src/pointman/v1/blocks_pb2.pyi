import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.api import resource_pb2 as _resource_pb2
from google.protobuf import any_pb2 as _any_pb2
from google.protobuf import struct_pb2 as _struct_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from pointman.v1 import secrets_pb2 as _secrets_pb2
from pointman.v1 import traces_pb2 as _traces_pb2
from pointman.v1 import waterfall_pb2 as _waterfall_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class Tone(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    TONE_UNSPECIFIED: _ClassVar[Tone]
    TONE_NEUTRAL: _ClassVar[Tone]
    TONE_GOOD: _ClassVar[Tone]
    TONE_WARN: _ClassVar[Tone]
    TONE_BAD: _ClassVar[Tone]
    TONE_INFO: _ClassVar[Tone]
TONE_UNSPECIFIED: Tone
TONE_NEUTRAL: Tone
TONE_GOOD: Tone
TONE_WARN: Tone
TONE_BAD: Tone
TONE_INFO: Tone

class Block(_message.Message):
    __slots__ = ("id", "name", "text", "chart", "list", "files", "code", "layout", "ask", "spawn", "input", "view", "custom", "empty", "extension_answer")
    ID_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    CHART_FIELD_NUMBER: _ClassVar[int]
    LIST_FIELD_NUMBER: _ClassVar[int]
    FILES_FIELD_NUMBER: _ClassVar[int]
    CODE_FIELD_NUMBER: _ClassVar[int]
    LAYOUT_FIELD_NUMBER: _ClassVar[int]
    ASK_FIELD_NUMBER: _ClassVar[int]
    SPAWN_FIELD_NUMBER: _ClassVar[int]
    INPUT_FIELD_NUMBER: _ClassVar[int]
    VIEW_FIELD_NUMBER: _ClassVar[int]
    CUSTOM_FIELD_NUMBER: _ClassVar[int]
    EMPTY_FIELD_NUMBER: _ClassVar[int]
    EXTENSION_ANSWER_FIELD_NUMBER: _ClassVar[int]
    id: str
    name: str
    text: Text
    chart: Chart
    list: List
    files: Files
    code: Code
    layout: Layout
    ask: Ask
    spawn: Spawn
    input: Input
    view: View
    custom: Custom
    empty: Empty
    extension_answer: ExtensionAnswer
    def __init__(self, id: _Optional[str] = ..., name: _Optional[str] = ..., text: _Optional[_Union[Text, _Mapping]] = ..., chart: _Optional[_Union[Chart, _Mapping]] = ..., list: _Optional[_Union[List, _Mapping]] = ..., files: _Optional[_Union[Files, _Mapping]] = ..., code: _Optional[_Union[Code, _Mapping]] = ..., layout: _Optional[_Union[Layout, _Mapping]] = ..., ask: _Optional[_Union[Ask, _Mapping]] = ..., spawn: _Optional[_Union[Spawn, _Mapping]] = ..., input: _Optional[_Union[Input, _Mapping]] = ..., view: _Optional[_Union[View, _Mapping]] = ..., custom: _Optional[_Union[Custom, _Mapping]] = ..., empty: _Optional[_Union[Empty, _Mapping]] = ..., extension_answer: _Optional[_Union[ExtensionAnswer, _Mapping]] = ...) -> None: ...

class Text(_message.Message):
    __slots__ = ("markdown", "heading")
    class Heading(_message.Message):
        __slots__ = ("level", "subtitle")
        LEVEL_FIELD_NUMBER: _ClassVar[int]
        SUBTITLE_FIELD_NUMBER: _ClassVar[int]
        level: int
        subtitle: str
        def __init__(self, level: _Optional[int] = ..., subtitle: _Optional[str] = ...) -> None: ...
    MARKDOWN_FIELD_NUMBER: _ClassVar[int]
    HEADING_FIELD_NUMBER: _ClassVar[int]
    markdown: str
    heading: Text.Heading
    def __init__(self, markdown: _Optional[str] = ..., heading: _Optional[_Union[Text.Heading, _Mapping]] = ...) -> None: ...

class Chart(_message.Message):
    __slots__ = ("type", "title", "description", "data", "encoding", "palette", "options", "focus", "valence", "annotations", "tone", "link", "tap", "tooltip")
    class Type(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        TYPE_UNSPECIFIED: _ClassVar[Chart.Type]
        TYPE_TABLE: _ClassVar[Chart.Type]
        TYPE_LINE: _ClassVar[Chart.Type]
        TYPE_AREA: _ClassVar[Chart.Type]
        TYPE_BAR: _ClassVar[Chart.Type]
        TYPE_SCATTER: _ClassVar[Chart.Type]
        TYPE_PIE: _ClassVar[Chart.Type]
        TYPE_STAT: _ClassVar[Chart.Type]
        TYPE_HEATMAP: _ClassVar[Chart.Type]
    TYPE_UNSPECIFIED: Chart.Type
    TYPE_TABLE: Chart.Type
    TYPE_LINE: Chart.Type
    TYPE_AREA: Chart.Type
    TYPE_BAR: Chart.Type
    TYPE_SCATTER: Chart.Type
    TYPE_PIE: Chart.Type
    TYPE_STAT: Chart.Type
    TYPE_HEATMAP: Chart.Type
    class TimeUnit(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        TIME_UNIT_UNSPECIFIED: _ClassVar[Chart.TimeUnit]
        TIME_UNIT_YEAR: _ClassVar[Chart.TimeUnit]
        TIME_UNIT_QUARTER: _ClassVar[Chart.TimeUnit]
        TIME_UNIT_MONTH: _ClassVar[Chart.TimeUnit]
        TIME_UNIT_WEEK: _ClassVar[Chart.TimeUnit]
        TIME_UNIT_DAY: _ClassVar[Chart.TimeUnit]
        TIME_UNIT_HOUR: _ClassVar[Chart.TimeUnit]
        TIME_UNIT_MINUTE: _ClassVar[Chart.TimeUnit]
        TIME_UNIT_SECOND: _ClassVar[Chart.TimeUnit]
    TIME_UNIT_UNSPECIFIED: Chart.TimeUnit
    TIME_UNIT_YEAR: Chart.TimeUnit
    TIME_UNIT_QUARTER: Chart.TimeUnit
    TIME_UNIT_MONTH: Chart.TimeUnit
    TIME_UNIT_WEEK: Chart.TimeUnit
    TIME_UNIT_DAY: Chart.TimeUnit
    TIME_UNIT_HOUR: Chart.TimeUnit
    TIME_UNIT_MINUTE: Chart.TimeUnit
    TIME_UNIT_SECOND: Chart.TimeUnit
    class FieldType(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        FIELD_TYPE_UNSPECIFIED: _ClassVar[Chart.FieldType]
        FIELD_TYPE_NOMINAL: _ClassVar[Chart.FieldType]
        FIELD_TYPE_ORDINAL: _ClassVar[Chart.FieldType]
        FIELD_TYPE_QUANTITATIVE: _ClassVar[Chart.FieldType]
        FIELD_TYPE_TEMPORAL: _ClassVar[Chart.FieldType]
    FIELD_TYPE_UNSPECIFIED: Chart.FieldType
    FIELD_TYPE_NOMINAL: Chart.FieldType
    FIELD_TYPE_ORDINAL: Chart.FieldType
    FIELD_TYPE_QUANTITATIVE: Chart.FieldType
    FIELD_TYPE_TEMPORAL: Chart.FieldType
    class Palette(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        PALETTE_UNSPECIFIED: _ClassVar[Chart.Palette]
        PALETTE_CATEGORICAL: _ClassVar[Chart.Palette]
        PALETTE_SEQUENTIAL: _ClassVar[Chart.Palette]
        PALETTE_DIVERGING: _ClassVar[Chart.Palette]
    PALETTE_UNSPECIFIED: Chart.Palette
    PALETTE_CATEGORICAL: Chart.Palette
    PALETTE_SEQUENTIAL: Chart.Palette
    PALETTE_DIVERGING: Chart.Palette
    class Valence(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        VALENCE_UNSPECIFIED: _ClassVar[Chart.Valence]
        VALENCE_POSITIVE: _ClassVar[Chart.Valence]
        VALENCE_NEGATIVE: _ClassVar[Chart.Valence]
    VALENCE_UNSPECIFIED: Chart.Valence
    VALENCE_POSITIVE: Chart.Valence
    VALENCE_NEGATIVE: Chart.Valence
    class ValenceEntry(_message.Message):
        __slots__ = ("key", "value")
        KEY_FIELD_NUMBER: _ClassVar[int]
        VALUE_FIELD_NUMBER: _ClassVar[int]
        key: str
        value: Chart.Valence
        def __init__(self, key: _Optional[str] = ..., value: _Optional[_Union[Chart.Valence, str]] = ...) -> None: ...
    class Data(_message.Message):
        __slots__ = ("columns", "rows", "row_ids")
        COLUMNS_FIELD_NUMBER: _ClassVar[int]
        ROWS_FIELD_NUMBER: _ClassVar[int]
        ROW_IDS_FIELD_NUMBER: _ClassVar[int]
        columns: _containers.RepeatedScalarFieldContainer[str]
        rows: _containers.RepeatedCompositeFieldContainer[_struct_pb2.ListValue]
        row_ids: _containers.RepeatedScalarFieldContainer[str]
        def __init__(self, columns: _Optional[_Iterable[str]] = ..., rows: _Optional[_Iterable[_Union[_struct_pb2.ListValue, _Mapping]]] = ..., row_ids: _Optional[_Iterable[str]] = ...) -> None: ...
    class Channel(_message.Message):
        __slots__ = ("field", "type", "label", "format", "timezone", "time_unit")
        FIELD_FIELD_NUMBER: _ClassVar[int]
        TYPE_FIELD_NUMBER: _ClassVar[int]
        LABEL_FIELD_NUMBER: _ClassVar[int]
        FORMAT_FIELD_NUMBER: _ClassVar[int]
        TIMEZONE_FIELD_NUMBER: _ClassVar[int]
        TIME_UNIT_FIELD_NUMBER: _ClassVar[int]
        field: str
        type: Chart.FieldType
        label: str
        format: Chart.NumberFormat
        timezone: str
        time_unit: Chart.TimeUnit
        def __init__(self, field: _Optional[str] = ..., type: _Optional[_Union[Chart.FieldType, str]] = ..., label: _Optional[str] = ..., format: _Optional[_Union[Chart.NumberFormat, _Mapping]] = ..., timezone: _Optional[str] = ..., time_unit: _Optional[_Union[Chart.TimeUnit, str]] = ...) -> None: ...
    class NumberFormat(_message.Message):
        __slots__ = ("style", "currency", "notation", "minimum_fraction_digits", "maximum_fraction_digits", "unit")
        class Style(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
            __slots__ = ()
            STYLE_UNSPECIFIED: _ClassVar[Chart.NumberFormat.Style]
            STYLE_DECIMAL: _ClassVar[Chart.NumberFormat.Style]
            STYLE_CURRENCY: _ClassVar[Chart.NumberFormat.Style]
            STYLE_PERCENT: _ClassVar[Chart.NumberFormat.Style]
        STYLE_UNSPECIFIED: Chart.NumberFormat.Style
        STYLE_DECIMAL: Chart.NumberFormat.Style
        STYLE_CURRENCY: Chart.NumberFormat.Style
        STYLE_PERCENT: Chart.NumberFormat.Style
        class Notation(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
            __slots__ = ()
            NOTATION_UNSPECIFIED: _ClassVar[Chart.NumberFormat.Notation]
            NOTATION_STANDARD: _ClassVar[Chart.NumberFormat.Notation]
            NOTATION_COMPACT: _ClassVar[Chart.NumberFormat.Notation]
            NOTATION_SCIENTIFIC: _ClassVar[Chart.NumberFormat.Notation]
        NOTATION_UNSPECIFIED: Chart.NumberFormat.Notation
        NOTATION_STANDARD: Chart.NumberFormat.Notation
        NOTATION_COMPACT: Chart.NumberFormat.Notation
        NOTATION_SCIENTIFIC: Chart.NumberFormat.Notation
        STYLE_FIELD_NUMBER: _ClassVar[int]
        CURRENCY_FIELD_NUMBER: _ClassVar[int]
        NOTATION_FIELD_NUMBER: _ClassVar[int]
        MINIMUM_FRACTION_DIGITS_FIELD_NUMBER: _ClassVar[int]
        MAXIMUM_FRACTION_DIGITS_FIELD_NUMBER: _ClassVar[int]
        UNIT_FIELD_NUMBER: _ClassVar[int]
        style: Chart.NumberFormat.Style
        currency: str
        notation: Chart.NumberFormat.Notation
        minimum_fraction_digits: int
        maximum_fraction_digits: int
        unit: str
        def __init__(self, style: _Optional[_Union[Chart.NumberFormat.Style, str]] = ..., currency: _Optional[str] = ..., notation: _Optional[_Union[Chart.NumberFormat.Notation, str]] = ..., minimum_fraction_digits: _Optional[int] = ..., maximum_fraction_digits: _Optional[int] = ..., unit: _Optional[str] = ...) -> None: ...
    class Tooltip(_message.Message):
        __slots__ = ("enabled", "mode", "fields", "title")
        class Mode(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
            __slots__ = ()
            MODE_UNSPECIFIED: _ClassVar[Chart.Tooltip.Mode]
            MODE_POINT: _ClassVar[Chart.Tooltip.Mode]
            MODE_SHARED: _ClassVar[Chart.Tooltip.Mode]
        MODE_UNSPECIFIED: Chart.Tooltip.Mode
        MODE_POINT: Chart.Tooltip.Mode
        MODE_SHARED: Chart.Tooltip.Mode
        class Field(_message.Message):
            __slots__ = ("field", "label", "format")
            FIELD_FIELD_NUMBER: _ClassVar[int]
            LABEL_FIELD_NUMBER: _ClassVar[int]
            FORMAT_FIELD_NUMBER: _ClassVar[int]
            field: str
            label: str
            format: Chart.NumberFormat
            def __init__(self, field: _Optional[str] = ..., label: _Optional[str] = ..., format: _Optional[_Union[Chart.NumberFormat, _Mapping]] = ...) -> None: ...
        ENABLED_FIELD_NUMBER: _ClassVar[int]
        MODE_FIELD_NUMBER: _ClassVar[int]
        FIELDS_FIELD_NUMBER: _ClassVar[int]
        TITLE_FIELD_NUMBER: _ClassVar[int]
        enabled: bool
        mode: Chart.Tooltip.Mode
        fields: _containers.RepeatedCompositeFieldContainer[Chart.Tooltip.Field]
        title: str
        def __init__(self, enabled: _Optional[bool] = ..., mode: _Optional[_Union[Chart.Tooltip.Mode, str]] = ..., fields: _Optional[_Iterable[_Union[Chart.Tooltip.Field, _Mapping]]] = ..., title: _Optional[str] = ...) -> None: ...
    class Annotation(_message.Message):
        __slots__ = ("label", "x", "y", "series", "valence")
        LABEL_FIELD_NUMBER: _ClassVar[int]
        X_FIELD_NUMBER: _ClassVar[int]
        Y_FIELD_NUMBER: _ClassVar[int]
        SERIES_FIELD_NUMBER: _ClassVar[int]
        VALENCE_FIELD_NUMBER: _ClassVar[int]
        label: str
        x: _struct_pb2.Value
        y: _struct_pb2.Value
        series: str
        valence: Chart.Valence
        def __init__(self, label: _Optional[str] = ..., x: _Optional[_Union[_struct_pb2.Value, _Mapping]] = ..., y: _Optional[_Union[_struct_pb2.Value, _Mapping]] = ..., series: _Optional[str] = ..., valence: _Optional[_Union[Chart.Valence, str]] = ...) -> None: ...
    class Encoding(_message.Message):
        __slots__ = ("x", "y", "series", "size", "label", "x2", "z")
        X_FIELD_NUMBER: _ClassVar[int]
        Y_FIELD_NUMBER: _ClassVar[int]
        SERIES_FIELD_NUMBER: _ClassVar[int]
        SIZE_FIELD_NUMBER: _ClassVar[int]
        LABEL_FIELD_NUMBER: _ClassVar[int]
        X2_FIELD_NUMBER: _ClassVar[int]
        Z_FIELD_NUMBER: _ClassVar[int]
        x: Chart.Channel
        y: Chart.Channel
        series: Chart.Channel
        size: Chart.Channel
        label: Chart.Channel
        x2: Chart.Channel
        z: Chart.Channel
        def __init__(self, x: _Optional[_Union[Chart.Channel, _Mapping]] = ..., y: _Optional[_Union[Chart.Channel, _Mapping]] = ..., series: _Optional[_Union[Chart.Channel, _Mapping]] = ..., size: _Optional[_Union[Chart.Channel, _Mapping]] = ..., label: _Optional[_Union[Chart.Channel, _Mapping]] = ..., x2: _Optional[_Union[Chart.Channel, _Mapping]] = ..., z: _Optional[_Union[Chart.Channel, _Mapping]] = ...) -> None: ...
    class Options(_message.Message):
        __slots__ = ("stacked", "normalized", "grouped", "legend", "sorted_by", "descending", "max", "ring", "fill")
        STACKED_FIELD_NUMBER: _ClassVar[int]
        NORMALIZED_FIELD_NUMBER: _ClassVar[int]
        GROUPED_FIELD_NUMBER: _ClassVar[int]
        LEGEND_FIELD_NUMBER: _ClassVar[int]
        SORTED_BY_FIELD_NUMBER: _ClassVar[int]
        DESCENDING_FIELD_NUMBER: _ClassVar[int]
        MAX_FIELD_NUMBER: _ClassVar[int]
        RING_FIELD_NUMBER: _ClassVar[int]
        FILL_FIELD_NUMBER: _ClassVar[int]
        stacked: bool
        normalized: bool
        grouped: bool
        legend: bool
        sorted_by: str
        descending: bool
        max: float
        ring: bool
        fill: float
        def __init__(self, stacked: _Optional[bool] = ..., normalized: _Optional[bool] = ..., grouped: _Optional[bool] = ..., legend: _Optional[bool] = ..., sorted_by: _Optional[str] = ..., descending: _Optional[bool] = ..., max: _Optional[float] = ..., ring: _Optional[bool] = ..., fill: _Optional[float] = ...) -> None: ...
    TYPE_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    DESCRIPTION_FIELD_NUMBER: _ClassVar[int]
    DATA_FIELD_NUMBER: _ClassVar[int]
    ENCODING_FIELD_NUMBER: _ClassVar[int]
    PALETTE_FIELD_NUMBER: _ClassVar[int]
    OPTIONS_FIELD_NUMBER: _ClassVar[int]
    FOCUS_FIELD_NUMBER: _ClassVar[int]
    VALENCE_FIELD_NUMBER: _ClassVar[int]
    ANNOTATIONS_FIELD_NUMBER: _ClassVar[int]
    TONE_FIELD_NUMBER: _ClassVar[int]
    LINK_FIELD_NUMBER: _ClassVar[int]
    TAP_FIELD_NUMBER: _ClassVar[int]
    TOOLTIP_FIELD_NUMBER: _ClassVar[int]
    type: Chart.Type
    title: str
    description: str
    data: Chart.Data
    encoding: Chart.Encoding
    palette: Chart.Palette
    options: Chart.Options
    focus: _containers.RepeatedScalarFieldContainer[str]
    valence: _containers.ScalarMap[str, Chart.Valence]
    annotations: _containers.RepeatedCompositeFieldContainer[Chart.Annotation]
    tone: Tone
    link: str
    tap: bool
    tooltip: Chart.Tooltip
    def __init__(self, type: _Optional[_Union[Chart.Type, str]] = ..., title: _Optional[str] = ..., description: _Optional[str] = ..., data: _Optional[_Union[Chart.Data, _Mapping]] = ..., encoding: _Optional[_Union[Chart.Encoding, _Mapping]] = ..., palette: _Optional[_Union[Chart.Palette, str]] = ..., options: _Optional[_Union[Chart.Options, _Mapping]] = ..., focus: _Optional[_Iterable[str]] = ..., valence: _Optional[_Mapping[str, Chart.Valence]] = ..., annotations: _Optional[_Iterable[_Union[Chart.Annotation, _Mapping]]] = ..., tone: _Optional[_Union[Tone, str]] = ..., link: _Optional[str] = ..., tap: _Optional[bool] = ..., tooltip: _Optional[_Union[Chart.Tooltip, _Mapping]] = ...) -> None: ...

class List(_message.Message):
    __slots__ = ("style", "items", "limit", "tap", "more", "page")
    class Style(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STYLE_UNSPECIFIED: _ClassVar[List.Style]
        STYLE_ROWS: _ClassVar[List.Style]
        STYLE_CARDS: _ClassVar[List.Style]
        STYLE_LINES: _ClassVar[List.Style]
        STYLE_TIMELINE: _ClassVar[List.Style]
    STYLE_UNSPECIFIED: List.Style
    STYLE_ROWS: List.Style
    STYLE_CARDS: List.Style
    STYLE_LINES: List.Style
    STYLE_TIMELINE: List.Style
    class Item(_message.Message):
        __slots__ = ("id", "title", "subtitle", "markdown", "who", "at", "link", "badge", "icon", "tone", "context", "note", "swipe")
        ID_FIELD_NUMBER: _ClassVar[int]
        TITLE_FIELD_NUMBER: _ClassVar[int]
        SUBTITLE_FIELD_NUMBER: _ClassVar[int]
        MARKDOWN_FIELD_NUMBER: _ClassVar[int]
        WHO_FIELD_NUMBER: _ClassVar[int]
        AT_FIELD_NUMBER: _ClassVar[int]
        LINK_FIELD_NUMBER: _ClassVar[int]
        BADGE_FIELD_NUMBER: _ClassVar[int]
        ICON_FIELD_NUMBER: _ClassVar[int]
        TONE_FIELD_NUMBER: _ClassVar[int]
        CONTEXT_FIELD_NUMBER: _ClassVar[int]
        NOTE_FIELD_NUMBER: _ClassVar[int]
        SWIPE_FIELD_NUMBER: _ClassVar[int]
        id: str
        title: str
        subtitle: str
        markdown: str
        who: _refs_pb2.MemberRef
        at: _timestamp_pb2.Timestamp
        link: str
        badge: str
        icon: str
        tone: Tone
        context: str
        note: str
        swipe: _containers.RepeatedCompositeFieldContainer[Input.Actions.Button]
        def __init__(self, id: _Optional[str] = ..., title: _Optional[str] = ..., subtitle: _Optional[str] = ..., markdown: _Optional[str] = ..., who: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., link: _Optional[str] = ..., badge: _Optional[str] = ..., icon: _Optional[str] = ..., tone: _Optional[_Union[Tone, str]] = ..., context: _Optional[str] = ..., note: _Optional[str] = ..., swipe: _Optional[_Iterable[_Union[Input.Actions.Button, _Mapping]]] = ...) -> None: ...
    STYLE_FIELD_NUMBER: _ClassVar[int]
    ITEMS_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    TAP_FIELD_NUMBER: _ClassVar[int]
    MORE_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    style: List.Style
    items: _containers.RepeatedCompositeFieldContainer[List.Item]
    limit: int
    tap: bool
    more: bool
    page: int
    def __init__(self, style: _Optional[_Union[List.Style, str]] = ..., items: _Optional[_Iterable[_Union[List.Item, _Mapping]]] = ..., limit: _Optional[int] = ..., tap: _Optional[bool] = ..., more: _Optional[bool] = ..., page: _Optional[int] = ...) -> None: ...

class Files(_message.Message):
    __slots__ = ("files",)
    class FileRef(_message.Message):
        __slots__ = ("file", "version", "alt", "width", "height")
        FILE_FIELD_NUMBER: _ClassVar[int]
        VERSION_FIELD_NUMBER: _ClassVar[int]
        ALT_FIELD_NUMBER: _ClassVar[int]
        WIDTH_FIELD_NUMBER: _ClassVar[int]
        HEIGHT_FIELD_NUMBER: _ClassVar[int]
        file: _refs_pb2.FileRef
        version: _refs_pb2.FileVersionRef
        alt: str
        width: float
        height: float
        def __init__(self, file: _Optional[_Union[_refs_pb2.FileRef, _Mapping]] = ..., version: _Optional[_Union[_refs_pb2.FileVersionRef, _Mapping]] = ..., alt: _Optional[str] = ..., width: _Optional[float] = ..., height: _Optional[float] = ...) -> None: ...
    FILES_FIELD_NUMBER: _ClassVar[int]
    files: _containers.RepeatedCompositeFieldContainer[Files.FileRef]
    def __init__(self, files: _Optional[_Iterable[_Union[Files.FileRef, _Mapping]]] = ...) -> None: ...

class Code(_message.Message):
    __slots__ = ("source", "diff")
    class Source(_message.Message):
        __slots__ = ("text", "language", "path", "first_line", "from_line", "to_line")
        TEXT_FIELD_NUMBER: _ClassVar[int]
        LANGUAGE_FIELD_NUMBER: _ClassVar[int]
        PATH_FIELD_NUMBER: _ClassVar[int]
        FIRST_LINE_FIELD_NUMBER: _ClassVar[int]
        FROM_LINE_FIELD_NUMBER: _ClassVar[int]
        TO_LINE_FIELD_NUMBER: _ClassVar[int]
        text: str
        language: str
        path: str
        first_line: int
        from_line: int
        to_line: int
        def __init__(self, text: _Optional[str] = ..., language: _Optional[str] = ..., path: _Optional[str] = ..., first_line: _Optional[int] = ..., from_line: _Optional[int] = ..., to_line: _Optional[int] = ...) -> None: ...
    class Diff(_message.Message):
        __slots__ = ("files",)
        class FileDiff(_message.Message):
            __slots__ = ("path", "previous_path", "status", "additions", "deletions", "patch")
            PATH_FIELD_NUMBER: _ClassVar[int]
            PREVIOUS_PATH_FIELD_NUMBER: _ClassVar[int]
            STATUS_FIELD_NUMBER: _ClassVar[int]
            ADDITIONS_FIELD_NUMBER: _ClassVar[int]
            DELETIONS_FIELD_NUMBER: _ClassVar[int]
            PATCH_FIELD_NUMBER: _ClassVar[int]
            path: str
            previous_path: str
            status: str
            additions: int
            deletions: int
            patch: str
            def __init__(self, path: _Optional[str] = ..., previous_path: _Optional[str] = ..., status: _Optional[str] = ..., additions: _Optional[int] = ..., deletions: _Optional[int] = ..., patch: _Optional[str] = ...) -> None: ...
        FILES_FIELD_NUMBER: _ClassVar[int]
        files: _containers.RepeatedCompositeFieldContainer[Code.Diff.FileDiff]
        def __init__(self, files: _Optional[_Iterable[_Union[Code.Diff.FileDiff, _Mapping]]] = ...) -> None: ...
    SOURCE_FIELD_NUMBER: _ClassVar[int]
    DIFF_FIELD_NUMBER: _ClassVar[int]
    source: Code.Source
    diff: Code.Diff
    def __init__(self, source: _Optional[_Union[Code.Source, _Mapping]] = ..., diff: _Optional[_Union[Code.Diff, _Mapping]] = ...) -> None: ...

class Layout(_message.Message):
    __slots__ = ("stack", "tabs")
    class Stack(_message.Message):
        __slots__ = ("children", "horizontal", "gap")
        CHILDREN_FIELD_NUMBER: _ClassVar[int]
        HORIZONTAL_FIELD_NUMBER: _ClassVar[int]
        GAP_FIELD_NUMBER: _ClassVar[int]
        children: _containers.RepeatedCompositeFieldContainer[Block]
        horizontal: bool
        gap: float
        def __init__(self, children: _Optional[_Iterable[_Union[Block, _Mapping]]] = ..., horizontal: _Optional[bool] = ..., gap: _Optional[float] = ...) -> None: ...
    class Tabs(_message.Message):
        __slots__ = ("tabs", "selected")
        class Tab(_message.Message):
            __slots__ = ("id", "title", "children")
            ID_FIELD_NUMBER: _ClassVar[int]
            TITLE_FIELD_NUMBER: _ClassVar[int]
            CHILDREN_FIELD_NUMBER: _ClassVar[int]
            id: str
            title: str
            children: _containers.RepeatedCompositeFieldContainer[Block]
            def __init__(self, id: _Optional[str] = ..., title: _Optional[str] = ..., children: _Optional[_Iterable[_Union[Block, _Mapping]]] = ...) -> None: ...
        TABS_FIELD_NUMBER: _ClassVar[int]
        SELECTED_FIELD_NUMBER: _ClassVar[int]
        tabs: _containers.RepeatedCompositeFieldContainer[Layout.Tabs.Tab]
        selected: str
        def __init__(self, tabs: _Optional[_Iterable[_Union[Layout.Tabs.Tab, _Mapping]]] = ..., selected: _Optional[str] = ...) -> None: ...
    STACK_FIELD_NUMBER: _ClassVar[int]
    TABS_FIELD_NUMBER: _ClassVar[int]
    stack: Layout.Stack
    tabs: Layout.Tabs
    def __init__(self, stack: _Optional[_Union[Layout.Stack, _Mapping]] = ..., tabs: _Optional[_Union[Layout.Tabs, _Mapping]] = ...) -> None: ...

class Ask(_message.Message):
    __slots__ = ("state", "asker", "decides", "answer", "choice", "permission", "secret", "question")
    class State(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STATE_UNSPECIFIED: _ClassVar[Ask.State]
        STATE_OPEN: _ClassVar[Ask.State]
        STATE_ANSWERED: _ClassVar[Ask.State]
        STATE_SETTLED: _ClassVar[Ask.State]
        STATE_DECLINED: _ClassVar[Ask.State]
        STATE_GONE: _ClassVar[Ask.State]
    STATE_UNSPECIFIED: Ask.State
    STATE_OPEN: Ask.State
    STATE_ANSWERED: Ask.State
    STATE_SETTLED: Ask.State
    STATE_DECLINED: Ask.State
    STATE_GONE: Ask.State
    class Answer(_message.Message):
        __slots__ = ("by", "choice", "text", "at", "post", "how")
        class How(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
            __slots__ = ()
            HOW_UNSPECIFIED: _ClassVar[Ask.Answer.How]
            HOW_ANSWER: _ClassVar[Ask.Answer.How]
            HOW_ASKER: _ClassVar[Ask.Answer.How]
            HOW_REPLY: _ClassVar[Ask.Answer.How]
            HOW_ASKED_AGAIN: _ClassVar[Ask.Answer.How]
            HOW_MARKED: _ClassVar[Ask.Answer.How]
        HOW_UNSPECIFIED: Ask.Answer.How
        HOW_ANSWER: Ask.Answer.How
        HOW_ASKER: Ask.Answer.How
        HOW_REPLY: Ask.Answer.How
        HOW_ASKED_AGAIN: Ask.Answer.How
        HOW_MARKED: Ask.Answer.How
        BY_FIELD_NUMBER: _ClassVar[int]
        CHOICE_FIELD_NUMBER: _ClassVar[int]
        TEXT_FIELD_NUMBER: _ClassVar[int]
        AT_FIELD_NUMBER: _ClassVar[int]
        POST_FIELD_NUMBER: _ClassVar[int]
        HOW_FIELD_NUMBER: _ClassVar[int]
        by: _refs_pb2.MemberRef
        choice: int
        text: str
        at: _timestamp_pb2.Timestamp
        post: _refs_pb2.PostRef
        how: Ask.Answer.How
        def __init__(self, by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., choice: _Optional[int] = ..., text: _Optional[str] = ..., at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., how: _Optional[_Union[Ask.Answer.How, str]] = ...) -> None: ...
    class Choice(_message.Message):
        __slots__ = ("options", "pick", "sign_in")
        class SignIn(_message.Message):
            __slots__ = ("extension", "machine")
            EXTENSION_FIELD_NUMBER: _ClassVar[int]
            MACHINE_FIELD_NUMBER: _ClassVar[int]
            extension: _refs_pb2.ExtensionRef
            machine: _refs_pb2.MachineRef
            def __init__(self, extension: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ...) -> None: ...
        OPTIONS_FIELD_NUMBER: _ClassVar[int]
        PICK_FIELD_NUMBER: _ClassVar[int]
        SIGN_IN_FIELD_NUMBER: _ClassVar[int]
        options: _containers.RepeatedScalarFieldContainer[str]
        pick: int
        sign_in: Ask.Choice.SignIn
        def __init__(self, options: _Optional[_Iterable[str]] = ..., pick: _Optional[int] = ..., sign_in: _Optional[_Union[Ask.Choice.SignIn, _Mapping]] = ...) -> None: ...
    class Permission(_message.Message):
        __slots__ = ("rule", "list", "machine", "why", "result", "id", "file", "device")
        RULE_FIELD_NUMBER: _ClassVar[int]
        LIST_FIELD_NUMBER: _ClassVar[int]
        MACHINE_FIELD_NUMBER: _ClassVar[int]
        WHY_FIELD_NUMBER: _ClassVar[int]
        RESULT_FIELD_NUMBER: _ClassVar[int]
        ID_FIELD_NUMBER: _ClassVar[int]
        FILE_FIELD_NUMBER: _ClassVar[int]
        DEVICE_FIELD_NUMBER: _ClassVar[int]
        rule: str
        list: str
        machine: _refs_pb2.MachineRef
        why: str
        result: str
        id: str
        file: str
        device: str
        def __init__(self, rule: _Optional[str] = ..., list: _Optional[str] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., why: _Optional[str] = ..., result: _Optional[str] = ..., id: _Optional[str] = ..., file: _Optional[str] = ..., device: _Optional[str] = ...) -> None: ...
    class Secret(_message.Message):
        __slots__ = ("name", "why", "fields", "title")
        NAME_FIELD_NUMBER: _ClassVar[int]
        WHY_FIELD_NUMBER: _ClassVar[int]
        FIELDS_FIELD_NUMBER: _ClassVar[int]
        TITLE_FIELD_NUMBER: _ClassVar[int]
        name: str
        why: str
        fields: _containers.RepeatedCompositeFieldContainer[_secrets_pb2.SecretField]
        title: str
        def __init__(self, name: _Optional[str] = ..., why: _Optional[str] = ..., fields: _Optional[_Iterable[_Union[_secrets_pb2.SecretField, _Mapping]]] = ..., title: _Optional[str] = ...) -> None: ...
    class Question(_message.Message):
        __slots__ = ("text", "options", "id", "kind", "machine", "pane")
        class Kind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
            __slots__ = ()
            KIND_UNSPECIFIED: _ClassVar[Ask.Question.Kind]
            KIND_PERMISSION: _ClassVar[Ask.Question.Kind]
            KIND_QUESTION: _ClassVar[Ask.Question.Kind]
        KIND_UNSPECIFIED: Ask.Question.Kind
        KIND_PERMISSION: Ask.Question.Kind
        KIND_QUESTION: Ask.Question.Kind
        class Option(_message.Message):
            __slots__ = ("key", "label")
            KEY_FIELD_NUMBER: _ClassVar[int]
            LABEL_FIELD_NUMBER: _ClassVar[int]
            key: str
            label: str
            def __init__(self, key: _Optional[str] = ..., label: _Optional[str] = ...) -> None: ...
        TEXT_FIELD_NUMBER: _ClassVar[int]
        OPTIONS_FIELD_NUMBER: _ClassVar[int]
        ID_FIELD_NUMBER: _ClassVar[int]
        KIND_FIELD_NUMBER: _ClassVar[int]
        MACHINE_FIELD_NUMBER: _ClassVar[int]
        PANE_FIELD_NUMBER: _ClassVar[int]
        text: str
        options: _containers.RepeatedCompositeFieldContainer[Ask.Question.Option]
        id: str
        kind: Ask.Question.Kind
        machine: _refs_pb2.MachineRef
        pane: str
        def __init__(self, text: _Optional[str] = ..., options: _Optional[_Iterable[_Union[Ask.Question.Option, _Mapping]]] = ..., id: _Optional[str] = ..., kind: _Optional[_Union[Ask.Question.Kind, str]] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., pane: _Optional[str] = ...) -> None: ...
    STATE_FIELD_NUMBER: _ClassVar[int]
    ASKER_FIELD_NUMBER: _ClassVar[int]
    DECIDES_FIELD_NUMBER: _ClassVar[int]
    ANSWER_FIELD_NUMBER: _ClassVar[int]
    CHOICE_FIELD_NUMBER: _ClassVar[int]
    PERMISSION_FIELD_NUMBER: _ClassVar[int]
    SECRET_FIELD_NUMBER: _ClassVar[int]
    QUESTION_FIELD_NUMBER: _ClassVar[int]
    state: Ask.State
    asker: _refs_pb2.MemberRef
    decides: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
    answer: Ask.Answer
    choice: Ask.Choice
    permission: Ask.Permission
    secret: Ask.Secret
    question: Ask.Question
    def __init__(self, state: _Optional[_Union[Ask.State, str]] = ..., asker: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., decides: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ..., answer: _Optional[_Union[Ask.Answer, _Mapping]] = ..., choice: _Optional[_Union[Ask.Choice, _Mapping]] = ..., permission: _Optional[_Union[Ask.Permission, _Mapping]] = ..., secret: _Optional[_Union[Ask.Secret, _Mapping]] = ..., question: _Optional[_Union[Ask.Question, _Mapping]] = ...) -> None: ...

class Spawn(_message.Message):
    __slots__ = ("agent", "harness", "machine", "folder", "state", "task", "note", "label", "live")
    class State(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STATE_UNSPECIFIED: _ClassVar[Spawn.State]
        STATE_SPAWNING: _ClassVar[Spawn.State]
        STATE_READY: _ClassVar[Spawn.State]
        STATE_FAILED: _ClassVar[Spawn.State]
        STATE_DESPAWNED: _ClassVar[Spawn.State]
        STATE_SETUP: _ClassVar[Spawn.State]
    STATE_UNSPECIFIED: Spawn.State
    STATE_SPAWNING: Spawn.State
    STATE_READY: Spawn.State
    STATE_FAILED: Spawn.State
    STATE_DESPAWNED: Spawn.State
    STATE_SETUP: Spawn.State
    class Live(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        LIVE_UNSPECIFIED: _ClassVar[Spawn.Live]
        LIVE_WORKING: _ClassVar[Spawn.Live]
        LIVE_NEEDS_YOU: _ClassVar[Spawn.Live]
        LIVE_IDLE: _ClassVar[Spawn.Live]
        LIVE_ONLINE: _ClassVar[Spawn.Live]
        LIVE_OFFLINE: _ClassVar[Spawn.Live]
    LIVE_UNSPECIFIED: Spawn.Live
    LIVE_WORKING: Spawn.Live
    LIVE_NEEDS_YOU: Spawn.Live
    LIVE_IDLE: Spawn.Live
    LIVE_ONLINE: Spawn.Live
    LIVE_OFFLINE: Spawn.Live
    AGENT_FIELD_NUMBER: _ClassVar[int]
    HARNESS_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    FOLDER_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    TASK_FIELD_NUMBER: _ClassVar[int]
    NOTE_FIELD_NUMBER: _ClassVar[int]
    LABEL_FIELD_NUMBER: _ClassVar[int]
    LIVE_FIELD_NUMBER: _ClassVar[int]
    agent: _refs_pb2.MemberRef
    harness: str
    machine: _refs_pb2.MachineRef
    folder: str
    state: Spawn.State
    task: str
    note: str
    label: str
    live: Spawn.Live
    def __init__(self, agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., harness: _Optional[str] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., folder: _Optional[str] = ..., state: _Optional[_Union[Spawn.State, str]] = ..., task: _Optional[str] = ..., note: _Optional[str] = ..., label: _Optional[str] = ..., live: _Optional[_Union[Spawn.Live, str]] = ...) -> None: ...

class Input(_message.Message):
    __slots__ = ("checklist", "actions", "form", "credential")
    class Checklist(_message.Message):
        __slots__ = ("items", "add", "reorder", "placeholder")
        class Item(_message.Message):
            __slots__ = ("id", "text", "done", "link")
            ID_FIELD_NUMBER: _ClassVar[int]
            TEXT_FIELD_NUMBER: _ClassVar[int]
            DONE_FIELD_NUMBER: _ClassVar[int]
            LINK_FIELD_NUMBER: _ClassVar[int]
            id: str
            text: str
            done: bool
            link: str
            def __init__(self, id: _Optional[str] = ..., text: _Optional[str] = ..., done: _Optional[bool] = ..., link: _Optional[str] = ...) -> None: ...
        ITEMS_FIELD_NUMBER: _ClassVar[int]
        ADD_FIELD_NUMBER: _ClassVar[int]
        REORDER_FIELD_NUMBER: _ClassVar[int]
        PLACEHOLDER_FIELD_NUMBER: _ClassVar[int]
        items: _containers.RepeatedCompositeFieldContainer[Input.Checklist.Item]
        add: bool
        reorder: bool
        placeholder: str
        def __init__(self, items: _Optional[_Iterable[_Union[Input.Checklist.Item, _Mapping]]] = ..., add: _Optional[bool] = ..., reorder: _Optional[bool] = ..., placeholder: _Optional[str] = ...) -> None: ...
    class Actions(_message.Message):
        __slots__ = ("buttons",)
        class Button(_message.Message):
            __slots__ = ("id", "title", "tone", "confirm")
            ID_FIELD_NUMBER: _ClassVar[int]
            TITLE_FIELD_NUMBER: _ClassVar[int]
            TONE_FIELD_NUMBER: _ClassVar[int]
            CONFIRM_FIELD_NUMBER: _ClassVar[int]
            id: str
            title: str
            tone: Tone
            confirm: str
            def __init__(self, id: _Optional[str] = ..., title: _Optional[str] = ..., tone: _Optional[_Union[Tone, str]] = ..., confirm: _Optional[str] = ...) -> None: ...
        BUTTONS_FIELD_NUMBER: _ClassVar[int]
        buttons: _containers.RepeatedCompositeFieldContainer[Input.Actions.Button]
        def __init__(self, buttons: _Optional[_Iterable[_Union[Input.Actions.Button, _Mapping]]] = ...) -> None: ...
    class Form(_message.Message):
        __slots__ = ("fields", "submit")
        class Field(_message.Message):
            __slots__ = ("id", "kind", "label", "value", "choices")
            class Kind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
                __slots__ = ()
                KIND_UNSPECIFIED: _ClassVar[Input.Form.Field.Kind]
                KIND_TEXT: _ClassVar[Input.Form.Field.Kind]
                KIND_SECRET_REF: _ClassVar[Input.Form.Field.Kind]
                KIND_SELECT: _ClassVar[Input.Form.Field.Kind]
                KIND_TOGGLE: _ClassVar[Input.Form.Field.Kind]
                KIND_NUMBER: _ClassVar[Input.Form.Field.Kind]
            KIND_UNSPECIFIED: Input.Form.Field.Kind
            KIND_TEXT: Input.Form.Field.Kind
            KIND_SECRET_REF: Input.Form.Field.Kind
            KIND_SELECT: Input.Form.Field.Kind
            KIND_TOGGLE: Input.Form.Field.Kind
            KIND_NUMBER: Input.Form.Field.Kind
            ID_FIELD_NUMBER: _ClassVar[int]
            KIND_FIELD_NUMBER: _ClassVar[int]
            LABEL_FIELD_NUMBER: _ClassVar[int]
            VALUE_FIELD_NUMBER: _ClassVar[int]
            CHOICES_FIELD_NUMBER: _ClassVar[int]
            id: str
            kind: Input.Form.Field.Kind
            label: str
            value: str
            choices: _containers.RepeatedScalarFieldContainer[str]
            def __init__(self, id: _Optional[str] = ..., kind: _Optional[_Union[Input.Form.Field.Kind, str]] = ..., label: _Optional[str] = ..., value: _Optional[str] = ..., choices: _Optional[_Iterable[str]] = ...) -> None: ...
        FIELDS_FIELD_NUMBER: _ClassVar[int]
        SUBMIT_FIELD_NUMBER: _ClassVar[int]
        fields: _containers.RepeatedCompositeFieldContainer[Input.Form.Field]
        submit: str
        def __init__(self, fields: _Optional[_Iterable[_Union[Input.Form.Field, _Mapping]]] = ..., submit: _Optional[str] = ...) -> None: ...
    class Credential(_message.Message):
        __slots__ = ("form", "title", "label")
        FORM_FIELD_NUMBER: _ClassVar[int]
        TITLE_FIELD_NUMBER: _ClassVar[int]
        LABEL_FIELD_NUMBER: _ClassVar[int]
        form: str
        title: str
        label: str
        def __init__(self, form: _Optional[str] = ..., title: _Optional[str] = ..., label: _Optional[str] = ...) -> None: ...
    CHECKLIST_FIELD_NUMBER: _ClassVar[int]
    ACTIONS_FIELD_NUMBER: _ClassVar[int]
    FORM_FIELD_NUMBER: _ClassVar[int]
    CREDENTIAL_FIELD_NUMBER: _ClassVar[int]
    checklist: Input.Checklist
    actions: Input.Actions
    form: Input.Form
    credential: Input.Credential
    def __init__(self, checklist: _Optional[_Union[Input.Checklist, _Mapping]] = ..., actions: _Optional[_Union[Input.Actions, _Mapping]] = ..., form: _Optional[_Union[Input.Form, _Mapping]] = ..., credential: _Optional[_Union[Input.Credential, _Mapping]] = ...) -> None: ...

class View(_message.Message):
    __slots__ = ("review", "waterfall", "traces")
    REVIEW_FIELD_NUMBER: _ClassVar[int]
    WATERFALL_FIELD_NUMBER: _ClassVar[int]
    TRACES_FIELD_NUMBER: _ClassVar[int]
    review: _struct_pb2.Struct
    waterfall: _waterfall_pb2.WaterfallView
    traces: _traces_pb2.TracesView
    def __init__(self, review: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ..., waterfall: _Optional[_Union[_waterfall_pb2.WaterfallView, _Mapping]] = ..., traces: _Optional[_Union[_traces_pb2.TracesView, _Mapping]] = ...) -> None: ...

class Custom(_message.Message):
    __slots__ = ("type", "value", "fallback")
    TYPE_FIELD_NUMBER: _ClassVar[int]
    VALUE_FIELD_NUMBER: _ClassVar[int]
    FALLBACK_FIELD_NUMBER: _ClassVar[int]
    type: str
    value: _any_pb2.Any
    fallback: _containers.RepeatedCompositeFieldContainer[Block]
    def __init__(self, type: _Optional[str] = ..., value: _Optional[_Union[_any_pb2.Any, _Mapping]] = ..., fallback: _Optional[_Iterable[_Union[Block, _Mapping]]] = ...) -> None: ...

class ExtensionAnswer(_message.Message):
    __slots__ = ("extension", "name", "command", "machine", "asked_by", "state", "error", "problems", "job", "tapped", "tapped_by", "asked_on", "pane", "cancelled", "expired", "sign_in", "label", "form", "text")
    class State(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STATE_UNSPECIFIED: _ClassVar[ExtensionAnswer.State]
        STATE_RUNNING: _ClassVar[ExtensionAnswer.State]
        STATE_DONE: _ClassVar[ExtensionAnswer.State]
        STATE_FAILED: _ClassVar[ExtensionAnswer.State]
    STATE_UNSPECIFIED: ExtensionAnswer.State
    STATE_RUNNING: ExtensionAnswer.State
    STATE_DONE: ExtensionAnswer.State
    STATE_FAILED: ExtensionAnswer.State
    class Pane(_message.Message):
        __slots__ = ("open", "at")
        OPEN_FIELD_NUMBER: _ClassVar[int]
        AT_FIELD_NUMBER: _ClassVar[int]
        open: str
        at: str
        def __init__(self, open: _Optional[str] = ..., at: _Optional[str] = ...) -> None: ...
    EXTENSION_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    COMMAND_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    ASKED_BY_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    ERROR_FIELD_NUMBER: _ClassVar[int]
    PROBLEMS_FIELD_NUMBER: _ClassVar[int]
    JOB_FIELD_NUMBER: _ClassVar[int]
    TAPPED_FIELD_NUMBER: _ClassVar[int]
    TAPPED_BY_FIELD_NUMBER: _ClassVar[int]
    ASKED_ON_FIELD_NUMBER: _ClassVar[int]
    PANE_FIELD_NUMBER: _ClassVar[int]
    CANCELLED_FIELD_NUMBER: _ClassVar[int]
    EXPIRED_FIELD_NUMBER: _ClassVar[int]
    SIGN_IN_FIELD_NUMBER: _ClassVar[int]
    LABEL_FIELD_NUMBER: _ClassVar[int]
    FORM_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    extension: _refs_pb2.ExtensionRef
    name: str
    command: str
    machine: _refs_pb2.MachineRef
    asked_by: _refs_pb2.MemberRef
    state: ExtensionAnswer.State
    error: str
    problems: _containers.RepeatedScalarFieldContainer[str]
    job: _refs_pb2.JobRef
    tapped: str
    tapped_by: _refs_pb2.MemberRef
    asked_on: _refs_pb2.DeviceRef
    pane: ExtensionAnswer.Pane
    cancelled: bool
    expired: bool
    sign_in: _refs_pb2.SignInRef
    label: str
    form: str
    text: str
    def __init__(self, extension: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., name: _Optional[str] = ..., command: _Optional[str] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., asked_by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., state: _Optional[_Union[ExtensionAnswer.State, str]] = ..., error: _Optional[str] = ..., problems: _Optional[_Iterable[str]] = ..., job: _Optional[_Union[_refs_pb2.JobRef, _Mapping]] = ..., tapped: _Optional[str] = ..., tapped_by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., asked_on: _Optional[_Union[_refs_pb2.DeviceRef, _Mapping]] = ..., pane: _Optional[_Union[ExtensionAnswer.Pane, _Mapping]] = ..., cancelled: _Optional[bool] = ..., expired: _Optional[bool] = ..., sign_in: _Optional[_Union[_refs_pb2.SignInRef, _Mapping]] = ..., label: _Optional[str] = ..., form: _Optional[str] = ..., text: _Optional[str] = ...) -> None: ...

class Empty(_message.Message):
    __slots__ = ("title", "note")
    TITLE_FIELD_NUMBER: _ClassVar[int]
    NOTE_FIELD_NUMBER: _ClassVar[int]
    title: str
    note: str
    def __init__(self, title: _Optional[str] = ..., note: _Optional[str] = ...) -> None: ...
