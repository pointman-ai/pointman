#!/bin/bash
# The keys' smoke test (thread 5827 [6887]): the Mac app's main window off screen, real keyDowns posted to
# its own event queue (the local monitor, the views' keys, the text fields), each check PASS or FAIL.
# An accessory app with its own bundle id, one per build folder (its settings, the zoom and the panels, were shared
# by every agent's run at once): never activated, no Keychain, no notification prompt, nothing typed reaches another app. Unlike the Mac XCTest host, it never takes the focus from the Pointman you use.
#
#   macos/Tools/render-bench/run.sh               # builds into $TMPDIR/render-bench, runs, exits 1 on a failure
#   macos/Tools/render-bench/run.sh --build-only  # builds it and stops
#
# The latency suite (MB-728): RENDER_BENCH_ONLY=latency RENDER_BENCH_POSTS=<thread 1018's 60 newest posts, `pointman posts list
# --thread thr_1018 --order newest --limit 60 --json`> [RENDER_BENCH_RUNS=20] [RENDER_BENCH_JSON=<file>] [RENDER_BENCH_WORK=<build folder>]
#   macos/Tools/render-bench/run.sh
# prints `RESULT lat <interaction>` lines: the main thread's CPU time p50/p95/max against its budget, wall time beside. Run it
# under the heavy lock. Hover rows measure the pointer's event path only (SwiftUI's hover state doesn't change off screen).
#
# Copying it for your own checks? Keep its failures exits (stop(_:)), never traps: an app that crashes puts
# macOS's "quit unexpectedly" dialog on the screen of whoever's at the Mac (thread 5827 [6990]).
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../../.." && pwd)"
work="${RENDER_BENCH_WORK:-${TMPDIR:-/tmp}/render-bench}"
mkdir -p "$work"
python3 - "$repo" "$here" "$work" <<'PY'
# the Mac app's sources from macos/project.yml, its @main file left out (a copy without @main instead)
import glob, re, sys, zlib
repo, here, work = sys.argv[1:]
src = open(f"{repo}/macos/project.yml").read()
block = src.split("  MessageBoardMac:\n", 1)[1].split("    sources:\n", 1)[1].split("    dependencies:", 1)[0]
lines = []
for p in re.findall(r"- path: (\S+)", block):
    if p.endswith(".json"):
        continue
    if p == "MessageBoardMac":
        lines.append(f'      - path: {repo}/macos/MessageBoardMac\n        excludes: ["App/MessageBoardMacApp.swift", "Info.plist", "*.entitlements"]')
    elif p in ("../themes", "../keys", "../settings"):
        lines.append(f"      - path: {repo}/{p[3:]}\n        type: folder\n        buildPhase: resources")
    else:
        lines.append(f"      - path: {repo}/macos/{p}")
deps = src.split("  MessageBoardMac:\n", 1)[1].split("    dependencies:\n", 1)[1].split("    settings:", 1)[0]
packages = src.split("packages:\n", 1)[1].split("targets:", 1)[0]
open(f"{work}/app.swift", "w").write(open(f"{repo}/macos/MessageBoardMac/App/MessageBoardMacApp.swift").read().replace("@main\n", ""))
newline = "\n"
smoke = newline.join(f'      - path: {f}' for f in sorted(glob.glob(f'{here}/*.swift')))   # main.swift and its parts
open(f"{work}/project.yml", "w").write(f"""name: RenderBench
options:
  bundleIdPrefix: ai.aurelio.renderbench
  deploymentTarget:
    macOS: "15.0"
settings:
  base:
    SWIFT_VERSION: "5.0"
    CODE_SIGN_IDENTITY: "-"
    CODE_SIGN_STYLE: Manual
    ENABLE_HARDENED_RUNTIME: NO
packages:
{packages}targets:
  RenderBench:
    type: application
    platform: macOS
    sources:
{newline.join(lines)}
      - path: {work}/app.swift
{smoke}
    dependencies:
{deps}    settings:
      base:
        PRODUCT_BUNDLE_IDENTIFIER: ai.aurelio.renderbench.app.{zlib.crc32(work.encode()):08x}
        PRODUCT_MODULE_NAME: Message_Board
        GENERATE_INFOPLIST_FILE: YES
        INFOPLIST_KEY_LSUIElement: YES
        ASSETCATALOG_COMPILER_GLOBAL_ACCENT_COLOR_NAME: AccentColor
""")
PY
cd "$work"
xcodegen --spec project.yml --quiet
xcodebuild -project RenderBench.xcodeproj -scheme RenderBench -configuration Release SWIFT_COMPILATION_MODE=incremental -derivedDataPath "$work/build" \
    CODE_SIGNING_ALLOWED=NO build -quiet
[[ "${1:-}" == "--build-only" ]] && { echo "built: $work/build/Build/Products/Release/RenderBench.app"; exit 0; }
"$work/build/Build/Products/Release/RenderBench.app/Contents/MacOS/RenderBench" 2>&1 | grep -E "^(PASS|FAIL|STEP|open |RESULT|[0-9]+ of)"
exit "${PIPESTATUS[0]}"
