"""Charts: a small declarative spec an agent posts and the apps draw natively (chart/v1).

A chart post is a message with kind 'chart' and its spec in the message's meta. The
server validates it here; the apps own every visual decision.

The rule the whole design rests on: the spec says what the chart *means*, the
renderer decides what it *looks like*. A spec therefore carries no hex colours
and no pixel values, and `validate_spec` rejects both, so the same spec reads
well on a phone, on the Mac and in light or dark mode.
"""

import difflib
import re
from enum import StrEnum
from typing import Any, Literal, Self

from pydantic import BaseModel, ConfigDict, Field, ValidationError, model_validator

from . import numbers

# ---------------------------------------------------------------------------
# limits
# ---------------------------------------------------------------------------

# Only the major component gates compatibility: a 1.x spec is readable by this
# validator, a 2.x one is not. See CHART_UNSUPPORTED_VERSION.
SPEC_VERSION = "1.0"
SUPPORTED_MAJOR = 1

# The byte cap is the one that usually binds, because tooltip-only columns widen
# every row without showing on screen.
MAX_ROWS = 2_000
MAX_SPEC_BYTES = 256 * 1024
# a legend or a table past these is unreadable on a phone, and slow to lay out (thread 7376)
MAX_COLUMNS = 64
MAX_SERIES = 64

# The categorical palette guarantees at least this many distinguishable hues;
# past it a reader cannot tell two series apart, so we warn rather than fail.
PALETTE_CAPACITY = 8


# ---------------------------------------------------------------------------
# error vocabulary
# ---------------------------------------------------------------------------


class ChartErrorCode(StrEnum):
    """Stable failure codes. Messages are free to improve; codes are not.

    Anything that branches on a failure branches on the code, never on the
    prose, so an agent can fix its spec from the code and path alone.
    """

    # structure - the spec is malformed
    UNSUPPORTED_VERSION = "CHART_UNSUPPORTED_VERSION"
    UNKNOWN_TYPE = "CHART_UNKNOWN_TYPE"
    MISSING_CHANNEL = "CHART_MISSING_CHANNEL"
    INVALID_CHANNEL = "CHART_INVALID_CHANNEL"
    UNKNOWN_FIELD = "CHART_UNKNOWN_FIELD"
    INVALID_SPEC = "CHART_INVALID_SPEC"
    # data - the rows contradict the spec
    RAGGED_ROWS = "CHART_RAGGED_ROWS"
    TYPE_MISMATCH = "CHART_TYPE_MISMATCH"
    NULL_IN_REQUIRED_CHANNEL = "CHART_NULL_IN_REQUIRED_CHANNEL"
    ROW_LIMIT_EXCEEDED = "CHART_ROW_LIMIT_EXCEEDED"
    COLUMN_LIMIT_EXCEEDED = "CHART_COLUMN_LIMIT_EXCEEDED"
    SERIES_LIMIT_EXCEEDED = "CHART_SERIES_LIMIT_EXCEEDED"
    NUMBER_OUT_OF_RANGE = "CHART_NUMBER_OUT_OF_RANGE"
    PAYLOAD_TOO_LARGE = "CHART_PAYLOAD_TOO_LARGE"
    # contract - the spec reaches past the dividing line
    LITERAL_COLOR = "CHART_LITERAL_COLOR"
    LITERAL_DIMENSION = "CHART_LITERAL_DIMENSION"
    UNKNOWN_PALETTE = "CHART_UNKNOWN_PALETTE"
    UNKNOWN_VALENCE = "CHART_UNKNOWN_VALENCE"
    MARK_NO_MATCH = "CHART_MARK_NO_MATCH"


class ChartWarningCode(StrEnum):
    """The render proceeds, but the producer is told."""

    EMPTY_DATA = "CHART_EMPTY_DATA"
    SERIES_EXCEED_PALETTE = "CHART_SERIES_EXCEED_PALETTE"


