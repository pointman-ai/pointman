"""The move to the flatter board (flatten.py, docs/dev/flatter-board.md "Storage plan", MB-823): a board in the old
shape (tests/fixtures/schema_before_flatter_board.sql, main's schema before it) with threads, side threads, DMs and
the rows keyed by them, moved by core's first start (pg.create_schema), comes out as the spec says, and in exactly
the schema a new board has."""

import time
from pathlib import Path

import psycopg
import pytest

from messageboard.projects.evidence import Ref
from messageboard.server import board, db, flatten, pg, project_evidence, workflow_engine

OLD_SCHEMA = (Path(__file__).parent / "fixtures" / "schema_before_flatter_board.sql").read_text()
NOW = time.time()
DAY = 86400


def _database(tmp_path, tag: str) -> str:
    base = db.postgres_url(tmp_path / tag / "board.db")
    name = f"mbt_flat_{tag}_" + tmp_path.name[-12:].replace("-", "_").lower()
    admin = psycopg.conninfo.make_conninfo(base, dbname="postgres")
    with psycopg.connect(admin, autocommit=True) as a:
        a.execute(f'DROP DATABASE IF EXISTS "{name}" WITH (FORCE)')
        a.execute(f"CREATE DATABASE \"{name}\" TEMPLATE template0 ENCODING 'UTF8' LC_COLLATE 'C'")
    return psycopg.conninfo.make_conninfo(base, dbname=name)


def _drop(url: str) -> None:
    pg.close_pools()
    name = psycopg.conninfo.conninfo_to_dict(url)["dbname"]
    admin = psycopg.conninfo.make_conninfo(url, dbname="postgres")
    with psycopg.connect(admin, autocommit=True) as a:
        a.execute(f'DROP DATABASE IF EXISTS "{name}" WITH (FORCE)')


