"""A node keeps the seals core gives it and uses them again without asking (MB-730, item 2; docs/dev/node-local.md
section 1, with shipwright's conditions in thread 26805 [27624]): core marks what may be kept (`cacheable`), says
which of what a node keeps is stale (POST /v1/node/vault/sync), tells the node's stream when its workspace's vault
changes (a `vault` frame), and takes each use the node made afterwards into the item's log (POST /v1/node/journal).
The node's half is node/src/vault_cache.rs."""

import time
import uuid

from messageboard.server import db
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_stream import HELLO, connect, core  # noqa: F401  (core is a fixture)
from tests.test_v1 import machine_ref, ok

SYNC, JOURNAL = "/v1/node/vault/sync", "/v1/node/journal"


def stored(conn, name: str, by: int, seal: str = "sealed", hours=None) -> int:
    """A new ready version of `name`, sealed for studio: its secret id."""
    from messageboard.server import vault

    with db.transaction(conn):
        sid = vault.store(conn, name=name, member_id=by, machine="studio", grant=[], hours=hours, note="",
                          channel_id=None, thread_id=None, title=None, text="")
        vault.ready(conn, sid, {"studio": f"{seal} {name}"}, {"kind": "token"})
    return sid


def installed(c, mac, *exts):
    c.post("/v1/node/health", json={"machine": "studio", "parts": [
        {"id": f"extension/{e}", "kind": "extension", "version": "0.1.0", "state": "ok"} for e in exts]}, headers=mac)


def setup(env):
    """rota's own item (rota.work) and a named one spacesheep's robot is granted (MIXPANEL), both sealed for studio,
    with both extensions installed there, and each given to studio's node once (as it keeps them)."""
    from messageboard.server import robots, vault

    machine_ref(env)
    conn = db.connect(env["data"] / "board.db")
    jid = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    with db.transaction(conn):
        robot = robots.extension_robot(conn, 1, "spacesheep")
    own, named = stored(conn, "rota.work", jid), stored(conn, "MIXPANEL", jid)
    with db.transaction(conn):
        vault.give(conn, "MIXPANEL", robot, jid)
    installed(env["client"], env["mac"], "rota", "spacesheep")
    for name, q in (("rota.work", {}), ("MIXPANEL", {"extension": "spacesheep"})):
        ok(env["client"].get(f"/v1/node/vault/{name}", params={"machine": "studio", **q}, headers=env["mac"]))
    return conn, jid, robot, own, named


def held(own, named, **more):
    return {"machine": "studio", "held": [{"name": "rota.work", "secret": own},
                                          {"name": "MIXPANEL", "secret": named, "extension": "spacesheep"}], **more}


def test_core_marks_a_plain_grants_seal_cacheable_and_an_expiring_one_not(env):
    conn, jid, _, own, named = setup(env)
    c, mac = env["client"], env["mac"]
    got = ok(c.get("/v1/node/vault/rota.work", params={"machine": "studio"}, headers=mac))
    assert got == {"name": "rota.work", "secret": own, "version": 1, "sealed": "sealed rota.work", "cacheable": True}
    got = ok(c.get("/v1/node/vault/MIXPANEL", params={"machine": "studio", "extension": "spacesheep"}, headers=mac))
    assert got["cacheable"] is True and got["secret"] == named
    stored(conn, "rota.brief", jid, hours=1)                       # it expires: used, never kept
    assert ok(c.get("/v1/node/vault/rota.brief", params={"machine": "studio"}, headers=mac))["cacheable"] is False


def test_sync_names_what_was_revoked_rotated_or_lost_its_grant(env):
    """Each kept seal is checked as a use now would be, and nothing is logged for it: nothing was used."""
    from messageboard.server import vault

    conn, jid, robot, own, named = setup(env)
    c, mac = env["client"], env["mac"]
    logged = conn.execute("SELECT COUNT(*) FROM vault_log").fetchone()[0]
    assert ok(c.post(SYNC, json=held(own, named), headers=mac)) == {"stale": []}
    assert conn.execute("SELECT COUNT(*) FROM vault_log").fetchone()[0] == logged
    # rotated: a newer version is ready
    newer = stored(conn, "rota.work", jid, seal="v2")
    assert ok(c.post(SYNC, json=held(own, named), headers=mac))["stale"] == [
        {"name": "rota.work", "extension": None, "secret": own, "why": "rotated"}]
    assert ok(c.post(SYNC, json=held(newer, named), headers=mac)) == {"stale": []}
    # the robot's grant taken away
    with db.transaction(conn):
        vault.take_away(conn, "MIXPANEL", robot, jid, "james")
    assert ok(c.post(SYNC, json=held(newer, named), headers=mac))["stale"] == [
        {"name": "MIXPANEL", "extension": "spacesheep", "secret": named, "why": "grant_removed"}]
    # revoked
    with db.transaction(conn):
        vault.revoke(conn, "rota.work", jid, "james")
    assert [(s["name"], s["why"]) for s in ok(c.post(SYNC, json=held(newer, named), headers=mac))["stale"]] == [
        ("rota.work", "gone"), ("MIXPANEL", "grant_removed")]


