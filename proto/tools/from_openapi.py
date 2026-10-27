"""Today's /v1 as .proto drafts (TYPES-5, step 2: docs/dev/types.md): a one-off converter from the served OpenAPI to one
draft file per area (its tag), in proto/draft/pointman/v1, for each to be typed by hand and moved into proto/pointman/v1.

    uv run python proto/tools/from_openapi.py openapi.json [proto/draft]

What it can tell, it writes: each schema a message (snake_case fields, an id field as its kind's Ref when its example's
prefix names one in proto/tools/refs.toml, `*_at` times as Timestamps, string enums as prefixed enums, optional scalars
as proto3 `optional`, free objects as Struct), each operation a call in `<Area>Service` with its own request and
response, and its old route as a comment. Drafts are package pointman.draft, every schema once in models.proto, so
nothing collides with the typed files or imports in a circle. What it can't, it marks `// TODO(types):` with why: a
union of types, a list of lists, an id whose kind it doesn't know. Run it again on a newer OpenAPI before typing an
area: it only ever writes drafts."""

from __future__ import annotations

import json
import re
import sys
import tomllib
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
# each kind's Ref by its id's prefix (TYPES-20): task → TaskRef
BY_PREFIX = {spec["prefix"]: "".join(w.capitalize() for w in kind.split("_")) + "Ref"
             for kind, spec in tomllib.loads((ROOT / "proto/tools/refs.toml").read_text()).items() if "prefix" in spec}


def snake(name: str) -> str:
    s = re.sub(r"(?<=[a-z0-9])(?=[A-Z])", "_", name)
    return re.sub(r"[^a-z0-9_]", "_", s.lower()).strip("_") or "field"


def pascal(name: str) -> str:
    return "".join(p[:1].upper() + p[1:] for p in re.split(r"[^A-Za-z0-9]+", name) if p)


def upper(name: str) -> str:
    return snake(name).upper()


class Area:
    def __init__(self, tag: str):
        self.tag, self.messages, self.enums, self.rpcs, self.imports = tag, {}, {}, [], set()


def convert(spec: dict) -> dict[str, Area]:
    schemas = spec["components"]["schemas"]
    areas: dict[str, Area] = {}
    models = Area("models")   # every schema, once: the areas import it, so no two areas import each other

    def area(tag: str) -> Area:
        return areas.setdefault(tag, Area(tag))

    def field_type(a: Area, msg: str, name: str, s: dict) -> tuple[str, str, str]:
        """(label, type, note) of one property."""
        if "anyOf" in s:
            kinds = [x for x in s["anyOf"] if x.get("type") != "null"]
            optional = len(kinds) < len(s["anyOf"])
            if len(kinds) == 1:
                label, typ, note = field_type(a, msg, name, {**kinds[0], **{k: v for k, v in s.items() if k != "anyOf"}})
                return ("optional" if optional and label == "" and typ in SCALARS else label), typ, note
            a.imports.add("google/protobuf/struct.proto")
            return "", "google.protobuf.Value", f"TODO(types): one of {', '.join(x.get('type', 'a ref') for x in kinds)}"
        if "$ref" in s:
            ref = s["$ref"].split("/")[-1]
            use(a, ref)
            return "", message_name(ref), ""
        t = s.get("type")
        if t == "array":
            items = s.get("items", {})
            if items.get("type") == "array":
                a.imports.add("google/protobuf/struct.proto")
                return "repeated", "google.protobuf.ListValue", "TODO(types): a list of lists"
            _, typ, note = field_type(a, msg, name, items)
            return "repeated", typ, note
        if t == "object" or t is None:
            if "properties" in s:
                return "", inline(a, msg, name, s), ""
            a.imports.add("google/protobuf/struct.proto")
            return "", "google.protobuf.Struct", "TODO(types): a free object" if t == "object" else "TODO(types): untyped"
        if t == "string":
            if "enum" in s:
                return "", enum(a, msg, name, s["enum"]), ""
            ex = (s.get("examples") or [None])[0]
            m = re.match(r"^([a-z]+)_\d+$", str(ex)) if ex else None
            if m and m.group(1) in BY_PREFIX:
                a.imports.add("pointman/v1/refs.proto")
                return "", "pointman.v1." + BY_PREFIX[m.group(1)], ""
            if m:
                return "", "string", f"TODO(types): an id with prefix {m.group(1)}_, which refs.toml hasn't"
            if name.endswith("_at") or s.get("format") == "date-time":
                a.imports.add("google/protobuf/timestamp.proto")
                return "", "google.protobuf.Timestamp", ""
            return "", "string", ""
        if t == "integer":
            return "", "int64" if re.search(r"bytes|size|_ms$|ms_|count_total", name) else "int32", ""
        if t == "number":
            return "", "double", ""
        if t == "boolean":
            return "", "bool", ""
        return "", "string", f"TODO(types): {t}"

    def message_name(ref: str) -> str:
        return pascal(ref)

    def use(a: Area, ref: str):
        if a is not models:
            a.imports.add("draft/pointman/v1/models.proto")
        name = message_name(ref)
        if name in models.messages:
            return
        models.messages[name] = None   # (being written: refs back to it are fine)
        models.messages[name] = body(models, name, schemas[ref])

    def inline(a: Area, msg: str, name: str, s: dict) -> str:
        sub = f"{msg}{pascal(name)}"
        a.messages[sub] = body(a, sub, s)
        return sub

    def enum(a: Area, msg: str, name: str, values: list) -> str:
        e = f"{msg}{pascal(name)}"
        a.enums[e] = [str(v) for v in values]
        return e

    def body(a: Area, name: str, s: dict) -> list[tuple]:
        fields = []
        for i, (prop, ps) in enumerate((s.get("properties") or {}).items(), 1):
            f = snake(prop)
            label, typ, note = field_type(a, name, f, ps)
            doc = (ps.get("description") or "").strip()
            fields.append((label, typ, f, i, doc, note))
        return fields

    for path, ops in spec["paths"].items():
        for method, op in ops.items():
            if method not in ("get", "post", "put", "patch", "delete"):
                continue
            a = area((op.get("tags") or ["misc"])[0])
            rpc = pascal(op.get("operationId") or f"{method}_{path}")
            req = []
            for p in op.get("parameters") or []:
                label, typ, note = field_type(a, f"{rpc}Request", snake(p["name"]), p.get("schema") or {})
                if p.get("in") == "header":
                    continue
                req.append((label, typ, snake(p["name"]), (p.get("description") or "").strip(), note))
            body_schema = ((op.get("requestBody") or {}).get("content") or {}).get("application/json", {}).get("schema")
            if body_schema:
                label, typ, note = field_type(a, f"{rpc}Request", "body", body_schema)
                req.append((label, typ, "body", "the body", note))
            resp = next((r for code, r in (op.get("responses") or {}).items() if code.startswith("2")), {})
            resp_schema = ((resp.get("content") or {}).get("application/json") or {}).get("schema")
            out = []
            if resp_schema:
                label, typ, note = field_type(a, f"{rpc}Response", "result", resp_schema)
                out.append((label, typ, "result", "", note))
            a.messages[f"{rpc}Request"] = [(l, t, n, i, d, nt) for i, (l, t, n, d, nt) in enumerate(req, 1)]
            a.messages[f"{rpc}Response"] = [(l, t, n, i, d, nt) for i, (l, t, n, d, nt) in enumerate(out, 1)]
            a.rpcs.append((rpc, method.upper(), path, (op.get("summary") or op.get("description") or "").strip()))
    areas["models"] = models
    return areas


