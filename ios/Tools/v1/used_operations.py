#!/usr/bin/env python3
"""The API operations the hand-written Swift in ios/ and macos/ uses, written as the generator's `filter`.

  used_operations.py openapi.json generator-config.yaml [root ...]

Reads each operationId from the spec and looks for it in every .swift file under the roots (default: ios and macos
beside this tool's repo), skipping Networking/V1/Generated. An operation counts as used when its name appears as a
member (`client.getMe(`, `Operations.getMe.Input`, `api.getMe`, a method reference `.getMe`) or as a type's member
anywhere in code: comments are dropped first, strings are kept. That is wider than `client.X(` on purpose: a name that
also belongs to a hand-written method keeps its operation (a few extra kept, never one missed). A call missed by this
fails to compile, so the apps' build is the check.

Also keeps each schema the hand-written code names directly (`Components.Schemas.Frame`): the generator writes the
schemas the kept operations reach, and this adds those named in code that no operation reaches (stream frames, pane
messages).

Rewrites the config file's `filter:` block (everything from the marker line on) and prints the counts.
"""
import json
import re
import sys
from pathlib import Path

MARKER = "# The operations the apps call (ios/Tools/v1/used_operations.py, run by generate-v1-client.sh): the generator\n# writes only these and the schemas they reach.\n"


def strip_comments(src: str) -> str:
    """Swift source without // and /* */ comments (nested), keeping string literals as they are."""
    out, i, n = [], 0, len(src)
    while i < n:
        c = src[i]
        if src.startswith("//", i):
            while i < n and src[i] != "\n":
                i += 1
        elif src.startswith("/*", i):
            depth = 1
            i += 2
            while i < n and depth:
                if src.startswith("/*", i):
                    depth += 1
                    i += 2
                elif src.startswith("*/", i):
                    depth -= 1
                    i += 2
                else:
                    i += 1
        elif c == '"':
            if src.startswith('"""', i):
                end = src.find('"""', i + 3)
                end = n if end < 0 else end + 3
            else:
                end = i + 1
                while end < n and src[end] != '"' and src[end] != "\n":
                    end += 2 if src[end] == "\\" else 1
                end += 1
            out.append(src[i:end])
            i = end
        else:
            out.append(c)
            i += 1
    return "".join(out)


def swift_files(roots):
    for root in roots:
        for p in Path(root).rglob("*.swift"):
            if "Networking/V1/Generated" in p.as_posix():
                continue
            yield p


def main(argv):
    spec, config = Path(argv[1]), Path(argv[2])
    repo = Path(__file__).resolve().parents[3]
    roots = argv[3:] or [repo / "ios", repo / "macos"]
    doc = json.load(open(spec))
    ops = sorted({o["operationId"] for item in doc["paths"].values()
                  for o in item.values() if isinstance(o, dict) and "operationId" in o})
    schemas = sorted(doc.get("components", {}).get("schemas", {}))
    text = "\n".join(strip_comments(p.read_text(errors="replace")) for p in swift_files(roots))
    tokens = set(re.findall(r"\.([A-Za-z_][A-Za-z0-9_]*)", text))
    used = [o for o in ops if o in tokens]
    named = set(re.findall(r"\bSchemas\.([A-Za-z_][A-Za-z0-9_]*)", text))
    kept = [k for k in schemas if k[:1].upper() + k[1:] in named]
    head = config.read_text().split(MARKER)[0].rstrip("\n") + "\n"
    config.write_text(head + MARKER + "filter:\n  operations:\n" + "".join(f"    - {o}\n" for o in used)
                      + "  schemas:\n" + "".join(f"    - {k}\n" for k in kept))
    print(f"{len(used)} of {len(ops)} operations used, {len(kept)} schemas named in code", file=sys.stderr)


if __name__ == "__main__":
    main(sys.argv)
