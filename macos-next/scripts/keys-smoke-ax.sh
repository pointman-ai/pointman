#!/bin/bash
# The keys-smoke over the accessibility tree (VEL-49): Pointman Next on the fixture board, real keys pressed into its process
# by agent-desktop (headless: `press --app`, which the window's focus forwarder hands to what has GPUI's focus), and each
# check read back from the window's tree as agent-desktop sees it. The same scenarios, by the same names, as the GPUI tests
# in crates/next-keys-smoke (SCENARIOS.md): the ones whose result shows in the tree. PASS, FAIL or SKIP a line, then a count.
#
#   macos-next/scripts/keys-smoke-ax.sh                 # builds pointman-next, runs every scenario
#   macos-next/scripts/keys-smoke-ax.sh s02 g_sidebar   # only the scenarios whose names start with these
#   KEYS_SMOKE_BIN=path/to/pointman-next ...            # a build you have
#   AGENT_DESKTOP=path/to/agent-desktop ...             # else the PATH's, else the desktop extension's
#
# On the Air, through its lock:  sh ~/lane/heavy.sh run <handle> "keys-smoke-ax" -- macos-next/scripts/keys-smoke-ax.sh
# It opens a window (each scenario launches its own app, on fixtures, with a fresh scratch folder for the settings file
# and what the app keeps beside it, its drafts and layouts), so never on mac-m4.
# Exits 1 when a check fails, 2 when it can't run.
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
next="$(cd "$here/.." && pwd)"

# Never on mac-m4: its node name is in the node's config (its host name says nothing of it, "Jamess-MacBook-Pro-7").
host="$(scutil --get LocalHostName 2>/dev/null || hostname -s)"
node="$(sed -n 's/^name *= *"\(.*\)"/\1/p' "$HOME/.config/pointman/node.toml" "$HOME/.config/pointman/agent.toml" 2>/dev/null | head -1)"
if [[ "$node" == "mac-m4" || "$host" == *m4* ]] && [[ "${KEYS_SMOKE_AX_ANYWHERE:-}" != 1 ]]; then
    echo "keys-smoke-ax: not on ${node:-$host} (it opens windows): run it on the Air" >&2
    exit 2
fi

AD="${AGENT_DESKTOP:-}"
if [[ -z "$AD" ]]; then
    AD="$(command -v agent-desktop || true)"
fi
if [[ -z "$AD" ]]; then
    AD="$(ls -d "$HOME/Library/Application Support/message-board/agent/extensions/desktop/agent-desktop/"*/agent-desktop 2>/dev/null | sort -V | tail -1)"
fi
[[ -x "$AD" ]] || { echo "keys-smoke-ax: no agent-desktop (set AGENT_DESKTOP)" >&2; exit 2; }

BIN="${KEYS_SMOKE_BIN:-}"
if [[ -z "$BIN" ]]; then
    (cd "$next" && CARGO_INCREMENTAL=0 cargo build -p pointman-next) || { echo "keys-smoke-ax: the build failed" >&2; exit 2; }
    BIN="${CARGO_TARGET_DIR:-$next/target}/debug/pointman-next"
fi
[[ -x "$BIN" ]] || { echo "keys-smoke-ax: no app at $BIN" >&2; exit 2; }

work="$(mktemp -d "${TMPDIR:-/tmp}/keys-smoke-ax.XXXXXX")"
pid=""
APP=""
# the main window's id while its app runs (start_app finds it once)
MAIN_WIN=""
passed=0 failed=0 skipped=0
failures=()

# ---- the tree, read by agent-desktop

# Reads a snapshot (stdin) for one question; prints the answer, exits 1 when there's none.
#   selected <name-prefix>   the selected row's name under the node whose name starts with the prefix
#   has <name-prefix>        whether a node's name starts with it
#   focused                  the focused node: role, name and value, tab-separated, on one line (a new line as \n)
#   value <role>             the value of the first node of that role (textfield: the reply box), as it is: no new
#                            line added
#   children <name-prefix>   the names of the node's children, one a line (the panels, in reading order)
#   named <name-prefix>      the value of the first node whose name starts with it (a divider's "50 : 50")
#   widths <name-prefix>     the widths of the node's children named "Panel: …", one a line (a snapshot with bounds)
axq() {
    python3 -I -c '
import json, sys
q = sys.argv[1:]
try:
    data = json.load(sys.stdin).get("data") or {}
except Exception:
    sys.exit(1)
tree = data.get("tree") or {}
def walk(n):
    yield n
    for c in n.get("children") or []:
        yield from walk(c)
def states(n):
    return [s.lower() for s in n.get("states") or []]
if q[0] == "selected":
    for n in walk(tree):
        if (n.get("name") or "").startswith(q[1]):
            for m in walk(n):
                if m is not n and "selected" in states(m):
                    print(m.get("name") or m.get("value") or "")
                    sys.exit(0)
    sys.exit(1)
if q[0] == "selected_id":
    # the identifier (AXIdentifier) of the selected row: the same row reads the same, while its words can tick with
    # the clock (the duration of a live trace, "247h 37m", turned "38m" between two reads, 11-10, g_tracenav_keys)
    for n in walk(tree):
        if (n.get("name") or "").startswith(q[1]):
            for m in walk(n):
                if m is not n and "selected" in states(m):
                    print((m.get("native_id") or {}).get("value") or "")
                    sys.exit(0)
    sys.exit(1)
if q[0] == "has":
    sys.exit(0 if any((n.get("name") or "").startswith(q[1]) for n in walk(tree)) else 1)
if q[0] == "has_in":
    # a node whose name has this text in it (a toast saying "VEL-12 moved to Review")
    sys.exit(0 if any(q[1] in (n.get("name") or "") for n in walk(tree)) else 1)
if q[0] == "ident":
    # a node with this AXIdentifier (native_id) in the tree: a read-only row has one but no ref
    sys.exit(0 if any((n.get("native_id") or {}).get("value") == q[1] for n in walk(tree)) else 1)
if q[0] == "where":
    # the node with this identifier and the window root, with their bounds, for a failed click report
    root = {k: v for k, v in tree.items() if k != "children"}
    for n in walk(tree):
        if (n.get("native_id") or {}).get("value") == q[1]:
            print(json.dumps({"node": {k: v for k, v in n.items() if k != "children"}, "root": root}))
            sys.exit(0)
    sys.exit(1)
if q[0] == "focused":
    for n in walk(tree):
        if "focused" in states(n):
            print("\t".join([n.get("role") or "", n.get("name") or "", str(n.get("value") or "")]).replace("\n", "\\n"))
            sys.exit(0)
    sys.exit(1)
if q[0] == "children":
    for n in walk(tree):
        if (n.get("name") or "").startswith(q[1]):
            for c in n.get("children") or []:
                print(c.get("name") or "")
            sys.exit(0)
    sys.exit(1)
if q[0] == "named":
    for n in walk(tree):
        if (n.get("name") or "").startswith(q[1]):
            print(str(n.get("value") or ""))
            sys.exit(0)
    sys.exit(1)
if q[0] == "widths":
    def width(n):
        b = n.get("bounds") or n.get("frame") or {}
        if isinstance(b, dict):
            return b.get("width", b.get("w"))
        if isinstance(b, list) and len(b) == 4:
            return b[2]
        return None
    for n in walk(tree):
        if (n.get("name") or "").startswith(q[1]):
            ws = [width(c) for c in n.get("children") or [] if (c.get("name") or "").startswith("Panel: ")]
            if not ws or None in ws:
                sys.exit(1)
            print("\n".join(str(w) for w in ws))
            sys.exit(0)
    sys.exit(1)
if q[0] == "value":
    for n in walk(tree):
        if (n.get("role") or "").lower() == q[1]:
            sys.stdout.write(str(n.get("value") or ""))
            sys.exit(0)
    sys.exit(1)
sys.exit(2)
' "$@"
}

