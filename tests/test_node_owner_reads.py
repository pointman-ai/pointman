"""A node reads as its machine's owner (PT-6; James, thread 4555 [28663]): with `Pointman-Reads-As: owner`, a node's
token reads its owner's Needs you, records and events, DMs among them, for `pm`'s view, with no read card. Only those
three GETs, only from a node's token bound to a machine, in that machine's workspace; the owner isn't stamped seen and
nothing is written but the audit's row for the hour (PT-16). Without the header a node reads as it did
(test_node_reads)."""

import json
import time

import pytest

from messageboard.server import db
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_needs import BUILD, bind, report, sql
from tests.test_node_reads import W, board, ok, written  # noqa: F401  (written is a fixture)
from tests.test_server import make_token

OWNER = {"Pointman-Reads-As": "owner"}


def as_owner(headers: dict) -> dict:
    return {**headers, **OWNER}


def last_seen(env, handle: str):
    conn = db.connect(env["data"] / "board.db")
    try:
        return conn.execute("SELECT last_seen FROM members WHERE handle = ?", (handle,)).fetchone()[0]
    finally:
        conn.close()


def kept(env) -> list[tuple[str, dict]]:
    """The audit's rows of a node reading as its owner, oldest first: on whom, and the machine and what it read."""
    conn = db.connect(env["data"] / "board.db")
    try:
        return [(r[0], json.loads(r[1])) for r in conn.execute(
            "SELECT target, detail FROM audit WHERE action = 'node.read_as_owner' ORDER BY id")]
    finally:
        conn.close()


def frozen(monkeypatch) -> list[float]:
    """Core's clock held where it is, so a test's reads fall in one hour (none crosses into the next); `[0] += 3600`
    moves it on an hour."""
    at = [time.time()]
    monkeypatch.setattr(db, "now", lambda: at[0])
    return at


def refused(r, words: str) -> None:
    assert r.status_code == 403, r.text
    error = r.json()["error"]
    assert error["code"] == "forbidden" and error["message"].startswith("Pointman-Reads-As: ") \
        and words in error["message"], error


@pytest.mark.both_cores
def test_a_node_reads_its_owners_needs_you_records_and_events(env, written, monkeypatch):  # noqa: F811
    c, mac = env["client"], env["mac"]
    bind(env)                                                # mac's token speaks for studio, whose owner is James
    start = ok(c.get(f"{W}/events", headers=mac))["next"]["id"]
    s = board(env)                                           # a decision for James, and his DM with scene
    assert report(env, BUILD).status_code == 200             # a record waiting on him
    sql(env, "UPDATE members SET last_seen = 1000 WHERE handle = 'james'")
    assert c.get(f"{W}/channels", headers=mac).status_code == 200    # the node's token's last use, stamped now
    written.clear()
    frozen(monkeypatch)

    needs = ok(c.get(f"{W}/needsYou", headers=as_owner(mac)))
    assert [x["post"]["id"] for x in needs["items"]] == [s["asked"]]
    records = ok(c.get(f"{W}/needRecords", headers=as_owner(mac)))["needRecords"]
    assert [r["id"] for r in records] == [BUILD["id"]]
    r = c.get(f"{W}/events", params={"after": start}, headers=as_owner(mac))
    events = ok(r)["events"]
    assert [e for e in events if s["private"] in str(e)]    # the DM's thread, between James and scene
    assert r.headers["RateLimit-Limit"] == "200"             # the node's limit, on the node's token
    # by the workspace's slug too, as a typed path takes it
    assert [x["post"]["id"] for x in ok(c.get("/v1/workspaces/james/needsYou", headers=as_owner(mac)))["items"]] \
        == [s["asked"]]
    # James isn't stamped seen, and nothing is written but the audit's row for each read's first this hour (PT-16)
    assert last_seen(env, "james") == 1000
    assert len(written) == 3 and all(w.startswith("INSERT INTO audit") for w in written), written

    # without the header, the node reads as itself: none of it is its own
    assert ok(c.get(f"{W}/needsYou", headers=mac)).get("items", []) == []
    refused_records = c.get(f"{W}/needRecords", headers=mac)
    assert refused_records.status_code == 403 and "people" in refused_records.text
    events = ok(c.get(f"{W}/events", params={"after": start}, headers=mac))["events"]
    assert not [e for e in events if s["private"] in str(e)]


