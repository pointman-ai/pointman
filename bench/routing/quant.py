import io, json, statistics, sys, time
import torch
__file__ = "bench.py"
exec(open("bench.py").read().split('# ---- baselines ----')[0])
from gliner2 import AutoExtractor

torch.set_num_threads(1)                      # the server gives the router one core
m = AutoExtractor.from_pretrained("fastino/GLiNER2.5-Decide").to("cpu").eval()
cases = []
for p in posts:
    cands = candidates(p) or sorted(channel_agents.get(p["channel"], set()) & WAKES)
    if len(cands) > 1:
        cases.append((p["id"], state(p), {h: describe(h) for h in cands}))
print(len(cases), "posts with a choice to make")

def size_mb(model):
    buf = io.BytesIO(); torch.save(model.state_dict(), buf); return buf.tell() / 1e6

def run(model, label):
    picks, ms = {}, []
    with torch.inference_mode():
        for pid, text, labels in cases:
            t = time.perf_counter()
            out = model.classify_text(text, {"route": {"labels": labels, "multi_label": True, "cls_threshold": 0.0}}, include_confidence=True)
            ms.append((time.perf_counter() - t) * 1000)
            scores = {x["label"]: x["confidence"] for x in out["route"]}
            picks[pid] = max(scores, key=scores.get)
    print(f"{label:6} CPU 1 thread: p50 {statistics.median(ms):.0f} ms, p95 {sorted(ms)[int(len(ms)*.95)-1]:.0f} ms")
    return picks

print(f"fp32 weights: {size_mb(m):.0f} MB")
fp32 = run(m, "fp32")
torch.backends.quantized.engine = "qnnpack"
q = torch.ao.quantization.quantize_dynamic(m, {torch.nn.Linear}, dtype=torch.qint8, inplace=True)
print(f"int8 weights: {size_mb(q):.0f} MB")
int8 = run(q, "int8")
same = sum(fp32[k] == int8[k] for k in fp32)
print(f"same pick: {same}/{len(fp32)}")
gold_hits = lambda picks: sum(1 for pid in picks if picks[pid] in (set(next(p for p in posts if p['id']==pid)['participants']) if 'all' in GOLD[pid] else GOLD[pid]))
print(f"right (pick in gold): fp32 {gold_hits(fp32)}/{len(fp32)}, int8 {gold_hits(int8)}/{len(int8)}")
