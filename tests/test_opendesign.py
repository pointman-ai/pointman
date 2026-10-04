"""Open Design as a node extension (extensions/opendesign) against a stand-in for its daemon and for
Claude Code (tests/fake_opendesign): a design from a brief, a revision of the same project, the
node's permission mode instead of Open Design's, no board in the runs, cancelling, and the node
publishing the page with its still."""

import json
import os
import time
from pathlib import Path

import pytest

from messageboard.agent import media
from messageboard.agent.config import AgentConfig
from messageboard.agent.extensions import NodeExtensions, summary
from messageboard.extensions.host import ExtensionError, ExtensionHost, Output

ROOT = Path(__file__).resolve().parents[1]
FAKE = Path(__file__).with_name("fake_opendesign")


@pytest.fixture
def od(tmp_path):
    """The extension with a 'built' Open Design whose node is the stand-in, and the fake claude first on PATH."""
    checkout = tmp_path / "open-design"
    (checkout / "apps" / "daemon" / "dist").mkdir(parents=True)
    (checkout / "apps" / "daemon" / "dist" / "cli.js").write_text("// the stand-in's node ignores this")
    allow = tmp_path / "node-allow.toml"
    host = ExtensionHost(ROOT / "extensions" / "opendesign", node="studio", machine="studio",
                         state_dir=tmp_path / "state",
                         settings={"path": str(checkout), "node": str(FAKE / "node"), "still": False},
                         env={"PATH": f"{FAKE}{os.pathsep}{os.environ['PATH']}", "MB_NODE_ALLOW": str(allow),
                              "MB_BOARD_TOKEN": "never-for-a-design-run"})
    host.allow = allow
    host.data = tmp_path / "state" / "extensions" / "opendesign" / "od"
    host.start()
    assert host.wait_ready(), host.error
    yield host
    host.stop()


def calls(host) -> list[dict]:
    return [json.loads(line) for line in (host.data / "fake-calls.jsonl").read_text().splitlines()]


def test_a_design_from_a_brief(od, tmp_path):
    res = od.run("opendesign.make", {"brief": "A calm settings screen", "design_md": "# Tokens\nInk on paper."},
                 work=tmp_path / "w", timeout=60)
    project = res.result["project"]
    assert project.startswith("a-calm-settings-screen-") and res.result["revised"] is False
    page = res.main("page")
    assert page.path == od.data / "projects" / project / "index.html"
    assert "A calm settings screen" in page.path.read_text() and page.meta["file"] == project
    made = [c for c in calls(od) if c["call"] == "create_project"]
    assert made == [{"call": "create_project", "id": project, "name": project,
                     "customInstructions": "# Tokens\nInk on paper.", "skipDiscoveryBrief": True}]
    run = next(c for c in calls(od) if c["call"] == "run")
    assert run["pluginId"] == "od-default" and run["agentId"] == "claude"
    assert od.events["opendesign.status"]["running"] is True


def test_the_node_decides_how_claude_runs(od, tmp_path):
    od.run("opendesign.make", {"brief": "One"}, work=tmp_path / "w1", timeout=60)
    folder = next((od.data / "projects").iterdir())
    seen = json.loads((folder / "claude-argv.json").read_text())
    # Open Design asked for bypassPermissions: the node's own mode instead, and no MCP servers
    assert "bypassPermissions" not in seen["argv"]
    assert seen["argv"][-3:] == ["--permission-mode", "auto", "--strict-mcp-config"]
    assert seen["mb_env"] == []                     # nothing of the board's reaches the run
    # the node's allowlist says otherwise: that, from the next start of its daemon
    od.allow.write_text('permission_mode = "acceptEdits"\n')
    od.stop()
    od2 = ExtensionHost(od.root, node="studio", machine="studio", state_dir=tmp_path / "state",
                        settings=od.settings, env=od.extra_env)
    od2.start()
    try:
        assert od2.wait_ready()
        r = od2.run("opendesign.make", {"brief": "Two"}, work=tmp_path / "w2", timeout=60)
        seen = json.loads((od.data / "projects" / r.result["project"] / "claude-argv.json").read_text())
        assert seen["argv"][-3:] == ["--permission-mode", "acceptEdits", "--strict-mcp-config"]
    finally:
        od2.stop()


def test_the_same_project_again_is_a_revision(od, tmp_path):
    first = od.run("opendesign.make", {"brief": "Inbox, dense"}, work=tmp_path / "w1", timeout=60)
    project = first.result["project"]
    again = od.run("opendesign.make", {"brief": "Inbox, airier", "project": project, "design_md": "# v2"},
                   work=tmp_path / "w2", timeout=60)
    assert again.result == {**again.result, "project": project, "revised": True}
    assert again.main("page").path == first.main("page").path            # the same card, a new version
    assert "Inbox, airier" in again.main("page").path.read_text()
    assert [c for c in calls(od) if c["call"] == "patch_project"] == [
        {"call": "patch_project", "id": project, "customInstructions": "# v2"}]


