"""The switch's move-in (TYPES-12, TYPES-13; docs/dev/types.md): every post made before the switch becomes its block
rows, and then its display blocks leave messages.meta. A deploy step, run once with core stopped:

    python -m messageboard.typed.movein --db postgresql://… [--dry-run]

It's the one place that reads meta's display blocks (`blocks` and `blocks_version`, a chart post's `chart`), to move
them. A post that has rows is skipped, so it can run again; one that can't move is listed with why and the rest go
on. Its records stay where they are: meta's decision, secret request, spawn card and extension answer, and the
questions and permission requests tables."""

from __future__ import annotations

import argparse
import json
import sys
from collections import Counter, defaultdict
from contextlib import nullcontext
from dataclasses import dataclass, field

from pointman.v1 import blocks_pb2

from ..env import env
from ..server import charts
from ..server import db as core_db
from . import blocks as typed_blocks, convert
from .blockrows import composed, kids, walk, words, write
from .blocks import NoHome, block_dict, block_pb

DISPLAY = ("blocks", "blocks_version", "chart")   # meta's display blocks, which go once a post is its rows


@dataclass
class Moved:
    """One post made before the switch as its blocks: what it was (`shape`: its words, files, chart, …), the blocks,
    each block kept whole as Custom (where, its type, why), whether its body isn't its blocks' words (it stays as it
    was), and what went wrong if it couldn't move (nothing is written for it)."""
    post: int
    shape: str
    blocks: list = field(default_factory=list)
    kept_whole: list[tuple[str, str, str]] = field(default_factory=list)
    words_differ: bool = False
    error: str | None = None


def has_rows(c, mids) -> set[int]:
    mids = sorted(set(mids))
    return {r[0] for r in c.execute(f"SELECT DISTINCT message_id FROM post_blocks WHERE message_id IN "
                                    f"({','.join('?' * len(mids))})", mids)} if mids else set()


def move_in(c, mid: int, dry_run: bool = False) -> Moved | None:
    """One post of any kind as its blocks, written as rows (blockrows.write), its meta's display blocks dropped. Its
    words become its first text block, its display blocks (or an extension's version 1 answer, or a chart post's
    chart) their families through typed/blocks.py's block_pb, kept whole as Custom where they don't fit, and the rest
    as blockrows.composed puts them: an extension's answer how its command is going, its card, its files. Its body
    stays as it was. None for a post that has rows already, is deleted or isn't there; `dry_run` writes nothing."""
    r = c.execute("SELECT id, kind, body, meta, deleted FROM messages WHERE id = ?", (mid,)).fetchone()
    if r is None or r["deleted"] or has_rows(c, [mid]):
        return None
    [moved] = moving(c, [r])
    if moved.blocks and not moved.error and not dry_run:
        write(c, mid, moved.blocks)
        dropped(c, [mid])
    return moved


def move_all(c, dry_run: bool = True, batch: int = 500) -> dict:
    """Every post moved in, `batch` at a time (each its own transaction), and what moved: posts by kind
    (messages.kind) and by shape (what each held), blocks by family, every block kept whole as Custom and why, the
    posts whose body isn't their blocks' words, and how many posts' meta display blocks went. A post that has rows is
    skipped (its meta's display blocks still go, if it has any); one that can't move is listed with why, and the rest
    go on. `dry_run` (the default) only counts."""
    out = {"posts": 0, "moved": 0, "skipped": Counter(), "kinds": Counter(), "shapes": Counter(),
           "families": Counter(), "kept_whole": [], "words_differ": [], "failed": [], "meta_dropped": 0}
    after = 0
    while rows := c.execute("SELECT id, kind, body, meta, deleted FROM messages WHERE id > ? ORDER BY id LIMIT ?",
                            (after, batch)).fetchall():
        after = rows[-1]["id"]
        with nullcontext() if dry_run else core_db.transaction(c):
            have = has_rows(c, [r["id"] for r in rows])
            todo, rowed = [], []
            for r in rows:
                out["posts"] += 1
                if r["deleted"]:
                    out["skipped"]["deleted"] += 1
                elif r["id"] in have:
                    out["skipped"]["has rows"] += 1
                    rowed.append(r)
                else:
                    todo.append(r)
            by_id = {r["id"]: r for r in todo}
            for m in moving(c, todo):
                if m.error:
                    out["failed"].append({"post": f"post_{m.post}", "why": m.error})
                    continue
                if not m.blocks:
                    out["skipped"]["nothing to move"] += 1
                    continue
                out["moved"] += 1
                out["kinds"][by_id[m.post]["kind"]] += 1
                out["shapes"][m.shape] += 1
                out["families"].update(b.WhichOneof("family") for b, _ in walk(m.blocks))
                out["kept_whole"].extend({"post": f"post_{m.post}", "where": where, "type": kind, "why": why}
                                         for where, kind, why in m.kept_whole)
                if m.words_differ:
                    out["words_differ"].append(f"post_{m.post}")
                rowed.append(by_id[m.post])
                if not dry_run:
                    write(c, m.post, m.blocks)
            showing = [r["id"] for r in rowed if any(k in meta_of(r) for k in DISPLAY)]
            out["meta_dropped"] += len(showing)
            if not dry_run:
                dropped(c, showing)
    return out


