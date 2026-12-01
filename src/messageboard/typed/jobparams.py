"""Each built-in job kind's params and result as its message in jobs.proto (TYPES-6), and today's JSON for them until
the switch (TYPES-12): what core stores and the stream carries now.

A kind's message is JobParams' (or JobResult's) member named for it, dots as underscores (secret.reveal is
secret_reveal); any other kind is an extension's command, kept whole in `extension`. Today's JSON has the same fields
under the same names, or the name a field's `v1_key` gives (an agent's `handle`). Where they differ, the type says how,
or the field's `v1_form` does: a reference (TYPES-20) is one word, its id's text (term_5) or core's number (12,
V1_FORM_NUMBER), or a named kind's name (a stored handle, scene or @scene: `{"name": "scene"}`), a Timestamp RFC
3339 or unix seconds, a Duration seconds or milliseconds, an enum its word in lower case (KIND_SHELL is shell). A null,
an empty list and an empty map are the same as leaving the field out, as every reader takes them.
crates/pointman-types/src/jobparams.rs is the twin, the node's and the Rust core's; proto/fixtures/jobs/ holds one job of
each kind both ways, and both sides' tests read it.

Core builds each kind's params through `params(kind, today)`: they go into the kind's message and are checked by its
rules (an unknown field, a wrong type or a bad id doesn't fit), and what comes back out must be what went in, so
today's JSON is sent unchanged."""

from __future__ import annotations

import logging
import math
import re
import sys

import protovalidate
from google.protobuf import descriptor, duration_pb2, json_format, timestamp_pb2

from pointman.v1 import jobs_pb2, options_pb2

log = logging.getLogger(__name__)

PARAMS = jobs_pb2.JobParams.DESCRIPTOR.oneofs_by_name["kind"]
RESULTS = jobs_pb2.JobResult.DESCRIPTOR.oneofs_by_name["kind"]
EXTENSION = "extension"
NUMBER, UNIX_SECONDS, MILLISECONDS = options_pb2.V1_FORM_NUMBER, options_pb2.V1_FORM_UNIX_SECONDS, \
    options_pb2.V1_FORM_MILLISECONDS
FREE = {"google.protobuf.Struct", "google.protobuf.Value", "google.protobuf.ListValue"}
INTS = {descriptor.FieldDescriptor.TYPE_INT64, descriptor.FieldDescriptor.TYPE_UINT64,
        descriptor.FieldDescriptor.TYPE_SINT64, descriptor.FieldDescriptor.TYPE_FIXED64,
        descriptor.FieldDescriptor.TYPE_SFIXED64}
SKIP = object()


def member(kind: str) -> str:
    """The JobParams and JobResult member a kind's message is: its name, dots as underscores."""
    return kind.replace(".", "_")


def built_in(kind: str) -> bool:
    return kind != EXTENSION and member(kind) in PARAMS.containing_type.fields_by_name


# ---------------------------------------------------------------- today's JSON <-> standard JSON, by the descriptor


def _form(f) -> int:
    return f.GetOptions().Extensions[options_pb2.v1_form]


def _is_ref(m) -> bool:
    """One kind's Ref (refs.proto, TYPES-20): its `id`, and its `name` when the kind has one."""
    return m.full_name.startswith("pointman.v1.") and m.name.endswith("Ref") and bool(m.fields) \
        and m.fields[0].name == "id"


ID_SHAPED = re.compile(r"^[a-z]+_[0-9]+$")     # an id's shape, which a name never has (refs.toml's rule)


def _unmarked(v: str) -> str:
    """A name as the wire has it: no leading @ or # (a stored handle may have one: a pane's context's `@scene`)."""
    return v.lstrip("@#")


