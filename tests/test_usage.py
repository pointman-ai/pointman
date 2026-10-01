"""Usage tracking: tokens and working time from transcripts, messages from the board."""

import json
import time
from datetime import datetime, timezone

import pytest
from fastapi.testclient import TestClient

from messageboard.agent.usage import Scanner
from messageboard.server.app import create_app
from tests.test_board import call
from tests.test_server import make_token


def entry(t: float, msg_id: str | None = None, model: str = "claude-opus-5-5", out: int = 0, kind: str = "assistant"):
    d = {"type": kind, "timestamp": datetime.fromtimestamp(t, timezone.utc).isoformat().replace("+00:00", "Z"),
         "cwd": "/Users/j/message-board", "message": {}}
    if msg_id:
        d["message"] = {"id": msg_id, "model": model, "usage": {
            "input_tokens": 2, "output_tokens": out, "cache_read_input_tokens": 1000, "cache_creation_input_tokens": 50}}
    return json.dumps(d) + "\n"


def test_tokens_and_working_time_from_transcripts(tmp_path):
    now = time.time()
    if int(now // 900) != int((now + 100) // 900):
        now = (now // 900 + 1) * 900 + 1          # rows are per quarter hour: keep this test's entries in one
    folder = tmp_path / "-Users-j-message-board"
    folder.mkdir()
    t = folder / "S1.jsonl"
    t.write_text(entry(now - 7200, "m0", out=999)       # a fork's copy of its parent's history: skipped
                 + entry(now, kind="user")
                 + entry(now + 10, "m1", out=40) + entry(now + 10, "m1", out=40)     # two blocks, one message
                 + entry(now + 70, "m2", out=60))
    (folder / "S1" / "subagents").mkdir(parents=True)
    (folder / "S1" / "subagents" / "agent-a.jsonl").write_text(entry(now + 20, "m9", model="claude-haiku-4-5", out=7))
    s = Scanner(tmp_path)
    rows = {(r["session_id"], r["model"]): r for r in s.scan()}
    opus = rows[("S1", "claude-opus-5-5")]
    assert (opus["output"], opus["turns"], opus["cache_read"], opus["cwd"]) == (100, 2, 2000, "/Users/j/message-board")
    assert rows[("S1", "claude-haiku-4-5")]["output"] == 7          # a subagent counts for its session
    assert sum(r["active_seconds"] for r in rows.values()) == pytest.approx(70, abs=1)
    assert opus["hour"] == now - now % 900                            # its quarter hour
    assert s.scan() == []                                             # nothing new
    with open(t, "a") as f:
        f.write(entry(now + 100, "m3", out=5))
    again = s.scan()
    assert [(r["model"], r["output"], r["turns"]) for r in again] == [("claude-opus-5-5", 105, 3)]   # totals


def test_the_board_sums_usage_by_agent_and_who_wrote_to_whom(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_AGENT_REST", "1")
    with TestClient(create_app(tmp_path)) as c:
        mac = make_token(tmp_path, "mac", "daemon", "agent")
        james = make_token(tmp_path, "james", "member", "human")
        scene = make_token(tmp_path, "scene", "member", "agent")
        claude = make_token(tmp_path, "claude", "member", "agent")
        from messageboard.server.admin import hash_token
        c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": [
            {"session_id": "S1", "name": "message-board-56", "cwd": "/Users/j/message-board", "status": "idle",
             "token_hash": hash_token(claude["Authorization"].split()[1])}]})
        now = time.time()
        hour = now - now % 900            # its quarter hour (one reading of the clock: two can straddle one)
        row = {"session_id": "S1", "hour": hour, "model": "claude-opus-5-5", "cwd": "/Users/j/message-board",
               "input": 10, "output": 500, "cache_read": 9000, "cache_write": 100, "turns": 4, "active_seconds": 600}
        assert c.post("/api/agent/usage", headers=mac, json={"machine": "studio", "rows": [row]}).json()["recorded"] == 1
        c.post("/api/agent/usage", headers=mac, json={"machine": "studio", "rows": [row]})        # sent twice: once
        c.post("/api/agent/usage", headers=mac, json={"machine": "studio", "rows": [
            {**row, "session_id": "X9", "cwd": "/Users/j/notes", "output": 20, "turns": 1}]})
        general = next(ch["id"] for ch in c.get("/api/channels", headers=james).json() if ch.get("name") == "general")
        t = c.post(f"/api/channels/{general}/threads", json={"title": "Loft", "body": "@scene relight it"},
                   headers=james).json()
        c.post(f"/api/threads/{t['id']}/posts", json={"body": "Done, @james have a look"}, headers=scene)
        u = c.get("/api/usage", params={"days": 1, "tz": 480}, headers=james).json()
        agents = {r["agent"]: r for r in u["tokens"]["by_agent"]}
        assert agents["@message-board-56"]["output"] == 500 and agents["notes (not on the board)"]["output"] == 20
        assert u["tokens"]["total"]["turns"] == 5 and u["tokens"]["by_machine"][0]["machine"] == "studio"
        assert u["messages"]["flows"] == {"person→agent": 1, "agent→person": 1}
        # the apps' dashboard: the same numbers as chart specs, drawn by the cards that draw posted charts
        from messageboard.server import charts
        cards = {c_["title"]: c_ for c_ in u["charts"]}
        for spec in cards.values():
            charts.validate_spec(spec)
        assert cards["Tokens"]["data"]["rows"][0][1] == 520 and cards["Messages"]["data"]["rows"][0][1] == 2
        assert ["@message-board-56", 500] in cards["Output tokens by agent"]["data"]["rows"]
        assert {"Output tokens every 15 minutes", "Working time by agent", "Who wrote to whom",
                "Posts every 15 minutes"} <= set(cards)
        # the same tokens at API list prices (Opus 5.5: $4 in, $5 cache write, $0.20 cache read, $20 out per
        # million), always labelled as not what's paid
        assert abs(u["tokens"]["total"]["api_usd"] - (12340 + 2740) / 1e6) < 1e-9 and u["tokens"]["unpriced"] == []
        cost = cards["API-price cost (not what you pay)"]
        assert abs(cost["data"]["rows"][0][1] - 0.01508) < 1e-9 and "not what you pay" in cost["description"]
        assert "API-price cost every 15 minutes (not what you pay)" in cards
        # today is every 15 minutes since midnight (in the viewer's time zone), not one bar for the day
        from datetime import datetime, timedelta, timezone
        tz = timezone(timedelta(minutes=480))
        local = datetime.fromtimestamp(now, tz)
        quarters = cards["Output tokens every 15 minutes"]
        assert quarters["encoding"]["x"]["time_unit"] == "minute"
        assert len(quarters["data"]["rows"]) >= (local.hour * 60 + local.minute) // 15 + 1
        quarter = local.replace(minute=local.minute - local.minute % 15, second=0, microsecond=0).isoformat()
        assert [quarter, 520] in quarters["data"]["rows"] and sum(r[1] for r in quarters["data"]["rows"]) == 520
        assert [r[2] for r in cards["Posts every 15 minutes"]["data"]["rows"]] == [1, 1]
        # longer periods stay by day
        week = {c_["title"] for c_ in c.get("/api/usage", params={"days": 7, "tz": 480}, headers=james).json()["charts"]}
        assert {"Output tokens by day", "Posts by day"} <= week
        monkeypatch.delenv("MB_AGENT_REST")
        text, err = call(c, scene, "usage")
        assert not err and "@message-board-56: 500 out" in text and "person→agent 1" in text



def test_api_prices_by_model():
    from messageboard.server import prices
    assert prices.key("claude-haiku-4-5-20251001") == "haiku-4-5" and prices.key("claude-opus-5-5[1m]") == "opus-5-5"
    # Fable 5.1: $10 in, $12.50 cache write, $0.25 cache read, $50 out per million tokens
    assert prices.api_usd("claude-fable-5-1", 1_000_000, 1_000_000, 1_000_000, 1_000_000) == 10 + 50 + 0.25 + 12.5
    assert prices.api_usd("claude-opus-5", 0, 1_000_000, 0, 0) == 25           # not Opus 5.5's price
    assert prices.api_usd("gpt-9", 1, 1, 1, 1) is None                         # unknown: not priced
