#!/bin/sh
# Run the Rust node as a systemd user service on Linux, beside the Python node (docs/dev/stream.md), as
# install-macos.sh does on a Mac.
#   node/packaging/install-linux.sh [--with-wakes] [--with-terminals] [--build] [--print] [kinds]   install or update, then (re)start it
#   node/packaging/install-linux.sh --alone [--build]        the machine runs on this node alone (MB-283)
#   node/packaging/install-linux.sh --uninstall              stop it and remove the unit (the binary stays)
# --alone: wakes and terminals (below), plus this machine's extensions, spawning agents, extension
# installs from the apps, health checks and the machine's reports (heartbeat, sessions, metrics). The
# Python node's unit (pointman-node, or mb-agent before it) is stopped and disabled, its file kept as
# <unit>.off. Undo: move it back, `systemctl --user enable --now` it, and run this again without --alone.
# The binary is core's build for this machine, which `pointman upgrade` puts at ~/.local/bin/pointman-node
# (static, so NixOS runs it as it is). --build builds this checkout with cargo instead (on NixOS:
# nix-shell -p cargo rustc gcc --run "node/packaging/install-linux.sh --build …") and puts it there.
# --with-wakes: it also takes core's wakes (agent.wake/prompt/stop, docs/dev/sessions.md), for every agent
# on this machine (agent.run: one that isn't resident runs as `claude -p`, node/src/runs.rs),
# and its allowlist gets each folder in this machine's wake.toml.
# --with-terminals: it also takes the apps' terminals and agents' questions (terminal.open, terminal.drive, session.answer;
# MB-259), and its allowlist switches on both kinds of terminal (session, shell) and agents' questions.
# Undo them with `pointman allow --terminals off --questions off`: the node then refuses every terminal and
# answer, whatever core sends.
# --print: only print the unit it would write.
# kinds default to the jobs it has taken over so far. While it runs, the Python node on this machine
# isn't given those kinds; stop it and they go back to the Python node at once.
set -eu
ARGS="$*"     # (flags only: words without spaces)
UNIT=pointman-rust-node
UNIT_FILE="$HOME/.config/systemd/user/$UNIT.service"
BIN="$HOME/.local/bin/pointman-node"
HERE=$(cd "$(dirname "$0")/.." && pwd)

if [ "${1:-}" = "--uninstall" ]; then
    systemctl --user disable --now "$UNIT" 2>/dev/null || true
    rm -f "$UNIT_FILE"
    systemctl --user daemon-reload
    echo "stopped and removed $UNIT ($BIN is left in place)"
    exit 0
fi

WAKES=no
TERMINALS=no
BUILD=no
PRINT=no
ALONE=no
while [ $# -gt 0 ]; do
    case "$1" in
        --alone) ALONE=yes; WAKES=yes; TERMINALS=yes; shift ;;
        --with-wakes) WAKES=yes; shift ;;
        --with-terminals) TERMINALS=yes; shift ;;
        --build) BUILD=yes; shift ;;
        --print) PRINT=yes; shift ;;
        *) break ;;
    esac
done
if [ "$PRINT" = no ] && ! systemctl --user show-environment >/dev/null 2>&1; then
    # (10 Oct, nixos: a shell without XDG_RUNTIME_DIR moved the Python node's unit aside and then failed)
    echo "can't reach your systemd user manager: run this in a login shell, or first" >&2
    echo "  export XDG_RUNTIME_DIR=/run/user/\$(id -u) DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/\$(id -u)/bus" >&2
    exit 1
fi
if [ "$ALONE" = yes ] && [ -z "${POINTMAN_SWITCHING:-}" ] && grep -qE '(pointman-node|mb-agent)\.service' /proc/self/cgroup 2>/dev/null; then
    # run by an agent the Python node started: stopping that node would stop this script half way and leave
    # the machine with no node, so it goes on in a unit of its own
    systemd-run --user --collect --unit=pointman-alone --setenv=POINTMAN_SWITCHING=1 \
        --setenv=PATH="$PATH" --working-directory="$PWD" /bin/sh "$HERE/packaging/install-linux.sh" $ARGS
    echo "switching in its own unit, outside the Python node: journalctl --user -u pointman-alone -f"
    exit 0
fi
KINDS=${1:-node_ping,secret_read,secret_save,secret_reseal}
if [ "$WAKES" = yes ]; then KINDS="$KINDS,agent.wake,agent.prompt,agent.stop,agent.run"; fi
if [ "$TERMINALS" = yes ]; then KINDS="$KINDS,terminal.open,terminal.drive,session.answer,device.allow,device.remove,permission.add,permission.list,folder.allow"; fi
FLAGS=""
if [ "$ALONE" = yes ]; then
    KINDS="$KINDS,spawn,despawn,rename_agent,health.check,health.fix,extension.install,extension.remove"
    FLAGS=" --extensions --reports"
