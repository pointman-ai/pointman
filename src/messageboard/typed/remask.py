"""Stored traces masked again by the node's masker as it is now (MB-1009): the node masks a run's words before they
leave it (node/src/traces.rs, Masker), and its masker once missed three key shapes (long dashed tokens, tokens of one
case, and names with key in the middle: `apiKeyValue`, `API_KEY_1`). This rewrites what core kept from before:

- **Events:** each run event's text masked again. The UPDATE's triggers do the rest (pg.SCHEMA): the words index and
  the search service (trace_outbox) follow, and the run's kept turns (run_turns) are dropped. Run summaries hold no
  words, so they stay.
- **Logs:** each run's gzipped log read from storage, each line masked as the node's mask_line does, and, where one
  changed, zipped again as a new blob. The new blob is stored and attached first, and only then is the old one dropped
  (unless something else uses it).

`mask` is the node's Masker without the secrets a run was given (core never has them: they were hidden on the node).
Both are checked against the same cases (tests/fixtures/traces/masker.json), so the two can't drift. Text that was
masked before only changes where a new rule finds something, so only text with a 40-character token or the word key
is masked again: everything else is left exactly as it is.

Safe to run twice: a second run finds nothing to change. It never prints the text, only counts, run ids that failed,
and the names whose values the key-in-the-middle rule hid. A dry run unless `--apply`:

    python -m messageboard.typed.remask [--db URL] [--apply] [--jobs N] [--after RUN_ID]
"""

from __future__ import annotations

import argparse
import gzip
import hashlib
import json
import os
import re
import sys
import tempfile
from collections import defaultdict
from concurrent.futures import ProcessPoolExecutor
from functools import partial
from pathlib import Path

from ..env import env
from ..server import db as core_db

SECRET = "«secret»"
MAX_TEXT = 16384           # an event's words at most, as the node sends them
PAGE = 2000                # events read (and written) at a time
SHORTEST_NAMED = 4
NAMES = {"token", "secret", "password", "passwd", "pass", "pwd", "credential", "credentials", "authorization",
         "cookie", "apikey", "privatekey", "accesskey", "secretkey"}
# the names a real key's would have: api_key, SECRET_KEY_2, PRIVATE_KEY (for the list James reads)
REAL = {"api", "secret", "private", "access", "auth", "signing", "master", "client", "service"}

