#!/usr/bin/env python3
# A stand-in coding harness for tests/harness_goldens.rs, copied into a test's bin/ as `claude` and as `codex`.
#
# - Notes how it was started in bin/calls.jsonl: its name, argv, folder and whole environment.
# - Replays the recorded stream bin/plan.json names for this start (one per start, in order) to stdout.
# - What it's given goes in bin/inputs.jsonl: codex's prompt (stdin, read to its end, as `codex exec -` does);
#   claude's stream-json lines, one at each `{"#": "read"}` and the rest once its stream is over, until the node
#   closes its input.
# - A line that's a JSON string is printed as plain text (a text harness's answer); `{"#": "stderr", "text": …}` goes
#   to stderr.
# - `{"#": "gate"}` waits for bin/gate (and takes it away): the test makes one once the node has reported the
#   step before it, so no two steps run together. `{"#": "open?"}` notes whether its input is still open half a
#   second on. `{"#": "exit", "code": n}` exits with n.
# - `{"#": "write", "after": flag, "name": file, "content": json}` writes that JSON as `file` in the folder its argv
#   names after `flag` (Vibe's export.json in its --output-dir).
import json
import os
import pathlib
import select
import sys
import time

bin = pathlib.Path(sys.argv[0]).parent
name = pathlib.Path(sys.argv[0]).name
calls = bin / "calls.jsonl"
n = len(calls.read_text().splitlines()) if calls.exists() else 0
with calls.open("a") as f:
    f.write(json.dumps({"harness": name, "args": sys.argv[1:], "cwd": os.getcwd(), "env": dict(os.environ)}) + "\n")
stream = json.loads((bin / "plan.json").read_text())[n]


def note(**what):
    with (bin / "inputs.jsonl").open("a") as f:
        f.write(json.dumps({"call": n, **what}) + "\n")


if name == "codex":
    note(stdin=sys.stdin.read())

for raw in open(stream):
    raw = raw.strip()
    if not raw:
        continue
    line = json.loads(raw)
    if isinstance(line, str):  # a plain text line, as a text harness prints its answer
        print(line, flush=True)
        continue
    step = line.get("#")
    if step is None:
        print(raw, flush=True)
    elif step == "stderr":
        print(line["text"], file=sys.stderr, flush=True)
    elif step == "read":
        note(line=sys.stdin.readline().rstrip("\n"))
    elif step == "gate":
        gate, until = bin / "gate", time.time() + 60
        while not gate.exists():
            if time.time() > until:
                sys.exit(3)
            time.sleep(0.02)
        gate.unlink()
    elif step == "open?":
        ready, _, _ = select.select([sys.stdin], [], [], 0.5)
        got = sys.stdin.readline() if ready else "\n"
        if got.strip():
            note(line=got.rstrip("\n"))
        note(open=bool(got))
    elif step == "write":
        folder = pathlib.Path(sys.argv[sys.argv.index(line["after"]) + 1])
        folder.mkdir(parents=True, exist_ok=True)
        (folder / line["name"]).write_text(json.dumps(line["content"]))
    elif step == "exit":
        sys.exit(line["code"])

if name != "codex":
    for rest in sys.stdin:
        note(line=rest.rstrip("\n"))
