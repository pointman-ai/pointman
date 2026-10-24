"""The Python SDK's types (TYPES-9, docs/dev/types.md "Extensions' protocol"): every message the node ⇄ extension
protocol reaches, as standard-library dataclasses with protobuf's standard JSON both ways, written to
src/messageboard/extensions/sdk/pointman_extension_types.py. An extension's environment has no protobuf, so the SDK
can't use the _pb2 classes; these are made from the same descriptors (src/pointman/descriptors.pb), and
tests/test_types_proto.py fails while they're stale. gen.sh runs it:

    python proto/tools/sdk_types.py <descriptors.pb> <out.py>

What a message's fields become: a scalar its Python value (int64s too, written as strings), an enum an IntEnum (an
unknown number kept as an int, an unknown name skipped), a message its class (None when unset), Struct a dict,
Value any JSON value, ListValue a list, Timestamp an aware datetime. A proto3 `optional` scalar or a oneof's member
is None when unset; any other scalar is its zero value, which the JSON leaves out."""

from __future__ import annotations

import sys
import textwrap
from pathlib import Path

from google.protobuf import descriptor_pb2

FD = descriptor_pb2.FieldDescriptorProto
PROTOCOL_FILE = "pointman/extension/v1/protocol.proto"
# what the protocol reaches beyond its own services' messages: a pane's content and edits, in panes.proto
EXTRA_ROOTS = (".pointman.v1.PaneContent", ".pointman.v1.PaneEdit", ".pointman.v1.PaneInput")
# well-known types, as Python's own values: (kind, annotation)
WELL_KNOWN = {
    ".google.protobuf.Struct": ("struct", "dict[str, Any]"),
    ".google.protobuf.Value": ("value", "Any"),
    ".google.protobuf.ListValue": ("list", "list[Any]"),
    ".google.protobuf.Timestamp": ("timestamp", "datetime.datetime"),
    ".google.protobuf.Any": ("any", "dict[str, Any]"),
}
SCALARS = {  # proto type -> (kind, annotation, zero)
    FD.TYPE_DOUBLE: ("double", "float", "0.0"), FD.TYPE_FLOAT: ("double", "float", "0.0"),
    FD.TYPE_INT64: ("int64", "int", "0"), FD.TYPE_UINT64: ("int64", "int", "0"),
    FD.TYPE_SINT64: ("int64", "int", "0"), FD.TYPE_FIXED64: ("int64", "int", "0"),
    FD.TYPE_SFIXED64: ("int64", "int", "0"),
    FD.TYPE_INT32: ("int32", "int", "0"), FD.TYPE_UINT32: ("int32", "int", "0"),
    FD.TYPE_SINT32: ("int32", "int", "0"), FD.TYPE_FIXED32: ("int32", "int", "0"),
    FD.TYPE_SFIXED32: ("int32", "int", "0"),
    FD.TYPE_BOOL: ("bool", "bool", "False"), FD.TYPE_STRING: ("string", "str", '""'),
    FD.TYPE_BYTES: ("bytes", "bytes", 'b""'),
}

