"""This machine's usage, for the board's telemetry (server/usage.py).

Claude Code writes each model call to the session's transcript (~/.claude/projects/<folder>/
<session>.jsonl, and a subagent's under <session>/subagents/) with the tokens it used. The
agent reads them all when it starts (the last 35 days: about 8 s for 1 GB) and then only
what's new, and reports per session, quarter hour and model: tokens, model calls, and time
spent working (the gaps between a session's entries, up to 5 minutes each).

Nothing counts twice: a message is written once per content block with the same usage, so
it counts once; and a forked session's transcript starts with a copy of its parent's history,
so entries older than the file itself are skipped.
"""

from __future__ import annotations

import json
import re
import time
from datetime import datetime
from pathlib import Path

PROJECTS = Path("~/.claude/projects").expanduser()
DAYS = 35
IDLE = 300          # a longer gap between a session's entries isn't working time
QUARTER = 900       # the board draws today in quarter hours (it replaces a bucket it's sent again)
TIMESTAMP = re.compile(rb'"timestamp":\s*"([^"]+)"')
CWD = re.compile(rb'"cwd":\s*"([^"]*)"')
FIELDS = (("input", "input_tokens"), ("output", "output_tokens"), ("cache_read", "cache_read_input_tokens"),
          ("cache_write", "cache_creation_input_tokens"))


def _when(stamp: bytes | str) -> float | None:
    try:
        return datetime.fromisoformat(stamp.decode() if isinstance(stamp, bytes) else stamp).timestamp()
    except ValueError:
        return None


class Scanner:
    def __init__(self, projects: Path = PROJECTS, days: int = DAYS):
        self.projects, self.days = projects, days
        self.files: dict[Path, dict] = {}
        self.buckets: dict[tuple[str, float, str], dict] = {}
        self.dirty: set[tuple[str, float, str]] = set()

    def transcripts(self) -> list[Path]:
        found = list(self.projects.glob("*/*.jsonl")) + list(self.projects.glob("*/*/subagents/*.jsonl"))
        cut = time.time() - self.days * 86400
        out = []
        for p in found:
            try:
                if p.stat().st_mtime >= cut:
                    out.append(p)
            except OSError:
                pass
        return out

    def scan(self) -> list[dict]:
        """Read what's new in every transcript; returns the buckets that changed, as report rows."""
        for p in self.transcripts():
            try:
                st = p.stat()
            except OSError:
                continue
            f = self.files.get(p)
            if f is None or st.st_size < f["offset"]:        # new, or rewritten
                session = p.parent.parent.name if p.parent.name == "subagents" else p.stem
                f = self.files[p] = {"offset": 0, "session": session, "cwd": None, "model": "?", "last_id": None,
                                     "last_t": None, "born": getattr(st, "st_birthtime", st.st_ctime) - 60}
            if st.st_size > f["offset"]:
                self._read(p, f, st.st_size)
        rows = [self.row(k) for k in sorted(self.dirty)]
        self.dirty.clear()
        return rows

    def _bucket(self, f: dict, t: float, model: str) -> dict:
        key = (f["session"], t - t % QUARTER, model)
        self.dirty.add(key)
        b = self.buckets.get(key)
        if b is None:
            b = self.buckets[key] = {"cwd": f["cwd"], "input": 0, "output": 0, "cache_read": 0, "cache_write": 0,
                                     "turns": 0, "active_seconds": 0.0}
        b["cwd"] = b["cwd"] or f["cwd"]
        return b

    def _read(self, p: Path, f: dict, size: int) -> None:
        try:
            with open(p, "rb") as fh:
                fh.seek(f["offset"])
                data = fh.read(size - f["offset"])
        except OSError:
            return
        end = data.rfind(b"\n") + 1               # a line still being written waits for the next scan
        f["offset"] += end
        for line in data[:end].split(b"\n"):
            stamp = TIMESTAMP.search(line)
            t = _when(stamp.group(1)) if stamp else None
            if t is None or t < f["born"]:
                continue                          # no time, or a fork's copy of its parent's history
            if f["cwd"] is None and (cwd := CWD.search(line)):
                f["cwd"] = cwd.group(1).decode(errors="replace")
            if f["last_t"] is not None and 0 < t - f["last_t"] <= IDLE:
                self._bucket(f, t, f["model"])["active_seconds"] += t - f["last_t"]
            f["last_t"] = max(t, f["last_t"] or 0)
            if b'"usage"' not in line or b'"assistant"' not in line:
                continue
            try:
                d = json.loads(line)
            except ValueError:
                continue
            m = d.get("message") or {}
            u = m.get("usage")
            if d.get("type") != "assistant" or not isinstance(u, dict) or m.get("model") in (None, "<synthetic>"):
                continue
            if m.get("id") and m.get("id") == f["last_id"]:
                continue                          # the same message's next content block
            f["last_id"], f["model"] = m.get("id"), m["model"]
            b = self._bucket(f, t, m["model"])
            for ours, theirs in FIELDS:
                b[ours] += int(u.get(theirs) or 0)
            b["turns"] += 1

    def row(self, key: tuple[str, float, str]) -> dict:
        session, hour, model = key
        return {"session_id": session, "hour": hour, "model": model, "tool": "claude", **self.buckets[key]}