# the old board: James and Ana (people), bot (an agent), gone (a despawned agent); #board-eng (5), #pm-wake (6),
# #old (7, deleted), a DM of James and bot (8) and an empty one of James and Ana (9). Threads: 6 "Early days" in
# #board-eng (its id an old channel's), 100 "Planning" in #board-eng with a side thread on 101, 110 "Planning" in
# #pm-wake, 120 "Gone" in #old, and the DM's two threads, 130 (with a side thread on 131) and 140
OLD_BOARD = f"""
INSERT INTO workspaces (id, slug, name, created_at) VALUES (1, 'james', 'James''s board', 1);
INSERT INTO members (id, handle, name, kind, created_at) VALUES
    (1, 'james', 'James', 'human', 1), (2, 'ana', 'Ana', 'human', 1), (3, 'bot', 'Bot', 'agent', 1),
    (4, 'gone', 'Gone', 'agent', 1);
UPDATE members SET despawned_at = 2 WHERE id = 4;
INSERT INTO workspace_members (workspace_id, member_id, role, joined_at)
    SELECT 1, id, CASE WHEN id = 1 THEN 'owner' ELSE 'member' END, 1 FROM members ON CONFLICT DO NOTHING;
INSERT INTO channels (id, name, kind, created_at, workspace_id) VALUES
    (5, 'board-eng', 'channel', 1, 1), (6, 'pm-wake', 'channel', 1, 1), (7, 'old', 'channel', 1, 1);
UPDATE channels SET deleted_at = 50, deleted_by = 1 WHERE id = 7;
INSERT INTO channels (id, kind, dm_key, created_at, workspace_id) VALUES (8, 'dm', '1,3', 1, 1), (9, 'dm', '1,2', 1, 1);
INSERT INTO channel_members (channel_id, member_id, last_read, joined_at) VALUES
    (8, 1, 0, 1), (8, 3, 0, 1), (9, 1, 0, 1), (9, 2, 0, 1);
INSERT INTO messages (id, channel_id, author_id, thread_id, title, body, created_at, reply_count, last_post_id) VALUES
    (6, 5, 1, NULL, 'Early days', 'the first thread', {NOW - 400 * DAY}, 0, 6),
    (100, 5, 1, NULL, 'Planning', 'plan here', {NOW - 3 * DAY}, 2, 102),
    (101, 5, 3, 100, NULL, 'a post', {NOW - 3 * DAY}, 0, NULL),
    (102, 5, 4, 100, NULL, 'from a despawned agent', {NOW - 2 * DAY}, 0, NULL),
    (110, 6, 2, NULL, 'Planning', 'the other planning', {NOW - 30 * DAY}, 0, 110),
    (120, 7, 1, NULL, 'Gone', 'in a deleted channel', {NOW - 60 * DAY}, 0, 120),
    (130, 8, 3, NULL, 'Job 12', 'job 12 is queued', {NOW - 5 * DAY}, 1, 131),
    (131, 8, 1, 130, NULL, 'thanks', {NOW - 5 * DAY}, 0, NULL),
    (140, 8, 1, NULL, 'Another topic', 'hello again', {NOW - 1 * DAY}, 1, 141),
    (141, 8, 3, 140, NULL, 'hi', {NOW - 1 * DAY}, 0, NULL);
INSERT INTO messages (id, channel_id, author_id, thread_id, body, created_at, side_of, also_in_thread) VALUES
    (103, 5, 1, 100, 'a side reply', {NOW - 2 * DAY}, 101, true),
    (132, 8, 3, 130, 'a side reply in a DM', {NOW - 4 * DAY}, 131, false);
UPDATE messages SET side_count = 1, side_last_id = 103, side_last_at = {NOW - 2 * DAY} WHERE id = 101;
UPDATE messages SET side_count = 1, side_last_id = 132, side_last_at = {NOW - 4 * DAY} WHERE id = 131;
INSERT INTO thread_reads (member_id, thread_id, last_read) VALUES (1, 100, 102), (1, 110, 110), (1, 130, 132), (1, 140, 140);
INSERT INTO side_follows (member_id, root_id, last_read_id, followed_at, reason) VALUES
    (1, 101, 103, 1, 'replied'), (1, 131, NULL, 1, 'started'), (1, 132, 132, 2, 'replied');
INSERT INTO agent_runs (id, member_id, channel_id, thread_id, started_at) VALUES (1, 3, 8, 140, 1), (2, 3, 5, 100, 1);
INSERT INTO syncs (id, path, channel_id, thread_id, created_at) VALUES (1, '/tmp/x', 6, 110, 1);
INSERT INTO items (id, workspace_id, level, kind, ref, project_id, parent_id, title, state, category, rank, created_at,
                   updated_at, thread_id, channel_id) VALUES
    (1, 1, 'project', 'project', 'MB', NULL, NULL, 'Board', 'Active', 'active', 'a', 1, 1, NULL, 6),
    (2, 1, 'epic', 'epic', 'MB-1', 1, 1, 'An epic', 'In progress', 'active', 'b', 1, 1, NULL, NULL),
    (3, 1, 'task', 'bug', 'MB-2', 1, 2, 'Has a thread', 'In progress', 'active', 'c', 1, 1, 100, NULL),
    (4, 1, 'task', 'bug', 'MB-3', 1, 2, 'Its thread is gone', 'In progress', 'active', 'd', 1, 1, 999, NULL),
    (5, 1, 'task', 'bug', 'MB-4', 1, 2, 'A post is about it', 'In progress', 'active', 'e', 1, 1, NULL, NULL);
UPDATE messages SET item_id = 5 WHERE id = 6;
INSERT INTO post_pins (member_id, post_id, workspace_id, side, pinned_at) VALUES (1, 101, 1, true, 1);
INSERT INTO engagement (workspace_id, member_id, subject_kind, subject_id, source, opened_at)
    VALUES (1, 2, 'thread', 100, 'sidebar', {NOW - DAY});
UPDATE messages SET body = 'see pointman://thread/140?post=141 and pointman://channel/5' WHERE id = 103;
UPDATE messages SET meta = '{{"reminder": {{"thread": 100, "post": 101, "side_of": null}}}}' WHERE id = 102;
INSERT INTO person_config (member_id, version, config, updated_at)
    VALUES (1, 1, '{{"app.sidebar.groups": [{{"name": "Eng", "channels": [5], "folded": true}}], "app.x": 1}}', 1);
INSERT INTO layouts (member_id, workspace_id, version, layout, updated_at)
    VALUES (1, 1, 1, '{{"root":{{"kind":"thread","root":"post_131","thread":"thr_140"}}}}', 1);
INSERT INTO app_timings (workspace_id, member_id, device, app, build, name, ms, detail, at, received_at)
    VALUES (1, 1, 'mac', 'mac', '1', 'thread', 50, 'thread 100', 1, 1), (1, 1, 'mac', 'mac', '1', 'channel', 9, '3 threads', 1, 1);
INSERT INTO workflows (id, workspace_id, name, text, revision, created_at, updated_at) VALUES (1, 1, 'canary', '
[[node]]
id = "t"
kind = "trigger.event"
[node.with]
event = "thread.created"

[[node]]
id = "p"
kind = "post"
[node.with]
channel = "#pm-wake"
thread = "Planning"
text = "hi"

[[node]]
id = "q"
kind = "post"
[node.with]
channel = "#board-eng"
text = "a new thread each run"
', 1, 1, 1);
"""


