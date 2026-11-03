"""Route a person's post with no @mention: which agent(s) should it wake? (thread 868)

Compares today's rule (every agent that has posted in the conversation: the post's thread when it's a
reply, else its channel), "the last agent to post", and GLiNER2.5-Decide over the agents in the conversation
and channel, on 84 real board posts (DMs left out:
a DM goes to the other member). Gold labels: gold.py.
"""

import json
import statistics
import sys
import time
from pathlib import Path

HERE = Path(__file__).parent
sys.path.insert(0, str(HERE))
from gold import GOLD  # noqa: E402

data = json.loads((HERE / "board.json").read_text())
agents = {a["handle"]: a for a in data["agents"]}
WAKES = {h for h, a in agents.items() if a["wake"] and not a["despawned_at"]} | {"linux"}   # linux answers from its own inbox
posts = [p for p in data["posts"] if p["channel"] is not None]   # DMs: always the other member

# agents seen answering in each channel (who a post opening a conversation there could be for)
channel_agents: dict[str, set] = {}
for p in data["posts"]:
    channel_agents.setdefault(p["channel"], set()).update(p["participants"], p["answered"])

NOBODY = ("nobody", "No agent needs to answer: the post only opens a new channel or thread, "
                    "is a status note to everyone, or only acknowledges or thanks.")


def describe(h: str) -> str:
    d = " ".join((agents.get(h, {}).get("description") or h).split())
    return d[:220]


def candidates(p) -> list[str]:
    c = set(p["participants"]) | (channel_agents.get(p["channel"], set()) if p["first"] or not p["participants"] else set())
    return sorted(h for h in c if h in WAKES)


def gold_of(p) -> set:
    g = GOLD[p["id"]]
    return set(p["participants"]) | {"all"} if "all" in g else g


def last_agent(p) -> str | None:
    for c in reversed(p["context"]):
        if c["author"] in agents and c["author"] != "mac":
            return c["author"]
    return None


def state(p) -> str:
    lines = [f"In #{p['channel']}."]
    if p["context"]:
        c = p["context"][-1]
        lines.append(f"Previous post, by @{c['author']}: {' '.join(c['body'].split())[:300]}")
    lines.append(f"New post, by @james: {' '.join(p['body'].split())[:700]}")
    return "\n".join(lines)


def score(name, picks: dict[int, set]):
    right = extra = missed = woke = 0
    for p in posts:
        g, w = gold_of(p), picks[p["id"]]
        woke += len(w)
        if g == {"none"}:
            ok = not w
            extra += len(w)
        else:
            hit = w & g
            ok = bool(hit) or ("none" in g and not w)
            extra += len(w - g)
            missed += 0 if ok else 1
        right += ok
    n = len(posts)
    print(f"{name:34} right {right}/{n} ({right / n:.0%})  agents woken {woke} ({woke / n:.2f}/post)  "
          f"unneeded wakes {extra}  missed {missed}")
    return right / n


# ---- baselines ----
today = {p["id"]: {h for h in p["participants"] if h in WAKES} for p in posts}
last = {p["id"]: ({a} if (a := last_agent(p)) and a in WAKES else set()) for p in posts}
print(f"{len(posts)} posts (no @mention, not a DM); gold: {sum(GOLD[p['id']] == {'none'} for p in posts)} for nobody\n")
score("today: everyone in the conversation", today)
score("last agent to post", last)

def hinted(p, h: str) -> str:
    """The label's description with the facts a literal reader needs: who posted last, who's in the conversation."""
    facts = []
    if p["context"] and p["context"][-1]["author"] == h:
        facts.append("wrote the previous post, which the new post replies to")
    elif h in p["participants"]:
        facts.append("has posted in this conversation")
    return (f"@{h}" + (f" ({'; '.join(facts)})" if facts else "") + ": " + describe(h))[:300]