# The main window's tree (or another window's, by title), as JSON.
# A read agent-desktop can't finish in time answers with an error whose disposition says a retry is safe: on the Air
# the main window's read just after j in Settings timed out ("Accessibility surface resolution exceeded its absolute
# deadline", 3.1 s, where reads take 190-350 ms), and the read after it was whole (11-10, g_settings_keys). A check
# then saw "" and failed on it. So snap reads again after the wait the error asks for, at most 3 tries. Each failed
# read is a line in $work/reads.log, with its time: ok() prints them with a check that fails, and the count at the end
# lists them, so a slow app still shows.
snap() {
    local title="${1:-Pointman Next}" win out rc try wait
    if [[ "$title" == "Pointman Next" && -n "$MAIN_WIN" ]]; then
        win="$MAIN_WIN"
    else
        win="$(window_id "$title")"
    fi
    for try in 1 2 3; do
        if [[ -n "$win" ]]; then
            out="$("$AD" snapshot --app "$APP" --window-id "$win" --compact --max-depth 40 ${BOUNDS:-} 2>/dev/null)"
        else
            out="$("$AD" snapshot --app "$APP" --compact --max-depth 40 ${BOUNDS:-} 2>/dev/null)"
        fi
        rc=$?
        [[ $rc -eq 0 ]] && break
        wait="$(read_failed "$try" 3 "${win:-the app}" "$rc" <<<"$out")" || break
        sleep "$wait"
    done
    printf '%s\n' "$out"
    return "$rc"
}

# read_failed <try> <of> <window> <exit>, the failed read's answer on stdin: a line in $work/reads.log; prints the
# seconds to wait when agent-desktop says a retry is safe (error.disposition.retry) and gives the wait
# (error.recovery.retry_after_ms) and tries are left, else exits 1.
read_failed() {
    python3 -I -c '
import datetime, json, sys
tr, of, win, rc, log = sys.argv[1:6]
raw = sys.stdin.read()
try:
    e = json.loads(raw).get("error") or {}
except Exception:
    e = None
now = datetime.datetime.now().strftime("%H:%M:%S.%f")[:-3]
if e is None:
    line, wait = "no answer (exit %s, %d bytes)" % (rc, len(raw.strip())), None
else:
    rec = e.get("recovery") or {}
    took = (e.get("details") or {}).get("elapsed_ms")
    line = "%s%s: %s" % (e.get("code") or "error", " after %s ms" % took if took is not None else "", e.get("message") or "")
    # every snapshot error is "safe" (nothing was done), but only some say waiting helps: a TIMEOUT gives its wait,
    # a WINDOW_NOT_FOUND has no recovery at all
    safe = (e.get("disposition") or {}).get("retry") == "safe" and rec.get("retryable") is not False
    wait = rec["retry_after_ms"] / 1000 if safe and isinstance(rec.get("retry_after_ms"), (int, float)) else None
if wait is not None and int(tr) < int(of):
    line += "; read again in %d ms" % (wait * 1000)
elif wait is not None:
    line += "; gave up"
else:
    line += "; not read again"
open(log, "a").write("read %s at %s, try %s of %s: %s\n" % (win, now, tr, of, line))
if wait is None or int(tr) >= int(of):
    sys.exit(1)
print(wait)
' "$1" "$2" "$3" "$4" "$work/reads.log"
}

