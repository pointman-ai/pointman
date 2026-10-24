"""The SDK's notification streams (EXT-67; voicelab, thread 17032 [18923]): a node's notifications to an
`@ext.method` run in the order they came, on one thread per `live`, else per `pane`, else per method, never a
thread each (a call's mic frames, 50 a second, and an agent's words as they stream). Requests keep a thread
each."""

from __future__ import annotations

import random
import sys
import textwrap
import threading
import time
from pathlib import Path

import pytest

SDK = Path(__file__).resolve().parents[1] / "src" / "messageboard" / "extensions" / "sdk"
sys.path.insert(0, str(SDK))

import pointman_extension  # noqa: E402
import pointman_extension_types as types  # noqa: E402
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
def text(req):                      # an AgentsTextRequest; its text says how to behave: boom, or sleep=<s>
    seq, live = req.seq, req.live.value
    if req.text == "boom":
        raise RuntimeError("a bad piece")
    sleep = float(req.text[6:]) if req.text.startswith("sleep=") else 0.002 * (40 - seq) if seq < 40 else 0
    time.sleep(sleep)               # early pieces slowest
    with lock:
        seen.setdefault(live, []).append(seq)
        threads.setdefault(live, set()).add(threading.current_thread().name)


@ext.method("pane.mic")
def mic(req):
    with lock:
        seen.setdefault("pane:" + req.pane.value, []).append(req.seq)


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


def text(live: str, seq: int, words: str = "") -> types.AgentsTextRequest:
    return types.AgentsTextRequest(live=types.RunId(value=live), seq=seq, text=words or f"piece {seq}")


def mic(pane: str, seq: int) -> types.PaneMicRequest:
    return types.PaneMicRequest(pane=types.PaneId(value=pane), seq=seq, opus=b"\xfc")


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
            node.notify(text("call-1", seq))
        got = wait_for(node, lambda g: len(g["seen"].get("call-1", [])) == 50)
    # with a thread each, the early (slowest) pieces would land last
    assert got["seen"]["call-1"] == list(range(50))
    assert got["threads"]["call-1"] == ["stream-live:call-1"]


def test_a_slow_stream_never_holds_up_another(ext_root):
    with StandInNode(ext_root) as node:
        node.notify(text("slow", 0, "sleep=3"))
        for seq in range(5):
            node.notify(text("fast", seq, "sleep=0"))
        node.notify(mic("pane_1", 0))
        got = wait_for(node, lambda g: len(g["seen"].get("fast", [])) == 5 and "pane:pane_1" in g["seen"], 2)
    assert got["seen"]["fast"] == [0, 1, 2, 3, 4]
    assert got["seen"]["pane:pane_1"] == [0]
    assert "slow" not in got["seen"]             # still asleep on its own stream


def test_a_failing_notification_is_logged_and_its_stream_goes_on(ext_root):
    with StandInNode(ext_root) as node:
        node.notify(text("call-2", 0, "boom"))
        node.notify(text("call-2", 1, "sleep=0"))
        got = wait_for(node, lambda g: g["seen"].get("call-2") == [1])
        log = node.log
    assert got["seen"]["call-2"] == [1]
    assert "agents.text: " in log and "RuntimeError: a bad piece" in log


def test_requests_still_get_an_answer_each(ext_root):
    with StandInNode(ext_root) as node:
        assert node.call("streams.seen") == {"seen": {}, "threads": {}}


def test_which_stream_a_notification_is_in():
    # its ids as the typed protocol has them (a RunId, a PaneId: {"value": …}), or bare
    assert stream_key("agents.text", {"live": {"value": "call-1"}, "pane": {"value": "pane_1"}}) == "live:call-1"
    assert stream_key("pane.mic", {"pane": {"value": "pane_1"}}) == "pane:pane_1"
    assert stream_key("pane.mic", {"pane": "pane_1"}) == "pane:pane_1"
    assert stream_key("pane.mic", {"pane": 7}) == "pane:7"
    assert stream_key("x.y", {"live": {}, "pane": {"value": ""}}) == "method:x.y"
    assert stream_key("x.y", {"live": True, "pane": ""}) == "method:x.y"
    assert stream_key("x.y", ["not", "a", "dict"]) == "method:x.y"
    assert stream_key("x.y", {}) == "method:x.y"


def test_an_idle_stream_stops_its_thread_and_the_next_notification_starts_one(tmp_path, monkeypatch):
    (tmp_path / "extension.toml").write_text(MANIFEST)
    ext = Extension(tmp_path)
    monkeypatch.setattr(pointman_extension, "STREAM_IDLE", 0.1)
    got: list[int] = []
    done = threading.Event()

    def take(req):
        got.append(req.seq)
        done.set()

    ext._notified("agents.text", take, text("c", 1).to_json())
    assert done.wait(2)
    deadline = time.monotonic() + 2
    while time.monotonic() < deadline and ("live:c" in ext._streams
                                           or any(t.name == "stream-live:c" for t in threading.enumerate())):
        time.sleep(0.02)
    assert "live:c" not in ext._streams
    assert not [t for t in threading.enumerate() if t.name == "stream-live:c"]
    done.clear()
    ext._notified("agents.text", take, text("c", 2).to_json())
    assert done.wait(2)
    assert got == [1, 2]


