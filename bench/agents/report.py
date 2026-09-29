"""Summarise bench/results/agents.jsonl by round and variant (and per task with --tasks).

    uv run python bench/agents/report.py [--round r2] [--tasks]
"""
import argparse
import json
import statistics as st
from collections import defaultdict
from pathlib import Path


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--file", default="bench/results/agents.jsonl")
    ap.add_argument("--round")
    ap.add_argument("--tasks", action="store_true")
    args = ap.parse_args()
    rows = [json.loads(line) for line in Path(args.file).read_text().splitlines() if line.strip()]
    rows = [r for r in rows if r.get("score") is not None and (not args.round or r.get("round", "r1") == args.round)]
    groups = defaultdict(list)
    for r in rows:
        key = (r.get("round", "r1"), r["variant"], r["task"] if args.tasks else "")
        groups[key].append(r)
    print(f"{'round':6} {'variant':20} {'task':15} {'n':>3} {'score':>6} {'turns':>6} {'wall s':>7} {'cost $':>7}")
    for (rnd, variant, task), rs in sorted(groups.items()):
        print(f"{rnd:6} {variant:20} {task:15} {len(rs):3d} {st.mean(r['score'] for r in rs):6.3f} "
              f"{st.mean(r['turns'] or 0 for r in rs):6.1f} {st.mean(r['wall_s'] for r in rs):7.1f} "
              f"{st.mean(r['cost'] or 0 for r in rs):7.3f}")


if __name__ == "__main__":
    main()
