"""GLiNER2.5-Decide's encoder (DeBERTa-v3-large, ~all of its time) on ONNX Runtime: speed and picks vs PyTorch fp32.

Runs with one thread, as the server's router gets. The heads stay in PyTorch; only `model.encoder` is swapped.
"""
import os, json, statistics, sys, time, types
import numpy as np, torch
__file__ = "bench.py"
exec(open("bench.py").read().split('# ---- baselines ----')[0])
from gliner2 import AutoExtractor
import onnxruntime as ort

torch.set_num_threads(1)
OUT = os.environ.get("ORT_DIR", "onnx")
os.makedirs(OUT, exist_ok=True)
m = AutoExtractor.from_pretrained("fastino/GLiNER2.5-Decide").to("cpu").eval()
cases = []
for p in posts:
    cands = candidates(p) or sorted(channel_agents.get(p["channel"], set()) & WAKES)
    if len(cands) > 1:
        cases.append((p["id"], state(p), {h: describe(h) for h in cands}))
print(len(cases), "posts with a choice to make")

def run(label):
    picks, ms, scores_all = {}, [], {}
    with torch.inference_mode():
        for pid, text, labels in cases:
            t = time.perf_counter()
            out = m.classify_text(text, {"route": {"labels": labels, "multi_label": True, "cls_threshold": 0.0}}, include_confidence=True)
            ms.append((time.perf_counter() - t) * 1000)
            scores = {x["label"]: x["confidence"] for x in out["route"]}
            picks[pid] = max(scores, key=scores.get); scores_all[pid] = scores
    ms.sort()
    print(f"{label:14} p50 {statistics.median(ms):5.0f} ms  p95 {ms[int(len(ms)*.95)-1]:5.0f} ms  mean {statistics.mean(ms):5.0f} ms", flush=True)
    return picks, scores_all

class Encoder(torch.nn.Module):          # what gets exported: ids, mask -> last_hidden_state
    def __init__(self, enc): super().__init__(); self.enc = enc
    def forward(self, input_ids, attention_mask):
        return self.enc(input_ids=input_ids, attention_mask=attention_mask).last_hidden_state

class OrtEncoder(torch.nn.Module):       # stands in for model.encoder
    def __init__(self, path):
        super().__init__()
        o = ort.SessionOptions(); o.intra_op_num_threads = 1; o.inter_op_num_threads = 1
        o.graph_optimization_level = ort.GraphOptimizationLevel.ORT_ENABLE_ALL
        self.sess = ort.InferenceSession(path, o, providers=["CPUExecutionProvider"])
    def forward(self, input_ids=None, attention_mask=None, **_):
        h = self.sess.run(None, {"input_ids": input_ids.numpy().astype(np.int64),
                                 "attention_mask": attention_mask.numpy().astype(np.int64)})[0]
        return types.SimpleNamespace(last_hidden_state=torch.from_numpy(h))

fp32 = f"{OUT}/encoder.onnx"
if not os.path.exists(fp32):
    ids = torch.randint(5, 1000, (1, 64)); mask = torch.ones_like(ids)
    t = time.time()
    torch.onnx.export(Encoder(m.encoder).eval(), (ids, mask), fp32, input_names=["input_ids", "attention_mask"],
                      output_names=["last_hidden_state"], opset_version=17, dynamo=False,
                      dynamic_axes={"input_ids": {0: "b", 1: "n"}, "attention_mask": {0: "b", 1: "n"}, "last_hidden_state": {0: "b", 1: "n"}})
    print(f"exported in {time.time()-t:.0f} s")
int8 = f"{OUT}/encoder-int8.onnx"
if "--int8" in sys.argv and not os.path.exists(int8):
    from onnxruntime.quantization import quantize_dynamic, QuantType
    quantize_dynamic(fp32, int8, weight_type=QuantType.QInt8)

base, base_scores = run("torch fp32")
enc = m.encoder
variants = [("ort fp32", fp32)] + ([("ort int8", int8)] if "--int8" in sys.argv else [])
gold_hits = lambda picks: sum(1 for pid in picks if picks[pid] in (set(next(p for p in posts if p['id']==pid)['participants']) if 'all' in GOLD[pid] else GOLD[pid]))
print(f"{'torch fp32':14} right {gold_hits(base)}/{len(base)}")
for label, path in variants:
    m.encoder = OrtEncoder(path)
    picks, scores = run(label)
    diff = max(abs(scores[k][h] - base_scores[k][h]) for k in scores for h in scores[k])
    print(f"{label:14} right {gold_hits(picks)}/{len(picks)}, same pick as torch {sum(picks[k]==base[k] for k in picks)}/{len(picks)}, max score diff {diff:.4f}")
    m.encoder = enc
