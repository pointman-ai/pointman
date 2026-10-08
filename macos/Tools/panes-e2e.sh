#!/bin/zsh
# Panes end to end on this Mac (MB-342): a throwaway core (node/scripts/local_core.py) on a free port, a
# Rust node with pointman-extension's examples/panes, and the Mac app's PaneLiveTests against them. All of
# it lives under one scratch folder with its own HOME, socket, state and config: never the real node,
# core or Keychain.
#
#   macos/Tools/panes-e2e.sh [repo with the node built] [pointman-extension with `cargo build --example panes`]
#
# Leaves the core and node running (their logs in $S) for the app to be pointed at; `pkill -f $S` stops
# them, and pg_ctl stops the core's Postgres (see the end).
set -u
REPO=${1:-${0:A:h:h:h}}
EXT=${2:-$HOME/Documents/pointman-extension}
S=/tmp/lpe2e                                          # short: Postgres's socket path must fit
BIN=$REPO/node/target/debug/pointman
[[ -x $BIN ]] || { echo "build the node first: (cd $REPO/node && cargo build)"; exit 1; }
[[ -x $EXT/target/debug/examples/panes ]] || { echo "build the example: (cd $EXT && cargo build --example panes)"; exit 1; }
pkill -f "$S/" 2>/dev/null; sleep 1
rm -rf $S; mkdir -p $S/home $S/state $S/ext/panes/0.1.0/bin
cp $EXT/examples/panes/extension.toml $S/ext/panes/0.1.0/
cp $EXT/target/debug/examples/panes $S/ext/panes/0.1.0/bin/panes
printf 'extensions = ["panes"]\nextensions_dir = "%s/ext"\n' $S > $S/agent.toml
printf 'extensions = ["panes"]\n' > $S/allow.toml
PORT=$(python3 -c "import socket;s=socket.socket();s.bind(('127.0.0.1',0));print(s.getsockname()[1])")
PY=$HOME/Documents/message-board/.venv/bin/python        # the main checkout's: worktrees have none
(cd $REPO && PYTHONDONTWRITEBYTECODE=1 $PY node/scripts/local_core.py --dir $S/core --port $PORT > $S/core.out 2> $S/core.log &)
for i in {1..60}; do grep -q server $S/core.out 2>/dev/null && break; sleep 1; done
HOME=$S/home POINTMAN_AGENT_STATE=$S/state MB_AGENT_STATE=$S/state MB_HERDR_BIN=/usr/bin/false nohup $BIN run \
  --server http://127.0.0.1:$PORT --token-file $S/core/localnode.token --name localnode --machine localnode --extensions \
  --config $S/agent.toml --allow-file $S/allow.toml --socket $S/node.sock --key-file $S/state/secret.key \
  --herdr-session panes-e2e-off --herdr-bin /usr/bin/false > $S/node.out 2> $S/node.log &
for i in {1..30}; do grep -q '"pane.open"' $S/node.log 2>/dev/null && break; sleep 1; done
grep -q '"pane.open"' $S/node.log || { echo "the node didn't take pane.open:"; tail $S/node.log; exit 1; }
cd ${0:A:h:h}
TEST_RUNNER_MB_PANES_SERVER=http://127.0.0.1:$PORT TEST_RUNNER_MB_PANES_TOKEN=$(cat $S/core/james.token) \
  TEST_RUNNER_MB_PANES_MACHINE=localnode TEST_RUNNER_MB_PANE_DEMO=${MB_PANE_DEMO:-} \
  xcodebuild test -project MessageBoardMac.xcodeproj -scheme MessageBoardMac -destination 'platform=macOS,arch=arm64' \
  -only-testing:MessageBoardMacTests/PaneLiveTests > $S/test.log 2>&1
grep -E "PANE LIVE|error:|\*\* TEST" $S/test.log
echo "core http://127.0.0.1:$PORT (person token $S/core/james.token); stop: pkill -f $S/; pg_ctl -D $S/core/postgres stop"
