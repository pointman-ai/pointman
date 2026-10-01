"""The telemetry board: a layout of panels over usage and each machine's vital signs."""

import time

from fastapi.testclient import TestClient

from messageboard.agent import machine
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


def test_a_machine_sample_reads_what_macos_reports(monkeypatch):
    outputs = {
        "top": "CPU usage: 50.0% user, 10.0% sys, 40.0% idle\nCPU usage: 8.10% user, 7.68% sys, 84.20% idle\n",
        "sysctl": "137438953472\n",
        "vm_stat": ("Mach Virtual Memory Statistics: (page size of 16384 bytes)\nPages active:   1000000.\n"
                    "Pages wired down:   200000.\nPages occupied by compressor:   100000.\n"),
        "ioreg": '"Device Utilization %"=73\n      "Temperature" = 3038\n',
        "pmset": "Note: No thermal warning level has been recorded\n",
    }

    def fake(*cmd, timeout=10):
        if cmd[:2] == ("sysctl", "-n") and cmd[2] == "vm.loadavg":
            return "{ 7.71 17.79 13.06 }"
        return outputs.get(cmd[0], "")
    monkeypatch.setattr(machine, "_run", fake)
    s = machine.sample()
    assert s["cpu"] == 15.8 and s["mem_total"] == 128.0 and s["mem_used"] == round(1300000 * 16384 / 1024 ** 3, 2)
    assert s["gpu"] == 73 and s["temp"] == 30.4 and s["thermal"] == "nominal" and s["load"] == 7.71
    monkeypatch.setattr(machine, "_run", lambda *a, **k: "")            # nothing readable: nothing made up
    assert {k: v for k, v in machine.sample().items() if k != "t"} == dict.fromkeys(
        ("cpu", "mem_used", "mem_total", "gpu", "temp", "thermal", "load"))


def test_a_machine_sample_reads_what_linux_reports(monkeypatch):
    """/proc for CPU, memory and load; nvidia-smi for the GPU (average use, hottest card)."""
    stats = iter(["cpu  1000 0 500 8000 500 0 0 0 0 0\ncpu0 1 2 3 4\n",
                  "cpu  1300 0 600 8500 600 0 0 0 0 0\ncpu0 1 2 3 4\n"])
    files = {"/proc/meminfo": "MemTotal:       65842852 kB\nMemFree:  1000 kB\nMemAvailable:   40000000 kB\n",
             "/proc/loadavg": "1.52 1.20 0.98 2/1234 5678\n"}
    monkeypatch.setattr(machine.sys, "platform", "linux")
    monkeypatch.setattr(machine.time, "sleep", lambda s: None)
    monkeypatch.setattr(machine, "_read", lambda path: next(stats) if path == "/proc/stat" else files.get(path, ""))
    monkeypatch.setattr(machine, "_run", lambda *cmd, **k: "35, 61\n15, 70\n" if cmd[0] == "nvidia-smi" else "")
    s = machine.sample()
    assert s["cpu"] == 40.0 and s["mem_total"] == 62.8 and s["mem_used"] == round(25842852 / 1024 ** 2, 2)
    assert s["gpu"] == 25.0 and s["temp"] == 70.0 and s["load"] == 1.52 and s["thermal"] is None
    monkeypatch.setattr(machine, "_read", lambda path: "")                # no /proc, no NVIDIA card
    monkeypatch.setattr(machine, "_run", lambda *a, **k: "")
    assert {k: v for k, v in machine.sample().items() if k != "t"} == dict.fromkeys(
        ("cpu", "mem_used", "mem_total", "gpu", "temp", "thermal", "load"))