def run_model(model, name, label_fn, allow_nobody, only_when_unclear=False):
    picks, times = {}, []
    for p in posts:
        if only_when_unclear and (la := last_agent(p)) and p["context"] and p["context"][-1]["author"] == la and la in WAKES:
            picks[p["id"]] = {la}          # replying straight after an agent's post: that agent
            continue
        cands = candidates(p)
        labels = {h: label_fn(p, h) for h in cands}
        if allow_nobody or not labels:
            labels[NOBODY[0]] = NOBODY[1]
        if len(labels) == 1:
            choice = next(iter(labels))
        else:
            t = time.perf_counter()
            out = model.classify_text(state(p), {"route": {"labels": labels, "prompt": "Which agent should answer the new post?"}})
            times.append((time.perf_counter() - t) * 1000)
            choice = out["route"]
            choice = choice[0] if isinstance(choice, list) else choice
            choice = choice.get("label") if isinstance(choice, dict) else choice
        picks[p["id"]] = set() if choice in (None, NOBODY[0]) else {choice}
    score(name, picks)
    if times:
        print(f"{'':34} {statistics.median(times):.0f} ms median over {len(times)} model calls")
    return picks


import re
MENTION = re.compile(r"(?<![\w@/.`])@([a-z0-9][a-z0-9_-]*)")


def rules_v2(p) -> set:
    """1. Continuing your own post that @mentioned agents: those agents. 2. Otherwise the last agent
    to post in the conversation (not the Mac's automatic status). 3. Nobody known: empty (the caller decides)."""
    ctx = p["context"]
    if ctx and ctx[-1]["author"] not in agents:          # the post before is by a person (you, continuing)
        named = {h for h in MENTION.findall(ctx[-1]["body"]) if h in WAKES}
        if named:
            return named
    a = last_agent(p)
    return {a} if a and a in WAKES else set()


v2 = {p["id"]: rules_v2(p) for p in posts}
score("rules v2: continuation, reply-to", v2)

if "--variants" in sys.argv:
    from gliner2 import AutoExtractor
    model = AutoExtractor.from_pretrained("fastino/GLiNER2.5-Decide")
    picks = {}
    for p in posts:
        r = rules_v2(p)
        if r:
            picks[p["id"]] = r
            continue
        cands = sorted(channel_agents.get(p["channel"], set()) & WAKES)
        out = model.classify_text(state(p), {"route": {"labels": {h: describe(h) for h in cands}}})
        c = out["route"]; c = c[0] if isinstance(c, list) else c
        picks[p["id"]] = {c.get("label") if isinstance(c, dict) else c}
    score("rules v2 + GLiNER when nobody known", picks)
    run_model(model, "GLiNER + hints (always an agent)", hinted, allow_nobody=False)
    run_model(model, "GLiNER + hints (may pick nobody)", hinted, allow_nobody=True)
    run_model(model, "hybrid: last agent, else GLiNER", hinted, allow_nobody=False, only_when_unclear=True)
    run_model(model, "hybrid, may pick nobody", hinted, allow_nobody=True, only_when_unclear=True)

# ---- GLiNER2.5-Decide ----
if "--model" in sys.argv:
    from gliner2 import AutoExtractor
    model = AutoExtractor.from_pretrained("fastino/GLiNER2.5-Decide")
    for allow_nobody in (True, False):
        picks, times = {}, []
        for p in posts:
            cands = candidates(p)
            labels = {h: describe(h) for h in cands}
            if allow_nobody or not labels:
                labels[NOBODY[0]] = NOBODY[1]
            if len(labels) == 1:
                choice = next(iter(labels))
            else:
                t = time.perf_counter()
                out = model.classify_text(state(p), {"route": {
                    "labels": labels, "prompt": "Which agent should answer the new post?"}})
                times.append((time.perf_counter() - t) * 1000)
                choice = out["route"]
                choice = choice[0] if isinstance(choice, list) else choice
                choice = choice.get("label") if isinstance(choice, dict) else choice
            picks[p["id"]] = set() if choice in (None, NOBODY[0]) else {choice}
        name = "GLiNER2.5-Decide" + (" (may pick nobody)" if allow_nobody else " (always an agent)")
        score(name, picks)
        if times:
            print(f"{'':34} {statistics.median(times):.0f} ms median, {max(times):.0f} ms max per post")
        (HERE / f"picks-{'nobody' if allow_nobody else 'forced'}.json").write_text(
            json.dumps({p["id"]: sorted(picks[p["id"]]) for p in posts}))