@pytest.mark.both_cores
def test_reading_as_the_owner_is_refused_anywhere_else(env):  # noqa: F811
    c, mac = env["client"], env["mac"]
    bind(env)
    s = board(env)
    # another GET, and a write (one of the three's own included)
    refused(c.get(f"{W}/channels", headers=as_owner(mac)), "only its owner's Needs you, records and events")
    refused(c.get(f"{W}/threads/{s['private']}", headers=as_owner(mac)), "only its owner's")
    refused(c.get(f"{W}/launch", params={"only": "needs_you"}, headers=as_owner(mac)), "only its owner's")
    refused(c.post(f"{W}/needsYou:clear", json={"post": {"id": s["asked"]}}, headers=as_owner(mac)), "only reads")
    refused(c.post(f"{W}/posts", json={"thread": {"id": s["private"]}, "blocks": [{"text": {"markdown": "hi"}}]},
                   headers=as_owner(mac)), "only reads")
    # an app's, an agent's or another node's token, one bound to no machine
    for who in (env["james"], env["scene"]):
        refused(c.get(f"{W}/needsYou", headers=as_owner(who)), "only a node's token")
    unbound = make_token(env["data"], "studio2", "daemon", "agent")
    refused(c.get(f"{W}/needsYou", headers=as_owner(unbound)), "speaks for no machine yet")
    # another workspace than its machine's
    refused(c.get("/v1/workspaces/ws_2/needsYou", headers=as_owner(mac)), "in studio's workspace only")
    refused(c.get("/v1/workspaces/nobody/events", headers=as_owner(mac)), "in studio's workspace only")
    # a value it doesn't know
    r = c.get(f"{W}/needsYou", headers={**mac, "Pointman-Reads-As": "james"})
    assert (r.status_code, r.json()["error"]["code"]) == (400, "invalid_request"), r.text
    # a machine with no owner core knows: its workspace has none
    sql(env, "UPDATE workspace_members SET role = 'member' WHERE role = 'owner'")
    refused(c.get(f"{W}/needsYou", headers=as_owner(mac)), "studio has no owner core knows")
    assert kept(env) == [], "a refused read keeps nothing"


def test_the_audit_keeps_a_machines_first_read_as_its_owner_each_hour(env, monkeypatch):  # noqa: F811
    """PT-16 (shipwright, thread 4555 [28684], [28723]): James sees when, and from which machine, his Needs you and
    DMs were read: one row a clock hour for each machine's node and each of what it reads, at its first such read,
    not one for each of pm's reads, and an hour's DMs never hidden behind its Needs you."""
    c, mac = env["client"], env["mac"]
    bind(env)
    board(env)
    at = frozen(monkeypatch)
    for route in ("needsYou", "events", "needRecords", "needsYou", "events"):
        ok(c.get(f"{W}/{route}", headers=as_owner(mac)))
    ok(c.get(f"{W}/events", headers=mac))                   # the node reading as itself keeps nothing
    assert kept(env) == [("@james", {"machine": "studio", "read": r}) for r in ("Needs you", "events", "records")]
    # the hour after, each is kept again at its first read
    at[0] += 3600
    ok(c.get(f"{W}/events", headers=as_owner(mac)))
    ok(c.get(f"{W}/events", headers=as_owner(mac)))
    assert [d["read"] for _, d in kept(env)] == ["Needs you", "events", "records", "events"]
    # in James's audit, newest first: on him, with the machine
    got = ok(c.get(f"{W}/auditEvents", params={"limit": 200}, headers=env["james"]))["auditEvents"]
    read = [(a["target"]["member"]["name"], a["detail"]) for a in got if a["action"] == "node.read_as_owner"]
    assert read == [("james", {"machine": "studio", "read": r}) for r in ("events", "records", "events", "Needs you")]
