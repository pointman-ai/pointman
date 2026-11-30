"""Agents' runs as traces (MB-669): pointman-trace's runs.py, trace.py and history.py (Trace 0.2.1, an extension until
now), reading a run's events as core keeps them (run_events, typed/traces.py) in place of one machine's run logs.

A run is one or more turns, each a wake: from the run's start (or its last turn's end) to its own TURN_END. A turn's
spans, timed in epoch ms:

  run    the turn itself, under its agent
  llm    a model call (its events share a `request`), under the turn, or under a sub-agent's task
  tool   a tool call, from its TOOL_CALL to its TOOL_RESULT; `task` for a sub-agent (Task, Agent), whose own calls
         nest under it (their events' parent_call)

A model call starts when its context hands back to the model (the turn's start, or the last of its tool results),
and runs until its next message. Its tokens are its events' (the same on each: in is new input and what it wrote to
the cache, cached what it read back). A turn's cost is its TURN_END's, which its node worked out from the session's
running total.

**Which channel a call is for:** the one the turn is working in when it starts. A turn starts in the channel that
woke its run; a board call that names another channel (run_events.channel_id) moves it there, with the model call that
made it. A create_post that names none (a reply with `in_thread`) moves it to the channel its result says the post is
in (its tool_result's channel_id). A later wake starts in none, and its first calls wait for the first channel it
names. So a run that works in several channels shows each channel's part in that channel's trace.

What differs from the extension: who a run is, its channel and when it began and ended come from agent_runs, and its
agents' spawners from members.spawned_by, not from its log's meta and prompt. Its text was masked by its node, so it
isn't masked again here. A waterfall goes whole every time (GetTrace): no patches."""

from __future__ import annotations

import json
import os
import re
from collections import Counter

CUT = 300            # characters of a span's input or output (waterfall.proto's limit)
DETAIL = 80          # characters of a span's detail
SCAN = 4000          # characters of a long text cleaned: what's past them can't show
POST = re.compile(r"^\[\d+\] (.+?)(?: ›|:)", re.M)
# a post's own line in create_post's result: `channel: “Types” (ch_500)`, or the id alone, indented by two spaces when
# the result says more than the post. Its words are indented by four or more (Trace 0.5.0's)
POSTED = re.compile(r"^(?:  )?channel: (?:.* \()?ch_(\d+)\)?$", re.M)
TASKS = ("Task", "Agent")
SERVICES = {"Bash": "shell", "Read": "files", "Edit": "files", "Write": "files", "Glob": "files", "Grep": "files",
            "NotebookEdit": "files", "WebFetch": "web", "WebSearch": "web", "TodoWrite": "notes",
            "ToolSearch": "tools", "Skill": "skills", "Task": "agents", "Agent": "agents"}
ASSISTANT = ("text", "thinking", "tool_call")

KINDS = ("agent", "run", "llm", "tool", "task")
STATES = ("running", "ok", "error")
DEPTH = {"agent": 0, "run": 1, "task": 2, "llm": 3, "tool": 3}
FOLD_AT = 3000               # spans before a trace's oldest finished runs are folded
KEEP = 2000                  # spans left after folding
MAX_BYTES = 800_000          # of a trace's spans, as JSON
TEXT_FIELDS = ("detail", "agent", "model", "service")
AMOUNTS = ("start_ms", "end_ms", "cost_usd", "tokens_in", "tokens_out", "tokens_cached")


def clean(text, n: int = CUT) -> str | None:
    """Text for a span: terminal colours out, on one line, at most n characters."""
    if text is None:
        return None
    if not isinstance(text, str):
        text = json.dumps(text, ensure_ascii=False)
    if len(text) > SCAN:                  # only what can show is looked at, cut where no value is split
        cut = max(text.rfind(" ", 0, SCAN), text.rfind("\n", 0, SCAN))
        text = text[:cut if cut > 0 else SCAN]
    text = re.sub(r"\x1b\[[0-9;]*[A-Za-z]", "", text)
    text = " ".join(text.split())
    return text if len(text) <= n else text[: n - 1] + "…"


def board_tool(name: str) -> bool:
    return name.startswith(("mcp__pointman__", "mcp__message-board"))


def service(name: str) -> str:
    if board_tool(name):
        return "Pointman"
    if name.startswith("mcp__"):
        return name.split("__")[1]
    return SERVICES.get(name, name)


