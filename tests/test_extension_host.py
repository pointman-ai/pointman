"""Extensions running in their own process (docs/dev/extensions.md): the node's host, the extension
runtime, and the Resolve extension against a stand-in for Resolve."""

import textwrap
import time
from pathlib import Path

import pytest

from messageboard.agent.config import AgentConfig
from messageboard.agent.extensions import ResolveViaExtension
from messageboard.agent.resolve import ResolveUnavailable
from messageboard.extensions.host import ExtensionError, ExtensionHost, find

ROOT = Path(__file__).resolve().parents[1]
FAKE = Path(__file__).with_name("fake_resolve")


def fake_env(tmp_path: Path, **extra) -> dict:
    lib = tmp_path / "fusionscript.so"
    lib.write_bytes(b"")
    return {"RESOLVE_SCRIPT_API": str(FAKE), "RESOLVE_SCRIPT_LIB": str(lib), "RESOLVE_APP": str(tmp_path),
            "MB_RESOLVE_FAKE": "1", **extra}


def wait_for(cond, timeout=10.0):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if cond():
            return True
        time.sleep(0.05)
    return False


@pytest.fixture
def resolve(tmp_path):
    host = ExtensionHost(ROOT / "extensions" / "resolve", node="studio", machine="studio", state_dir=tmp_path,
                         env=fake_env(tmp_path), settings={"auto_render_idle_minutes": 5})
    host.start()
    assert host.wait_ready(), host.error
    yield host
    host.stop()


def test_resolve_status_event(resolve):
    assert wait_for(lambda: resolve.events.get("resolve.status", {}).get("connected"))
    st = resolve.events["resolve.status"]
    assert st["project"] == "Loft Video" and st["timeline"]["name"] == "Edit v3"
    assert len(st["timeline"]["digest"]) == 40      # auto renders are on, so the edit's digest comes too
    assert resolve.status()["state"] == "running"


def test_resolve_render(resolve, tmp_path):
    seen = []
    res = resolve.run("resolve.render", {"height": 720}, work=tmp_path / "w",
                      progress=lambda f, stage, detail: seen.append((f, stage)))
    out = res.main("video")
    assert out.path.exists() and out.path.parent == tmp_path / "w"
    snap = out.meta["timeline"]
    assert snap["name"] == "Edit v3" and snap["fps"] == 25 and len(snap["tracks"]) == 2
    assert res.result["project"] == "Loft Video"
    assert seen and seen[0][1] == "render"


def test_resolve_still_and_markers(resolve, tmp_path):
    out = resolve.run("resolve.still", {}, work=tmp_path / "s").main("image")
    assert out.path.read_bytes().startswith(b"\x89PNG") and out.meta["timecode"] == "01:00:02:00"
    note = {"id": 7, "body": "Tighten this cut", "timecode": 2.0, "author": "james"}
    added = resolve.run("resolve.marker", {"note": note, "project": "Loft Video", "timeline": "Edit v3"}).result
    assert added == {"marker": "added", "frame": 50, "timeline": "Edit v3", "project": "Loft Video"}
    other = resolve.run("resolve.marker", {"note": note, "project": "Another", "timeline": "Edit v3"}).result
    assert other is None    # not the project open in Resolve: try again later


def test_params_are_checked(resolve):
    with pytest.raises(ExtensionError, match="resolve.render"):
        resolve.run("resolve.render", {"height": 10})
    with pytest.raises(ExtensionError, match="isn't a command"):
        resolve.run("resolve.delete_everything", {})


def test_cancel(tmp_path):
    host = ExtensionHost(ROOT / "extensions" / "resolve", node="studio", machine="studio", state_dir=tmp_path,
                         env=fake_env(tmp_path, FAKE_RESOLVE_RENDER_POLLS="60"))
    host.start()
    try:
        t0 = time.monotonic()
        with pytest.raises(ExtensionError) as e:
            host.run("resolve.render", {}, cancelled=lambda: time.monotonic() - t0 > 1.5)
        assert e.value.cancelled and time.monotonic() - t0 < 10
    finally:
        host.stop()


def test_resolve_not_installed(tmp_path):
    host = ExtensionHost(ROOT / "extensions" / "resolve", node="studio", machine="studio", state_dir=tmp_path,
                         env={"RESOLVE_APP": str(tmp_path / "nope")})
    host.start()
    try:
        assert wait_for(lambda: "resolve.status" in host.events)
        assert host.events["resolve.status"] == {"connected": False, "reason": "Resolve isn't installed"}
        with pytest.raises(ExtensionError) as e:
            host.run("resolve.still", {})
        assert e.value.retry      # worth asking again once Resolve is there
    finally:
        host.stop()


def test_the_node_through_the_switch(tmp_path):
    """The daemon's ResolveBridge calls, answered by the extension."""
    cfg = AgentConfig(server="http://x", token="t", root=tmp_path, name="studio", auto_render_idle_minutes=5,
                      extensions=["resolve"], extensions_dir=str(ROOT / "extensions"))
    bridge = ResolveViaExtension(cfg, tmp_path, env=fake_env(tmp_path))
    try:
        assert wait_for(lambda: bridge.status().get("connected")), bridge.status()
        assert wait_for(lambda: bridge.signature() is not None)
        project, timeline, digest = bridge.signature()
        assert (project, timeline) == ("Loft Video", "Edit v3")
        path, snap = bridge.render(tmp_path / "r", height=480)
        assert path.exists() and snap["height"] == 2160
        path, info = bridge.still(tmp_path / "s")
        assert info["project"] == "Loft Video"
        note = {"id": 9, "body": "Fix the audio", "timecode": 4.0, "resolved": True}
        assert bridge.apply_note(note, "Loft Video", "Edit v3")["marker"] == "added"
    finally:
        bridge.close()