PANE_MANIFEST = MANIFEST.replace('id = "streams"', 'id = "callpane"').replace('"-m", "streams"', '"-m", "callpane"') + """
[[panes]]
id = "call"
title = "Call"
format = "blocks"
"""

PANE_MAIN = """
import threading
import time

import pointman_extension_types as types
from pointman_extension import Extension

ext = Extension()
log = []
lock = threading.Lock()


@ext.pane("call")
def call(pane):
    @pane.on_input
    def control(event):
        with lock:
            log.append(event.kind)

    @pane.on_close
    def closed(reason):
        with lock:
            log.append("closed")

    return types.PaneOpenResponse(title="Call", content=types.PaneContent(blocks=[
        types.Block(name="t", text=types.Text(markdown="In a call"))]))


@ext.method("pane.mic")
def mic(req):
    time.sleep(0.05)
    with lock:
        log.append(f"mic{req.seq}")


@ext.method("callpane.log")
def got(params):
    with lock:
        return list(log)


ext.run()
"""


def test_an_open_panes_notifications_keep_their_order_with_its_inputs_and_close(tmp_path):
    # voicelab [18928]: a mute or a close must never overtake the mic frames before it
    root = tmp_path / "callpane-ext"
    (root / "callpane").mkdir(parents=True)
    (root / "extension.toml").write_text(PANE_MANIFEST)
    (root / "callpane" / "__init__.py").write_text("")
    (root / "callpane" / "__main__.py").write_text(textwrap.dedent(PANE_MAIN))
    with StandInNode(root) as node:
        view = node.open_pane("call")
        for seq in range(5):
            node.notify(mic(view.id, seq))
        view.input("mute")
        node.notify(mic(view.id, 5))
        view.close()
        end = time.monotonic() + 10
        while "closed" not in (got := node.call("callpane.log")) and time.monotonic() < end:
            time.sleep(0.05)
    assert got == ["mic0", "mic1", "mic2", "mic3", "mic4", "mute", "mic5", "closed"]


def test_a_notification_as_an_idle_stream_stops_is_neither_lost_nor_reordered(tmp_path, monkeypatch):
    # voicelab [18928]: a muted person sends nothing for minutes, so a stream's thread stops and the next
    # frame starts one. Here the idle wait is 5 ms and the gaps straddle it, 300 times over.
    (tmp_path / "extension.toml").write_text(MANIFEST)
    ext = Extension(tmp_path)
    monkeypatch.setattr(pointman_extension, "STREAM_IDLE", 0.005)
    got: list[int] = []
    gaps = random.Random(67)
    for seq in range(300):
        ext._notified("pane.mic", lambda p: got.append(p.seq), mic("pane_9", seq).to_json())
        time.sleep(gaps.uniform(0, 0.01))
    end = time.monotonic() + 5
    while len(got) < 300 and time.monotonic() < end:
        time.sleep(0.01)
    assert got == list(range(300))


CLOSING_MAIN = PANE_MAIN.replace('''@ext.pane("call")
def call(pane):
''', '''opened = []


@ext.pane("call")
def call(pane):
    opened.append(pane)
''').replace('''def mic(req):
    time.sleep(0.05)
''', '''def mic(req):
    time.sleep(0.2)
    if req.seq == 2:
        opened[0].close("ended")            # the call ends from the extension's side
''')


def test_frames_after_the_extension_closes_its_own_pane_are_dropped(tmp_path):
    # voicelab [18947]: frames still queued run before on_close; later ones are dropped, never run on another
    # thread ahead of them
    root = tmp_path / "callpane-ext"
    (root / "callpane").mkdir(parents=True)
    (root / "extension.toml").write_text(PANE_MANIFEST)
    (root / "callpane" / "__init__.py").write_text("")
    (root / "callpane" / "__main__.py").write_text(textwrap.dedent(CLOSING_MAIN))
    with StandInNode(root) as node:
        view = node.open_pane("call")
        for seq in range(5):
            node.notify(mic(view.id, seq))
        end = time.monotonic() + 10
        while "mic2" not in node.call("callpane.log") and time.monotonic() < end:
            time.sleep(0.02)
        node.notify(mic(view.id, 5))   # mic3 and mic4 are still queued
        node.notify(mic(view.id, 6))
        while "closed" not in (got := node.call("callpane.log")) and time.monotonic() < end:
            time.sleep(0.05)
        time.sleep(0.5)                                         # time enough for mic5 and mic6, were they run
        got = node.call("callpane.log")
    assert got == ["mic0", "mic1", "mic2", "mic3", "mic4", "closed"]
