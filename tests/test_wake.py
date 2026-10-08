"""Waking agents on mentions, with a fake `claude` standing in for Claude Code."""

import os
import stat
import json
import time
import types
from pathlib import Path

import pytest
from fastapi.testclient import TestClient

from messageboard.agent import wake
from messageboard.agent.client import Client
from messageboard.agent.state import State
from messageboard.server.app import create_app
from tests.test_server import make_token

FAKE = """#!/bin/bash
if [[ " $* " == *" --input-format stream-json "* ]]; then
  # a live run: the prompt is the first line on stdin (logged with the arguments); later lines are
  # posts handed to it while it runs (FAKE_LOG.more), each answered with a result, until stdin closes
  IFS= read -r first
  echo "$* $first [cron:${CLAUDE_CODE_DISABLE_CRON:-on}]" | tr '\n' ' ' >> "$FAKE_LOG"; echo >> "$FAKE_LOG"
  if [ -n "$FAKE_LIMIT_TOKEN" ] && [ "$CLAUDE_CODE_OAUTH_TOKEN" = "$FAKE_LIMIT_TOKEN" ]; then
    echo '{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","rateLimitType":"five_hour","resetsAt":4102444800}}'
    echo '{"type":"result","is_error":true,"result":"Claude AI usage limit reached"}'; exit 1
  fi
  while :; do
    sleep ${FAKE_SLEEP:-0}
    if [ -n "$FAKE_FAIL" ]; then echo '{"type":"result","is_error":true,"result":"boom"}'; exit 1; fi
    echo '{"type":"result","is_error":false,"result":"Replied in the thread.","total_cost_usd":0.02}'
    IFS= read -r line || { [ -n "$FAKE_HANG" ] && sleep 300; exit 0; }
    echo "$line" >> "$FAKE_LOG.more"
  done
fi
echo "$* [cron:${CLAUDE_CODE_DISABLE_CRON:-on}]" | tr '\n' ' ' >> "$FAKE_LOG"; echo >> "$FAKE_LOG"
if [ -n "$FAKE_LIMIT_TOKEN" ] && [ "$CLAUDE_CODE_OAUTH_TOKEN" = "$FAKE_LIMIT_TOKEN" ]; then
  echo '{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","rateLimitType":"five_hour","resetsAt":4102444800}}'
  echo '{"type":"result","is_error":true,"result":"Claude AI usage limit reached"}'; exit 1
fi
sleep ${FAKE_SLEEP:-0}
if [ -n "$FAKE_FAIL" ]; then echo '{"type":"result","is_error":true,"result":"boom"}'; exit 1; fi
echo '{"type":"result","is_error":false,"result":"Replied in the thread.","total_cost_usd":0.02}'
"""


@pytest.fixture(autouse=True)
def isolated(tmp_path, monkeypatch):
    """Never touch the real ~/.config/message-board, ~/.claude.json or ~/.claude transcripts."""
    from messageboard.agent.sessions import Finder
    monkeypatch.setattr(wake, "MCP_DIR", tmp_path / "wake-mcp")
    monkeypatch.setattr(wake, "Finder", lambda: Finder(tmp_path / "projects", tmp_path / "sessions"))
    real = wake.board_mcp_config
    monkeypatch.setattr(wake, "board_mcp_config",
                        lambda agent, claude_json=None, **kw: real(agent, claude_json or tmp_path / "no-claude.json",
                                                                    **kw))
    override = wake.board_override
    monkeypatch.setattr(wake, "board_override",
                        lambda agent, claude_json=None, **kw: override(agent, claude_json or tmp_path / "no-claude.json",
                                                                        **kw))