class ChartError(Exception):
    """A spec that cannot be rendered, carrying code, message and path.

    One exception type rather than eighteen: every consumer branches on `.code`,
    and a class per code would differ in nothing but its name. Subclassing is
    what to add if a caller ever needs to catch one category and not another.
    """

    def __init__(self, code: ChartErrorCode, message: str, path: str = "") -> None:
        super().__init__(message)
        self.code = code
        self.message = message
        self.path = path

    def to_dict(self) -> dict[str, dict[str, str]]:
        """The wire shape the MCP tools and the API return."""
        return {"error": {"code": self.code.value, "message": self.message, "path": self.path}}

    def __repr__(self) -> str:
        return f"ChartError(code={self.code.value!r}, path={self.path!r})"


class ChartWarning(BaseModel):
    """Non-fatal: the spec renders, and the producer gets told why it may not
    look the way it expected."""

    model_config = ConfigDict(extra="forbid")

    code: ChartWarningCode
    message: str
    path: str = ""


# ---------------------------------------------------------------------------
# vocabulary
# ---------------------------------------------------------------------------


class ChartType(StrEnum):
    """Closed in v1. Growth is expected along one axis - data-centric visuals
    (3D, geo, network) - never decoration. A renderer that does not implement a
    type falls back to `table` from the same rows, which is what lets the enum
    grow with no version negotiation.
    """

    LINE = "line"
    AREA = "area"
    BAR = "bar"
    SCATTER = "scatter"
    PIE = "pie"
    STAT = "stat"
    TABLE = "table"
    HEATMAP = "heatmap"


class FieldType(StrEnum):
    """What a bound field *is*, which is what lets a renderer pick a scale."""

    TEMPORAL = "temporal"
    QUANTITATIVE = "quantitative"
    NOMINAL = "nominal"
    ORDINAL = "ordinal"


class Channel(StrEnum):
    """A slot a data field is bound to.

    `x2` and `z` are reserved and unused in v1, so the types that need them -
    histogram for `x2`, scatter3d and surface for `z` - need no structural
    change to Encoding when they land. Binding either today raises
    CHART_INVALID_CHANNEL.
    """

    X = "x"
    X2 = "x2"
    Y = "y"
    SERIES = "series"
    SIZE = "size"
    LABEL = "label"
    Z = "z"


class Palette(StrEnum):
    """The palette *family*, never a colour. Which hues a family resolves to is
    the theme's business."""

    CATEGORICAL = "categorical"
    SEQUENTIAL = "sequential"
    DIVERGING = "diverging"


class FocusState(StrEnum):
    """The focus axis - which mark to look at.

    Producers never write these: they write `focus`, naming marks, and every
    unnamed mark becomes `supporting` on its own (or `neutral` when nothing is
    in focus at all). The set is closed and lives here because it is the token
    vocabulary the renderer resolves against the theme.
    """

    FOCUS = "focus"
    SUPPORTING = "supporting"
    NEUTRAL = "neutral"


class Valence(StrEnum):
    """The valence axis - whether a mark is good news. Independent of focus:
    churn can be the mark to look at *and* bad news at once.

    There is no `neutral` literal. Omitting valence is the neutral case, so a
    mark cannot be declared both neutral and negative.
    """

    POSITIVE = "positive"
    NEGATIVE = "negative"


class TimeUnit(StrEnum):
    """The interval a temporal row is bucketed into.

    Semantic, not tick density: only the producer knows a row is a whole month
    rather than an instant, and it is the difference between a tooltip reading
    "August 2026" and "1 Aug 2026 00:00". The renderer still owns how many ticks
    to draw and how to write the label.
    """

    YEAR = "year"
    QUARTER = "quarter"
    MONTH = "month"
    WEEK = "week"
    DAY = "day"
    HOUR = "hour"
    MINUTE = "minute"
    SECOND = "second"


class SortDirection(StrEnum):
    """Which end of options.sorted_by comes first. A sort without a direction is
    half a statement - "top 10 accounts" and "bottom 10" are the same column."""

    ASC = "asc"
    DESC = "desc"


class TooltipMode(StrEnum):
    """Semantic, not cosmetic: "what is this bar" and "how did the three regions
    compare in Q4" are different questions, and only the producer knows which
    the chart is for."""

    POINT = "point"
    SHARED = "shared"


