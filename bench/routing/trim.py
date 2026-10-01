import statistics, time
import torch
__file__ = "bench.py"
exec(open("bench.py").read().split('# ---- baselines ----')[0])
from gliner2 import AutoExtractor
torch.set_num_threads(1)
m = AutoExtractor.from_pretrained("fastino/GLiNER2.5-Decide").to("cpu").eval()

def st(p, prev, new):
    lines = [f"Thread “{p['title']}” in #{p['channel']}."]
    if p["context"] and prev:
        c = p["context"][-1]
        lines.append(f"Previous post, by @{c['author']}: {' '.join(c['body'].split())[:prev]}")
    lines.append(f"New post, by @james: {' '.join(p['body'].split())[:new]}")
    return "\n".join(lines)

def gold_hit(p, pick):
    g = GOLD[p["id"]]
    return pick in (set(p["participants"]) if "all" in g else g)

for prev, new, desc in [(300, 700, 220), (200, 400, 120), (150, 300, 80), (0, 300, 80)]:
    ms, right, n = [], 0, 0
    with torch.inference_mode():
        for p in posts:
            cands = candidates(p) or sorted(channel_agents.get(p["channel"], set()) & WAKES)
            if len(cands) < 2:
                continue
            labels = {h: describe(h)[:desc] for h in cands}
            t = time.perf_counter()
            out = m.classify_text(st(p, prev, new), {"route": {"labels": labels, "multi_label": True, "cls_threshold": 0.0}}, include_confidence=True)
            ms.append((time.perf_counter() - t) * 1000)
            scores = {x["label"]: x["confidence"] for x in out["route"]}
            n += 1; right += gold_hit(p, max(scores, key=scores.get))
    print(f"previous post {prev:3} chars, new post {new:3}, descriptions {desc:3}: p50 {statistics.median(ms):4.0f} ms, right {right}/{n}")
