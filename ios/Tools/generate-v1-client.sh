#!/bin/zsh
# Regenerate the apps' API v1 client from core's OpenAPI spec (docs/dev/apps.md, "API v1").
#
#   ios/Tools/generate-v1-client.sh [path/to/swift-openapi-generator]
#
# Writes the spec, straight from core's code (no server needed) and with optional fields written
# the way the generator reads them (ios/Tools/v1/normalize.py), to ios/Tools/v1/openapi.json,
# then Types.swift and Client.swift to ios/MessageBoard/Networking/V1/Generated/. Both are
# committed, so building the apps needs neither core nor the generator.
# The generator is Apple's swift-openapi-generator, release 1.13.1: build it once with
#   git clone --branch 1.13.1 https://github.com/apple/swift-openapi-generator
#   swift build -c release --product swift-openapi-generator
set -euo pipefail
ROOT=${0:A:h:h:h}
SPEC="$ROOT/ios/Tools/v1"
OUT="$ROOT/ios/MessageBoard/Networking/V1/Generated"
GEN=${1:-${SWIFT_OPENAPI_GENERATOR:-swift-openapi-generator}}

cd "$ROOT"
uv run python -c 'import json
from messageboard.server.v1 import build
print(json.dumps(build(None).openapi(), indent=1, sort_keys=True))' | python3 "$SPEC/normalize.py" > "$SPEC/openapi.json"
"$GEN" generate "$SPEC/openapi.json" --config "$SPEC/openapi-generator-config.yaml" --output-directory "$OUT"
echo "Regenerated from core's spec: $(python3 -c "import json; d=json.load(open('$SPEC/openapi.json')); print(len(d['paths']), 'paths,', d['info']['version'])")"