# Channels each type requires, and the full set each type accepts. `z` appears
# in no allowed set, which is how "reserved, unused in v1" is enforced.
# Required channels by type. `bar` is resolved per-spec rather than read
# straight from here - see ChartSpec._required_channels.
REQUIRED_CHANNELS: dict[ChartType, frozenset[Channel]] = {
    ChartType.LINE: frozenset({Channel.X, Channel.Y}),
    ChartType.AREA: frozenset({Channel.X, Channel.Y}),
    ChartType.BAR: frozenset({Channel.X, Channel.Y}),
    ChartType.SCATTER: frozenset({Channel.X, Channel.Y}),
    ChartType.PIE: frozenset({Channel.X, Channel.Y}),
    ChartType.STAT: frozenset({Channel.Y}),
    ChartType.TABLE: frozenset(),
    # size carries the cell magnitude a heatmap maps onto the sequential
    # palette - colour is the quantity here, and colour is never in the spec
    ChartType.HEATMAP: frozenset({Channel.X, Channel.Y, Channel.SIZE}),
}

ALLOWED_CHANNELS: dict[ChartType, frozenset[Channel]] = {
    ChartType.LINE: frozenset({Channel.X, Channel.Y, Channel.SERIES, Channel.LABEL}),
    ChartType.AREA: frozenset({Channel.X, Channel.Y, Channel.SERIES, Channel.LABEL}),
    ChartType.BAR: frozenset({Channel.X, Channel.Y, Channel.SERIES, Channel.LABEL}),
    ChartType.SCATTER: frozenset(
        {Channel.X, Channel.Y, Channel.SERIES, Channel.SIZE, Channel.LABEL}
    ),
    ChartType.PIE: frozenset({Channel.X, Channel.Y, Channel.LABEL}),
    ChartType.STAT: frozenset({Channel.Y, Channel.LABEL}),
    # table is also the universal fallback, so it accepts whatever the spec it
    # fell back from had bound
    ChartType.TABLE: frozenset(
        {Channel.X, Channel.Y, Channel.SERIES, Channel.SIZE, Channel.LABEL}
    ),
    ChartType.HEATMAP: frozenset({Channel.X, Channel.Y, Channel.SIZE, Channel.LABEL}),
}

# Declared, in no type's allowed set, and rejected until the type that needs
# each one ships. Reserving costs a field; retrofitting would change Encoding.
RESERVED_CHANNELS: dict[Channel, str] = {
    Channel.X2: "interval marks such as a histogram bin",
    Channel.Z: "3D",
}

# Types where a missing y is a gap in the line rather than a broken chart. x is
# nullable nowhere: a mark with no position cannot be drawn by anything.
NULLABLE_Y_TYPES: frozenset[ChartType] = frozenset(
    {ChartType.LINE, ChartType.AREA, ChartType.SCATTER}
)

# focus and valence name marks; these two types have no mark to name. heatmap
# carries its quantity in colour (singling out a cell is `annotations`), and a
# stat's delta already tells the renderer its own sign.
MARKLESS_TYPES: frozenset[ChartType] = frozenset(
    {ChartType.HEATMAP, ChartType.STAT}
)


# ---------------------------------------------------------------------------
# the dividing line, enforced
# ---------------------------------------------------------------------------

# #fff, #ffffff, #ffffffff, and the functional notations. Named CSS colours are
# deliberately not matched - "Red Team Revenue" is a legitimate title.
_LITERAL_COLOR = re.compile(
    r"#(?:[0-9a-fA-F]{8}|[0-9a-fA-F]{6}|[0-9a-fA-F]{4}|[0-9a-fA-F]{3})\b"
    r"|\b(?:rgb|rgba|hsl|hsla)\s*\(",
    re.IGNORECASE,
)

# A CSS length is written without a space ("12px"), so requiring the digits to
# touch the unit keeps titles like "Top 10 pt scorers" out of the net.
_LITERAL_DIMENSION = re.compile(r"\b\d+(?:\.\d+)?(?:px|pt|em|rem|vh|vw)\b", re.IGNORECASE)


def _walk_strings(node: Any, path: str) -> list[tuple[str, str]]:
    """Every string leaf in a dumped spec, with its dotted path."""
    if isinstance(node, str):
        return [(path, node)]
    if isinstance(node, dict):
        found: list[tuple[str, str]] = []
        for key, value in node.items():
            found.extend(_walk_strings(value, f"{path}.{key}" if path else str(key)))
        return found
    if isinstance(node, list):
        found = []
        for index, value in enumerate(node):
            found.extend(_walk_strings(value, f"{path}[{index}]"))
        return found
    return []


