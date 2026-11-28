"""The telemetry board: a layout of panels over usage and each machine's vital signs."""

import time

import pytest

from tests.test_board import env  # noqa: F401

from fastapi.testclient import TestClient

from messageboard.server.app import create_app
from tests.test_server import make_token


def test_machines_report_their_vital_signs_and_the_layout_arranges_the_panels(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    with TestClient(create_app(tmp_path)) as c:
        mac = make_token(tmp_path, "mac", "daemon", "agent")
        james = make_token(tmp_path, "james", "member", "human")
        now = time.time()
        samples = [{"t": now - 60 * i, "cpu": 20 + i, "mem_used": 50.5, "mem_total": 128, "gpu": 10, "temp": 30.4,
                    "thermal": "nominal", "load": 4.2} for i in range(5)]
        assert c.post("/api/agent/metrics", json={"machine": "studio", "samples": samples}, headers=mac).json() \
            == {"recorded": 5}
        board = c.get("/api/telemetry", params={"days": 1}, headers=james).json()
        shown = {p["panel"]: p for p in board["panels"]}
        assert shown["machines"]["size"] == "full" and shown["machines"]["spec"]["type"] == "table"
        row = shown["machines"]["spec"]["data"]["rows"][0]
        assert row[0] == "studio" and row[1] == 20 and row[2] == "50 of 128" and row[5] == "nominal"
        assert shown["cpu"]["spec"]["type"] == "line" and shown["cpu"]["spec"]["encoding"]["x"]["type"] == "temporal"
        # times carry seconds: the apps read "…T09:15+08:00" as just its date, so a day's points stacked at midnight
        import re
        assert all(re.fullmatch(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d[+-]\d\d:\d\d", r[0])
                   for r in shown["cpu"]["spec"]["data"]["rows"])
        assert "temperature" in {p["panel"] for p in board["available"]}
        # the layout is whatever people (or agents) set: these panels, these sizes, this order
        r = c.put("/api/telemetry/layout", json={"panels": [{"panel": "cpu", "size": "full"},
                                                            {"panel": "machines", "size": "medium"}]}, headers=james)
        assert r.status_code == 200
        board = c.get("/api/telemetry", params={"days": 1}, headers=james).json()
        assert [(p["panel"], p["size"]) for p in board["panels"]] == [("cpu", "full"), ("machines", "medium")]
        bad = c.put("/api/telemetry/layout", json={"panels": [{"panel": "nope"}]}, headers=james)
        assert bad.status_code == 400 and "Panels:" in bad.json()["detail"]
        assert c.put("/api/telemetry/layout", json={"panels": [{"panel": "cpu", "size": "huge"}]},
                     headers=james).status_code == 400
        c.put("/api/telemetry/layout", json={"panels": []}, headers=james)      # back to the default
        board = c.get("/api/telemetry", headers=james).json()
        assert board["panels"][0]["panel"] == "tokens" and board["panels"][0]["size"] == "small"
        # the dashboard the current apps draw is unchanged
        assert c.get("/api/usage", headers=james).json()["charts"][0]["title"] == "Tokens"


def test_a_board_from_before_keeps_its_layout_under_the_tables_new_name(tmp_path, monkeypatch):
    """The layout's table was named for the old MCP tool until TYPES-16: pg.SCHEMA renames it, with its constraints, and
    the board keeps its layout. Every start after runs it again with nothing more to do."""
    from messageboard.server import db, pg, telemetry

    monkeypatch.setenv("MB_STORAGE", "local")
    with TestClient(create_app(tmp_path)) as c:
        james = make_token(tmp_path, "james", "member", "human")
        c.put("/api/telemetry/layout", json={"panels": [{"panel": "cpu", "size": "full"}]}, headers=james)
    # core has stopped, as before any restart: its reads can deadlock with the script
    conn = db.connect(tmp_path / "board.db")
    try:
        before = ("telemetry_layout", "telemetry_layout_pkey", "telemetry_layout_id_check")
        conn.execute(f"ALTER TABLE telemetry_layouts RENAME TO {before[0]}")      # the board as it was
        conn.execute(f"ALTER TABLE {before[0]} RENAME CONSTRAINT telemetry_layouts_pkey TO {before[1]}")
        conn.execute(f"ALTER TABLE {before[0]} RENAME CONSTRAINT telemetry_layouts_id_check TO {before[2]}")
        pg.create_schema(conn)
        pg.create_schema(conn)
        assert conn.execute(f"SELECT to_regclass('{before[0]}')").fetchone()[0] is None
        assert {r[0] for r in conn.execute("SELECT conname FROM pg_constraint WHERE conrelid = 'telemetry_layouts'"
                                           "::regclass")} == {"telemetry_layouts_pkey", "telemetry_layouts_id_check"}
        assert telemetry.layout(conn) == [{"panel": "cpu", "size": "full"}]
    finally:
        conn.close()


def test_each_machines_newest_sample_is_kept_for_otel(tmp_path, monkeypatch):
    """Thread 15619: record() keeps each machine's newest sample (by `t`), `disk` too, which the table
    doesn't: otel.py's pointman.host.* gauges read it. An older batch arriving late doesn't replace it."""
    from messageboard.server import telemetry

    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setattr(telemetry, "latest", {})
    with TestClient(create_app(tmp_path)) as c:
        mac = make_token(tmp_path, "mac", "daemon", "agent")
        now = time.time()

        def send(machine, *samples):
            r = c.post("/api/agent/metrics", json={"machine": machine, "samples": list(samples)}, headers=mac)
            assert r.json() == {"recorded": len(samples)}
        send("studio", {"t": now - 60, "cpu": 30, "disk": 60}, {"t": now, "cpu": 40, "disk": 61.5},
             {"t": now - 120, "cpu": 20})
        send("nixos", {"t": now - 10, "cpu": 5, "gpu": 90})
        send("studio", {"t": now - 180, "cpu": 10})                   # late: older than what's kept
        assert telemetry.latest == {"studio": {"t": now, "cpu": 40, "disk": 61.5},
                                    "nixos": {"t": now - 10, "cpu": 5, "gpu": 90}}
        send("studio", {"t": now + 60, "cpu": 45, "disk": 62})
        assert telemetry.latest["studio"] == {"t": now + 60, "cpu": 45, "disk": 62}


@pytest.mark.parametrize("group_by", ["agent", "model", "harness", "machine", "total"])
def test_usage_time_series_rank_each_metric_over_the_whole_period(env, monkeypatch, group_by):  # noqa: F811
    """Seven groups change rank between days and between metrics; Other keeps all remaining usage."""
    from collections import defaultdict
    from datetime import datetime, timezone

    from messageboard.server import db, prices, telemetry, usage

    now = datetime(2026, 10, 28, 12, tzinfo=timezone.utc).timestamp()
    monkeypatch.setattr(db, "now", lambda: now)
    monkeypatch.setattr(usage, "_agents", lambda c: {f"S{i}": f"agent{i}" for i in range(6)})
    models = ["claude-haiku-4-5", "claude-sonnet-4-5", "claude-opus-5-5", "claude-opus-4-1",
              "claude-sonnet-5", "claude-fable-5-1", "unpriced-model"]
    expected = defaultdict(lambda: defaultdict(lambda: defaultdict(float)))
    conn = db.connect(env["data"] / "board.db")
    try:
        for day in range(2):
            for i, model in enumerate(models):
                row = {"session_id": f"S{i}", "hour": now - day * 86400, "model": model,
                       "tool": f"client{i}", "cwd": "/work/offboard", "output": (7 - i) * 100 + day * i * 10,
                       "input": i * 1_000_000, "active_seconds": i * 600 + 60}
                usage.record(conn, f"machine{i}", [row])
                label = {"agent": f"@agent{i}" if i < 6 else "offboard (not on the board)",
                         "model": model, "harness": row["tool"], "machine": f"machine{i}", "total": "total"}[group_by]
                at = datetime.fromtimestamp(row["hour"], timezone.utc).strftime("%Y-%m-%d")
                for metric, value in (("output", row["output"]), ("active_seconds", row["active_seconds"]),
                                      ("api_usd", prices.api_usd(model, row["input"], row["output"], 0, 0) or 0)):
                    expected[metric][at][label] += value
        board = telemetry.board(conn, days=7, group_by=group_by)
        specs = {p["panel"]: p["spec"] for p in board["panels"]}
        assert "working_time_by_day" in {p["panel"] for p in board["available"]}
        assert "working_time_by_day" in {p["panel"] for p in board["layout"]}
        selections = []
        for panel, metric, divisor in (("tokens_by_day", "output", 1), ("api_cost_by_day", "api_usd", 1),
                                       ("working_time_by_day", "active_seconds", 3600)):
            spec = specs[panel]
            usage.validated(spec)
            if group_by == "total":
                assert not spec["encoding"].get("series")
                assert len(spec["data"]["columns"]) == 2
            else:
                assert spec["options"]["stacked"] and spec["encoding"]["series"]["field"] == group_by
                totals = defaultdict(float)
                for groups in expected[metric].values():
                    for name, value in groups.items():
                        totals[name] += value
                ranked = sorted((name for name in totals if totals[name]), key=lambda name: (-totals[name], name))
                selected = ranked[:5] + ["Other"]
                selections.append(selected)
                for at in expected[metric]:
                    day_rows = [r for r in spec["data"]["rows"] if r[0] == at]
                    assert [r[1] for r in day_rows] == selected
                    assert day_rows[-1][-1] == pytest.approx(
                        sum(expected[metric][at][name] for name in ranked[5:]) / divisor)
            for at, groups in expected[metric].items():
                assert sum(r[-1] for r in spec["data"]["rows"] if r[0] == at) == pytest.approx(sum(groups.values()) / divisor)
        if group_by != "total":
            assert selections[0] != selections[1] and selections[0] != selections[2]
        # An unknown model keeps its tokens/time and is never assigned a made-up price or board agent.
        summary = usage.summary(conn)
        assert summary["tokens"]["unpriced"] == ["unpriced-model"]
        assert "offboard (not on the board)" in {r["agent"] for r in summary["tokens"]["by_agent"]}
    finally:
        conn.close()


def test_grouped_today_preserves_timezone_quarters_and_boundary_usage(env, monkeypatch):  # noqa: F811
    from datetime import datetime, timedelta, timezone

    from messageboard.server import db, telemetry, usage

    tz = timezone(timedelta(minutes=345))  # Kathmandu: a quarter-hour offset, east of UTC
    local = datetime(2026, 10, 28, 1, 17, tzinfo=tz)
    now = local.timestamp()
    since = local.replace(hour=0, minute=0).timestamp()
    monkeypatch.setattr(db, "now", lambda: now)
    conn = db.connect(env["data"] / "board.db")
    try:
        usage.record(conn, "studio", [
            {"session_id": "boundary", "hour": since - 300, "model": "claude-opus-5-5", "output": 7},
            {"session_id": "outside", "hour": since - 900, "model": "claude-opus-5-5", "output": 1000},
            {"session_id": "recent", "hour": since + 4500, "model": "claude-opus-5-5", "output": 11}])
        grouped = telemetry.board(conn, days=1, tz_minutes=345, group_by="machine")
        total = telemetry.board(conn, days=1, tz_minutes=345, group_by="total")
        def tokens(board):
            return next(p["spec"] for p in board["panels"] if p["panel"] == "tokens_by_day")
        spec = tokens(grouped)
        assert spec["encoding"]["x"]["time_unit"] == "minute"
        rows = spec["data"]["rows"]
        assert len(rows) == 6 and all(r[0].endswith("+05:45") for r in rows)
        assert rows[0][-1] == 7 and rows[-1][-1] == 11 and sum(r[-1] for r in rows) == 18
        assert [r[0] for r in rows] == [r[0] for r in tokens(total)["data"]["rows"]]
    finally:
        conn.close()


def test_legacy_telemetry_selector_defaults_to_agent_and_rejects_unknown(env):  # noqa: F811
    c, james = env["client"], env["james"]
    for group_by in (None, "agent", "model", "harness", "machine", "total"):
        r = c.get("/api/telemetry", headers=james, params={} if group_by is None else {"group_by": group_by})
        assert r.status_code == 200, r.text
        spec = next(p["spec"] for p in r.json()["panels"] if p["panel"] == "tokens_by_day")
        if group_by == "total":
            assert not spec["encoding"].get("series")
        else:
            assert spec["encoding"]["series"]["field"] == (group_by or "agent")
    for invalid in ("", "tool", "nope"):
        assert c.get("/api/telemetry", headers=james, params={"group_by": invalid}).status_code == 422


def test_time_series_ties_and_other_name_do_not_lose_groups(env, monkeypatch):  # noqa: F811
    from messageboard.server import db, telemetry, usage

    monkeypatch.setattr(usage, "_agents", lambda c: {})
    conn = db.connect(env["data"] / "board.db")
    try:
        # Equal totals sort by name, independently of insertion order. A real client named Other stays distinct.
        for name in ("z", "e", "d", "c", "b", "a", "Other"):
            usage.record(conn, "studio", [{"session_id": name, "tool": name, "hour": time.time(),
                                           "model": "unknown", "output": 1}])
        board = telemetry.board(conn, group_by="harness")
        spec = next(p["spec"] for p in board["panels"] if p["panel"] == "tokens_by_day")
        assert [r[1] for r in spec["data"]["rows"]] == ["Other", "a", "b", "c", "d", "Other (remaining)"]
        assert [r[-1] for r in spec["data"]["rows"]] == [1, 1, 1, 1, 1, 2]
    finally:
        conn.close()
