"""This machine's vital signs for the board's telemetry: CPU, memory, GPU, temperature and
thermal pressure, read without root. On a Mac from the tools macOS ships (top, vm_stat, sysctl,
ioreg, pmset); on Linux from /proc and, for an NVIDIA GPU, nvidia-smi. Each reading is optional:
a source that's missing or fails leaves its value None.

Temperature on a Mac is the battery's sensor (ioreg AppleSmartBattery): the chip's own sensors
need root (powermetrics) or private APIs. On Linux it's the GPU's (nvidia-smi).
"""

from __future__ import annotations

import re
import subprocess
import sys
import time


def _run(*cmd: str, timeout: float = 10) -> str:
    try:
        return subprocess.run(cmd, capture_output=True, text=True, timeout=timeout).stdout
    except (OSError, subprocess.SubprocessError):
        return ""


def _read(path: str) -> str:
    try:
        with open(path, encoding="utf-8") as f:
            return f.read()
    except OSError:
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


# ---------------------------------------------------------------- Linux

def _cpu_times() -> tuple[int, int] | None:
    """(busy, total) jiffies since boot, from /proc/stat's first line (idle and iowait aren't busy)."""
    line = _read("/proc/stat").split("\n", 1)[0].split()
    if len(line) < 5 or line[0] != "cpu":
        return None
    ticks = [int(x) for x in line[1:9] if x.isdigit()]       # user nice system idle iowait irq softirq steal
    total = sum(ticks)
    return total - ticks[3] - (ticks[4] if len(ticks) > 4 else 0), total


def linux_cpu_percent() -> float | None:
    """CPU in use over a one-second sample."""
    first = _cpu_times()
    time.sleep(1)
    second = _cpu_times()
    if not first or not second or second[1] <= first[1]:
        return None
    return round(100 * (second[0] - first[0]) / (second[1] - first[1]), 1)


def linux_memory() -> tuple[float | None, float | None]:
    """(GB in use, GB installed): installed less what the kernel says is available (MemAvailable)."""
    kb = {k: int(v) for k, v in re.findall(r"^(MemTotal|MemAvailable):\s+(\d+) kB", _read("/proc/meminfo"), re.M)}
    if "MemTotal" not in kb:
        return None, None
    gb = 1024 ** 2                                            # /proc/meminfo counts in kB
    used = round((kb["MemTotal"] - kb["MemAvailable"]) / gb, 2) if "MemAvailable" in kb else None
    return used, round(kb["MemTotal"] / gb, 1)


def nvidia() -> tuple[float | None, float | None]:
    """(GPU % in use, °C) from nvidia-smi: the average use and the hottest, over every GPU."""
    rows = [[x.strip() for x in line.split(",")] for line in _run(
        "nvidia-smi", "--query-gpu=utilization.gpu,temperature.gpu", "--format=csv,noheader,nounits").splitlines()]
    use = [float(r[0]) for r in rows if len(r) == 2 and r[0].replace(".", "", 1).isdigit()]
    temp = [float(r[1]) for r in rows if len(r) == 2 and r[1].replace(".", "", 1).isdigit()]
    return (round(sum(use) / len(use), 1) if use else None), (max(temp) if temp else None)


def linux_load_average() -> float | None:
    parts = _read("/proc/loadavg").split()
    try:
        return float(parts[0]) if parts else None
    except ValueError:
        return None


def linux_sample() -> dict:
    used, total = linux_memory()
    gpu, temp = nvidia()
    return {"t": time.time(), "cpu": linux_cpu_percent(), "mem_used": used, "mem_total": total, "gpu": gpu,
            "temp": temp, "thermal": None, "load": linux_load_average()}


def sample() -> dict:
    """One reading of everything (takes about a second, for the CPU)."""
    if sys.platform.startswith("linux"):
        return linux_sample()
    used, total = memory()
    return {"t": time.time(), "cpu": cpu_percent(), "mem_used": used, "mem_total": total, "gpu": gpu_percent(),
            "temp": battery_temperature(), "thermal": thermal_pressure(), "load": load_average()}