# ---------------------------------------------------------------------------
# spec
# ---------------------------------------------------------------------------

# What a cell may hold. Rows are the producer's data, not presentation, so this
# is the one part of the spec the literal scan does not police.
CellValue = str | int | float | bool | None


class NumberFormat(BaseModel):
    """How a number *means*, not how it is drawn.

    Currency and timezone travel with the spec on purpose: GBP stays GBP,
    because re-expressing it in the viewer's locale would silently change the
    claim the chart makes. Digit grouping, tabular numerals and typography stay
    the renderer's.
    """

    model_config = ConfigDict(extra="forbid")

    style: Literal["decimal", "currency", "percent"] = "decimal"
    currency: str | None = Field(default=None, description="ISO 4217 code, e.g. GBP.")
    notation: Literal["standard", "compact", "scientific"] = "standard"
    minimum_fraction_digits: int | None = Field(default=None, ge=0, le=20)
    maximum_fraction_digits: int | None = Field(default=None, ge=0, le=20)
    unit: str | None = Field(default=None, description="Unit label, e.g. kWh.")

    @model_validator(mode="after")
    def _currency_requires_code(self) -> Self:
        if self.style == "currency" and not self.currency:
            raise ChartError(
                ChartErrorCode.INVALID_SPEC,
                "format.style is 'currency' but no currency code was given.",
                "format.currency",
            )
        return self


class EncodingChannel(BaseModel):
    """One field bound to one channel."""

    model_config = ConfigDict(extra="forbid")

    field: str = Field(description="A column name from data.columns.")
    type: FieldType
    label: str | None = Field(default=None, description="Axis / legend label.")
    format: NumberFormat | None = None
    timezone: str | None = Field(
        default=None,
        description="IANA zone a temporal field was recorded in. Travels with the spec.",
    )
    time_unit: TimeUnit | None = Field(
        default=None,
        description="The interval a temporal row covers, e.g. month for monthly buckets.",
    )

    @model_validator(mode="after")
    def _time_unit_needs_a_temporal_field(self) -> Self:
        if self.time_unit is not None and self.type is not FieldType.TEMPORAL:
            raise ChartError(
                ChartErrorCode.INVALID_SPEC,
                f"time_unit is only meaningful on a temporal channel, and {self.field!r} "
                f"is declared {self.type.value}.",
                "time_unit",
            )
        return self


class Encoding(BaseModel):
    """Which field is x, which is y, which distinguishes the series."""

    model_config = ConfigDict(extra="forbid")

    x: EncodingChannel | None = None
    y: EncodingChannel | None = None
    series: EncodingChannel | None = None
    size: EncodingChannel | None = None
    label: EncodingChannel | None = None
    x2: EncodingChannel | None = Field(
        default=None,
        description=(
            "Reserved for interval marks - the upper bound of a bin, where x is the lower. "
            "Unused in v1; binding it raises CHART_INVALID_CHANNEL."
        ),
    )
    z: EncodingChannel | None = Field(
        default=None,
        description="Reserved for 3D. Unused in v1; binding it raises CHART_INVALID_CHANNEL.",
    )

    def bound(self) -> dict[Channel, EncodingChannel]:
        return {
            channel: bound
            for channel in Channel
            if (bound := getattr(self, channel.value)) is not None
        }


class ChartData(BaseModel):
    """The rows the chart draws. Every spec carries them, which is what makes
    the table fallback always possible."""

    model_config = ConfigDict(extra="forbid")

    columns: list[str]
    rows: list[list[CellValue]]


class TooltipField(BaseModel):
    """label and format are inherited from the matching encoding channel when
    omitted, so currency and precision are configured once."""

    model_config = ConfigDict(extra="forbid")

    field: str
    label: str | None = None
    format: NumberFormat | None = None


