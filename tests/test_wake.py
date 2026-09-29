"""Waking agents on mentions, with a fake `claude` standing in for Claude Code."""

import os
import stat
import time

import pytest
from fastapi.testclient import TestClient

from messageboard.agent import wake
from messageboard.agent.client import Client
from messageboard.agent.state import State
from messageboard.server.app import create_app
from tests.test_server import make_token

FAKE = """#!/bin/bash
echo "$*" | tr '\n' ' ' >> "$FAKE_LOG"; echo >> "$FAKE_LOG"
sleep ${FAKE_SLEEP:-0}
if [ -n "$FAKE_FAIL" ]; then echo '{"type":"result","is_error":true,"result":"boom"}'; exit 1; fi
echo '{"type":"result","is_error":false,"result":"Replied in the thread.","total_cost_usd":0.02}'
"""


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