def friendly(name: str, inp) -> tuple[str, str]:
    """A tool call's row name and its dim detail."""
    inp = inp if isinstance(inp, dict) else {}
    if name.startswith("mcp__"):
        what = inp.get("channel") or inp.get("in_thread") or inp.get("post") or inp.get("ref") or inp.get("query") or ""
        return name.split("__")[-1], str(what)
    if name == "Bash":
        return "Bash", inp.get("description") or inp.get("command") or ""
    if name in ("Read", "Edit", "Write"):
        return name, os.path.basename(str(inp.get("file_path", "")))
    if name in TASKS:
        return inp.get("description") or "Sub-agent", inp.get("subagent_type") or ""
    return name, next((v for v in inp.values() if isinstance(v, str)), "")


def tool_input(text: str | None):
    """A tool call's input, from its event's text (its JSON): {} when it isn't one (cut at 16 KB, or withheld)."""
    try:
        got = json.loads(text) if text else {}
    except ValueError:
        return {}
    return got if isinstance(got, dict) else {}


def channel_named(tool: str | None, text: str | None) -> int | None:
    """The channel a board call's input names (`channel`): 23172, "23172" or "ch_23172". An @handle (a DM) isn't
    read here: it names no id until the call opens it."""
    if not tool or not board_tool(tool):
        return None
    v = tool_input(text).get("channel")
    if isinstance(v, bool):
        return None
    if isinstance(v, int) and v > 0:
        return v
    if isinstance(v, str):
        v = v.removeprefix("ch_")
        if v.isdigit() and int(v) > 0:
            return int(v)
    return None


def channel_posted(tool: str | None, text: str | None) -> int | None:
    """The channel a create_post's result says its post is in."""
    m = POSTED.search(text) if tool and board_tool(tool) and tool.endswith("create_post") and text else None
    return int(m.group(1)) or None if m else None


class Turn:
    """One wake of a run: its run span, and its model and tool calls in the order they began (parents first)."""

    def __init__(self, run: Run, k: int, start: int):
        self.run, self.k = run, k
        self.id = f"r:{run.rid}" if k == 0 else f"r:{run.rid}.{k}"
        self.start = start
        self.last = start                     # the latest event seen
        self.end: int | None = None           # its TURN_END, or its run's end
        self.error = False
        self.paid: float | None = None        # its TURN_END's cost
        self.first: int | None = None         # the channel it started in, and the one it's in at its end
        self.final: int | None = None
        self.untagged: list[dict] = []        # calls made before it named a channel
        self.detail = ""
        self.prompt: str | None = None
        self.spans: list[dict] = []
        self.texts: dict[str, list] = {}      # span id → [input, output], cleaned
        self.models: Counter = Counter()

    @property
    def handle(self) -> str:
        return self.run.handle or f"run-{self.run.rid}"

    @property
    def running(self) -> bool:
        return self.end is None

    @property
    def channels(self) -> set[int]:
        return {s["_channel"] for s in self.spans if s.get("_channel")} | ({self.first} if self.first else set())

    @property
    def now(self) -> int | None:
        """The channel it's working in now, or was at its end."""
        return self.run.cur if self.end is None else self.final

    def mine(self, channel: int | None) -> list[dict]:
        return self.spans if channel is None else [s for s in self.spans if s.get("_channel") == channel]

    def running_for(self, channel: int | None) -> bool:
        return self.end is None and (channel is None or self.now == channel)

    def last_for(self, channel: int | None) -> int:
        if channel is None or self.now == channel:
            return self.end or self.last
        return max((s["end_ms"] or s["start_ms"] for s in self.mine(channel)), default=self.start)

    @property
    def cost(self) -> float | None:
        return self.paid

    def span(self, channel: int | None = None) -> dict:
        """Its run span; for a channel, only its part there: from its first call in it to its last, and its cost
        shared out by model calls."""
        own = self.mine(channel)
        start = self.start if channel is None or self.first == channel else min(
            (s["start_ms"] for s in own), default=self.start)
        if self.running_for(channel):
            end = None
        elif channel is None or self.now == channel:
            end = self.end
        else:
            end = self.last_for(channel)
        cost = self.cost
        if cost is not None and channel is not None:
            calls = sum(s["kind"] == "llm" for s in self.spans)
            cost = cost * sum(s["kind"] == "llm" for s in own) / calls if calls else cost
        models = Counter(s.get("model") for s in own if s["kind"] == "llm" and s.get("model")) or self.models
        return {"id": self.id, "parent": f"a:{self.handle}", "kind": "run",
                "name": f"Run {self.run.rid}" + (f" · wake {self.k + 1}" if self.k else ""),
                "detail": self.detail, "model": models.most_common(1)[0][0] if models else None,
                "start_ms": start, "end_ms": end, "cost_usd": round(cost, 4) if cost is not None else None,
                "state": "running" if end is None else "error" if self.error and self.now == channel else "ok"}


