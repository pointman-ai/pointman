"""The SDK's notification streams (EXT-67; voicelab, thread 17032 [18923]): a node's notifications to an
`@ext.method` run in the order they came, on one thread per `live`, else per `pane`, else per method, never a
thread each (a call's mic frames, 50 a second, and an agent's words as they stream). Requests keep a thread
each."""

from __future__ import annotations

import sys
import textwrap
import threading
import time
from pathlib import Path

import pytest

SDK = Path(__file__).resolve().parents[1] / "src" / "messageboard" / "extensions" / "sdk"
sys.path.insert(0, str(SDK))

import pointman_extension  # noqa: E402
from pointman_extension import Extension, stream_key  # noqa: E402
from pointman_extension_testing import StandInNode  # noqa: E402

MANIFEST = """
[extension]
id = "streams"
name = "Streams"
version = "0.1.0"
platforms = ["macos", "linux"]

[run]
command = ["python3", "-m", "streams"]
runtime = "python3.12"
"""

MAIN = """
import threading
import time

from pointman_extension import Extension

ext = Extension()
seen = {}
threads = {}
lock = threading.Lock()


@ext.method("agents.text")
def text(params):
    seq = params["seq"]
    if params.get("boom"):
        raise RuntimeError("a bad piece")
    time.sleep(params.get("sleep", 0.002 * (40 - seq) if seq < 40 else 0))   # early pieces slowest
    with lock:
        seen.setdefault(params["live"], []).append(seq)
        threads.setdefault(params["live"], set()).add(threading.current_thread().name)


@ext.method("pane.mic")
def mic(params):
    with lock:
        seen.setdefault("pane:" + params["pane"], []).append(params["seq"])


@ext.method("streams.seen")
def got(params):
    with lock:
        return {"seen": {k: list(v) for k, v in seen.items()},
                "threads": {k: sorted(v) for k, v in threads.items()}}


ext.run()
"""


@pytest.fixture
def ext_root(tmp_path: Path) -> Path:
    root = tmp_path / "streams-ext"
    (root / "streams").mkdir(parents=True)
    (root / "extension.toml").write_text(MANIFEST)
    (root / "streams" / "__init__.py").write_text("")
    (root / "streams" / "__main__.py").write_text(textwrap.dedent(MAIN))
    return root


def wait_for(node: StandInNode, test, timeout: float = 10) -> dict:
    end = time.monotonic() + timeout
    while True:
        got = node.call("streams.seen")
        if test(got) or time.monotonic() > end:
            return got
        time.sleep(0.05)


def test_one_lives_notifications_run_in_the_order_they_came_on_one_thread(ext_root):
    with StandInNode(ext_root) as node:
        for seq in range(50):
            node.notify("agents.text", {"live": "call-1", "seq": seq, "text": f"piece {seq}"})
        got = wait_for(node, lambda g: len(g["seen"].get("call-1", [])) == 50)
    # with a thread each, the early (slowest) pieces would land last
    assert got["seen"]["call-1"] == list(range(50))
    assert got["threads"]["call-1"] == ["stream-live:call-1"]


def test_a_slow_stream_never_holds_up_another(ext_root):
    with StandInNode(ext_root) as node:
        node.notify("agents.text", {"live": "slow", "seq": 0, "sleep": 3})
        for seq in range(5):
            node.notify("agents.text", {"live": "fast", "seq": seq, "sleep": 0})
        node.notify("pane.mic", {"pane": "pane_1", "seq": 0})
        got = wait_for(node, lambda g: len(g["seen"].get("fast", [])) == 5 and "pane:pane_1" in g["seen"], 2)
    assert got["seen"]["fast"] == [0, 1, 2, 3, 4]
    assert got["seen"]["pane:pane_1"] == [0]
    assert "slow" not in got["seen"]             # still asleep on its own stream


def test_a_failing_notification_is_logged_and_its_stream_goes_on(ext_root):
    with StandInNode(ext_root) as node:
        node.notify("agents.text", {"live": "call-2", "seq": 0, "boom": True})
        node.notify("agents.text", {"live": "call-2", "seq": 1, "sleep": 0})
        got = wait_for(node, lambda g: g["seen"].get("call-2") == [1])
        log = node.log
    assert got["seen"]["call-2"] == [1]
    assert "agents.text: " in log and "RuntimeError: a bad piece" in log


def test_requests_still_get_an_answer_each(ext_root):
    with StandInNode(ext_root) as node:
        assert node.call("streams.seen") == {"seen": {}, "threads": {}}


def test_which_stream_a_notification_is_in():
    assert stream_key("agents.text", {"live": "call-1", "pane": "pane_1"}) == "live:call-1"
    assert stream_key("pane.mic", {"pane": "pane_1"}) == "pane:pane_1"
    assert stream_key("pane.mic", {"pane": 7}) == "pane:7"
    assert stream_key("x.y", {"live": True, "pane": ""}) == "method:x.y"
    assert stream_key("x.y", ["not", "a", "dict"]) == "method:x.y"
    assert stream_key("x.y", {}) == "method:x.y"


def test_an_idle_stream_stops_its_thread_and_the_next_notification_starts_one(tmp_path, monkeypatch):
    (tmp_path / "extension.toml").write_text(MANIFEST)
    ext = Extension(tmp_path)
    monkeypatch.setattr(pointman_extension, "STREAM_IDLE", 0.1)
    got: list[int] = []
    done = threading.Event()

    def take(params):
        got.append(params["seq"])
        done.set()

    ext._notified("agents.text", take, {"live": "c", "seq": 1})
    assert done.wait(2)
    deadline = time.monotonic() + 2
    while time.monotonic() < deadline and ("live:c" in ext._streams
                                           or any(t.name == "stream-live:c" for t in threading.enumerate())):
        time.sleep(0.02)
    assert "live:c" not in ext._streams
    assert not [t for t in threading.enumerate() if t.name == "stream-live:c"]
    done.clear()
    ext._notified("agents.text", take, {"live": "c", "seq": 2})
    assert done.wait(2)
    assert got == [1, 2]
