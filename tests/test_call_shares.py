"""Shares in a call (VOICE-32, docs/dev/call-video.md): a person in a live call shares their camera, a screen or window,
or a video pane of theirs; core keeps who shares what and when, never a frame. One camera and one screen each and 4
panes a call; each share's `no` is new in its call; core asks the call's node (call.share, call.unshare) and the node
reports its first frame or its end. A share ends when its person stops it, leaves or closes their call pane, when the
pane it shows closes, when the call ends, and when the node says; the card keeps its span."""

import time

from messageboard.server import db, panes
from messageboard.typed import calls
from tests.test_calls import (WS, core, jobs, live, member, ok, person, report, sql, start,  # noqa: F401  (core is a fixture)
                              stamp, thread)


def share(core, cid, kind, title="MacBook Pro Camera", who="james", status=200, **more):  # noqa: F811
    r = core["c"].post(f"{WS}/calls/{cid}/shares:start", headers=core[who],
                       json={"kind": f"KIND_{kind.upper()}", "title": title, **more})
    assert r.status_code == status, r.text
    return r.json()


def stop(core, cid, sid, who="james", status=200):  # noqa: F811
    r = core["c"].post(f"{WS}/calls/{cid}/shares:stop", headers=core[who], json={"share": {"value": sid}})
    assert r.status_code == status, r.text
    return r.json()


def node_says(core, cid, sid, who="mac", status=200, **body):  # noqa: F811
    r = core["c"].post(f"{WS}/calls/{cid}/shares:report", headers=core[who], json={"share": {"value": sid}, **body})
    assert r.status_code == status, r.text
    return r.json()


def in_call(core, *handles) -> str:  # noqa: F811
    """A live call james joined, its node reporting `handles` in it (their call panes attached)."""
    cid = live(core)["id"]["value"]
    for h in handles[1:]:
        ok(core["c"].post(f"{WS}/calls/{cid}:join", headers=core[h]))
    report(core, cid, [person(core, h) for h in handles])
    return cid


def pane(core, handle="james", fmt="video", target="{}", key=None, closed=None) -> int:  # noqa: F811
    """A pane of theirs as core records it (panes.open_pane's row): a video pane by default."""
    [r] = sql(core, """WITH mc AS (INSERT INTO machines (name, created_at) VALUES ('studio', 0) ON CONFLICT (name) DO UPDATE SET name = excluded.name RETURNING id) INSERT INTO panes (workspace_id, member_id, machine_id, extension, pane, target, key, opened_at,
                                          format, closed_at)
                       SELECT 1, id, (SELECT id FROM mc), 'cams', 'camera', ?, ?, ?, ?, ? FROM members WHERE handle = ?
                       RETURNING id""", (target, key or f"cams/camera/{time.time()}", time.time(), fmt, closed, handle))
    return r["id"]


def close(core, pid: int) -> None:  # noqa: F811
    conn = db.connect(core["data"] / "board.db")
    try:
        panes.record_close(conn, pid, "closed")
    finally:
        conn.close()


def get(core, cid) -> dict:  # noqa: F811
    return ok(core["c"].get(f"{WS}/calls/{cid}", headers=core["james"]))["call"]


def test_a_person_in_the_call_shares_and_core_asks_its_node(core):  # noqa: F811
    cid = in_call(core, "james")
    got = share(core, cid, "camera")
    cam = got["share"]
    assert cam["id"]["value"].startswith("share_") and cam["no"] == 1 and cam["kind"] == "KIND_CAMERA"
    assert cam["member"]["value"] == member(core, "james") and cam["title"] == "MacBook Pro Camera" and cam["startedAt"]
    assert "liveAt" not in cam and "endedAt" not in cam and "pane" not in cam
    assert got["call"]["shares"] == [cam]
    [job] = jobs(core, "call.share")
    assert job["machine"] == "studio" and job["params"] == {"call": cid, "share": cam["id"]["value"], "no": 1,
                                                            "member": "james", "kind": "camera",
                                                            "title": "MacBook Pro Camera"}
    [audit] = sql(core, "SELECT * FROM audit WHERE action = 'call.share'")
    assert audit["target"] == cam["id"]["value"]
    # one camera and one screen each: a second camera is refused with the one there
    scr = share(core, cid, "screen", "Display 1")["share"]
    assert scr["no"] == 2 and scr["kind"] == "KIND_SCREEN"
    r = share(core, cid, "camera", "Studio Display Camera", status=409)
    assert r["error"]["share"]["id"] == cam["id"]
    # the node's first frame makes it live, once
    first = node_says(core, cid, cam["id"]["value"], liveAt=stamp(time.time()))["call"]["shares"][0]["liveAt"]
    again = node_says(core, cid, cam["id"]["value"], liveAt=stamp(time.time() + 5))["call"]["shares"][0]["liveAt"]
    assert again == first
    # its person stops it: the node drops its frames (call.unshare), and a new one takes the next number
    shares = stop(core, cid, cam["id"]["value"])["call"]["shares"]
    assert [s["id"] for s in shares] == [scr["id"]]                    # the live ones while it's live
    [job] = jobs(core, "call.unshare")
    assert job["params"] == {"call": cid, "share": cam["id"]["value"]}
    stop(core, cid, cam["id"]["value"])                                # stopped already: as it was
    assert len(jobs(core, "call.unshare")) == 1
    cam2 = share(core, cid, "camera", "Studio Display Camera")["share"]
    assert cam2["no"] == 3
    # every one once it has ended, each with why
    ok(core["c"].post(f"{WS}/calls/{cid}:end", headers=core["james"]))
    ended = get(core, cid)["shares"]
    assert [(s["no"], s["endReason"]) for s in ended] == [
        (1, "END_REASON_STOPPED"), (2, "END_REASON_CALL_ENDED"), (3, "END_REASON_CALL_ENDED")]
    assert all(s["endedAt"] for s in ended)
    assert len(jobs(core, "call.unshare")) == 1                       # the call's end ends them on the node too
    share(core, cid, "camera", status=409)                            # an ended call takes none