class Run:
    """One run, read from its events in seq order (`take`), then `close`d: still going, or ended at its finish.

    `handle`: its agent's; `channel`: the channel that woke it; `started`, `ended`: epoch ms, `ended` None while it
    runs. `texts`: keep calls' input and output (for someone who may read its words), not only their shape."""

    def __init__(self, rid: int, handle: str | None, channel: int | None, started: int | None,
                 ended: int | None = None, texts: bool = True):
        self.rid, self.handle, self.channel = rid, handle, channel
        self.started, self.finished = started, ended
        self.texts = texts
        self.turns: list[Turn] = []
        self.open: Turn | None = None
        self.ctx: dict = {}                  # None, or a task's call id → its model calls' state
        self.uses: dict[str, tuple] = {}     # an open call's id → (turn, span, context)
        self.n = 0                           # model calls so far, for their ids
        self.cur: int | None = None          # the channel its open turn is working in
        self.named = 0                       # how many calls have named a channel
        self.posts: dict[str, tuple] = {}    # create_post calls that named none: (their model call, `named` then)
        self.ended = False

    # ------------------------------------------------------------------ reading

    def take(self, rows) -> Run:
        for r in rows:
            self.event(r)
        return self

    def close(self) -> Run:
        """No more events for now: a run just begun has its first model call running; one that's over is cut off
        where it stopped."""
        if self.finished is None:
            if not self.turns and self.started is not None:
                self._turn(self.started)
        elif not self.ended:
            self._finish(self.finished)
        return self

    def event(self, r) -> None:
        kind, t = r["kind"], int(r["at"] * 1000)
        if kind in ASSISTANT:
            self._assistant(r, t)
        elif kind == "tool_result":
            self._result_of(r, t)
        elif kind == "prompt":
            self._prompt(r, t)
        elif kind == "turn_end":
            self._end(r)

    def _turn(self, t: int) -> Turn:
        if self.open is not None:
            return self.open
        k = len(self.turns)
        start = self.started if k == 0 and self.started is not None and self.started <= t else t
        turn = Turn(self, k, start)
        self.cur = None
        if k == 0:
            self.cur = turn.first = self.channel
        self.turns.append(turn)
        self.open = turn
        self.ctx = {c: cx for c, cx in self.ctx.items() if cx["open"]}    # a background task's calls go on
        self.ctx[None] = {"llm": None, "req": None, "gen": 0, "since": start, "last": start, "open": set()}
        self.ctx[None]["llm"] = self._llm(turn, None, start)
        return turn

    def _cx(self, turn: Turn, c) -> dict:
        cx = self.ctx.get(c)
        if cx is None:
            since = turn.last if c is None else (self.uses[c][1]["start_ms"] if c in self.uses else turn.last)
            cx = self.ctx[c] = {"llm": None, "req": None, "gen": 0, "since": since, "last": since, "open": set()}
        return cx

    def _llm(self, turn: Turn, c, start: int) -> dict:
        self.n += 1
        span = {"id": f"l:{self.rid}.{self.n}", "parent": turn.id if c is None else f"t:{c}", "kind": "llm",
                "name": "Model call", "detail": "", "model": None, "start_ms": start, "end_ms": None,
                "tokens_in": 0, "tokens_out": 0, "tokens_cached": 0, "state": "running"}
        self._tag(turn, span)
        turn.texts[span["id"]] = [None, None]
        return span

    def _tag(self, turn: Turn, span: dict) -> None:
        span["_turn"], span["_channel"] = turn, self.cur
        turn.spans.append(span)
        if self.cur is None:
            turn.untagged.append(span)

    def _move(self, turn: Turn, channel: int, llm: dict | None) -> None:
        """It's working in another channel now: so is the model call that named it, and what waited for one."""
        self.cur = channel
        if turn.first is None:
            turn.first = channel
        for s in turn.untagged:
            s["_channel"] = channel
        turn.untagged.clear()
        if llm is not None:
            llm["_channel"] = channel

    def _close(self, cx: dict, state: str = "ok") -> None:
        llm = cx.get("llm")
        if llm is not None and llm["end_ms"] is None:
            llm["end_ms"] = max(llm["start_ms"], cx["last"]) if cx["req"] is not None else llm["start_ms"]
            llm["state"] = state
        cx["llm"], cx["req"] = None, None

    def _prompt(self, r, t: int) -> None:
        """What the run was given: its first turn's prompt (the posts that woke it), or words mid-run, after which
        the model's next call starts."""
        first = self.open is None and not self.turns
        turn = self._turn(t)
        turn.last = max(turn.last, t)
        if first and r["text"]:
            body = r["text"].split("\n\n", 1)[-1]
            turn.prompt = clean(body)
            m = POST.search(r["text"])
            turn.detail = clean(m.group(1), DETAIL) if m else ""
        cx = self._cx(turn, r["parent_call"])
        cx["since"] = cx["last"] = t
        cx["gen"] += 1

    def _assistant(self, r, t: int) -> None:
        turn = self._turn(t)
        turn.last = max(turn.last, t)
        c = r["parent_call"]
        cx = self._cx(turn, c)
        # its model call: the harness's request id; without one (an older node), the context's turn to speak
        key = r["request"] or f"~{cx['gen']}"
        if cx["llm"] is not None and cx["req"] is not None and cx["req"] != key:
            self._close(cx)
        if cx["llm"] is None:
            cx["llm"] = self._llm(turn, c, cx["since"])
        llm = cx["llm"]
        if cx["req"] != key:
            cx["req"] = key
            if r["model"]:
                llm["model"] = r["model"]
                llm["_turn"].models[r["model"]] += 1
        cx["last"] = max(cx["last"], t)
        if any(r[k] is not None for k in ("tokens_in", "tokens_out", "tokens_cached")):
            llm["tokens_in"] = int(r["tokens_in"] or 0)
            llm["tokens_out"] = int(r["tokens_out"] or 0)
            llm["tokens_cached"] = int(r["tokens_cached"] or 0)
        if r["kind"] == "tool_call" and r["call"]:
            n = r["channel_id"]
            if n is not None and c is None:
                self.named += 1
                if n != self.cur:
                    self._move(llm["_turn"], n, llm)
            elif c is None and str(r["tool"]).endswith("create_post"):
                self.posts[r["call"]] = (llm, self.named)
            inp = tool_input(r["text"])
            self._tool(llm["_turn"], c, cx, r, inp, t)
            name = friendly(str(r["tool"] or "?"), inp)[0]
            tools = [x for x in llm["detail"].split(", ") if x]
            if name not in tools:
                llm["detail"] = clean(", ".join([*tools, name]), DETAIL)
        elif r["kind"] == "text" and r["text"] and self.texts:
            texts = llm["_turn"].texts[llm["id"]]
            texts[1] = clean(" ".join(filter(None, [texts[1], r["text"]])))

    def _tool(self, turn: Turn, c, cx: dict, r, inp: dict, t: int) -> None:
        raw = str(r["tool"] or "?")
        name, detail = friendly(raw, inp)
        span = {"id": f"t:{r['call']}", "parent": turn.id if c is None else f"t:{c}",
                "kind": "task" if raw in TASKS else "tool", "name": clean(name, DETAIL) or "?",
                "detail": clean(detail, DETAIL) or "", "service": service(raw), "start_ms": t, "end_ms": None,
                "state": "running"}
        self._tag(turn, span)
        turn.texts[span["id"]] = [clean(r["text"]) if self.texts else None, None]
        self.uses[r["call"]] = (turn, span, c)
        cx["open"].add(r["call"])

    def _result_of(self, r, t: int) -> None:
        turn = self._turn(t)
        turn.last = max(turn.last, t)
        found = self.uses.pop(str(r["call"]), None)
        if found is None:
            return
        owner, span, c = found
        span["end_ms"] = t
        span["state"] = "error" if r["error"] else "ok"
        if self.texts:
            owner.texts[span["id"]][1] = clean(r["text"])
        llm, named = self.posts.pop(str(r["call"]), (None, 0))
        n = r["channel_id"] if llm is not None and owner is turn and not r["error"] else None
        if n is not None:
            if n != self.cur and named == self.named:     # (a call since that named a channel moved it on)
                self._move(turn, n, llm)
            span["_channel"] = n
        if span["kind"] == "task":        # its sub-agent is done
            sub = self.ctx.pop(span["id"][2:], None)
            if sub is not None:
                self._close(sub)
        cx = self.ctx.get(c)
        if cx is None:
            return
        self._close(cx)
        cx["gen"] += 1
        cx["open"].discard(span["id"][2:])
        if not cx["open"]:                # the model always answers its tool results: its next call starts now
            cx["since"] = cx["last"] = t
            cx["llm"] = self._llm(turn, c, t)

    def _end(self, r) -> None:
        turn = self.open
        if turn is None:
            return
        for cx in self.ctx.values():
            self._close(cx)
        self.ctx = {c: cx for c, cx in self.ctx.items() if cx["open"]}
        if r["cost_usd"] is not None:
            turn.paid = float(r["cost_usd"])
        turn.error = bool(r["error"])
        took = r["ms"]
        turn.end = max(turn.last, turn.start + int(took)) if took is not None else turn.last
        turn.final = self.cur
        self.open = None

    # ------------------------------------------------------------------ kept (typed/traces.py's run_turns)

    TURN_FIELDS = ("start", "last", "end", "error", "paid", "first", "final", "detail", "prompt")

    def dump(self) -> dict:
        """A finished run's turns as JSON, for load(): what a waterfall reads of them."""
        return {"rid": self.rid, "handle": self.handle, "texts": self.texts,
                "turns": [{"k": t.k, **{f: getattr(t, f) for f in self.TURN_FIELDS}, "models": dict(t.models),
                           "texts": t.texts, "spans": [{k: v for k, v in s.items() if k != "_turn"} for s in t.spans]}
                          for t in self.turns]}

    @classmethod
    def load(cls, d: dict) -> Run:
        """A finished run from dump()'s JSON, as it was read."""
        run = cls(d["rid"], d["handle"], None, None, 0, texts=d["texts"])
        run.ended = True
        for x in d["turns"]:
            t = Turn(run, x["k"], x["start"])
            for f in cls.TURN_FIELDS:
                setattr(t, f, x[f])
            t.models, t.texts = Counter(x["models"]), x["texts"]
            for s in x["spans"]:
                s["_turn"] = t
                t.spans.append(s)
            run.turns.append(t)
        return run

    def _finish(self, end: int) -> None:
        """It has stopped: what's still open was cut off."""
        self.ended = True
        if self.open is not None:
            self.open.end = max(self.open.last, min(end, self.open.last + 60_000))
            self.open.error = True
            self.open.final = self.cur
        for cx in self.ctx.values():
            self._close(cx, "error")
        for owner, span, _ in self.uses.values():
            span["end_ms"] = max(span["start_ms"], owner.end or owner.last)
            span["state"] = "ok" if owner.end is not None and not owner.error else "error"
        self.uses.clear()
        self.posts.clear()
        self.ctx = {}
        self.open = None


