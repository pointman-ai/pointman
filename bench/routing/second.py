"""Open question 5: what score should wake a second agent too? The model's scores on the 74 posts where it
chooses (cases.json, from cases.py), against the gold labels."""
import json, torch
from gliner2 import AutoExtractor
torch.set_num_threads(4)
cases = json.load(open("cases.json"))
m = AutoExtractor.from_pretrained("fastino/GLiNER2.5-Decide").to("cpu").eval()
rows = []
with torch.inference_mode():
    for c in cases:
        out = m.classify_text(c["text"], {"route": {"labels": c["labels"], "multi_label": True, "cls_threshold": 0.0}}, include_confidence=True)
        s = sorted(((x["confidence"], x["label"]) for x in out["route"]), reverse=True)
        rows.append({"id": c["id"], "gold": c["gold"], "n": len(s), "top": s[0], "second": s[1]})
json.dump(rows, open("second.json", "w"))
print("second-score threshold | posts that would wake a 2nd agent | of those, 2nd agent in gold | top pick wrong but 2nd right")
for t in (0.3, 0.5, 0.7, 0.8, 0.9):
    extra = [r for r in rows if r["second"][0] >= t]
    useful = [r for r in extra if r["second"][1] in r["gold"]]
    rescue = [r for r in extra if r["top"][1] not in r["gold"] and r["second"][1] in r["gold"]]
    print(f"  >= {t:.1f} | {len(extra):2}/{len(rows)} | {len(useful):2} | {len(rescue):2}")
for gap in (0.02, 0.05, 0.1):
    extra = [r for r in rows if r["top"][0] - r["second"][0] <= gap]
    rescue = [r for r in extra if r["top"][1] not in r["gold"] and r["second"][1] in r["gold"]]
    print(f"  within {gap} of the top | {len(extra):2}/{len(rows)} | rescues {len(rescue)}")
wrong = [r for r in rows if r["top"][1] not in r["gold"]]
print(f"top pick wrong: {len(wrong)}; 2nd would be right in {sum(r['second'][1] in r['gold'] for r in wrong)}")
