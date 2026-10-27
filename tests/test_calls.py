"""Calls in threads (VOICE-16, docs/dev/calls.md): CallService's twelve calls and their rules. A person starts a call in
a thread they can post in, one live a thread; core posts its card and asks its machine's node (call.start). Only the
node of the call's machine reports who's in it, its captions and its end; core ends it itself when no node takes it in
30 s, its node is gone 60 s, or its node comes back without it. Every end puts the transcript on the card."""

import base64
import hashlib
import json
import os
import time

import pytest
from fastapi.testclient import TestClient

from messageboard.server import db
from messageboard.server.app import create_app
from messageboard.typed import calls
from tests.test_server import make_token
from tests.test_terminals import device, device_key, eventually, next_of, sealed_key, sign, stream
from tests.test_video_panes import APP

WS = "/v1/workspaces/ws_1"
NODE = {"t": "hello", "protocol": 2, "node": "studio-rs", "machine": "studio", "version": "0.1.0",
        "kinds": ["pane.open", "call.start"]}


@pytest.fixture
def core(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_STREAM", "1")
    with TestClient(create_app(tmp_path)) as c:
        james = make_token(tmp_path, "james", "admin")
        device(tmp_path, "james")
        k, public = device_key()
        r = c.post("/v1/me/devices", headers=james, json={"device": {"name": "iPhone", "key": public, "kind": "KIND_MOBILE"}})
        assert r.status_code == 201, r.text
        mac = make_token(tmp_path, "mac", "agent")            # studio's node
        nixos = make_token(tmp_path, "nixos", "agent")        # another machine's node
        out = {"c": c, "data": tmp_path, "james": james, "k": k, "fp": r.json()["device"]["fingerprint"], "mac": mac,
               "nixos": nixos, "rose": make_token(tmp_path, "rose", "member"),
               "cairn": make_token(tmp_path, "cairn", "member", "agent")}
        bind(out, "mac", "studio")
        bind(out, "nixos", "nixos")
        sql(out, "WITH mc AS (INSERT INTO machines (name, created_at) VALUES ('agentbox', 0) ON CONFLICT (name) DO UPDATE SET name = excluded.name RETURNING id) UPDATE members SET machine_id = (SELECT id FROM mc) WHERE handle = 'cairn'")
        yield out


def sql(core, statement, args=()):
    conn = db.connect(core["data"] / "board.db")
    try:
        rows = conn.execute(statement, args)
        return [dict(r) for r in rows.fetchall()] if rows.description else []
    finally:
        conn.close()


def bind(core, token_name, machine):
    """A node token that speaks for `machine` (node_binding.py)."""
    sql(core, "WITH mc AS (INSERT INTO machines (name, created_at) VALUES (?, 0) ON CONFLICT (name) DO UPDATE SET "
        "name = excluded.name RETURNING id) INSERT INTO node_machines (token_id, machine_id, bound_at) "
        "SELECT t.id, mc.id, ? FROM tokens t, mc WHERE t.name = ?",
        (machine, time.time(), token_name))


def ok(r, status=200) -> dict:
    assert r.status_code == status, r.text
    return r.json()


def general(core) -> str:
    return next(ch["id"]["value"] for ch in ok(core["c"].get(f"{WS}/channels", headers=core["james"]))["channels"]
                if ch.get("name") == "general")


def thread(core, who="james", channel=None) -> str:
    return ok(core["c"].post(f"{WS}/threads", headers=core[who], json={
        "channel": {"value": channel or general(core)}, "title": "Standup",
        "blocks": [{"text": {"markdown": "Today's plan"}}]}), 201)["thread"]["id"]["value"]


def start(core, thr, who="james", **more) -> dict:
    return ok(core["c"].post(f"{WS}/calls:start", headers=core[who], json={"thread": {"value": thr}, **more}))["call"]


def report(core, call, members, who="mac", status=200) -> dict:
    return ok(core["c"].post(f"{WS}/calls/{call}:report", headers=core[who], json={"members": members}), status)


def member(core, handle) -> str:
    return f"mem_{sql(core, 'SELECT id FROM members WHERE handle = ?', (handle,))[0]['id']}"


def person(core, handle, **more) -> dict:
    return {"member": {"value": member(core, handle)}, **more}


def jobs(core, kind) -> list[dict]:
    return [{**r, "params": json.loads(r["params"])}
            for r in sql(core, "SELECT *, (SELECT name FROM machines WHERE id = requests.machine_id) AS machine FROM requests WHERE kind = ? ORDER BY id", (kind,))]


def live(core, thr=None, who="james") -> dict:
    """A call started in a new thread and made live by its node's first report, with `who` joined."""
    call = start(core, thr or thread(core), machine={"value": "studio"})
    report(core, call["id"]["value"], [])
    ok(core["c"].post(f"{WS}/calls/{call['id']['value']}:join", headers=core[who]))
    return call


def test_start_posts_the_card_then_asks_the_node(core):
    c, thr = core["c"], thread(core)
    call = start(core, thr, machine={"value": "studio"}, agents=[{"handle": "@cairn"}])
    cid = call["id"]["value"]
    assert cid.startswith("call_") and call["state"] == "STATE_STARTING" and call["thread"]["value"] == thr
    assert call["machine"]["value"] == "studio" and call["startedBy"]["value"] == member(core, "james")
    assert call["agents"] == [{"value": member(core, "cairn")}] and "endedAt" not in call
    card = ok(c.get(f"{WS}/posts/{call['post']['value']}", headers=core["james"]))["post"]
    assert card["call"]["value"] == cid and card["thread"]["value"] == thr
    [job] = jobs(core, "call.start")
    assert job["machine"] == "studio" and job["params"] == {"call": cid, "workspace": "ws_1", "thread": thr,
                                                            "agents": ["cairn"], "started_by": "james",
                                                            "wait_for_people": 60}     # a person's: 60 s (VOICE-25)
    # one live call a thread: the second is refused with the live one
    r = c.post(f"{WS}/calls:start", headers=core["james"], json={"thread": {"value": thr}})
    assert r.status_code == 409 and r.json()["error"]["call"]["id"]["value"] == cid
    # the CLI, MCP and routes come from the .proto: GET answers it, as the list does
    assert ok(c.get(f"{WS}/calls/{cid}", headers=core["james"]))["call"]["id"]["value"] == cid
    listed = ok(c.get(f"{WS}/calls", params={"thread": thr, "live": "true"}, headers=core["james"]))["calls"]
    assert [x["id"]["value"] for x in listed] == [cid]
    assert ok(c.get(f"{WS}/calls", params={"live": "false"}, headers=core["james"])).get("calls", []) == []


def test_the_machine_given_else_the_first_agents_else_the_workspaces(core, monkeypatch):
    assert start(core, thread(core), machine={"value": "studio"})["machine"]["value"] == "studio"
    assert start(core, thread(core), agents=[{"handle": "@cairn"}])["machine"]["value"] == "agentbox"
    assert start(core, thread(core))["machine"]["value"] == "mac-m4"
    monkeypatch.setenv("MB_CALLS_MACHINE", "nixos")
    assert start(core, thread(core))["machine"]["value"] == "nixos"


def test_start_needs_a_thread_you_can_post_in(core):
    c, thr = core["c"], thread(core)
    ok(c.post(f"{WS}/threads/{thr}:archive", headers=core["james"]))
    r = c.post(f"{WS}/calls:start", headers=core["james"], json={"thread": {"value": thr}})
    assert r.status_code == 409 and "archived" in r.json()["error"]["message"]
    dm = ok(c.post(f"{WS}/dms:open", headers=core["james"], json={"members": [{"handle": "@cairn"}]}))
    dm_thread = thread(core, channel=dm["channel"]["id"]["value"])
    r = c.post(f"{WS}/calls:start", headers=core["rose"], json={"thread": {"value": dm_thread}})
    assert r.status_code == 404
    # an agent starts calls by the same rules as a person (VOICE-25): not in an archived thread either; and a person
    # isn't an agent to bring in
    r = c.post(f"{WS}/calls:start", headers=core["cairn"], json={"thread": {"value": thr}})
    assert r.status_code == 409 and "archived" in r.json()["error"]["message"]
    r = c.post(f"{WS}/calls:start", headers=core["james"], json={"thread": {"value": thread(core)},
                                                                "agents": [{"handle": "@rose"}]})
    assert r.status_code == 422 and "isn't an agent" in r.text


def test_only_the_calls_own_node_reports_and_its_first_report_makes_it_live(core):
    call = start(core, thread(core), machine={"value": "studio"})
    cid = call["id"]["value"]
    report(core, cid, [], who="nixos", status=403)          # a node, but not studio's
    report(core, cid, [], who="james", status=403)          # people never report
    report(core, cid, [], who="cairn", status=403)
    assert report(core, cid, [])["call"]["state"] == "STATE_LIVE"
    got = report(core, cid, [person(core, "james", muted=True), person(core, "cairn", agent=True)])["call"]
    assert [m["member"]["value"] for m in got["members"]] == [member(core, "james"), member(core, "cairn")]
    assert got["members"][0]["muted"] is True and got["members"][1]["agent"] is True
    # members are replaced each time; joined keeps everyone ever in, in the order they first were
    got = report(core, cid, [person(core, "rose")])["call"]
    assert [m["member"]["value"] for m in got["members"]] == [member(core, "rose")]
    assert [j["value"] for j in got["joined"]] == [member(core, h) for h in ("james", "cairn", "rose")]
    # no person left isn't core's to end: only the node ends a call EMPTY (shipwright [21524])
    assert report(core, cid, [])["call"]["state"] == "STATE_LIVE"
    closed = ok(core["c"].post(f"{WS}/calls/{cid}:close", headers=core["mac"], json={"reason": "END_REASON_EMPTY"}))
    assert closed["call"]["state"] == "STATE_ENDED" and closed["call"]["endReason"] == "END_REASON_EMPTY"
    assert "members" not in closed["call"]
    # an ended call takes no more reports or closes: the node takes the 409 as closed
    report(core, cid, [], status=409)
    assert core["c"].post(f"{WS}/calls/{cid}:close", headers=core["mac"],
                          json={"reason": "END_REASON_ERROR"}).status_code == 409
    # ENDED is a person's (EndCall)
    other = start(core, thread(core), machine={"value": "studio"})["id"]["value"]
    assert core["c"].post(f"{WS}/calls/{other}:close", headers=core["mac"],
                          json={"reason": "END_REASON_ENDED"}).status_code == 422


def test_join_needs_a_live_call_in_a_thread_you_can_see(core):
    c = core["c"]
    call = start(core, thread(core), machine={"value": "studio"})
    cid = call["id"]["value"]
    assert c.post(f"{WS}/calls/{cid}:join", headers=core["james"]).status_code == 409    # starting
    report(core, cid, [])
    assert ok(c.post(f"{WS}/calls/{cid}:join", headers=core["rose"]))["call"]["id"]["value"] == cid
    assert sql(core, "SELECT member_id FROM call_joins") == [{"member_id": int(member(core, "rose")[4:])}]
    # a DM's call is only for those in it
    dm = ok(c.post(f"{WS}/dms:open", headers=core["james"], json={"members": [{"handle": "@cairn"}]}))
    private = start(core, thread(core, channel=dm["channel"]["id"]["value"]), machine={"value": "studio"})
    report(core, private["id"]["value"], [])
    assert c.post(f"{WS}/calls/{private['id']['value']}:join", headers=core["rose"]).status_code == 404
    assert c.get(f"{WS}/calls/{private['id']['value']}", headers=core["rose"]).status_code == 404
    assert [x["id"]["value"] for x in ok(c.get(f"{WS}/calls", headers=core["rose"]))["calls"]] == [cid]
    # leaving lets its panes go and clears the join
    ok(c.post(f"{WS}/calls/{cid}:leave", headers=core["rose"]))
    assert sql(core, "SELECT * FROM call_joins") == []
    [left] = jobs(core, "call.member")
    assert left["params"] == {"call": cid, "member": "rose", "left": True} and left["machine"] == "studio"


def test_end_is_for_someone_in_it_or_its_starter_and_posts_the_transcript(core):
    c = core["c"]
    call = live(core)
    cid = call["id"]["value"]
    report(core, cid, [person(core, "james"), person(core, "cairn", agent=True)])
    now = time.time()
    ok(c.post(f"{WS}/calls/{cid}:caption", headers=core["mac"], json={"captions": [
        {"speaker": {"value": member(core, "james")}, "text": "Ship it tonight?", "at": stamp(now)},
        {"speaker": {"value": member(core, "cairn")}, "text": "Yes, after the tests.", "at": stamp(now + 2)}]}))
    assert c.post(f"{WS}/calls/{cid}:caption", headers=core["nixos"], json={"captions": [
        {"speaker": {"value": member(core, "james")}, "text": "x", "at": stamp(now)}]}).status_code == 403
    assert c.post(f"{WS}/calls/{cid}:end", headers=core["rose"]).status_code == 403     # neither in it nor its starter
    ended = ok(c.post(f"{WS}/calls/{cid}:end", headers=core["james"]))["call"]
    assert ended["state"] == "STATE_ENDED" and ended["endReason"] == "END_REASON_ENDED"
    assert ended["endedBy"]["value"] == member(core, "james") and ended["endedAt"]
    assert [j["value"] for j in ended["joined"]] == [member(core, "james"), member(core, "cairn")]
    [job] = jobs(core, "call.end")
    assert job["params"] == {"call": cid, "by": "james"} and job["machine"] == "studio"
    card = ok(c.get(f"{WS}/posts/{call['post']['value']}", headers=core["james"]))["post"]
    [lines] = [b["list"] for b in card["blocks"] if "list" in b]
    assert [i["title"] for i in lines["items"]] == ["James: Ship it tonight?", "Cairn: Yes, after the tests."]
    assert lines["items"][0]["who"]["value"] == member(core, "james") and lines["style"] == "STYLE_LINES"
    assert c.post(f"{WS}/calls/{cid}:end", headers=core["james"]).status_code == 409
    # captions still in flight come for a minute after the end, into the same transcript
    ok(c.post(f"{WS}/calls/{cid}:caption", headers=core["mac"], json={"captions": [
        {"speaker": {"value": member(core, "james")}, "text": "Bye!", "at": stamp(now + 5)}]}))
    card = ok(c.get(f"{WS}/posts/{call['post']['value']}", headers=core["james"]))["post"]
    [lines] = [b["list"] for b in card["blocks"] if "list" in b]
    assert [i["title"] for i in lines["items"]][-1] == "James: Bye!" and len(lines["items"]) == 3
    sql(core, "UPDATE calls SET ended_at = ended_at - 61")
    assert c.post(f"{WS}/calls/{cid}:caption", headers=core["mac"], json={"captions": [
        {"speaker": {"value": member(core, "james")}, "text": "late", "at": stamp(now)}]}).status_code == 409


def test_the_starter_ends_a_call_they_are_not_in_and_a_long_transcript_is_a_file(core, monkeypatch):
    c = core["c"]
    monkeypatch.setattr(calls, "CARD_BYTES", 2_000)
    call = live(core)
    cid = call["id"]["value"]
    now = time.time()
    words = [{"speaker": {"value": member(core, "james")}, "text": f"line {n} " + "word " * 20, "at": stamp(now + n)}
             for n in range(60)]
    ok(c.post(f"{WS}/calls/{cid}:caption", headers=core["mac"], json={"captions": words}))
    ok(c.post(f"{WS}/calls/{cid}:end", headers=core["james"]))       # started it, though its node never had them in
    card = ok(c.get(f"{WS}/posts/{call['post']['value']}", headers=core["james"]))["post"]
    [lines] = [b["list"] for b in card["blocks"] if "list" in b]
    assert 0 < len(lines["items"]) < 60 and lines["items"][-1]["title"].startswith("James: line 59 ")
    assert len(json.dumps(card)) < 64_000
    [files] = [b["files"] for b in card["blocks"] if "files" in b]
    fid = files["files"][0]["file"]["value"]
    got = ok(c.get(f"{WS}/files/{fid}", headers=core["james"]))["file"]
    assert got["name"].endswith("transcript.txt") or "transcript" in json.dumps(got)


def test_core_ends_a_call_no_node_took_and_one_whose_node_is_gone(core):
    conn = db.connect(core["data"] / "board.db")
    try:
        untaken = start(core, thread(core), machine={"value": "studio"})["id"]["value"]
        hosted = live(core)["id"]["value"]
        assert calls.tick(conn, lambda m: None) == 0
        conn.execute("UPDATE calls SET started_at = started_at - 31")
        assert calls.tick(conn, lambda m: None) == 1          # its call.start is still queued: ERROR
        assert calls.tick(conn, lambda m: time.time() - 30) == 0
        assert calls.tick(conn, lambda m: time.time() - 61) == 0   # gone since before it started: from its start
        conn.execute("UPDATE calls SET started_at = started_at - 60")
        assert calls.tick(conn, lambda m: time.time() - 61) == 1   # studio's node gone a minute: SHUTDOWN
    finally:
        conn.close()
    got = {x["id"]["value"]: x for x in ok(core["c"].get(f"{WS}/calls", headers=core["james"]))["calls"]}
    assert got[untaken]["endReason"] == "END_REASON_ERROR" and got[hosted]["endReason"] == "END_REASON_SHUTDOWN"
    [job] = [j for j in jobs(core, "call.start") if j["params"]["call"] == untaken]
    assert job["status"] == "cancelled"       # a node coming later doesn't host an ended call


def test_a_node_back_without_a_call_ends_it(core):
    kept, lost = live(core)["id"]["value"], live(core)["id"]["value"]
    waiting = start(core, thread(core), machine={"value": "studio"})["id"]["value"]   # its call.start not taken yet
    with stream(core["c"], core["mac"], {**NODE, "calls": [kept]}):
        pass
    got = {x["id"]["value"]: x for x in ok(core["c"].get(f"{WS}/calls", headers=core["james"]))["calls"]}
    assert got[kept]["state"] == "STATE_LIVE"
    assert got[lost]["state"] == "STATE_ENDED" and got[lost]["endReason"] == "END_REASON_SHUTDOWN"
    assert got[waiting]["state"] == "STATE_STARTING"
    # a node that doesn't host calls (no call.start) says nothing about them
    with stream(core["c"], core["mac"], {**NODE, "kinds": ["pane.open"]}):
        pass
    assert ok(core["c"].get(f"{WS}/calls/{kept}", headers=core["james"]))["call"]["state"] == "STATE_LIVE"


def test_show_is_for_members_and_posts_in_the_thread(core):
    c = core["c"]
    call = live(core)
    cid, thr = call["id"]["value"], call["thread"]["value"]
    chart = {"chart": {"type": "TYPE_STAT", "title": "Tests", "data": {"columns": ["value"], "rows": [[1584]]},
                       "encoding": {"y": {"field": "value"}}}}
    # joined isn't in it: only its node says who's in (a member)
    assert c.post(f"{WS}/calls/{cid}:show", headers=core["james"], json={"blocks": [chart]}).status_code == 403
    report(core, cid, [person(core, "james"), person(core, "cairn", agent=True)])
    shown = ok(c.post(f"{WS}/calls/{cid}:show", headers=core["cairn"], json={"blocks": [chart]}))["post"]
    assert shown["call"]["value"] == cid and shown["thread"]["value"] == thr
    assert shown["blocks"][0]["text"]["markdown"] == "Shown in the call by Cairn" and "chart" in shown["blocks"][1]
    [job] = jobs(core, "call.show")
    assert job["params"]["call"] == cid and job["params"]["post"] == shown["id"]["value"] and job["params"]["by"] == "cairn"
    assert job["params"]["blocks"][0]["chart"]["title"] == "Tests"
    mine = ok(c.post(f"{WS}/calls/{cid}:show", headers=core["james"], json={"blocks": [chart], "text": "Look"}))["post"]
    assert c.post(f"{WS}/calls/{cid}:show", headers=core["james"],
                  json={"blocks": [chart], "text": "/despawn cairn"}).status_code == 422
    assert mine["blocks"][0]["text"]["markdown"] == "Look"


def test_mute_hand_and_invite_from_someone_in_the_call(core):
    c = core["c"]
    call = live(core)
    cid = call["id"]["value"]
    report(core, cid, [person(core, "james")])
    me = member(core, "james")
    assert c.patch(f"{WS}/calls/{cid}/members/{member(core, 'rose')}", headers=core["james"],
                   json={"muted": True}).status_code == 403              # only your own
    got = ok(c.patch(f"{WS}/calls/{cid}/members/{me}", headers=core["james"], json={"muted": True, "hand": True}))
    assert got["call"]["members"][0]["muted"] is True and got["call"]["members"][0]["hand"] is True
    [job] = jobs(core, "call.member")
    assert job["params"] == {"call": cid, "member": "james", "muted": True, "hand": True}
    assert c.patch(f"{WS}/calls/{cid}/members/{member(core, 'rose')}", headers=core["rose"],
                   json={"muted": True}).status_code == 409              # not in it
    got = ok(c.post(f"{WS}/calls/{cid}:invite", headers=core["james"], json={"agents": [{"handle": "@cairn"}]}))
    assert got["call"]["agents"] == [{"value": member(core, "cairn")}]
    [job] = jobs(core, "call.invite")
    assert job["params"] == {"call": cid, "agents": ["cairn"]}
    assert c.post(f"{WS}/calls/{cid}:invite", headers=core["rose"],
                  json={"agents": [{"handle": "@cairn"}]}).status_code == 409


def call_open(core, cid, **over):
    key, _ = sealed_key("studio", "call")
    body = {"call": {"value": cid}, "machine": {"value": "studio"}, "target": {"call": cid}, "sealedKey": key,
            "openId": "open_" + os.urandom(8).hex()}
    body.update(over)
    asked = {"op": "pane.open", "call": cid, "target": {"call": cid}, "open_id": body["openId"],
             "sealed_key_sha256": hashlib.sha256(base64.b64decode(body["sealedKey"])).hexdigest()}
    return body, asked


def test_a_call_pane_opens_for_a_person_who_joined_on_its_machine(core):
    c = core["c"]
    with stream(c, core["mac"], NODE) as node, stream(c, core["james"], APP):
        call = start(core, thread(core), machine={"value": "studio"})
        cid = call["id"]["value"]
        next_of(node, "command")                                         # its call.start
        body, asked = call_open(core, cid)
        signed = sign(core["k"], core["fp"], **asked)
        assert c.post(f"{WS}/panes", headers=core["james"], json={**body, "signed": signed}).status_code == 409  # starting
        report(core, cid, [])
        r = c.post(f"{WS}/panes", headers=core["james"], json={**body, "signed": signed})
        assert r.status_code == 403 and "join" in r.text                   # not joined
        ok(c.post(f"{WS}/calls/{cid}:join", headers=core["james"]))
        wrong, wrong_asked = call_open(core, cid, machine={"value": "nixos"})
        assert c.post(f"{WS}/panes", headers=core["james"],
                      json={**wrong, "signed": sign(core["k"], core["fp"], **wrong_asked)}).status_code == 409
        other = sign(core["k"], core["fp"], **{**asked, "call": "call_999"})
        assert c.post(f"{WS}/panes", headers=core["james"], json={**body, "signed": other}).status_code == 403
        pane = ok(c.post(f"{WS}/panes", headers=core["james"], json={**body, "signed": signed}), 201)["pane"]
        assert pane["format"] == "PANE_FORMAT_CALL" and pane["machine"]["value"] == "studio"
        opened = next_of(node, "command")
        assert opened["kind"] == "pane.open" and opened["params"]["call"] == cid
        assert "extension" not in opened["params"] and opened["params"]["target"] == {"call": cid}
        assert opened["params"]["viewer"] == {"person": "james"} and opened["params"]["sealed_key"] == body["sealedKey"]


def test_post_call_and_the_list_page(core):
    c = core["c"]
    ids = [start(core, thread(core), machine={"value": "studio"})["id"]["value"] for _ in range(3)]
    page = ok(c.get(f"{WS}/calls", params={"limit": 2}, headers=core["james"]))
    assert [x["id"]["value"] for x in page["calls"]] == ids[::-1][:2]
    rest = ok(c.get(f"{WS}/calls", params={"limit": 2, "after": page["page"]["next"]}, headers=core["james"]))
    assert [x["id"]["value"] for x in rest["calls"]] == ids[:1] and "next" not in rest.get("page", {})
    # its node lists its own machine's calls
    assert len(ok(c.get(f"{WS}/calls", headers=core["mac"]))["calls"]) == 3


def stamp(t: float) -> str:
    return time.strftime("%Y-%m-%dT%H:%M:%S", time.gmtime(t)) + f".{int(t % 1 * 1000):03d}Z"


def test_a_node_back_claims_its_call_panes_by_their_call(core):
    """A core restart or a dropped stream mid-call keeps its people in (shipwright [21534]): a node back on the stream
    claims each call pane by its call, kept while the call is live there and its person still joined."""
    c = core["c"]
    relay = c.app.state.ctx.streams.panes
    with stream(c, core["james"], APP):
        with stream(c, core["mac"], NODE) as node:
            call = start(core, thread(core), machine={"value": "studio"})
            cid = call["id"]["value"]
            report(core, cid, [])
            ok(c.post(f"{WS}/calls/{cid}:join", headers=core["james"]))
            body, asked = call_open(core, cid)
            pid = ok(c.post(f"{WS}/panes", headers=core["james"],
                            json={**body, "signed": sign(core["k"], core["fp"], **asked)}), 201)["pane"]["id"]["value"]
            assert next_of(node, "command")["kind"] == "call.start" and next_of(node, "command")["kind"] == "pane.open"
        eventually(lambda: relay.live[int(pid[5:])].away is not None)
        held = {"id": pid, "call": cid, "target": {"call": cid}, "person": "james"}
        with stream(c, core["mac"], {**NODE, "calls": [cid]}) as node:
            node.send_json({"t": "pane_ctl", "op": "resume", "panes": [held, {**held, "call": "call_999"}]})
            assert next_of(node, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "close", "reason": "not held"}
            eventually(lambda: relay.live[int(pid[5:])].away is None)
        ok(c.post(f"{WS}/calls/{cid}:leave", headers=core["james"]))     # left: its pane isn't theirs to keep
        with stream(c, core["mac"], {**NODE, "calls": [cid]}) as node:
            node.send_json({"t": "pane_ctl", "op": "resume", "panes": [held]})
            assert next_of(node, "pane_ctl") == {"t": "pane_ctl", "id": pid, "op": "close", "reason": "not held"}