def meta_of(r) -> dict:
    meta = core_db.loads(r["meta"], {})
    return meta if isinstance(meta, dict) else {}


def dropped(c, mids) -> None:
    """Moved posts' meta without its display blocks (DISPLAY), and nothing else of it."""
    for r in c.execute(f"SELECT id, meta FROM messages WHERE id IN ({','.join('?' * len(mids))})",
                       list(mids)).fetchall() if mids else []:
        meta = meta_of(r)
        if any(k in meta for k in DISPLAY):
            c.execute("UPDATE messages SET meta = ? WHERE id = ?",
                      (core_db.dumps({k: v for k, v in meta.items() if k not in DISPLAY}), r["id"]))


def moving(c, rows) -> list[Moved]:
    """Posts (messages rows) as their blocks, not written: their files, cards and the members their blocks name
    read once for all of them."""
    mids = [r["id"] for r in rows]
    if not mids:
        return []
    marks = ",".join("?" * len(mids))
    files = defaultdict(list)
    for a in c.execute(f"SELECT message_id, asset_id, version_id FROM message_attachments "
                       f"WHERE message_id IN ({marks}) ORDER BY message_id, position", mids):
        files[a["message_id"]].append(a)
    cards = {r[0]: "question" for r in c.execute(
        f"SELECT message_id FROM questions WHERE message_id IN ({marks})", mids)}
    cards |= {r[0]: "permission" for r in c.execute(
        f"SELECT message_id FROM permission_requests WHERE message_id IN ({marks})", mids)}
    metas = {r["id"]: meta_of(r) for r in rows}
    named = typed_blocks.handles([b for m in metas.values() if isinstance(m.get("blocks"), list) for b in m["blocks"]])
    by = convert.members_by_handle(c, named)
    who = {h: convert.member(by[h.lstrip("@").lower()]) for h in named if h.lstrip("@").lower() in by}
    out = []
    for r in rows:
        try:
            out.append(moved(r, metas[r["id"]], files[r["id"]], cards.get(r["id"]), who))
        except Exception as e:  # noqa: BLE001 - one post that can't move is said, and the rest go on
            out.append(Moved(post=r["id"], shape="", error=f"{type(e).__name__}: {e}"))
    return out


def moved(r, meta: dict, attached, card: str | None, who: dict) -> Moved:
    """One post's blocks: its display blocks from meta, as their families, put where blockrows.composed puts them."""
    out = Moved(post=r["id"], shape="")
    shown, shown_as = [], None
    if isinstance(meta.get("extension"), dict):   # an extension's answer: its version 1 blocks
        answer = [d for d in meta.get("blocks") or [] if isinstance(d, dict)] if meta.get("blocks_version") == 1 else []
        shown = [family_of(d, f"blocks[{i}]", who, out) for i, d in enumerate(answer)]
    else:
        if r["kind"] == "chart" and isinstance(meta.get("chart"), dict):
            shown.append(family_of({"type": "chart", "spec": meta["chart"]}, "chart", who, out))
            shown_as = "chart"
        if meta.get("blocks_version") == 2 and isinstance(meta.get("blocks"), list) and meta["blocks"]:
            shown.extend(family_of(d, f"blocks[{i}]", who, out) for i, d in enumerate(meta["blocks"]))
            shown_as = "display blocks" if shown_as is None else f"{shown_as} + display blocks"
    out.blocks, parts = composed(r, meta, attached, card, shown, shown_as)
    out.shape = " + ".join(parts) or "empty"
    card_alone = bool(set(parts) & {"question", "permission", "spawn"})   # its words are its card's
    out.words_differ = not card_alone and words(out.blocks) != (r["body"] or "").strip()
    return out


def family_of(d, where: str, who: dict, out: Moved) -> blocks_pb2.Block:
    """One of a post's blocks in meta as its family (block_pb), noting each block in it kept whole as Custom, and
    why."""
    if not isinstance(d, dict):
        d = {"type": "", "value": d}
    b = block_pb(d, who)
    out.kept_whole.extend((at, x.custom.type, why_whole(block_dict(x), who)) for x, at in customs(b, where))
    return b


