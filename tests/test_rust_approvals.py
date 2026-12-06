"""ListApprovals answers the same on both cores (MB-1071): with MB_TEST_CORE=rust, each list here is the Rust core's
and is checked against Python's for the same request on the same database (every card's field, its hash, Linked).
A list holding a card Python changes as it reads it (one to expire, or an approved one, whose token is in Python's
memory) is Python's on both."""

import httpx
import pytest

from messageboard.server import approvals, db
from tests import both_cores
from tests.test_approvals import ASK, ASKER, READ, james_device, signed
from tests.test_dependencies import index, world  # noqa: F401  (fixtures)
from tests.test_profile_upgrades import land, loupe
from tests.test_rust_attention import ms
from tests.test_terminals import core  # noqa: F401  (a fixture)
from tests.test_typed_approvals import CARD, ok

W = "/v1/workspaces/ws_1"


def listed(c, who, query: str = "", core: str = "rust") -> list[dict]:
    """The caller's cards (`?state=…` in `query`), from `core` on the Rust run, and the same as Python's answer."""
    r = c.get(f"{W}/approvals{query}", headers=who)
    got = ok(r)
    if both_cores.LIVE:
        (live,) = both_cores.LIVE.values()
        assert r.headers["x-pointman-core"] == core, query
        python = httpx.get(f"{live.python.url}{W}/approvals{query}", headers=who)
        assert python.headers["x-pointman-core"] == "python"
        assert alike(got) == alike(python.json()), query
    return got.get("approvals", [])


def alike(answer: dict) -> dict:
    """An answer with its times to the millisecond (rust-core.md, "Not the same yet"), and a linked machine never
    heard from without its `online`: Python counts its node on the stream from memory, Rust by the heartbeat such a
    node sends every 30 s, which the tests' fake nodes don't."""
    answer = ms(answer)
    for m in answer.get("linked", {}).get("machines", []):
        if "lastSeenAt" not in m:
            m.pop("online", None)
    return answer


def sql(data, statement: str, args=()) -> None:
    cx = db.connect(data / "board.db")
    try:
        cx.execute(statement, args)
    finally:
        cx.close()


@pytest.mark.both_cores
def test_command_and_read_cards_on_both_cores(core):  # noqa: F811
    c, mac, james = core["c"], core["mac"], core["james"]
    a = ok(c.post("/v1/node/approvals", headers=mac, json=CARD), 201)
    b = ok(c.post("/v1/node/approvals", headers=mac, json=ASK), 201)
    ok(c.post(f"{W}/approvals/{b['id']}:deny", headers=james))
    r = ok(c.post("/v1/node/approvals", headers=mac, json={**READ, "asker": ASKER, "summary": "pm läuft — ✓"}), 201)
    # a card that ran calls, then was done, carries them
    sql(core["data"], "UPDATE approvals SET state = 'done', approved_at = ?, ends_at = ?, calls = ? WHERE id = ?",
        (db.now() - 5, db.now() - 1, db.dumps([{"method": "POST", "path": f"{W}/mcp-servers", "status": 201,
                                                "at": db.now() - 3}]), int(a["id"][4:])))
    every = listed(c, james)
    assert [x["id"] for x in every] == [r["id"], b["id"], a["id"]]
    assert [x["requestSha256"] for x in every] == [r["request_sha256"], b["request_sha256"], a["request_sha256"]]
    assert every[0]["asker"] == ASKER and every[0]["lasts"] == "43200s" and every[2]["calls"][0]["status"] == 201
    assert [x["id"] for x in listed(c, james, "?state=pending")] == [r["id"]]
    assert [x["id"] for x in listed(c, james, "?state=STATE_DENIED")] == [b["id"]]
    assert listed(c, james, "?state=STATE_EXPIRED") == []
    assert listed(c, core["editor"]) == []          # another person's cards are none of theirs
    for query, status in (("?state=maybe", 400), ("?state=9", 422)):
        r = c.get(f"{W}/approvals{query}", headers=james)
        assert r.status_code == status, r.text
        if both_cores.LIVE:
            (live,) = both_cores.LIVE.values()
            python = httpx.get(f"{live.python.url}{W}/approvals{query}", headers=james)   # (in buffa's words)
            assert (python.status_code, python.json()["error"]["code"]) == (status, r.json()["error"]["code"])


@pytest.mark.both_cores
def test_a_card_python_changes_as_it_lists_goes_to_python(core):  # noqa: F811
    c, mac, james = core["c"], core["mac"], core["james"]
    k, fp = james_device(core)
    a = ok(c.post("/v1/node/approvals", headers=mac, json=ASK), 201)
    sql(core["data"], "UPDATE approvals SET expires_at = ? WHERE id = ?", (db.now() - 1, int(a["id"][4:])))
    [got] = listed(c, james, core="python")                    # expired as it's read, by Python
    assert got["state"] == "STATE_EXPIRED"
    assert listed(c, james)[0]["state"] == "STATE_EXPIRED"     # then a read again
    b = ok(c.post("/v1/node/approvals", headers=mac, json=ASK), 201)
    ok(c.post(f"{W}/approvals/{b['id']}:approve", headers=james, json=signed(k, fp, b)))
    assert listed(c, james, core="python")[0]["state"] == "STATE_APPROVED"
    approvals._live.pop(int(b["id"][4:]))                      # as after a restart: done once read
    assert listed(c, james, core="python")[0]["state"] == "STATE_DONE"
    assert listed(c, james)[0]["state"] == "STATE_DONE"


@pytest.mark.both_cores
def test_setup_and_upgrade_cards_on_both_cores(world):  # noqa: F811
    w = world
    from tests.test_agent_profiles import say

    say(w.c, w.james, w.ch, "/spawn ux2 --profile loupe\nReview the settings screen.")
    land(w.data, loupe(rules='["Bash(xcodebuild:*)", "Bash(npm:*)"]'))
    cards = listed(w.c, w.james, "?state=pending")
    assert sorted(x["kind"] for x in cards) == ["KIND_SETUP", "KIND_UPGRADE"]
    setup = next(x for x in cards if x["kind"] == "KIND_SETUP")
    assert setup["setup"]["agent"]["name"] == "ux2" and setup["plan"][0]["body"] == {"nodes": [{"name": "studio"}]}
