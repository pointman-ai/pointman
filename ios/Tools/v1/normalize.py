"""Core's typed spec (/next/openapi.json, from the .proto files) as Apple's swift-openapi-generator reads it for the
apps (ios/Tools/generate-v1-client.sh, TYPES-11).

- **Open lists** (docs/dev/types.md, "Four rules", rule 3): a kind or a state is a string on the reading side, never
  a closed enum, so a value a newer core adds reads as itself instead of failing the whole answer. Each enum becomes
  a plain string; its known values stay in its description.
- A field with its own comment comes as `allOf: [{$ref}]` beside its description; the generator would make a wrapper
  type of each (`MachinePayload.value1`), so it becomes the `$ref` itself, its description kept beside it.

Nothing else changes. Unknown fields are skipped by the generated types already (no `additionalProperties: false`).
"""

import json
import sys


def walk(node):
    if isinstance(node, list):
        return [walk(item) for item in node]
    if not isinstance(node, dict):
        return node
    node = {key: walk(value) for key, value in node.items()}
    if node.get("type") == "string" and isinstance(node.get("enum"), list):
        known = node.pop("enum")
        node["description"] = (node.get("description", "") + "\n\nKnown values: " + ", ".join(known)).strip()
    one = node.get("allOf")
    if isinstance(one, list) and len(one) == 1 and isinstance(one[0], dict) and "$ref" in one[0]:
        del node["allOf"]
        node["$ref"] = one[0]["$ref"]
    return node


spec = walk(json.load(sys.stdin))
json.dump(spec, sys.stdout, indent=1, sort_keys=True, ensure_ascii=False)   # an emoji as itself: the generator reads no surrogate pairs
