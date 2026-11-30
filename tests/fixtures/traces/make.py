"""Makes run-41.json (a run's Claude Code log, as a node keeps it) and waterfalls.json (what Trace 0.5.0 draws from it)
for tests/test_traces.py: python tests/fixtures/traces/make.py <Trace 0.5.0's folder or repo>

The run: a wake in channel 900 with a tool call, two in parallel (one failing), a sub-agent with its own calls, a board
call that moves it to channel 901, then a second wake, which starts in none and replies with `in_thread` alone: its
create_post's result puts it in 901. Each waterfall is the extension's `full` block with every span's
input and output as its `open` gives them."""

import json
import os
import shutil
import sys
import tempfile
from pathlib import Path

trace_repo = Path(sys.argv[1]).expanduser()
sys.path[:0] = [str(trace_repo), str(trace_repo / "tests")]

from helpers import T0, Log, posted, text, tool  # noqa: E402
from pointman_trace.runs import Run, account  # noqa: E402
from pointman_trace.trace import Waterfall  # noqa: E402

here = Path(__file__).parent
END = T0 + 60_000            # the log's last write: the run's end


def write(folder: Path) -> None:
    log = Log(folder, 41, "scene", channel=900, live=False)
    log.say("req_1", text("Looking at the files first."), tool("tu_1", "Bash", command="ls -la", description="List files"))
    log.results(("tu_1", "a.txt\nb.txt", False))
    log.say("req_2", tool("tu_2", "Read", file_path="/work/a.txt"), tool("tu_3", "Grep", pattern="needle", path="/work"),
            usage={"input_tokens": 40, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 2000,
                   "output_tokens": 55})
    log.results(("tu_2", "hello from a.txt", False), ("tu_3", "grep: /work: Permission denied", True))
    log.say("req_3", tool("tu_4", "Task", description="Check the docs", subagent_type="Explore",
                          prompt="Find the setup page"))
    log.say("req_4", tool("tu_5", "Read", file_path="/work/docs/setup.md"), parent="tu_4")
    log.results(("tu_5", "Run make setup, then the zanzibar check", False), parent="tu_4")
    log.say("req_5", text("The setup page says: make setup."), parent="tu_4")
    log.results(("tu_4", "make setup", False))
    log.say("req_6", tool("tu_6", "mcp__pointman__create_post", channel=901, blocks=["Setup is make setup."]))
    log.results(("tu_6", "posted [9012]", False))
    log.say("req_7", text("Done: posted the answer in 901."))
    log.result(0.05, took=9000)
    log.say("req_8", text("A second wake."), tool("tu_7", "mcp__pointman__create_post", in_thread="post_9012",
                                                  blocks=["And make check."]), after=20_000)
    log.results(("tu_7", posted(901, "And make check.", "“Answers” (ch_{})"), False))
    log.say("req_9", text("Replied."))
    log.result(0.08)
    os.utime(log.path, (END / 1000, END / 1000))


def main() -> None:
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        write(folder)
        shutil.copy(folder / "run-41.json", here / "run-41.json")
        prompt = json.loads((folder / "run-41.prompt").read_text())["message"]["content"]
        run = Run(41, folder / "run-41.json")
        run.look(now=END / 1000 + 3600)
        account(run, {})
        out = {"run": {"id": 41, "handle": "scene", "channel": 900, "started_ms": T0, "ended_ms": END,
                       "prompt": prompt}, "waterfalls": {}}
        for channel in (900, 901, None):
            wf = Waterfall("tr", f"Channel {channel}" if channel else "Run 41", channel=channel)
            wf.take([t for t in run.turns if channel is None or channel in t.channels])
            block = wf.full({})
            for n, s in enumerate(block["spans"]):
                for op in wf.open(s["id"]):
                    s.update(op["put_items"]["items"][0])
            out["waterfalls"][str(channel)] = block
    (here / "waterfalls.json").write_text(json.dumps(out, indent=1, ensure_ascii=False) + "\n")


if __name__ == "__main__":
    main()
