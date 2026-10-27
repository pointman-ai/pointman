"""The OpenAPI of the calls from the .proto files (TYPES-4, docs/dev/types.md): each implemented call's path and method
from its doors, and each message as the JSON schema of its protobuf standard JSON, so the apps' Swift client is
generated from the same files (TYPES-11). Served at /v1/openapi.json since the switch (TYPES-12). A call whose path
ends in a named kind's id has its twin by name beside it (TYPES-20): `…/tasks:get`, the reference in the query
(`task=MB-12`) or the body."""

from __future__ import annotations

import re

from google.protobuf import descriptor_pb2

from buf.validate import validate_pb2

from .doors import comments, descriptors, doors

F = descriptor_pb2.FieldDescriptorProto
WELL_KNOWN = {".google.protobuf.Timestamp": {"type": "string", "format": "date-time"},
              ".google.protobuf.Duration": {"type": "string", "pattern": r"^-?\d+(\.\d+)?s$"},
              ".google.protobuf.FieldMask": {"type": "string", "description": "field paths, comma-separated"},
              ".google.protobuf.Struct": {"type": "object"},
              ".google.protobuf.Value": {},
              ".google.protobuf.ListValue": {"type": "array", "items": {}},
              # protobuf's JSON of an Any: its type's URL as `@type`, beside that message's own fields (typesapps, 5918 [20006])
              ".google.protobuf.Any": {"type": "object", "properties": {"@type": {"type": "string"}}, "required": ["@type"],
                                       "additionalProperties": True}}
NAMED = {".google.type.Date": ("Date", {"type": "object", "properties": {"year": {"type": "integer"},
                                                                        "month": {"type": "integer"},
                                                                        "day": {"type": "integer"}}})}
SCALAR = {F.TYPE_DOUBLE: {"type": "number"}, F.TYPE_FLOAT: {"type": "number"}, F.TYPE_BOOL: {"type": "boolean"},
          F.TYPE_STRING: {"type": "string"}, F.TYPE_BYTES: {"type": "string", "format": "byte"},
          F.TYPE_INT32: {"type": "integer", "format": "int32"}, F.TYPE_SINT32: {"type": "integer", "format": "int32"},
          F.TYPE_SFIXED32: {"type": "integer", "format": "int32"}, F.TYPE_UINT32: {"type": "integer", "format": "int64"},
          F.TYPE_FIXED32: {"type": "integer", "format": "int64"},
          # 64-bit numbers are strings in protobuf's JSON
          F.TYPE_INT64: {"type": "string", "format": "int64"}, F.TYPE_SINT64: {"type": "string", "format": "int64"},
          F.TYPE_SFIXED64: {"type": "string", "format": "int64"}, F.TYPE_UINT64: {"type": "string", "format": "uint64"},
          F.TYPE_FIXED64: {"type": "string", "format": "uint64"}}


def needed(field) -> bool:
    """A field protovalidate requires: `required`, or a list with at least one."""
    if not field.options.HasExtension(validate_pb2.field):
        return False
    rules = field.options.Extensions[validate_pb2.field]
    return rules.required or (rules.HasField("repeated") and rules.repeated.min_items > 0)


def schema_name(full: str) -> str:
    """.pointman.v1.CreatePostRequest -> CreatePostRequest; a nested one joins its parents (Task.Priority -> TaskPriority)."""
    return "".join(full.removeprefix(".pointman.v1.").split("."))


