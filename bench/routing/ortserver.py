"""On the server, in a one-off container from the router's image: PyTorch fp32 vs the encoder on
ONNX Runtime (int8), one thread, on the 74 routing cases (cases.json). Prints speed, and picks against gold."""
import json, os, statistics, sys, time, types
import numpy as np, torch
import onnxruntime as ort
from gliner2 import AutoExtractor
torch.set_num_threads(1)
cases = json.load(open("cases.json"))
m = AutoExtractor.from_pretrained("fastino/GLiNER2.5-Decide").to("cpu").eval()

def run(label):
    picks, ms = {}, []
    with torch.inference_mode():
        for c in cases:
            t = time.perf_counter()
            out = m.classify_text(c["text"], {"route": {"labels": c["labels"], "multi_label": True, "cls_threshold": 0.0}}, include_confidence=True)
            ms.append((time.perf_counter() - t) * 1000)
            s = {x["label"]: x["confidence"] for x in out["route"]}
            picks[c["id"]] = max(s, key=s.get)
    ms.sort()
    right = sum(picks[c["id"]] in c["gold"] for c in cases)
    print(f"{label:10} p50 {statistics.median(ms):6.0f} ms  p95 {ms[int(len(ms)*.95)-1]:6.0f} ms  right {right}/{len(cases)}", flush=True)
    return picks

class OrtEncoder(torch.nn.Module):
    def __init__(self, path):
        super().__init__()
        o = ort.SessionOptions(); o.intra_op_num_threads = 1; o.inter_op_num_threads = 1
        o.graph_optimization_level = ort.GraphOptimizationLevel.ORT_ENABLE_ALL
        self.sess = ort.InferenceSession(path, o, providers=["CPUExecutionProvider"])
    def forward(self, input_ids=None, attention_mask=None, **_):
        h = self.sess.run(None, {"input_ids": input_ids.numpy().astype(np.int64), "attention_mask": attention_mask.numpy().astype(np.int64)})[0]
        return types.SimpleNamespace(last_hidden_state=torch.from_numpy(h))

base = run("torch fp32") if "--skip-torch" not in sys.argv else None
for path in sys.argv[1:]:
    if path.startswith("--"): continue
    enc = m.encoder; m.encoder = OrtEncoder(path)
    if base is None: del enc; import gc; gc.collect()
    picks = run(os.path.basename(path).replace("encoder", "ort").replace(".onnx", "") or "ort")
    if base: print(f"           same pick as torch {sum(picks[k] == base[k] for k in picks)}/{len(picks)}")
    m.encoder = enc if base else m.encoder
