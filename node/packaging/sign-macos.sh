#!/bin/sh
# Signs a macOS pointman-node with this Mac's code-signing identity, so macOS keeps its answers for the
# node (Full Disk Access, the Documents prompt) across updates. Signed ad hoc, each build is a new app to
# it: after every install the node waited on the prompt again, with nothing running until someone
# answered (James, thread 868 [6038]).
#   node/packaging/sign-macos.sh <binary>
# POINTMAN_SIGN_IDENTITY picks the identity; otherwise it's this Mac's first "Apple Development" one.
set -eu
file="$1"
identity="${POINTMAN_SIGN_IDENTITY:-$(security find-identity -v -p codesigning | sed -n 's/.*"\(Apple Development: [^"]*\)".*/\1/p' | head -n 1)}"
if [ -z "$identity" ]; then
  echo "no code-signing identity on this Mac: $(basename "$file") stays signed ad hoc, and macOS will ask for its access again after each update" >&2
  exit 0
fi
codesign --force --sign "$identity" --identifier pointman-node "$file"
echo "signed $(basename "$file") as $identity"