def spec(impls, version: str) -> dict:
    """The OpenAPI document of the calls in `impls`, at this version of the API."""
    fds = descriptors()
    messages, enums, notes = {}, {}, {}

    def walk(f, msg, prefix, path):
        full = f"{prefix}.{msg.name}"
        messages[full] = (msg, f, path)
        for i, inner in enumerate(msg.nested_type):
            walk(f, inner, full, path + (3, i))
        for e in msg.enum_type:
            enums[f"{full}.{e.name}"] = e

    for f in fds.file:
        notes[f.name] = comments(f)
        for i, m in enumerate(f.message_type):
            walk(f, m, f".{f.package}", (4, i))
        for e in f.enum_type:
            enums[f".{f.package}.{e.name}"] = e

    wanted: dict[str, dict] = {}

    def ref(full: str) -> dict:
        if full in WELL_KNOWN:
            return dict(WELL_KNOWN[full])
        if full in NAMED:   # one schema however many fields hold it
            name, schema = NAMED[full]
            wanted.setdefault(name, schema)
            return {"$ref": f"#/components/schemas/{name}"}
        if full in enums:   # an open list (types.md, "Four rules", rule 3): a string, its known values said, never a
            # closed enum, so a client generated from this reads a value a newer core adds rather than failing the
            # whole answer (loupe, thread 10873 [11045]; v1ext, thread 20439 [20880])
            name = schema_name(full)
            wanted.setdefault(name, {"type": "string", "description": "Known values: " + ", ".join(
                v.name for v in enums[full].value)})
            return {"$ref": f"#/components/schemas/{name}"}
        name = schema_name(full)
        if name not in wanted:
            wanted[name] = {}
            wanted[name] = message_schema(full)
        return {"$ref": f"#/components/schemas/{name}"}

    def field_schema(field) -> dict:
        """A field's schema, a list's as an array of it (a map's as an object of its values)."""
        s = ref(field.type_name) if field.type in (F.TYPE_MESSAGE, F.TYPE_ENUM) else dict(SCALAR[field.type])
        if field.label == F.LABEL_REPEATED:
            entry = messages.get(field.type_name)
            if entry and entry[0].options.map_entry:
                value = entry[0].field[1]
                inner = ref(value.type_name) if value.type in (F.TYPE_MESSAGE, F.TYPE_ENUM) else dict(SCALAR[value.type])
                return {"type": "object", "additionalProperties": inner}
            return {"type": "array", "items": s}
        return s

    def query_schema(input_full: str, d: dict) -> dict:
        """A query parameter's schema: its field's type (`limit` an integer, `unread` a boolean), a reference as its
        text (its id or its name: `task=MB-12`), and a field of `page` by its own name (typesapps, 5918 [20006])."""
        msg, name = messages[input_full][0], d["at"][0] if "ref" in d else d["name"]
        if "ref" in d:   # (a list's every one: the key again)
            field = next(f for f in msg.field if f.name == name)
            return {"type": "array", "items": {"type": "string"}} if field.label == F.LABEL_REPEATED else \
                {"type": "string"}
        field = next((f for f in msg.field if f.name == name), None)
        if field is None:   # after, limit: a field of the request's page
            field = next((g for f in msg.field if f.type == F.TYPE_MESSAGE and f.type_name in messages
                          for g in messages[f.type_name][0].field if g.name == name), None)
        if field is None:
            return {"type": "string"}
        if field.type_name == ".google.type.Date":   # its text, as from_query reads it: ?day=2026-10-11 (typesapps, [20158])
            return {"type": "string", "format": "date"}
        if field.type == F.TYPE_MESSAGE and field.type_name not in WELL_KNOWN and field.type_name not in NAMED:
            one = {"type": "string"}   # an id or a ref, given as its text
            return {"type": "array", "items": one} if field.label == F.LABEL_REPEATED else one
        return field_schema(field)

    def message_schema(full: str) -> dict:
        msg, f, path = messages[full]
        props = {}
        for i, field in enumerate(msg.field):
            s = field_schema(field)
            if doc := notes[f.name].get(path + (2, i)):
                s = {**s, "description": doc} if "$ref" not in s else {"allOf": [s], "description": doc}
            props[field.json_name] = s
        out = {"type": "object", "properties": props}
        if required := [g.json_name for g in msg.field if needed(g)]:
            out["required"] = required
        if doc := notes[f.name].get(path):
            out["description"] = doc
        return out

    paths: dict[str, dict] = {}
    services = {svc.name: svc for f in fds.file if f.package == "pointman.v1" for svc in f.service}
    for s in doors(fds)["services"]:
        for door in s["methods"]:
            if f"{s['service']}.{door['method']}" not in impls:
                continue
            desc = next(x for x in services[s["service"]].method if x.name == door["method"])
            op = {"operationId": door["method"][0].lower() + door["method"][1:], "summary": door["doc"],
                  "tags": [s["service"]],
                  "responses": {"201" if door["method"].startswith("Create") else "200": {
                      "description": door["response"],
                      "content": {"application/json": {"schema": ref(desc.output_type)}}}}}
            for path, by_name in ((door["path"], False), (door["twin"], True)):
                if path is None:
                    continue
                one = dict(op, operationId=op["operationId"] + ("ByName" if by_name else ""))
                in_path = re.findall(r"\{([\w.]+)\}", path)   # (a field's field, AIP-134's {block.id}, by its path)
                held = {v.split(".")[0] for v in in_path}
                params = [{"name": v, "in": "path", "required": True, "schema": {"type": "string"}} for v in in_path]
                if door["where"] == "body":
                    one["requestBody"] = {"required": True,
                                          "content": {"application/json": {"schema": ref(desc.input_type)}}}
                else:   # a reference once, under its field's name (either half, by its shape), any other by its name
                    named = {}
                    for f in door["fields"]:
                        key = f["at"][0] if "ref" in f else f["name"]
                        if key not in held and key not in named:
                            named[key] = {"name": key, "in": "query", "required": f["required"] and "ref" not in f,
                                          "schema": query_schema(desc.input_type, f), "description": f["doc"]}
                    params += named.values()
                if params:
                    one["parameters"] = params
                paths.setdefault(path, {})[door["http"].lower()] = one
    # the stream's frames (stream.proto) aren't calls, but the apps decode them with the same generated types and the
    # same JSON rules: Frame and all it holds go in the components too (TYPES-12)
    ref(".pointman.v1.Frame")
    return {"openapi": "3.1.0", "info": {"title": "Pointman API, from the .proto files", "version": version},
            "servers": [{"url": "/"}], "paths": paths,
            "components": {"schemas": dict(sorted(wanted.items()))}}
