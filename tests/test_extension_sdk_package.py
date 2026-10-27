"""The extension SDK as a package of its own (MB-38): the stand-in node an extension in its own repo
tests against (pointman_extension_testing), driving a small extension the way a node does, and the wheel
shipping the very files a node puts on an extension's path."""

from __future__ import annotations

import shutil
import subprocess
import sys
import textwrap
import zipfile
from pathlib import Path

import pytest

SDK = Path(__file__).resolve().parents[1] / "src" / "messageboard" / "extensions" / "sdk"
sys.path.insert(0, str(SDK))

from pointman_extension_testing import ExtensionFailed, StandInNode  # noqa: E402
import pointman_extension_types as types  # noqa: E402

MANIFEST = """
[extension]
id = "demo"
name = "Demo"
version = "0.2.0"
platforms = ["macos", "linux"]

[run]
command = ["python3", "-m", "demo"]
runtime = "python3.12"

[permissions]
secrets = ["demo.*", "shared.key"]

[[commands]]
kind = "demo.render"
title = "Render"
params = {type = "object"}
lane = "main"

[[commands]]
kind = "demo.later"
title = "Not now"
params = {type = "object"}
"""

MAIN = """
import pointman_extension_types as types
from pointman_extension import Extension, Retry

ext = Extension()

@ext.command("demo.render")
def render(job):
    job.progress(0.5, "half", frames=job.params.get("frames"))
    job.save({"at": 5})
    out = job.work / "out.txt"
    out.write_text("made")
    job.output(out, kind="text")
    ext.event("demo.status", {"rendered": True})
    return {"frames": job.params.get("frames"), "quality": ext.settings.get("quality")}

@ext.command("demo.later")
def later(job):
    raise Retry("Demo isn't open")

@ext.method("demo.where")
def where(params):
    return {"config_dir": str(ext.config_dir), "own_file": str(ext.allowed(ext.config_dir / "own.json"))}

@ext.method("demo.ask")
def ask(params):
    if params.get("what") == "list":
        return ext.request(types.SecretListRequest(prefix=params.get("prefix", ""))).to_json()
    return {"value": ext.secret(params["name"])}

ext.run()
"""


@pytest.fixture
def demo(tmp_path: Path) -> Path:
    root = tmp_path / "demo-ext"
    (root / "demo").mkdir(parents=True)
    (root / "extension.toml").write_text(MANIFEST)
    (root / "demo" / "__init__.py").write_text("")
    (root / "demo" / "__main__.py").write_text(textwrap.dedent(MAIN))
    return root


def test_a_command_runs_and_reports_as_on_a_node(demo, tmp_path):
    with StandInNode(demo, settings={"quality": "high"}, state_dir=tmp_path / "state") as node:
        assert node.info == types.InitializeResponse(protocol=types.Protocol.PROTOCOL_TYPED, id="demo", version="0.2.0")
        done = node.run("demo.render", {"frames": 10}, cid="req-412")
    assert done.result == {"frames": 10, "quality": "high"}
    assert done.progress == [types.ProgressRequest(command=types.CommandRef(id="req-412"), fraction=0.5,
                                                   stage="half", detail={"frames": 10})]
    assert done.checkpoints == [{"at": 5}]
    assert [(Path(o.path).name, o.kind, o.role) for o in done.outputs] == \
        [("out.txt", "text", types.OutputRequest.Role.ROLE_MAIN)]
    assert node.events == {"demo.status": {"rendered": True}}


def test_it_has_a_settings_folder_of_its_own(demo, tmp_path):
    # initialize's config_dir (MB-383): where the node keeps its config.toml, and files of its own may go
    with StandInNode(demo, state_dir=tmp_path / "state", config_dir=tmp_path / "cfg" / "demo") as node:
        got = node.call("demo.where", {})
    assert got == {"config_dir": str(tmp_path / "cfg" / "demo"), "own_file": str((tmp_path / "cfg" / "demo" / "own.json").resolve())}
    with StandInNode(demo, state_dir=tmp_path / "state") as node:
        assert node.call("demo.where", {})["config_dir"] == str(tmp_path / "state" / "config" / "demo")


def test_a_failure_says_whether_to_try_again(demo):
    with StandInNode(demo) as node:
        with pytest.raises(ExtensionFailed) as failed:
            node.run("demo.later")
    assert str(failed.value) == "Demo isn't open" and failed.value.retry


def test_secrets_only_within_its_permissions(demo):
    vault = {"demo.work": "w", "shared.key": "s", "rota.work": "not yours"}
    with StandInNode(demo, secrets=vault) as node:
        assert node.call("demo.ask", {"name": "demo.work"}) == {"value": "w"}
        assert node.call("demo.ask", {"name": "shared.key"}) == {"value": "s"}
        with pytest.raises(ExtensionFailed, match="isn't in its permissions"):
            node.call("demo.ask", {"name": "rota.work"})
        with pytest.raises(ExtensionFailed, match="no secret 'demo.spare'"):
            node.call("demo.ask", {"name": "demo.spare"})
        assert node.call("demo.ask", {"what": "list", "prefix": "demo."}) == {"names": ["demo.work"]}
        assert node.call("demo.ask", {"what": "list", "prefix": ""}) == {"names": ["demo.work", "shared.key"]}
        assert ("secret.get", types.SecretGetRequest(secret=types.SecretRef(name="rota.work"))) in node.asked


def test_new_settings_start_it_again_with_them(demo):
    # there's no settings.changed (TYPES-9): a node starts the extension again when its config.toml changes
    with StandInNode(demo, settings={"quality": "low"}) as node:
        node.restart({"quality": "best"})
        assert node.run("demo.render", {"frames": 1}).result["quality"] == "best"


def test_a_crash_fails_what_was_waiting(demo):
    (demo / "demo" / "__main__.py").write_text("import sys\nsys.stdin.readline()\nsys.exit(3)\n")
    node = StandInNode(demo)
    with pytest.raises(ExtensionFailed, match="stopped before answering"):
        node.start(timeout=10)
    node.stop()


@pytest.mark.skipif(shutil.which("uv") is None, reason="needs uv to build the wheel")
def test_the_wheel_ships_the_files_a_node_uses(tmp_path):
    root = Path(__file__).resolve().parents[1]
    subprocess.run(["uv", "build", "--wheel", str(root / "sdk" / "python"), "-o", str(tmp_path)],
                   check=True, capture_output=True)
    wheel = next(tmp_path.glob("pointman_extension-*.whl"))
    with zipfile.ZipFile(wheel) as z:
        for name in ("pointman_extension.py", "pointman_extension_types.py", "pointman_extension_testing.py"):
            assert z.read(name) == (SDK / name).read_bytes()


TEMPLATE = Path(__file__).resolve().parents[1] / "sdk" / "template"


def test_the_template_is_a_valid_extension():
    from messageboard.extensions.manifest import load
    manifest = load(TEMPLATE)
    assert manifest.extension.id == "hello"
    assert [c.kind for c in manifest.commands] == ["hello.greet"]


def test_the_templates_own_tests_pass_against_the_stand_in(tmp_path):
    shutil.copytree(TEMPLATE, tmp_path / "hello-ext")
    env = {"PATH": "/usr/bin:/bin", "PYTHONPATH": str(SDK), "HOME": str(tmp_path)}
    run = subprocess.run([sys.executable, "-m", "pytest", "-q", "-p", "no:cacheprovider"], cwd=tmp_path / "hello-ext",
                         env=env, capture_output=True, text=True, timeout=120)
    assert run.returncode == 0, run.stdout + run.stderr
    assert "3 passed" in run.stdout