def test_sync_says_all_of_it_is_stale_for_a_robot_gone_an_extension_gone_or_another_machine(env):
    conn, _, robot, own, named = setup(env)
    c, mac = env["client"], env["mac"]
    with db.transaction(conn):
        conn.execute("DELETE FROM workspace_members WHERE member_id = ? AND workspace_id = 1", (robot,))
    assert [s["why"] for s in ok(c.post(SYNC, json=held(own, named), headers=mac))["stale"]] == ["grant_removed"]
    installed(c, mac)                                               # neither extension installed now
    assert [s["why"] for s in ok(c.post(SYNC, json=held(own, named), headers=mac))["stale"]] == [
        "grant_removed", "grant_removed"]
    installed(c, mac, "rota", "spacesheep")
    # a node can't ask about another machine's: all of it is stale for it
    assert len(ok(c.post(SYNC, json=held(own, named, machine="nixos"), headers=mac))["stale"]) == 2
    assert c.post(SYNC, json=held(own, named), headers=env["james"]).status_code == 403   # nodes only


def record(name, secret, by, extension=None, at=None, key=None):
    return {"key": key or uuid.uuid4().hex, "kind": "secret.used", "at": at or time.time(), "by": by,
            "body": {"name": name, "secret": secret, "extension": extension}}


def test_the_journal_logs_each_kept_use_once_at_the_nodes_time_marked_late(env):
    conn, _, robot, own, named = setup(env)
    c, mac = env["client"], env["mac"]
    used = time.time() - 120
    a, b = record("rota.work", own, "rota", at=used), record("MIXPANEL", named, "spacesheep", "spacesheep")
    got = ok(c.post(JOURNAL, json={"machine": "studio", "records": [a, b]}, headers=mac))
    assert got == {"records": [{"key": a["key"], "result": "ok"}, {"key": b["key"], "result": "ok"}]}
    # sent again (the node lost core's answer): taken once
    again = ok(c.post(JOURNAL, json={"machine": "studio", "records": [a]}, headers=mac))
    assert again == {"records": [{"key": a["key"], "result": "dup"}]}
    rows = conn.execute("""SELECT l.secret_id, l.member_id, l.at, l.reported_at, l.detail, mc.name AS machine
                           FROM vault_log l JOIN machines mc ON mc.id = l.machine_id
                           WHERE l.action = 'run' AND l.reported_at IS NOT NULL ORDER BY l.id""").fetchall()
    assert len(rows) == 2
    assert rows[0]["secret_id"] == own and abs(rows[0]["at"] - used) < 0.01 and rows[0]["reported_at"] > used + 100
    assert rows[0]["machine"] == "studio" and "from the seal it keeps" in rows[0]["detail"]
    assert rows[1]["secret_id"] == named and rows[1]["member_id"] == robot      # the robot's use, as core logs it
    # a node clock ahead of core's isn't believed
    ahead = record("rota.work", own, "rota", at=time.time() + 3600)
    ok(c.post(JOURNAL, json={"machine": "studio", "records": [ahead]}, headers=mac))
    last = conn.execute("SELECT at, reported_at FROM vault_log WHERE reported_at IS NOT NULL ORDER BY id DESC").fetchone()
    assert last["at"] <= last["reported_at"]


def test_the_journal_takes_a_use_only_within_the_hour_after_core_gave_that_seal(env):
    """Shipwright's review [28970]: a node can't date a use before core gave it the seal (so before a revoke it came
    after), nor longer after than a kept seal is used; a few minutes' clock skew either way is allowed."""
    conn, _, _, own, _ = setup(env)
    c, mac = env["client"], env["mac"]

    def result(at):
        r = record("rota.work", own, "rota", at=at)
        return ok(c.post(JOURNAL, json={"machine": "studio", "records": [r]}, headers=mac))["records"][0]

    now = time.time()
    assert result(now - 60)["result"] == "ok", "a node clock a minute behind"
    early = result(now - 3 * 3600)
    assert early["result"] == "rejected" and "didn't give studio" in early["why"], early
    with db.transaction(conn):           # core last gave it two hours ago
        conn.execute("UPDATE vault_log SET at = at - 7200 WHERE secret_id = ? AND reported_at IS NULL", (own,))
    late = result(time.time())
    assert late["result"] == "rejected" and "an hour at most" in late["why"], late
    assert result(time.time() - 7200 + 3000)["result"] == "ok", "within the hour after it"




