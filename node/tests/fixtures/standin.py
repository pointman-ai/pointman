#!/usr/bin/env python3
"""A stand-in for `claude` in the node's live session tests (tests/sessions_live.rs).

    standin.py [--ask] [FIRST PROMPT]

With --ask it first asks a trust question worded like Claude Code's and waits for Enter (anything
else: it exits 3). Then it reports its state to herdr as an agent integration would
(pane.report_agent, idle/working), says where it runs and its MB_RUN_ID, and takes the first
prompt and every line typed into it as a turn: working for a moment, a line saying how long the
prompt was (never its text), then idle. A bracketed paste is one prompt. The prompt "exit" ends it.

Started as a wake starts claude (the prompt first, then claude's flags), it takes the prompt and
ignores the flags, and writes how it was started to .standin-launch.json in its folder. A first
prompt of "die" makes it exit before it works.
"""

import json
import os
import socket
import sys
import time

PANE = os.environ.get("HERDR_PANE_ID")
SOCK = os.environ.get("HERDR_SOCKET_PATH")
START, END = "\x1b[200~", "\x1b[201~"


def report(state):
    if not (PANE and SOCK):
        return
    request = {"id": "standin", "method": "pane.report_agent",
               "params": {"pane_id": PANE, "source": "custom:mb-node-test", "agent": "standin", "state": state}}
    try:
        s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        s.settimeout(1)
        s.connect(SOCK)
        s.sendall((json.dumps(request) + "\n").encode())
        s.recv(4096)
        s.close()
    except OSError:
        pass


def say(text):
    print(text, flush=True)


args = sys.argv[1:]
ask = "--ask" in args
args = [a for a in args if a != "--ask"]
# how it was started, for the tests (it runs in a test's own folder)
try:
    with open(".standin-launch.json", "w") as f:
        json.dump({"argv": sys.argv, "run": os.environ.get("MB_RUN_ID"), "path": os.environ.get("PATH")}, f)
except OSError:
    pass
if args and args[0] == "die":     # a session that closes before it works
    time.sleep(0.5)
    sys.exit(1)
if ask:
    say(" Do you trust the files in this folder?\n\n " + os.getcwd() + "\n\n"
        " Claude Code may read, write, or execute files contained in this directory.\n\n"
        " ❯ 1. Yes, proceed\n   2. No, exit\n\n Enter to confirm · Esc to exit")
    if sys.stdin.readline().strip():
        sys.exit(3)
    say("standin: trusted")
say(f"standin: ready in {os.getcwd()} run={os.environ.get('MB_RUN_ID', '-')}")

turns = 0


def turn(text):
    global turns
    turns += 1
    report("working")
    time.sleep(0.6)
    say(f"standin: prompt {turns}: {len(text)} chars, {text.count(chr(10)) + 1} lines")
    if text.strip() == "exit":
        sys.exit(0)
    report("idle")


if args:
    turn(args[0])
else:
    report("idle")
while True:
    line = sys.stdin.readline()
    if not line:
        break
    text = line.rstrip("\n")
    if text.startswith(START):
        while END not in text:
            more = sys.stdin.readline()
            if not more:
                break
            text += "\n" + more.rstrip("\n")
        text = text.replace(START, "").replace(END, "")
    turn(text)
