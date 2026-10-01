# The posts where the model has a choice to make, with their gold labels, as cases.json (ignored by git: board content)
import json
__file__ = "bench.py"
exec(open("bench.py").read().split('# ---- baselines ----')[0])
out = []
for p in posts:
    cands = candidates(p) or sorted(channel_agents.get(p["channel"], set()) & WAKES)
    if len(cands) > 1:
        gold = sorted(set(p["participants"]) if "all" in GOLD[p["id"]] else GOLD[p["id"]])
        out.append({"id": p["id"], "text": state(p), "labels": {h: describe(h) for h in cands}, "gold": gold})
json.dump(out, open("cases.json", "w"))
print(len(out))
