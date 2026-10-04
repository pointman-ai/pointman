"""Core's /v1 spec as Apple's swift-openapi-generator reads it (ios/Tools/generate-v1-client.sh).

Pydantic writes an optional field as `anyOf: [<its type>, {"type": "null"}]`, which the generator
skips ("Schema null is not supported"), so those fields would vanish from the Swift types. Here each
becomes its type (or the anyOf of its types, without the null), and a property drops out of `required`: the Swift field is an optional, which
reads both a null and a missing value. A map's values and a list's items lose the null the same way.
Nothing else changes.
"""

import json
import sys


def unwrap(schema):
    """`anyOf: [X, null]` -> X (keeping the outer description and title), and `anyOf: [X, Y, null]`
    -> `anyOf: [X, Y]` (a version's timeline: an object or a list); None if it has no null."""
    options = schema.get("anyOf")
    if not isinstance(options, list) or len(options) < 2:
        return None
    rest = [o for o in options if o != {"type": "null"}]
    if len(rest) == len(options) or not rest:
        return None
    inner = dict(rest[0]) if len(rest) == 1 else {"anyOf": rest}
    for key in ("description", "title", "default", "examples"):
        if key in schema and key not in inner:
            inner[key] = schema[key]
    return inner


def walk(node):
    if isinstance(node, list):
        for item in node:
            walk(item)
        return
    if not isinstance(node, dict):
        return
    props = node.get("properties")
    if isinstance(props, dict):
        required = node.get("required", [])
        for name, prop in list(props.items()):
            inner = unwrap(prop) if isinstance(prop, dict) else None
            if inner is not None:
                props[name] = inner
                if name in required:
                    required.remove(name)
        if "required" in node and not required:
            del node["required"]
    # a request's or answer's schema, a map's values (`dict[str, str | None]`) and a list's items
    for key in ("schema", "additionalProperties", "items"):
        sub = node.get(key)
        if isinstance(sub, dict):
            inner = unwrap(sub)
            if inner is not None:
                node[key] = inner
    for value in node.values():
        walk(value)


spec = json.load(sys.stdin)
walk(spec)
json.dump(spec, sys.stdout, indent=1, sort_keys=True)
