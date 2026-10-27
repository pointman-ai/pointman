"""The doors the .proto services get, as JSON, for the generated page (proto/tools/surfaces_page.py): core's own
derivation (src/messageboard/typed/doors.py) over a descriptor set.

    uv run python proto/tools/surfaces.py [types.pb] > surfaces.json

With no file, src/pointman/descriptors.pb, as gen.sh writes it."""

import json
import sys

from google.protobuf import descriptor_pb2

from messageboard.typed.doors import descriptors, doors

if __name__ == "__main__":
    fds = descriptor_pb2.FileDescriptorSet.FromString(open(sys.argv[1], "rb").read()) if len(sys.argv) > 1 else descriptors()
    out = doors(fds)
    # where each input goes in its request is the derivation's own (doors.rs skips it too)
    for m in [m for s in out["services"] for m in s["methods"]] + out["node_tools"]:
        for f in m["fields"]:
            f.pop("at", None)
    json.dump(out, sys.stdout, indent=1)
