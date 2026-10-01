"""change_summary's statements on Postgres: one round trip each (as ported) vs one psycopg pipeline."""
import os, sys, time, statistics
os.environ["PG_REBUILD_TEMPLATE"] = "0"
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
from messageboard.server import board
import pgplugin, pgcompat, psycopg
pg = pgcompat.Connection(pgplugin.uri("mb_bench"))
me = pg.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
seen = []
orig = pgcompat.Connection.execute
def spy(self, sql, params=None):
    seen.append((sql, params)); return orig(self, sql, params)
pgcompat.Connection.execute = spy
board.change_summary(pg, me, feed_since=None, online_seconds=90)
pgcompat.Connection.execute = orig
stmts = [(pg.translate(s, bool(p))[0], pgcompat._params(p) if p else None) for s, p in seen]
print(len(stmts), "statements")
raw = psycopg.connect(pgplugin.uri("mb_bench"), autocommit=True)
def seq():
    out = []
    with raw.cursor() as c:
        for q, p in stmts:
            c.execute(q, p); out.append(c.fetchall())
    return out
def piped():
    curs = []
    with raw.pipeline():
        for q, p in stmts:
            c = raw.cursor(); c.execute(q, p); curs.append(c)
    return [c.fetchall() for c in curs]
assert seq() == piped()
def t(f, k=300):
    for _ in range(20): f()
    xs = []
    for _ in range(k):
        s = time.perf_counter(); f(); xs.append((time.perf_counter() - s) * 1000)
    return statistics.median(xs)
print(f"through the shim (as measured): {t(lambda: board.change_summary(pg, me, feed_since=None, online_seconds=90)):.2f} ms")
print(f"raw psycopg, one round trip each: {t(seq):.2f} ms")
print(f"raw psycopg, one pipeline:        {t(piped):.2f} ms")