@pytest.fixture
def world(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setattr(wake, "RUN_LOGS", tmp_path / "runs")
    app = create_app(tmp_path / "server")
    fake = tmp_path / "claude"
    fake.write_text(FAKE)
    fake.chmod(fake.stat().st_mode | stat.S_IEXEC)
    monkeypatch.setenv("FAKE_LOG", str(tmp_path / "calls.log"))
    project = tmp_path / "scene-project"
    project.mkdir()
    mac = make_token(tmp_path / "server", "mac", "daemon", "agent")
    james = make_token(tmp_path / "server", "james", "member", "human")
    make_token(tmp_path / "server", "scene", "member", "agent")
    cfg_path = tmp_path / "wake.toml"
    wake.save(wake.WakeConfig(claude=str(fake), max_runs_per_hour=3,
                              agents=[wake.WakeAgent("scene", project)]), cfg_path)
    with TestClient(app) as http:
        client = Client("http://test", "x")
        http.headers.update({"Authorization": mac["Authorization"]})
        client.http = http
        waker = wake.Waker(client, State(tmp_path / "state.db"), cfg_path)
        waker.tick()   # first sight of each agent: sets its baseline
        yield {"http": http, "james": james, "waker": waker, "tmp": tmp_path, "cfg": cfg_path}


def general(http, headers):
    return next(c["id"] for c in http.get("/api/channels", headers=headers).json() if c.get("name") == "general")


def settle(waker, timeout=10):
    """Tick until no run is in progress."""
    deadline = time.time() + timeout
    while waker.runs and time.time() < deadline:
        time.sleep(0.2)
        waker.tick()


def test_mention_starts_a_run_and_replies_resume_the_session(world):
    http, james, waker, tmp = world["http"], world["james"], world["waker"], world["tmp"]
    ch = general(http, james)
    msg = http.post(f"/api/channels/{ch}/messages", json={"body": "@scene relight the loft please"},
                    headers=james).json()
    waker.tick()
    assert "scene" in waker.runs
    runs = http.get("/api/runs", params={"active": "true"}, headers=james).json()
    assert runs[0]["handle"] == "scene" and runs[0]["trigger_message_id"] == msg["id"]
    # the agent acknowledges with 👀
    got = http.get(f"/api/messages/{msg['id']}", headers=james).json()
    assert got["reactions"][0]["emoji"] == "👀" and got["reactions"][0]["handles"] == ["scene"]

    settle(waker)
    done = http.get("/api/runs", headers=james).json()[0]
    assert done["status"] == "done" and done["cost_usd"] == 0.02 and done["summary"] == "Replied in the thread."
    first_call = (tmp / "calls.log").read_text().splitlines()[0]
    assert "--session-id" in first_call and "--permission-mode auto" in first_call and "relight the loft" in first_call
    assert "[cron:1]" in first_call         # never its session's scheduled check-ins (thread 1018 [2630])

    # the same message doesn't wake it again, even though the fake never took it from the inbox
    waker.tick()
    assert not waker.runs

    # a reply in the thread resumes the same session
    http.post(f"/api/channels/{ch}/messages", json={"body": "and warmer light", "thread_id": msg["id"]},
              headers=james)
    http.post(f"/api/channels/{ch}/messages", json={"body": "@scene ping", "thread_id": msg["id"]}, headers=james)
    waker.tick()
    settle(waker)
    calls = (tmp / "calls.log").read_text().splitlines()
    session = first_call.split("--session-id ")[1].split()[0]
    assert len(calls) == 2 and f"--resume {session}" in calls[1]
    # Claude Code reports a resumed session's running total (the fake: still 0.02), so this run cost nothing
    assert http.get("/api/runs", headers=james).json()[0]["cost_usd"] == 0


def test_failures_are_reported_in_the_thread(world, monkeypatch):
    http, james, waker = world["http"], world["james"], world["waker"]
    monkeypatch.setenv("FAKE_FAIL", "1")
    ch = general(http, james)
    msg = http.post(f"/api/channels/{ch}/messages", json={"body": "@scene break"}, headers=james).json()
    waker.tick()
    settle(waker)
    assert http.get("/api/runs", headers=james).json()[0]["status"] == "failed"
    replies = http.get(f"/api/messages/{msg['id']}/thread", headers=james).json()["replies"]
    assert replies[0]["author"]["handle"] == "mac" and "couldn't finish" in replies[0]["body"]
    # the Mac's note doesn't wake the agent again
    waker.tick()
    assert not waker.runs


def test_runs_per_hour_cap(world):
    http, james, waker = world["http"], world["james"], world["waker"]
    ch = general(http, james)
    for i in range(4):
        http.post(f"/api/channels/{ch}/messages", json={"body": f"@scene task {i}"}, headers=james)
        waker.tick()
        settle(waker)
    runs = http.get("/api/runs", headers=james).json()
    assert len(runs) == 3   # the fourth is held back
    thread_notes = http.get("/api/inbox", headers=james).json()["items"]
    assert any("Paused scene" in i["message"]["body"] for i in thread_notes)


def test_stop_from_the_app(world, monkeypatch):
    http, james, waker = world["http"], world["james"], world["waker"]
    monkeypatch.setenv("FAKE_SLEEP", "30")
    ch = general(http, james)
    http.post(f"/api/channels/{ch}/messages", json={"body": "@scene long job"}, headers=james)
    waker.tick()
    run = waker.runs["scene"]
    http.post(f"/api/runs/{run.run_id}/cancel", headers=james)
    waker.tick()
    assert not waker.runs
    assert http.get("/api/runs", headers=james).json()[0]["status"] == "cancelled"
    with pytest.raises(ProcessLookupError):
        os.kill(run.pid, 0)


def test_enabling_an_agent_ignores_its_backlog(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setattr(wake, "RUN_LOGS", tmp_path / "runs")
    app = create_app(tmp_path / "server")
    mac = make_token(tmp_path / "server", "mac", "daemon", "agent")
    james = make_token(tmp_path / "server", "james", "member", "human")
    make_token(tmp_path / "server", "scene", "member", "agent")
    (tmp_path / "p").mkdir()
    cfg_path = tmp_path / "wake.toml"
    wake.save(wake.WakeConfig(claude="/bin/false", agents=[wake.WakeAgent("scene", tmp_path / "p")]), cfg_path)
    with TestClient(app) as http:
        ch = general(http, james)
        http.post(f"/api/channels/{ch}/messages", json={"body": "old news @scene"}, headers=james)
        client = Client("http://test", "x")
        http.headers.update({"Authorization": mac["Authorization"]})
        client.http = http
        waker = wake.Waker(client, State(tmp_path / "state.db"), cfg_path)
        waker.tick()
        waker.tick()
        assert not waker.runs
        # a message from the Mac itself never wakes anyone
        http.post(f"/api/channels/{ch}/messages", json={"body": "@scene dailies are in"}, headers=mac)
        waker.tick()
        assert not waker.runs


def test_thanks_in_a_thread_doesnt_start_a_session(world):
    http, james, waker, tmp = world["http"], world["james"], world["waker"], world["tmp"]
    ch = general(http, james)
    msg = http.post(f"/api/channels/{ch}/messages", json={"body": "@scene relight the loft please"},
                    headers=james).json()
    waker.tick()
    settle(waker)
    http.post(f"/api/channels/{ch}/messages", json={"body": "@scene Perfect, thanks! That's all.", "thread_id": msg["id"]},
              headers=james)
    waker.tick()
    assert not waker.runs and len((tmp / "calls.log").read_text().splitlines()) == 1
    # a follow-up with an actual question still wakes it
    http.post(f"/api/channels/{ch}/messages", json={"body": "@scene thanks! can you warm it up too?",
                                                     "thread_id": msg["id"]}, headers=james)
    waker.tick()
    assert "scene" in waker.runs
    settle(waker)


def test_the_cli_is_allowed_whatever_wake_toml_says():
    """James, thread 2318 [3138]: a session the node starts may run `pointman` (and `mb`), every command,
    with no prompt, even with a wake.toml that lists its own allowed tools or none."""
    tools = wake.session_tools([])
    for cmd in ("post", "secrets run", "vault run", "node list", "node restart", "node add", "projects", "push",
                "machine fingerprint", "wake", "restart", "agents", "list"):
        assert f"Bash(pointman {cmd}:*)" in tools and f"Bash(mb {cmd}:*)" not in tools      # `mb` is gone (MB-232)
    # those that act with the admin token, and core's own, still ask ([3151]): adding a secret is a person's
    for cmd in ("member", "nodes", "integrations", "health", "machine", "token", "pair", "core", "serve", "launchd",
                "secrets", "vault", "secrets add", "vault add", "secrets remove", "agent", "init", "add",
                "upgrade", "remove",
                # an agent widening its own node's allowlist, or pinning a device (pm-cli, 4555 [4714]), or
                # starting a node of its own choosing, asks too
                "node", "node allow", "node service", "node open", "run", "agent run", "agent init"):
        assert not any(t in (f"Bash(pointman {cmd}:*)", f"Bash(mb {cmd}:*)") for t in tools)
    assert not any(t in ("Bash(pointman:*)", "Bash(mb:*)") for t in tools)
    assert wake.session_tools(["Read", "Bash(mb post:*)"])[:4] == ["Read", "Bash(mb post:*)", "mcp__pointman",
                                                                  "mcp__message-board"]
    # the board's tools under either name (MB-115): woken runs call it `pointman`, people's entries may not yet
    assert {"mcp__pointman", "mcp__message-board"} <= set(wake.session_tools([]))


def test_woken_sessions_get_the_messages_and_the_board_tools(world):
    http, james, waker, tmp = world["http"], world["james"], world["waker"], world["tmp"]
    ch = general(http, james)
    root = http.post(f"/api/channels/{ch}/messages", json={"body": "Loft v3 is up"}, headers=james).json()
    http.post(f"/api/channels/{ch}/messages", json={"body": "@scene the window light is too blue, warm it up?",
                                                     "thread_id": root["id"]}, headers=james)
    waker.tick()
    settle(waker)
    call = (tmp / "calls.log").read_text().splitlines()[0]
    # the board's tools, and Pointman's own CLI, every command (James, thread 2318 [3138])
    assert "--allowedTools mcp__message-board mcp__pointman Bash(pointman post:*) Bash(pointman push:*)" in call
    # the prompt carries the thread so far and says exactly how to reply
    assert "Loft v3 is up" in call and f"post_message(thread_id={root['id']}" in call and "leave the @ off" in call
    # and the waker took the message from the agent's inbox for it
    from messageboard.server import db as _db
    conn = _db.connect(tmp / "server" / "board.db")
    cursor, top = conn.execute("SELECT inbox_cursor FROM members WHERE handle = 'scene'").fetchone()[0], \
        conn.execute("SELECT MAX(id) FROM messages").fetchone()[0]
    assert cursor >= top - 1   # (the Mac's failure/finish notes aren't for scene anyway)


def test_thanks_detection():
    from messageboard.server.board import is_thanks

    for text in ["thanks!", "Perfect, thanks! That's all.", "thank you so much @claude", "cheers", "great work, thx",
                 "Thanks, that's exactly what I needed"]:
        assert is_thanks(text), text
    for text in ["ok", "yes do it", "thanks, go ahead", "thanks? did it work", "thanks, now make it warmer",
                 "👍", "", "Thanks. Next: render the loft at 4K and post it in #scene when it's done please"]:
        assert not is_thanks(text), text


def test_waker_long_polls_so_mentions_start_agents_at_once(world):
    import threading

    http, james, waker = world["http"], world["james"], world["waker"]
    ch = general(http, james)
    assert waker.wait_for_work(0.2)          # first call: returns the current state straight away
    got = {}

    def wait():
        t = time.monotonic()
        got["ok"] = waker.wait_for_work(15)
        got["s"] = time.monotonic() - t

    th = threading.Thread(target=wait)
    th.start()
    time.sleep(0.5)
    msg = http.post(f"/api/channels/{ch}/messages", json={"body": "@scene quick one"}, headers=james).json()
    th.join(10)
    assert got["ok"] and got["s"] < 3, got
    assert any(i["id"] == msg["id"] for i in waker.pending["scene"])
    waker.tick()                              # uses what the long poll brought back
    assert "scene" in waker.runs
    settle(waker)


def test_woken_sessions_get_only_the_board_and_project_servers(tmp_path, monkeypatch):
    import json

    monkeypatch.setattr(wake, "MCP_DIR", tmp_path / "mcp")
    project = tmp_path / "scene"
    project.mkdir()
    (project / ".mcp.json").write_text(json.dumps({"mcpServers": {"blender": {"command": "blender-mcp"}}}))
    claude_json = tmp_path / ".claude.json"
    claude_json.write_text(json.dumps({
        "mcpServers": {"message-board": {"type": "http", "url": "https://b/mcp", "headers": {"Authorization": "Bearer user"}},
                       "linear": {"type": "http", "url": "https://linear"}},
        "projects": {str(project): {"mcpServers": {
            "message-board": {"type": "http", "url": "https://b/mcp", "headers": {"Authorization": "Bearer scene"}}}}}}))
    path = wake.board_mcp_config(wake.WakeAgent("scene", project), claude_json)
    servers = json.loads(path.read_text())["mcpServers"]
    assert set(servers) == {"pointman", "blender"}                     # not the user's other servers
    assert servers["pointman"]["headers"]["Authorization"] == "Bearer scene"   # the project's identity wins
    assert oct(path.stat().st_mode)[-3:] == "600"
    # an agent without a project identity uses the user-scope board connection
    other = tmp_path / "other"
    other.mkdir()
    servers = json.loads(wake.board_mcp_config(wake.WakeAgent("claude", other), claude_json).read_text())["mcpServers"]
    assert set(servers) == {"pointman"} and servers["pointman"]["headers"]["Authorization"] == "Bearer user"
    # no board connection anywhere: leave the session as it was
    assert wake.board_mcp_config(wake.WakeAgent("x", other), tmp_path / "missing.json") is None


def test_waker_takes_only_what_the_prompt_shows(world):
    """More than 10 new messages: the prompt carries 10, the rest stay in the agent's inbox."""
    from messageboard.server import db as _db

    http, james, waker, tmp = world["http"], world["james"], world["waker"], world["tmp"]
    ch = general(http, james)
    ids = [http.post(f"/api/channels/{ch}/messages", json={"body": f"@scene item {n}"}, headers=james).json()["id"]
           for n in range(12)]
    long = "@scene " + "please check this very carefully " * 80      # ~2,600 characters
    ids.append(http.post(f"/api/channels/{ch}/messages", json={"body": long}, headers=james).json()["id"])
    waker.tick()
    conn = _db.connect(tmp / "server" / "board.db")
    cursor = conn.execute("SELECT inbox_cursor FROM members WHERE handle = 'scene'").fetchone()[0]
    assert cursor == ids[9]           # taken through the 10th, not the 13th
    settle(waker)
    call = (tmp / "calls.log").read_text().splitlines()[0]
    assert "item 9" in call and "item 10" not in call and "3 more still in your inbox" in call
    # the rest wake it again once that run is done (same thread: the session is resumed)
    waker.tick()
    settle(waker)
    calls = (tmp / "calls.log").read_text().splitlines()
    assert len(calls) == 2 and "item 10" in calls[1] and "cut short" in calls[1]


def test_long_messages_are_marked_as_cut_in_the_prompt():
    item = {"id": 7, "thread_id": None, "why": "mention", "author": "james", "channel": "#general",
            "body": "x " * 3000, "length": 6000, "root": 7, "context": []}
    text = wake.prompt_v3("scene", [item])
    assert "cut short: get_message(7) has all of it" in text
    short = {**item, "body": "hi", "length": 2}
    assert "cut short" not in wake.prompt_v3("scene", [short])


def test_a_session_mentioned_by_name_is_forked_when_open_and_resumed_when_closed(world):
    """An agent session that's a member of its own (server/sessions.py) wakes as itself: the
    same conversation, forked if it's open (so the open one isn't disturbed), else resumed."""
    http, james, waker, tmp = world["http"], world["james"], world["waker"], world["tmp"]
    from messageboard.server import db as _db
    folder = tmp / "message-board"
    folder.mkdir()
    conn = _db.connect(tmp / "server" / "board.db")
    claude = conn.execute("INSERT INTO members (handle, name, kind, created_at) VALUES ('claude', 'Claude', 'agent', 0) "
                          "RETURNING id").fetchone()[0]
    conn.execute("""INSERT INTO members (handle, name, kind, created_at, wake, session_id, parent_id, cwd, machine,
                    session_status) VALUES ('message-board-56', 'message-board-56', 'agent', 0, 1, 'S1', ?, ?, ?,
                    'idle')""", (claude, str(folder), "studio"))
    http.post("/api/agent/heartbeat", json={"info": {}})
    waker.machine = "studio"
    ch = general(http, james)
    log = tmp / "calls.log"
    http.post(f"/api/channels/{ch}/messages", json={"body": "@message-board-56 status?"}, headers=james)
    assert waker.wait_for_work(0)
    waker.tick()
    assert "message-board-56" in waker.runs
    settle(waker)
    first = log.read_text().splitlines()[-1]
    assert "--resume S1 --fork-session --session-id" in first
    # closed now: the next mention resumes the session itself
    conn.execute("UPDATE members SET session_status = 'closed' WHERE handle = 'message-board-56'")
    http.post(f"/api/channels/{ch}/messages", json={"body": "@message-board-56 and now?"}, headers=james)
    assert waker.wait_for_work(0)
    waker.tick()
    run = http.get("/api/runs", params={"active": "true"}, headers=james).json()[0]
    assert run["handle"] == "message-board-56" and run["session_id"] == "S1"
    settle(waker)
    second = log.read_text().splitlines()[-1]
    assert "--resume S1" in second and "--fork-session" not in second
    # another Mac's session isn't started here
    waker.machine = "laptop"
    http.post(f"/api/channels/{ch}/messages", json={"body": "@message-board-56 hello?"}, headers=james)
    assert waker.wait_for_work(0)
    waker.tick()
    assert "message-board-56" not in waker.runs


def test_the_mac_finds_which_session_made_a_call(tmp_path):
    import json as _json

    from messageboard.agent import sessions as mac_sessions
    registry, projects = tmp_path / "sessions", tmp_path / "projects"
    registry.mkdir()
    (projects / "-Users-j-message-board").mkdir(parents=True)
    (registry / "1.json").write_text(_json.dumps({"pid": os.getpid(), "sessionId": "S1", "name": "message-board-56",
                                                  "cwd": "/Users/j/message-board", "status": "idle",
                                                  "startedAt": 1790000000000}))
    (registry / "2.json").write_text(_json.dumps({"pid": 999999, "sessionId": "S9", "name": "gone"}))
    live = mac_sessions.live_sessions(registry)
    assert [(s["session_id"], s["name"], s["status"]) for s in live] == [("S1", "message-board-56", "idle")]
    t = projects / "-Users-j-message-board" / "S1.jsonl"
    t.write_text('{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_x1"}]}}\n')
    finder = mac_sessions.Finder(projects, registry)
    assert finder.find("toolu_x1") == "S1"
    assert finder.find("toolu_nope") is None
    # a session the registry doesn't list, written just now, is found too
    (projects / "-Users-j-message-board" / "S7.jsonl").write_text('{"id":"toolu_x7"}\n')
    assert finder.resolve(["toolu_x7", "toolu_nope"], waits=(0,)) == {"toolu_x7": "S7", "toolu_nope": None}


def test_scratch_sessions_arent_reported_to_the_board(tmp_path):
    import tempfile

    from messageboard.agent.daemon import STATE_DIR, _board_session
    assert _board_session("/Users/j/Documents/youtube") and _board_session(None)    # no folder: kept, as before
    for scratch in (tempfile.gettempdir() + "/mbx-coding_scope-77/agent", "/tmp/patchbay-sp-test", "/private/tmp/x"):
        assert not _board_session(scratch), scratch
    assert not _board_session(str(STATE_DIR / "extensions" / "opendesign" / "od" / "projects" / "p"))


def test_the_mac_reports_each_sessions_board_token_hash(tmp_path):
    import hashlib
    import json as _json

    from messageboard.agent import sessions as mac_sessions
    registry = tmp_path / "sessions"
    registry.mkdir()
    for pid, sid, cwd in ((os.getpid(), "S1", "/Users/j/youtube"), (os.getppid(), "S2", "/Users/j/youtube/scene")):
        (registry / f"{sid}.json").write_text(_json.dumps({"pid": pid, "sessionId": sid, "name": sid, "cwd": cwd}))
    claude_json = tmp_path / "claude.json"
    claude_json.write_text(_json.dumps({
        "mcpServers": {"message-board": {"headers": {"Authorization": "Bearer user-token"}}},
        "projects": {"/Users/j/youtube/scene": {"mcpServers": {"message-board": {
            "headers": {"Authorization": "Bearer scene-token"}}}}}}))
    got = {s["session_id"]: s["token_hash"] for s in mac_sessions.live_sessions(registry, claude_json)}
    h = lambda t: hashlib.sha256(t.encode()).hexdigest()   # noqa: E731
    assert got == {"S1": h("user-token"), "S2": h("scene-token")}


def test_a_woken_session_says_who_it_is_in_its_mcp_config(tmp_path):
    import json as _json
    project = tmp_path / "proj"
    project.mkdir()
    cj = tmp_path / "claude.json"
    cj.write_text(_json.dumps({"mcpServers": {"message-board": {"type": "http", "url": "https://b/mcp",
                                                                "headers": {"Authorization": "Bearer t"}}}}))
    path = wake.board_mcp_config(wake.WakeAgent("message-board-56", project), cj, session_id="F1", machine="Mac")
    board = _json.loads(path.read_text())["mcpServers"]["pointman"]
    assert board["headers"] == {"Authorization": "Bearer t", "X-MB-Session": "F1", "X-MB-Machine": "Mac"}


def test_another_agents_post_in_a_thread_doesnt_wake_the_agents_in_it(world, monkeypatch):
    """A person's reply in a thread an agent is in wakes it; another agent's post there doesn't
    (that agent @mentions it to ask for something)."""
    http, james, waker, tmp = world["http"], world["james"], world["waker"], world["tmp"]
    monkeypatch.setenv("MB_AGENT_REST", "1")
    editor = make_token(tmp / "server", "editor", "member", "agent")
    ch = general(http, james)
    msg = http.post(f"/api/channels/{ch}/messages", json={"body": "@scene relight the loft please"},
                    headers=james).json()
    waker.tick()
    settle(waker)
    # scene is in the thread now (its run reacted); an update from another agent doesn't wake it
    from messageboard.server import db as _db
    conn = _db.connect(tmp / "server" / "board.db")
    scene_id = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
    conn.execute("INSERT INTO messages (channel_id, author_id, body, kind, thread_id, created_at) "
                 "VALUES (?, ?, 'Relit, 4200K.', 'message', ?, ?)", (ch, scene_id, msg["id"], time.time()))
    editor_id = conn.execute("SELECT id FROM members WHERE handle = 'editor'").fetchone()[0]
    conn.execute("INSERT INTO messages (channel_id, author_id, body, kind, thread_id, created_at) "
                 "VALUES (?, ?, 'FYI the cut uses this shot.', 'message', ?, ?)",
                 (ch, editor_id, msg["id"], time.time()))
    waker.tick()
    assert not waker.runs
    # James answering in the thread does
    http.post(f"/api/channels/{ch}/messages", json={"body": "Can you make it a bit warmer?", "thread_id": msg["id"]},
              headers=james)
    waker.tick()
    assert "scene" in waker.runs
    settle(waker)
    assert editor


def iso(t: float) -> str:
    from datetime import datetime, timezone
    return datetime.fromtimestamp(t, timezone.utc).isoformat().replace("+00:00", "Z")


def entry(when: float, *content) -> str:
    import json as _json
    return _json.dumps({"type": "assistant", "timestamp": iso(when), "message": {"content": list(content)}}) + "\n"


def test_following_what_a_session_is_doing(tmp_path):
    """The Mac reads a run's transcript as Claude Code writes it: the latest step in a few words,
    and the tool calls since the run started (a fork's transcript starts with its history)."""
    started = time.time()
    t = tmp_path / "s.jsonl"
    t.write_text(entry(started - 60, {"type": "tool_use", "name": "Read", "input": {"file_path": "/x/old.py"}}))
    f = wake.Follower(t, started)
    assert f.update() == (None, 0)
    with open(t, "a") as out:
        out.write(entry(started + 1, {"type": "text", "text": "Looking at the loft scene.\nThen more."}))
        out.write(entry(started + 2, {"type": "tool_use", "name": "Edit", "input": {"file_path": "/x/loft.py"}}))
        out.write(entry(started + 3, {"type": "text", "text": "Now the lights."})[:30])      # still being written
    assert f.update() == ("Editing loft.py", 1)
    with open(t, "a") as out:
        out.write(entry(started + 3, {"type": "text", "text": "Now the lights."})[30:])
    assert f.update() == ("Now the lights.", 1)
    assert wake.step_text({"name": "Bash", "input": {"command": "pytest -q", "description": "Running the tests"}}) \
        == "Running the tests"
    assert wake.step_text({"name": "mcp__message-board__post_message", "input": {}}) == "Posting on the board"
    assert wake.step_text({"name": "mcp__pointman__post_message", "input": {}}) == "Posting on the board"
    assert wake.step_text({"name": "Grep", "input": {"pattern": "x"}}) == "Searching the code"
    assert wake.step_text({"name": "mcp__claude_ai_Linear__list_issues", "input": {}}) == "Using claude_ai_Linear"


def test_the_board_hears_what_a_woken_session_is_doing(world, monkeypatch):
    http, james, waker, tmp = world["http"], world["james"], world["waker"], world["tmp"]
    monkeypatch.setenv("FAKE_SLEEP", "3")
    ch = general(http, james)
    http.post(f"/api/channels/{ch}/messages", json={"body": "@scene relight the loft please"}, headers=james)
    waker.tick()
    r = waker.runs["scene"]

    def rev():
        return next(c["rev"] for c in http.get("/api/changes", params={"wait": 0}, headers=james).json()["channels"]
                    if c["id"] == ch)
    before = rev()
    waker.tick()                                  # no transcript yet: nothing to say
    assert http.get("/api/runs", params={"active": "true"}, headers=james).json()[0]["activity"] is None
    folder = tmp / "projects" / "-scene-project"
    folder.mkdir(parents=True)
    (folder / f"{r.session_id}.jsonl").write_text(entry(r.started + 1, {"type": "tool_use", "name": "Bash", "input": {
        "command": "blender -b loft.blend", "description": "Rendering the loft"}}))
    waker.tick()
    run = http.get("/api/runs", params={"active": "true"}, headers=james).json()[0]
    assert (run["activity"], run["steps"]) == ("Rendering the loft", 1)
    assert rev() != before                        # so an open app reloads the thread and shows it
    settle(waker)


def test_adding_an_agent_again_keeps_its_cli_and_mcp_servers(tmp_path, monkeypatch):
    import argparse

    from messageboard import cli

    path = tmp_path / "wake.toml"
    real_load, real_save = wake.load, wake.save
    monkeypatch.setattr(wake, "load", lambda p=path: real_load(p))
    monkeypatch.setattr(wake, "save", lambda cfg, p=path: real_save(cfg, p))
    old, new = tmp_path / "old", tmp_path / "new"
    old.mkdir(), new.mkdir()
    cfg = wake.load()
    cfg.agents = [wake.WakeAgent("thumbs", old, "opus", mcp="all", type="codex")]
    wake.save(cfg)
    cli.cmd_wake(argparse.Namespace(action="add", handle="@thumbs", dir=str(new), model=None))
    a = wake.load().agent("thumbs")
    assert (a.dir, a.model, a.mcp, a.type) == (new.resolve(), "opus", "all", "codex")
    cli.cmd_wake(argparse.Namespace(action="add", handle="scene", dir=str(new), model=None))
    a = wake.load().agent("scene")
    assert (a.mcp, a.type) == ("board", "claude")


def test_a_post_in_a_running_sessions_thread_goes_into_it(world, monkeypatch):
    """A reply in the thread a run is working on reaches that session at once (stream-json input),
    instead of waiting for the run to end; a post in another thread still waits for it."""
    http, james, waker, tmp = world["http"], world["james"], world["waker"], world["tmp"]
    monkeypatch.setenv("FAKE_SLEEP", "1")
    ch = general(http, james)
    root = http.post(f"/api/channels/{ch}/messages", json={"body": "@scene relight the loft"}, headers=james).json()
    waker.tick()
    assert "scene" in waker.runs and waker.runs["scene"].live
    reply = http.post(f"/api/channels/{ch}/messages", json={"body": "@scene and warmer, please", "thread_id": root["id"]},
                      headers=james).json()
    waker.tick()
    # in the session now: 👀 from scene, and out of its inbox, so it won't start another run
    got = http.get(f"/api/messages/{reply['id']}", headers=james).json()
    assert [(r["emoji"], r["handles"]) for r in got["reactions"]] == [("👀", ["scene"])]
    other = http.post(f"/api/channels/{ch}/messages", json={"body": "@scene and the barn?"}, headers=james).json()
    waker.tick()
    settle(waker)
    assert "and warmer, please" in (tmp / "calls.log.more").read_text()
    assert "@scene and the barn?" not in (tmp / "calls.log.more").read_text()
    # two runs, not three: the reply went into the first; the other thread's post got its own once it was done
    runs = http.get("/api/runs", headers=james).json()
    assert sorted((r["trigger_message_id"], r["status"]) for r in runs) == [(root["id"], "done"), (other["id"], "done")]
    assert len((tmp / "calls.log").read_text().splitlines()) == 2


def test_a_live_run_that_dies_at_once_is_reported_failed(world, monkeypatch):
    """If Claude Code exits before taking its prompt, the run still ends as failed in the thread,
    rather than staying 'running' with the waker stuck."""
    http, james, waker, tmp = world["http"], world["james"], world["waker"], world["tmp"]
    dead = tmp / "dead-claude"
    dead.write_text("#!/bin/bash\necho 'no such flag' >&2\nexit 2\n")
    dead.chmod(0o755)
    waker.cfg.claude = str(dead)
    monkeypatch.setattr(wake, "send_user", lambda proc, text: (_ for _ in ()).throw(BrokenPipeError(32, "Broken pipe")))
    ch = general(http, james)
    http.post(f"/api/channels/{ch}/messages", json={"body": "@scene anything"}, headers=james)
    waker.tick()
    settle(waker)
    run = http.get("/api/runs", headers=james).json()[0]
    assert run["status"] == "failed" and "no such flag" in run["error"]


def test_woken_runs_reach_the_board_through_mb_mcp(tmp_path, monkeypatch):
    """board_mcp = "local": a run's board is `mb mcp` on this machine (stdio: nothing on the network to
    connect), with the agent's own address and token and the run's session and machine. An agent with
    every server gets it as an override of the user's remote board of the same name."""
    import json

    monkeypatch.setattr(wake, "MCP_DIR", tmp_path / "mcp")
    project = tmp_path / "scene"
    project.mkdir()
    claude_json = tmp_path / ".claude.json"
    claude_json.write_text(json.dumps({
        "mcpServers": {"message-board": {"type": "http", "url": "https://b/mcp", "headers": {"Authorization": "Bearer user"}}},
        "projects": {str(project): {"mcpServers": {
            "message-board": {"type": "http", "url": "https://b/mcp", "headers": {"Authorization": "Bearer scene"}}}}}}))
    path = wake.board_mcp_config(wake.WakeAgent("scene", project), claude_json, session_id="S1", machine="studio",
                                 local=True)
    board = json.loads(path.read_text())["mcpServers"]["pointman"]
    assert board["type"] == "stdio" and board["args"] == ["mcp"] and board["command"].endswith("/pointman")
    assert board["env"] == {"MB_BOARD_URL": "https://b", "MB_BOARD_TOKEN": "scene", "MB_SESSION": "S1",
                            "MB_MACHINE": "studio"}
    over = wake.board_override(wake.WakeAgent("claude", tmp_path / "elsewhere", mcp="all"), claude_json,
                               session_id="S2", machine="studio")
    servers = json.loads(over.read_text())["mcpServers"]
    assert set(servers) == {"message-board"} and servers["message-board"]["env"]["MB_BOARD_TOKEN"] == "user"
    assert oct(over.stat().st_mode)[-3:] == "600"


def test_the_rust_node_is_found_by_its_new_name(tmp_path, monkeypatch):
    """node_update installs the Rust node as `pointman-node`; `mb-node` is from before the rename."""
    bin_ = tmp_path / ".local/bin"
    bin_.mkdir(parents=True)
    monkeypatch.setenv("HOME", str(tmp_path))
    monkeypatch.setenv("PATH", str(tmp_path / "empty"))
    assert wake.node_command() is None
    (bin_ / "mb-node").write_text("")
    assert wake.node_command() == str(bin_ / "mb-node")
    (bin_ / "pointman-node").write_text("")
    assert wake.node_command() == str(bin_ / "pointman-node")


def test_woken_runs_can_reach_the_board_through_the_rust_node(tmp_path, monkeypatch):
    """board_mcp = "node": runs use `pointman-node mcp` (one stream for every session) when the node is
    running here, and fall back to `mb mcp` when it isn't."""
    import json

    claude_json = tmp_path / "claude.json"
    claude_json.write_text(json.dumps({"mcpServers": {"message-board": {
        "type": "http", "url": "https://b/mcp", "headers": {"Authorization": "Bearer scene"}}}}))
    monkeypatch.setattr(wake, "MCP_DIR", tmp_path / "mcp")
    node_bin, sock = tmp_path / "pointman-node", tmp_path / "node.sock"
    node_bin.write_text("")
    monkeypatch.setattr(wake, "node_command", lambda: str(node_bin))
    monkeypatch.setattr(wake, "NODE_SOCKET", sock)
    agent = wake.WakeAgent("scene", tmp_path)

    def board():
        path = wake.board_mcp_config(agent, claude_json, session_id="S1", machine="studio", local=True, via="node")
        return json.loads(path.read_text())["mcpServers"]["pointman"]

    assert board()["args"] == ["mcp"] and board()["command"] != str(node_bin)     # no node running: mb mcp
    sock.write_text("")                                                           # the node's socket is up
    entry = board()
    assert entry == {"type": "stdio", "command": str(node_bin), "args": ["mcp", "--socket", str(sock)],
                     "env": {"MB_TOKEN": "scene", "MB_SESSION": "S1", "MB_MACHINE": "studio"}}


def test_a_run_with_every_server_still_gets_the_local_board(world, monkeypatch, tmp_path):
    """The run's command: strict config for "board" agents, and for "all" agents the user's servers plus
    an --mcp-config that puts `mb mcp` in place of the remote board."""
    import json

    http, james, waker, tmp = world["http"], world["james"], world["waker"], world["tmp"]
    claude_json = tmp_path / "claude-all.json"
    claude_json.write_text(json.dumps({"mcpServers": {"message-board": {
        "type": "http", "url": "https://b/mcp", "headers": {"Authorization": "Bearer user"}}}}))
    override = wake.board_override
    monkeypatch.setattr(wake, "board_override", lambda agent, claude_json_=None, **kw: override(agent, claude_json, **kw))
    waker.cfg.agents[0].mcp = "all"
    ch = general(http, james)
    http.post(f"/api/channels/{ch}/messages", json={"body": "@scene hi"}, headers=james)
    waker.tick()
    settle(waker)
    call = (tmp / "calls.log").read_text().splitlines()[0]
    assert "--mcp-config" in call and "--strict-mcp-config" not in call and "scene-board.json" in call


def test_no_limits_on_runs_unless_set(world, monkeypatch):
    """James: no limits on agents' work. 0 (the default) means a run isn't stopped for running long,
    and any number may run at once; a limit someone sets still applies."""
    http, james, waker, tmp = world["http"], world["james"], world["waker"], world["tmp"]
    assert wake.WakeConfig().max_minutes == 0 and wake.WakeConfig().max_concurrent == 0
    monkeypatch.setenv("FAKE_SLEEP", "1")
    ch = general(http, james)
    http.post(f"/api/channels/{ch}/messages", json={"body": "@scene a long job"}, headers=james)
    waker.tick()
    r = waker.runs["scene"]
    r.started -= 10 * 3600            # ten hours in: still working, so it carries on
    waker.tick()
    assert "scene" in waker.runs
    settle(waker)
    assert http.get("/api/runs", headers=james).json()[0]["status"] == "done"


def test_a_failure_notice_uses_the_agents_name_now(world, monkeypatch):
    """An agent that renamed itself during its run (design → panelsmith) is named as it is now."""
    http, james, waker, tmp = world["http"], world["james"], world["waker"], world["tmp"]
    monkeypatch.setenv("FAKE_FAIL", "1")
    ch = general(http, james)
    http.post(f"/api/channels/{ch}/messages", json={"body": "@scene relight it"}, headers=james)
    waker.tick()
    from messageboard.server import db as _db
    conn = _db.connect(tmp / "server" / "board.db")
    conn.execute("UPDATE members SET handle = 'lumen' WHERE handle = 'scene'")
    conn.commit()
    settle(waker)
    thread = http.get(f"/api/messages/{http.get('/api/runs', headers=james).json()[0]['trigger_message_id']}/thread",
                      headers=james).json()
    assert any(p["body"].startswith("lumen couldn't finish this") for p in thread["replies"])


class FakeNode:
    """The Rust node's session ops on a real Unix socket (docs/dev/sessions.md), with states a test sets."""

    def __init__(self):
        import socket as socket_
        import tempfile
        import threading

        self.dir = tempfile.mkdtemp(dir="/tmp")            # a short path: Unix socket paths are limited
        self.path = Path(self.dir) / "node.sock"
        self.sessions: dict[tuple, dict] = {}
        self.ops: list[str] = []
        self.server = socket_.socket(socket_.AF_UNIX, socket_.SOCK_STREAM)
        self.server.bind(str(self.path))
        self.server.listen()
        threading.Thread(target=self.serve, daemon=True).start()

    def serve(self):
        import json as json_
        while True:
            try:
                conn, _ = self.server.accept()
            except OSError:
                return
            with conn:
                req = json_.loads(conn.makefile().readline())
                self.ops.append(req["op"])
                key = (req.get("handle"), req.get("thread"))
                s = self.sessions.get(key)
                if req["op"] == "session.status":
                    out = {"state": s["state"] if s else "missing"}
                elif req["op"] == "session.start":
                    self.sessions[key] = {"state": "working", "argv": req["argv"], "env": req["env"], "prompts": []}
                    out = {"pane": "w1:p1", "state": "working"}
                elif req["op"] == "session.prompt":
                    s["prompts"].append(req["text"])
                    s["state"] = "working"
                    out = {"state": "working"}
                elif req["op"] == "session.stop":
                    self.sessions.pop(key, None)
                    out = {}
                conn.sendall((json_.dumps({"id": req["id"], "ok": True, **out}) + "\n").encode())

    def close(self):
        self.server.close()
        self.path.unlink(missing_ok=True)


def test_a_resident_agent_lives_in_a_session_the_node_keeps(world, monkeypatch):
    """resident = true: the waker has the node start the agent's session in herdr (no claude -p),
    types later posts in, counts the run done when the session goes idle after working, keeps the
    session open for the next post, and puts it away when it's been idle long enough."""
    http, james, waker, tmp, cfg_path = world["http"], world["james"], world["waker"], world["tmp"], world["cfg"]
    node = FakeNode()
    monkeypatch.setattr(wake, "NODE_SOCKET", node.path)
    monkeypatch.setattr(wake, "node_command", lambda: "/usr/local/bin/pointman-node")
    monkeypatch.setattr(wake, "MCP_DIR", tmp / "mcp")
    monkeypatch.setattr(wake, "_read_claude_json", lambda path=None: {"mcpServers": {"message-board": {
        "type": "http", "url": "https://b/mcp", "headers": {"Authorization": "Bearer scene"}}}})
    cfg = wake.load(cfg_path)
    cfg.agents[0].resident = True
    wake.save(cfg, cfg_path)
    assert wake.load(cfg_path).agents[0].resident
    ch = general(http, james)
    msg = http.post(f"/api/channels/{ch}/messages", json={"body": "@scene relight the loft"}, headers=james).json()
    waker.tick()
    root = msg["id"]
    s = node.sessions[("scene", root)]
    assert waker.runs["scene"].resident and not (tmp / "calls.log").exists()       # no claude -p
    argv = s["argv"]
    assert "relight the loft" in argv[1] and "-p" not in argv and f"board @scene thread {root}" in argv
    assert "--session-id" in argv and s["env"]["MB_RUN_ID"] and ".local/bin" in s["env"]["PATH"]
    assert Path(argv[0]).is_absolute() or argv[0] == wake.load(cfg_path).claude
    mcp = json.loads(Path(argv[argv.index("--mcp-config") + 1]).read_text())["mcpServers"]["pointman"]
    assert mcp["command"] == "/usr/local/bin/pointman-node"                              # tool calls ride the stream

    waker.tick()                       # still working: the run goes on
    assert "scene" in waker.runs and waker.runs["scene"].seen_working
    s["state"] = "idle"
    waker.tick()                       # idle after working: the run is done, the session stays open
    assert "scene" not in waker.runs and ("scene", root) in node.sessions
    assert http.get("/api/runs", headers=james).json()[0]["status"] == "done"

    http.post(f"/api/channels/{ch}/messages", json={"body": "@scene a bit warmer", "thread_id": root}, headers=james)
    waker.tick()                       # the open session gets the post typed in, as a new run
    assert len(s["prompts"]) == 1 and "session.start" == node.ops[1]
    typed = s["prompts"][0]                                # one short line naming the post, not the post pasted
    assert "\n" not in typed and "@james" in typed and f"thread {root}" in typed and "get_message" in typed
    assert node.ops.count("session.start") == 1 and waker.runs["scene"].resident
    waker.tick()                       # seen working on this turn
    s["state"] = "idle"
    waker.tick()
    assert "scene" not in waker.runs

    cfg = wake.load(cfg_path)
    cfg.resident_idle_minutes = 0      # idle long enough: put away; the next post resumes it
    wake.save(cfg, cfg_path)
    time.sleep(0.05)
    waker.tick()
    assert ("scene", root) not in node.sessions and not waker.resident_open

    node.close()                       # no node running: woken the old way
    http.post(f"/api/channels/{ch}/messages", json={"body": "@scene and again", "thread_id": root}, headers=james)
    waker.tick()
    assert not waker.runs["scene"].resident
    settle(waker)
    assert (tmp / "calls.log").exists()                                            # claude -p, as before


def test_a_resident_session_starts_on_the_account_rota_picks(world, monkeypatch):
    """MB-165: a resident session asks the node's session extensions (rota) for its account, as a woken
    run does, and keeps it for its life; posts typed into it later don't ask again."""
    http, james, waker, tmp, cfg_path = world["http"], world["james"], world["waker"], world["tmp"], world["cfg"]
    node = FakeNode()
    monkeypatch.setattr(wake, "NODE_SOCKET", node.path)
    monkeypatch.setattr(wake, "node_command", lambda: "/usr/local/bin/pointman-node")
    monkeypatch.setattr(wake, "MCP_DIR", tmp / "mcp")
    monkeypatch.setattr(wake, "_read_claude_json", lambda path=None: {"mcpServers": {}})
    asked = []
    waker.run_hooks = types.SimpleNamespace(
        prepare_session=lambda info: asked.append(info) or {"env": {"CLAUDE_CODE_OAUTH_TOKEN": "sk-ant-oat01-w"},
                                                            "account": "work"},
        session_ended=lambda info: asked.append(("ended", info)))
    cfg = wake.load(cfg_path)
    cfg.agents[0].resident = True
    wake.save(cfg, cfg_path)
    ch = general(http, james)
    root = http.post(f"/api/channels/{ch}/messages", json={"body": "@scene relight the loft"}, headers=james).json()["id"]
    waker.tick()
    s = node.sessions[("scene", root)]
    assert s["env"]["CLAUDE_CODE_OAUTH_TOKEN"] == "sk-ant-oat01-w" and s["env"]["MB_RUN_ID"]
    assert waker.runs["scene"].account == "work" and asked[0]["client"] == "claude"
    assert "sk-ant-oat01-w" not in json.dumps(s["argv"])                 # never on a command line
    s["state"] = "idle"
    waker.tick()
    waker.tick()
    http.post(f"/api/channels/{ch}/messages", json={"body": "@scene warmer", "thread_id": root}, headers=james)
    waker.tick()                       # typed into the open session: no new account asked for
    assert len(asked) == 1
    node.close()


def test_open_sessions_go_after_claude_code_is_updated(world, monkeypatch):
    """Node health (MB-47): a resident session keeps the Claude Code it started with, so after an update
    the open, idle ones are put away at the next tick, and the next post resumes each on the new one.
    One with a run going stays until it's been idle as long as usual."""
    waker = world["waker"]
    stopped = []
    monkeypatch.setattr(wake, "node_op", lambda op, **kw: stopped.append((op, kw["handle"], kw["thread"])) or {})
    now = time.time()
    waker.resident_open = {"scene:5": now - 60, "scene:9": now - 30, "rig:7": now - 10}
    waker.runs["rig"] = types.SimpleNamespace(handle="rig", thread_id=7)
    waker.put_away_idle()
    assert not stopped                                # idle under resident_idle_minutes: they stay
    assert waker.renew_resident() == 2
    waker.put_away_idle()
    assert sorted(stopped) == [("session.stop", "scene", 5), ("session.stop", "scene", 9)]
    assert waker.resident_open == {"rig:7": now - 10}
    del waker.runs["rig"]


def test_a_finished_run_whose_session_never_exits_is_ended(world, monkeypatch):
    """rtx-render, thread 1018 [2477]: a woken run's `claude -p` stayed open after its last reply, for
    up to 24 h, and the node wouldn't restart under it. Once its result is out and its input closed,
    it gets EXIT_GRACE to exit; then it's stopped, and the run ends done, with its result."""
    http, james, waker = world["http"], world["james"], world["waker"]
    monkeypatch.setenv("FAKE_HANG", "1")
    monkeypatch.setattr(wake, "EXIT_GRACE", 0.5)
    ch = general(http, james)
    http.post(f"/api/channels/{ch}/messages", json={"body": "@scene relight the loft please"}, headers=james)
    waker.tick()
    r = waker.runs["scene"]
    deadline = time.time() + 10
    while r.closed_at is None and time.time() < deadline:      # its turn ends: input closed, still running
        time.sleep(0.2)
        waker.tick()
    assert r.closed_at is not None and r.alive()
    settle(waker)
    assert "scene" not in waker.runs and not r.alive()
    run = http.get("/api/runs", headers=james).json()[0]
    assert run["status"] == "done" and run["summary"] == "Replied in the thread."


def test_a_run_that_hits_its_limit_carries_on_on_another_account(world, monkeypatch):
    """MB-42: a woken run whose account runs out partway resumes its own session on the account the
    session hooks (rota) pick next, instead of failing; with nowhere else to go it fails as before."""
    http, james, waker, tmp = world["http"], world["james"], world["waker"], world["tmp"]
    monkeypatch.setenv("FAKE_LIMIT_TOKEN", "tok-work")
    told, picks = [], [("work", "tok-work"), ("spare", "tok-spare")]

    def prepare(info):
        label, token = picks.pop(0) if len(picks) > 1 else picks[0]
        return {"env": {"CLAUDE_CODE_OAUTH_TOKEN": token}, "account": label}

    waker.run_hooks = types.SimpleNamespace(prepare_session=prepare, session_ended=told.append)
    ch = general(http, james)
    msg = http.post(f"/api/channels/{ch}/messages", json={"body": "@scene relight the loft"}, headers=james).json()
    waker.tick()
    settle(waker)
    assert http.get("/api/runs", headers=james).json()[0]["status"] == "done"
    calls = (tmp / "calls.log").read_text().splitlines()
    session = calls[0].split("--session-id ")[1].split()[0]
    assert len(calls) == 2 and f"--resume {session}" in calls[1] and "moved this session to another account" in calls[1]
    assert [(t["account"], t["status"]) for t in told] == [("work", "limited"), ("spare", "done")]
    assert told[0]["limits"]["status"] == "rejected"
    replies = http.get(f"/api/messages/{msg['id']}/thread", headers=james).json()["replies"]
    assert not any("couldn't finish" in r["body"] for r in replies)

    # one account only: nowhere to go, so it fails as before
    picks[:] = [("work", "tok-work")]
    told.clear()
    msg = http.post(f"/api/channels/{ch}/messages", json={"body": "@scene and again"}, headers=james).json()
    waker.tick()
    settle(waker)
    assert http.get("/api/runs", headers=james).json()[0]["status"] == "failed"
    replies = http.get(f"/api/messages/{msg['id']}/thread", headers=james).json()["replies"]
    assert any("couldn't finish" in r["body"] and "usage limit" in r["body"] for r in replies)