# A window's id by its title. agent-desktop's list-windows has the windows' own titles only where the node may record
# the screen; without that it names every window for the binary ("pointman-next", the main window and Settings alike).
# So: the window list's title when one matches, else the window whose tree names it (its window node: "Pointman Next").
# "Settings" isn't a title: Settings' window is titled for the page it shows ("Account & devices" at launch), as the Mac
# app's is, so it's found as the window that isn't the main one and holds Settings' pages (settings_window_id).
window_id() {
    local title="$1" ids w
    if [[ "$title" == "Settings" ]]; then
        settings_window_id
        return
    fi
    ids="$("$AD" list-windows --app "$APP" 2>/dev/null | python3 -I -c '
import json, sys
title = sys.argv[1]
try:
    d = json.load(sys.stdin).get("data") or {}
except Exception:
    sys.exit(0)
ws = (d.get("windows") if isinstance(d, dict) else d) or []
w = next((w for w in ws if (w.get("title") or "") == title), None)
if w:
    print("=" + (w.get("id") or ""))
else:
    for w in ws:
        print(w.get("id") or "")
' "$title")"
    if [[ "$ids" == "="* ]]; then
        echo "${ids#=}"
        return
    fi
    for w in $ids; do
        if [[ "$("$AD" snapshot --app "$APP" --window-id "$w" --compact --max-depth 1 2>/dev/null | python3 -I -c '
import json, sys
try:
    print(((json.load(sys.stdin).get("data") or {}).get("tree") or {}).get("name") or "")
except Exception:
    pass
')" == "$title" ]]; then
            echo "$w"
            return
        fi
    done
}

# Settings' window id: the app's window that isn't the main one (MAIN_WIN) and has Settings' list of pages in its tree.
settings_window_id() {
    local others w
    others="$("$AD" list-windows --app "$APP" 2>/dev/null | python3 -I -c '
import json, sys
main = sys.argv[1]
try:
    d = json.load(sys.stdin).get("data") or {}
except Exception:
    sys.exit(0)
ws = (d.get("windows") if isinstance(d, dict) else d) or []
for w in ws:
    if (w.get("id") or "") not in ("", main):
        print(w["id"])
' "$MAIN_WIN")"
    [[ -n "$MAIN_WIN" ]] || return 0
    for w in $others; do
        if "$AD" snapshot --app "$APP" --window-id "$w" --compact --max-depth 40 2>/dev/null | axq has "Settings pages"; then
            echo "$w"
            return
        fi
    done
}

# keys.toml's spelling, as agent-desktop presses it: "opt+cmd+up" → alt+cmd+up, enter → return; "g>g" is two presses;
# several, space-separated
key() {
    local spec step
    for spec in "$@"; do
        IFS='>' read -ra steps <<<"$spec"
        for step in "${steps[@]}"; do
            step="${step//opt/alt}"
            step="${step//enter/return}"
            "$AD" press "$step" --app "$APP" >/dev/null 2>&1 || { echo "  (press $step failed)"; }
            sleep 0.15
        done
    done
    sleep 0.4
}

# ---- the app, one per scenario

start_app() {
    # a fresh folder each launch: the settings file, and the drafts and layouts the app keeps beside it (a draft left in
    # the reply box by one scenario would be the next one's, as the app keeps drafts through a quit)
    rm -rf "$work/state"
    mkdir -p "$work/state"
    # g_instructions_pane_card opens on a kept window: one channel panel, Planning, with a workflow's instructions from
    # @board (panels.json beside its settings, in the Mac app's shape)
    if [[ "${current:-}" == g_instructions_pane_card ]]; then
        cat > "$work/state/panels.json" <<'JSON'
{"tree":{"leaf":{"_0":{"id":"A1111111-1111-4111-8111-111111111111","content":{"kind":"thread","thread":28818,"pane":{"kind":"channel","channel":"ch_28818","opened_by":"board","instructions":"Check what's waiting to ship. Ship what's green; ask me in the thread about anything red."}}}}},"focused":"A1111111-1111-4111-8111-111111111111","layouts":[{"id":"C3333333-3333-4333-8333-333333333333","name":"Chat","tree":{"leaf":{"_0":{"id":"D4444444-4444-4444-8444-444444444444"}}}}],"current":0}
JSON
    fi
    # the updates' list is the built-in fixture's; only g_updates_prompt runs as a numbered build (POINTMAN_NEXT_BUILD),
    # so no other scenario's app checks by itself
    env -u POINTMAN_SERVER -u POINTMAN_TOKEN -u POINTMAN_NEXT_RELEASES POINTMAN_NEXT_SETTINGS="$work/state/settings.toml" POINTMAN_NEXT_THEME=night \
        "$BIN" >>"$work/app.log" 2>&1 &
    pid=$!
    for _ in $(seq 1 60); do
        if [[ -z "$APP" ]]; then
            APP="$("$AD" list-apps 2>/dev/null | python3 -I -c '
import json, sys
pid = int(sys.argv[1])
def walk(o):
    if isinstance(o, dict):
        if o.get("pid") == pid:
            print(o.get("name") or "")
            sys.exit(0)
        for v in o.values():
            walk(v)
    elif isinstance(o, list):
        for v in o:
            walk(v)
walk(json.load(sys.stdin))
' "$pid")"
        fi
        if [[ -n "$APP" ]]; then
            MAIN_WIN="$(window_id "Pointman Next")"
            if [[ -n "$MAIN_WIN" ]]; then
                sleep 0.8
                return 0
            fi
        fi
        sleep 0.5
    done
    echo "keys-smoke-ax: the app's window never showed (log: $work/app.log)" >&2
    return 1
}

stop_app() {
    [[ -n "$pid" ]] && kill "$pid" 2>/dev/null && wait "$pid" 2>/dev/null
    pid=""
    MAIN_WIN=""
    rm -rf "$work/state"
}

trap 'stop_app; [[ $failed -eq 0 ]] && rm -rf "$work"' EXIT

# ---- checks

current=""
reads_seen=0
ok() {
    # ok <what> <test...>: the test's exit status decides
    local what="$1"
    shift
    if "$@"; then
        echo "PASS $current: $what"
        passed=$((passed + 1))
    else
        echo "FAIL $current: $what"
        # the reads that failed since the last check (a check's reads are its arguments, read before ok runs)
        [[ -s "$work/reads.log" ]] && tail -n +$((reads_seen + 1)) "$work/reads.log" | sed 's/^/  /'
        failed=$((failed + 1))
        failures+=("$current: $what")
        snap >"$work/$current-$failed.json" 2>/dev/null
    fi
    if [[ -s "$work/reads.log" ]]; then reads_seen="$(wc -l <"$work/reads.log" | tr -d ' ')"; fi
}
skip() {
    echo "SKIP $current: $1"
    skipped=$((skipped + 1))
}
eq() { [[ "$1" == "$2" ]] || { echo "  got \"$1\", wanted \"$2\""; return 1; }; }
ne() { [[ "$1" != "$2" ]] || { echo "  still \"$1\""; return 1; }; }
starts() { [[ "$1" == "$2"* ]] || { echo "  got \"$1\", wanted it to start \"$2\""; return 1; }; }

sidebar_row() { snap | axq selected "Sidebar"; }
# the middle column's list: "<place>: N channels" (a channel has none)
threads_list() { snap | python3 -I -c '
import json, sys, re
d = json.load(sys.stdin).get("data") or {}
def walk(n):
    yield n
    for c in n.get("children") or []:
        yield from walk(c)
for n in walk(d.get("tree") or {}):
    if re.search(r": \d+ channels$", n.get("name") or ""):
        print(n["name"])
        break
'; }
focused() { snap | axq focused; }
has() { snap | axq has "$1"; }
has_in() { snap | axq has_in "$1"; }
lacks() { ! has "$1"; }
has_focus() { [[ -n "$(focused)" ]]; }
has_window() { [[ -n "$(window_id "$1")" ]]; }
reply_value() { snap | axq value textfield; }
# the reply box's text is exactly this, its last new lines too (which $(...) alone would drop)
reply_is() {
    local v
    v="$(snap | axq value textfield; printf .)"
    eq "${v%.}" "$1"
}

# Opens the sidebar's first channel (⌥↓, the next channel); it has no list beside it (MB-821), so its posts are there.
to_a_channel() {
    key "opt+down"
    [[ -n "$(posts_lists)" ]]
}

# Opens the Inbox, the keys in its list: the sample's channels with something new. Its first one opens, and is read. The
# board is polled every 500 ms, and a channel that's been read then leaves the list, so the open one is seldom a row here.
to_the_inbox() {
    key "shift+cmd+i" "opt+cmd+2"
    [[ "$(threads_list)" == "Inbox: "* ]]
}

# Puts the sidebar on the row named `title` (gg, then j until it's selected) and opens it with l.
sidebar_to() {
    key "g>g"
    for _ in $(seq 1 12); do
        [[ "$(sidebar_row)" == "$1"* ]] && { key "l"; return 0; }
        key "j"
    done
    return 1
}

# ---- the scenarios (crates/next-keys-smoke/src/scenarios.rs has each one's GPUI test, by the same name)

s01_letters_type_in_the_reply_box() {
    to_a_channel
    key "opt+cmd+r"
    ok "⌥⌘R gives the reply box the keys" starts "$(focused)" "textfield"
    key j k g d y i o h l
    ok "every letter typed" reply_is "jkgdyiohl"
}

s01_ctrl_w_then_a_letter_types_the_letter() {
    to_a_channel
    key "opt+cmd+r" "ctrl+w" x
    ok "⌃W then x types x" reply_is "x"
}

s01_shift_enter_and_opt_enter_break_the_line() {
    to_a_channel
    key "opt+cmd+r" a "shift+enter" b "opt+enter"
    ok "⇧↩ and ⌥↩ break the line" reply_is $'a\nb\n'
}

s01b_esc_leaves_the_reply_box() {
    to_a_channel
    key "opt+cmd+r" d r a f t escape
    ok "Esc leaves the reply box" ne "$(focused | cut -f1)" "textfield"
    ok "the draft is kept" reply_is "draft"
}

s01d_a_paste_goes_in_whole() {
    skip "a paste needs the clipboard (the GPUI test pastes into the reply box)"
}

# Dropped with a channel's list of threads (MB-821); the GPUI test s02_thread_list_keys, whose board isn't polled, still
# presses them in the Inbox:
#   - "k moves up, to the top": k, twice from the second row, selected the first again
#   - "⇧G goes to the bottom": it selected another row than the first
#   - "gg goes to the top": from the bottom, it selected the first again
# Here the Inbox is the only list with rows, and a channel leaves it once it's opened (to_the_inbox): no row above to go
# back to, and the bottom row is soon the only one. So gg and j are read by the channel each opens.
s02_thread_list_keys() {
    to_the_inbox || { ok "the Inbox's list" false; return; }
    local top
    key "g>g"
    top="$(posts_lists)"
    ok "gg opens the list's first channel" starts "$top" "Posts in "
    key j
    ok "j opens another" ne "$(posts_lists)" "$top"
    ok "its posts" starts "$(posts_lists)" "Posts in "
    ok "nothing is typed" reply_is ""
}

s02_enter_on_the_list_replies() {
    to_the_inbox || { ok "the Inbox's list" false; return; }
    key enter
    ok "↩ on the list gives the reply box the keys" starts "$(focused)" "textfield"
    ok "and types nothing" reply_is ""
}

s04_cmd_b_hides_and_shows_the_sidebar() {
    key "cmd+b"
    ok "⌘B hides the sidebar" lacks "Sidebar"
    key "cmd+b"
    ok "⌘B shows it again" has "Sidebar"
}

s11_the_view_menu() {
    skip "the menu bar's titles are read by the GPUI test (s11_the_view_menu)"
}

s11_the_view_keys() {
    skip "the keys' actions are read by the GPUI test (s11_the_view_keys)"
}

s11_zoom_steps() {
    skip "the zoom isn't in the tree"
}

s11_opt_cmd_r_replies_and_shift_cmd_i_is_the_inbox() {
    to_a_channel
    key "opt+cmd+r"
    ok "⌥⌘R: the reply box has the keys" starts "$(focused)" "textfield"
    key escape "shift+cmd+i"
    ok "⇧⌘I: the inbox" starts "$(threads_list)" "Inbox:"
}

g_sidebar_keys() {
    key "g>g"
    ok "gg: the top" starts "$(sidebar_row)" "Today"
    key j
    # Inbox opens its list in a panel (MainWindow.swift:739, a panelRow): the keys only point at it, as the GPUI test
    ok "j moves down onto Inbox" starts "$(sidebar_row)" "Inbox"
    ok "j only points at Inbox: the list is still Today's" starts "$(threads_list)" "Today:"
    key k
    ok "k moves up" starts "$(sidebar_row)" "Today"
}

# Dropped with a channel's list (MB-821): "h then l: back in the channel's list" (h from its list to the sidebar, l back
# into it). h is pressed in the Inbox's list now, and l takes the keys into a channel's posts.
g_navkeys_columns() {
    to_the_inbox || { ok "the Inbox's list" false; return; }
    ok "the Inbox's list has the keys" starts "$(focused_name)" "Inbox: "
    key h
    ok "h: the sidebar has them" eq "$(focused_name)" "Sidebar"
    to_a_channel
    local channel
    channel="$(posts_lists)"
    ok "a channel has no list beside it" eq "$(threads_list)" ""
    key "opt+cmd+1"
    ok "⌥⌘1: the sidebar has the keys" eq "$(focused_name)" "Sidebar"
    key l
    ok "l: out of the sidebar" ne "$(focused_name)" "Sidebar"
    ok "into the same channel's posts" eq "$(posts_lists)" "$channel"
    key "opt+cmd+up" escape
    ok "⌥⌘↑ then Esc: the reply box" starts "$(focused)" "textfield"
    key escape
    ok "Esc in the reply box: back to the posts" ne "$(focused | cut -f1)" "textfield"
}

# the picked trace's or workflow's row by its identifier (trace-item-<id>, workflow-item-<id>), not its words: they
# hold a live trace's duration and cost and a last run's "4m ago", which tick between two reads
picked_trace() { snap | axq selected_id "Traces: "; }
picked_workflow() { snap | axq selected_id "Workflows: "; }

g_tracenav_keys() {
    sidebar_to "Traces" || { ok "the Traces row" false; return; }
    local first
    first="$(picked_trace)"
    ok "a trace is selected" starts "$first" "trace-item-"
    key j
    ok "j moves the navigator's list" ne "$(picked_trace)" "$first"
    key k
    ok "k moves back" eq "$(picked_trace)" "$first"
    key /
    ok "/ searches" starts "$(focused)" "textfield"
}

g_tracenav_tree_follows_the_keys_into_the_trace() {
    sidebar_to "Traces" || { ok "the Traces row" false; return; }
    key enter
    ok "the tree's focus is in the open trace" has_focus
}

g_trace_keys() {
    skip "the open trace's rows are read by the GPUI test (g_trace_keys); the tree has no focus in it (see the tracenav one)"
}

g_workflows_list_keys() {
    sidebar_to "Workflows" || { ok "the Workflows row" false; return; }
    local first
    first="$(picked_workflow)"
    ok "a workflow is selected" starts "$first" "workflow-item-"
    key j
    ok "j moves down" ne "$(picked_workflow)" "$first"
    key k
    ok "k moves up" eq "$(picked_workflow)" "$first"
}

g_graph_keys() {
    skip "the graph's steps are read by the GPUI test (g_graph_keys)"
}

g_projects_board_keys() {
    skip "the board's cards are read by the GPUI test (g_projects_board_keys)"
}

g_clicks_on_a_thread_rows_words() {
    skip "a click on a row's words needs a pointer (headed): the GPUI test clicks"
}

# ---- panels: the "Panels: N" group holds one "Panel: <what>" group a panel, a picker's field "Find what goes here",
# then the dividers ("Divider between panels …", their share the value) and the saved layouts' buttons

focused_name() { focused | cut -f2; }
panels() { snap | axq children "Panels: " | grep '^Panel: '; }

s03_ctrl_w_v_and_h_panels() {
    to_a_channel
    key "opt+cmd+up" "ctrl+w>v"
    ok "⌃W v opens a panel" has "Panels: 2"
    ok "its picker's field has the keys" eq "$(focused_name)" "Find what goes here"
    key "ctrl+w>h"
    ok "⌃W h: the keys leave it for the panel on the left" ne "$(focused_name)" "Find what goes here"
}

s04_cmd_d_new_panel() {
    to_a_channel
    key "opt+cmd+up" "cmd+d"
    ok "⌘D opens a panel" has "Panels: 2"
}

s08c_empty_panel_moves() {
    to_a_channel
    key "opt+cmd+up" "ctrl+w>v" "ctrl+shift+cmd+left"
    ok "⌃⇧⌘← moves the empty panel to the left" eq "$(panels | head -1)" "Panel: What goes here?"
    ok "and its picker keeps the keys" eq "$(focused_name)" "Find what goes here"
}

s08d_picker_numbers() {
    to_a_channel
    key "opt+cmd+up" "ctrl+w>v" 2
    ok "2: a project" eq "$(panels | tail -1)" "Panel: Project"
    key "cmd+w" "ctrl+w>v" "ctrl+w>h" "ctrl+w>l" 1
    ok "1, with the keys back in the panel: a channel" starts "$(panels | tail -1)" "Panel: Channel"
}

g_tracefocus_trace_panel_keeps_keys() {
    to_a_channel
    key "opt+cmd+up" "ctrl+w>s" t r a enter
    ok "the traces, in a panel below" eq "$(panels | tail -1)" "Panel: Traces"
    local first
    first="$(picked_trace)"
    ok "a trace is picked in the panel" starts "$first" "trace-item-"
    key down j
    local moved
    moved="$(picked_trace)"
    ok "↓ and j move the traces" ne "$moved" "$first"
    key "opt+cmd+up" j
    ok "⌥⌘↑ then j: the channel's posts move, not the traces" eq "$(picked_trace)" "$moved"
}

# the names of the channel views' post lists in the tree ("Posts in <channel>"), one a line
posts_lists() { snap | python3 -I -c '
import json, sys
d = json.load(sys.stdin).get("data") or {}
def walk(n):
    yield n
    for c in n.get("children") or []:
        yield from walk(c)
for n in walk(d.get("tree") or {}):
    if (n.get("name") or "").startswith("Posts in "):
        print(n["name"])
'; }

s08_two_thread_panels_both_in_the_tree() {
    to_the_inbox || { ok "the Inbox's list" false; return; }
    # a channel panel (1): it holds the window's views, empty, until the list opens a channel in it. ⌃W h from it would
    # pass the panel on its left, which takes them back, so it moves left first (⌃⇧⌘←); then ⌃W h is the list, and gg j
    # opens another channel in it (the GPUI test s08_two_thread_panels_by_keys presses the same)
    key "opt+cmd+up" "ctrl+w>v" 1 "ctrl+shift+cmd+left" "ctrl+w>h" "g>g" j
    ok "two channel panels" has "Panels: 2"
    local lists
    lists="$(posts_lists)"
    ok "both channels' posts are in the tree" eq "$(printf '%s\n' "$lists" | grep -c .)" 2
    ok "each list named for its own channel" eq "$(printf '%s\n' "$lists" | sort -u | grep -c .)" 2
}

# Changed by MB-821: "its thread first" and "(a thread)" read a thread's row before its channel's; a row of the Inbox is
# a channel now, listed once. "and the thread stays open" read the list's selected row; ↩ opens the channel itself now.
g_refs_row_names_its_channel_once() {
    to_the_inbox || { ok "the Inbox's list" false; return; }
    key "g>g"
    local open rows
    open="$(posts_lists)"
    key "opt+cmd+l"
    ok "⌥⌘L on the Inbox's list: Open a Reference" has "Open a Reference: "
    ok "its field has the keys" eq "$(focused_name)" "Find a reference"
    rows="$(snap | axq children "Open a Reference: " | grep -E '^[0-9]+ ')"
    ok "its channel, once" eq "$rows" "1 ${open#Posts in }, Channel"
    key enter
    ok "↩ closes it" lacks "Open a Reference: "
    ok "and opens the channel: no list beside it" eq "$(threads_list)" ""
    ok "its posts" eq "$(posts_lists)" "$open"
}

# Changed by MB-821: "with no thread open" read that the channel ↩ opened showed its list with no row selected; a channel
# has no list, so its posts are read instead.
g_refs_header_names_its_channel_first() {
    to_the_inbox || { ok "the Inbox's list" false; return; }
    key "opt+cmd+r"
    local open
    open="$(posts_lists)"
    key "opt+cmd+l"
    ok "⌥⌘L from the reply box: the channel's header" has "Open a Reference: "
    ok "its channel first" eq "$(snap | axq children "Open a Reference: " | grep -E '^[0-9]+ ' | head -1)" "1 ${open#Posts in }, Channel"
    key escape
    ok "Esc gives the reply box the keys back" eq "$(focused | cut -f1)" "textfield"
    key "opt+cmd+l" enter
    ok "↩ opens the channel" lacks "Open a Reference: "
    ok "with no list beside it" eq "$(threads_list)" ""
    ok "its posts" eq "$(posts_lists)" "$open"
}

# ---- extension panes: the Extensions panel (next-panes) on the fixture's Release 18 pane, its controls found by their
# identifiers (AXIdentifier, Swift's: pane-button-<block>-<button>, pane-field-<block>-<field>, pane-credential-<block>)

# The ref of the node whose AXIdentifier is $1, from agent-desktop's find; empty when there's none.
ref_of() {
    local win
    win="$(window_id "Pointman Next")"
    "$AD" find --app "$APP" ${win:+--window-id "$win"} --native-id "$1" 2>/dev/null | python3 -I -c '
import json, sys
try:
    m = (json.load(sys.stdin).get("data") or {}).get("matches") or []
except Exception:
    m = []
print(next((x.get("ref_id") for x in m if x.get("ref_id")), ""))
'
}
# a node with the identifier: a control by `find` (it has a ref), else read from the tree (the credential row is text)
has_id() { [[ -n "$(ref_of "$1")" ]] || snap | axq ident "$1"; }

# Presses the node whose AXIdentifier is $1: a headless click (AXPress), no pointer.
click_id() {
    local ref
    ref="$(ref_of "$1")"
    [[ -n "$ref" ]] || { echo "  (no node $1)"; return 1; }
    local out
    out="$("$AD" click "$ref" 2>&1)" || {
        # the error as agent-desktop says it: code, message, disposition
        echo "  (click on $1 failed: $(printf '%s' "$out" | python3 -I -c '
import json, sys
t = sys.stdin.read()
try:
    e = json.loads(t).get("error") or {}
    print(e.get("code"), "|", e.get("message"), "|", json.dumps(e.get("disposition")))
except Exception:
    print(t.strip()[:300])
'))"
        BOUNDS=--include-bounds snap | { cat > "$work/where.json"; axq where "$1" < "$work/where.json"; axq where pane-pane_6 < "$work/where.json"; axq where pane-credential-token < "$work/where.json"; } | sed 's/^/  where: /'
        return 1
    }
    sleep 0.4
}

# ⌃W v, then "ext" ↩ in its picker: the Extensions panel; Release 18 opened by a click on its button.
to_release_18() {
    to_a_channel
    key "opt+cmd+up" "ctrl+w>v" e x t enter
    ok "Extensions, in the new panel" eq "$(panels | tail -1)" "Panel: Extensions"
    click_id "pane-open-pane_6"
    ok "Release 18 opens, its controls in the tree" has_id "pane-button-go-ship"
}

# Tab until the focused node is named $1 (at most 12 presses).
tab_to() {
    for _ in $(seq 1 12); do
        [[ "$(focused_name)" == "$1" ]] && return 0
        key tab
    done
    return 1
}

g_panes_tap_an_action() {
    to_release_18
    # Ship sits below the window's fold in the 800 px window (its y is past the window's bottom), and AXPress refuses
    # a node whose offscreen state is on: Tab to it first, which scrolls the pane to it, as a person would
    tab_to "Ship"
    click_id "pane-button-go-ship"
    sleep 1
    ok "a click on Ship taps it, and the fixture's extension takes it" has "✓ Done"
}

g_panes_submit_a_form() {
    to_release_18
    tab_to "Note"
    ok "Tab reaches the form's note" eq "$(focused_name)" "Note"
    key s h i p
    ok "what's typed goes in it" eq "$(focused | cut -f3)" "ship"
    key enter
    sleep 1
    ok "↩ in the box sends the form, and it's taken" has "✓ Sent"
}

g_panes_tab_skips_the_credential() {
    to_release_18
    ok "the credential is shown" has_id "pane-credential-token"
    local stops=() n
    for _ in $(seq 1 9); do
        key tab
        stops+=("$(focused_name)")
    done
    n="$(printf '%s\n' "${stops[@]:0:8}" | sort -u | grep -c .)"
    ok "Tab never stops on the credential" eq "$(printf '%s\n' "${stops[@]}" | grep -c "GitHub token")" 0
    ok "it stops on the pane's 8 controls" eq "$n" 8
    ok "then round to the first again" eq "${stops[8]}" "${stops[0]}"
}

# a divider's share as the tree says it ("45 : 55"), and the first panel's share of the two panels' widths, in percent
divider_share() { snap | axq named "Divider between panels side by side"; }
width_share() {
    BOUNDS=--include-bounds snap | axq widths "Panels: " | python3 -I -c '
import sys
w = [float(x) for x in sys.stdin.read().split()]
print(round(100 * w[0] / (w[0] + w[1])) if len(w) == 2 else "")'
}
near() { [[ -n "$1" && $(( $1 - $2 )) -le 2 && $(( $2 - $1 )) -le 2 ]] || { echo "  got \"$1\", wanted $2 (±2)"; return 1; }; }

g_panels_resize_by_keys() {
    to_a_channel
    key "opt+cmd+up" "ctrl+w>v" 1
    ok "two panels side by side, the new one with the keys" starts "$(panels | tail -1)" "Panel: Channel"
    ok "the divider between them says half each" eq "$(divider_share)" "50 : 50"
    key "ctrl+cmd+left"
    ok "⌃⌘←: the focused panel's edge moves left a step" eq "$(divider_share)" "45 : 55"
    ok "and the panels' widths in the tree follow" near "$(width_share)" 45
    key "ctrl+cmd+right" "ctrl+cmd+right"
    ok "⌃⌘→ twice: two steps right" eq "$(divider_share)" "55 : 45"
    ok "the widths too" near "$(width_share)" 55
    key "ctrl+cmd+="
    ok "⌃⌘=: an even share again" eq "$(divider_share)" "50 : 50"
    ok "in the widths" near "$(width_share)" 50
}

g_panels_terminal_by_keys() {
    to_a_channel
    key "opt+cmd+up" "ctrl+w>v" 4
    ok "4: a terminal panel, at Open a terminal" eq "$(panels | tail -1)" "Panel: Terminal"
    ok "Open a terminal has the keys, on its first row" starts "$(focused_name)" "1 "
    key 1
    sleep 1
    ok "1: the board's first terminal opens in the panel" starts "$(panels | tail -1)" "Panel: Terminal: "
    ok "the terminal has the keys" starts "$(focused_name)" "Terminal: "
}

# 10. Today by keys (main.swift's 10): ⌃⌘N goes to Today with the typing in Add a todo; typed and Return, the fixture's
# core takes it (todo_5); ⇧⌘Y opens the todos' history, Esc closes it
lacks_id() { ! has_id "$1"; }
s10_today_by_keys() {
    to_a_channel
    key "ctrl+cmd+n"
    sleep 0.5
    ok "⌃⌘N goes to Today" starts "$(sidebar_row)" "Today"
    ok "and puts the typing in Add a todo" starts "$(focused)" "textfield	Add a todo"
    key m i l k enter
    sleep 0.5
    ok "typed and Return: the todo goes to core, which takes it" has_id "pane-check-todos-todo_5"
    key "shift+cmd+y"
    sleep 0.5
    ok "⇧⌘Y opens the todos' history" has_id "todo-history"
    key escape
    sleep 0.5
    ok "Esc closes it" lacks_id "todo-history"
}

# the sidebar's Pinned and Machines (MainWindow.swift's panel rows): j only points at Pinned (it reads as selected),
# l opens its panel with the keys, and again brings that one forward; Machines is red with what's wrong, and Return opens
# its panel (from the Files screen j went through: back to the panels first)
g_sidebar_panel_rows() {
    sidebar_to "Pinned" || { ok "the Pinned row" false; return; }
    ok "l: a Pinned panel" eq "$(panels | tail -1)" "Panel: Pinned"
    local n
    n="$(panels | wc -l | tr -d ' ')"
    key "opt+cmd+1"
    sidebar_to "Pinned"
    ok "again: that panel, not another" eq "$(panels | wc -l | tr -d ' ')" "$n"
    key "opt+cmd+1" "g>g"
    for _ in $(seq 1 14); do
        [[ "$(sidebar_row)" == "Machines"* ]] && break
        key "j"
    done
    ok "Machines is red with what's wrong" starts "$(sidebar_row)" "Machines, "
    key enter
    ok "Return: a Machines panel" eq "$(panels | tail -1)" "Panel: Machines"
}

# search's ⌘K half, in the ⌘K bar (VEL-75 b): ⌘K puts the keys in the bar, with no sheet over the window; "planning" ↩
# (Go to's first row) opens the Planning channel with the keys in its reply box (you jumped there to reply); ⌘K, then Esc
# on the empty bar, gives the keys back to the reply box (the GPUI twin also opens a task by its ref, and a channel)
g_search_jump_to() {
    key "cmd+k"
    ok "⌘K: the bar has the keys" eq "$(focused_name)" "Jump to or search"
    ok "no sheet over the window" lacks_id "jump-sheet"
    key p l a n n i n g enter
    sleep 0.5
    ok "planning ↩: not the bar" ne "$(focused_name)" "Jump to or search"
    ok "the channel's reply box has the keys" starts "$(focused)" "textfield"
    key "cmd+k" escape
    sleep 0.3
    ok "⌘K, Esc: not the bar" ne "$(focused_name)" "Jump to or search"
    ok "the reply box has the keys again" starts "$(focused)" "textfield"
}

# updates: ⌃⌘U shows the prompt at once, over the window, with the keys. This build is 202611061200 and the fixture's
# list has Next's 202611071030 and the Mac app's newer 202611071500: it names Next's. ↩ (OK) closes it once it has
# waited its moment; ⌃⌘U again shows it again, and Esc closes it. (The GPUI twin: ↩ and Esc wait, the quiet moment, a
# reply half typed.)
g_updates_prompt() {
    key "ctrl+cmd+u"
    sleep 0.5
    ok "⌃⌘U shows the updates prompt" has_id "update-prompt"
    ok "with the keys, naming Next's newest build, not the Mac app's" starts "$(focused_name)" "Pointman Next 202611071030 is out"
    sleep 1.5
    key enter
    sleep 0.5
    ok "↩ (OK) closes it" lacks_id "update-prompt"
    key "ctrl+cmd+u"
    sleep 2
    key escape
    sleep 0.5
    ok "⌃⌘U again, then Esc: closed" lacks_id "update-prompt"
}

# stills (VEL-76): with POINTMAN_NEXT_STILLS=<dir>, a SIGUSR1 has each open window write a still of itself there,
# <window>-<unix ms>.png, and print "still: <path>", with no Screen Recording and no focus taken (the Swift keys-smoke's
# capture(), main.swift:67). Only this scenario's app starts with it. (No GPUI twin: a test's window has no window server;
# app/src/stills.rs tests the names, the signal's pipe, the PNG writer, the .part rename and a round per frame.)
still_count() { find "$work/stills" -name '*.png' 2>/dev/null | wc -l | tr -d ' '; }
wait_stills() {
    local want="$1"
    for _ in $(seq 1 30); do
        [[ "$(still_count)" -ge "$want" ]] && return 0
        sleep 0.1
    done
    echo "  $(still_count) stills, wanted $want"
    return 1
}
# Whether a PNG is a window's picture, not one colour: at least 400x300, and 16 colours or more once sips shrinks it.
not_blank() {
    local png="$1" small="$work/not-blank.bmp"
    [[ -s "$png" ]] || { echo "  no file at $png"; return 1; }
    sips -s format bmp -Z 256 "$png" --out "$small" >/dev/null 2>&1 || { echo "  sips can't read $png"; return 1; }
    python3 -I - "$png" "$small" "$(sips -g pixelWidth -g pixelHeight "$png" 2>/dev/null | awk '/pixel/ {print $2}' | tr '\n' ' ')" <<'PY'
import struct, sys
png, bmp, size = sys.argv[1], sys.argv[2], sys.argv[3].split()
w, h = (int(size[0]), int(size[1])) if len(size) == 2 else (0, 0)
data = open(bmp, "rb").read()
off = struct.unpack_from("<I", data, 10)[0]
bw, bh = struct.unpack_from("<ii", data, 18)
bpp = struct.unpack_from("<H", data, 28)[0] // 8
row = (abs(bw) * bpp + 3) & ~3
colours = set()
for y in range(abs(bh)):
    line = data[off + y * row: off + y * row + abs(bw) * bpp]
    colours.update(line[i:i + bpp] for i in range(0, len(line), bpp))
if w < 400 or h < 300:
    print(f"  {w}x{h}: too small for a window")
    sys.exit(1)
if len(colours) < 16:
    print(f"  {w}x{h} but only {len(colours)} colours: blank")
    sys.exit(1)
PY
}
# The main window's stills' unix ms, oldest first, one a line.
main_still_ms() { find "$work/stills" -name 'pointman-next-*.png' 2>/dev/null | sed -n 's/.*-\([0-9]\{13\}\)\.png$/\1/p' | sort -n; }
# A burst, as thread-stills.sh sends it: 4 SIGUSR1s 60, 90 and 150 ms apart (each sent at its time, spun to, as a busy
# Mac's sleep runs long). Each is a still of its own, named for when its signal came: each one's ms after the first's
# within 40 ms of its signal's after the first signal, not queued behind the PNG before it.
burst_follows_gaps() {
    local before sent got
    before="$(main_still_ms | wc -l | tr -d ' ')"
    sent="$(python3 -I -c '
import os, signal, sys, time
pid, start, at, sent = int(sys.argv[1]), time.time(), 0.0, []
for gap in (0, 0.06, 0.09, 0.15):
    at += gap
    while time.time() < start + at:
        pass
    sent.append(time.time() * 1000)
    os.kill(pid, signal.SIGUSR1)
print(" ".join(f"{s:.1f}" for s in sent))
' "$pid")"
    for _ in $(seq 1 40); do
        [[ "$(main_still_ms | wc -l | tr -d ' ')" -ge $((before + 4)) ]] && break
        sleep 0.1
    done
    sleep 0.3
    got="$(main_still_ms | tail -n +$((before + 1)) | tr '\n' ' ')"
    python3 -I -c '
import sys
sent = [float(s) for s in sys.argv[1].split()]
got = [int(g) for g in sys.argv[2].split()]
signals = [round(s - sent[0]) for s in sent]
stills = [g - got[0] for g in got]
if len(got) != len(sent):
    print(f"  {len(got)} stills for {len(sent)} signals (at {signals} ms): named at {stills} ms")
    sys.exit(1)
if any(abs(s - g) > 40 for s, g in zip(signals, stills)):
    print(f"  signals at {signals} ms, but the stills named at {stills} ms")
    sys.exit(1)
' "$sent" "$got"
}
g_stills_on_sigusr1() {
    local keys main before settings
    keys="$(focused)"
    kill -USR1 "$pid"
    ok "SIGUSR1 writes a still of the main window" wait_stills 1
    main="$(find "$work/stills" -name 'pointman-next-*.png' 2>/dev/null | head -1)"
    ok "named for its window: pointman-next-<unix ms>.png" test -n "$main"
    ok "its path printed" grep -qF "still: $main" "$work/app.log"
    ok "it isn't blank" not_blank "$main"
    ok "the app runs on, the keys where they were" eq "$(kill -0 "$pid" && focused)" "$keys"
    ok "4 signals 60, 90 and 150 ms apart: 4 stills, named 60, 90 and 150 ms apart (±40 ms)" burst_follows_gaps
    ok "each written as a .part, then renamed: none left" eq "$(find "$work/stills" -name '*.part' | wc -l | tr -d ' ')" 0
    ok "the app runs on after the burst" kill -0 "$pid"
    key "cmd+,"
    sleep 1
    before="$(still_count)"
    kill -USR1 "$pid"
    ok "with Settings open, a still of each window" wait_stills $((before + 2))
    # Settings' window is titled for its page (account-devices-<ms>.png at launch), so its still is the one
    # that isn't the main window's.
    settings="$(find "$work/stills" -name '*.png' ! -name 'pointman-next-*' 2>/dev/null | head -1)"
    ok "Settings' still, named for its page" test -n "$settings"
    ok "its path printed" grep -qF "still: $settings" "$work/app.log"
    ok "Settings' own, not blank" not_blank "$settings"
}

# control: the banner (ControlledBanner.swift; the Mac app's Control.swift:230). The app starts with a grant on this Mac
# (POINTMAN_NEXT_CONTROLLED, set to agent.toml's name for this scenario only): the banner's own window, with the Mac
# app's words and identifiers, and the keys still in the main window. It shows on screen for the scenario's few seconds.
# (The GPUI twin: another Mac's shows nothing, two grants, Stop greyed, ended, no node here.)
# The banner's window is an AXSystemDialog (status-bar level, on every Space), which agent-desktop's list-windows and
# snapshot don't show (round 8: the app's window is there, at 424x42 under the menu bar, and System Events reads its
# tree). So this scenario reads it through System Events: one line a node, "depth|role|title|description|identifier".
banner_dump() {
    osascript - "$APP" <<'AS' 2>/dev/null
on walk(node, depth)
    set acc to ""
    tell application "System Events"
        try
            set acc to (depth as text) & "|" & (role of node as text) & "|" & (title of node as text) & "|" & (description of node as text) & "|" & (value of attribute "AXIdentifier" of node as text) & linefeed
        end try
        if depth < 8 then
            try
                repeat with c in (UI elements of node)
                    set acc to acc & my walk(c, depth + 1)
                end repeat
            end try
        end if
    end tell
    return acc
end walk
on run argv
    set acc to ""
    tell application "System Events" to tell process (item 1 of argv)
        repeat with w in windows
            if subrole of w is "AXSystemDialog" then set acc to acc & my walk(w, 0)
        end repeat
    end tell
    return acc
end run
AS
}
banner_says() { banner_dump | grep -qF "$1"; }
banner_has_id() { banner_dump | grep -q "|$1\$"; }
banner_window() { [[ -n "$(banner_dump)" ]]; }
g_controlled_banner() {
    if [[ -z "${POINTMAN_NEXT_CONTROLLED:-}" ]]; then
        skip "no node set up on this Mac (agent.toml has no name): never a banner"
        return
    fi
    sleep 1
    ok "this Mac's grant opens the banner's window" banner_window
    ok "saying who, from which device" banner_says "James is controlling this Mac from James's iPad"
    ok "with Stop, by the Mac app's identifier" banner_has_id controlled-stop
    ok "and the keys stay in the main window" has_focus
}

# instructions (Instructions.swift, FLOW-4): the app opens on a kept window whose channel panel has a workflow's
# instructions from @board: the card by the Mac app's identifiers; with the panel's keys Esc puts it away and its tab
# brings it back; Done takes it off. (The GPUI twin: another panel's Esc, the reply box's Esc and ⌘↩, the layout kept and
# saved, new ones showing again, the 4,000-character cap.)
g_instructions_pane_card() {
    ok "the channel panel shows its instructions, from @board" has "Instructions from @board"
    ok "by the Mac app's identifiers" has_id pane-instructions-done
    key "opt+cmd+up" escape
    ok "Esc with the panel's keys puts them away, a tab to show them again" has_id pane-instructions-show
    click_id pane-instructions-show
    ok "the tab brings them back" has_id pane-instructions-done
    click_id pane-instructions-done
    ok "Done takes them off" lacks "Instructions from @board"
}

# A button by its name (a node with no AXIdentifier, as the Projects toast's Undo), pressed headless.
click_button() {
    local win ref
    win="$(window_id "Pointman Next")"
    ref="$("$AD" find --app "$APP" ${win:+--window-id "$win"} --role button --name "$1" --exact 2>/dev/null | python3 -I -c '
import json, sys
try:
    m = (json.load(sys.stdin).get("data") or {}).get("matches") or []
except Exception:
    m = []
print(next((x.get("ref_id") for x in m if x.get("ref_id")), ""))
')"
    [[ -n "$ref" ]] || { echo "  (no button $1)"; return 1; }
    "$AD" click "$ref" >/dev/null 2>&1 || { echo "  (click on $1 failed)"; return 1; }
    sleep 0.4
}

# pins (PostPins.swift's PinKeys and Undo; the GPUI twin has the act log, ⌥⇧P, a refused pin and the Pinned panel): on the
# built-in fixture only, the app never talks to a board here. ⇧P pins the selected post, shown at once with Undo in the
# toast (pins-undo); Undo takes it back and the toast goes.
g_pinned_posts() {
    key "cmd+k"
    key p l a n n i n g enter
    sleep 0.5
    key escape "opt+cmd+up" "g>g" j
    key "shift+p"
    ok "⇧P pins the selected post: its toast has Undo" has_id pins-undo
    click_id pins-undo
    ok "Undo takes it back: the toast goes" lacks_id pins-undo
    key "shift+p" "shift+p"
    ok "⇧P again unpins it, with Undo to pin it back" has_id pins-undo
}

# Projects writes (ProjectBoard.swift's toast, GanttChart.swift's handles; the GPUI twin has the act log, the Timeline's
# ends and a refusal): on the built-in fixture only. ↓ picks a card, ⌘→ moves it a column on, shown at once with "moved
# to" and Undo in the toast; Undo puts it back.
g_projects_writes() {
    sidebar_to "Project boards" || { ok "the Project boards row" false; return; }
    key enter
    sleep 0.5
    key down "cmd+right"
    sleep 0.3
    ok "⌘→ moves the picked card on: the toast says where" has_in "moved to"
    ok "with an Undo" has "Undo"
    click_button "Undo"
    ok "Undo puts it back: the Undo goes" lacks "Undo"
}

# Traces kept for (TraceKeep.swift; the GPUI twin has the act log, 0 sent as itself, Return deleting and a refusal): the
# built-in fixture's profile is the workspace's owner, and nothing here reaches a board. ⌘, then ↓ to Privacy & Security,
# → into it, ↓ to the row; → moves it on to a year, ← back to shorter asks first (words are deleted), Esc cancels.
settings_focused() { snap Settings | axq focused; }
g_tracekeep_an_owners_changes() {
    key "cmd+,"
    sleep 1
    local n
    for n in $(seq 1 12); do
        [[ "$(snap Settings | axq selected "Settings pages")" == "Privacy & Security"* ]] && break
        key down
    done
    ok "↓ reaches Privacy & Security" starts "$(snap Settings | axq selected "Settings pages")" "Privacy & Security"
    key right
    for n in $(seq 1 25); do
        [[ "$(settings_focused)" == *"Traces kept for"* ]] && break
        key down
    done
    ok "↓ to Traces kept for" has_in_settings "Traces kept for"
    local before after
    before="$(settings_focused)"
    key right
    sleep 0.4
    after="$(settings_focused)"
    ok "→ moves it on (an owner's row, written to the fixture)" ne "$after" "$before"
    key left
    sleep 0.4
    ok "← back to shorter asks first" has_in_settings "Delete agents' run words older than"
    key escape
    sleep 0.4
    ok "Esc cancels: the question goes" lacks_in_settings "Delete agents' run words older than"
}
has_in_settings() { snap Settings | axq has_in "$1"; }
lacks_in_settings() { ! has_in_settings "$1"; }

# New channel (⌘N, with a first post; ⌥⌘N, without) and Message someone (Sheets.swift; the GPUI twin has the posted text,
# a taken name's error, the narrowing of names and Esc to the reply box): on the built-in fixture. ⌘N opens New channel
# with the name having the keys, Esc closes; ⌥⌘N New channel; ⇧⌘N Message someone, typing narrows its names.
g_sheets_new_thread_channel_dm() {
    key "cmd+n"
    sleep 0.4
    ok "⌘N opens New channel" has_id new-sheet
    ok "its name has the keys" starts "$(focused)" "textfield"
    key j k
    ok "letters type in the name: the list didn't act" has_id new-sheet
    key escape
    sleep 0.4
    ok "Esc closes it" lacks_id new-sheet
    key "opt+cmd+n"
    sleep 0.4
    ok "⌥⌘N opens New channel" has_in "New channel"
    key escape
    sleep 0.4
    key "shift+cmd+n"
    sleep 0.4
    ok "⇧⌘N opens Message someone" has_in "Message someone"
    key v e l
    sleep 0.4
    ok "typing narrows the names" has_in "@velocity"
    key escape
    sleep 0.4
    ok "Esc closes it" lacks_in "Message someone"
}
lacks_in() { ! has_in "$1"; }

g_panelfocus_one_mark() {
    skip "the one mark is each panel's selected state: the GPUI test reads it (g_panelfocus_one_mark)"
}

g_settings_window() {
    key "cmd+,"
    sleep 1
    ok "⌘, opens Settings" has_window "Settings"
}

g_settings_keys() {
    local main
    main="$(sidebar_row)"
    key "cmd+,"
    sleep 1
    local page
    page="$(snap Settings | axq selected "Settings pages")"
    key down
    ok "↓ moves Settings to the next page" ne "$(snap Settings | axq selected "Settings pages")" "$page"
    key j
    ok "j in Settings leaves the main window's sidebar where it was" eq "$(sidebar_row)" "$main"
}

all=(
    s01_letters_type_in_the_reply_box s01_ctrl_w_then_a_letter_types_the_letter s01_shift_enter_and_opt_enter_break_the_line
    s01b_esc_leaves_the_reply_box s01d_a_paste_goes_in_whole s02_thread_list_keys s02_enter_on_the_list_replies
    s04_cmd_b_hides_and_shows_the_sidebar s11_the_view_menu s11_the_view_keys s11_zoom_steps
    s11_opt_cmd_r_replies_and_shift_cmd_i_is_the_inbox g_sidebar_keys g_navkeys_columns g_tracenav_keys
    g_tracenav_tree_follows_the_keys_into_the_trace g_trace_keys g_workflows_list_keys g_graph_keys g_projects_board_keys
    g_clicks_on_a_thread_rows_words g_settings_window g_settings_keys
    s03_ctrl_w_v_and_h_panels s04_cmd_d_new_panel s08c_empty_panel_moves s08d_picker_numbers
    g_tracefocus_trace_panel_keeps_keys g_panelfocus_one_mark s08_two_thread_panels_both_in_the_tree
    g_refs_row_names_its_channel_once g_refs_header_names_its_channel_first
    g_panes_tap_an_action g_panes_submit_a_form g_panes_tab_skips_the_credential g_panels_resize_by_keys
    g_panels_terminal_by_keys s10_today_by_keys g_search_jump_to g_updates_prompt g_stills_on_sigusr1 g_sidebar_panel_rows g_controlled_banner g_pinned_posts g_projects_writes g_tracekeep_an_owners_changes g_sheets_new_thread_channel_dm
    g_instructions_pane_card
)

tree_less=(s01d_a_paste_goes_in_whole s11_the_view_menu s11_the_view_keys s11_zoom_steps g_trace_keys g_graph_keys
    g_projects_board_keys g_clicks_on_a_thread_rows_words g_panelfocus_one_mark)

for s in "${all[@]}"; do
    if [[ $# -gt 0 ]]; then
        wanted=0
        for p in "$@"; do [[ "$s" == "$p"* ]] && wanted=1; done
        [[ $wanted == 1 ]] || continue
    fi
    current="$s"
    if [[ "$(type -t "$s")" != function ]]; then
        skip "no such scenario"
        continue
    fi
    # the ones the tree can't show don't need an app
    if [[ " ${tree_less[*]} " == *" $s "* ]]; then
        "$s"
        continue
    fi
    if [[ "$s" == g_updates_prompt ]]; then export POINTMAN_NEXT_BUILD=202611061200; else unset POINTMAN_NEXT_BUILD; fi
    # only g_stills_on_sigusr1 starts with a stills folder (else a SIGUSR1 ends the app, as it always has)
    if [[ "$s" == g_stills_on_sigusr1 ]]; then export POINTMAN_NEXT_STILLS="$work/stills"; else unset POINTMAN_NEXT_STILLS; fi
    # only g_controlled_banner starts with a grant on this Mac, named as its node is (agent.toml's name)
    unset POINTMAN_NEXT_CONTROLLED
    if [[ "$s" == g_controlled_banner ]]; then
        here="$(sed -n 's/^name *= *"\(.*\)".*/\1/p' "$HOME/.config/pointman/agent.toml" 2>/dev/null | head -1)"
        if [[ -n "$here" ]]; then export POINTMAN_NEXT_CONTROLLED="$here"; fi
    fi
    start_app || { failed=$((failed + 1)); failures+=("$s: the app didn't start"); continue; }
    "$s"
    stop_app
done

echo "$passed passed, $failed failed, $skipped skipped (the GPUI tests: cargo test -p next-keys-smoke)"
if [[ -s "$work/reads.log" ]]; then
    echo "$(wc -l <"$work/reads.log" | tr -d ' ') reads failed (each read again when agent-desktop gave a wait):"
    sed 's/^/  /' "$work/reads.log"
fi
if [[ $failed -gt 0 ]]; then
    printf '  %s\n' "${failures[@]}"
    echo "snapshots of each failure and the app's log: $work"
    exit 1
fi