PEM = re.compile(r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----.*?(?:-----END [A-Z0-9 ]*PRIVATE KEY-----|\Z)")
SCHEME = re.compile(r"""(?i)(authorization["']?\s*[:=]\s*["']?)?\b(bearer|basic)(\s+)([A-Za-z0-9._~+/=-]{8,})""")
USERINFO = re.compile(r"(?i)(\b[a-z][a-z0-9+.-]*://)([^/\s@\x22']+)@")
# the node's `([A-Za-z_][A-Za-z0-9_.-]*)(…)(…)`, tried only where a name can start: a match inside a name would match
# from its first letter too, so Rust's leftmost match starts there, and Python's tries at every letter (37 times slower)
NAMED = re.compile(r"""(?<![A-Za-z0-9_.-])[0-9.-]*([A-Za-z_][A-Za-z0-9_.-]*+)(["']?\s*[:=]\s*["']?)([^\s,"'}\])&;]+)""")
PAIR = re.compile(r'"([A-Za-z_][A-Za-z0-9_-]*)"(\s*,\s*")([^"]+)"')
JWT = re.compile(r"\beyJ[A-Za-z0-9_-]{5,}\.[A-Za-z0-9_-]{5,}\.[A-Za-z0-9_-]*")
AWS = re.compile(r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b")
KEYS = re.compile(
    r"\b(?:sk-ant-[A-Za-z0-9_-]{10,}|sk-[A-Za-z0-9_-]{12,}|[rsp]k_(?:live|test)_[A-Za-z0-9]{8,}"
    r"|whsec_[A-Za-z0-9]{8,}|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}"
    r"|xox[abposr]-[A-Za-z0-9-]{10,}|glsa_[A-Za-z0-9_]{16,}|glc_[A-Za-z0-9_+/=-]{16,}|ss_[A-Za-z0-9_-]{16,}"
    r"|lin_api_[A-Za-z0-9]{32,}|hf_[A-Za-z0-9]{30,}|npm_[A-Za-z0-9]{36,}|sk_[a-f0-9]{40,}"
    r"|AIza[0-9A-Za-z_-]{35}|glpat-[A-Za-z0-9_-]{20,})")
OPAQUE = re.compile(r"(?:^|[^A-Za-z0-9])([A-Za-z0-9]{32,})")
LONG = re.compile(r"\b[A-Za-z0-9+_-]{40,}={0,2}")
# where a new rule could find something: masked text without either is masked already
NEW = re.compile(r"[A-Za-z0-9+_-]{40}|[Kk][Ee][Yy]")
NEW_BYTES = re.compile(NEW.pattern.encode())


def _alnum(c: str) -> bool:
    return c.isascii() and c.isalnum()


def secret_name(name: str) -> bool:
    """The node's secret_name: a word of the name is token, secret, password…, or key after another word."""
    words, word, prev_lower = [], "", False
    for c in name:
        if not _alnum(c):
            words.append(word)
            word, prev_lower = "", False
            continue
        if c.isupper() and prev_lower:
            words.append(word)
            word = ""
        prev_lower = c.islower() or c.isdigit()
        word += c.lower()
    words = [w for w in (*words, word) if w]
    return any(w in NAMES for w in words) or (len(words) > 1 and words[-1] == "key")


def camel(part: str) -> list[str]:
    out, start = [], 0
    for i in range(1, len(part)):
        if part[i].isupper() and (part[i - 1].islower() or part[i - 1].isdigit()):
            out.append(part[start:i])
            start = i
    return out + [part[start:]] if start < len(part) else out


def key_words(name: str) -> list[str]:
    return [w.lower() for part in re.split(r"[^A-Za-z0-9]", name) for w in camel(part)]


def secret_field(name: str) -> bool:
    """The node's secret_field: a secret's name, or key after another word anywhere in it."""
    return secret_name(name) or "key" in key_words(name)[1:]


def worth_hiding(value: str) -> bool:
    return (len(value) >= SHORTEST_NAMED and not all(c.isdigit() and c.isascii() or c == "." for c in value)
            and value.lower() not in ("true", "false", "null", "none", "undefined", "bearer", "basic")
            and SECRET not in value)


def _mixed(t: str) -> bool:
    return any("A" <= c <= "Z" for c in t) and any("a" <= c <= "z" for c in t) and any("0" <= c <= "9" for c in t)


def _credential_like(t: str) -> bool:
    return any("0" <= c <= "9" or c in ".~+/=" for c in t) or any("A" <= c <= "Z" for c in t[1:])


def _long(m: re.Match) -> str:
    t = m[0]
    readable = all(not any("0" <= c <= "9" for c in p) or all("0" <= c <= "9" or "a" <= c <= "f" for c in p)
                   for p in re.split(r"[_\-+=]", t))
    return SECRET if not readable and sum("0" <= c <= "9" for c in t) >= 6 else t


def mask(text: str, names: set[str] | None = None) -> str:
    """The node's Masker.mask, rule for rule. `names` collects the names whose values only the key-in-the-middle rule
    hid."""
    def field(m: re.Match, hidden: str) -> str:
        if not (secret_field(m[1]) and worth_hiding(m[3])):
            return m[0]
        if names is not None and not secret_name(m[1]):
            names.add(m[1])
        return hidden

    out = PEM.sub(SECRET, text) if "PRIVATE KEY-----" in text else text
    out = AWS.sub(SECRET, JWT.sub(SECRET, KEYS.sub(SECRET, out)))
    out = SCHEME.sub(lambda m: f"{m[1] or ''}{m[2]}{m[3]}{SECRET}" if m[1] is not None or _credential_like(m[4])
                     else m[0], out)
    out = USERINFO.sub(lambda m: f"{m[1]}{SECRET}@" if ":" in m[2] or len(m[2]) >= 20 else m[0], out)
    out = PAIR.sub(lambda m: field(m, f'"{m[1]}"{m[2]}{SECRET}"'), out)
    out = NAMED.sub(lambda m: field(m, f"{m[0][:m.start(1) - m.start()]}{m[1]}{m[2]}{SECRET}"), out)
    out = OPAQUE.sub(lambda m: m[0][:len(m[0]) - len(m[1])] + SECRET if _mixed(m[1]) else m[0], out)
    return LONG.sub(_long, out)


def mask_value(v, key: str | None = None, names: set[str] | None = None):
    """The node's mask_value: each string masked, whole where its field's name says it's a secret; an image's bytes
    and a thought's signature left alone."""
    if isinstance(v, str):
        if key is not None and secret_name(key) and worth_hiding(v):
            return SECRET
        return v if key in ("data", "signature") or not NEW.search(v) else mask(v, names)
    if isinstance(v, list):
        return [mask_value(x, None, names) for x in v]
    if isinstance(v, dict):
        return {k: mask_value(x, k, names) for k, x in v.items()}
    return v


def mask_line(line: bytes, names: set[str]) -> bytes:
    """A log line masked again, or the same bytes where nothing in it changes."""
    if not NEW_BYTES.search(line):
        return line
    text = line.decode("utf-8", "surrogateescape")
    try:
        v = json.loads(text)
    except ValueError:
        out = mask(text, names)
        return line if out == text else out.encode("utf-8", "surrogateescape")
    w = mask_value(v, None, names)
    return line if w == v else json.dumps(w, ensure_ascii=False, separators=(",", ":")).encode("utf-8", "surrogateescape")


# ---------------------------------------------------------------- the stored rows


def events(conn, apply: bool, names: dict[str, set[int]]) -> tuple[int, set[int]]:
    """Each event whose text a new rule changes, masked again (when `apply`), a page at a time. (events, runs)."""
    changed, runs, after = 0, set(), 0
    while True:
        rows = conn.execute("""SELECT id, run_id, text FROM run_events WHERE id > ? AND text IS NOT NULL
                                 AND (text ~ '[A-Za-z0-9+_-]{40}' OR text ILIKE '%key%') ORDER BY id LIMIT ?""",
                            (after, PAGE)).fetchall()
        if not rows:
            return changed, runs
        after = rows[-1][0]
        new = []
        for eid, run, text in rows:
            seen: set[str] = set()
            out = mask(text, seen)
            if out != text:
                new.append((eid, out[:MAX_TEXT], int(len(out) > MAX_TEXT)))
                runs.add(run)
                for n in seen:
                    names[n].add(run)
        changed += len(new)
        if apply and new:
            with core_db.transaction(conn):
                conn.execute("""UPDATE run_events e SET text = f.text, cut = GREATEST(e.cut, f.cut)
                                FROM unnest(CAST(? AS bigint[]), CAST(? AS text[]), CAST(? AS integer[])) AS f(id, text, cut)
                                WHERE e.id = f.id AND e.text IS NOT NULL""",
                             ([n[0] for n in new], [n[1] for n in new], [n[2] for n in new]))


_storage = None             # each worker process's own (an S3 client doesn't cross processes)


def _open(open_storage) -> None:
    global _storage
    _storage = open_storage()


def remask_log(blob: str, work: Path) -> tuple[Path | None, set[str]] | Exception:
    """The log masked again: its new gzip in `work` (None when nothing in it changes), and the names it hid. A failure
    is returned, to be counted and named by its type, never its message (it may quote the log)."""
    try:
        return _remask_log(blob, work)
    except Exception as e:      # noqa: BLE001
        return e


def _remask_log(blob: str, work: Path) -> tuple[Path | None, set[str]]:
    fd, name = tempfile.mkstemp(dir=work)       # two runs can share a log's bytes
    src, out, names = Path(name), Path(f"{name}.new.gz"), set()
    with os.fdopen(fd, "wb") as f:
        for chunk in _storage.iter_bytes(blob):
            f.write(chunk)
    try:
        with gzip.open(src, "rb") as g:
            if not any(mask_line(line.rstrip(b"\n"), names) != line.rstrip(b"\n") for line in g):
                return None, names
        # as the node zips it: no name or time in the header, so the same log is the same bytes
        with gzip.open(src, "rb") as g, open(out, "wb") as f, gzip.GzipFile("", "wb", fileobj=f, mtime=0) as z:
            for line in g:
                z.write(mask_line(line.rstrip(b"\n"), names) + b"\n")
        return out, names
    finally:
        src.unlink(missing_ok=True)


def attach(conn, storage, run: int, workspace: int, old: str, mime: str | None, path: Path) -> bool:
    """The new log stored, then attached in the old one's place, then the old one's bytes dropped unless something
    else has them. False when the run's log changed meanwhile (the new bytes go again)."""
    data = path.read_bytes()
    sha = hashlib.sha256(data).hexdigest()
    if not storage.has(sha):
        storage.put_file(sha, path, mime)
    now = core_db.now()
    with core_db.transaction(conn):
        conn.execute("INSERT INTO blobs (sha256, size, mime, created_at) VALUES (?, ?, ?, ?) ON CONFLICT DO NOTHING",
                     (sha, len(data), mime, now))
        if workspace is not None:
            conn.execute("""INSERT INTO workspace_blobs (workspace_id, sha256, created_at) VALUES (?, ?, ?)
                            ON CONFLICT DO NOTHING""", (workspace, sha, now))
        done = conn.execute("UPDATE run_logs SET blob = ?, bytes = ? WHERE run_id = ? AND blob = ?",
                            (sha, len(data), run, old)).rowcount == 1
    for gone in (old,) if done else (sha,):
        with core_db.transaction(conn):
            unused = not core_db.blob_in_use(conn, gone)
            if unused:
                conn.execute("DELETE FROM blobs WHERE sha256 = ?", (gone,))
                conn.execute("DELETE FROM workspace_blobs WHERE sha256 = ?", (gone,))
        if unused:
            storage.delete(gone)
    return done


def logs(conn, open_storage, apply: bool, jobs: int, names: dict[str, set[int]],
         after: int = 0) -> tuple[int, int, set[int], list[int]]:
    """Every run's log masked again (when `apply`), `jobs` read at once in processes of their own (the rules are
    Python's regexes: threads would take turns), those of runs after `after` (where a stopped one got to). (scanned,
    changed, runs, failed run ids)."""
    storage = open_storage()
    # every log, its workspace its channel's, else the one that sent its bytes (a run's channel can be gone)
    rows = conn.execute("""SELECT g.run_id, g.blob, COALESCE(k.workspace_id, (SELECT MIN(w.workspace_id)
                               FROM workspace_blobs w WHERE w.sha256 = g.blob)), b.mime
                           FROM run_logs g LEFT JOIN agent_runs r ON r.id = g.run_id
                           LEFT JOIN channels k ON k.id = r.channel_id LEFT JOIN blobs b ON b.sha256 = g.blob
                           WHERE g.run_id > ? ORDER BY g.run_id""", (after,)).fetchall()
    changed, runs, failed = 0, set(), []
    with tempfile.TemporaryDirectory(prefix="remask-") as tmp, \
            ProcessPoolExecutor(jobs, initializer=_open, initargs=(open_storage,)) as pool:
        work = Path(tmp)
        # a few pages ahead at most, so the new logs waiting to be attached don't fill the disk
        done = (job for at in range(0, len(rows), jobs * 16)
                for job in pool.map(remask_log, [r[1] for r in rows[at:at + jobs * 16]], [work] * jobs * 16))
        for n, (row, job) in enumerate(zip(rows, done), 1):
            run, blob, workspace, mime = row
            if isinstance(job, BaseException):
                failed.append(run)
                print(f"log of run {run}: {type(job).__name__}", file=sys.stderr)
                continue
            path, hid = job
            for name in hid:
                names[name].add(run)
            if path is not None:
                changed += 1
                runs.add(run)
                try:
                    if apply and not attach(conn, storage, run, workspace, blob, mime, path):
                        failed.append(run)
                finally:
                    path.unlink(missing_ok=True)
            if n % 500 == 0:
                print(f"logs: {n}/{len(rows)} read, through run {run}; {changed} to change", file=sys.stderr)
    return len(rows), changed, runs, failed


def real(name: str) -> bool:
    """A name a real key's value would have: key after api, secret, private, access…"""
    words = key_words(name)
    return any(w == "key" and i and words[i - 1] in REAL for i, w in enumerate(words)) or \
        any(w in ("apikey", "secretkey", "privatekey", "accesskey") for w in words)


def run(conn, open_storage, apply: bool, jobs: int = 4, after: int = 0) -> dict:
    """`open_storage` makes core's storage (a picklable callable: each worker process opens its own)."""
    names: dict[str, set[int]] = defaultdict(set)
    n_events, event_runs = events(conn, apply, names)
    print(f"events: {n_events} to change in {len(event_runs)} runs", file=sys.stderr)
    scanned, n_logs, log_runs, failed = logs(conn, open_storage, apply, jobs, names, after)
    ranked = sorted(names.items(), key=lambda kv: (-len(kv[1]), kv[0]))
    return {"applied": apply,
            "events": {"changed": n_events, "runs": len(event_runs)},
            "logs": {"read": scanned, "changed": n_logs, "failed": failed},
            "runs": len(event_runs | log_runs),
            "real_key_names": [{"name": k, "runs": len(v)} for k, v in ranked if real(k)],
            "other_key_names": [{"name": k, "runs": len(v)} for k, v in ranked if not real(k)][:40]}


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(prog="python -m messageboard.typed.remask",
                                description="Mask stored run events and logs again with the node's masker as it is "
                                            "now. Counts only, unless --apply. Never prints their text.")
    p.add_argument("--db", default=env("DATABASE_URL"), help="core's database, postgresql://… (default: MB_DATABASE_URL)")
    p.add_argument("--apply", action="store_true", help="write the changes (default: count them)")
    p.add_argument("--jobs", type=int, default=os.cpu_count() or 4, help="logs read at once (one a CPU)")
    p.add_argument("--after", type=int, default=0, metavar="RUN_ID",
                   help="only the logs of runs after this one: where a stopped run got to (its last 'through run')")
    args = p.parse_args(argv)
    if not args.db:
        p.error("--db: core's database URL (or MB_DATABASE_URL)")
    from ..server import pg, storage
    from ..server.app import default_data_dir
    out = run(pg.connect(args.db), partial(storage.from_env, default_data_dir()), args.apply, args.jobs, args.after)
    print(json.dumps(out, indent=1))
    return 1 if out["logs"]["failed"] else 0


if __name__ == "__main__":
    sys.exit(main())