class Tooltip(BaseModel):
    """What the tooltip *says*. Trigger, placement, styling and the touch and
    keyboard equivalents are the renderer's, including the requirement that a
    tooltip be reachable without a mouse.

    Omit the block entirely and every encoded channel appears on hover with its
    declared label and format.

    Two types read the block without hovering, so nothing declared here is lost
    on a surface that cannot hover: `stat` shows `fields` as supporting values
    beneath its number - the min, max and n beside an average - and `table`
    carries them as extra columns. The name is imperfect for something always on
    screen; a second field naming columns would be worse.
    """

    model_config = ConfigDict(extra="forbid")

    enabled: bool = True
    mode: TooltipMode | None = Field(
        default=None,
        description="Inferred when absent: shared for multi-series line/area, point otherwise.",
    )
    fields: list[TooltipField] | None = Field(
        default=None,
        description="Ordered set shown. May reference columns bound to no channel.",
    )
    title: str | None = None


class Options(BaseModel):
    """Structural choices - what the chart is, not what it looks like."""

    model_config = ConfigDict(extra="forbid")

    stacked: bool = False
    normalized: bool = False
    grouped: bool = False
    legend: bool = True
    sorted_by: str | None = Field(default=None, description="A column name to sort marks by.")
    sort_direction: SortDirection = Field(
        default=SortDirection.ASC, description="Which end of sorted_by comes first."
    )

    @model_validator(mode="after")
    def _direction_needs_a_column(self) -> Self:
        # a direction with nothing to sort says nothing, and silently doing
        # nothing is how a producer never learns the column name was dropped
        if self.sorted_by is None and self.sort_direction is not SortDirection.ASC:
            raise ChartError(
                ChartErrorCode.INVALID_SPEC,
                "sort_direction was set without sorted_by, so there is nothing to sort.",
                "options.sorted_by",
            )
        return self


class Annotation(BaseModel):
    """Addresses a point rather than a group - the Q4 bar of the UK series, or a
    threshold line across the chart.

    Carries valence under the same name and rules as the top-level field, but
    not focus: drawing a threshold is already a claim that it matters.
    """

    model_config = ConfigDict(extra="forbid")

    label: str | None = None
    x: CellValue = None
    y: CellValue = None
    series: str | None = None
    valence: Valence | None = None


