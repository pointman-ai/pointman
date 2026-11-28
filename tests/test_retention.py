"""The privacy policy's retention promises (https://pointman.ai/privacy, "How long we keep it"; MB-647): a deleted
post's words leave the audit, and a deleted workspace's last copy (its dump, its files) goes after 30 days."""

import json
import logging
import threading
import time

from messageboard.server import audit, db, pg
from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_cells import bucket, host, make, provisioner, s3_server  # noqa: F401  (fixtures)
from tests.test_typed_conversations import new_channel, new_post
from tests.test_v1 import ok

DAY = 86400
NOW = 1_793_000_000.0           # (26 Oct 2026: the purge's tests' clock)


# ---------------------------------------------------------------- a deleted post's words leave the audit


def audit_rows(env) -> list[dict]:
    conn = db.connect(env["data"] / "board.db")
    try:
        return [{k: r[k] for k in r.keys()} for r in conn.execute("SELECT * FROM audit ORDER BY id")]
    finally:
        conn.close()


def anywhere(rows, words: str) -> list[dict]:
    """The audit rows with `words` in any column."""
    return [r for r in rows if any(words in str(v) for v in r.values())]


def edit(c, who, pid, words):
    ok(c.patch(f"/v1/workspaces/ws_1/posts/{pid}", json={"blocks": [{"text": {"markdown": words}}]}, headers=who))