RUNTIME = '''
from __future__ import annotations

import base64
import datetime
import enum
import math
import re
from dataclasses import dataclass, field as _field
from typing import Any

_ZERO = {"double": 0.0, "int64": 0, "int32": 0, "bool": False, "string": "", "bytes": b"", "enum": 0}


class _Skip(Exception):
    """A value the JSON gives that this side doesn't know (an enum's name from a newer node): left unset."""


class Message:
    """A message: its fields as a dataclass's, and protobuf's standard JSON both ways."""

    _SPEC: tuple = ()           # (name, json name, kind, type, card, oneof), set below each class
    _ONEOFS: dict = {}          # a oneof's name -> its members' names

    def to_json(self) -> dict:
        """Protobuf's standard JSON: camelCase names, int64s as strings, enums by name, unset fields left out."""
        out = {}
        for name, json_name, kind, typ, card, _ in self._SPEC:
            v = getattr(self, name)
            if v is None:
                continue
            if card == "rep":
                if v:
                    out[json_name] = [_out(kind, typ, x) for x in v]
            elif card == "map":
                if v:
                    out[json_name] = {str(k).lower() if isinstance(k, bool) else str(k): _out(kind, typ, x)
                                      for k, x in v.items()}
            elif card == "opt" or v != _ZERO.get(kind, None):
                out[json_name] = _out(kind, typ, v)
        return out

    @classmethod
    def from_json(cls, value: dict | None):
        """From protobuf's standard JSON (its camelCase names or the .proto's): what this side doesn't know, a
        field, an enum's name, is skipped, never refused."""
        if value is None:
            return cls()
        if not isinstance(value, dict):
            raise ValueError(f"{cls.__qualname__} is a JSON object, not {type(value).__name__}")
        given = {}
        for name, json_name, kind, typ, card, _ in cls._SPEC:
            raw = value.get(json_name, value.get(name)) if json_name in value or name in value else None
            if raw is None:
                continue
            try:
                if card == "rep":
                    got = []
                    for x in raw:
                        try:
                            got.append(_in(kind, typ, x))
                        except _Skip:
                            pass
                elif card == "map":
                    got = {}
                    for k, x in raw.items():
                        try:
                            got[k] = _in(kind, typ, x)
                        except _Skip:
                            pass
                else:
                    got = _in(kind, typ, raw)
            except _Skip:
                continue
            except (ValueError, TypeError) as e:
                raise ValueError(f"{cls.__qualname__}.{name}: {e}") from None
            given[name] = got
        return cls(**given)

    def which(self, oneof: str) -> str | None:
        """The member of a oneof that's set, by its field's name, or None."""
        return next((m for m in self._ONEOFS[oneof] if getattr(self, m) is not None), None)


def _out(kind: str, typ, v):
    if kind == "message":
        return v.to_json()
    if kind == "int64":
        return str(int(v))
    if kind == "double":
        f = float(v)
        if math.isnan(f):
            return "NaN"
        if math.isinf(f):
            return "Infinity" if f > 0 else "-Infinity"
        return f
    if kind == "int32":
        return int(v)
    if kind == "bytes":
        return base64.b64encode(v).decode("ascii")
    if kind == "enum":
        try:
            return typ(v).name
        except ValueError:
            return int(v)
    if kind == "timestamp":
        return _timestamp_out(v)
    return v            # bool, string, struct, value, list, any: as they are


def _in(kind: str, typ, raw):
    if kind == "message":
        return typ.from_json(raw)
    if kind in ("int64", "int32"):
        if isinstance(raw, bool) or not isinstance(raw, (int, float, str)):
            raise TypeError(f"{raw!r} isn't a number")
        n = int(raw) if not isinstance(raw, float) else int(raw)
        if isinstance(raw, float) and raw != n:
            raise ValueError(f"{raw!r} isn't a whole number")
        return n
    if kind == "double":
        if isinstance(raw, str):
            return {"NaN": math.nan, "Infinity": math.inf, "-Infinity": -math.inf}.get(raw) or float(raw)
        if isinstance(raw, bool) or not isinstance(raw, (int, float)):
            raise TypeError(f"{raw!r} isn't a number")
        return float(raw)
    if kind == "bool":
        if not isinstance(raw, bool):
            raise TypeError(f"{raw!r} isn't true or false")
        return raw
    if kind == "string":
        if not isinstance(raw, str):
            raise TypeError(f"{raw!r} isn't a string")
        return raw
    if kind == "bytes":
        s = raw.replace("-", "+").replace("_", "/")
        return base64.b64decode(s + "=" * (-len(s) % 4))
    if kind == "enum":
        if isinstance(raw, str):
            try:
                return typ[raw]
            except KeyError:
                raise _Skip from None
        if isinstance(raw, int) and not isinstance(raw, bool):
            try:
                return typ(raw)
            except ValueError:
                return raw                  # open: a number this side doesn't know is kept
        raise TypeError(f"{raw!r} isn't an enum's name or number")
    if kind == "struct" or kind == "any":
        if not isinstance(raw, dict):
            raise TypeError(f"{raw!r} isn't a JSON object")
        return raw
    if kind == "list":
        if not isinstance(raw, list):
            raise TypeError(f"{raw!r} isn't a JSON array")
        return raw
    if kind == "timestamp":
        return _timestamp_in(raw)
    return raw          # value: any JSON


_RFC3339 = re.compile(r"^(\\d{4}-\\d\\d-\\d\\dT\\d\\d:\\d\\d:\\d\\d)(?:\\.(\\d{1,9}))?(Z|[+-]\\d\\d:\\d\\d)$")


def _timestamp_in(raw) -> datetime.datetime:
    m = _RFC3339.match(raw) if isinstance(raw, str) else None
    if m is None:
        raise ValueError(f"{raw!r} isn't an RFC 3339 time")
    at = datetime.datetime.fromisoformat(m.group(1) + ("+00:00" if m.group(3) == "Z" else m.group(3)))
    micros = int((m.group(2) or "0").ljust(9, "0")[:6])
    return at.replace(microsecond=micros).astimezone(datetime.timezone.utc)


def _timestamp_out(v: datetime.datetime) -> str:
    if v.tzinfo is None:
        v = v.replace(tzinfo=datetime.timezone.utc)
    v = v.astimezone(datetime.timezone.utc)
    frac = "" if not v.microsecond else f".{v.microsecond // 1000:03d}" if v.microsecond % 1000 == 0 \\
        else f".{v.microsecond:06d}"
    return v.strftime("%Y-%m-%dT%H:%M:%S") + frac + "Z"
'''