@pytest.fixture
def moved(tmp_path):
    url = _database(tmp_path, "old")
    with psycopg.connect(url, autocommit=True) as c:
        c.execute(OLD_SCHEMA.replace("EVENTS_LOCK", str(pg.EVENTS_LOCK)))
        c.execute(OLD_BOARD)
        c.execute("SELECT setval(pg_get_serial_sequence('messages', 'id'), 1000)")
    out = flatten.rehearse(url, log=lambda _: None)        # core's first start on it, with the counts around it
    with psycopg.connect(url, autocommit=True) as c:
        yield c, out
    _drop(url)


def rows(c, sql, *params):
    return c.execute(sql, params).fetchall()


def test_the_rehearsal_counts_and_checks_the_move(moved):
    _, out = moved
    assert out["before"]["threads"] == 6 and out["before"]["dm_threads"] == 2 and out["before"]["old_dms"] == 2
    assert out["before"]["orphans"] == {"in_a_reply": 0, "off_their_thread": 0, "side_elsewhere": 0}
    assert out["after"]["channels"] == 4 and out["after"]["dms"] == 2 and out["after"]["posts"] == 12
    assert out["after"]["members_per_person"] == {"james": 1, "ana": 1}
    # (the fixture's workflow has no wires, and a step in an old channel with no thread)
    [unread] = out["checks"].pop("unread_workflows")
    assert unread.startswith("canary (off): ") and "'#board-eng' isn't a channel" in unread, unread
    assert out["checks"] == {"old_thread_links": {}, "rows_without_a_channel": {}, "posts_kept": True,
                             "threads_are_channels": True, "over_the_sidebar": {}}


def test_a_rehearsal_refuses_the_board_core_runs_on(tmp_path, monkeypatch):
    url = db.postgres_url(tmp_path / "live" / "board.db")
    monkeypatch.setenv("MB_DATABASE_URL", url)
    with pytest.raises(SystemExit, match="rehearse on a copy"):
        flatten.rehearse(url, log=lambda _: None)


def test_threads_become_channels_with_their_ids_and_titles(moved):
    c, _ = moved
    got = {r[0]: r[1:] for r in rows(c, "SELECT id, kind, name, archived_at IS NOT NULL, post_count, last_post_id "
                                        "FROM channels ORDER BY id")}
    # repeated names carry their old channel's; the thread whose id was #pm-wake's is archived; #old's is archived
    assert got[100] == ("channel", "Planning · board-eng", False, 3, 103)
    assert got[110] == ("channel", "Planning · pm-wake", False, 1, 110)
    assert got[6] == ("channel", "Early days", True, 1, 6)
    assert got[120][:3] == ("channel", "Gone", True)
    assert rows(c, "SELECT archived_at, archived_by FROM channels WHERE id = 120") == [(50, 1)]
    # one DM per set of people: its oldest thread's id; the empty one a new id
    assert got[130][:2] == ("dm", None) and got[130][3] == 2
    dms = rows(c, "SELECT id, dm_key FROM channels WHERE kind = 'dm' ORDER BY dm_key")
    assert dms[1] == (130, "1,3") and dms[0][1] == "1,2" and dms[0][0] > 1000