def test_a_failed_run_says_why(od, tmp_path):
    with pytest.raises(ExtensionError, match="ended failed: the model gave up"):
        od.run("opendesign.make", {"brief": "please fail"}, work=tmp_path / "w", timeout=60)


def test_cancelling_stops_the_run(od, tmp_path):
    asked = time.monotonic()
    with pytest.raises(ExtensionError) as e:
        od.run("opendesign.make", {"brief": "slow one"}, work=tmp_path / "w", timeout=60,
               cancelled=lambda: time.monotonic() - asked > 1.5)
    assert e.value.cancelled
    assert any(c["call"] == "cancel" for c in calls(od))


def test_not_built_says_where_it_looked(tmp_path):
    host = ExtensionHost(ROOT / "extensions" / "opendesign", node="studio", machine="studio",
                         state_dir=tmp_path / "state", settings={"path": str(tmp_path / "nowhere")})
    host.start()
    try:
        assert host.wait_ready()
        with pytest.raises(ExtensionError, match="isn't built at") as e:
            host.run("opendesign.make", {"brief": "x"}, work=tmp_path / "w", timeout=30)
        assert e.value.retry
        assert host.events["opendesign.status"]["running"] is False
    finally:
        host.stop()


def test_stopping_the_extension_stops_its_daemon(od, tmp_path):
    od.run("opendesign.make", {"brief": "x"}, work=tmp_path / "w", timeout=60)
    pid = int((tmp_path / "state" / "extensions" / "opendesign" / "daemon.pid").read_text())
    od.stop()
    end = time.monotonic() + 15
    while time.monotonic() < end:
        try:
            os.kill(pid, 0)
        except ProcessLookupError:
            break
        time.sleep(0.1)
    else:
        pytest.fail("the daemon outlived the extension")


class Publisher:
    def __init__(self):
        self.published = []

    def upload_and_publish(self, build, **kw):
        self.published.append((build, kw))
        return {"asset_id": 1}


def test_the_node_publishes_the_page_with_its_still(tmp_path):
    from PIL import Image

    folder = tmp_path / "projects" / "inbox-1a2b"
    folder.mkdir(parents=True)
    page = folder / "inbox-screen.html"           # Open Design names its pages as it likes
    page.write_text("<!doctype html><title>Inbox</title><h1>Inbox</h1>")
    still = tmp_path / "inbox.png"
    Image.new("RGB", (1440, 2400), "white").save(still)
    cfg = AgentConfig(server="http://x", token="t", root=tmp_path / "dailies", name="studio")
    pub = Publisher()
    jobs = NodeExtensions(cfg, tmp_path / "state", client=None, publisher=pub, finish=None, cancelled=None)
    outs = [Output(page, "page", "main", {"file": "inbox-1a2b", "publish_as": "index.html"}),
            Output(still, "image", "poster", {})]
    result = {"project": "inbox-1a2b", "revised": True, "seconds": 840}
    (tmp_path / "w").mkdir()                 # the publisher's work folder (publisher.workdir())
    jobs.publish(outs[0], outs, {"id": 7, "kind": "opendesign.make", "created_by": "loupe"}, result, tmp_path / "w")
    build, kw = pub.published[0]
    assert kw["asset_path"] == "opendesign/inbox-1a2b/index.html" and kw["project"]["slug"] == "opendesign"
    roles = {f.role: f for f in build.files}
    assert set(roles) == {"page", "preview", "thumb"} and build.kind == "page"
    assert (roles["preview"].width, roles["preview"].height) == (1440, 2400)
    assert kw["title"] == "Inbox" and "Revised with Open Design in 14 min" in kw["caption"]
    assert "project inbox-1a2b" in summary("opendesign.make", result)


def test_extension_settings_come_from_agent_toml(tmp_path):
    from messageboard.agent.config import load

    p = tmp_path / "agent.toml"
    p.write_text('server = "http://x"\ntoken = "t"\nroot = "/tmp"\nextensions = ["opendesign"]\n'
                 '[extension_settings.opendesign]\npath = "~/od"\nnode = "/opt/node24/bin/node"\n')
    assert load(p).extension_settings == {"opendesign": {"path": "~/od", "node": "/opt/node24/bin/node"}}


def test_sessions_an_extension_runs_arent_reported(tmp_path):
    from messageboard.agent.daemon import _inside

    ext_dir = tmp_path / "state" / "extensions"
    (ext_dir / "opendesign" / "od" / "projects" / "p").mkdir(parents=True)
    assert _inside(str(ext_dir / "opendesign" / "od" / "projects" / "p"), ext_dir)
    assert not _inside(str(tmp_path / "work"), ext_dir) and not _inside(None, ext_dir)
    assert media  # the node's media module is what publishes the still