def _names_unmarked(m, today: dict) -> dict:
    """Today's JSON with each named Ref's word as the wire reads it (`_unmarked`): what comes back from the typed form
    is compared with this, so a stored `@scene` that comes back as `scene` still fits."""
    out = {}
    for k, v in (today or {}).items():
        f = _field(m, k)
        if f is None or f.type != descriptor.FieldDescriptor.TYPE_MESSAGE or v is None:
            out[k] = v
            continue
        inner = f.message_type.fields_by_name["value"] if _is_map(f) else f
        t = inner.message_type if inner.type == descriptor.FieldDescriptor.TYPE_MESSAGE else None

        def one(x):
            if t is None or t.full_name in FREE or t.full_name.startswith("google.protobuf."):
                return x
            if _is_ref(t):
                named = "name" in t.fields_by_name
                return _unmarked(x) if named and isinstance(x, str) and not ID_SHAPED.match(x) else x
            return _names_unmarked(t, x) if isinstance(x, dict) else x
        if _is_map(f):
            out[k] = {kk: one(x) for kk, x in v.items()} if isinstance(v, dict) else v
        elif f.is_repeated:
            out[k] = [one(x) for x in v] if isinstance(v, list) else v
        else:
            out[k] = one(v)
    return out


def _is_map(f) -> bool:
    return f.type == descriptor.FieldDescriptor.TYPE_MESSAGE and f.message_type.GetOptions().map_entry


def _camel(name: str) -> str:
    head, *rest = name.split("_")
    return head + "".join(w[:1].upper() + w[1:] for w in rest)


def _key(f) -> str:
    """A field's name in today's JSON: the one its `v1_key` says (`handle` for an agent), else its own, or the JSON name
    it was given (`for`)."""
    return f.GetOptions().Extensions[options_pb2.v1_key] or (
        f.json_name if f.json_name != _camel(f.name) else f.name)


def _field(m, key: str):
    """The field today's key is: the one whose `v1_key` it is first (secret.reveal's `secret` is its secret_version, and
    `name` its secret), else by name or JSON name."""
    return next((f for f in m.fields if f.GetOptions().Extensions[options_pb2.v1_key] == key), None) \
        or m.fields_by_name.get(key) or next((f for f in m.fields if f.json_name == key), None)


def _enum_prefix(e) -> str:
    return e.values[0].name[: -len("UNSPECIFIED")]


def _split(x: float) -> tuple[int, int]:
    s = math.floor(x)
    n = round((x - s) * 1e9)
    return (s + 1, 0) if n >= 1_000_000_000 else (s, n)


def _number(s: int, n: int) -> int | float:
    return s if n == 0 else s + n / 1e9