def test_only_a_person_in_the_live_call_shares(core):  # noqa: F811
    c = core["c"]
    starting = start(core, thread(core), machine={"value": "studio"})["id"]["value"]
    assert share(core, starting, "camera", status=409)["error"]["message"].startswith("this call isn't live")
    cid = live(core)["id"]["value"]
    share(core, cid, "camera", status=409)                            # joined, but its node hasn't them in it yet
    report(core, cid, [person(core, "james")])
    share(core, cid, "camera", who="rose", status=409)                # not in it
    share(core, cid, "camera", who="cairn", status=403)               # agents don't share in v1
    share(core, cid, "camera", who="mac", status=403)                 # nor a node
    share(core, cid, "camera", title="   ", status=422)
    share(core, cid, "camera", pane={"value": f"pane_{pane(core)}"}, status=422)    # a pane only with KIND_PANE
    share(core, cid, "pane", "Studio camera", status=422)              # and KIND_PANE names one
    sid = share(core, cid, "camera")["share"]["id"]["value"]
    ok(c.post(f"{WS}/calls/{cid}:join", headers=core["rose"]))
    report(core, cid, [person(core, "james"), person(core, "rose")])
    stop(core, cid, sid, who="rose", status=403)                      # only whoever shares it stops it
    stop(core, cid, "share_999999", status=404)
    rose = share(core, cid, "camera", who="rose")["share"]             # one camera each, not one a call
    assert rose["no"] == 2


def test_a_video_pane_of_yours_once_and_four_a_call(core):  # noqa: F811
    cid = in_call(core, "james", "rose")
    mine = pane(core)
    shown = share(core, cid, "pane", "Studio camera", pane={"value": f"pane_{mine}"})["share"]
    assert shown["kind"] == "KIND_PANE" and shown["pane"]["value"] == f"pane_{mine}"
    assert share(core, cid, "pane", "Studio camera", pane={"value": f"pane_{mine}"}, status=409)["error"]["share"]["id"] \
        == shown["id"]                                                  # each pane once
    share(core, cid, "pane", "Rose's", pane={"value": f"pane_{pane(core, 'rose')}"}, status=404)   # someone else's
    share(core, cid, "pane", "Shut", pane={"value": f"pane_{pane(core, closed=time.time())}"}, status=409)
    share(core, cid, "pane", "A shell", pane={"value": f"pane_{pane(core, fmt=None)}"}, status=422)  # not video
    for n in range(3):
        share(core, cid, "pane", f"Camera {n}", who="rose", pane={"value": f"pane_{pane(core, 'rose')}"})
    full = share(core, cid, "pane", "A fifth", pane={"value": f"pane_{pane(core)}"}, status=409)["error"]
    assert len(full["shares"]) == 4 and full["message"].startswith("a call shows at most 4 panes")
    # its pane closing ends it, and the node drops it
    close(core, mine)
    assert shown["id"] not in [s["id"] for s in get(core, cid)["shares"]]     # only live ones while the call is
    assert sql(core, "SELECT end_reason FROM call_shares WHERE id = ?",
               (int(shown["id"]["value"][6:]),))[0]["end_reason"] == "pane_closed"
    assert [j["params"]["share"] for j in jobs(core, "call.unshare")] == [shown["id"]["value"]]
    share(core, cid, "pane", "A fifth", pane={"value": f"pane_{pane(core)}"})   # room again


