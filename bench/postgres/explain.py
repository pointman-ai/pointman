import os, sys, json, time
from pathlib import Path
os.environ["PG_REBUILD_TEMPLATE"] = "0"
sys.path.insert(0, str(Path(__file__).parent))
from messageboard.server import board, db
import pgplugin, pgcompat
pg = pgcompat.Connection(pgplugin.uri("mb_bench"))
me = pg.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
# capture every statement change_summary runs, then EXPLAIN each
seen = []
orig = pgcompat.Connection.execute
def spy(self, sql, params=None):
    seen.append((sql, params))
    return orig(self, sql, params)
pgcompat.Connection.execute = spy
board.change_summary(pg, me, feed_since=None, online_seconds=90)
pgcompat.Connection.execute = orig
print(len(seen), "statements in change_summary")
tot_plan = tot_exec = 0
for sql, params in seen:
    q, _ = pg.translate(sql, bool(params))
    cur = pg._c.cursor()
    cur.execute("EXPLAIN (ANALYZE, FORMAT JSON) " + q, pgcompat._params(params) if params else None)
    plan = cur.fetchone()[0][0]
    tot_plan += plan["Planning Time"]; tot_exec += plan["Execution Time"]
    print(f"plan {plan['Planning Time']:6.2f} ms  exec {plan['Execution Time']:6.2f} ms  | {' '.join(sql.split())[:90]}")
print(f"total: planning {tot_plan:.2f} ms, execution {tot_exec:.2f} ms")
