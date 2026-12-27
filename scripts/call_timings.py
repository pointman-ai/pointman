#!/usr/bin/env python3
"""A call's turns as a table: ms per stage, from the engine's `timing {...}` lines (node/engine/README.md, Timings).

    scripts/call_timings.py [call_27] [--log extension.log] [--json]

The newest call in the log when none is named. The stages add up to the total: from the person's last voiced sound
to the first packet of the answer. A turn asked while another was being answered (overlap), or answered first by a
set line, is shown and left out of the medians.

An answer goes to the newest turn said to its agent before its first words, not to the turn its lines name: one
answer can cover two turns, and the engine, which counts an answer a turn, names an older one from then on.
"""

import argparse
import json
import re
from pathlib import Path
from statistics import median

LOG = Path.home() / "Library/Application Support/message-board/agent/extensions/calls/extension.log"
MARKS = ["speech_end", "turn_committed", "stt_start", "stt_done", "said", "first_text", "first_sentence",
         "tts_start", "tts_done", "first_sound"]
STAGES = ["notice stop", "stt queue", "stt", "hand over", "agent", "sentence", "voice queue", "voice", "play"]
LINE = re.compile(r"timing (\{.*?\})")


def turns(lines, call=None):
    """(the call, its turns in order), each turn's marks at their first time."""
    found = [r for l in lines for m in LINE.findall(l) if "at" in (r := json.loads(m))]
    call = call or (found[-1]["call"] if found else None)
    rows, open_ = [], {}
    waiting, newest, answering, answers = {}, {}, set(), {}   # by agent; answers: (agent, the turn named) to its row
    for r in sorted(found, key=lambda r: r["at"]):
        if r["call"] != call:
            continue
        key = (r["turn"], r.get("agent") if r["turn"] == "greeting" else None)
        if key not in open_ or r["mark"] == "speech_end":   # a new seat counts its person's turns from 1 again
            open_[key] = {"turn": r["turn"], "agent": None, "at": {}, "note": ""}
            rows.append(open_[key])
        t, agent, mark = open_[key], r.get("agent"), r["mark"]
        if mark == "said":
            newest[agent] = t
            waiting.setdefault(agent, []).append(t)
            if agent in answering:
                t["note"] = "overlap"
        elif agent:
            if mark in ("filler", "first_text") and r["turn"] != "greeting":
                answers[agent, r["turn"]] = newest.get(agent, t)
            t = answers.get((agent, r["turn"]), t)
            if mark == "first_text":
                answering.add(agent)
                covers = waiting.pop(agent, [])
                for w in covers if len(covers) > 1 else []:
                    w["note"] = "overlap"
            elif mark == "turn_end":
                answering.discard(agent)
        t["agent"] = agent or t["agent"]
        t["at"].setdefault(mark, r["at"])
    for t in rows:
        at = t["at"]
        if "filler" in at and at["filler"] <= at.get("first_text", at["filler"]):
            t["note"] = "set line"
        elif "said" not in at:
            t["note"] = "no words"
        elif "first_sound" not in at:
            t["note"] = t["note"] or "no sound"
        t["ms"] = {s: at[b] - at[a] for s, a, b in zip(STAGES, MARKS, MARKS[1:]) if a in at and b in at}
        start = at.get("speech_end", at.get("said"))
        t["total"] = at["first_sound"] - start if "first_sound" in at and start else None
    return call, rows


def medians(rows):
    """Each stage's (median, worst), slowest first, then the total's, over the turns with nothing noted."""
    clean = [t for t in rows if not t["note"] and t["turn"] != "greeting"]
    got = {s: [t["ms"][s] for t in clean if s in t["ms"]] for s in STAGES}
    out = sorted(((s, round(median(v)), max(v)) for s, v in got.items() if v), key=lambda x: -x[1])
    totals = [t["total"] for t in clean]
    return out + ([("total", round(median(totals)), max(totals))] if totals else []), len(clean)


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("call", nargs="?")
    p.add_argument("--log", type=Path, default=LOG)
    p.add_argument("--json", action="store_true")
    a = p.parse_args()
    call, rows = turns(a.log.read_text(errors="replace").splitlines(), a.call)
    if not rows:
        raise SystemExit(f"No timings with clock times for {a.call or 'any call'} in {a.log}.")
    if a.json:
        return print(json.dumps({"call": call, "turns": rows}, indent=1))
    mids, n = medians(rows)
    print(f"{call}: median and worst of {n} clean turns, ms, slowest first")
    for s, mid, worst in mids:
        print(f"  {s:<12}{mid:>7}{worst:>8}")
    print("\n" + f"{'turn':<14}{'agent':<14}" + "".join(f"{s:>12}" for s in STAGES) + f"{'total':>8}  note")
    for t in rows:
        cells = "".join(f"{t['ms'].get(s, '-'):>12}" for s in STAGES)
        print(f"{t['turn']:<14}{t['agent'] or '-':<14}{cells}{'-' if t['total'] is None else t['total']:>8}  {t['note']}")


if __name__ == "__main__":
    main()
