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
