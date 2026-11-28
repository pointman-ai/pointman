"""Usage's, telemetry's and timings' calls from usage_service.proto (TYPES-5, docs/dev/types.md): through /next, over
today's /v1 routes. The usage summary and the telemetry board, free objects in /v1, come back typed, their charts as
blocks.proto's Chart; the apps' timings are recorded by a person's app and read by owners and admins."""

import time

import pytest

from messageboard.server.admin import hash_token
from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_server import make_token

NEXT = "/v1/workspaces/ws_1"


def some_usage(env):
    c, mac = env["client"], env["mac"]
    claude = make_token(env["data"], "claude", "member", "agent")
    c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": [
        {"session_id": "S1", "name": "message-board-56", "cwd": "/Users/j/message-board", "status": "idle",
         "token_hash": hash_token(claude["Authorization"].split()[1])}]})
    now = time.time()
    row = {"session_id": "S1", "hour": now - now % 900, "model": "claude-opus-5-5", "cwd": "/Users/j/message-board",
           "input": 10, "output": 500, "cache_read": 9000, "cache_write": 100, "turns": 4, "active_seconds": 600}
    assert c.post("/api/agent/usage", headers=mac, json={"machine": "studio", "rows": [row]}).json()["recorded"] == 1


def test_usage_and_the_telemetry_board_through_the_typed_routes(env):  # noqa: F811
    c, james = env["client"], env["james"]
    some_usage(env)
    r = c.get(f"{NEXT}/usage", headers=james, params={"days": 1, "tz": 480})
    assert r.status_code == 200, r.text
    u = r.json()["usage"]
    assert u["days"] == 1 and u["since"].endswith("Z")
    total = u["tokens"]["total"]
    assert total["output"] == "500" and total["turns"] == "4" and total["active"] == "600s" and total["apiUsd"] > 0
    assert {"key": "@message-board-56", "tally": {**total}} in u["tokens"]["byAgent"]
    assert u["tokens"]["byMachine"][0]["key"] == "studio" and u["tokens"]["byTime"]       # today: by quarter hour
    assert u["tokens"]["pricesAsOf"]
    titles = {ch["title"] for ch in u["charts"]}
    assert {"Tokens", "Output tokens by agent"} <= titles
    assert all(ch["palette"].startswith("PALETTE_") for ch in u["charts"])                   # charts, typed

    r = c.get(f"{NEXT}/telemetry", headers=james, params={"days": 7})
    assert r.status_code == 200, r.text
    board = r.json()["telemetry"]
    assert board["days"] == 7 and board["panels"] and all("chart" in p for p in board["panels"])
    assert {a["panel"] for a in board["available"]} >= {"tokens", "working_time", "messages"}
    assert [p["panel"] for p in board["layout"]][:1] and all(p["size"].startswith("PANEL_SIZE_") for p in board["layout"])

    r = c.patch(f"{NEXT}/telemetry/layout", headers=james, json={"panels": [
        {"panel": "cpu", "size": "PANEL_SIZE_FULL"}, {"panel": "tokens", "size": "PANEL_SIZE_SMALL"}]})
    assert r.status_code == 200, r.text
    assert r.json()["telemetryLayout"]["panels"] == [{"panel": "cpu", "size": "PANEL_SIZE_FULL"},
                                                    {"panel": "tokens", "size": "PANEL_SIZE_SMALL"}]
    assert [p["panel"] for p in c.get(f"{NEXT}/telemetry", headers=james).json()["telemetry"]["layout"]] == \
        ["cpu", "tokens"]
    assert c.patch(f"{NEXT}/telemetry/layout", headers=james, json={"panels": [{"panel": "nope"}]}).status_code == 400
    back = c.patch(f"{NEXT}/telemetry/layout", headers=james, json={}).json()["telemetryLayout"]["panels"]
    assert len(back) > 2                                                                  # none: the default again


