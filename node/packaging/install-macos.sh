#!/bin/sh
# Install the Rust node as a launchd service for this user, beside the Python node (docs/dev/stream.md).
#   node/packaging/install-macos.sh [kinds]      install or update, then (re)start it
#   node/packaging/install-macos.sh --uninstall  stop it and remove the service (the binary stays)
# kinds default to the jobs it has taken over so far. While it runs, the Python node on this machine
# isn't given those kinds; stop it and they go back to the Python node at once.
set -eu
LABEL=ai.aurelio.messageboard.node
PLIST="$HOME/Library/LaunchAgents/$LABEL.plist"
BIN="$HOME/.local/bin/mb-node"
LOG="$HOME/Library/Logs/message-board-node.log"
HERE=$(cd "$(dirname "$0")/.." && pwd)

if [ "${1:-}" = "--uninstall" ]; then
    launchctl bootout "gui/$(id -u)/$LABEL" 2>/dev/null || true
    rm -f "$PLIST"
    echo "stopped and removed $LABEL ($BIN is left in place)"
    exit 0
fi

KINDS=${1:-node_ping,secret_read,secret_save,secret_reseal}
cargo build --release --manifest-path "$HERE/Cargo.toml"
mkdir -p "$HOME/.local/bin" "$HOME/Library/LaunchAgents" "$HOME/Library/Logs"
# a new file, then a rename: a running node keeps its old binary until it restarts
cp "$HERE/target/release/mb-node" "$BIN.new" && mv -f "$BIN.new" "$BIN"

cat > "$PLIST" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>$LABEL</string>
  <key>ProgramArguments</key>
  <array>
    <string>$BIN</string><string>run</string>
    <string>--name</string><string>$(scutil --get LocalHostName 2>/dev/null || hostname -s)-rust</string>
    <string>--kinds</string><string>$KINDS</string>
  </array>
  <key>EnvironmentVariables</key><dict>
    <key>MB_NODE_LOG</key><string>info</string>
    <!-- a herdr server the node starts hands this PATH to its panes: claude, mb and mb-node must be on it -->
    <key>PATH</key><string>$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin</string>
  </dict>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>ThrottleInterval</key><integer>5</integer>
  <key>StandardErrorPath</key><string>$LOG</string>
  <key>StandardOutPath</key><string>$LOG</string>
</dict>
</plist>
PLIST

launchctl bootout "gui/$(id -u)/$LABEL" 2>/dev/null || true
launchctl bootstrap "gui/$(id -u)" "$PLIST"
echo "running $LABEL: $BIN, taking $KINDS; log: $LOG"