def test_deleting_a_post_leaves_none_of_its_words_in_the_audit(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    t = new_channel(c, james, "T", "first")
    pid = new_post(c, scene, t["id"], "the launch code is tangerine")["id"]
    ok(c.delete(f"/v1/workspaces/ws_1/posts/{pid}", headers=james))         # the owner may delete any post
    rows = audit_rows(env)
    assert anywhere(rows, "tangerine") == []
    # who deleted whose post and when stays
    [gone] = [r for r in rows if r["action"] == "post.delete"]
    assert gone["target"] == pid and gone["at"] > 0 and set(json.loads(gone["detail"])) == {"author"}
    log = ok(c.get("/v1/workspaces/ws_1/auditEvents", headers=james))["auditEvents"]
    assert log[0]["action"] == "post.delete" and "was" not in log[0]["detail"]


def test_an_edit_then_a_delete_leaves_none_of_its_words_and_other_posts_edits_keep_theirs(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    t = new_channel(c, james, "T", "first")
    pid = new_post(c, scene, t["id"], "the plan is apricot")["id"]
    edit(c, scene, pid, "the plan was always blueberry")
    edit(c, scene, pid, "the plan is cherry")
    kept = new_post(c, scene, t["id"], "a post about damsons")["id"]
    edit(c, scene, kept, "a post about elderberries")
    ok(c.delete(f"/v1/workspaces/ws_1/posts/{pid}", headers=james))
    rows = audit_rows(env)
    for words in ("apricot", "blueberry", "cherry"):
        assert anywhere(rows, words) == [], words
    # its edits' rows say who edited it and when, and nothing of what it said
    edits = [r for r in rows if r["action"] == "post.edit" and r["target"] == pid]
    assert len(edits) == 2 and all(r["detail"] is None and r["at"] > 0 for r in edits)
    # a post that's still there keeps the trace of what it said before
    [other] = [r for r in rows if r["target"] == kept]
    assert json.loads(other["detail"]) == {"was": "a post about damsons"}
    log = ok(c.get("/v1/workspaces/ws_1/auditEvents", headers=james))["auditEvents"]
    assert [(e["action"], "detail" in e) for e in log[:4]] == [
        ("post.delete", True), ("post.edit", True), ("post.edit", False), ("post.edit", False)]


def test_the_start_takes_deleted_posts_words_out_of_the_audit_from_before(env):
    """pg.SCHEMA, once: rows written before MB-647 kept a deleted post's words in its delete's `was` and in its
    edits'. Every other row stays as it was, and a second start changes nothing."""
    c, james, scene = env["client"], env["james"], env["scene"]
    t = new_channel(c, james, "T", "first")
    gone = new_post(c, scene, t["id"], "fig")["id"]
    edit(c, scene, gone, "grape")
    ok(c.delete(f"/v1/workspaces/ws_1/posts/{gone}", headers=james))
    kept = new_post(c, scene, t["id"], "honeydew")["id"]
    edit(c, scene, kept, "kiwi")
    c.__exit__(None, None, None)   # core stops first, as before any restart: its reads can deadlock with the script (MB-986)
    conn = db.connect(env["data"] / "board.db")
    try:
        # the rows as they were written before
        author = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
        conn.execute("UPDATE audit SET detail = ? WHERE target = ? AND action = 'post.delete'",
                     (db.dumps({"was": "grape", "author": author}), gone))
        conn.execute("UPDATE audit SET detail = ? WHERE target = ? AND action = 'post.edit'",
                     (db.dumps({"was": "fig"}), gone))
        audit.record(conn, author, "extension.approved", "loupe", {"version": "0.4.0", "was": "pending"})
        before = {r["id"]: r["detail"] for r in conn.execute("SELECT id, detail FROM audit WHERE target <> ?", (gone,))}
        assert anywhere(audit_rows(env), "grape") and anywhere(audit_rows(env), "fig")
        pg.create_schema(conn)
        rows = audit_rows(env)
        assert anywhere(rows, "grape") == [] and anywhere(rows, "fig") == []
        assert [(r["action"], r["detail"] and json.loads(r["detail"])) for r in rows if r["target"] == gone] == [
            ("post.edit", None), ("post.delete", {"author": author})]
        assert {r["id"]: r["detail"] for r in rows if r["target"] != gone} == before      # kiwi's `was` included
        pg.create_schema(conn)                                                        # every start: nothing more
        assert audit_rows(env) == rows
    finally:
        conn.close()


# ---------------------------------------------------------------- deleted workspaces go after 30 days


def stamp(t: float) -> str:
    return time.strftime("%Y%m%dT%H%M%SZ", time.gmtime(t))


def day(t: float) -> str:
    return time.strftime("%Y-%m-%d %H:%M UTC", time.gmtime(t))


def keys(host, prefix=""):
    return sorted(o["Key"] for o in host.s3.list_objects_v2(Bucket=host.bucket, Prefix=prefix).get("Contents", []))


def test_the_purge_removes_deleted_workspaces_copies_older_than_30_days_and_nothing_else(host):
    now = host.now = NOW
    old, older, new = now - 31 * DAY, now - 90 * DAY, now - 29 * DAY
    dumps = host.cells.config.state / "dumps"
    gone = [f"acme-{stamp(old)}.dump", f"acme-{stamp(old)}.part", f"acme-d-{stamp(older)}.dump"]
    stays = [f"acme-{stamp(new)}.dump", f"beta-{stamp(new)}.part", "notes.txt", f"acme-{stamp(old)}.txt",
             f"acme-{stamp(old)}.dump.bak"]
    for f in gone + stays:
        (dumps / f).write_bytes(b"PGDMP")
    (dumps / f"lost-{stamp(old)}.dump").mkdir()             # not a file: left alone
    stays.append(f"lost-{stamp(old)}.dump")
    put = [f"deleted/acme-{stamp(old)}/.cell", f"deleted/acme-{stamp(old)}/blobs/aa/aa11",
           f"deleted/acme-d-{stamp(older)}/.cell"]
    keep = [f"deleted/acme-{stamp(new)}/.cell", f"deleted/acme-{stamp(old)}-x/.cell", f"deleted/acme-{stamp(old)}",
            f"cells/acme-{stamp(old)}/.cell", "cells/acme/.cell", f"backups/acme-{stamp(old)}/board.db.gz"]
    for k in put + keep:
        host.s3.put_object(Bucket=host.bucket, Key=k, Body=b"words")
    did = host.cells.purge()
    assert did == [f"acme, deleted {day(old)}: its dump removed", f"acme, deleted {day(old)}: its dump removed",
                   f"acme-d, deleted {day(older)}: its dump removed",
                   f"acme, deleted {day(old)}: its files removed", f"acme-d, deleted {day(older)}: its files removed"]
    assert sorted(p.name for p in dumps.iterdir()) == sorted(stays)
    assert keys(host) == sorted(keep)
    assert host.cells.purge() == []                                 # nothing more the next day


def test_a_deleted_workspace_is_kept_30_days_then_its_dump_and_files_go(host):
    make(host, "acme")
    host.cells.delete("acme")
    deleted = time.time()
    dumps = host.cells.config.state / "dumps"
    assert len(list(dumps.glob("acme-*.dump"))) == 1 and len(keys(host, "deleted/acme-")) == 1
    host.now = deleted + 29 * DAY
    assert host.cells.purge() == []
    assert len(list(dumps.glob("acme-*.dump"))) == 1 and len(keys(host, "deleted/acme-")) == 1
    host.now = deleted + 31 * DAY
    assert [line.partition(": ")[2] for line in host.cells.purge()] == ["its dump removed", "its files removed"]
    assert list(dumps.iterdir()) == [] and keys(host, "deleted/") == []


def test_the_purge_runs_at_start_and_logs_names_and_dates_only(host, caplog):
    host.now = NOW
    old = NOW - 31 * DAY
    (host.cells.config.state / "dumps" / f"acme-{stamp(old)}.dump").write_bytes(b"PGDMP their words")
    stop = threading.Event()
    stop.set()                                                      # (so it runs once and stops)
    with caplog.at_level(logging.INFO, logger="pointman.cells"):
        provisioner.purging(host.cells, stop)
    assert [r.getMessage() for r in caplog.records if r.name == "pointman.cells"] == [
        f"purge: acme, deleted {day(old)}: its dump removed"]
    assert provisioner.PURGE_EVERY == DAY and provisioner.KEEP_DELETED_DAYS == 30


def test_a_bucket_that_fails_is_logged_and_tried_again_the_next_day(host, caplog):
    host.now = NOW
    old = NOW - 31 * DAY
    host.s3.put_object(Bucket=host.bucket, Key=f"deleted/acme-{stamp(old)}/.cell", Body=b"")

    def refuse(key):
        raise provisioner.S3Error(503, "slow down")
    host.cells.store.delete = refuse
    with caplog.at_level(logging.INFO, logger="pointman.cells"):
        assert host.cells.purge() == []
    assert [r.getMessage() for r in caplog.records if r.name == "pointman.cells"] == [
        f"purge: deleted/acme-{stamp(old)}/: object storage 503: slow down"]
    del host.cells.store.delete
    assert host.cells.purge() == [f"acme, deleted {day(old)}: its files removed"]
    assert keys(host, "deleted/") == []
