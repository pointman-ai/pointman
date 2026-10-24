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
from cryptography.exceptions import InvalidTag
from cryptography.hazmat.primitives.asymmetric.x25519 import X25519PrivateKey
from fastapi.testclient import TestClient

from messageboard.server import db, pairing, terminals
from messageboard.server.app import create_app
from tests import sealing
from tests.fake_waker import open_run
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
        device(tmp_path, "james")                                 # his phone: a device (pairing.py)
        editor = make_token(tmp_path, "editor", "member", "human")
        scene = make_token(tmp_path, "scene", "member", "agent")
        thread = new_thread(c, james, "Loft", "@scene relight the loft")
        n = int(thread[4:])
        # scene's one session on studio, as the node reports it, working on the post in Loft
        assert c.post("/api/agent/resident", headers=mac, json={"machine": "studio", "sessions": [
            {"handle": "scene", "state": "blocked"}]}).status_code == 200
        open_run(tmp_path, "scene", n)
        yield {"c": c, "mac": mac, "james": james, "editor": editor, "scene": scene, "thread": thread, "n": n,
               "data": tmp_path}


def new_thread(c, who, title, text) -> str:
    """A thread in #general, started with these words: its id (thr_12)."""
    general = next(ch["id"] for ch in c.get("/v1/workspaces/ws_1/channels", headers=who).json()["channels"]
                   if ch.get("name") == "general")
    r = c.post("/v1/workspaces/ws_1/threads", headers=who,
               json={"channel": general, "title": title, "blocks": [{"text": {"markdown": text}}]})
    assert r.status_code == 201, r.text
    return r.json()["thread"]["id"]["value"]


def device(data, name):
    """Mark app tokens called `name` as a device's, as `pointman core token device` does where core runs."""
    cx = db.connect(data / "board.db")
    try:
        assert pairing.mark_device(cx, name)
    finally:
        cx.close()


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
        welcome = ws.receive_json()
        assert welcome["t"] == "welcome"
        if hello.get("kind") == "app":                # it keeps shells while no app looks (thread 6653 [7837])
            assert welcome["keeps_shells"] is True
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


def eventually(check, seconds=20):
    """check() true within a few seconds (core records a close just after it tells both sides; 20 s, as a busy
    machine running the suite once took over 5)."""
    deadline = time.time() + seconds
    while not check() and time.time() < deadline:
        time.sleep(0.05)
    assert check()


def ask(core, **over):
    body = {"handle": "scene", "pane": "w1:p2", "kind": "permission",
            "text": "Bash command\n  rm -rf build\nDo you want to proceed? (cc @editor)", "options": OPTIONS, **over}
    return core["c"].post("/v1/node/questions", headers=core["mac"], json=body)


def sealed_key(machine_name: str = "studio", kind: str = "shell") -> tuple[str, X25519PrivateKey]:
    """A fresh 32-byte key sealed to a machine's key as the apps seal it: in the terminal's own domain, for
    that machine and kind (pointman-vault's seal_terminal_key)."""
    machine = sealing.new_key()
    return sealing.seal_terminal_key(os.urandom(32), sealing.public_key(machine), machine_name, kind), machine


class Logged(logging.Handler):
    """Everything logged while it's on, at every level (the suite runs with `-p no:logging`, so no caplog)."""

    def __init__(self):
        super().__init__(logging.DEBUG)
        self.lines = []

    def emit(self, record):
        self.lines.append(record.getMessage())

    @property
    def text(self) -> str:
        return "\n".join(self.lines)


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
                                    "answered_by": None, "answer": None, "answered_at": None, "machine": "studio",
                                    "pane": "w1:p2"}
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
        assert cmd["params"] == {"question": made["id"], "handle": "scene", "key": "1", "signed": None}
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
                                             "target": "@scene", "key": "1", "device": None}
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


def test_a_countdown_ticking_in_the_question_is_the_same_card(core):
    """Claude Code counts down to denying a permission on its own, and the node sends the pane's words each time
    they change: one card for the question, not one a tick (James, thread 1018 [9711]: 39 cards for one ask)."""
    tick = ("Bash command\n  rm -r $(basename $D)\n⚠ Claude Code will automatically deny this request in {}, to avoid "
            "blocking progress on an unattended session\n\nDo you want to proceed?")
    first = ask(core, text=tick.format("1:58")).json()
    assert [ask(core, text=tick.format(t)).json()["id"] for t in ("1:56", "0:09")] == [first["id"]] * 2
    assert rows(core, "SELECT count(*) AS n FROM questions")[0]["n"] == 1
    post = rows(core, "SELECT body FROM messages WHERE id = ?", (int(first["post"][5:]),))[0]["body"]
    assert "automatically deny this request soon, to avoid" in post and "1:58" not in post
    # another question from that pane is still a card of its own
    assert ask(core, text="Bash command\n  ls\nDo you want to proceed?").json()["id"] != first["id"]


def test_a_question_goes_in_the_thread_the_agent_is_working_in(core):
    """One agent is one session (James, thread 1018 [5655]): the node names only the agent, and its card goes
    in the thread of the agent's running run, else of its latest."""
    c, james, mac = core["c"], core["james"], core["mac"]
    kerning = new_thread(c, james, "Kerning", "@scene tighten it")
    loft = rows(core, "SELECT id FROM agent_runs")[0]["id"]                     # the fixture's run, in Loft
    later = open_run(core["data"], "scene", int(kerning[4:]))
    c.patch(f"/api/runs/{later}", headers=mac, json={"status": "done"})
    card = lambda qid: rows(core, "SELECT thread FROM questions WHERE id = ?", (int(qid[2:]),))[0]["thread"]
    assert card(ask(core).json()["id"]) == core["n"]                          # Loft's run is still going
    c.patch(f"/api/runs/{loft}", headers=mac, json={"status": "done"})
    assert card(ask(core, text="Another?").json()["id"]) == int(kerning[4:])   # none going: its latest