class ChartSpec(BaseModel):
    """A chart document. Any data-centric visual - a chart, a table,
    later a surface or a map."""

    model_config = ConfigDict(extra="forbid")

    spec_version: str = SPEC_VERSION
    type: ChartType
    title: str
    description: str | None = Field(
        default=None,
        description="Accessible summary: what VoiceOver reads, and what an agent reading the thread sees.",
    )
    data: ChartData
    encoding: Encoding = Field(default_factory=Encoding)
    tooltip: Tooltip | None = None
    palette: Palette = Palette.CATEGORICAL
    options: Options = Field(default_factory=Options)
    focus: str | list[str] | None = Field(
        default=None,
        description=(
            "The mark(s) the answer is about, named by series value where the chart has a "
            "series channel and by x value where it does not. Everything unnamed becomes "
            "supporting on its own."
        ),
    )
    valence: dict[str, Valence] | None = Field(
        default=None, description="Mark name to positive/negative. Independent of focus."
    )
    annotations: list[Annotation] = Field(default_factory=list)

    # -- validation ---------------------------------------------------------
    # Ordered structure -> contract -> data, so the first error a producer sees
    # is the most structural one it can act on.

    @model_validator(mode="after")
    def _validate(self) -> Self:
        self._check_version()
        self._check_channels()
        self._check_literals()
        self._check_rows_rectangular()
        self._check_field_references()
        self._check_caps()
        self._check_numbers()
        self._check_values()
        self._check_marks()
        return self

    def _check_version(self) -> None:
        major = self.spec_version.split(".", 1)[0]
        if not major.isdigit() or int(major) != SUPPORTED_MAJOR:
            raise ChartError(
                ChartErrorCode.UNSUPPORTED_VERSION,
                f"spec_version {self.spec_version!r} is not readable by this validator, "
                f"which supports {SUPPORTED_MAJOR}.x.",
                "spec_version",
            )

    def _required_channels(self) -> frozenset[Channel]:
        """Which channels this spec must bind.

        A bar normally needs an x to place its bars along. When a series channel
        is bound it does not: the series *is* the categorical dimension, and the
        marks stack or group into a single bar - which is how a 100% normalized
        true/false split is drawn.
        """
        if self.type is ChartType.BAR and self.encoding.series is not None:
            return frozenset({Channel.Y})
        return REQUIRED_CHANNELS[self.type]

    def _check_channels(self) -> None:
        bound = set(self.encoding.bound())
        for channel in sorted(self._required_channels() - bound):
            raise ChartError(
                ChartErrorCode.MISSING_CHANNEL,
                f"{self.type.value} requires a {channel.value} channel.",
                f"encoding.{channel.value}",
            )
        for channel in sorted(bound - ALLOWED_CHANNELS[self.type]):
            if channel in RESERVED_CHANNELS:
                detail = (
                    f" {channel.value} is reserved for {RESERVED_CHANNELS[channel]} "
                    f"and unused in v1."
                )
            else:
                accepts = ", ".join(sorted(c.value for c in ALLOWED_CHANNELS[self.type]))
                detail = f" {self.type.value} accepts {accepts}."
            raise ChartError(
                ChartErrorCode.INVALID_CHANNEL,
                f"{channel.value} is not a valid channel for {self.type.value}.{detail}",
                f"encoding.{channel.value}",
            )

    def _check_literals(self) -> None:
        # data is exempt: a table of brand colours legitimately holds "#FF0000",
        # and rows are the producer's data rather than its presentation.
        presentation = self.model_dump(mode="json", exclude={"data"})
        for path, value in _walk_strings(presentation, ""):
            if _LITERAL_COLOR.search(value):
                raise ChartError(
                    ChartErrorCode.LITERAL_COLOR,
                    f"{value!r} is a literal colour. A spec names a semantic role, not a hue: "
                    f"use focus ({'/'.join(s.value for s in FocusState)}) for which mark to "
                    f"look at, valence ({'/'.join(v.value for v in Valence)}) for whether it "
                    f"is good news, or a palette family "
                    f"({'/'.join(p.value for p in Palette)}). The theme resolves it.",
                    path,
                )
            if _LITERAL_DIMENSION.search(value):
                raise ChartError(
                    ChartErrorCode.LITERAL_DIMENSION,
                    f"{value!r} is a literal dimension. Size, spacing and aspect ratio are the "
                    f"renderer's, which is how one spec reads on a phone and a dashboard.",
                    path,
                )

    def _check_rows_rectangular(self) -> None:
        width = len(self.data.columns)
        for index, row in enumerate(self.data.rows):
            if len(row) != width:
                raise ChartError(
                    ChartErrorCode.RAGGED_ROWS,
                    f"Row {index} has {len(row)} values but data.columns declares {width}.",
                    f"data.rows[{index}]",
                )

    def _check_numbers(self) -> None:
        # what the apps can't decode or draw, and core can't send: NaN, Infinity, past ±2^53 (numbers.py)
        found = numbers.where(self.model_dump(include={"data": {"rows"}, "annotations": True}))
        if found:
            path, why = found
            raise ChartError(ChartErrorCode.NUMBER_OUT_OF_RANGE, f"{why} (a missing value is null).", path)

    def _check_field_references(self) -> None:
        columns = self.data.columns
        for channel, bound in self.encoding.bound().items():
            self._require_column(bound.field, columns, f"encoding.{channel.value}.field")
        tooltip_fields = self.tooltip.fields if self.tooltip else None
        for index, tooltip_field in enumerate(tooltip_fields or []):
            self._require_column(tooltip_field.field, columns, f"tooltip.fields[{index}].field")
        if self.options.sorted_by:
            self._require_column(self.options.sorted_by, columns, "options.sorted_by")

    @staticmethod
    def _require_column(name: str, columns: list[str], path: str) -> None:
        if name in columns:
            return
        suggestion = difflib.get_close_matches(name, columns, n=1, cutoff=0.6)
        hint = f" Did you mean {suggestion[0]!r}?" if suggestion else ""
        raise ChartError(
            ChartErrorCode.UNKNOWN_FIELD, f"{name!r} is not a column in data.{hint}", path
        )

    def _check_caps(self) -> None:
        if len(self.data.rows) > MAX_ROWS:
            raise ChartError(
                ChartErrorCode.ROW_LIMIT_EXCEEDED,
                f"{len(self.data.rows)} rows exceeds the {MAX_ROWS} row cap. "
                f"Aggregate before charting.",
                "data.rows",
            )
        if len(self.data.columns) > MAX_COLUMNS:
            raise ChartError(
                ChartErrorCode.COLUMN_LIMIT_EXCEEDED,
                f"{len(self.data.columns)} columns exceeds the {MAX_COLUMNS} column cap.",
                "data.columns",
            )
        if self.encoding.series is not None and (count := len(self.mark_names())) > MAX_SERIES:
            raise ChartError(
                ChartErrorCode.SERIES_LIMIT_EXCEEDED,
                f"{count} series exceeds the {MAX_SERIES} series cap. Group the smallest as "
                f"'Other' first.",
                "encoding.series",
            )
        size = len(self.model_dump_json().encode("utf-8"))
        if size > MAX_SPEC_BYTES:
            raise ChartError(
                ChartErrorCode.PAYLOAD_TOO_LARGE,
                f"The serialized spec is {size} bytes, over the {MAX_SPEC_BYTES} byte cap. "
                f"Tooltip-only columns count too.",
                "data",
            )

    def _check_values(self) -> None:
        columns = self.data.columns
        for channel, bound in self.encoding.bound().items():
            index = columns.index(bound.field)
            if channel is Channel.X:
                nullable = False
            elif channel is Channel.Y:
                nullable = self.type in NULLABLE_Y_TYPES
            else:
                nullable = True
            for row_index, row in enumerate(self.data.rows):
                value = row[index]
                path = f"data.rows[{row_index}][{index}]"
                if value is None:
                    if not nullable:
                        raise ChartError(
                            ChartErrorCode.NULL_IN_REQUIRED_CHANNEL,
                            f"Null in {channel.value} ({bound.field!r}) at row {row_index}, "
                            f"which {self.type.value} cannot skip.",
                            path,
                        )
                    continue
                if not _value_matches(bound.type, value):
                    raise ChartError(
                        ChartErrorCode.TYPE_MISMATCH,
                        f"{value!r} in {bound.field!r} contradicts the {bound.type.value} "
                        f"type declared on the {channel.value} channel.",
                        path,
                    )

    def _check_marks(self) -> None:
        # heatmap and stat have no mark to name, so both fields are ignored there
        # rather than rejected
        if self.type in MARKLESS_TYPES:
            return
        names = self.mark_names()
        if isinstance(self.focus, str):
            self._require_mark(self.focus, names, "focus")
        elif self.focus:
            for index, mark in enumerate(self.focus):
                self._require_mark(mark, names, f"focus[{index}]")
        for mark in self.valence or {}:
            self._require_mark(mark, names, f"valence.{mark}")

    @staticmethod
    def _require_mark(mark: str, names: list[str], path: str) -> None:
        if mark in names:
            return
        # a mark matching nothing renders a chart with nothing marked, which is
        # a silent wrong answer unless the producer is told
        suggestion = difflib.get_close_matches(mark, names, n=1, cutoff=0.6)
        hint = f" Did you mean {suggestion[0]!r}?" if suggestion else ""
        raise ChartError(
            ChartErrorCode.MARK_NO_MATCH,
            f"{mark!r} matches no mark in data, so nothing would be marked.{hint}",
            path,
        )

    def mark_names(self) -> list[str]:
        """The values focus and valence may name, in string form.

        Whichever channel distinguishes the marks: the series values when the
        chart has a series channel, the x values when it does not. `table` is
        the universal fallback, so it also accepts any cell - a line spec
        landing on a surface with no line renderer must not lose the one thing
        it was arguing.
        """
        columns = self.data.columns
        channel = self.encoding.series or self.encoding.x
        if channel is not None and channel.field in columns:
            index = columns.index(channel.field)
            return _unique_strings(row[index] for row in self.data.rows)
        if self.type is ChartType.TABLE:
            return _unique_strings(value for row in self.data.rows for value in row)
        return []

    def warnings(self) -> list[ChartWarning]:
        """Non-fatal observations. Separate from validation because the spec is
        valid and the render proceeds."""
        found: list[ChartWarning] = []
        if not self.data.rows:
            found.append(
                ChartWarning(
                    code=ChartWarningCode.EMPTY_DATA,
                    message="Zero rows. The renderer shows an empty state rather than failing.",
                    path="data.rows",
                )
            )
        if self.encoding.series is not None and self.palette is Palette.CATEGORICAL:
            count = len(self.mark_names())
            if count > PALETTE_CAPACITY:
                found.append(
                    ChartWarning(
                        code=ChartWarningCode.SERIES_EXCEED_PALETTE,
                        message=f"{count} series exceeds the {PALETTE_CAPACITY} the categorical "
                        f"palette can distinguish; some will repeat a hue.",
                        path="encoding.series",
                    )
                )
        return found


