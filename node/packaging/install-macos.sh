#!/bin/sh
# Install the Rust node as a launchd service for this user, beside the Python node (docs/dev/stream.md).
#   node/packaging/install-macos.sh [--with-wakes] [--with-terminals] [--with-extensions] [kinds]   install or update, then (re)start it
#   node/packaging/install-macos.sh --alone                  the Mac runs on this node alone (MB-283)
#   node/packaging/install-macos.sh --uninstall              stop it and remove the service (the binary stays)
# --alone: everything below, plus spawning agents, extension installs from the apps, health checks and
# the machine's reports (heartbeat, sessions, metrics); the Python node's launchd job is stopped and its
# plist kept as <plist>.off, and agent.toml's `moved` goes (this node runs every extension). Undo: move
# ~/Library/LaunchAgents/ai.aurelio.messageboard.agent.plist.off back, `launchctl bootstrap gui/$(id -u)`
# it, and run this again without --alone.
# --with-wakes: it also takes core's wakes (agent.wake/prompt/stop, docs/dev/sessions.md), for every agent
# on this machine (agent.run: one that isn't resident runs as `claude -p`, node/src/runs.rs),
# and its allowlist gets each folder in this machine's wake.toml (nothing else: add more with
# `pointman allow --folder <path>`).
# --with-terminals: it also takes the apps' terminals and agents' questions (terminal.open, terminal.drive, session.answer;
# MB-259), and its allowlist switches on both kinds of terminal (session, shell) and agents' questions.
# Undo them with `pointman allow --terminals off --questions off`: the node then refuses every terminal and
# answer, whatever core sends.
# --with-extensions: it also runs this machine's extensions (MB-191): rota (each run's account, /rota,
# Sign in) and dailies (publishing ~/Documents/youtube, share_file). The dailies come from this checkout
# (extensions/dailies). Undo: run this again without it.
# kinds default to the jobs it has taken over so far. While it runs, the Python node on this machine
# isn't given those kinds; stop it and they go back to the Python node at once.
set -eu
LABEL=ai.aurelio.messageboard.node
PLIST="$HOME/Library/LaunchAgents/$LABEL.plist"
BIN="$HOME/.local/bin/pointman-node"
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
EXTENSIONS=no
ALONE=no
while [ $# -gt 0 ]; do
    case "$1" in
        --alone) ALONE=yes; WAKES=yes; TERMINALS=yes; EXTENSIONS=yes; shift ;;
        --with-wakes) WAKES=yes; shift ;;
        --with-terminals) TERMINALS=yes; shift ;;
        --with-extensions) EXTENSIONS=yes; shift ;;
        *) break ;;
    esac
done
KINDS=${1:-node_ping,secret_read,secret_save,secret_reseal}
if [ "$WAKES" = yes ]; then KINDS="$KINDS,agent.wake,agent.prompt,agent.stop,agent.run"; fi
if [ "$TERMINALS" = yes ]; then KINDS="$KINDS,terminal.open,terminal.drive,session.answer,device.allow,device.remove,permission.add,permission.list,folder.allow"; fi
if [ "$ALONE" = yes ]; then KINDS="$KINDS,spawn,despawn,rename_agent,health.check,health.fix,extension.install,extension.remove"; fi
cargo build --release --manifest-path "$HERE/Cargo.toml"
mkdir -p "$HOME/.local/bin" "$HOME/Library/LaunchAgents" "$HOME/Library/Logs"
# a new file, then a rename: a running node keeps its old binary until it restarts. The binary is
# `pointman` (MB-114), installed as `pointman-node` (MB-286), the name `pointman upgrade` gives it too
# from where cargo built it: with CARGO_TARGET_DIR set, node/target holds an older build
cp "${CARGO_TARGET_DIR:-$HERE/target}/release/pointman" "$BIN.new" \
    && "$HERE/packaging/sign-macos.sh" "$BIN.new" && mv -f "$BIN.new" "$BIN"