SCALARS = {"string", "int32", "int64", "double", "bool", "bytes"}


def render(a: Area) -> str:
    lines = [f"// DRAFT, converted from today's /v1 OpenAPI by proto/tools/from_openapi.py (TYPES-5): type it by hand, then",
             f"// move it into proto/pointman/v1 (docs/dev/types.md). Area: {a.tag}.",
             'syntax = "proto3";', "", "package pointman.draft;", ""]
    for imp in sorted(i for i in a.imports if not i.startswith("draft:")):
        lines.append(f'import "{imp}";')
    lines.append("")
    if a.rpcs:
        lines.append(f"service {pascal(a.tag)}Service {{")
        for rpc, method, path, doc in a.rpcs:
            if doc:
                lines.append(f"  // {' '.join(doc.split())[:300]}")
            lines.append(f"  // was: {method} /v1{path}")
            lines.append(f"  rpc {rpc}({rpc}Request) returns ({rpc}Response);")
        lines.append("}")
    for name, values in sorted(a.enums.items()):
        prefix = upper(name)
        lines += ["", f"enum {name} {{", f"  {prefix}_UNSPECIFIED = 0;"]
        lines += [f"  {prefix}_{upper(v) or 'EMPTY'} = {i};" for i, v in enumerate(values, 1)]
        lines.append("}")
    for name, fields in a.messages.items():
        if fields is None:
            continue
        lines += ["", f"message {name} {{"]
        for label, typ, f, i, doc, note in fields:
            if doc:
                lines.append(f"  // {' '.join(doc.split())[:300]}")
            if note:
                lines.append(f"  // {note}")
            lines.append(f"  {(label + ' ') if label else ''}{typ} {f} = {i};")
        lines.append("}")
    return "\n".join(lines) + "\n"


def main(src: str, out: str) -> None:
    areas = convert(json.loads(Path(src).read_text()))
    dest = Path(out) / "pointman" / "v1"
    dest.mkdir(parents=True, exist_ok=True)
    counts = defaultdict(int)
    for a in areas.values():
        text = render(a)
        (dest / f"{snake(a.tag)}.proto").write_text(text)
        counts["files"] += 1
        counts["calls"] += len(a.rpcs)
        counts["todo"] += text.count("TODO(types)")
    print(json.dumps(counts))


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2] if len(sys.argv) > 2 else str(ROOT / "proto/draft"))