def _unique_strings(values: Any) -> list[str]:
    """Mark names are strings, matched against the string form of a cell, so a
    numeric x value can still be named."""
    seen: dict[str, None] = {}
    for value in values:
        if value is not None:
            seen.setdefault(str(value), None)
    return list(seen)


def _value_matches(field_type: FieldType, value: CellValue) -> bool:
    match field_type:
        case FieldType.QUANTITATIVE:
            # bool is an int subclass in Python, but True is not a quantity
            return isinstance(value, int | float) and not isinstance(value, bool)
        case FieldType.TEMPORAL:
            # an ISO string or an epoch number; parsing is the renderer's
            return isinstance(value, str | int | float) and not isinstance(value, bool)
        case _:
            return True


# ---------------------------------------------------------------------------
# the one entrypoint
# ---------------------------------------------------------------------------

# Pydantic's own failures, mapped onto the vocabulary. Anything unmapped becomes
# CHART_INVALID_SPEC, whose rate by path is the backlog signal for what to name next.
_ENUM_ERROR_TYPES = frozenset({"enum", "literal_error"})


def validate_spec(
    payload: dict[str, Any] | ChartSpec,
) -> tuple[ChartSpec, list[ChartWarning]]:
    """Validate a spec, returning it with any warnings.

    The single entrypoint, so every caller reports failures in the same words.

    Raises:
        ChartError: always this, never a pydantic ValidationError.
    """
    if isinstance(payload, ChartSpec):
        return payload, payload.warnings()
    try:
        spec = ChartSpec.model_validate(payload)
    except ValidationError as exc:
        raise _translate(exc) from exc
    return spec, spec.warnings()


