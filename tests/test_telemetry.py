"""The telemetry board: a layout of panels over usage and each machine's vital signs."""

import time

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
