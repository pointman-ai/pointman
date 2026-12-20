#!/bin/zsh
# Regenerate the apps' API client from core's typed spec (docs/dev/apps.md, "API v1"; docs/dev/types.md, TYPES-11):
# the OpenAPI core serves at /v1/openapi.json, made from the .proto files.
#
#   ios/Tools/generate-v1-client.sh [path/to/swift-openapi-generator]
#
# Core's code (the spec and proto/pointman/v1/refs.proto) comes from POINTMAN_CORE, a checkout of the main repo, and
# defaults to this one, so the app's folder can live in a repo of its own.
#
# Writes the spec, straight from core's code (no server needed; the document /v1 serves) and with kinds as
# open strings (ios/Tools/v1/normalize.py), to ios/Tools/v1/openapi.json,
# then Types.swift and Client.swift to ios/MessageBoard/Networking/V1/Generated/, only for the operations the
# hand-written Swift calls (ios/Tools/v1/used_operations.py writes the config's filter), and each id's prefix from
# refs.proto to Networking/V1/TypedIds.swift (ios/Tools/v1/ids.py). All are
# committed, so building the apps needs neither core nor the generator.
# The generator is Apple's swift-openapi-generator, release 1.13.1: build it once with
#   git clone --branch 1.13.1 https://github.com/apple/swift-openapi-generator
#   swift build -c release --product swift-openapi-generator
set -euo pipefail
ROOT=${0:A:h:h:h}
CORE=${POINTMAN_CORE:-$ROOT}
SPEC="$ROOT/ios/Tools/v1"
OUT="$ROOT/ios/MessageBoard/Networking/V1/Generated"
GEN=${1:-${SWIFT_OPENAPI_GENERATOR:-swift-openapi-generator}}

cd "$CORE"
uv run --frozen python -c 'import json
from messageboard.typed.openapi import spec
from messageboard.typed.routes import all_impls
from messageboard.server.v1 import API_VERSION
print(json.dumps(spec(all_impls(), API_VERSION), indent=1, sort_keys=True))' | python3 "$SPEC/normalize.py" > "$SPEC/openapi.json"
python3 "$SPEC/used_operations.py" "$SPEC/openapi.json" "$SPEC/openapi-generator-config.yaml"   # only what the apps call is generated
"$GEN" generate "$SPEC/openapi.json" --config "$SPEC/openapi-generator-config.yaml" --output-directory "$OUT"
python3 "$SPEC/ids.py" "$CORE/proto/pointman/v1/refs.proto" "$SPEC/openapi.json" > "$OUT/../TypedIds.swift"   # each ref with its prefix (TYPES-20)
echo "Regenerated from core's spec: $(python3 -c "import json; d=json.load(open('$SPEC/openapi.json')); print(len(d['paths']), 'paths,', d['info']['version'])")"
