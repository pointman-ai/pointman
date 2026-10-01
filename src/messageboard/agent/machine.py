"""This machine's vital signs for the board's telemetry: CPU, memory, GPU, temperature and
thermal pressure, read without root from the tools macOS ships (top, vm_stat, sysctl, ioreg,
pmset). Each reading is optional: a source that's missing or fails leaves its value None.

Temperature is the battery's sensor (ioreg AppleSmartBattery): the chip's own sensors need root
(powermetrics) or private APIs, so the board labels it as the battery temperature.
"""

from __future__ import annotations

import re
import subprocess
import time


def _run(*cmd: str, timeout: float = 10) -> str:
    try:
        return subprocess.run(cmd, capture_output=True, text=True, timeout=timeout).stdout
    except (OSError, subprocess.SubprocessError):
        return ""


def cpu_percent() -> float | None:
    """CPU in use over a one-second sample (top's second sample: the first counts since boot)."""
    out = _run("top", "-l", "2", "-n", "0", "-s", "1")
    idle = re.findall(r"CPU usage:.*?([\d.]+)% idle", out)
    return round(100 - float(idle[-1]), 1) if idle else None


def memory() -> tuple[float | None, float | None]:
    """(GB in use, GB installed): active, wired and compressed pages, as Activity Monitor counts them."""
    total = _run("sysctl", "-n", "hw.memsize").strip()
    out = _run("vm_stat")
    page = re.search(r"page size of (\d+) bytes", out)
    pages = {k: int(v) for k, v in re.findall(r"Pages (active|wired down|occupied by compressor):\s+(\d+)", out)}
    used = sum(pages.values()) * int(page[1]) if page and pages else None
    gb = 1024 ** 3
    return (round(used / gb, 2) if used is not None else None), (round(int(total) / gb, 1) if total.isdigit() else None)


def gpu_percent() -> float | None:
    """Apple GPU utilisation (the IOAccelerator's own statistic)."""
    m = re.search(r'"Device Utilization %"=(\d+)', _run("ioreg", "-r", "-d", "1", "-c", "IOAccelerator"))
    return float(m[1]) if m else None


def battery_temperature() -> float | None:
    """°C from the battery's sensor (hundredths of a degree in ioreg); None on a Mac without one."""
    m = re.search(r'"Temperature" = (\d+)', _run("ioreg", "-r", "-n", "AppleSmartBattery"))
    return round(int(m[1]) / 100, 1) if m else None


def thermal_pressure() -> str | None:
    """"nominal", or the warning level macOS has recorded (pmset -g therm)."""
    out = _run("pmset", "-g", "therm")
    if not out:
        return None
    m = re.search(r"thermal warning level.*?(\d+|[a-z]+)\s*$", out, re.I | re.M)
    if "No thermal warning level has been recorded" in out or not m:
        return "nominal"
    return f"warning {m[1]}"


def load_average() -> float | None:
    m = re.search(r"\{\s*([\d.]+)", _run("sysctl", "-n", "vm.loadavg"))
    return float(m[1]) if m else None


def sample() -> dict:
    """One reading of everything (takes about a second, for the CPU)."""
    used, total = memory()
    return {"t": time.time(), "cpu": cpu_percent(), "mem_used": used, "mem_total": total, "gpu": gpu_percent(),
            "temp": battery_temperature(), "thermal": thermal_pressure(), "load": load_average()}