def test_the_switch_without_resolve(tmp_path):
    cfg = AgentConfig(server="http://x", token="t", root=tmp_path, extensions=["resolve"],
                      extensions_dir=str(ROOT / "extensions"))
    bridge = ResolveViaExtension(cfg, tmp_path, env={"RESOLVE_APP": str(tmp_path / "nope")})
    try:
        with pytest.raises(ResolveUnavailable):
            bridge.still(tmp_path / "s")
    finally:
        bridge.close()


# ---------------------------------------------------------------- the runtime, with a tiny extension

DEMO_TOML = """
[extension]
id = "demo"
name = "Demo"
version = "0.1.0"
publisher = "aurelio"
summary = "For tests."
node = ">=0.1,<1"
platforms = ["macos-arm64", "linux-x86_64"]

[run]
command = ["python", "-m", "demo_ext"]
runtime = "python3.12"

[settings]
type = "object"
[settings.properties.greeting]
type = "string"
default = "hi"

[[commands]]
kind = "demo.echo"
title = "Echo"
params = { type = "object" }
lane = "one"

[permissions]
secrets = ["demo_token"]

[[commands]]
kind = "demo.secret"
title = "Secret"
params = { type = "object", properties = { name = { type = "string" } } }

[[commands]]
kind = "demo.crash"
title = "Crash"
params = { type = "object" }

[[commands]]
kind = "demo.steps"
title = "Steps"
params = { type = "object" }
resumable = true

[[events]]
name = "demo.ticks"
description = "Counts."
"""

DEMO_MAIN = '''
import os, threading
from pointman_extension import Extension
ext = Extension()
ticks = [0]

@ext.command("demo.echo")
def echo(job):
    return {"params": job.params, "greeting": ext.settings["greeting"], "lane": threading.current_thread().name,
            "has_token": any("TOKEN" in k for k in os.environ)}

@ext.command("demo.secret")
def secret(job):
    return {"value": ext.secret(job.params["name"])}

@ext.command("demo.crash")
def crash(job):
    os._exit(3)

@ext.command("demo.steps")
def steps(job):
    done = (job.checkpoint or {}).get("done", 0)
    for i in range(done, 3):
        job.save({"done": i + 1})
        if i == 1 and not job.checkpoint:
            os._exit(4)       # dies halfway the first time
    return {"resumed_from": done}

def tick():
    ticks[0] += 1
    ext.event("demo.ticks", {"n": min(ticks[0], 2)})

ext.every(0.1, tick, lane="one")
ext.run()
'''


@pytest.fixture
def demo(tmp_path, monkeypatch):
    root = tmp_path / "demo"
    (root / "demo_ext").mkdir(parents=True)
    (root / "extension.toml").write_text(DEMO_TOML)
    (root / "demo_ext" / "__init__.py").write_text("")
    (root / "demo_ext" / "__main__.py").write_text(textwrap.dedent(DEMO_MAIN))
    monkeypatch.setenv("MB_TEST_TOKEN", "secret")
    events = []
    host = ExtensionHost(root, node="n", machine="m", state_dir=tmp_path / "state",
                         on_event=lambda name, data: events.append((name, data)),
                         secrets=lambda name: f"sealed-{name}")
    host.start()
    assert host.wait_ready(), host.error
    yield host, events
    host.stop()


def test_runtime_basics(demo):
    host, events = demo
    r = host.run("demo.echo", {"x": 1}).result
    assert r == {"params": {"x": 1}, "greeting": "hi", "lane": "lane-one", "has_token": False}
    assert wait_for(lambda: len(events) >= 2)
    time.sleep(0.5)
    assert events == [("demo.ticks", {"n": 1}), ("demo.ticks", {"n": 2})]    # only when it changed


def test_secrets_by_name_and_only_its_own(demo):
    host, _ = demo
    assert host.run("demo.secret", {"name": "demo_token"}).result == {"value": "sealed-demo_token"}
    with pytest.raises(ExtensionError, match="isn't in its permissions"):
        host.run("demo.secret", {"name": "github_token"})


def test_settings_change(demo):
    host, _ = demo
    host.change_settings({"greeting": "hello"})
    assert host.run("demo.echo", {}).result["greeting"] == "hello"


def test_crash_restarts(demo):
    host, _ = demo
    pid = host._proc.pid
    with pytest.raises(ExtensionError) as e:
        host.run("demo.crash", {})
    assert e.value.retry
    assert wait_for(lambda: host.state == "running" and host._proc.pid != pid)
    assert host.run("demo.echo", {}).result["greeting"] == "hi"


def test_resume_from_checkpoint(demo):
    host, _ = demo
    try:
        # if it dies before saying it has the command, the host asks again once it's back
        result = host.run("demo.steps", {}, cid="job-1").result
    except ExtensionError as e:
        # if it dies after, the command fails, worth retrying; asked again straight away, it
        # waits for the restart
        assert e.retry
        result = host.run("demo.steps", {}, cid="job-1").result
    assert result == {"resumed_from": 2}            # either way, from the checkpoint
    assert host._checkpoints() == {}


def test_find(tmp_path):
    (tmp_path / "x" / "0.2.0").mkdir(parents=True)
    (tmp_path / "x" / "0.10.0").mkdir(parents=True)
    for v in ("0.2.0", "0.10.0"):
        (tmp_path / "x" / v / "extension.toml").write_text("")
    assert find(tmp_path, "x").name == "0.10.0"
    assert find(ROOT / "extensions", "resolve") == ROOT / "extensions" / "resolve"
    with pytest.raises(ExtensionError, match="isn't installed"):
        find(tmp_path, "nope")