def test_posts_keep_their_order_and_side_threads_become_threads(moved):
    c, _ = moved
    got = {r[0]: r[1:] for r in rows(c, "SELECT id, channel_id, in_thread, also_in_channel, reply_count, last_reply_id "
                                        "FROM messages ORDER BY id")}
    assert got[100] == (100, None, False, 0, None)
    assert got[101] == (100, None, False, 1, 103)            # a side thread's first post keeps its count
    assert got[103] == (100, 101, True, 0, None)              # its reply, shown in the channel too
    # the DM: each old thread's first post is a post in it, the rest (side replies too) its thread, in order
    assert got[130] == (130, None, False, 2, 132)
    assert got[131] == (130, 130, False, 0, None)
    assert got[132] == (130, 130, False, 0, None)
    assert got[140] == (130, None, False, 1, 141)
    assert got[141] == (130, 140, False, 0, None)


def test_members_are_seeded_and_keep_what_they_read(moved):
    c, _ = moved
    got = set(rows(c, "SELECT channel_id, member_id, last_read FROM channel_members WHERE left_at IS NULL"))
    # James posted in 100 within 7 days and read it; Ana visited it; bot and gone (agents, gone despawned: a /spawn
    # brings it back as it was, loupe [33412]) ever posted. 110 was posted in and read 30 days ago: nobody. Archived
    # channels (6, 120): nobody
    assert {(ch, m) for ch, m, _ in got if ch in (6, 100, 110, 120)} == {(100, 1), (100, 2), (100, 3), (100, 4)}
    assert (100, 1, 102) in got
    # the DM's members, always, read as far as its threads were
    assert {(m, lr) for ch, m, lr in got if ch == 130} == {(1, 140), (3, 0)}
    assert rows(c, "SELECT member_id FROM channel_members cm JOIN channels ch ON ch.id = cm.channel_id "
                   "WHERE ch.kind = 'dm' AND ch.dm_key = '1,2' ORDER BY member_id") == [(1,), (2,)]


def test_follows_move_with_their_threads(moved):
    c, _ = moved
    got = set(rows(c, "SELECT member_id, post_id, last_read_id, reason FROM thread_follows"))
    assert (1, 101, 103, "replied") in got
    # a side thread inside a DM thread is part of that thread now: its follow moves to the thread's first post, and
    # two follows inside one old DM thread become one (production had 4 such people and threads)
    assert not any(p in (131, 132) for _, p, _, _ in got)
    assert (1, 130, 132, "started") in got and (3, 130, None, "started") in got
    assert (1, 140, 140, "started") in got and (3, 140, None, "replied") in got


def test_merged_dm_threads_with_the_same_pin_or_a_follow_still_open(tmp_path):
    url = _database(tmp_path, "dups")
    try:
        with psycopg.connect(url, autocommit=True) as c:
            c.execute(OLD_SCHEMA.replace("EVENTS_LOCK", str(pg.EVENTS_LOCK)))
            c.execute(OLD_BOARD)
            # a third thread in the DM, with the same page pinned as in the second: neither is the oldest (130)
            c.execute(f"""INSERT INTO messages (id, channel_id, author_id, thread_id, title, body, created_at, reply_count,
                                                last_post_id)
                          VALUES (150, 8, 1, NULL, 'Third topic', 'x', {NOW - DAY}, 0, 150);
                          INSERT INTO thread_pins (thread_id, url, title, pinned_by, created_at)
                          VALUES (140, 'https://a', 'first', 1, 1), (150, 'https://a', 'second', 1, 2);
                          UPDATE side_follows SET done_at = 5 WHERE root_id = 131;
                          SELECT setval(pg_get_serial_sequence('messages', 'id'), 1000)""")
        flatten.rehearse(url, log=lambda _: None)
        with psycopg.connect(url, autocommit=True) as c:
            assert rows(c, "SELECT channel_id, title FROM channel_pins") == [(130, "first")]
            # done with one side thread (131) and not the other (132): the thread they're both in isn't done
            assert rows(c, "SELECT done_at FROM thread_follows WHERE member_id = 1 AND post_id = 130") == [(None,)]
    finally:
        _drop(url)


