"""Terminals from the apps (terminals.py, docs/dev/terminals.md; MB-259, core's part MB-264): a blocked
pane's question becomes a card an owner answers with a tap, and a terminal's sealed frames are relayed
by id between the opener's apps and the node that holds it, never opened, kept or logged."""

import base64
import json
import logging
import os
import time
from contextlib import contextmanager

import pytest
from cryptography.hazmat.primitives.asymmetric.x25519 import X25519PrivateKey
from fastapi.testclient import TestClient

from messageboard.agent import vault as agent_vault
from messageboard.server import db, terminals
from messageboard.server.app import create_app
from tests.test_server import make_token

NODE = {"t": "hello", "protocol": 1, "node": "studio-rs", "machine": "studio", "version": "0.1.0",
        "kinds": ["terminal.open", "session.answer"]}
APP = {"t": "hello", "protocol": 1, "kind": "app", "app": "iPhone", "version": "2.0"}
OPTIONS = [{"key": "1", "label": "Yes"}, {"key": "2", "label": "Yes, and don't ask again"}, {"key": "3", "label": "No"}]


@pytest.fixture
def core(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_STREAM", "1")
    with TestClient(create_app(tmp_path)) as c:
        mac = make_token(tmp_path, "mac", "agent")
        james = make_token(tmp_path, "james", "admin")            # the first person: the workspace's owner
        editor = make_token(tmp_path, "editor", "member", "human")
        scene = make_token(tmp_path, "scene", "member", "agent")
        general = next(ch["id"] for ch in c.get("/v1/workspaces/ws_1/channels", headers=james).json()
                       if ch["name"] == "general")
        thread = c.post(f"/v1/workspaces/ws_1/channels/{general}/threads", headers=james,
                        json={"title": "Loft", "text": "@scene relight the loft"}).json()["id"]
        n = int(thread[4:])
        # scene's resident session on studio, as the node reports it
        assert c.post("/api/agent/resident", headers=mac, json={"machine": "studio", "sessions": [
            {"handle": "scene", "thread": n, "state": "blocked"}]}).status_code == 200
        yield {"c": c, "mac": mac, "james": james, "editor": editor, "scene": scene, "thread": thread, "n": n,
               "data": tmp_path}


@pytest.fixture
def fast(monkeypatch):
    """Terminals idle, and apps gone, in a moment (before core starts, so its sweep runs at this pace)."""
    monkeypatch.setattr(terminals, "SWEEP_SECONDS", 0.05)
    monkeypatch.setattr(terminals, "IDLE_SECONDS", 1.0)
    monkeypatch.setattr(terminals, "APP_GRACE_SECONDS", 0.2)


@contextmanager
def stream(c, headers, hello):
    with c.websocket_connect("/v1/stream", headers=headers) as ws:
        ws.send_json(hello)
        assert ws.receive_json()["t"] == "welcome"
        yield ws


def next_of(ws, *kinds, limit=100):
    """The next frame of these types (events, replies and the rest pass by)."""
    for _ in range(limit):
        m = ws.receive_json()
        if m["t"] in kinds:
            return m
    raise AssertionError(f"no {kinds}")


def event(ws, kind, limit=100):
    for _ in range(limit):
        m = ws.receive_json()
        if m["t"] == "event" and m["type"] == kind:
            return m
    raise AssertionError(f"no {kind} event")


def rows(core, sql, args=()):
    cx = db.connect(core["data"] / "board.db")
    try:
        return [dict(r) for r in cx.execute(sql, args).fetchall()]
    finally:
        cx.close()


def eventually(check, seconds=5):
    """check() true within a few seconds (core records a close just after it tells both sides)."""
    deadline = time.time() + seconds
    while not check() and time.time() < deadline:
        time.sleep(0.05)
    assert check()


def ask(core, **over):
    body = {"handle": "scene", "thread": core["n"], "pane": "w1:p2", "kind": "permission",
            "text": "Bash command\n  rm -rf build\nDo you want to proceed? (cc @editor)", "options": OPTIONS, **over}
    return core["c"].post("/v1/node/questions", headers=core["mac"], json=body)


def sealed_key() -> tuple[str, X25519PrivateKey]:
    """A fresh 32-byte key sealed to a machine's key as the apps seal it: the vault's v1, secret 0."""
    machine = X25519PrivateKey.generate()
    public = base64.b64encode(machine.public_key().public_bytes_raw()).decode()
    return agent_vault.seal(os.urandom(32), public, 0), machine


def test_a_blocked_pane_becomes_a_card_an_owner_answers(core):
    c, james = core["c"], core["james"]
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as app:
        r = ask(core)
        assert r.status_code == 200, r.text
        made = r.json()
        assert made["id"].startswith("q_") and made["post"].startswith("post_") and made["state"] == "open"
        card = event(app, "post.created")["data"]["post"]
        assert card["id"] == made["post"] and card["kind"] == "question" and card["author"]["handle"] == "scene"
        assert card["question"] == {"id": made["id"], "text": "Bash command\n  rm -rf build\nDo you want to proceed? "
                                    "(cc @editor)", "kind": "permission", "options": OPTIONS, "state": "open",
                                    "answered_by": None, "answer": None, "answered_at": None}
        assert card["mentions"] == []                      # the pane's words mention no one
        assert "rm -rf build" in card["text"] and "3. No" in card["text"]
        assert ask(core).json()["id"] == made["id"]        # the same again (a reconnect): the same card
        posts = c.get(f"/v1/workspaces/ws_1/threads/{core['thread']}/posts", headers=james).json()["items"]
        assert [p["question"]["id"] for p in posts if p["question"]] == [made["id"]]
        assert c.get(f"/v1/workspaces/ws_1/questions/{made['id']}", headers=james).json()["state"] == "open"

        url = f"/v1/workspaces/ws_1/questions/{made['id']}/answer"
        for who in (core["editor"], core["scene"], core["mac"]):     # not an owner: another person, an agent, a node
            assert c.post(url, headers=who, json={"key": "1"}).status_code in (403, 404)
        assert c.post(url, headers=core["editor"], json={"key": "1"}).json()["error"]["code"] == "forbidden"
        assert c.post(url, headers=james, json={"key": "9"}).status_code == 400
        r = c.post(url, headers=james, json={"key": "1"})
        assert r.status_code == 200, r.text
        q = r.json()
        assert q["state"] == "answered" and q["answered_by"] == "james" and q["answer"] == "1" and q["answered_at"]
        cmd = next_of(node, "command")
        assert cmd["kind"] == "session.answer" and cmd["machine"] == "studio"
        assert cmd["params"] == {"question": made["id"], "handle": "scene", "thread": core["n"], "pane": "w1:p2",
                                 "key": "1"}
        e = event(app, "question.updated")
        assert e["data"]["question"]["state"] == "answered" and e["data"]["post_id"] == made["post"]
        assert e["data"]["thread"] == core["thread"] and e["data"]["post"]["question"]["answer"] == "1"
        assert c.post(url, headers=james, json={"key": "1"}).status_code == 409       # once
        # the pane moves on once the key's typed: it stays answered
        r = c.patch(f"/v1/node/questions/{made['id']}", headers=core["mac"], json={"state": "gone"})
        assert r.status_code == 200 and r.json()["state"] == "answered"
    answered = rows(core, "SELECT action, target, detail FROM audit WHERE action = 'question.answered'")
    assert [(r["action"], r["target"]) for r in answered] == [("question.answered", made["id"])]
    assert json.loads(answered[0]["detail"]) == {"machine": "studio", "kind": "permission",
                                             "target": f"@scene in {core['thread']}", "key": "1"}
    # nobody sees it among the workspace's jobs
    assert all(not j["kind"].startswith(("session.", "terminal."))
               for j in c.get("/v1/workspaces/ws_1/jobs", headers=james).json()["items"])


def test_a_failed_answer_reopens_the_card_and_a_moved_on_pane_ends_it(core):
    c, james = core["c"], core["james"]
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as app:
        qid = ask(core).json()["id"]
        c.post(f"/v1/workspaces/ws_1/questions/{qid}/answer", headers=james, json={"key": "3"})
        cmd = next_of(node, "command")
        node.send_json({"t": "call", "id": 1, "method": "PATCH", "path": f"/v1/node/requests/{cmd['id']}",
                        "body": {"status": "failed", "message": "the pane wasn't waiting any more"}})
        assert next_of(node, "reply")["status"] == 200
        q = c.get(f"/v1/workspaces/ws_1/questions/{qid}", headers=james).json()
        assert q["state"] == "open" and q["answered_by"] is None and q["answer"] is None
        # a different question from the same pane replaces it
        other = ask(core, kind="question", text="Which bucket?", options=[{"key": "a", "label": "eu"}]).json()["id"]
        assert other != qid
        assert c.get(f"/v1/workspaces/ws_1/questions/{qid}", headers=james).json()["state"] == "gone"
        r = c.patch(f"/v1/node/questions/{other}", headers=core["mac"], json={"state": "gone"})
        assert r.json()["state"] == "gone"
        # each change is an event, with the question as it is when the app reads it
        while (e := event(app, "question.updated")["data"]["question"])["id"] != other:
            pass
        assert e["state"] == "gone"
        assert c.post(f"/v1/workspaces/ws_1/questions/{other}/answer", headers=james,
                      json={"key": "a"}).status_code == 409


def test_a_question_is_checked_against_the_node_and_its_machine(core):
    c = core["c"]
    assert ask(core, handle="nobody").status_code == 404
    assert ask(core, thread=999999).status_code == 404
    assert ask(core, options=[{"key": "1", "label": "a"}, {"key": "1", "label": "b"}]).status_code == 400
    # an app or an agent isn't a node
    for who in (core["james"], core["scene"]):
        assert c.post("/v1/node/questions", headers=who, json={"handle": "scene", "thread": core["n"], "pane": "p",
                                                                "kind": "question", "text": "?",
                                                                "options": OPTIONS}).status_code == 403
    # an agent that doesn't run on this node's machine
    make_token(core["data"], "loupe", "member", "agent")
    assert ask(core, handle="loupe").status_code == 403
    # and a node answers for its own machine's questions only
    qid = ask(core).json()["id"]
    other = make_token(core["data"], "nixos", "agent")
    c.post("/api/agent/resident", headers=other, json={"machine": "nixos", "sessions": []})   # binds it to nixos
    os.environ["MB_NODE_BINDING"] = "enforce"
    try:
        assert c.patch(f"/v1/node/questions/{qid}", headers=other, json={"state": "gone"}).status_code == 403
    finally:
        del os.environ["MB_NODE_BINDING"]


def test_an_answer_waits_for_the_node_to_be_on_the_stream(core):
    c, james = core["c"], core["james"]
    qid = ask(core).json()["id"]
    r = c.post(f"/v1/workspaces/ws_1/questions/{qid}/answer", headers=james, json={"key": "1"})
    assert r.status_code == 409 and "studio" in r.json()["error"]["message"]
    assert c.get(f"/v1/workspaces/ws_1/questions/{qid}", headers=james).json()["state"] == "open"


def test_frames_are_relayed_by_id_and_never_opened(core, caplog):
    caplog.set_level(logging.DEBUG)
    c, james = core["c"], core["james"]
    key, machine = sealed_key()
    assert len(agent_vault.unseal(key, machine, 0)) == 32          # what the node will do with it
    body = {"machine": "studio", "kind": "shell", "folder": "~/Documents", "cols": 80, "rows": 24, "sealed_key": key}
    r = c.post("/v1/workspaces/ws_1/terminals", headers=james, json=body)
    assert r.status_code == 409                                     # no node on the stream with terminals on
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as app, \
            stream(c, core["editor"], APP) as stranger:
        for who in (core["editor"], core["scene"], core["mac"]):
            assert c.post("/v1/workspaces/ws_1/terminals", headers=who, json=body).status_code == 403
        assert c.post("/v1/workspaces/ws_1/terminals", headers=james,
                      json={**body, "sealed_key": base64.b64encode(b"x" * 91).decode()}).status_code == 400
        r = c.post("/v1/workspaces/ws_1/terminals", headers=james, json=body)
        assert r.status_code == 201, r.text
        term = r.json()
        tid = term["id"]
        assert tid.startswith("term_") and term["machine"] == "studio" and term["kind"] == "shell"
        assert term["folder"] == "~/Documents" and term["handle"] is None and term["opened_at"]
        cmd = next_of(node, "command")
        assert cmd["kind"] == "terminal.open" and cmd["machine"] == "studio"
        assert cmd["params"] == {"terminal": tid, "kind": "shell", "handle": None, "thread": None,
                                 "folder": "~/Documents", "cols": 80, "rows": 24, "sealed_key": key, "keys": True}

        node.send_json({"t": "term_ctl", "id": tid, "op": "opened", "cols": 80, "rows": 24, "extra": "dropped"})
        assert next_of(app, "term_ctl") == {"t": "term_ctl", "id": tid, "op": "opened", "cols": 80, "rows": 24}
        secret = base64.b64encode(b"ciphertext-and-tag-" + os.urandom(16)).decode()
        app.send_json({"t": "term", "id": "term_999", "seq": 0, "data": "AAAA"})        # not one it holds: dropped
        stranger.send_json({"t": "term", "id": tid, "seq": 0, "data": "AAAA"})          # not the opener: dropped
        app.send_json({"t": "term", "id": tid, "seq": 0, "data": secret, "note": "dropped"})
        assert next_of(node, "term") == {"t": "term", "id": tid, "seq": 0, "data": secret}
        node.send_json({"t": "term", "id": tid, "seq": 0, "data": secret})
        assert next_of(app, "term") == {"t": "term", "id": tid, "seq": 0, "data": secret}
        app.send_json({"t": "term_ctl", "id": tid, "op": "opened"})          # not an app's op: dropped
        app.send_json({"t": "term_ctl", "id": tid, "op": "resize", "cols": 100, "rows": 30})
        assert next_of(node, "term_ctl") == {"t": "term_ctl", "id": tid, "op": "resize", "cols": 100, "rows": 30}
        app.send_json({"t": "term_ctl", "id": tid, "op": "close", "reason": "done"})
        assert next_of(node, "term_ctl") == {"t": "term_ctl", "id": tid, "op": "close", "reason": "done"}
        assert next_of(app, "term_ctl") == {"t": "term_ctl", "id": tid, "op": "closed", "reason": "done"}
        # closed: frames for it go nowhere now
        app.send_json({"t": "term", "id": tid, "seq": 1, "data": "AAAA"})
        app.send_json({"t": "call", "id": 1, "method": "GET", "path": "/v1/me"})
        assert next_of(app, "reply")["id"] == 1
    eventually(lambda: rows(core, "SELECT 1 FROM audit WHERE action = 'terminal.closed'"))
    audit = {r["action"]: json.loads(r["detail"]) for r in rows(
        core, "SELECT action, detail FROM audit WHERE action LIKE 'terminal.%'")}
    [req] = rows(core, "SELECT status, params FROM requests WHERE kind = 'terminal.open'")
    [row] = rows(core, "SELECT * FROM terminals")
    assert audit["terminal.opened"] == {"machine": "studio", "kind": "shell", "target": "~/Documents"}
    closed = audit["terminal.closed"]
    assert closed["reason"] == "done" and closed["bytes_up"] == closed["bytes_down"] == len(base64.b64decode(secret))
    assert closed["machine"] == "studio" and closed["seconds"] >= 0
    assert req["status"] == "done" and "sealed_key" not in json.loads(req["params"])   # its key isn't kept
    assert row["closed_at"] and row["close_reason"] == "done"
    assert secret not in caplog.text and key not in caplog.text                      # nor logged


def test_a_session_opens_read_only_until_the_keys_are_taken(core):
    c, james = core["c"], core["james"]
    key, _ = sealed_key()
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as app:
        r = c.post("/v1/workspaces/ws_1/terminals", headers=james,
                   json={"machine": "studio", "kind": "session", "handle": "@scene", "thread": core["thread"],
                         "cols": 60, "rows": 20, "sealed_key": key})
        assert r.status_code == 201, r.text
        term = r.json()
        assert term["handle"] == "scene" and term["thread"] == core["thread"] and term["folder"] is None
        cmd = next_of(node, "command")
        assert cmd["params"]["keys"] is False and cmd["params"]["handle"] == "scene"
        assert cmd["params"]["thread"] == core["n"] and cmd["params"]["kind"] == "session"
        app.send_json({"t": "term_ctl", "id": term["id"], "op": "keys", "on": "yes"})      # not a bool: dropped
        app.send_json({"t": "term_ctl", "id": term["id"], "op": "keys", "on": True})
        assert next_of(node, "term_ctl") == {"t": "term_ctl", "id": term["id"], "op": "keys", "on": True}
        node.send_json({"t": "term_ctl", "id": term["id"], "op": "closed", "reason": "pane gone"})
        assert next_of(app, "term_ctl")["reason"] == "pane gone"
    assert c.post("/v1/workspaces/ws_1/terminals", headers=james,
                  json={"machine": "studio", "kind": "session", "handle": "nobody", "cols": 60, "rows": 20,
                        "sealed_key": key}).status_code in (404, 409)


def test_a_terminal_closes_with_its_node(core):
    c, james = core["c"], core["james"]
    key, _ = sealed_key()
    with stream(c, james, APP) as app:
        with stream(c, core["mac"], NODE) as node:
            tid = c.post("/v1/workspaces/ws_1/terminals", headers=james,
                         json={"machine": "studio", "kind": "shell", "cols": 80, "rows": 24, "sealed_key": key}).json()["id"]
            assert next_of(node, "command")["params"]["terminal"] == tid
        assert next_of(app, "term_ctl") == {"t": "term_ctl", "id": tid, "op": "closed", "reason": "node gone"}
    # and isn't sent again when the node is back
    with stream(c, core["mac"], NODE) as node:
        node.send_json({"t": "call", "id": 1, "method": "GET", "path": "/v1/node/me"})
        assert next_of(node, "reply", "command")["t"] == "reply"
    eventually(lambda: rows(core, "SELECT close_reason FROM terminals") == [{"close_reason": "node gone"}])


def test_idle_terminals_and_ones_whose_apps_left_close(fast, core):
    c, james = core["c"], core["james"]
    key, _ = sealed_key()
    body = {"machine": "studio", "kind": "shell", "cols": 80, "rows": 24, "sealed_key": key}
    with stream(c, core["mac"], NODE) as node:
        with stream(c, james, APP) as app:
            tid = c.post("/v1/workspaces/ws_1/terminals", headers=james, json=body).json()["id"]
            next_of(node, "command")
            close = {"t": "term_ctl", "id": tid, "op": "close", "reason": "idle"}
            assert next_of(node, "term_ctl") == close              # nothing either way: both sides told
            assert next_of(app, "term_ctl") == close
            tid = c.post("/v1/workspaces/ws_1/terminals", headers=james, json=body).json()["id"]
            next_of(node, "command")
        # the opener's last app left: closed once the grace is up
        assert next_of(node, "term_ctl") == {"t": "term_ctl", "id": tid, "op": "close", "reason": "app gone"}
    eventually(lambda: [r["close_reason"] for r in rows(core, "SELECT close_reason FROM terminals ORDER BY id")]
               == ["idle", "app gone"])


def test_core_kinds_arent_jobs_anyone_can_ask_for(core):
    c, james = core["c"], core["james"]
    assert c.post("/api/requests", headers=james, json={"kind": "terminal.open", "params": {}}).status_code == 400
    assert c.post("/v1/workspaces/ws_1/jobs", headers=james,
                  json={"kind": "session.answer", "params": {}}).status_code == 400


def test_machines_give_the_approved_key_to_seal_to(core):
    c, james = core["c"], core["james"]
    _, machine = sealed_key()
    public = base64.b64encode(machine.public_key().public_bytes_raw()).decode()
    put = c.put("/api/agent/machine-key", headers=core["mac"], json={"machine": "studio", "public_key": public})
    assert put.status_code == 200, put.text
    [m] = c.get("/v1/workspaces/ws_1/machines", headers=james).json()
    assert m["status"] == "pending" and m["key"] is None
    c.post("/v1/workspaces/ws_1/machines/studio/approve", headers=james, json={"fingerprint": m["fingerprint"]})
    [m] = c.get("/v1/workspaces/ws_1/machines", headers=james).json()
    assert m["status"] == "approved" and m["key"] == public


def test_terminals_left_open_by_the_last_core_close_at_start(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_STREAM", "1")
    with TestClient(create_app(tmp_path)):
        make_token(tmp_path, "james", "admin")
        cx = db.connect(tmp_path / "board.db")
        cx.execute("INSERT INTO terminals (workspace_id, member_id, machine, kind, folder, opened_at) "
                   "VALUES (1, (SELECT id FROM members WHERE handle = 'james'), 'studio', 'shell', '~', ?)", (db.now(),))
    with TestClient(create_app(tmp_path)):
        deadline = time.time() + 5
        while time.time() < deadline and cx.execute("SELECT closed_at FROM terminals").fetchone()[0] is None:
            time.sleep(0.05)
        assert cx.execute("SELECT close_reason FROM terminals").fetchone()[0] == "core restarted"
        assert cx.execute("SELECT action FROM audit WHERE action = 'terminal.closed'").fetchone()