# ---------------------------------------------------------------- the waterfall (trace.py)


def amount(v) -> bool:
    return isinstance(v, (int, float)) and not isinstance(v, bool) and v >= 0


def size(v) -> int:
    return len(json.dumps(v, ensure_ascii=False, separators=(",", ":")).encode())


def tally(turns, channel: int | None) -> dict:
    """A waterfall's totals but its time, for these turns' work in a channel (all of it, for None): the traces list's
    rows add up the same."""
    llm = tools = errors = tokens = cached = 0
    cost = 0.0
    for t in turns:
        for s in t.mine(channel):
            if s["kind"] == "llm":
                llm += 1
                tokens += s["tokens_in"] + s["tokens_out"]
                cached += s["tokens_cached"]
            else:
                tools += 1
                errors += s["state"] == "error"
        cost += t.span(channel)["cost_usd"] or 0.0
    return {"cost_usd": cost, "tokens": tokens, "tokens_cached": cached, "llm_calls": llm, "tool_calls": tools,
            "errors": errors}


class Waterfall:
    """A waterfall: a channel's turns (every turn's, for None), its agents above them. `compact` keeps only the agents
    and their runs (the Live pane's). `spawner`: an agent's handle → the one that spawned it."""

    def __init__(self, title: str, turns, *, channel: int | None = None, compact: bool = False,
                 spawner: dict[str, str] | None = None):
        self.title, self.channel, self.compact = title, channel, compact
        self.turns: dict[str, Turn] = {t.id: t for t in turns}
        self.spawner = spawner or {}
        self.started = self.first
        self.folded: set[str] = set()          # turns given without their calls

    @property
    def running(self) -> bool:
        return any(t.running_for(self.channel) for t in self.turns.values())

    @property
    def last(self) -> int:
        return max((t.last_for(self.channel) for t in self.turns.values()), default=0)

    @property
    def first(self) -> int:
        return min((t.span(self.channel)["start_ms"] for t in self.turns.values()), default=0)

    def _spans(self, texts: bool) -> list[dict]:
        """Every span now, epoch ms: agents, then each turn and its calls; with their input and output when `texts`
        and their run keeps them."""
        runs = sorted(((t, t.span(self.channel)) for t in self.turns.values()), key=lambda x: (x[1]["start_ms"], x[0].id))
        agents: dict[str, list[dict]] = {}
        withheld: set[str] = set()      # agents whose runs' words are kept from this reader (the same for all theirs)
        for t, run in runs:
            agents.setdefault(t.handle, []).append(run)
            if not t.run.texts:
                withheld.add(t.handle)
        out = []
        for handle, rs in agents.items():
            models = Counter(r["model"] for r in rs if r.get("model"))
            costs = [r["cost_usd"] for r in rs if r["cost_usd"] is not None]
            running = any(r["end_ms"] is None for r in rs)
            boss = self.spawner.get(handle)
            out.append({"id": f"a:{handle}", "parent": f"a:{boss}" if boss in agents and boss != handle else None,
                        "kind": "agent", "name": f"@{handle}", "agent": handle,
                        "model": models.most_common(1)[0][0] if models else None,
                        "start_ms": min(r["start_ms"] for r in rs),
                        "end_ms": None if running else max(r["end_ms"] for r in rs),
                        "cost_usd": round(sum(costs), 4) if costs else None,
                        "state": "running" if running else "ok", **({"withheld": True} if handle in withheld else {})})
        for t, run in runs:
            run["agent"] = t.handle
            if not t.run.texts:
                run["withheld"] = True
            if texts and t.run.texts and t.prompt:
                run["input"] = t.prompt
            out.append(run)
            if self.compact or t.id in self.folded:
                continue
            calls = t.mine(self.channel)
            mine = {t.id, *(s["id"] for s in calls)}
            for s in calls:
                sid = s["id"]
                s = {k: v for k, v in s.items() if not k.startswith("_")}
                s["agent"] = t.handle
                if s["parent"] not in mine:       # a background sub-agent's call, its task in an earlier turn
                    s["parent"] = t.id
                if texts and t.run.texts:
                    s["input"], s["output"] = (t.texts.get(sid) or [None, None])
                elif not t.run.texts:
                    s["withheld"] = True
                out.append(s)
        return out

    def totals(self) -> dict:
        got = tally(self.turns.values(), self.channel)
        return {"ms": max(0, self.last - self.first), **got, "cost_usd": round(got["cost_usd"], 2)}

    def _rel(self, s: dict) -> dict:
        """A span as the view has it: its times from `started`, the rest made to check (nothing below 0, text that's
        text), and nothing that's null but end_ms."""
        out = {}
        for k, v in s.items():
            if k in ("start_ms", "end_ms") and v is not None:
                v = max(0, int(v) - self.started)
            elif k in AMOUNTS and v is not None:
                v = v if amount(v) else 0
            elif k in TEXT_FIELDS and v is not None and not isinstance(v, str):
                v = str(v)
            if v is not None or k in ("end_ms", "parent"):
                out[k] = v
        if out.get("kind") not in KINDS:
            out["kind"] = "tool"
        if out.get("state") not in STATES:
            out["state"] = "ok"
        if not isinstance(out.get("name"), str) or not out["name"]:
            out["name"] = "?"
        return out

    def view(self, texts: bool = False) -> dict:
        """All of it: {title, state, started (epoch ms), totals, compact, channel, spans}, its oldest finished runs
        folded until it fits. Spans' input and output with `texts`, for runs that keep them."""
        self.folded.clear()
        self.started = self.first
        spans = self._spans(texts)
        if len(spans) > FOLD_AT or sum(size(s) for s in spans) > MAX_BYTES:
            spans = self._fold(spans, texts)
        sent = [self._rel(s) for s in order(spans, set())]
        seen: set[str] = set()
        for s in sent:
            if s.get("parent") is not None and s["parent"] not in seen:
                s["parent"] = None
            seen.add(s["id"])
        return {"title": self.title, "state": "live" if self.running else "done", "started": self.started,
                "totals": self.totals(), "compact": self.compact, "channel": self.channel, "spans": sent}

    def _fold(self, spans: list[dict], texts: bool) -> list[dict]:
        finished = sorted((t for t in self.turns.values() if not t.running_for(self.channel)),
                          key=lambda t: t.last_for(self.channel))
        count, used = len(spans), sum(size(s) for s in spans)
        for t in finished:
            if count <= KEEP and used <= MAX_BYTES * 0.8:
                break
            self.folded.add(t.id)
            count -= len(t.mine(self.channel))
            used -= (250 + (600 if texts else 0)) * len(t.mine(self.channel))
        spans = self._spans(texts)
        for s in spans:
            if s["kind"] == "run" and s["id"] in self.folded:
                n = len(self.turns[s["id"]].mine(self.channel))
                s["detail"] = f"{n} calls folded" + (f" · {s['detail']}" if s.get("detail") else "")
        return spans