def test_rows_keyed_by_threads_follow_their_channels(moved):
    c, _ = moved
    assert rows(c, "SELECT id, channel_id FROM agent_runs ORDER BY id") == [(1, 130), (2, 100)]
    assert rows(c, "SELECT channel_id FROM syncs") == [(110,)]
    assert rows(c, "SELECT post_id, with_thread FROM post_pins") == [(101, True)]
    assert rows(c, "SELECT subject_kind, subject_id FROM engagement") == [("channel", 100)]
    assert rows(c, "SELECT count(*) FROM events") == [(0,)]


def test_items_keep_their_threads_as_channels_and_evidence_still_closes_them(moved):
    """MB-825: a task's own thread is its channel, a project's old channel's threads are linked to the project, and a
    merged PR still moves them (the rules read no thread)."""
    c, _ = moved
    assert rows(c, "SELECT ref, channel_id FROM items ORDER BY id") == [
        ("MB", None), ("MB-1", None), ("MB-2", 100), ("MB-3", None), ("MB-4", None)]
    assert rows(c, "SELECT id, item_id FROM channels WHERE item_id IS NOT NULL ORDER BY id") == [
        (6, 5), (100, 3), (110, 1)]
    conn = pg.connect(c.info.dsn)
    try:
        assert [sorted(board.item_channels(conn, i)) for i in (1, 2, 3)] == [[6, 100, 110], [6, 100], [100]]
        made = project_evidence.apply(conn, 1, "pr.merged", {"url": "https://x/1"},
                                      [Ref(r, True) for r in ("MB-2", "MB-3", "MB-4")])
        assert [(m["ref"], m["to"]) for m in made] == [("MB-2", "Done"), ("MB-3", "Done"), ("MB-4", "Done")]
    finally:
        conn.close()


def test_people_get_a_group_per_old_channel_and_agents_none(moved):
    c, _ = moved
    got = rows(c, "SELECT g.member_id, g.name, g.folded, gc.channel_id FROM groups g "
                  "JOIN group_channels gc ON gc.group_id = g.id ORDER BY g.member_id, g.rank, gc.rank")
    # James's #board-eng was in a folded sidebar group: his group for it stays folded
    assert got == [(1, "board-eng", True, 100), (2, "board-eng", False, 100)]
    # and the setting goes, its other keys kept
    assert rows(c, "SELECT config, version FROM person_config") == [('{"app.x": 1}', 2)]


def test_stored_names_links_and_settings_move_to_the_new_shape(moved):
    c, out = moved
    body = rows(c, "SELECT body FROM messages WHERE id = 103")[0][0]
    assert "pointman://thread/" not in body and "pointman://channel/130" in body and "#board-eng" in body
    assert rows(c, "SELECT meta FROM messages WHERE id = 102")[0][0] == \
        '{"reminder": {"post": 101, "channel": 100, "in_thread": null}}'
    assert rows(c, "SELECT layout FROM layouts") == \
        [('{"root":{"channel":"ch_130","kind":"channel","thread":"post_131"}}',)]
    assert rows(c, "SELECT name, detail FROM app_timings") == [("channel", "thread 100")]
    text = rows(c, "SELECT text FROM workflows")[0][0]
    assert 'event = "channel.created"' in text and 'channel = "ch_110"' in text and 'thread = "Planning"' not in text
    assert out["after"]["channels"] == 4
    assert rows(c, "SELECT count(*) FROM workflows")[0][0] == 1


def test_a_rewritten_post_keeps_its_references(moved):
    """A post whose links the move rewrites has its references found again in the move, as the new kinds."""
    c, _ = moved
    assert rows(c, "SELECT kind, target FROM text_refs WHERE owner = 'post' AND owner_id = 103 ORDER BY start") == \
        [("post", "141")]
    assert rows(c, "SELECT count(*) FROM text_refs_done WHERE owner = 'post' AND owner_id = 103")[0][0] == 1


