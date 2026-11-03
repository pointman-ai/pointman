"""Usage tracking: tokens and working time nodes read from transcripts (node/src/usage.rs), messages from the
board."""

import re
import time

from fastapi.testclient import TestClient

from messageboard.server.app import create_app
from tests.test_board import call
from tests.test_server import make_token
from tests.test_typed_mcp import line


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
        loft = c.post("/v1/workspaces/ws_1/channels", headers=james, json={
            "name": "Loft", "blocks": [{"text": {"markdown": "@scene relight it"}}]})
        assert loft.status_code == 201, loft.text
        c.post("/v1/workspaces/ws_1/posts", headers=scene, json={
            "channel": {"id": loft.json()["channel"]["id"]}, "blocks": [{"text": {"markdown": "Done, @james have a look"}}]})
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
        # an agent reads the same numbers through get_usage, the period and time zone as the app asks for them
        text, err = call(c, scene, "get_usage", days=1, tz=480)
        assert not err and line(text, "days") == "1", text
        assert re.search(r"^    - key: @message-board-56\n      tally:\n        input: 10\n        output: 500$", text, re.M)
        assert '"person→agent":"1"' in line(text, "flows") and line(text, "api_usd") == "0.01508"



def test_api_prices_by_model():
    from messageboard.server import prices
    assert prices.key("claude-haiku-4-5-20251001") == "haiku-4-5" and prices.key("claude-opus-5-5[1m]") == "opus-5-5"
    # Fable 5.1: $10 in, $12.50 cache write, $0.25 cache read, $50 out per million tokens
    assert prices.api_usd("claude-fable-5-1", 1_000_000, 1_000_000, 1_000_000, 1_000_000) == 10 + 50 + 0.25 + 12.5
    assert prices.api_usd("claude-opus-5", 0, 1_000_000, 0, 0) == 25           # not Opus 5.5's price
    assert prices.api_usd("gpt-9", 1, 1, 1, 1) is None                         # unknown: not priced
