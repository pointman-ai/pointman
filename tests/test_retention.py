"""The privacy policy's retention promises (https://pointman.ai/privacy, "How long we keep it"; MB-647): a deleted
post's words leave the audit. A deleted hosted workspace's last copy is tested beside the hosted service."""

import json

from messageboard.server import audit, db, pg
from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_typed_conversations import new_channel, new_post
from tests.test_v1 import ok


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