def _standard_value(f, v):
    if f.type == descriptor.FieldDescriptor.TYPE_MESSAGE:
        m = f.message_type
        if m.full_name in FREE:
            return v
        if m.full_name == "google.protobuf.Timestamp":
            if isinstance(v, bool) or not isinstance(v, (int, float, str)):
                return SKIP
            if isinstance(v, str):
                return v
            s, n = _split(v)
            return timestamp_pb2.Timestamp(seconds=s, nanos=n).ToJsonString()
        if m.full_name == "google.protobuf.Duration":
            if isinstance(v, bool) or not isinstance(v, (int, float)):
                return SKIP
            if _form(f) == MILLISECONDS:
                return duration_pb2.Duration(seconds=int(v) // 1000, nanos=int(v) % 1000 * 1_000_000).ToJsonString()
            s, n = _split(v)
            return duration_pb2.Duration(seconds=s, nanos=n).ToJsonString()
        if _is_ref(m):         # a reference: an id (by its shape: a name never has it), or a named kind's name
            if isinstance(v, float) and v.is_integer():     # the apps' ids are Swift Doubles
                v = int(v)
            if isinstance(v, int) and not isinstance(v, bool):
                return {"id": f"{m.GetOptions().Extensions[options_pb2.id_prefix]}_{v}"}
            if isinstance(v, str):
                return {"id": v} if ID_SHAPED.match(v) or "name" not in m.fields_by_name else {"name": _unmarked(v)}
            return standard(m, v) if isinstance(v, dict) else SKIP     # already typed: a test's job, a later core's
        return standard(m, v) if isinstance(v, dict) else SKIP
    if f.type == descriptor.FieldDescriptor.TYPE_ENUM:
        if not isinstance(v, str):
            return SKIP
        name = _enum_prefix(f.enum_type) + v.upper()
        return name if name in f.enum_type.values_by_name else SKIP
    return v if _fits(f, v) else SKIP


def _fits(f, v) -> bool:
    """A scalar of its field's type: one that isn't is left out, as a reader skips what it doesn't understand."""
    T = descriptor.FieldDescriptor
    if f.type in (T.TYPE_STRING, T.TYPE_BYTES):
        return isinstance(v, str)
    if f.type == T.TYPE_BOOL:
        return isinstance(v, bool)
    if isinstance(v, bool):
        return False
    if f.type in (T.TYPE_DOUBLE, T.TYPE_FLOAT):
        return isinstance(v, (int, float))
    whole = isinstance(v, int) or (isinstance(v, float) and v.is_integer())
    return whole or (f.type in INTS and isinstance(v, str) and v.lstrip("-").isdigit())


def _standard_field(f, v):
    if _is_map(f):
        if not isinstance(v, dict):
            return SKIP
        inner = f.message_type.fields_by_name["value"]
        message = inner.type == descriptor.FieldDescriptor.TYPE_MESSAGE and inner.message_type.full_name not in FREE
        out = {k: ({} if x is None and message else _standard_value(inner, x)) for k, x in v.items()}
        return {k: x for k, x in out.items() if x is not SKIP}
    if f.is_repeated:
        if not isinstance(v, list):
            return SKIP
        return [x for x in (_standard_value(f, y) for y in v) if x is not SKIP]
    return _standard_value(f, v)


def standard(m, today: dict) -> dict:
    """Today's JSON for message `m` as its standard JSON: unknown fields and nulls left out (a Value's null kept)."""
    out = {}
    for k, v in (today or {}).items():
        f = _field(m, k)
        if f is None:
            continue
        if v is None and not (f.type == descriptor.FieldDescriptor.TYPE_MESSAGE
                              and f.message_type.full_name == "google.protobuf.Value"):
            continue
        got = _standard_field(f, v)
        if got is not SKIP:
            out[f.json_name] = got
    return out


def _today_value(f, v):
    if f.type == descriptor.FieldDescriptor.TYPE_MESSAGE:
        m = f.message_type
        if m.full_name in FREE:
            return _ints(v)
        if m.full_name == "google.protobuf.Timestamp":
            if _form(f) != UNIX_SECONDS:
                return v
            t = timestamp_pb2.Timestamp()
            t.FromJsonString(v)
            return _number(t.seconds, t.nanos)
        if m.full_name == "google.protobuf.Duration":
            d = duration_pb2.Duration()
            d.FromJsonString(v)
            if _form(f) == MILLISECONDS:
                return d.seconds * 1000 + d.nanos // 1_000_000
            return _number(d.seconds, d.nanos)
        if _is_ref(m):         # a reference: its id's number (v1_form), a named kind's name, else its id
            text = v.get("id", "")
            if _form(f) == NUMBER and text.rpartition("_")[2].isdigit():
                return int(text.rpartition("_")[2])
            return v.get("name") or text
        return today(m, v)
    if f.type == descriptor.FieldDescriptor.TYPE_ENUM:
        return v[len(_enum_prefix(f.enum_type)):].lower() if isinstance(v, str) else v
    if f.type in INTS:
        return int(v)
    if f.type in (descriptor.FieldDescriptor.TYPE_DOUBLE, descriptor.FieldDescriptor.TYPE_FLOAT):
        return _ints(v)
    return v


def today(m, std: dict) -> dict:
    """Message `m`'s standard JSON (as MessageToDict gives it) as today's JSON."""
    out = {}
    for k, v in std.items():
        f = m.fields_by_name.get(k) or next((f for f in m.fields if f.json_name == k), None)
        if f is None:
            continue
        if _is_map(f):
            inner = f.message_type.fields_by_name["value"]
            message = inner.type == descriptor.FieldDescriptor.TYPE_MESSAGE and inner.message_type.full_name not in FREE
            out[_key(f)] = {k2: (None if x == {} and message else _today_value(inner, x)) for k2, x in v.items()}
        elif f.is_repeated:
            out[_key(f)] = [_today_value(f, x) for x in v]
        else:
            out[_key(f)] = _today_value(f, v)
    return out


def _ints(x):
    """Whole numbers as ints: a Value keeps every number as a double, and today's JSON has 3, not 3.0."""
    if isinstance(x, float) and x.is_integer() and abs(x) <= 2 ** 53:
        return int(x)
    if isinstance(x, list):
        return [_ints(y) for y in x]
    if isinstance(x, dict):
        return {k: _ints(y) for k, y in x.items()}
    return x


def _dict(msg) -> dict:
    return json_format.MessageToDict(msg)


# ---------------------------------------------------------------- params and results


def _pb(oneof, holder, kind: str, d: dict | None):
    out = holder()
    if built_in(kind) and member(kind) in oneof.containing_type.fields_by_name:
        f = oneof.containing_type.fields_by_name[member(kind)]
        sub = getattr(out, f.name)
        json_format.ParseDict(standard(f.message_type, d or {}), sub, ignore_unknown_fields=True)
        sub.SetInParent()
    elif not built_in(kind):
        out.extension.update(d or {})
        out.extension.SetInParent()          # set even when empty: {"extension": {}}, as the node reads it
    return out


def _back(msg) -> dict:
    which = msg.WhichOneof("kind")
    if which is None:
        return {}
    sub = getattr(msg, which)
    if which == EXTENSION:
        return _ints(json_format.MessageToDict(sub))
    return today(sub.DESCRIPTOR, _dict(sub))


def params_pb(kind: str, d: dict | None) -> jobs_pb2.JobParams:
    """A job's params as today's JSON has them, typed: its kind's message, or an extension's own, whole."""
    return _pb(PARAMS, jobs_pb2.JobParams, kind, d)


def params_dict(p: jobs_pb2.JobParams) -> dict:
    """Typed params as today's JSON."""
    return _back(p)


def result_pb(kind: str, d: dict | None) -> jobs_pb2.JobResult | None:
    """A job's result as today's JSON has it, typed; None for none, or a built-in kind that gives nothing."""
    if d is None or (built_in(kind) and member(kind) not in RESULTS.containing_type.fields_by_name):
        return None
    return _pb(RESULTS, jobs_pb2.JobResult, kind, d)


def result_dict(r: jobs_pb2.JobResult | None) -> dict | None:
    return None if r is None else _back(r)


def bare(x):
    """Today's JSON without what's the same as leaving it out (nulls, empty lists and maps), whole numbers as ints."""
    if isinstance(x, dict):
        out = {k: bare(v) for k, v in x.items()}
        return {k: v for k, v in out.items() if v is not None and v != [] and v != {}}
    if isinstance(x, list):
        return [bare(v) for v in x]
    return _ints(x)


class Unfit(ValueError):
    """Params that don't fit their kind's message: a field it doesn't have, or a value of the wrong type."""


def params(kind: str, d: dict) -> dict:
    """A built-in kind's params, as core makes them: through the kind's message and its rules, then today's JSON,
    unchanged. Ones that don't come back the same (but for a name's leading @ or #, which the wire drops) don't fit:
    refused under test, logged and sent as they are otherwise (the wire doesn't change before the switch)."""
    if not built_in(kind):
        back, fits = "an extension's command, not a built-in kind", False
    else:
        try:
            typed = params_pb(kind, d)
            protovalidate.validate(typed)
            back = params_dict(typed)
            fits = bare(back) == bare(_names_unmarked(PARAMS.containing_type.fields_by_name[member(kind)].message_type,
                                                       d))
        except (json_format.ParseError, protovalidate.ValidationError, ValueError, TypeError) as e:
            back, fits = repr(e), False
    if not fits:
        if "pytest" in sys.modules:                     # under test
            raise Unfit(f"{kind}'s params don't fit {member(kind)}: {bare(d)!r} came back as {back!r}")
        log.error("%s's params don't fit %s: %r came back as %r", kind, member(kind), bare(d), back)
    return d
