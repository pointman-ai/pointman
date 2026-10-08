"""agent.toml's `moved` (MB-191's switch, thread 649 [4366]): what the Rust node does now, so the Python
node leaves it alone. "dailies": no watching, publishing or publish/rescan jobs here (the dailies
extension has them), while Resolve and its notes stay. "extensions": none starts here, and none of their
jobs is taken, so rota never runs twice on one state folder."""

import signal
import time

import pytest
from fastapi.testclient import TestClient

from messageboard.agent import extensions as node_extensions
from messageboard.agent.config import AgentConfig, load, moved
from messageboard.agent.extensions import NodeExtensions, runs_here, wanted

from .test_agent import make_agent, world  # noqa: F401  (a fixture)
from .test_extensions import MINIMAL


def test_moved_in_agent_toml(tmp_path):
    path = tmp_path / "agent.toml"
    path.write_text('server = "http://x"\ntoken = "t"\nroot = "/tmp"\nmoved = ["dailies", "extensions"]\n')
    cfg = load(path)
    assert cfg.moved == ["dailies", "extensions"]
    assert moved(cfg, "dailies") and moved(cfg, "rota") and moved(cfg, "spacesheep")
    assert not moved(cfg, "resolve")            # Resolve stays with the Resolve thread until it moves by name

    one = AgentConfig(server="http://x", token="t", root=tmp_path, moved=["rota"])
    assert moved(one, "rota") and not moved(one, "opendesign") and not moved(one, "dailies")
    assert not moved(AgentConfig(server="http://x", token="t", root=tmp_path), "dailies")


def run_once(agent, monkeypatch) -> dict:
    """The agent's main loop, once through, recording which of its dailies parts it called."""
    from messageboard.agent import daemon

    called: dict[str, int] = {}
    for name in ("refresh_syncs", "full_scan", "settle", "write_notes_files"):
        real = getattr(agent, name)

        def spy(*a, _real=real, _name=name, **k):
            called[_name] = called.get(_name, 0) + 1
            return _real(*a, **k)
        monkeypatch.setattr(agent, name, spy)
    monkeypatch.setattr(daemon.otel, "setup", lambda *a, **k: None)
    term = signal.getsignal(signal.SIGTERM)      # run() takes SIGTERM for itself: pytest's back after
    try:
        agent.run(once=True)
    finally:
        signal.signal(signal.SIGTERM, term)
    return called


def test_moved_dailies_leave_publishing_to_the_rust_node(world, monkeypatch):
    app, cfg, root, viewer = world
    from PIL import Image

    Image.new("RGB", (64, 64), (200, 0, 0)).save(root / "scene" / "concept.png")
    client = TestClient(app)
    general = next(c["id"] for c in client.get("/api/channels", headers=viewer).json() if c["name"] == "general")
    client.post("/api/syncs", json={"path": "scene", "channel_id": general, "title": "Scene"}, headers=viewer)
    asked = client.post("/api/requests", json={"kind": "publish", "params": {"path": "scene/concept.png"}},
                        headers=viewer).json()

    cfg.moved = ["dailies"]
    agent = make_agent(app, cfg, since=3600)
    assert not agent.publishing and cfg.resolve is False      # (the test's config has Resolve off anyway)
    claimed: list[list[str]] = []
    real_claim = agent.client.claim
    monkeypatch.setattr(agent.client, "claim", lambda kinds, machine=None: claimed.append(kinds) or
                        real_claim(kinds, machine=machine))
    called = run_once(agent, monkeypatch)

    assert called == {}, "it watched, scanned or wrote notes files"
    assert claimed and all("publish" not in k and "rescan" not in k for k in claimed)
    assert all("extension.install" in k for k in claimed)       # extensions haven't moved
    assert client.get("/api/feed", headers=viewer).json()["items"] == []
    req = next(r for r in client.get("/api/requests", headers=viewer).json() if r["id"] == asked["id"])
    assert req["status"] == "queued"                             # left for the Rust node's dailies
    assert agent.info()["moved"] == ["dailies"]


def test_without_moved_the_same_loop_publishes(world, monkeypatch):
    """The test above isn't empty: with nothing moved, the same once-through loop publishes the file."""
    app, cfg, root, viewer = world
    from PIL import Image

    Image.new("RGB", (64, 64), (0, 200, 0)).save(root / "scene" / "concept.png")
    client = TestClient(app)
    general = next(c["id"] for c in client.get("/api/channels", headers=viewer).json() if c["name"] == "general")
    client.post("/api/syncs", json={"path": "scene", "channel_id": general, "title": "Scene"}, headers=viewer)
    agent = make_agent(app, cfg, since=3600)
    assert agent.publishing
    called = run_once(agent, monkeypatch)
    assert called["refresh_syncs"] and called["full_scan"]
    deadline = time.time() + 30
    while time.time() < deadline and not client.get("/api/feed", headers=viewer).json()["items"]:
        time.sleep(0.2)
    assert [i["asset"]["path"] for i in client.get("/api/feed", headers=viewer).json()["items"]] == ["scene/concept.png"]