def test_the_journal_takes_a_use_made_before_a_revoke_and_says_one_after(env):
    """The grant isn't checked again: the node used it while it held it. The log says when one came after."""
    from messageboard.server import vault

    conn, jid, _, own, _ = setup(env)
    c, mac = env["client"], env["mac"]
    before = record("rota.work", own, "rota", at=time.time() - 5)
    with db.transaction(conn):
        vault.revoke(conn, "rota.work", jid, "james")
    after = record("rota.work", own, "rota", at=time.time() + 1)
    got = ok(c.post(JOURNAL, json={"machine": "studio", "records": [before, after]}, headers=mac))
    assert [r["result"] for r in got["records"]] == ["ok", "ok"]
    details = [r[0] for r in conn.execute("SELECT detail FROM vault_log WHERE reported_at IS NOT NULL ORDER BY id")]
    assert "revoked" not in details[0] and details[1].endswith("after it was revoked")


def test_the_journal_refuses_a_use_for_anyone_but_an_extension_on_that_node(env):
    """Shipwright's condition 5: a node journals only for its own machine, and only for what runs there in its
    workspace; never as a person, another extension, or with a version that isn't the item's."""
    conn, jid, _, own, named = setup(env)
    c, mac = env["client"], env["mac"]
    other = stored(conn, "rota.home", jid)

    def why(r):
        got = ok(c.post(JOURNAL, json={"machine": "studio", "records": [r]}, headers=mac))["records"][0]
        assert got["result"] == "rejected", got
        return got["why"]

    assert "by the extension" in why(record("rota.work", own, "james"))
    assert "by the extension" in why(record("MIXPANEL", named, "rota", "spacesheep"))
    assert "isn't installed" in why(record("github.app", own, "github"))
    assert "no version" in why(record("rota.work", other, "rota"))
    assert "no version" in why(record("rota.work", 999999, "rota"))
    assert "kind" in why({**record("rota.work", own, "rota"), "kind": "job.record"})
    assert "names its item" in why({**record("rota.work", own, "rota"), "body": {"name": "rota.work"}})
    assert c.post(JOURNAL, json={"machine": "nixos", "records": [record("rota.work", own, "rota")]},
                  headers=mac).status_code == 403
    assert c.post(JOURNAL, json={"machine": "studio", "records": [record("rota.work", own, "rota")]},
                  headers=env["james"]).status_code == 403
    assert conn.execute("SELECT COUNT(*) FROM vault_log WHERE reported_at IS NOT NULL").fetchone()[0] == 0


def test_a_nodes_stream_hears_when_its_workspaces_vault_changes(core):  # noqa: F811
    """pg.VAULT, from the vault tables' trigger: a new version ready, a grant taken away, a seal added to a version
    (a reseal: the node counts its credentials again, VEL-15), a revoke."""
    from messageboard.server import names, robots, vault

    c, data = core["c"], core["data"]
    conn = db.connect(data / "board.db")
    jid = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
    names.machine_number(conn, "studio")

    def vault_frame(ws, change):
        change()
        for _ in range(20):
            m = ws.receive_json()
            if m["t"] == "vault":
                return m
        raise AssertionError("no vault frame")

    with connect(c, core["mac"], HELLO) as (ws, welcome):
        assert welcome["t"] == "welcome"
        first = vault_frame(ws, lambda: stored(conn, "rota.work", jid))
        with db.transaction(conn):
            robot = robots.extension_robot(conn, 1, "spacesheep")
            vault.give(conn, "rota.work", robot, jid)
        second = vault_frame(ws, lambda: _take(conn, robot, jid))
        assert second["version"] > first["version"]
        resealed = vault_frame(ws, lambda: _reseal(conn, "rota.work", "laptop"))
        assert resealed["version"] > second["version"]
        third = vault_frame(ws, lambda: _revoke(conn, jid))
        assert third["version"] > resealed["version"]


def _reseal(conn, name, machine):
    from messageboard.server import names, vault

    with db.transaction(conn):
        conn.execute("INSERT INTO secret_seals (secret_id, machine_id, sealed) VALUES (?, ?, ?)",
                     (vault.current(conn, name)["id"], names.machine_number(conn, machine), f"sealed for {machine}"))


def _take(conn, robot, jid):
    from messageboard.server import vault

    with db.transaction(conn):
        vault.take_away(conn, "rota.work", robot, jid, "james")


def _revoke(conn, jid):
    from messageboard.server import vault

    with db.transaction(conn):
        vault.revoke(conn, "rota.work", jid, "james")