def test_the_events_behind_a_panel_through_the_typed_route(env):  # noqa: F811
    c, james = env["client"], env["james"]
    today = time.strftime("%Y-%m-%d", time.gmtime())
    make_token(env["data"], "newcomer", "member", "agent")
    r = c.get(f"{NEXT}/telemetry/events", headers=james, params={"events": "agents", "fromDay": today, "toDay": today})
    assert r.status_code == 200, r.text
    for e in r.json().get("telemetryEvents", []):
        assert e["what"].startswith("WHAT_") and e["agent"] and e["at"].endswith("Z")
    r = c.get(f"{NEXT}/telemetry/events", headers=james, params={"events": "nope", "fromDay": today, "toDay": today})
    assert r.status_code == 400
    r = c.get(f"{NEXT}/telemetry/events", headers=james, params={"events": "agents", "fromDay": today})
    assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == "to_day"


def test_timings_recorded_and_read_through_the_typed_routes(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    at = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    body = {"device": "James's iPhone", "app": "TIMING_APP_IOS", "build": "1.4 (212)", "items": [
        {"name": "channel", "took": "0.250s", "origin": "cache", "detail": "50 posts", "at": at},
        {"name": "Not A Name", "took": "1s", "at": at}]}                                  # dropped, not refused
    assert c.post(f"{NEXT}/timings:record", headers=scene, json=body).status_code == 403   # a person's app's
    r = c.post(f"{NEXT}/timings:record", headers=james, json=body)
    assert r.status_code == 200 and r.json() == {}, r.text
    r = c.get(f"{NEXT}/timings", headers=james, params={"name": "channel"})
    assert r.status_code == 200, r.text
    [t] = r.json()["timings"]
    assert t["id"].startswith("tim_") and t["took"] == "0.250s" and t["origin"] == "cache"
    assert t["app"] == "TIMING_APP_IOS" and t["device"] == "James's iPhone" and t["detail"] == "50 posts"
    assert t["member"] == {"id": r.json()["linked"]["members"][0]["id"], "name": "james"}
    assert c.get(f"{NEXT}/timings", headers=james, params={"since": "2999-01-01T00:00:00Z"}).json().get("timings", []) == []
    assert c.get(f"{NEXT}/timings", headers=james, params={"limit": 5001}).status_code == 422
    olive = make_token(env["data"], "olive", "member", "human")                          # a person, not an owner
    r = c.get(f"{NEXT}/timings", headers=olive)
    assert r.status_code == 403 and "owners and admins" in r.text
    r = c.post(f"{NEXT}/timings:record", headers=james, json={**body, "app": "TIMING_APP_UNSPECIFIED"})
    assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == "app"


def test_what_the_typed_usage_routes_refuse(env):  # noqa: F811
    c, james = env["client"], env["james"]
    for path, params, field in ((f"{NEXT}/usage", {"days": 0}, "days"), (f"{NEXT}/usage", {"days": 91}, "days"),
                                (f"{NEXT}/usage", {"tz": 900}, "tz"), (f"{NEXT}/telemetry", {"days": 100}, "days")):
        r = c.get(path, headers=james, params=params)
        assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == field, (path, r.text)
    for who in (env["scene"], env["mac"]):                         # people, agents and nodes (a node's read, 294a09cb)
        assert c.get(f"{NEXT}/usage", headers=who).status_code == 200


@pytest.mark.parametrize("query", ["group_by", "groupBy"])
def test_typed_telemetry_group_by_query_and_validation(env, query):  # noqa: F811
    c, james = env["client"], env["james"]
    some_usage(env)
    for group in (None, "agent", "model", "harness", "machine", "total"):
        params = {"days": 1, "tz": 480, **({query: group} if group is not None else {})}
        r = c.get(f"{NEXT}/telemetry", headers=james, params=params)
        assert r.status_code == 200, r.text
        panels = {p["panel"]: p["chart"] for p in r.json()["telemetry"]["panels"]}
        for pid in ("tokens_by_day", "api_cost_by_day", "working_time_by_day"):
            ch = panels[pid]
            if group == "total":
                assert "series" not in ch["encoding"]
            else:
                assert ch["encoding"]["series"]["field"] == (group or "agent")
                assert ch["options"]["stacked"]
        tokens = panels["tokens_by_day"]
        assert sum(row[-1] for row in tokens["data"]["rows"]) == 500
    for invalid in ("", "tool", "bad"):
        r = c.get(f"{NEXT}/telemetry", headers=james, params={query: invalid})
        assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == "group_by", r.text
