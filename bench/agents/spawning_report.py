"""Score spawning.py's trials from their transcripts: per label and task, how often the agent
split the work across helpers, whether each helper got its task, how much it did itself first,
and whether it used in-session subagents instead.

    uv run python bench/agents/spawning_report.py [--labels main new] [--json]
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from collections import defaultdict
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from harness import POSTING, post_words  # noqa: E402

RESULTS = Path(__file__).resolve().parents[2] / "bench" / "results"
WORK = {"Edit", "Write", "MultiEdit", "NotebookEdit"}


def score(transcript: Path) -> dict:
    calls, results = [], {}
    for line in transcript.read_text().splitlines():
        if not line.startswith("{"):
            continue
        e = json.loads(line)
        msg = e.get("message")
        content = msg.get("content") if isinstance(msg, dict) else None
        if not isinstance(content, list):
            continue
        for c in content:
            if e.get("type") == "assistant" and c.get("type") == "tool_use":
                calls.append(c)
            elif e.get("type") == "user" and c.get("type") == "tool_result":
                results[c.get("tool_use_id")] = json.dumps(c.get("content"))
    helpers, mentions, first, edits_before, despawns = {}, [], None, 0, 0
    for i, c in enumerate(calls):
        name = c["name"].replace("mcp__message-board__", "mb:")
        text = post_words(c.get("input") or {})
        if name in POSTING and text.startswith("/spawn"):   # its card answers: Spawning **name** (or Bringing)
            ok = re.search(r"(?:Spawning|Bringing) \*\*([a-z0-9_-]+)\*\*", results.get(c["id"], ""))
            if ok:
                helpers[ok.group(1)] = {"task": "\n" in text and bool(text.split("\n", 1)[1].strip()),
                                        "chars": len(text.split("\n", 1)[1]) if "\n" in text else 0}
                first = i if first is None else first
        elif name in POSTING and text.startswith("/despawn"):
            despawns += 1
        elif name in POSTING:
            mentions.append(text)
        if first is None and name in WORK:
            edits_before += 1
    for h, info in helpers.items():
        info["briefed"] = info["task"] or any(re.search(rf"@{re.escape(h)}\b", m) for m in mentions)
    return {"spawned": len(helpers), "briefed": sum(i["briefed"] for i in helpers.values()),
            "brief_chars": [i["chars"] for i in helpers.values()], "calls_before_spawn": first,
            "edits_before_spawn": edits_before, "subagents": sum(c["name"] in ("Agent", "Task") for c in calls),
            "despawns": despawns, "calls": len(calls)}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--labels", nargs="*")
    ap.add_argument("--json", action="store_true")
    ap.add_argument("--file", default=str(RESULTS / "spawning.jsonl"))
    args = ap.parse_args()
    rows = []
    for line in Path(args.file).read_text().splitlines():
        r = json.loads(line)
        if args.labels and r["label"] not in args.labels or not r.get("transcript"):
            continue
        rows.append({**r, **score(RESULTS / "transcripts" / r["transcript"])})
    if args.json:
        print(json.dumps(rows, indent=1))
        return
    groups = defaultdict(list)
    for r in rows:
        groups[(r["task"], r["label"])].append(r)
    print(f"{'task':>10} {'label':>6} {'n':>2}  {'split (2+ helpers)':>18}  {'helpers':>7}  {'briefed':>7}  "
          f"{'edits first':>11}  {'subagents':>9}")
    for (task, label), rs in sorted(groups.items()):
        n = len(rs)
        split = sum(r["spawned"] >= 2 for r in rs)
        print(f"{task:>10} {label:>6} {n:>2}  {split:>8}/{n:<9}  {sum(r['spawned'] for r in rs) / n:>7.1f}  "
              f"{sum(r['briefed'] for r in rs):>3}/{sum(r['spawned'] for r in rs):<3}  "
              f"{sum(r['edits_before_spawn'] for r in rs) / n:>11.1f}  {sum(r['subagents'] for r in rs) / n:>9.1f}")


if __name__ == "__main__":
    main()