def order(spans: list[dict], placed: set[str]) -> list[dict]:
    """By start (a parent first when they start together), each after its parent: one whose parent isn't there
    waits for it, and goes under nothing if it never comes."""
    out: list[dict] = []
    placed = set(placed)
    waiting: dict[str, list[dict]] = {}

    def place(s: dict) -> None:
        stack = [s]
        while stack:
            x = stack.pop()
            out.append(x)
            placed.add(x["id"])
            stack.extend(reversed(waiting.pop(x["id"], [])))

    for s in sorted(spans, key=lambda s: (s["start_ms"], DEPTH.get(s["kind"], 3))):
        p = s.get("parent")
        if p is None or p in placed:
            place(s)
        else:
            waiting.setdefault(p, []).append(s)
    for ws in list(waiting.values()):
        for s in ws:
            if s["id"] not in placed:
                s["parent"] = None
                place(s)
    return out


# ---------------------------------------------------------------- the traces list (history.py)


def summarize(run: Run) -> dict:
    """A run's summary: for each channel it worked in, when, and the waterfall's totals there."""
    channels: dict[int, dict] = {}
    for t in run.turns:
        for n in t.channels:
            start = t.span(n)["start_ms"]
            r = channels.get(n)
            if r is None:
                r = channels[n] = {"start": start, "end": 0, "running": False, **tally([], n)}
            r["start"] = min(r["start"], start)
            r["end"] = max(r["end"], t.last_for(n))
            r["running"] = r["running"] or t.running_for(n)
            for k, v in tally([t], n).items():
                r[k] += v
    return channels