@pytest.fixture
def installed(tmp_path, monkeypatch):
    """Two extensions installed and turned on in agent.toml: demo, and a Resolve."""
    for ext_id in ("demo", "resolve"):
        pkg = tmp_path / "installed" / ext_id
        (pkg / ext_id).mkdir(parents=True)
        (pkg / "extension.toml").write_text(MINIMAL.replace("demo", ext_id))
    monkeypatch.setattr(node_extensions, "allowed", list)
    return tmp_path


def jobs_for(tmp_path, moved_parts):
    cfg = AgentConfig(server="http://x", token="t", root=tmp_path, name="studio", extensions=["demo", "resolve"],
                      extensions_dir=str(tmp_path / "installed"), moved=moved_parts)
    return cfg, NodeExtensions(cfg, tmp_path / "state", client=None, publisher=None,
                               finish=lambda *a, **k: None, cancelled=lambda rid: False)


def test_moved_extensions_start_nothing_here(installed):
    cfg, jobs = jobs_for(installed, ["extensions"])
    assert jobs.hosts == {} and jobs.kinds() == []
    assert wanted(cfg, installed / "state") == ["demo", "resolve"]     # still on: `pointman node list` says so
    assert runs_here(cfg, installed / "state") == ["resolve"]          # Resolve stays, by the Resolve thread
    assert jobs.follow() == [] and jobs.hosts == {}                    # nor does it start one later

    cfg, jobs = jobs_for(installed, ["opendesign"])                   # one moved by its id: the rest stay
    assert set(jobs.hosts) == {"demo"}


def test_one_moved_while_the_node_runs_stops_here_without_a_restart(installed):
    """patchbay, thread 5179 [5399]: linear went into `moved` after the node started, and its copy here
    ran on until a restart. follow() reads `moved` again each time round."""
    path = installed / "agent.toml"
    toml = (f'server = "http://x"\ntoken = "t"\nroot = "{installed}"\nname = "studio"\nextensions = ["demo"]\n'
            f'extensions_dir = "{installed / "installed"}"\n')
    path.write_text(toml)
    cfg = load(path)
    jobs = NodeExtensions(cfg, installed / "state", client=None, publisher=None,
                          finish=lambda *a, **k: None, cancelled=lambda rid: False)
    assert set(jobs.hosts) == {"demo"} and jobs.follow() == []
    path.write_text(toml + 'moved = ["demo"]\n')
    assert jobs.follow() == ["stopped demo"] and jobs.hosts == {} and cfg.moved == ["demo"]
    path.write_text("not toml [")                                       # a half-written file: what it had stays
    assert jobs.follow() == [] and cfg.moved == ["demo"]
    path.write_text(toml)                                               # moved back: it starts here again
    assert jobs.follow() == ["started demo 0.1.0"] and set(jobs.hosts) == {"demo"}


def test_moved_extensions_leave_installs_to_the_rust_node(world, monkeypatch):
    app, cfg, _root, _viewer = world
    cfg.moved = ["extensions"]
    agent = make_agent(app, cfg)
    claimed: list[list[str]] = []
    monkeypatch.setattr(agent.client, "claim", lambda kinds, machine=None: claimed.append(kinds))
    agent.poll_requests()
    assert claimed and "extension.install" not in claimed[0] and "extension.remove" not in claimed[0]
    assert "publish" in claimed[0] and "spawn" in claimed[0]             # the dailies haven't moved


def test_the_heartbeat_carries_the_moved_extensions_status(world, monkeypatch, tmp_path):
    """Both nodes have the machine's one token and core keeps one heartbeat per token: the Rust node's
    extensions (rota's accounts, its credentials form) go in this node's, from its socket (1018 [4458])."""
    from messageboard.agent import wake

    app, cfg, _root, _viewer = world
    cfg.moved = ["rota"]
    agent = make_agent(app, cfg)
    rota = {"id": "rota", "version": "0.9.1", "state": "running", "events": {"rota.accounts": {"current": "default"}},
            "credentials": [{"id": "account", "item": "rota.{label}", "needed": 1, "have": 1, "sign_in": True}]}
    asked = []
    monkeypatch.setattr(wake, "node_op", lambda op, **kw: asked.append(op) or {
        "extensions": [rota, {"id": "opendesign", "state": "running"}, "junk"]})
    monkeypatch.setattr(wake, "NODE_SOCKET", tmp_path / "none.sock")
    assert "rota" not in [e.get("id") for e in agent.info()["extensions"]] and asked == []   # no Rust node here

    (tmp_path / "node.sock").touch()
    monkeypatch.setattr(wake, "NODE_SOCKET", tmp_path / "node.sock")
    got = [e for e in agent.info()["extensions"] if e.get("id") in ("rota", "opendesign")]
    assert got == [rota] and asked == ["node.extensions"]       # only what `moved` gave it

    def old_node(op, **kw):
        raise wake.NodeError("node.extensions: not an op line")
    monkeypatch.setattr(wake, "node_op", old_node)
    assert "rota" not in [e.get("id") for e in agent.info()["extensions"]]