fi
NAME="$(hostname -s 2>/dev/null || uname -n)-rust"

# systemd's own PATH is bare: this one has the node's commands, and NixOS's profiles before the usual places
unit() {
    cat <<UNITFILE
[Unit]
Description=Pointman node (Rust): one stream to core, terminals from the apps, resident sessions
After=network-online.target

[Service]
ExecStart=%h/.local/bin/pointman-node run --name $NAME --kinds $KINDS$FLAGS
Environment=MB_NODE_LOG=info
Environment=PATH=%h/.local/bin:/etc/profiles/per-user/%u/bin:/run/current-system/sw/bin:/usr/local/bin:/usr/bin:/bin
Restart=always
RestartSec=5
# only the node: a herdr it started (resident sessions) outlives a restart, as it does on a Mac
KillMode=process

[Install]
WantedBy=default.target
UNITFILE
}

if [ "$PRINT" = yes ]; then
    unit
    exit 0
fi

mkdir -p "$HOME/.local/bin" "$(dirname "$UNIT_FILE")"
if [ "$BUILD" = yes ]; then
    cargo build --release --manifest-path "$HERE/Cargo.toml"
    # a new file, then a rename: a running node keeps its old binary until it restarts
    # from where cargo built it: with CARGO_TARGET_DIR set, node/target holds an older build
    cp "${CARGO_TARGET_DIR:-$HERE/target}/release/pointman" "$BIN.new" && mv -f "$BIN.new" "$BIN"
elif [ ! -x "$BIN" ]; then
    echo "no $BIN: run \`pointman upgrade\` (core's build), or this with --build" >&2
    exit 1
fi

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
    if command -v python3 >/dev/null 2>&1; then
        python3 - "$NEW_CONF/wake.toml" <<'PY' | while IFS= read -r dir; do "$BIN" allow --folder "$dir"; done
import sys, tomllib
from pathlib import Path
p = Path(sys.argv[1])
for a in (tomllib.loads(p.read_text()).get("agents", []) if p.exists() else []):
    d = Path(a["dir"]).expanduser()
    if d.is_dir():
        print(d)
PY
    else
        echo "no python3 to read wake.toml: add each agent's folder with \`$BIN allow --folder <path>\` (or run this with python3 on PATH)" >&2
    fi
fi
if [ "$TERMINALS" = yes ]; then
    "$BIN" allow --terminals session,shell --questions on
fi

if [ "$ALONE" = yes ]; then
    # the Python node goes first, so the two never both report or run one extension (MB-283)
    for old in pointman-node mb-agent; do
        f="$HOME/.config/systemd/user/$old.service"
        # by name, so one whose file was moved aside by an earlier run is stopped too
        if systemctl --user is-active --quiet "$old" 2>/dev/null || systemctl --user is-enabled --quiet "$old" 2>/dev/null; then
            systemctl --user disable --now "$old"
            echo "stopped the Python node ($old)"
        fi
        if [ -f "$f" ]; then mv -f "$f" "$f.off" && echo "its unit is $f.off"; fi
    done
    # its hourly updater (uv tool upgrade + restart-if-idle) would bring the Python node back
    if systemctl --user is-enabled mb-update.timer >/dev/null 2>&1; then
        systemctl --user disable --now mb-update.timer 2>/dev/null || true
        echo "stopped the Python node's hourly updater (mb-update.timer)"
    fi
    # `pointman` is the Rust build now (MB-328); core's verbs pass through to the package's `pointman-py`
    if [ -x "$HOME/.local/bin/pointman-py" ]; then
        ln -sf pointman-node "$HOME/.local/bin/pointman"
        echo "pointman is the Rust build (pointman-node); core's verbs go to pointman-py"
    else
        echo "pointman stays the Python CLI until the package has pointman-py (\`pointman upgrade\`, MB-328)" >&2
    fi
    if grep -q '^moved *=' "$NEW_CONF/agent.toml" 2>/dev/null; then
        echo "agent.toml has a \`moved\` line: take it out, so this node runs every extension" >&2
    fi
fi
unit > "$UNIT_FILE"
systemctl --user daemon-reload
systemctl --user enable "$UNIT"
systemctl --user restart "$UNIT"
echo "running $UNIT: $BIN, taking $KINDS; log: journalctl --user -u $UNIT -f"
if [ "$(loginctl show-user "$USER" -p Linger --value 2>/dev/null)" != yes ]; then
    echo "note: lingering is off, so it stops when you log out (NixOS: users.users.$USER.linger = true)" >&2
fi