def rows(summaries, now_ms: int, days: float) -> list[dict]:
    """The list: a row per channel worked in within `days`, from runs' (handle, machine, summary), oldest run first.
    Running first, newest started first; then by last activity, newest first. Times in epoch ms."""
    merged: dict[int, dict] = {}
    for handle, machine, channels in summaries:
        for n, r in channels.items():
            m = merged.get(n)
            if m is None:
                m = merged[n] = {"channel": n, "start": r["start"], "end": r["end"], "running": False, "agents": {},
                                 "machines": set(), **tally([], n)}
            m["start"] = min(m["start"], r["start"])
            m["end"] = max(m["end"], r["end"])
            m["running"] = m["running"] or r["running"]
            m["agents"][handle] = min(m["agents"].get(handle, r["start"]), r["start"])
            if machine:
                m["machines"].add(machine)
            for k in tally([], n):
                m[k] += r[k]
    cutoff = now_ms - days * 86_400_000
    live = sorted((m for m in merged.values() if m["running"]), key=lambda m: -m["start"])
    done = sorted((m for m in merged.values() if not m["running"] and m["end"] >= cutoff), key=lambda m: -m["end"])
    return [{"channel": m["channel"], "state": "live" if m["running"] else "done", "start": m["start"],
             "end": None if m["running"] else m["end"],
             "agents": sorted(m["agents"], key=lambda h, m=m: (m["agents"][h], h)), "machines": sorted(m["machines"]),
             "totals": {"ms": max(0, m["end"] - m["start"]), "cost_usd": round(m["cost_usd"], 2),
                        **{k: m[k] for k in ("tokens", "tokens_cached", "llm_calls", "tool_calls", "errors")}}}
            for m in live + done]