def _translate(exc: ValidationError) -> ChartError:
    error = exc.errors()[0]
    path = ".".join(str(part) for part in error["loc"])
    if error["type"] in _ENUM_ERROR_TYPES:
        head = error["loc"][0] if error["loc"] else ""
        if head == "type":
            allowed = ", ".join(t.value for t in ChartType)
            return ChartError(
                ChartErrorCode.UNKNOWN_TYPE,
                f"{error.get('input')!r} is not a chart type. v1 has: {allowed}.",
                path,
            )
        if head == "palette":
            allowed = ", ".join(p.value for p in Palette)
            return ChartError(
                ChartErrorCode.UNKNOWN_PALETTE,
                f"{error.get('input')!r} is not a palette. v1 has: {allowed}.",
                path,
            )
        if "valence" in error["loc"]:
            allowed = ", ".join(v.value for v in Valence)
            return ChartError(
                ChartErrorCode.UNKNOWN_VALENCE,
                f"{error.get('input')!r} is not a valence. The axis allows {allowed}; "
                f"omit it for the neutral case.",
                path,
            )
    return ChartError(ChartErrorCode.INVALID_SPEC, error["msg"], path)


# ---------------------------------------------------------------------------
# the text form
# ---------------------------------------------------------------------------


def describe(chart: dict[str, Any], sample: int = 8) -> str:
    """What an agent reading the thread sees in place of the drawing: the type, title and
    bindings, then the first rows."""
    bound = ", ".join(f"{name}={channel['field']} ({channel['type']})"
                      for name, channel in (chart.get("encoding") or {}).items() if channel)
    rows = chart["data"]["rows"]
    lines = [f"📊 {chart['type']} chart “{chart['title']}” · {len(rows)} rows" + (f" · {bound}" if bound else "")]
    if chart.get("description"):
        lines.append(chart["description"])
    if chart.get("focus"):
        focus = chart["focus"] if isinstance(chart["focus"], str) else ", ".join(chart["focus"])
        lines.append(f"focus: {focus}")
    lines.append(" | ".join(chart["data"]["columns"]))
    lines += [" | ".join("" if v is None else str(v) for v in row) for row in rows[:sample]]
    if len(rows) > sample:
        lines.append(f"… {len(rows) - sample} more rows")
    return "\n".join(lines)
