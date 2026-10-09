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
# --with-terminals: it also takes the apps' terminals and agents' questions (terminal.open, session.answer;
# MB-259), and its allowlist switches on both kinds of terminal (session, shell) and agents' questions.
# Undo them with `pointman allow --terminals off --questions off`: the node then refuses every terminal and
# answer, whatever core sends.
# --with-extensions: it also runs this machine's extensions (MB-191): rota (each run's account, /rota,
# Sign in) and dailies (publishing ~/Documents/youtube, share_file), which the Python node stops running:
# agent.toml gets `moved = ["dailies", "rota"]` and the Python node restarts first, so neither runs
# twice. The dailies come from this checkout (extensions/dailies). Undo: take `--extensions` out of the
# plist (run this again without it) and `moved` out of agent.toml, then restart the Python node.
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
if [ "$TERMINALS" = yes ]; then KINDS="$KINDS,terminal.open,session.answer,device.allow,device.remove,permission.add,permission.list"; fi
if [ "$ALONE" = yes ]; then KINDS="$KINDS,spawn,despawn,rename_agent,health.check,health.fix,extension.install,extension.remove"; fi
cargo build --release --manifest-path "$HERE/Cargo.toml"
mkdir -p "$HOME/.local/bin" "$HOME/Library/LaunchAgents" "$HOME/Library/Logs"
# a new file, then a rename: a running node keeps its old binary until it restarts. The binary is
# `pointman` (MB-114), installed as `pointman-node` (MB-286), the name `pointman upgrade` gives it too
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

EXTRA=""
PY="$HOME/.local/share/uv/tools/message-board/bin/python3"
AGENT_TOML="${MB_AGENT_CONFIG:-$HOME/.config/message-board/agent.toml}"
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
if [ "$EXTENSIONS" = yes ] && [ "$ALONE" = no ]; then
    # agent.toml: dailies on, and dailies and rota moved off the Python node (its own tomlkit keeps the rest)
    # the Python node must know `moved` (b98fcab), or it would go on running rota beside this one
    if ! "$PY" -c "from messageboard.agent.config import moved" 2>/dev/null; then
        echo "the Python node predates agent.toml's moved: run \`pointman upgrade\` first" >&2
        exit 1
    fi
    "$PY" - "$AGENT_TOML" <<'PY'
import sys, tomlkit
from pathlib import Path
p = Path(sys.argv[1])
doc = tomlkit.parse(p.read_text(encoding="utf-8"))
ext = doc.get("extensions")
if ext is None:
    doc["extensions"] = ["dailies"]
elif "dailies" not in ext:
    ext.append("dailies")
moved = doc.get("moved")
if moved is None:
    doc["moved"] = ["dailies", "rota"]
else:
    for m in ("dailies", "rota"):
        if m not in moved:
            moved.append(m)
p.write_text(tomlkit.dumps(doc), encoding="utf-8")
print(f"{p}: extensions {list(doc['extensions'])}, moved {list(doc['moved'])}")
PY
    # the Python node lets go of them before this one starts them
    launchctl kickstart -k "gui/$(id -u)/ai.aurelio.messageboard.agent" 2>/dev/null || true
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
