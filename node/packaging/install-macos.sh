#!/bin/sh
# Install the Rust node as a launchd service for this user, beside the Python node (docs/dev/stream.md).
#   node/packaging/install-macos.sh [--with-wakes] [--with-terminals] [kinds]   install or update, then (re)start it
#   node/packaging/install-macos.sh --uninstall              stop it and remove the service (the binary stays)
# --with-wakes: it also takes core's wakes (agent.wake/prompt/stop, docs/dev/sessions.md), for every agent
# on this machine (agent.run: one that isn't resident runs as `claude -p`, node/src/runs.rs),
# and its allowlist gets each folder in this machine's wake.toml (nothing else: add more with
# `mb-node allow --folder <path>`).
# --with-terminals: it also takes the apps' terminals and agents' questions (terminal.open, session.answer;
# MB-259), and its allowlist switches on both kinds of terminal (session, shell) and agents' questions.
# Undo them with `mb-node allow --terminals off --questions off`: the node then refuses every terminal and
# answer, whatever core sends.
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

WAKES=no
TERMINALS=no
while [ $# -gt 0 ]; do
    case "$1" in
        --with-wakes) WAKES=yes; shift ;;
        --with-terminals) TERMINALS=yes; shift ;;
        *) break ;;
    esac
done
KINDS=${1:-node_ping,secret_read,secret_save,secret_reseal}
if [ "$WAKES" = yes ]; then KINDS="$KINDS,agent.wake,agent.prompt,agent.stop,agent.run"; fi
if [ "$TERMINALS" = yes ]; then KINDS="$KINDS,terminal.open,session.answer"; fi
cargo build --release --manifest-path "$HERE/Cargo.toml"
mkdir -p "$HOME/.local/bin" "$HOME/Library/LaunchAgents" "$HOME/Library/Logs"
# a new file, then a rename: a running node keeps its old binary until it restarts. The binary is
# `pointman` now (MB-114); installed under the node's old name, it takes the same commands as before
cp "$HERE/target/release/pointman" "$BIN.new" && mv -f "$BIN.new" "$BIN"

if [ "$WAKES" = yes ]; then
    # the node's allowlist: the folders this machine's agents already run in (wake.toml), nothing more
    python3 - "$HOME/.config/message-board/wake.toml" <<'PY' | while IFS= read -r dir; do "$BIN" allow --folder "$dir"; done
import sys, tomllib
from pathlib import Path
p = Path(sys.argv[1])
for a in (tomllib.loads(p.read_text()).get("agents", []) if p.exists() else []):
    d = Path(a["dir"]).expanduser()
    if d.is_dir():
        print(d)
PY
fi

if [ "$TERMINALS" = yes ]; then
    "$BIN" allow --terminals session,shell --questions on
fi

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
    <!-- a herdr server the node starts hands this PATH to its panes: claude, pointman and pointman-node must be on it -->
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