class Gen:
    def __init__(self, fds: descriptor_pb2.FileDescriptorSet):
        self.messages: dict[str, tuple] = {}     # full name -> (DescriptorProto, file, location path)
        self.enums: dict[str, tuple] = {}
        self.comments: dict[tuple, str] = {}     # (file, path) -> leading comment
        self.files = {f.name: f for f in fds.file}
        for f in fds.file:
            for loc in f.source_code_info.location:
                if loc.leading_comments:
                    self.comments[(f.name, tuple(loc.path))] = loc.leading_comments
            self._index(f, "." + f.package, f.message_type, f.enum_type, ())

    def _index(self, f, prefix, msgs, enums, path):
        for i, e in enumerate(enums):
            self.enums[f"{prefix}.{e.name}"] = (e, f.name, path + ((4 if path else 5), i))
        for i, m in enumerate(msgs):
            here = path + ((3 if path else 4), i)
            self.messages[f"{prefix}.{m.name}"] = (m, f.name, here)
            self._index(f, f"{prefix}.{m.name}", m.nested_type, m.enum_type, here)

    # ------------------------------------------------------------ what's reached

    def reach(self) -> tuple[set, set]:
        proto = self.files[PROTOCOL_FILE]
        todo = [t for s in proto.service for m in s.method for t in (m.input_type, m.output_type)]
        todo += EXTRA_ROOTS
        msgs, enums = set(), set()
        while todo:
            t = todo.pop()
            if t in msgs or t in WELL_KNOWN or t == ".google.protobuf.Empty":
                continue
            msgs.add(t)
            for fld in self.messages[t][0].field:
                if fld.type == FD.TYPE_MESSAGE:
                    todo.append(fld.type_name)
                elif fld.type == FD.TYPE_ENUM:
                    enums.add(fld.type_name)
        return msgs, enums

    # ------------------------------------------------------------ names

    def pyname(self, full: str) -> str:
        """A type's Python name: its name in its package, nested as nested classes (PaneOpenResponse.Page)."""
        for pkg in (".pointman.extension.v1.", ".pointman.v1."):
            if full.startswith(pkg):
                return full[len(pkg):]
        raise ValueError(f"{full} is outside the protocol's packages")

    def is_map(self, fld) -> bool:
        return fld.type == FD.TYPE_MESSAGE and fld.label == FD.LABEL_REPEATED and \
            self.messages.get(fld.type_name, (descriptor_pb2.DescriptorProto(),))[0].options.map_entry

    def kind(self, fld) -> tuple[str, str, str | None]:
        """(kind, annotation, the type's Python name or None) for one value of a field."""
        if fld.type == FD.TYPE_MESSAGE:
            if fld.type_name in WELL_KNOWN:
                k, ann = WELL_KNOWN[fld.type_name]
                return k, ann, None
            name = self.pyname(fld.type_name)
            return "message", name, name
        if fld.type == FD.TYPE_ENUM:
            name = self.pyname(fld.type_name)
            return "enum", name, name
        k, ann, _ = SCALARS[fld.type]
        return k, ann, None

    # ------------------------------------------------------------ writing

    def doc(self, fname: str, path: tuple, indent: str) -> list[str]:
        text = self.comments.get((fname, path))
        if not text:
            return []
        lines = [ln.rstrip() for ln in textwrap.dedent(text).strip("\n").splitlines()]
        return [f"{indent}# {ln}".rstrip() for ln in lines]

    def docstring(self, fname: str, path: tuple, indent: str) -> list[str]:
        text = self.comments.get((fname, path))
        if not text:
            return []
        body = " ".join(ln.strip() for ln in text.strip().splitlines()).replace("\\", "\\\\").replace('"""', "'''")
        wrapped = textwrap.wrap(body, 112 - len(indent))
        if len(wrapped) == 1:
            return [f'{indent}"""{wrapped[0]}"""']
        return [f'{indent}"""{wrapped[0]}', *(f"{indent}{ln}" for ln in wrapped[1:]), f'{indent}"""']

    def write_enum(self, full: str, indent: str) -> list[str]:
        e, fname, path = self.enums[full]
        out = [f"{indent}class {e.name}(enum.IntEnum):"]
        out += self.docstring(fname, path, indent + "    ")
        for i, v in enumerate(e.value):
            out += self.doc(fname, path + (2, i), indent + "    ")
            out.append(f"{indent}    {v.name} = {v.number}")
        return out

    def containers(self, msgs: set, enums: set) -> set:
        """Messages the protocol doesn't reach that hold one it does (Health, for Health.Part): written as plain
        classes with only those inside."""
        out = set()
        for t in msgs | enums:
            parent = t.rsplit(".", 1)[0]
            while parent in self.messages:
                if parent not in msgs:
                    out.add(parent)
                parent = parent.rsplit(".", 1)[0]
        return out

    def write_nested(self, full: str, msgs: set, enums: set, indent: str, specs: list[str]) -> list[str]:
        m = self.messages[full][0]
        out = []
        for ne in m.enum_type:
            if f"{full}.{ne.name}" in enums:
                out += [""] + self.write_enum(f"{full}.{ne.name}", indent)
        for nm in m.nested_type:
            nm_full = f"{full}.{nm.name}"
            if nm_full in msgs and not nm.options.map_entry:
                out += self.write_message(nm_full, msgs, enums, indent, specs)
            elif nm_full in self.held:
                out += self.write_container(nm_full, msgs, enums, indent, specs)
        return out

    def write_container(self, full: str, msgs: set, enums: set, indent: str, specs: list[str]) -> list[str]:
        m, fname, path = self.messages[full]
        out = ["", f"{indent}class {m.name}:"]
        out += self.docstring(fname, path, indent + "    ") or [f'{indent}    """Only what the protocol reaches of it."""']
        return out + self.write_nested(full, msgs, enums, indent + "    ", specs)

    def write_message(self, full: str, msgs: set, enums: set, indent: str, specs: list[str]) -> list[str]:
        m, fname, path = self.messages[full]
        out = ["", f"{indent}@dataclass(kw_only=True)", f"{indent}class {m.name}(Message):"]
        out += self.docstring(fname, path, indent + "    ")
        inner = indent + "    "
        out += self.write_nested(full, msgs, enums, inner, specs)
        real_oneofs = {i: o.name for i, o in enumerate(m.oneof_decl)
                       if not all(f.proto3_optional for f in m.field if f.HasField("oneof_index") and f.oneof_index == i)}
        rows, oneofs = [], {}
        if m.field:
            out.append("")
        for i, fld in enumerate(m.field):
            out += self.doc(fname, path + (2, i), inner)
            name = fld.name
            oneof = real_oneofs.get(fld.oneof_index) if fld.HasField("oneof_index") else None
            if oneof:
                oneofs.setdefault(oneof, []).append(name)
            if self.is_map(fld):
                entry = self.messages[fld.type_name][0]
                key, val = entry.field[0], entry.field[1]
                vkind, vann, vtype = self.kind(val)
                kann = SCALARS[key.type][1]
                out.append(f"{inner}{name}: dict[{kann}, {vann}] = _field(default_factory=dict)")
                rows.append((name, fld.json_name, vkind, vtype, "map", oneof))
                continue
            kind, ann, typ = self.kind(fld)
            if fld.label == FD.LABEL_REPEATED:
                out.append(f"{inner}{name}: list[{ann}] = _field(default_factory=list)")
                card = "rep"
            elif fld.type == FD.TYPE_MESSAGE or fld.proto3_optional or oneof:
                out.append(f"{inner}{name}: {ann} | None = None")
                card = "opt"
            else:
                zero = "0" if kind == "enum" else SCALARS[fld.type][2]
                out.append(f"{inner}{name}: {ann} = {zero}")
                card = "one"
            rows.append((name, fld.json_name, kind, typ, card, oneof))
        qual = self.pyname(full)
        spec = ", ".join(f"({n!r}, {j!r}, {k!r}, {t or 'None'}, {c!r}, {o!r})" for n, j, k, t, c, o in rows)
        specs.append(f"{qual}._SPEC = ({spec}{',' if len(rows) == 1 else ''})")
        if oneofs:
            specs.append(f"{qual}._ONEOFS = {dict((k, tuple(v)) for k, v in oneofs.items())!r}")
        if not m.field and not m.nested_type and not m.enum_type:
            out.append(f"{inner}pass")
        return out

    def module(self) -> str:
        msgs, enums = self.reach()
        self.held = self.containers(msgs, enums)
        out = ['"""Generated by proto/tools/sdk_types.py from src/pointman/descriptors.pb (proto/tools/gen.sh): edit the',
               '.proto, not this.', '',
               "The node ⇄ extension protocol (proto/pointman/extension/v1/protocol.proto, TYPES-9) and every message it",
               "reaches, as standard-library dataclasses: an extension's environment has no protobuf. Each has to_json() and",
               "from_json() in protobuf's standard JSON, and METHODS has each JSON-RPC method's messages.",
               '"""', RUNTIME.rstrip()]
        specs: list[str] = []
        for fname in (f.name for f in self.files.values()):
            f = self.files[fname]
            prefix = "." + f.package
            tops_e = [f"{prefix}.{e.name}" for e in f.enum_type if f"{prefix}.{e.name}" in enums]
            tops_m = [f"{prefix}.{m.name}" for m in f.message_type if f"{prefix}.{m.name}" in msgs | self.held]
            if not tops_e and not tops_m:
                continue
            out += ["", "", f"# ---------------------------------------------------------------- {fname}"]
            for e in tops_e:
                out += ["", ""] + self.write_enum(e, "")
            for m in tops_m:
                write = self.write_message if m in msgs else self.write_container
                out += [""] + write(m, msgs, enums, "", specs)
        out += ["", "", "# ---------------------------------------------------------------- fields, set once every class is",
                ""] + specs
        out += self.method_table()
        return "\n".join(out) + "\n"

    def method_table(self) -> list[str]:
        import re
        proto = self.files[PROTOCOL_FILE]
        rows = []
        for s, answers in (("ExtensionProcessService", "extension"), ("ExtensionHostService", "node")):
            svc = next(x for x in proto.service if x.name == s)
            for m in svc.method:
                words = re.findall(r"[A-Z][a-z0-9]*", m.name)
                name = words[0].lower() + ("." + "_".join(w.lower() for w in words[1:]) if len(words) > 1 else "")
                result = "None" if m.output_type == ".google.protobuf.Empty" else self.pyname(m.output_type)
                rows.append(f"    {name!r}: Method({name!r}, {m.name!r}, {answers!r}, {self.pyname(m.input_type)}, "
                            f"{result}),")
        return ["", "", "@dataclass(frozen=True)", "class Method:",
                '    """One JSON-RPC method: its name (its rpc\'s, PaneOpen is pane.open), who answers it ("extension": the',
                '    node asks; "node": the extension asks), and its messages. No result: a notification, never answered."""',
                "    name: str", "    rpc: str", "    answers: str", "    params: type", "    result: type | None", "", "",
                "METHODS: dict[str, Method] = {", *rows, "}",
                "# a request's method, by its params' class", "METHOD_OF: dict[type, str] = {m.params: m.name for m in METHODS.values()}"]


def main() -> None:
    src, dest = Path(sys.argv[1]), Path(sys.argv[2])
    fds = descriptor_pb2.FileDescriptorSet()
    fds.ParseFromString(src.read_bytes())
    dest.parent.mkdir(parents=True, exist_ok=True)
    dest.write_text(Gen(fds).module(), encoding="utf-8")


if __name__ == "__main__":
    main()