def test_shares_end_when_their_person_goes_and_when_the_node_says(core):  # noqa: F811
    c = core["c"]
    cid = in_call(core, "james", "rose")
    james = share(core, cid, "screen", "Display 1")["share"]["id"]["value"]
    rose = share(core, cid, "camera", who="rose")["share"]["id"]["value"]
    # leaving ends theirs
    ok(c.post(f"{WS}/calls/{cid}:leave", headers=core["james"]))
    assert [s["id"]["value"] for s in get(core, cid)["shares"]] == [rose]
    # its node no longer reporting someone in it ends theirs
    report(core, cid, [person(core, "james")])
    assert get(core, cid).get("shares", []) == []
    assert sorted(j["params"]["share"] for j in jobs(core, "call.unshare")) == sorted([james, rose])
    reasons = {f"share_{r['id']}": r["end_reason"] for r in sql(core, "SELECT id, end_reason FROM call_shares")}
    assert reasons == {james: "left", rose: "left"}
    # their call pane closing ends theirs, once no other of theirs is in the call
    ok(c.post(f"{WS}/calls/{cid}:join", headers=core["james"]))
    cam = share(core, cid, "camera")["share"]["id"]["value"]
    key, target = panes.key_of("", "", {"call": cid}), panes.compact({"call": cid})
    mac, phone = (pane(core, fmt="call", target=target, key=key) for _ in range(2))
    close(core, mac)
    assert [s["id"]["value"] for s in get(core, cid)["shares"]] == [cam]    # the phone's is still in it
    close(core, phone)
    assert get(core, cid).get("shares", []) == []
    # the node: no frame in 15 s (or its device stopped): ended, with no call.unshare (it ended it)
    scr = share(core, cid, "screen", "Display 1")["share"]["id"]["value"]
    unshares = len(jobs(core, "call.unshare"))
    node_says(core, cid, scr, who="nixos", ended=True, status=403)     # only the call's node
    node_says(core, cid, scr, who="james", ended=True, status=403)
    node_says(core, cid, scr, status=422)                              # live_at or ended
    node_says(core, cid, "share_999999", ended=True, status=404)
    assert node_says(core, cid, scr, ended=True)["call"].get("shares", []) == []
    assert len(jobs(core, "call.unshare")) == unshares
    node_says(core, cid, scr, liveAt=stamp(time.time()))               # a late first frame: it stays ended
    [row] = sql(core, "SELECT * FROM call_shares WHERE id = ?", (int(scr[6:]),))
    assert row["end_reason"] == "no_frames" and row["live_at"] is None
    ok(c.post(f"{WS}/calls/{cid}:end", headers=core["james"]))
    node_says(core, cid, scr, ended=True, status=409)


def test_the_card_keeps_each_shares_span_never_an_image(core):  # noqa: F811
    c = core["c"]
    call = live(core)
    cid = call["id"]["value"]
    report(core, cid, [person(core, "james")])
    now = time.time()
    ok(c.post(f"{WS}/calls/{cid}:caption", headers=core["mac"], json={"captions": [
        {"speaker": {"value": member(core, "james")}, "text": "Look at this", "at": stamp(now)}]}))
    scr = share(core, cid, "screen", "Display 1")["share"]["id"]["value"]
    share(core, cid, "camera")                                          # never live: not on the card
    node_says(core, cid, scr, liveAt=stamp(now))
    sql(core, "UPDATE call_shares SET live_at = ?, started_at = ? WHERE id = ?", (now + 1, now, int(scr[6:])))
    ok(c.post(f"{WS}/calls/{cid}:end", headers=core["james"]))
    sql(core, "UPDATE call_shares SET ended_at = ? WHERE id = ?", (now + 421, int(scr[6:])))
    conn = db.connect(core["data"] / "board.db")
    try:
        calls.transcript(conn, int(cid[5:]))
        items, lines = calls.transcript_items(conn, int(cid[5:]))
    finally:
        conn.close()
    card = ok(c.get(f"{WS}/posts/{call['post']['value']}", headers=core["james"]))["post"]
    [shown] = [b["list"] for b in card["blocks"] if "list" in b]
    assert [(i["title"], i.get("subtitle")) for i in shown["items"]] == [
        ("James: Look at this", None), ("James shared their screen (Display 1)", "7 min")]
    assert shown["items"][1]["who"]["value"] == member(core, "james") and shown["items"][1]["id"] == f"share_{scr[6:]}"
    until = time.strftime("%H:%M:%S", time.gmtime(now + 421))
    assert lines[1] == ("", now + 1, f"James shared their screen (Display 1) until {until}")
    assert not any("image" in b for b in card["blocks"])


def test_span_words():
    assert [calls.span(s) for s in (0, 40, 89, 420, 3600, 3900, -3)] == [
        "0 s", "40 s", "1 min", "7 min", "1 h", "1 h 5 min", "0 s"]
