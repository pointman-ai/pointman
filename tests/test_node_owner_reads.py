"""A node reads as its machine's owner (PT-6; James, thread 4555 [28663]): with `Pointman-Reads-As: owner`, a node's
token reads its owner's Needs you, records and events, DMs among them, for `pm`'s view, with no read card. Only those
three GETs, only from a node's token bound to a machine, in that machine's workspace; the owner isn't stamped seen and
nothing is written. Without the header a node reads as it did (test_node_reads)."""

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


def refused(r, words: str) -> None:
    assert r.status_code == 403, r.text
    error = r.json()["error"]
    assert error["code"] == "forbidden" and error["message"].startswith("Pointman-Reads-As: ") \
        and words in error["message"], error


def test_a_node_reads_its_owners_needs_you_records_and_events(env, written):  # noqa: F811
    c, mac = env["client"], env["mac"]
    bind(env)                                                # mac's token speaks for studio, whose owner is James
    start = ok(c.get(f"{W}/events", headers=mac))["next"]["id"]
    s = board(env)                                           # a decision for James, and his DM with scene
    assert report(env, BUILD).status_code == 200             # a record waiting on him
    sql(env, "UPDATE members SET last_seen = 1000 WHERE handle = 'james'")
    assert c.get(f"{W}/channels", headers=mac).status_code == 200    # the node's token's last use, stamped now
    written.clear()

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
    # James isn't stamped seen, and none of it writes
    assert last_seen(env, "james") == 1000
    assert written == []

    # without the header, the node reads as itself: none of it is its own
    assert ok(c.get(f"{W}/needsYou", headers=mac)).get("items", []) == []
    refused_records = c.get(f"{W}/needRecords", headers=mac)
    assert refused_records.status_code == 403 and "people" in refused_records.text
    events = ok(c.get(f"{W}/events", params={"after": start}, headers=mac))["events"]
    assert not [e for e in events if s["private"] in str(e)]


def test_reading_as_the_owner_is_refused_anywhere_else(env):  # noqa: F811
    c, mac = env["client"], env["mac"]
    bind(env)
    s = board(env)
    # another GET, and a write (one of the three's own included)
    refused(c.get(f"{W}/channels", headers=as_owner(mac)), "only its owner's Needs you, records and events")
    refused(c.get(f"{W}/threads/{s['private']}", headers=as_owner(mac)), "only its owner's")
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
