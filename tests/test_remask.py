"""Stored traces masked again (MB-1009, typed/remask.py): core's copy of the node's masker hides what the node's
does (the cases both read), and the one-off rewrites stored events and logs once, counting first."""

import gzip
import hashlib
import json
from functools import partial
from pathlib import Path

from messageboard.server import db
from messageboard.server.storage import LocalStorage
from messageboard.typed import remask
from tests.test_traces import RUN, WS, append, core, hits, ok, run, sql  # noqa: F401 (core: the fixture)

CASES = json.loads((Path(__file__).parent / "fixtures" / "traces" / "masker.json").read_text())


def test_it_hides_and_keeps_what_the_nodes_masker_does():
    leaked = [raw for raw, secret in CASES["hidden"] if secret in remask.mask(raw)]
    changed = [s for s in CASES["kept"] if remask.mask(s) != s]
    assert (leaked, changed) == ([], [])
    assert len(CASES["hidden"]) + len(CASES["kept"]) == 49
    for raw, _ in CASES["hidden"]:
        assert remask.mask(remask.mask(raw)) == remask.mask(raw)        # masked text stays as it is


def test_it_names_the_keys_only_the_new_rule_hid():
    names = set()
    assert remask.mask("API_KEY_1=hunter2hunter2 GH_TOKEN=abcdefgh", names) == f"API_KEY_1={remask.SECRET} " \
                                                                                f"GH_TOKEN={remask.SECRET}"
    assert names == {"API_KEY_1"}
    assert remask.real("API_KEY_1") and remask.real("apiKeyValue") and not remask.real("GIT_CONFIG_KEY_0")


def remasked(core, apply: bool, after: int = 0) -> dict:
    conn = db.connect(core["data"] / "board.db")
    try:
        return remask.run(conn, partial(LocalStorage, core["data"] / "blobs"), apply, jobs=2, after=after)
    finally:
        conn.close()


def test_it_counts_then_rewrites_events_and_logs_once(core):
    rid = run(core)
    long = "Xq7R-Kp9w_Lm2N-Tb8v_Yc3F-Hd6s_Jg1Z-Qa5e-Ub4r"
    append(core, [{"seq": 0, "kind": "KIND_PROMPT", "text": "export API_KEY_1=hunter2hunter2"},
                  {"seq": 1, "kind": "KIND_TOOL_RESULT", "call": "c1", "text": f"tok {long} ok"},
                  {"seq": 2, "kind": "KIND_TEXT", "text": "the keyboard is fine"}])
    lines = [json.dumps({"type": "user", "message": {"content": "API_KEY_2=zzzz9999qqqq"}}),
             '{"type":"system","subtype":"init"}', f"plain {long}"]
    log = gzip.compress(("\n".join(lines) + "\n").encode(), mtime=0)
    old = hashlib.sha256(log).hexdigest()
    up = ok(core["c"].post(f"{WS}/uploads", headers=core["mac"], json={"sha256": old, "size": len(log)}), 201)["upload"]
    ok(core["c"].put(f"{WS}/uploads/{up['id']}", headers=core["mac"], params={"offset": 0}, content=log))
    for r in (rid, run(core, RUN + 1)):           # two runs with the same log: one blob
        ok(core["c"].post(f"{WS}/runs/{r}/log:attach", headers=core["mac"], json={"sha256": old}))
    sql(core, "INSERT INTO run_turns (run_id, words, last_seq, turns) VALUES (?, 1, 2, '[]')", (RUN,))
    sql(core, "DELETE FROM trace_outbox")
    assert hits(core, "hunter2hunter2")
    counted = remasked(core, apply=False)
    assert counted == {"applied": False, "events": {"changed": 2, "runs": 1},
                       "logs": {"read": 2, "changed": 2, "failed": []}, "runs": 2,
                       "real_key_names": [{"name": "API_KEY_2", "runs": 2}, {"name": "API_KEY_1", "runs": 1}],
                       "other_key_names": []}
    assert sql(core, "SELECT DISTINCT blob FROM run_logs") == [{"blob": old}]       # a dry run writes nothing
    assert remasked(core, apply=False, after=RUN + 1)["logs"]["read"] == 0       # where a stopped run got to
    assert remasked(core, apply=True) == {**counted, "applied": True}

    texts = [r["text"] for r in sql(core, "SELECT text FROM run_events ORDER BY seq")]
    assert texts == [f"export API_KEY_1={remask.SECRET}", f"tok {remask.SECRET} ok", "the keyboard is fine"]
    assert hits(core, "hunter2hunter2") == []                             # the words index followed
    assert sql(core, "SELECT count(*) AS n FROM trace_outbox") == [{"n": 1}]  # the prompt, for the search service
    assert sql(core, "SELECT count(*) AS n FROM run_turns") == [{"n": 0}]
    [new] = [r["blob"] for r in sql(core, "SELECT DISTINCT blob FROM run_logs")]
    storage = LocalStorage(core["data"] / "blobs")
    assert new != old and not storage.has(old)
    assert sql(core, "SELECT 1 FROM blobs WHERE sha256 = ? UNION ALL SELECT 1 FROM workspace_blobs WHERE sha256 = ?",
               (old, old)) == []
    got = gzip.decompress(b"".join(storage.iter_bytes(new))).decode().splitlines()
    assert got == ['{"type":"user","message":{"content":"API_KEY_2=«secret»"}}', lines[1], f"plain {remask.SECRET}"]
    assert remasked(core, apply=True)["events"]["changed"] == 0 == remasked(core, apply=True)["logs"]["changed"]