def customs(b: blocks_pb2.Block, at: str):
    if b.WhichOneof("family") == "custom":
        yield b, at
        return
    for _, children, path in kids(b):
        for i, child in enumerate(children):
            yield from customs(child, f"{at}.{path}[{i}]")


def why_whole(d: dict, who: dict) -> str:
    """Why typed/blocks.py kept a block whole: what its family has no place for, or what came back different."""
    if d.get("type") == "actions" and any(isinstance(b, dict) and "command" in b for b in d.get("buttons") or []):
        return "an extension's buttons run its commands, which no family holds (Input's buttons are a panel's)"
    try:
        out = typed_blocks.typed(d, who)
    except NoHome as e:
        return str(e)
    except KeyError as e:
        key = e.args[0] if e.args else "?"
        return f"it names {key}, who isn't a member" if key in typed_blocks.handles([d]) else f"it has no {key!r}"
    except (TypeError, ValueError, AttributeError, charts.ChartError) as e:
        return f"{type(e).__name__}: {e}"
    back, want = block_dict(out, {v.value: k for k, v in who.items()}), typed_blocks.canonical(d)
    off = sorted(k for k in set(back) | set(want) if not typed_blocks.same(back.get(k), want.get(k), k))
    return f"it comes back different: {', '.join(off)}" if off else "it comes back different"


# ---------------------------------------------------------------- the deploy step


def listening(c) -> list[str]:
    """The connections listening to the board's change feed (pg.feed's LISTEN mb_…): core, while it's up."""
    return [f"pid {r['pid']} from {r['addr'] or 'a local socket'}, since {r['since']}" for r in c.execute(
        """SELECT pid, CAST(client_addr AS text) AS addr, CAST(backend_start AS text) AS since FROM pg_stat_activity
           WHERE datname = current_database() AND pid <> pg_backend_pid() AND query LIKE 'LISTEN mb\\_%'
           ORDER BY pid""").fetchall()]


def run(url: str, dry_run: bool = False, batch: int = 500) -> tuple[int, dict | str]:
    """The move-in as the deploy step: (0, its counts), or (1, why it didn't run) while core is up. A database from
    before the switch has no post_blocks yet: the move brings it to this version's schema first (db.migrate, as
    core's start does), and a dry run, which writes nothing, says so."""
    from ..server import pg

    c = pg.connect(url)
    try:
        if up := listening(c):
            return 1, ("core is up (it's listening to the change feed: " + "; ".join(up) + "). Stop it, then run "
                       "the move-in again.")
        if not dry_run:
            core_db.migrate(c)
        elif c.execute("SELECT to_regclass('post_blocks')").fetchone()[0] is None:
            return 1, ("this database is from before the switch (it has no post_blocks): a dry run writes nothing, "
                       "so it can't bring it to this version's schema. Run it on a copy this version's core has "
                       "started on, or without --dry-run.")
        return 0, move_all(c, dry_run=dry_run, batch=batch)
    finally:
        c.close()


def summary(report: dict, dry_run: bool) -> str:
    lines = [f"{'Would move' if dry_run else 'Moved'} {report['moved']:,} of {report['posts']:,} posts; "
             f"{len(report['failed'])} failed; {report['meta_dropped']:,} posts' meta display blocks "
             f"{'to drop' if dry_run else 'dropped'}."]
    lines += [f"  skipped, {why}: {n:,}" for why, n in sorted(report["skipped"].items())]
    lines += [f"  {shape}: {n:,}" for shape, n in report["shapes"].most_common()]
    lines.append(f"  kept whole as Custom: {len(report['kept_whole']):,} blocks")
    lines += [f"  failed: {f['post']}: {f['why']}" for f in report["failed"][:20]]
    return "\n".join(lines)


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(prog="python -m messageboard.typed.movein",
                                description="Move every post made before the switch into its block rows, then drop "
                                            "their display blocks from messages.meta. Run it with core stopped; "
                                            "it's safe to run again.")
    p.add_argument("--db", default=env("DATABASE_URL"),
                   help="core's database, postgresql://… (default: MB_DATABASE_URL)")
    p.add_argument("--dry-run", action="store_true", help="count what would move, and write nothing")
    p.add_argument("--batch", type=int, default=500, help="posts a transaction (500)")
    p.add_argument("--json", metavar="FILE", help="also write the whole report there (every Custom block and why)")
    args = p.parse_args(argv)
    if not args.db:
        p.error("--db: core's database URL (or MB_DATABASE_URL)")
    code, report = run(args.db, dry_run=args.dry_run, batch=args.batch)
    if code:
        print(f"stopped: {report}", file=sys.stderr)
        return code
    print(summary(report, args.dry_run))
    if args.json:
        with open(args.json, "w") as f:
            json.dump(report, f, indent=1)
    return 1 if report["failed"] else 0


if __name__ == "__main__":
    sys.exit(main())