def test_a_question_is_checked_against_the_node_and_its_machine(core):
    c = core["c"]
    assert ask(core, handle="nobody").status_code == 404
    # one that has had no run has no thread to ask in
    make_token(core["data"], "kerning", "member", "agent")
    c.post("/api/agent/resident", headers=core["mac"], json={"machine": "studio", "sessions": [
        {"handle": "scene", "state": "blocked"}, {"handle": "kerning", "state": "blocked"}]})
    assert ask(core, handle="kerning").status_code == 404
    assert ask(core, options=[{"key": "1", "label": "a"}, {"key": "1", "label": "b"}]).status_code == 400
    # an app or an agent isn't a node
    for who in (core["james"], core["scene"]):
        assert c.post("/v1/node/questions", headers=who, json={"handle": "scene", "pane": "p",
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


def test_frames_are_relayed_by_id_and_never_opened(core, monkeypatch):
    logged, root = Logged(), logging.getLogger()
    monkeypatch.setattr(root, "level", logging.DEBUG)
    root.addHandler(logged)
    try:
        frames_relayed(core, logged)
    finally:
        root.removeHandler(logged)


def frames_relayed(core, caplog):
    c, james = core["c"], core["james"]
    key, machine = sealed_key()
    assert len(sealing.unseal_terminal_key(key, machine, "studio", "shell")) == 32   # what the node will do with it
    with pytest.raises(InvalidTag):
        sealing.unseal(key, machine, 1)                                               # never as a secret (B1)
    with pytest.raises(InvalidTag):
        sealing.unseal_terminal_key(key, machine, "studio", "session")                # nor as another kind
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
        assert cmd["params"] == {"terminal": tid, "kind": "shell", "handle": None,
                                 "folder": "~/Documents", "cols": 80, "rows": 24, "sealed_key": key, "keys": True,
                                 "open_id": None, "signed": None}

        node.send_json({"t": "term_ctl", "id": tid, "op": "opened", "cols": 80, "rows": 24, "extra": "dropped"})
        assert next_of(app, "term_ctl") == {"t": "term_ctl", "id": tid, "op": "opened", "cols": 80, "rows": 24}
        secret = base64.b64encode(b"ciphertext-and-tag-" + os.urandom(16)).decode()
        gone = {"t": "term_ctl", "op": "closed", "reason": "gone"}
        app.send_json({"t": "term", "id": "term_999", "seq": 0, "data": "AAAA"})        # not one it holds: dropped,
        assert next_of(app, "term_ctl") == {**gone, "id": "term_999"}                  # and it hears so
        stranger.send_json({"t": "term", "id": tid, "seq": 0, "data": "AAAA"})          # not the opener: the same
        assert next_of(stranger, "term_ctl") == {**gone, "id": tid}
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
        # closed: frames for it go nowhere now, and the app hears it's gone rather than freezing
        app.send_json({"t": "term", "id": tid, "seq": 1, "data": "AAAA"})
        assert next_of(app, "term_ctl") == {**gone, "id": tid}
        app.send_json({"t": "term_ctl", "id": tid, "op": "resize", "cols": 90, "rows": 30})
        assert next_of(app, "term_ctl") == {**gone, "id": tid}
        app.send_json({"t": "call", "id": 1, "method": "GET", "path": "/v1/me"})
        assert next_of(app, "reply", "term", "term_ctl")["id"] == 1
    eventually(lambda: rows(core, "SELECT 1 FROM audit WHERE action = 'terminal.closed'"))
    audit = {r["action"]: json.loads(r["detail"]) for r in rows(
        core, "SELECT action, detail FROM audit WHERE action LIKE 'terminal.%'")}
    [req] = rows(core, "SELECT status, params FROM requests WHERE kind = 'terminal.open'")
    [row] = rows(core, "SELECT * FROM terminals")
    assert audit["terminal.opened"] == {"machine": "studio", "kind": "shell", "target": "~/Documents", "device": None}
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
                   json={"machine": "studio", "kind": "session", "handle": "@scene",
                         "cols": 60, "rows": 20, "sealed_key": key})
        assert r.status_code == 201, r.text
        term = r.json()
        assert term["handle"] == "scene" and "thread" not in term and term["folder"] is None   # its one session
        cmd = next_of(node, "command")
        assert cmd["params"]["keys"] is False and cmd["params"]["handle"] == "scene"
        assert "thread" not in cmd["params"] and cmd["params"]["kind"] == "session"
        app.send_json({"t": "term_ctl", "id": term["id"], "op": "keys", "on": "yes"})      # not a bool: dropped
        app.send_json({"t": "term_ctl", "id": term["id"], "op": "keys", "on": True})
        assert next_of(node, "term_ctl") == {"t": "term_ctl", "id": term["id"], "op": "keys", "on": True}
        node.send_json({"t": "term_ctl", "id": term["id"], "op": "closed", "reason": "pane gone"})
        assert next_of(app, "term_ctl")["reason"] == "pane gone"
    assert c.post("/v1/workspaces/ws_1/terminals", headers=james,
                  json={"machine": "studio", "kind": "session", "handle": "nobody", "cols": 60, "rows": 20,
                        "sealed_key": key}).status_code in (404, 409)


def test_a_terminal_closes_with_its_node(core, monkeypatch):
    """Its node gone: the terminal waits for it (Resume), and closes when the node is back without claiming it."""
    monkeypatch.setattr(terminals, "CLAIM_SECONDS", 0.2)
    c, james = core["c"], core["james"]
    key, _ = sealed_key()
    with stream(c, james, APP) as app:
        with stream(c, core["mac"], NODE) as node:
            tid = c.post("/v1/workspaces/ws_1/terminals", headers=james,
                         json={"machine": "studio", "kind": "shell", "cols": 80, "rows": 24, "sealed_key": key}).json()["id"]
            assert next_of(node, "command")["params"]["terminal"] == tid
        assert next_of(app, "term_ctl") == {"t": "term_ctl", "id": tid, "op": "away"}
        # back, but from before Resume: it says nothing, so the terminal closes; its job isn't sent again
        with stream(c, core["mac"], NODE) as node:
            node.send_json({"t": "call", "id": 1, "method": "GET", "path": "/v1/node/me"})
            assert next_of(node, "reply", "command")["t"] == "reply"
            assert next_of(app, "term_ctl") == {"t": "term_ctl", "id": tid, "op": "closed", "reason": "node gone"}
    eventually(lambda: rows(core, "SELECT close_reason FROM terminals") == [{"close_reason": "node gone"}])


def test_a_node_back_claims_its_terminals_under_a_new_epoch(core):
    """Resume (James, thread 1018 [6661]): a node that dropped, or restarted, claims its terminals straight after
    its hello, each under a new epoch, and the same shell carries on; a claim for anything else gets close."""
    c, james = core["c"], core["james"]
    key, _ = sealed_key()
    body = {"machine": "studio", "kind": "shell", "cols": 80, "rows": 24, "sealed_key": key}
    with stream(c, james, APP) as app:
        with stream(c, core["mac"], NODE) as node:
            tid = c.post("/v1/workspaces/ws_1/terminals", headers=james, json=body).json()["id"]
            next_of(node, "command")
            other = c.post("/v1/workspaces/ws_1/terminals", headers=james, json=body).json()["id"]
            next_of(node, "command")
        assert next_of(app, "term_ctl") == {"t": "term_ctl", "id": tid, "op": "away"}
        assert next_of(app, "term_ctl") == {"t": "term_ctl", "id": other, "op": "away"}
        app.send_json({"t": "term", "id": tid, "seq": 9, "data": "AAAA"})      # away: held back, not passed on
        with stream(c, core["mac"], NODE) as node:
            node.send_json({"t": "term_ctl", "op": "resume", "terminals": [
                {"id": tid, "epoch": 1}, {"id": "term_999", "epoch": 1}, {"id": other, "epoch": 0}, "junk"]})
            assert next_of(node, "term_ctl") == {"t": "term_ctl", "id": "term_999", "op": "close", "reason": "not held"}
            assert next_of(node, "term_ctl") == {"t": "term_ctl", "id": other, "op": "close", "reason": "not held"}
            assert next_of(app, "term_ctl") == {"t": "term_ctl", "id": tid, "op": "resumed", "epoch": 1}
            assert next_of(app, "term_ctl") == {"t": "term_ctl", "id": other, "op": "closed", "reason": "node gone"}
            # the same shell, its frames under the new epoch, both ways again
            node.send_json({"t": "term", "id": tid, "seq": 0, "data": "AAAA"})
            assert next_of(app, "term") == {"t": "term", "id": tid, "seq": 0, "data": "AAAA"}
            app.send_json({"t": "term", "id": tid, "seq": 0, "data": "BBBB"})
            assert next_of(node, "term") == {"t": "term", "id": tid, "seq": 0, "data": "BBBB"}
    eventually(lambda: rows(core, "SELECT id, close_reason FROM terminals ORDER BY id")[1]["close_reason"] == "node gone")


def test_terminals_left_open_by_the_last_core_wait_for_their_node(tmp_path, monkeypatch):
    """Core restarting (a deploy) keeps a node's terminals: it claims them when it's back. One nobody claims
    closes as `core restarted`."""
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_STREAM", "1")
    monkeypatch.setattr(terminals, "SWEEP_SECONDS", 0.05)
    with TestClient(create_app(tmp_path)) as c:
        mac, james = make_token(tmp_path, "mac", "agent"), make_token(tmp_path, "james", "admin")
        device(tmp_path, "james")
        key, _ = sealed_key()
        body = {"machine": "studio", "kind": "shell", "cols": 80, "rows": 24, "sealed_key": key}
        with stream(c, mac, NODE) as node:
            tid = c.post("/v1/workspaces/ws_1/terminals", headers=james, json=body).json()["id"]
            next_of(node, "command")
            other = c.post("/v1/workspaces/ws_1/terminals", headers=james, json=body).json()["id"]
            next_of(node, "command")
    cx = db.connect(tmp_path / "board.db")
    try:
        cx.execute("UPDATE terminals SET closed_at = NULL, close_reason = NULL")    # as a core that died would leave it
    finally:
        cx.close()
    with TestClient(create_app(tmp_path)) as c:
        with stream(c, james, APP) as app, stream(c, mac, NODE) as node:
            node.send_json({"t": "term_ctl", "op": "resume", "terminals": [{"id": tid, "epoch": 1}]})
            assert next_of(app, "term_ctl") == {"t": "term_ctl", "id": tid, "op": "resumed", "epoch": 1}
            assert next_of(app, "term_ctl") == {"t": "term_ctl", "id": other, "op": "closed",
                                                "reason": "core restarted"}
            node.send_json({"t": "term", "id": tid, "seq": 0, "data": "AAAA"})
            assert next_of(app, "term")["seq"] == 0
    eventually(lambda: rows({"data": tmp_path}, "SELECT close_reason FROM terminals WHERE id = ?", (int(other[5:]),))
               == [{"close_reason": "core restarted"}])


def test_idle_sessions_and_ones_whose_apps_left_close(fast, core):
    """An agent's session still closes when idle and when its app has gone (a shell doesn't: below)."""
    c, james = core["c"], core["james"]
    key, _ = sealed_key()
    body = {"machine": "studio", "kind": "session", "handle": "scene", "cols": 80, "rows": 24, "sealed_key": key}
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


def test_a_terminal_on_a_path_of_its_own_says_where_and_isnt_idle_here(fast, core):
    """Direct paths (James, thread 6216 [6650]; docs/dev/terminals.md): the node says where its terminal can be
    reached, checked, to the app that opened it; a terminal whose frames go direct never looks idle to core,
    and the bytes the node counted on its paths are recorded at its close."""
    c, james = core["c"], core["james"]
    key, _ = sealed_key()
    body = {"machine": "studio", "kind": "shell", "cols": 80, "rows": 24, "sealed_key": key}
    direct = {"port": 7744, "addrs": ["192.168.1.20", "fd7a:115c::1", "fe80::1%en0"], "iroh": "k3vx9q", "relay":
              "https://relay.pointman.ai"}
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as app:
        tid = c.post("/v1/workspaces/ws_1/terminals", headers=james, json=body).json()["id"]
        next_of(node, "command")
        node.send_json({"t": "term_ctl", "id": tid, "op": "opened", "cols": 80, "rows": 24,
                        "direct": {**direct, "secret": "dropped"}})
        assert next_of(app, "term_ctl") == {"t": "term_ctl", "id": tid, "op": "opened", "cols": 80, "rows": 24,
                                            "direct": direct}
        for bad in ({"port": 0}, {"port": 7744, "addrs": ["a" * 65]}, {"port": 7744, "addrs": ["1.2.3.4"] * 9},
                    {"port": 7744, "relay": "http://plain"}, {"port": 7744, "iroh": "Not-An-Id!"}, "7744"):
            node.send_json({"t": "term_ctl", "id": tid, "op": "opened", "cols": 80, "rows": 24, "direct": bad})
            assert "direct" not in next_of(app, "term_ctl")              # not well formed: left out
        # iroh alone (the listener off, or its port taken): no port, no addresses
        node.send_json({"t": "term_ctl", "id": tid, "op": "opened", "cols": 80, "rows": 24,
                        "direct": {"iroh": "k3vx9q", "relay": "https://relay.pointman.ai"}})
        assert next_of(app, "term_ctl")["direct"] == {"iroh": "k3vx9q", "relay": "https://relay.pointman.ai"}
        for bad in ({"addrs": ["192.168.1.20"], "iroh": "k3vx9q"}, {"relay": "https://relay.pointman.ai"}, {}):
            node.send_json({"t": "term_ctl", "id": tid, "op": "opened", "cols": 80, "rows": 24, "direct": bad})
            assert "direct" not in next_of(app, "term_ctl")              # addresses without a port, or nothing
        node.send_json({"t": "term_ctl", "id": tid, "op": "direct"})     # says neither: dropped
        node.send_json({"t": "term_ctl", "id": tid, "op": "direct", "on": True})
        assert next_of(app, "term_ctl") == {"t": "term_ctl", "id": tid, "op": "direct", "on": True}
        # where it is, once its iroh is up after `opened` (panels, 7347 [7522]): checked as opened's
        node.send_json({"t": "term_ctl", "id": tid, "op": "direct", "direct": {"port": 0}})    # not well formed
        node.send_json({"t": "term_ctl", "id": tid, "op": "direct", "direct": {**direct, "secret": "dropped"}})
        assert next_of(app, "term_ctl") == {"t": "term_ctl", "id": tid, "op": "direct", "direct": direct}
        app.send_json({"t": "term_ctl", "id": tid, "op": "direct", "on": False})   # an app can't say it
        app.send_json({"t": "term_ctl", "id": tid, "op": "direct", "direct": direct})
        time.sleep(1.5)                                                  # past IDLE_SECONDS: still open
        assert tid in {f"term_{t}" for t in c.app.state.ctx.streams.terminals.live}
        node.send_json({"t": "term", "id": tid, "seq": 0, "data": "AAAA"})        # 3 bytes through core
        node.send_json({"t": "term_ctl", "id": tid, "op": "closed", "reason": "exit 0",
                        "bytes_up": 1200, "bytes_down": 48000})
        next_of(app, "term")
        assert next_of(app, "term_ctl") == {"t": "term_ctl", "id": tid, "op": "closed", "reason": "exit 0"}
    eventually(lambda: rows(core, "SELECT bytes_up, bytes_down, close_reason FROM terminals")
               == [{"bytes_up": 1200, "bytes_down": 48003, "close_reason": "exit 0"}])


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
    """Nobody claims it within the hold: closed as `core restarted`."""
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_STREAM", "1")
    monkeypatch.setattr(terminals, "SWEEP_SECONDS", 0.05)
    monkeypatch.setattr(terminals, "RESUME_SECONDS", 0.5)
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


# ---------------------------------------------------------------- the review's fixes (security review 2026-10-07)


def pair_from(c, asker, name):
    """A new device paired with a code the asker's app made: its headers."""
    code = c.post("/v1/me/pairings", headers=asker, json={"pairing": {"name": name}}).json()["pairing"]["code"]
    token = c.post("/v1/me/apps", json={"pairingCode": code, "app": {"name": name}}).json()["token"]
    return {"Authorization": f"Bearer {token}"}


def test_only_a_devices_app_answers_and_opens_terminals(core):
    """B2: a person's token made over the API (the admin token in a Mac's agent.toml) isn't a device's,
    and can't pair its way to being one; a device pairs devices."""
    c, james = core["c"], core["james"]
    admin = make_token(core["data"], "agent-toml", "admin", "human")
    cx = db.connect(core["data"] / "board.db")
    cx.execute("UPDATE tokens SET member_id = (SELECT id FROM members WHERE handle = 'james') WHERE name = 'agent-toml'")
    cx.close()
    key, _ = sealed_key()
    body = {"machine": "studio", "kind": "shell", "cols": 80, "rows": 24, "sealed_key": key}
    with stream(c, core["mac"], NODE) as node:
        qid = ask(core).json()["id"]
        laundered = pair_from(c, admin, "laundered")             # paired, but from a token that isn't a device
        for who in (admin, laundered):
            r = c.post("/v1/workspaces/ws_1/terminals", headers=who, json=body)
            assert r.status_code == 403 and "device" in r.json()["error"]["message"]
            assert c.post(f"/v1/workspaces/ws_1/questions/{qid}/answer", headers=who,
                          json={"key": "1"}).status_code == 403
        ipad = pair_from(c, james, "iPad")                       # from his phone, a device
        apps = {a["name"]: a for a in c.get("/v1/apps", headers=ipad).json()}
        assert apps["iPad"]["device"] and apps["iPad"]["current"] and not apps["laundered"]["device"]
        assert c.post(f"/v1/workspaces/ws_1/questions/{qid}/answer", headers=ipad, json={"key": "1"}).status_code == 200
        assert next_of(node, "command")["kind"] == "session.answer"
    paired = rows(core, "SELECT detail FROM audit WHERE action = 'app.paired' ORDER BY id")
    assert [json.loads(r["detail"])["device"] for r in paired] == [False, True]


def test_option_keys_panes_and_words_carry_no_control_characters(core):
    """B4: a key is typed into the pane, so only printable ASCII; the words are shown, never obeyed."""
    assert ask(core, options=[{"key": "1\r!id\x1b[B\x032", "label": "Yes"}]).status_code == 400
    assert ask(core, options=[{"key": "\u00e9", "label": "Yes"}]).status_code == 400
    assert ask(core, pane="w1 p2; rm").status_code == 400
    made = ask(core, text="Run \x1b[31mthis\x1b[0m?\r\n\tok", options=[{"key": "y", "label": "Yes\x07"}]).json()
    q = core["c"].get(f"/v1/workspaces/ws_1/questions/{made['id']}", headers=core["james"]).json()
    assert q["text"] == "Run [31mthis[0m?\n\tok" and q["options"] == [{"key": "y", "label": "Yes"}]


def test_legacy_routes_neither_show_nor_touch_a_terminals_jobs(core, monkeypatch):
    """B4: /api/requests (any member's) doesn't list them; only the node that took one may change it; a
    claim never takes one."""
    c, james = core["c"], core["james"]
    monkeypatch.setattr(terminals, "RESUME_SECONDS", 0)     # its node gone: closed at the next sweep
    key, _ = sealed_key()
    other = make_token(core["data"], "nixos", "agent")
    with stream(c, core["mac"], NODE) as node:
        qid = ask(core).json()["id"]
        c.post(f"/v1/workspaces/ws_1/questions/{qid}/answer", headers=james, json={"key": "1"})
        answer = next_of(node, "command")
        c.post("/v1/workspaces/ws_1/terminals", headers=james,
               json={"machine": "studio", "kind": "shell", "cols": 80, "rows": 24, "sealed_key": key})
        opened = next_of(node, "command")
        for who in (james, core["mac"]):
            listed = c.get("/api/requests", headers=who).json()
            assert not [r for r in listed if r["kind"].startswith(("terminal.", "session."))]
        assert c.patch(f"/api/requests/{opened['id']}", headers=james, json={"status": "cancelled"}).status_code == 404
        assert c.patch(f"/api/requests/{answer['id']}", headers=other, json={"status": "failed"}).status_code == 404
        assert c.get(f"/v1/workspaces/ws_1/questions/{qid}", headers=james).json()["state"] == "answered"
    # a terminal's job, queued again, isn't taken by a claim (kinds or none)
    eventually(lambda: rows(core, "SELECT closed_at FROM terminals")[0]["closed_at"] is not None)
    cx = db.connect(core["data"] / "board.db")
    cx.execute("UPDATE requests SET status = 'queued', claimed_by = NULL WHERE id = ?", (opened["id"],))
    cx.close()
    for kinds in (None, ["terminal.open"]):
        r = c.post("/api/requests/claim", headers=core["mac"], json={"kinds": kinds, "machine": "studio"})
        assert r.status_code == 200 and (r.json() or {}).get("kind") != "terminal.open"


def test_a_node_not_bound_to_the_machine_gets_no_terminal_jobs(core):
    """B4: in MB_NODE_BINDING's log mode a node may say it's another machine; it still gets none of that
    machine's terminals or answers."""
    c, james = core["c"], core["james"]
    impostor = make_token(core["data"], "nixos", "agent")
    c.post("/api/agent/resident", headers=impostor, json={"machine": "nixos", "sessions": []})   # bound to nixos
    key, _ = sealed_key()
    with stream(c, impostor, NODE):                              # says it's studio
        r = c.post("/v1/workspaces/ws_1/terminals", headers=james,
                   json={"machine": "studio", "kind": "shell", "cols": 80, "rows": 24, "sealed_key": key})
        assert r.status_code == 409
        r = c.post("/v1/node/questions", headers=impostor, json={
            "handle": "scene", "pane": "p1", "kind": "question", "text": "?",
            "options": OPTIONS, "machine": "studio"})
        assert r.status_code == 403


def test_machines_belong_to_their_nodes_workspace(core):
    """B6: another workspace's owner neither sees studio nor opens a terminal on it."""
    c = core["c"]
    _, machine = sealed_key()
    public = base64.b64encode(machine.public_key().public_bytes_raw()).decode()
    c.put("/api/agent/machine-key", headers=core["mac"], json={"machine": "studio", "public_key": public})
    acme = make_token(core["data"], "acme", "member", "human")
    cx = db.connect(core["data"] / "board.db")
    cx.execute("INSERT INTO workspaces (id, slug, name, created_at) VALUES (2, 'acme', 'Acme', 0)")
    cx.execute("UPDATE workspace_members SET workspace_id = 2, role = 'owner' WHERE member_id = "
               "(SELECT id FROM members WHERE handle = 'acme')")
    cx.close()
    device(core["data"], "acme")
    assert [m["machine"] for m in c.get("/v1/workspaces/ws_1/machines", headers=core["james"]).json()] == ["studio"]
    assert c.get("/v1/workspaces/ws_2/machines", headers=acme).json() == []
    fp = c.get("/v1/workspaces/ws_1/machines", headers=core["james"]).json()[0]["fingerprint"]
    assert c.post("/v1/workspaces/ws_2/machines/studio/approve", headers=acme, json={"fingerprint": fp}).status_code == 404
    key, _ = sealed_key()
    with stream(c, core["mac"], NODE):
        r = c.post("/v1/workspaces/ws_2/terminals", headers=acme,
                   json={"machine": "studio", "kind": "shell", "cols": 80, "rows": 24, "sealed_key": key})
        assert r.status_code == 409


def test_frames_go_only_to_the_app_that_opened_it(core):
    """A terminal is its opening app's (the only one with its key), not every app of its person's; and
    an id that isn't ASCII digits is dropped, not a crash."""
    c, james = core["c"], core["james"]
    mac_app = pair_from(c, james, "Mac app")
    key, _ = sealed_key()
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as phone, stream(c, mac_app, APP) as other:
        tid = c.post("/v1/workspaces/ws_1/terminals", headers=james,
                     json={"machine": "studio", "kind": "shell", "cols": 80, "rows": 24, "sealed_key": key}).json()["id"]
        next_of(node, "command")
        other.send_json({"t": "term", "id": tid, "seq": 0, "data": "AAAA"})        # his, but not the opener: dropped
        other.send_json({"t": "term", "id": "term_\u00b2", "seq": 0, "data": "AAAA"})
        other.send_json({"t": "term_ctl", "id": "term_\u00b2", "op": "close"})
        phone.send_json({"t": "term", "id": tid, "seq": 0, "data": "BBBB"})
        assert next_of(node, "term")["data"] == "BBBB"
        node.send_json({"t": "term", "id": tid, "seq": 0, "data": "CCCC"})
        assert next_of(phone, "term")["data"] == "CCCC"
        other.send_json({"t": "call", "id": 7, "method": "GET", "path": "/v1/me"})
        assert next_of(other, "reply", "term")["t"] == "reply"                     # alive, and sent no frame
        node.send_json({"t": "term", "id": "term_\u00b2", "seq": 1, "data": "x"})
        node.send_json({"t": "call", "id": 8, "method": "GET", "path": "/v1/node/me"})
        assert next_of(node, "reply")["id"] == 8                                   # the node's stream too


@pytest.fixture
def short(monkeypatch):
    monkeypatch.setattr(terminals, "SWEEP_SECONDS", 0.05)
    monkeypatch.setattr(terminals, "MAX_SECONDS", 0.5)


def test_a_terminal_closes_after_its_longest_life(short, core, monkeypatch):
    """A session after 8 hours; a shell has no limit (James's pick, thread 6653 [7831]) unless one is set."""
    c, james = core["c"], core["james"]
    key, _ = sealed_key()
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as app:
        shell = c.post("/v1/workspaces/ws_1/terminals", headers=james,
                       json={"machine": "studio", "kind": "shell", "cols": 80, "rows": 24, "sealed_key": key}).json()["id"]
        next_of(node, "command")
        tid = c.post("/v1/workspaces/ws_1/terminals", headers=james,
                     json={"machine": "studio", "kind": "session", "handle": "scene", "cols": 80, "rows": 24,
                           "sealed_key": key}).json()["id"]
        next_of(node, "command")
        app.send_json({"t": "term", "id": tid, "seq": 0, "data": "AAAA"})     # busy, but not forever
        close = {"t": "term_ctl", "id": tid, "op": "close", "reason": "too long"}
        assert next_of(node, "term_ctl") == close and next_of(app, "term_ctl") == close
        time.sleep(0.6)                                                      # past MAX_SECONDS: the shell stays
        assert int(shell[5:]) in c.app.state.ctx.streams.terminals.live
        monkeypatch.setattr(terminals, "SHELL_MAX_SECONDS", 0.5)             # a cap, in its one constant
        close = {"t": "term_ctl", "id": shell, "op": "close", "reason": "too long"}
        assert next_of(node, "term_ctl") == close and next_of(app, "term_ctl") == close


def test_a_deleted_card_cant_be_answered(core):
    c, james = core["c"], core["james"]
    with stream(c, core["mac"], NODE):
        made = ask(core).json()
        cx = db.connect(core["data"] / "board.db")
        cx.execute("UPDATE messages SET deleted = 1 WHERE id = ?", (int(made["post"][5:]),))
        cx.close()
        assert c.post(f"/v1/workspaces/ws_1/questions/{made['id']}/answer", headers=james,
                      json={"key": "1"}).status_code == 409


def test_the_first_device_is_picked_by_id_when_names_repeat(core, capsys):
    """The first device is the root of trust (shipwright, thread 2800 [4003]): a name two app tokens share
    is refused, each listed to pick from by its id, since anyone with a person's token can make one called
    "James's iPhone"."""
    import argparse

    from messageboard import cli

    phone = make_token(core["data"], "James's iPhone", "member", "human")
    fake = make_token(core["data"], "James's iPhone", "member", "human")
    cx = db.connect(core["data"] / "board.db")
    try:
        cx.execute("UPDATE tokens SET member_id = (SELECT id FROM members WHERE handle = 'james') "
                   "WHERE name = 'James''s iPhone'")
        ids = [r["id"] for r in cx.execute("SELECT id FROM tokens WHERE name = 'James''s iPhone' ORDER BY id")]
    finally:
        cx.close()
    args = argparse.Namespace(action="device", name="James's iPhone", data=str(core["data"]))
    with pytest.raises(SystemExit) as refused:
        cli.cmd_token(args)
    said = str(refused.value)
    assert "2 app tokens are called" in said and f"app_{ids[0]}" in said and f"app_{ids[1]}" in said
    assert "made over the API or CLI" in said and "last used never" in said
    assert rows(core, "SELECT COUNT(*) AS n FROM tokens WHERE paired_at IS NOT NULL AND name = 'James''s iPhone'") \
        == [{"n": 0}]
    cli.cmd_token(argparse.Namespace(action="device", name=f"app_{ids[0]}", data=str(core["data"])))
    assert f"app_{ids[0]}" in capsys.readouterr().out
    key, _ = sealed_key()
    with stream(core["c"], core["mac"], NODE):
        body = {"machine": "studio", "kind": "shell", "cols": 80, "rows": 24, "sealed_key": key}
        assert core["c"].post("/v1/workspaces/ws_1/terminals", headers=phone, json=body).status_code == 201
        assert core["c"].post("/v1/workspaces/ws_1/terminals", headers=fake, json=body).status_code == 403
    with pytest.raises(SystemExit):
        cli.cmd_token(argparse.Namespace(action="device", name="nobody's", data=str(core["data"])))


# ---------------------------------------------------------------- signed by a device (MB-272, terminals-signing.md)


def device_key():
    """An app's Secure Enclave key, as a test makes one: (private key, its public half as the app sends it)."""
    from cryptography.hazmat.primitives import serialization
    from cryptography.hazmat.primitives.asymmetric import ec

    k = ec.generate_private_key(ec.SECP256R1())
    raw = k.public_key().public_bytes(serialization.Encoding.X962, serialization.PublicFormat.UncompressedPoint)
    return k, base64.b64encode(raw).decode()


def sign(k, fingerprint, **fields):
    """A signed request as the apps make one: sorted keys, no spaces, raw r‖s over the prefix and payload."""
    from cryptography.hazmat.primitives import hashes
    from cryptography.hazmat.primitives.asymmetric import ec
    from cryptography.hazmat.primitives.asymmetric.utils import decode_dss_signature

    fields = {"ts": int(time.time()), "nonce": os.urandom(16).hex(), **fields}
    payload = json.dumps(fields, sort_keys=True, separators=(",", ":"))
    r, s = decode_dss_signature(k.sign(b"pointman-sig-v1\n" + payload.encode(), ec.ECDSA(hashes.SHA256())))
    return {"device": fingerprint, "payload": payload,
            "signature": base64.b64encode(r.to_bytes(32, "big") + s.to_bytes(32, "big")).decode()}


def test_a_device_registers_its_key_and_nodes_list_them(core):
    c, james = core["c"], core["james"]
    k, public = device_key()
    r = c.post("/v1/me/devices", headers=james, json={"name": "James's iPhone", "key": public, "kind": "mobile"})
    assert r.status_code == 201, r.text
    d = r.json()
    raw = base64.b64decode(public)
    fp = __import__("hashlib").sha256(raw).hexdigest()[:16].upper()
    assert d["fingerprint"] == "-".join(fp[i:i + 4] for i in range(0, 16, 4)) and d["key"] == public
    assert d["id"].startswith("dev_") and d["current"]
    again = c.post("/v1/me/devices", headers=james, json={"name": "again", "key": public})
    assert again.status_code == 200 and again.json()["id"] == d["id"]
    assert c.post("/v1/me/devices", headers=james, json={"name": "x", "key": base64.b64encode(b"\x04" + b"1" * 64).decode(), "kind": "desktop"}
                  ).status_code == 400                           # not a point on P-256
    admin = make_token(core["data"], "cli", "admin", "human")    # a person's token, not a device's
    assert c.post("/v1/me/devices", headers=admin, json={"name": "x", "key": device_key()[1], "kind": "desktop"}).status_code == 403
    assert [x["id"] for x in c.get("/v1/me/devices", headers=james).json()] == [d["id"]]
    listed = c.get("/v1/node/devices", headers=core["mac"]).json()
    assert listed == {"ws": "ws_1", "devices": [{"id": d["id"], "fingerprint": d["fingerprint"], "key": public,
                                                  "name": "James's iPhone", "handle": "james", "kind": "mobile",
                                                  "state": "waiting", "approved_by": None, "roots_on": []}]}
    assert c.get("/v1/node/devices", headers=james).status_code == 403
    assert c.delete(f"/v1/me/devices/{d['id']}", headers=james).status_code == 204
    assert c.get("/v1/me/devices", headers=james).json() == []
    actions = [r["action"] for r in rows(core, "SELECT action FROM audit WHERE action LIKE 'device.%' ORDER BY id")]
    assert actions == ["device.added", "device.removed"]


def test_a_signed_open_is_checked_and_passed_through(core):
    c, james = core["c"], core["james"]
    k, public = device_key()
    fp = c.post("/v1/me/devices", headers=james, json={"name": "iPhone", "key": public, "kind": "mobile"}).json()["fingerprint"]
    key, _ = sealed_key()
    digest = __import__("hashlib").sha256(base64.b64decode(key)).hexdigest()
    open_id = "open_" + os.urandom(8).hex()
    asked = {"op": "terminal.open", "ws": "ws_1", "machine": "studio", "kind": "session", "handle": "scene",
             "folder": None, "open_id": open_id, "sealed_key_sha256": digest}
    body = {"machine": "studio", "kind": "session", "handle": "scene", "cols": 80,
            "rows": 24, "sealed_key": key, "open_id": open_id}
    url = "/v1/workspaces/ws_1/terminals"
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as app:
        other, _ = device_key()
        for signed, why in ((sign(k, "0000-0000-0000-0000", **asked), "device"),
                            (sign(other, fp, **asked), "doesn't verify"),
                            (sign(k, fp, **{**asked, "kind": "shell"}), "kind"),
                            (sign(k, fp, **{**asked, "sealed_key_sha256": "0" * 64}), "sealed_key_sha256"),
                            (sign(k, fp, **{**asked, "machine": "nixos"}), "machine"),
                            (sign(k, fp, **{**asked, "ts": int(time.time()) - 300}), "ts"),
                            (sign(k, fp, **{**asked, "nonce": "x"}), "nonce"),
                            (sign(k, fp, **{x: v for x, v in asked.items() if x != "folder"}), "folder")):
            r = c.post(url, headers=james, json={**body, "signed": signed})
            assert r.status_code == 400 and why in r.json()["error"]["message"], (why, r.text)
        signed = sign(k, fp, **asked)
        assert c.post(url, headers=james, json={**body, "open_id": None, "signed": signed}).status_code == 400
        r = c.post(url, headers=james, json={**body, "signed": signed})
        assert r.status_code == 201, r.text
        tid = r.json()["id"]
        cmd = next_of(node, "command")
        assert cmd["params"]["signed"] == signed and cmd["params"]["open_id"] == open_id   # unchanged
        # its keys go sealed: plaintext keys from the app are dropped, resize still goes
        app.send_json({"t": "term_ctl", "id": tid, "op": "keys", "on": True})
        app.send_json({"t": "term_ctl", "id": tid, "op": "resize", "cols": 90, "rows": 30})
        assert next_of(node, "term_ctl")["op"] == "resize"
    opened = rows(core, "SELECT detail FROM audit WHERE action = 'terminal.opened'")
    assert json.loads(opened[0]["detail"])["device"] == fp


def test_a_shell_runs_a_command_only_as_its_device_signed_it(core):
    """EXT-16: a shell's command, one line, in a signed open: passed to the node with the signature, kept on the
    terminal and in the audit. Refused on a session, with a control character, too long, unsigned, or other
    than what the device signed."""
    c, james = core["c"], core["james"]
    k, public = device_key()
    fp = c.post("/v1/me/devices", headers=james, json={"name": "iPhone", "key": public, "kind": "mobile"}).json()["fingerprint"]
    key, _ = sealed_key()
    open_id = "open_" + os.urandom(8).hex()
    asked = {"op": "terminal.open", "ws": "ws_1", "machine": "studio", "kind": "shell", "handle": None,
             "folder": "~/x", "open_id": open_id, "command": "nvim .",
             "sealed_key_sha256": __import__("hashlib").sha256(base64.b64decode(key)).hexdigest()}
    body = {"machine": "studio", "kind": "shell", "folder": "~/x", "cols": 80, "rows": 24, "sealed_key": key,
            "open_id": open_id, "command": "nvim ."}
    url = "/v1/workspaces/ws_1/terminals"
    with stream(c, core["mac"], NODE) as node:
        for bad, why in (("nvim .\nrm -rf ~", "control"), ("a\tb", "control"), ("\x1b[2J", "control"),
                         ("\x9b2J", "control"), ("x" * 1025, "1024"), (" ", "a line to run")):
            r = c.post(url, headers=james, json={**body, "command": bad, "signed": sign(k, fp, **{**asked, "command": bad})})
            assert r.status_code == 422 and r.json()["error"]["message"].startswith("command: "), (bad, r.text)
            assert why in r.json()["error"]["message"], (bad, r.text)
        r = c.post(url, headers=james, json={**body, "kind": "session", "handle": "scene", "folder": None})
        assert r.status_code == 422 and "only a shell runs one" in r.json()["error"]["message"], r.text
        r = c.post(url, headers=james, json=body)
        assert r.status_code == 400 and r.json()["error"]["message"] == "command: only a signed open runs one"
        for signed in (sign(k, fp, **{x: v for x, v in asked.items() if x != "command"}),
                       sign(k, fp, **{**asked, "command": "nvim"})):
            r = c.post(url, headers=james, json={**body, "signed": signed})
            assert r.status_code == 400 and "command isn't what's asked" in r.json()["error"]["message"], r.text
        signed = sign(k, fp, **asked)
        r = c.post(url, headers=james, json={**body, "signed": signed})
        assert r.status_code == 201 and r.json()["command"] == "nvim .", r.text
        cmd = next_of(node, "command")
        assert cmd["params"]["command"] == "nvim ." and cmd["params"]["signed"] == signed
        assert [t["command"] for t in c.get(f"{url}?open=1", headers=james).json()] == ["nvim ."]
    assert [r["command"] for r in rows(core, "SELECT command FROM terminals")] == ["nvim ."]
    opened = rows(core, "SELECT detail FROM audit WHERE action = 'terminal.opened'")
    assert json.loads(opened[0]["detail"])["target"] == "~/x: nvim ."
    assert terminals.target_of("shell", None, None, "nvim .") == "~: nvim ."       # the close's too
    assert terminals.target_of("shell", None, "~/x") == "~/x"


def test_a_signed_answer_is_checked_and_passed_through(core):
    c, james = core["c"], core["james"]
    k, public = device_key()
    fp = c.post("/v1/me/devices", headers=james, json={"name": "iPhone", "key": public, "kind": "mobile"}).json()["fingerprint"]
    with stream(c, core["mac"], NODE) as node:
        qid = ask(core).json()["id"]
        q = c.get(f"/v1/workspaces/ws_1/questions/{qid}", headers=james).json()
        assert q["machine"] == "studio" and q["pane"] == "w1:p2"
        asked = {"op": "session.answer", "ws": "ws_1", "machine": "studio", "question": qid, "pane": "w1:p2", "key": "1"}
        url = f"/v1/workspaces/ws_1/questions/{qid}/answer"
        r = c.post(url, headers=james, json={"key": "3", "signed": sign(k, fp, **asked)})
        assert r.status_code == 400 and "key" in r.json()["error"]["message"]
        signed = sign(k, fp, **asked)
        assert c.post(url, headers=james, json={"key": "1", "signed": signed}).status_code == 200
        assert next_of(node, "command")["params"]["signed"] == signed


# ---------------------------------------------------------------- each machine's roots (N2; test_device_network.py)


def test_heartbeats_say_which_devices_each_machine_pinned(core):
    """A node's heartbeat names the devices it has pinned; the last list stays when a heartbeat (the other node
    on the same token) doesn't say, and each machine gives its own in GET …/machines."""
    c, james, mac = core["c"], core["james"], core["mac"]
    _, machine = sealed_key()
    public = base64.b64encode(machine.public_key().public_bytes_raw()).decode()
    assert c.put("/api/agent/machine-key", headers=mac, json={"machine": "studio", "public_key": public}).status_code == 200

    def pinned():
        [m] = c.get("/v1/workspaces/ws_1/machines", headers=james).json()
        return m["devices"]

    assert pinned() == []
    two = ["293E-0000-0000-0000", "1A2B-3C4D-5E6F-7A8B"]
    assert c.post("/v1/node/agent/heartbeat", headers=mac,
                  json={"info": {"hostname": "studio", "node": "rust", "devices": two}}).status_code == 200
    assert pinned() == two
    written = rows(core, "SELECT updated_at FROM machine_devices WHERE machine = 'studio'")
    c.post("/api/agent/heartbeat", headers=mac, json={"info": {"hostname": "studio", "version": "py"}})   # the Python node
    c.post("/v1/node/agent/heartbeat", headers=mac, json={"info": {"hostname": "studio", "devices": two}})
    assert pinned() == two
    assert rows(core, "SELECT updated_at FROM machine_devices WHERE machine = 'studio'") == written   # unchanged: not written
    c.post("/v1/node/agent/heartbeat", headers=mac, json={"info": {"devices": "293E-0000-0000-0000"}})
    assert pinned() == two                                       # not a list: not a report
    c.post("/v1/node/agent/heartbeat", headers=mac,
           json={"info": {"devices": ["293e00000000 0000", "not a fingerprint", 7, "293E-0000-0000-0000"]}})
    assert pinned() == two[:1]                                   # as core shows them, once each
    c.post("/v1/node/agent/heartbeat", headers=mac, json={"info": {"devices": two}})
    c.post("/v1/node/agent/heartbeat", headers=mac, json={"info": {"devices": two[:1]}})
    assert pinned() == two[:1]
    c.post("/v1/node/agent/heartbeat", headers=mac, json={"info": {"devices": []}})
    assert pinned() == []
    # a node token bound to no machine says nothing about any
    other = make_token(core["data"], "nixos", "agent")
    c.post("/v1/node/agent/heartbeat", headers=other, json={"info": {"hostname": "studio", "devices": two}})
    assert pinned() == [] and [r["machine"] for r in rows(core, "SELECT machine FROM machine_devices")] == ["studio"]


# ---------------------------------------------------------------- coming back to a shell (James, thread 6653 [7831])


GONE = {"t": "term_ctl", "op": "closed", "reason": "gone"}
SHELL = {"machine": "studio", "kind": "shell", "cols": 80, "rows": 24}


def test_a_shell_stays_while_no_app_looks_and_its_app_reattaches(fast, core):
    """A shell isn't closed when its app goes, nor when it's idle: its app comes back with `reattach`, and the
    node's `resumed` (a new epoch, its screen next) reaches it. A session still closes as `app gone`."""
    c, james = core["c"], core["james"]
    key, _ = sealed_key()
    with stream(c, core["mac"], NODE) as node:
        with stream(c, james, APP) as app:
            tid = c.post("/v1/workspaces/ws_1/terminals", headers=james, json={**SHELL, "sealed_key": key}).json()["id"]
            next_of(node, "command")
            sid = c.post("/v1/workspaces/ws_1/terminals", headers=james,
                         json={**SHELL, "kind": "session", "handle": "scene", "sealed_key": key}).json()["id"]
            next_of(node, "command")
            node.send_json({"t": "term_ctl", "id": tid, "op": "opened", "cols": 80, "rows": 24})
            next_of(app, "term_ctl")
        assert next_of(node, "term_ctl") == {"t": "term_ctl", "id": sid, "op": "close", "reason": "app gone"}
        time.sleep(1.5)                                       # past the grace and IDLE_SECONDS: the shell stays
        live = c.app.state.ctx.streams.terminals.live
        assert int(tid[5:]) in live and int(sid[5:]) not in live
        with stream(c, james, APP) as app:
            app.send_json({"t": "term_ctl", "id": tid, "op": "reattach", "extra": "dropped"})
            assert next_of(node, "term_ctl") == {"t": "term_ctl", "id": tid, "op": "reattach"}
            app.send_json({"t": "term_ctl", "id": sid, "op": "reattach"})              # closed: gone
            assert next_of(app, "term_ctl") == {**GONE, "id": sid}
            for bad in (0, 1 << 32, "2", None, True):
                node.send_json({"t": "term_ctl", "id": tid, "op": "resumed", "epoch": bad})   # dropped
            node.send_json({"t": "term_ctl", "id": tid, "op": "resumed", "epoch": 1, "screen": True, "key": "x"})
            assert next_of(app, "term_ctl") == {"t": "term_ctl", "id": tid, "op": "resumed", "epoch": 1, "screen": True}
            node.send_json({"t": "term_ctl", "id": tid, "op": "resumed", "epoch": 1})      # never back: dropped
            node.send_json({"t": "term_ctl", "id": tid, "op": "resumed", "epoch": 2, "screen": "yes"})
            assert next_of(app, "term_ctl") == {"t": "term_ctl", "id": tid, "op": "resumed", "epoch": 2}
            node.send_json({"t": "term", "id": tid, "seq": 0, "data": "AAAA"})            # the screen, epoch 2's
            assert next_of(app, "term") == {"t": "term", "id": tid, "seq": 0, "data": "AAAA"}
            app.send_json({"t": "term", "id": tid, "seq": 0, "data": "BBBB"})
            assert next_of(node, "term")["data"] == "BBBB"
    eventually(lambda: rows(core, "SELECT close_reason FROM terminals WHERE id = ?", (int(sid[5:]),))
               == [{"close_reason": "app gone"}])


def test_only_the_opening_app_reattaches(core):
    """Only the app that opened it holds its key: a reattach from another of the person's apps, or another
    person's, is answered `gone`, and the shell carries on."""
    c, james = core["c"], core["james"]
    mac_app = pair_from(c, james, "Mac app")
    key, _ = sealed_key()
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as phone, stream(c, mac_app, APP) as other, \
            stream(c, core["editor"], APP) as stranger:
        tid = c.post("/v1/workspaces/ws_1/terminals", headers=james, json={**SHELL, "sealed_key": key}).json()["id"]
        next_of(node, "command")
        for who in (other, stranger):
            who.send_json({"t": "term_ctl", "id": tid, "op": "reattach"})
            assert next_of(who, "term_ctl") == {**GONE, "id": tid}
        phone.send_json({"t": "term_ctl", "id": tid, "op": "reattach"})
        assert next_of(node, "term_ctl") == {"t": "term_ctl", "id": tid, "op": "reattach"}    # the opener's, only
        node.send_json({"t": "term_ctl", "id": tid, "op": "resumed", "epoch": 1})
        assert next_of(phone, "term_ctl") == {"t": "term_ctl", "id": tid, "op": "resumed", "epoch": 1}
        assert int(tid[5:]) in c.app.state.ctx.streams.terminals.live


def test_a_reattach_while_its_node_is_away_goes_on_once_its_claimed(core):
    c, james = core["c"], core["james"]
    key, _ = sealed_key()
    with stream(c, james, APP) as app:
        with stream(c, core["mac"], NODE) as node:
            tid = c.post("/v1/workspaces/ws_1/terminals", headers=james, json={**SHELL, "sealed_key": key}).json()["id"]
            next_of(node, "command")
        away = {"t": "term_ctl", "id": tid, "op": "away"}
        assert next_of(app, "term_ctl") == away
        app.send_json({"t": "term_ctl", "id": tid, "op": "reattach"})
        assert next_of(app, "term_ctl") == away                  # held: it waits for the node
        with stream(c, core["mac"], NODE) as node:
            node.send_json({"t": "term_ctl", "op": "resume", "terminals": [{"id": tid, "epoch": 1}]})
            assert next_of(app, "term_ctl") == {"t": "term_ctl", "id": tid, "op": "resumed", "epoch": 1}
            assert next_of(node, "term_ctl") == {"t": "term_ctl", "id": tid, "op": "reattach"}
            node.send_json({"t": "term_ctl", "id": tid, "op": "resumed", "epoch": 2, "screen": True})
            assert next_of(app, "term_ctl") == {"t": "term_ctl", "id": tid, "op": "resumed", "epoch": 2, "screen": True}


def test_your_open_terminals_are_listed_and_close_from_any_device(core):
    """GET …/terminals?open=1: the caller's open terminals, from all their devices, each with the device that
    opened it; DELETE closes one from any of them (a shell left on another device stays otherwise)."""
    c, james = core["c"], core["james"]
    mac_app = pair_from(c, james, "Mac app")
    _, public = device_key()
    dev = c.post("/v1/me/devices", headers=james, json={"name": "James's iPhone", "key": public, "kind": "mobile"}).json()
    key, _ = sealed_key()
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as phone, stream(c, mac_app, APP) as mac:
        a = c.post("/v1/workspaces/ws_1/terminals", headers=james,
                   json={**SHELL, "folder": "~/Documents", "sealed_key": key}).json()
        next_of(node, "command")
        assert a["device"] == {"id": dev["id"], "name": "James's iPhone", "current": True}
        b = c.post("/v1/workspaces/ws_1/terminals", headers=mac_app,
                   json={**SHELL, "kind": "session", "handle": "scene", "sealed_key": key}).json()
        next_of(node, "command")
        done = c.post("/v1/workspaces/ws_1/terminals", headers=james, json={**SHELL, "sealed_key": key}).json()["id"]
        next_of(node, "command")
        phone.send_json({"t": "term_ctl", "id": done, "op": "close", "reason": "exit"})
        assert next_of(node, "term_ctl")["id"] == done
        eventually(lambda: rows(core, "SELECT closed_at FROM terminals WHERE id = ?", (int(done[5:]),))[0]["closed_at"])
        listed = c.get("/v1/workspaces/ws_1/terminals?open=1", headers=james)
        assert listed.status_code == 200, listed.text
        assert [(t["id"], t["kind"], t["device"]) for t in listed.json()] == [
            (a["id"], "shell", {"id": dev["id"], "name": "James's iPhone", "current": True}),
            (b["id"], "session", {"id": None, "name": "Mac app", "current": False})]
        first = listed.json()[0]
        assert first["machine"] == "studio" and first["folder"] == "~/Documents" and first["opened_at"] == a["opened_at"]
        assert [t["device"]["current"] for t in c.get("/v1/workspaces/ws_1/terminals?open=1", headers=mac_app).json()] \
            == [False, True]
        assert c.get("/v1/workspaces/ws_1/terminals?open=0", headers=james).status_code == 400
        assert c.get("/v1/workspaces/ws_1/terminals", headers=james).status_code == 400
        for who in (core["editor"], core["scene"], core["mac"]):
            assert c.get("/v1/workspaces/ws_1/terminals?open=1", headers=who).status_code == 403
            assert c.delete(f"/v1/workspaces/ws_1/terminals/{a['id']}", headers=who).status_code == 403
        # closed from another of his devices: its node and the app that opened it hear so
        assert c.delete(f"/v1/workspaces/ws_1/terminals/{b['id']}", headers=james).status_code == 204
        why = {"id": b["id"], "reason": "closed from another device"}
        assert next_of(node, "term_ctl") == {"t": "term_ctl", "op": "close", **why}
        assert next_of(mac, "term_ctl") == {"t": "term_ctl", "op": "closed", **why}
        for gone in (b["id"], done, "term_999"):
            assert c.delete(f"/v1/workspaces/ws_1/terminals/{gone}", headers=james).status_code == 404
        assert [t["id"] for t in c.get("/v1/workspaces/ws_1/terminals?open=1", headers=james).json()] == [a["id"]]
    assert rows(core, "SELECT close_reason FROM terminals WHERE id = ?", (int(b["id"][5:]),)) == [
        {"close_reason": "closed from another device"}]
    assert "/workspaces/{ws}/terminals/{term}" in c.get("/v1/openapi.json").json()["paths"]


def test_the_same_pane_opened_again_from_its_app_closes_the_old_one(core):
    """A layout pane's shell open on another device is 409; opened again from the same app, whose view froze,
    the old one closes (`opened again`) and the new one opens (ttyapp, thread 6653 [7836])."""
    c, james = core["c"], core["james"]
    mac_app = pair_from(c, james, "Mac app")
    key, _ = sealed_key()
    body = {**SHELL, "sealed_key": key, "pane_ref": "pane-ref-0001"}
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as phone:
        old = c.post("/v1/workspaces/ws_1/terminals", headers=james, json=body).json()["id"]
        next_of(node, "command")
        assert c.post("/v1/workspaces/ws_1/terminals", headers=mac_app, json=body).status_code == 409
        new = c.post("/v1/workspaces/ws_1/terminals", headers=james, json=body)
        assert new.status_code == 201, new.text
        assert next_of(node, "term_ctl") == {"t": "term_ctl", "id": old, "op": "close", "reason": "opened again"}
        assert next_of(phone, "term_ctl") == {"t": "term_ctl", "id": old, "op": "closed", "reason": "opened again"}
        assert next_of(node, "command")["params"]["terminal"] == new.json()["id"]
    assert [r["close_reason"] for r in rows(core, "SELECT close_reason FROM terminals ORDER BY id")] == [
        "opened again", None]


def test_signing_out_an_app_closes_its_terminals(core):
    """Only that app held their keys: nothing could come back to them, so they close."""
    c, james = core["c"], core["james"]
    mac_app = pair_from(c, james, "Mac app")
    key, _ = sealed_key()
    with stream(c, core["mac"], NODE) as node:
        tid = c.post("/v1/workspaces/ws_1/terminals", headers=mac_app, json={**SHELL, "sealed_key": key}).json()["id"]
        next_of(node, "command")
        app = next(a["id"] for a in c.get("/v1/apps", headers=james).json() if a["name"] == "Mac app")
        assert c.delete(f"/v1/apps/{app}", headers=james).status_code == 204
        assert next_of(node, "term_ctl") == {"t": "term_ctl", "id": tid, "op": "close", "reason": "app signed out"}
    assert rows(core, "SELECT close_reason FROM terminals") == [{"close_reason": "app signed out"}]