# MB-117: this machine's config folder is ~/.config/pointman now. The node moves ~/.config/message-board
# into it at its start; this moves it first, so what's written below goes beside the files already there.
# One the new folder already has is kept, and the old one left where it was.
OLD_CONF="$HOME/.config/message-board"
NEW_CONF="${XDG_CONFIG_HOME:-$HOME/.config}/pointman"
if [ -d "$OLD_CONF" ]; then
    mkdir -p "$NEW_CONF"
    for f in "$OLD_CONF"/* "$OLD_CONF"/.[!.]*; do
        [ -e "$f" ] || [ -L "$f" ] || continue
        if [ -e "$NEW_CONF/${f##*/}" ]; then echo "kept $NEW_CONF/${f##*/} and left $f" >&2; else mv "$f" "$NEW_CONF/"; fi
    done
    rmdir "$OLD_CONF" 2>/dev/null && echo "moved $OLD_CONF to $NEW_CONF"
fi

if [ "$WAKES" = yes ]; then
    # the node's allowlist: the folders this machine's agents already run in (wake.toml), nothing more
    python3 - "$NEW_CONF/wake.toml" <<'PY' | while IFS= read -r dir; do "$BIN" allow --folder "$dir"; done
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

EXTRA=""
PY="$HOME/.local/share/uv/tools/message-board/bin/python3"
AGENT_TOML="${MB_AGENT_CONFIG:-$NEW_CONF/agent.toml}"
if [ "$ALONE" = yes ]; then
    EXTRA="<string>--reports</string>"
    # the Python node goes first, so the two never both report or run one extension (MB-283)
    PY_LABEL=ai.aurelio.messageboard.agent
    PY_PLIST="$HOME/Library/LaunchAgents/$PY_LABEL.plist"
    launchctl bootout "gui/$(id -u)/$PY_LABEL" 2>/dev/null || true
    i=0
    while launchctl print "gui/$(id -u)/$PY_LABEL" >/dev/null 2>&1 && [ $i -lt 50 ]; do sleep 0.2; i=$((i + 1)); done
    if [ -f "$PY_PLIST" ]; then mv -f "$PY_PLIST" "$PY_PLIST.off"; fi
    echo "stopped the Python node ($PY_LABEL); its plist is $PY_PLIST.off"
    # `pointman` is the Rust build now (MB-328); core's verbs pass through to the package's `pointman-py`
    if [ -x "$HOME/.local/bin/pointman-py" ]; then
        ln -sf pointman-node "$HOME/.local/bin/pointman"
        echo "pointman is the Rust build (pointman-node); core's verbs go to pointman-py"
    else
        echo "pointman stays the Python CLI until the package has pointman-py (\`pointman upgrade\`, MB-328)" >&2
    fi
    if [ -f "$AGENT_TOML" ] && [ -x "$PY" ]; then
        "$PY" - "$AGENT_TOML" <<'PY'
import sys, tomlkit
from pathlib import Path
p = Path(sys.argv[1])
doc = tomlkit.parse(p.read_text(encoding="utf-8"))
if "moved" in doc:
    del doc["moved"]
    p.write_text(tomlkit.dumps(doc), encoding="utf-8")
    print(f"{p}: moved removed, this node runs every extension in it")
PY
    fi
fi
if [ "$EXTENSIONS" = yes ]; then
    EXTRA="$EXTRA<string>--extensions</string>"
    EXT_DIR="$HOME/.local/share/message-board/extensions"
    mkdir -p "$EXT_DIR"
    # the dailies from this checkout, as a development copy (<dir>/dailies/extension.toml wins)
    rm -rf "$EXT_DIR/dailies.new" && cp -R "$HERE/../extensions/dailies" "$EXT_DIR/dailies.new"
    rm -rf "$EXT_DIR/dailies" && mv "$EXT_DIR/dailies.new" "$EXT_DIR/dailies"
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
    $EXTRA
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
# bootout returns before launchd has let go of the job, and a bootstrap then fails with 37 ("Operation
# already in progress"), leaving no node: 8 Oct, James's install. Wait for it to go, up to 10 s
i=0
while launchctl print "gui/$(id -u)/$LABEL" >/dev/null 2>&1 && [ $i -lt 50 ]; do sleep 0.2; i=$((i + 1)); done
launchctl bootstrap "gui/$(id -u)" "$PLIST"
# before MB-286 it was ~/.local/bin/mb-node: the service runs pointman-node now, so the old copy goes
rm -f "$HOME/.local/bin/mb-node"
echo "running $LABEL: $BIN, taking $KINDS; log: $LOG"