def test_a_workflow_that_runs_is_read_after_the_move(tmp_path):
    """What's switched on, and a run going on (the release's own), run a kept revision: it's in the new shape too."""
    release = """name = "release"
on = true

[[node]]
id = "t"
kind = "trigger.manual"

[[node]]
id = "said"
kind = "post"
[node.with]
channel = "#pm-wake"
thread = "Planning"
text = "Released"

[[edge]]
from = "t.fire"
to = "said.in"
"""
    lost = release.replace('"release"', '"lost"').replace('"Planning"', '"No such thread"')
    url = _database(tmp_path, "runs")
    try:
        with psycopg.connect(url, autocommit=True) as c:
            c.execute(OLD_SCHEMA.replace("EVENTS_LOCK", str(pg.EVENTS_LOCK)))
            c.execute(OLD_BOARD)
            c.execute("DELETE FROM workflows")
            for wid, name, text in ((2, "release", release), (3, "lost", lost)):
                # an agent's draft is the newest; the revision switched on is the one before
                c.execute("""INSERT INTO workflows (id, workspace_id, name, text, revision, enabled, live_revision, created_at,
                             updated_at) VALUES (%s, 1, %s, %s, 2, 1, 1, 1, 1)""", (wid, name, text))
                for revision in (1, 2):
                    c.execute("""INSERT INTO workflow_revisions (workflow_id, revision, text, saved_at)
                                 VALUES (%s, %s, %s, 1)""", (wid, revision, text))
            c.execute("""INSERT INTO workflow_runs (id, workflow_id, revision, event, state, started_at, updated_at)
                         VALUES (9, 2, 1, '{}', 'waiting', 1, 1)""")
            c.execute("SELECT setval(pg_get_serial_sequence('messages', 'id'), 1000)")
        out = flatten.rehearse(url, log=lambda _: None)
        conn = pg.connect(url)
        _, flow, _ = workflow_engine._load(conn, conn.execute("SELECT * FROM workflow_runs WHERE id = 9").fetchone())
        assert flow.steps[0].args["channel"] == "ch_110" and "thread" not in flow.steps[0].args
        texts = {r[0] for r in conn.execute("SELECT text FROM workflow_revisions WHERE workflow_id = 2").fetchall()}
        assert texts == {release.replace('channel = "#pm-wake"\nthread = "Planning"\n', 'channel = "ch_110"\n')}
        # a step that names no thread there was is left, and named for the switchover to settle
        [left] = out["checks"]["unread_workflows"]
        assert left.startswith("lost (on): said.channel: '#pm-wake' isn't a channel"), left
    finally:
        _drop(url)


def test_the_move_runs_once_and_leaves_the_schema_a_new_board_has(moved, tmp_path):
    c, _ = moved
    url = c.info.dsn
    conn = pg.connect(url)
    pg.create_schema(conn)                                   # again: nothing to move
    assert rows(c, "SELECT count(*) FROM channels") == [(6,)]
    fresh = _database(tmp_path, "new")
    try:
        pg.create_schema(pg.connect(fresh))
        with psycopg.connect(fresh, autocommit=True) as n:
            assert _shape(c) == _shape(n)
    finally:
        _drop(fresh)


def _set(rs) -> set:
    return {tuple(tuple(v) if isinstance(v, list) else v for v in r) for r in rs}


def _shape(c) -> dict:
    """A schema's tables, columns, indexes, keys and triggers, by what they are rather than what they're called."""
    cols = _set(rows(c, """SELECT table_name, column_name, data_type, is_nullable, coalesce(column_default, '')
                          FROM information_schema.columns WHERE table_schema = current_schema()"""))
    idx = _set(rows(c, """SELECT tablename, regexp_replace(indexdef, 'INDEX \\S+ ON', 'INDEX ON')
                         FROM pg_indexes WHERE schemaname = current_schema()"""))
    keys = _set(rows(c, """SELECT conrelid::regclass::text, contype,
                                 (SELECT array_agg(attname::text ORDER BY attname) FROM pg_attribute
                                  WHERE attrelid = conrelid AND attnum = ANY(conkey)),
                                 coalesce(confrelid::regclass::text, '')
                          FROM pg_constraint WHERE connamespace = current_schema()::regnamespace"""))
    trig = _set(rows(c, """SELECT c.relname, t.tgname FROM pg_trigger t JOIN pg_class c ON c.oid = t.tgrelid
                          WHERE NOT t.tgisinternal AND c.relnamespace = current_schema()::regnamespace"""))
    funcs = _set(rows(c, """SELECT proname FROM pg_proc WHERE pronamespace = current_schema()::regnamespace"""))
    return {"columns": cols, "indexes": idx, "keys": keys, "triggers": trig, "functions": funcs}
