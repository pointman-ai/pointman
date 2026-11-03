"""Agent profiles (AP1, MB-399; the design in thread 7431): an extension with an [agent] table is a profile, and
/spawn makes agents from one. Core checks the manifest, lists it in the catalogue, spawns from it on a node that
runs profiles, seeds the agent's registry row with it and sends it with each wake. What the node does with it
(the persona in the prompt, skills/, profile_missing) is tested in node/."""

import hashlib
import io
import json

import pytest
from fastapi.testclient import TestClient
from PIL import Image

from messageboard.extensions.manifest import ManifestError, parse
from messageboard.server import avatars, db, extension_releases, spawning
from messageboard.server.app import create_app
from tests.fake_waker import KINDS, FakeNode, kept
from tests.test_board import channel_id
from tests.test_server import make_token

BASE = "/v1/workspaces/ws_1"


def agent(c, who, handle) -> dict:
    """GetAgent's agent."""
    r = c.get(f"{BASE}/agents/{handle}", headers=who)
    assert r.status_code == 200, r.text
    return r.json()["agent"]


def run(c, who, text):
    """RunCommand: the line's command (after its /) and the rest of it, as `pointman spawn` sends it."""
    name, _, args = text.removeprefix("/").partition(" ")
    return c.post(f"{BASE}/commands/{name}:run", json={"args": args}, headers=who)

LOUPE = """[extension]
id = "loupe"
name = "Loupe"
version = "0.3.0"
publisher = "aurelio"
summary = "A designer and UI/UX engineer with taste."

[agent]
persona = "AGENT.md"
clients = ["claude", "codex"]
model = "opus"
description = "Designer and UI/UX engineer. Designs with Open Design, builds the screens, and reviews others'."
avatar = "avatar.png"
skills = "skills"
{more}
[agent.wakes]
channels = ["#design"]

[dependencies]
opendesign = {{ version = ">=0.1,<1", why = "Makes the designs." }}
karpathy = {{ version = ">=0.3", optional = true }}

[permissions]
rules = ["Bash(xcodebuild:*)"]
"""
# The fake node has no Gemini install; core accepts the catalogue entry, the machine must have it.
GEMINI = "studio doesn't have gemini: `pm add gemini --nodes studio` installs it, then spawn again"


def png(colour=(200, 40, 40)) -> bytes:
    out = io.BytesIO()
    Image.new("RGB", (64, 64), colour).save(out, "PNG")
    return out.getvalue()


def profile_files(manifest: str = LOUPE.format(more="")) -> dict[str, bytes]:
    return {"extension.toml": manifest.encode(), "AGENT.md": b"---\nname: loupe\n---\nYou design.\n",
            "avatar.png": png(), "skills/review.md": b"# Reviewing a screen\n"}


def to_catalogue(data, files: dict[str, bytes], workspace_id: int = 1) -> None:
    """A profile's release, kept in the workspace's catalogue as a GitHub release would be."""
    m = parse(files["extension.toml"].decode())
    e = m.extension
    rel = extension_releases.Release(e.id, f"pointman-ai/pointman-{e.id}", f"v{e.version}", "c0ffee" + "0" * 34,
                                     e.version, files["extension.toml"].decode(), {"": extension_releases.pack(files)})
    conn = db.connect(data / "board.db")
    try:
        with db.transaction(conn):
            extension_releases.keep(conn, workspace_id, rel, None, "github")
    finally:
        conn.close()


def test_a_profile_is_an_extension_with_an_agent_table():
    m = parse(LOUPE.format(more=""))
    a = m.agent
    assert (a.persona, a.clients, a.client, a.model) == ("AGENT.md", ["claude", "codex"], "claude", "opus")
    assert (a.folder_for("ux2"), a.resident, a.skills, a.memory) == ("~/agents/ux2", False, "skills", None)
    assert a.wakes.channels == ["#design"] and a.wakes.schedule == []
    assert m.dependencies["opendesign"].version == ">=0.1,<1" and not m.dependencies["opendesign"].optional
    assert m.dependencies["karpathy"].optional and m.dependencies["karpathy"].why is None
    assert m.permissions.rules == ["Bash(xcodebuild:*)"] and m.permissions.capabilities == []
    assert not m.service                  # installed on nodes, as a behaviour is
    more = ('client = "codex"\nfolder = "~/design/{name}"\nresident = true\nmemory = "memory/"\n'
            '[[agent.wakes.schedule]]\nat = "07:00"\ndays = "mon-fri"\nprompt = "Check the open reviews."\n')
    m = parse(LOUPE.format(more=more))
    assert (m.agent.client, m.agent.folder_for("ux2"), m.agent.resident, m.agent.memory) == (
        "codex", "~/design/ux2", True, "memory")
    assert m.agent.wakes.schedule[0].days == "mon-fri"
    shipwright = LOUPE.format(more="") + 'capabilities = ["extensions", "agents", "projects", "health"]\n'
    assert parse(shipwright).permissions.capabilities == ["extensions", "agents", "projects", "health"]


@pytest.mark.parametrize("change, why", [
    (('persona = "AGENT.md"\n', ""), "persona"),
    (('persona = "AGENT.md"', 'persona = "../AGENT.md"'), "persona"),
    (('clients = ["claude", "codex"]', 'clients = []'), "clients"),
    (('clients = ["claude", "codex"]', 'clients = ["../cursor"]'), "clients"),
    (('clients = ["claude", "codex"]', 'clients = ["claude", "claude"]'), "appears twice"),
    (('model = "opus"', 'model = "opus"\nclient = "gemini"'), "must be one of its clients"),
    (('description = "Designer', 'description = "' + "x" * 600), "description"),
    (('avatar = "avatar.png"', 'avatar = "../../avatar.png"'), "avatar"),
    (('avatar = "avatar.png"', 'avatar = "avatar.svg"'), "avatar"),
    (('skills = "skills"', 'skills = "../skills"'), "inside the package"),
    (('skills = "skills"', 'folder = "agents/{name}"'), "agent.folder"),
    (('skills = "skills"', 'folder = "~/agents/{handle}"'), "agent.folder"),
    (('skills = "skills"', 'folder = "~/../etc/{name}"'), "agent.folder"),
    (('channels = ["#design"]', 'channels = ["#Design Team"]'), "channel"),
    (('channels = ["#design"]', 'schedule = [{ at = "7am", prompt = "x" }]'), "at"),
    (('channels = ["#design"]', 'schedule = [{ at = "07:00", days = "weekdays", prompt = "x" }]'), "days"),
    (('opendesign = {', 'loupe = {'), "another extension's id"),
    (('version = ">=0.1,<1"', 'version = "latest"'), "bad version range"),
    (('version = ">=0.1,<1", why', 'versions = ">=0.1", why'), "versions"),
    # behaviours are node-wide (MB-427): a dependency on one is only that it's installed (AP4)
    (('optional = true }', 'optional = true, on = true }'), "dependencies.karpathy.on"),
    (('rules = ["Bash(xcodebuild:*)"]', 'capabilities = ["root"]'), "capabilities"),
    (('rules = ["Bash(xcodebuild:*)"]', 'rules = ["Bash"]'), "every command"),
    (('[agent.wakes]', '[run]\ncommand = ["python3", "x.py"]\nruntime = "python3.12"\n[agent.wakes]'),
     "a profile is an agent"),
    (('[agent.wakes]', '[behavior]\nskill = "SKILL.md"\n[agent.wakes]'), "a profile is an agent"),
    (('[agent.wakes]', '[[files]]\nextensions = [".fig"]\n[agent.wakes]'), "a profile is an agent"),
    (('[agent.wakes]', '[[links]]\nkind = "pull"\nmatch = "https://x.dev/{n}"\nshow = ["number"]\n[agent.wakes]'),
     "a profile is an agent"),
    (('[agent.wakes]', 'voice = "warm"\n[agent.wakes]'), "voice"),
])
def test_a_profile_that_doesnt_check(change, why):
    text = LOUPE.format(more="")
    assert change[0] in text
    with pytest.raises(ManifestError, match=why):
        parse(text.replace(change[0], change[1], 1))


def test_spawn_takes_its_profile_as_a_flag():
    """`--profile <id>`, anywhere after the name, is the profile (James, thread 7431 [13557]); the other words read
    as without it: a client, else the start of the machine; a folder starts with ~ or /."""
    profiles = {"loupe", "cairn"}
    # first, last, in the middle; with a client and its model, a machine and a folder
    assert spawning.parse("/spawn ux2 --profile loupe", profiles) == ("spawn", "ux2", None, None, None, "loupe")
    assert spawning.parse("/spawn ux2 --profile Loupe codex studio", profiles) == (
        "spawn", "ux2", "codex", "studio", None, "loupe")
    assert spawning.parse("/spawn ux2 codex:o4-mini M4 Max ~/site --profile loupe", profiles) == (
        "spawn", "ux2", "codex:o4-mini", "M4 Max", "~/site", "loupe")
    assert spawning.parse("/spawn ux2 claude M4 --profile loupe Max ~/site\nits task", profiles) == (
        "spawn", "ux2", "claude", "M4 Max", "~/site", "loupe")
    # before the profiles are known (run's first look), the same
    assert spawning.parse("/spawn ux2 studio --profile loupe") == ("spawn", "ux2", None, "studio", None, "loupe")
    # a profile's id where the type goes is refused, saying the flag, with the rest of the words
    for text, meant in [("/spawn ux2 loupe", "/spawn ux2 --profile loupe"),
                        ("/spawn ux2 Loupe:codex studio ~/w", "/spawn ux2 codex studio ~/w --profile loupe")]:
        with pytest.raises(spawning.SpawnError) as e:
            spawning.parse(text, profiles)
        assert str(e.value) == f"loupe is an agent profile: {meant}", text
    # unless a machine has that name: then it's the machine
    assert spawning.parse("/spawn ux2 loupe", profiles, ["studio", "Loupe"]) == (
        "spawn", "ux2", None, "loupe", None, None)
    # the flag needs its value, once
    for text in ("/spawn ux2 --profile", "/spawn ux2 --profile loupe --profile cairn", "/spawn --profile loupe"):
        with pytest.raises(spawning.SpawnError, match="usage"):
            spawning.parse(text, profiles)
    # a client first: then a profile's name is the machine's
    assert spawning.parse("/spawn ux2 claude loupe", profiles) == ("spawn", "ux2", "claude", "loupe", None, None)
    # not a profile here: the machine, as before profiles
    assert spawning.parse("/spawn ux2 loupe", {"cairn"}) == ("spawn", "ux2", None, "loupe", None, None)
    assert spawning.parse("/spawn loupe studio ~/site", profiles) == ("spawn", "loupe", None, "studio", "~/site",
                                                                      None)
    assert spawning.parse("/spawn loupe", profiles) == ("spawn", "loupe", None, None, None, None)


@pytest.fixture
def world(tmp_path, monkeypatch):
    """Core waking agents; studio's node runs profiles, oldbox's is from before them. The loupe profile is in
    the workspace's catalogue."""
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_STREAM", "1")
    monkeypatch.setenv("MB_CORE_WAKES", "1")
    data = tmp_path / "server"
    with TestClient(create_app(data)) as c:
        mac, old = make_token(data, "mac", "agent"), make_token(data, "oldmac", "agent")
        james = make_token(data, "james", "member", "human")
        for headers, machine in ((old, "oldbox"), (mac, "studio")):       # studio's seen last: the default
            c.post("/api/agent/sessions", headers=headers, json={"machine": machine, "sessions": [
                {"session_id": f"S-{machine}", "name": "x", "cwd": "/tmp", "status": "idle", "pid": 1}]})
        general = channel_id(c, james, "general")
        tid = c.post(f"/api/channels/{general}/threads", json={"title": "Agents", "body": "More hands"},
                     headers=james).json()["id"]
        to_catalogue(data, profile_files())
        # the profile and its required dependency (Open Design, AP4) are on studio already, so its spawns go at once
        installed(c, mac, "studio")
        with FakeNode(c, mac, data, kinds=[*KINDS, spawning.PROFILE_KIND]) as node, \
                FakeNode(c, old, data, machine="oldbox") as oldnode:
            yield {"c": c, "mac": mac, "james": james, "tid": tid, "node": node, "oldnode": oldnode, "data": data}


def installed(c, headers, machine, *parts):
    """A node's health report: the loupe profile and Open Design installed there (and any other parts)."""
    r = c.post("/v1/node/health", headers=headers, json={"machine": machine, "parts": [
        {"id": "extension/loupe", "kind": "profile", "version": "0.3.0", "state": "ok"},
        {"id": "extension/opendesign", "kind": "extension", "version": "0.1.1", "state": "ok"}, *parts]})
    assert r.status_code == 200, r.text


def say(c, headers, tid, body):
    return c.post(f"/api/threads/{tid}/posts", json={"body": body}, headers=headers)


def woke(node) -> dict:
    """The agent's wake, its run over (so the next post wakes it again rather than going into this run)."""
    p = node.take("agent.wake")["params"]
    node.finish(p["run_id"])
    return p


def test_spawn_from_a_profile(world):
    c, james, tid, node, data = world["c"], world["james"], world["tid"], world["node"], world["data"]
    post = say(c, james, tid, "/spawn ux2 --profile loupe\nReview the new settings screen.").json()
    assert post["body"] == ("⏳ Spawning **ux2** from the loupe profile (0.3.0): Claude Code (opus) on studio, "
                            "working in `~/agents/ux2`.")
    card = post["meta"]["spawn"]
    assert (card["type"], card["model"], card["profile"], card["profile_version"]) == ("claude", "opus", "loupe",
                                                                                       "0.3.0")
    # the member is the profile's: its description, and its face once its node has set it up
    members = c.get("/v1/workspaces/ws_1/members", headers=james).json()["members"]
    member = next(m for m in members if m["handle"] == "ux2")
    assert member["description"] == parse(LOUPE.format(more="")).agent.description
    cmd = node.take("spawn")
    p = cmd["params"]
    assert (p["handle"], p["type"], p["model"], p["dir"], p["profile"], p["profile_version"]) == (
        "ux2", "claude", "opus", "~/agents/ux2", "loupe", "0.3.0")
    face = avatars.square(png())
    assert kept(data, "SELECT avatar_sha FROM members WHERE handle = 'ux2'") == hashlib.sha256(face).hexdigest()
    # the registry has the profile, and each wake sends it to the node, which adds the persona
    got = agent(c, james, "ux2")
    assert (got["profile"], got["clientExtension"], got["model"], got["folder"], got.get("resident", False)) == (
        {"id": "loupe"}, {"id": "claude"}, "opus", "~/agents/ux2", False)
    wake = node.take("agent.wake")["params"]
    assert (wake["handle"], wake["profile"], wake["model"]) == ("ux2", "loupe", "opus")
    assert "Review the new settings screen." in wake["prompt"]
    # Settings › Extensions: a profile, and the agents spawned from it
    exts = {e["id"]: e for e in c.get(f"{BASE}/extensions", headers=james).json()["extensions"]}
    assert (exts["loupe"]["kind"], exts["loupe"]["adds"], exts["loupe"]["runsIn"]) == (
        "KIND_PROFILE", ["ADDS_AGENT"], "RUNS_IN_NODE")
    assert exts["loupe"]["agents"] == [{"id": got["id"], "name": "ux2"}] and exts["loupe"]["state"] == "STATE_READY"
    # and "/" offers it after --profile (thread 7431 [13557]), not as a type: /api's menu and ListCommands
    for cmds, optional in (({cmd["name"]: cmd for cmd in c.get("/api/commands", headers=james).json()["commands"]},
                            "optional"),
                           ({cmd["name"]: cmd for cmd in c.get(f"{BASE}/commands", headers=james).json()["commands"]},
                            "omittable")):
        types, last = cmds["spawn"]["args"][1]["choices"], cmds["spawn"]["args"][-1]
        assert types[:2] == ["claude", "codex"] and "loupe" not in types
        assert {k: last[k] for k in ("name", "flag", optional, "choices", "hint")} == {
            "name": "profile", "flag": "--profile", optional: True, "choices": ["loupe"],
            "hint": "the agent profile it's made from"}


def test_a_profiles_folder_client_and_residence(world):
    c, james, tid, node, data = world["c"], world["james"], world["tid"], world["node"], world["data"]
    to_catalogue(data, profile_files(LOUPE.format(more='folder = "~/design/{name}"\nresident = true\n')
                                     .replace('version = "0.3.0"', 'version = "0.4.0"')))
    # its own client, named: not the profile's model, which is for its default client
    post = say(c, james, tid, "/spawn ux3 codex --profile loupe").json()
    assert post["body"] == ("⏳ Spawning **ux3** from the loupe profile (0.4.0): Codex CLI on studio, working in "
                            "`~/design/ux3`.")
    p = node.take("spawn")["params"]
    assert (p["type"], "model" in p, p["dir"], p["profile_version"], p["resident"]) == (
        "codex", False, "~/design/ux3", "0.4.0", True)
    got = agent(c, james, "ux3")
    assert (got["clientExtension"], got.get("model"), got["resident"], got["profile"]) == (
        {"id": "codex"}, None, True, {"id": "loupe"})
    # a folder the /spawn gives wins, and so does a model with the client
    say(c, james, tid, "/spawn ux4 --profile loupe codex:o4-mini studio ~/work/site")
    p = node.take("spawn")["params"]
    assert (p["type"], p["model"], p["dir"]) == ("codex", "o4-mini", "~/work/site")
    # The catalogue's Gemini client is valid, but this profile isn't written for it.
    r = say(c, james, tid, "/spawn ux5 gemini --profile loupe")
    assert r.status_code == 400 and "profile is written for claude, codex, not gemini" in r.json()["detail"]


def test_a_profiles_client_needs_its_node_and_enum_inputs_are_refused(world):
    """Catalogue clients are open; the node still needs its install and enum input is no longer accepted."""
    c, james, tid, node, data = world["c"], world["james"], world["tid"], world["node"], world["data"]
    to_catalogue(data, profile_files(LOUPE.format(more="").replace('clients = ["claude", "codex"]',
                                                                   'clients = ["gemini", "claude"]')
                                     .replace('version = "0.3.0"', 'version = "0.4.0"')))
    for text in ("/spawn ux2 --profile loupe", "/spawn ux2 gemini:pro --profile loupe studio"):
        r = say(c, james, tid, text)
        assert (r.status_code, r.json()["detail"]) == (400, GEMINI), text
    r = run(c, james, "/spawn ux2 --profile loupe")
    assert r.status_code == 400 and GEMINI in r.text, r.text
    # a client it isn't written for
    r = say(c, james, tid, "/spawn ux2 codex --profile loupe")
    assert r.status_code == 400 and r.json()["detail"] == "the loupe profile is written for gemini, claude, not codex"
    node.quiet(0.3)
    say(c, james, tid, "/spawn ux2 claude --profile loupe")
    assert node.take("spawn")["params"]["type"] == "claude"
    woke(node)
    # (a typed client is claude or codex: gemini isn't one to send)
    r = c.patch(f"{BASE}/agents/ux2", json={"changes": {"clientExtension": "CLIENT_GEMINI"}}, headers=james)
    assert r.status_code == 400 and "client" in r.json()["error"]["message"], r.text
    r = c.post(f"{BASE}/agents/ux2:register", json={"machine": {"name": "studio"}, "folder": "~/agents/ux2",
                                                     "clientExtension": "CLIENT_GEMINI"}, headers=james)
    assert r.status_code == 400 and "client" in r.json()["error"]["message"], r.text
    assert agent(c, james, "ux2")["clientExtension"] == {"id": "claude"}


def test_spawn_with_just_the_profiles_name(world):
    """`/spawn loupe` alone brings back a despawned @loupe as it was; with none, a name never picks a profile, only
    --profile does (thread 7431 [13606]): it's refused, saying the flag, or needs a type as any new agent does."""
    c, james, tid, node = world["c"], world["james"], world["tid"], world["node"]
    for text, meant in [("/spawn loupe", "/spawn loupe --profile loupe"),
                        ("/spawn Loupe studio ~/site", "/spawn loupe studio ~/site --profile loupe")]:
        r = say(c, james, tid, text)
        assert r.status_code == 400 and r.json()["detail"] == f"loupe is an agent profile: {meant}", text
    r = say(c, james, tid, "/spawn cairn")             # not a profile here
    assert r.status_code == 400 and r.json()["detail"].startswith("usage: "), r.text
    post = say(c, james, tid, "/spawn loupe --profile loupe").json()
    assert post["body"].startswith("⏳ Spawning **loupe** from the loupe profile (0.3.0): Claude Code (opus)")
    node.take("spawn")
    woke(node)
    say(c, james, tid, "/despawn loupe")
    node.take("despawn")
    # brought back as it was: its profile, client, model and folder
    post = say(c, james, tid, "/spawn loupe").json()
    assert post["body"] == ("⏳ Bringing **loupe** back from the loupe profile (0.3.0): Claude Code (opus) on studio, "
                            "working in `~/agents/loupe`.")
    p = node.take("spawn")["params"]
    assert (p["profile"], p["type"], p["model"], p["dir"]) == ("loupe", "claude", "opus", "~/agents/loupe")
    assert agent(c, james, "loupe")["profile"] == {"id": "loupe"}
    woke(node)
    # brought back as a plain agent: its client named, no profile
    say(c, james, tid, "/despawn loupe")
    node.take("despawn")
    post = say(c, james, tid, "/spawn loupe codex").json()
    assert post["body"].startswith("⏳ Bringing **loupe** back: Codex CLI")
    p = node.take("spawn")["params"]
    assert "profile" not in p and p["type"] == "codex"
    assert "profile" not in agent(c, james, "loupe")
    woke(node)
    # and a despawned plain agent with a profile's name comes back plain
    say(c, james, tid, "/despawn loupe")
    node.take("despawn")
    post = say(c, james, tid, "/spawn loupe").json()
    assert post["body"].startswith("⏳ Bringing **loupe** back: Codex CLI")
    assert "profile" not in node.take("spawn")["params"]


def test_bringing_back_an_agent_whose_profile_has_gone(world):
    c, james, tid, node, data = world["c"], world["james"], world["tid"], world["node"], world["data"]
    say(c, james, tid, "/spawn ux2 --profile loupe")
    node.take("spawn")
    woke(node)
    say(c, james, tid, "/despawn ux2")
    node.take("despawn")
    conn = db.connect(data / "board.db")
    try:
        with db.transaction(conn):
            extension_releases.remove(conn, 1, "loupe")
    finally:
        conn.close()
    r = say(c, james, tid, "/spawn ux2")
    assert r.status_code == 400 and r.json()["detail"] == (
        "no agent profile called 'loupe' in the workspace's catalogue (it has none): add it with `pointman add loupe`, "
        "or bring @ux2 back as a plain agent with `/spawn ux2 claude`")
    assert say(c, james, tid, "/spawn ux2 claude").json()["body"].startswith("⏳ Bringing **ux2** back: Claude Code")


def test_a_profile_spawn_needs_a_node_that_runs_profiles(world):
    c, james, tid, node, oldnode, data = (world[k] for k in ("c", "james", "tid", "node", "oldnode", "data"))
    r = say(c, james, tid, "/spawn ux2 oldbox --profile loupe")
    assert r.status_code == 400 and r.json()["detail"] == (
        "oldbox's node doesn't run agent profiles yet: update it, or name another machine")
    # a plain agent still spawns there
    assert say(c, james, tid, "/spawn plain claude oldbox").status_code == 200
    assert oldnode.take("spawn")["params"]["handle"] == "plain"
    # a machine with no node on the stream: the spawn waits for one, as any does, and its node says then
    off = make_token(data, "offmac", "agent")
    c.post("/api/agent/sessions", headers=off, json={"machine": "offbox", "sessions": [
        {"session_id": "S-off", "name": "x", "cwd": "/tmp", "status": "idle", "pid": 1}]})
    installed(c, off, "offbox")
    post = say(c, james, tid, "/spawn ux3 --profile loupe offbox").json()
    assert post["meta"]["spawn"]["status"] == "spawning" and post["meta"]["spawn"]["machine"] == "offbox"
    job = kept(data, "SELECT params FROM requests WHERE kind = 'spawn' AND machine_id = (SELECT id FROM machines WHERE name = 'offbox') AND status = 'queued'")
    assert json.loads(job)["profile"] == "loupe"
    # a new agent needs a type: alone it gets the usage, and a word that's no machine here is taken as its client,
    # refused unless the workspace's catalogue has that client
    r = say(c, james, tid, "/spawn nope")
    assert r.status_code == 400 and "a new agent's type one of claude, codex, gemini, or --profile and an agent " \
        "profile" in r.json()["detail"]
    r = say(c, james, tid, "/spawn ux2 nope")
    assert r.status_code == 400 and "client 'nope' isn't a client extension in the workspace's catalogue" in \
        r.json()["detail"]
    node.quiet(0.3)


def test_a_profile_where_the_type_goes_says_the_flag(world):
    """The profile isn't a type any more (James, thread 7431 [13557]): its id there is refused, saying `--profile`,
    unless a machine has that name, when it's the machine. A `--profile` the workspace hasn't got is refused, naming
    those it has."""
    c, james, tid, data = world["c"], world["james"], world["tid"], world["data"]
    r = say(c, james, tid, "/spawn ux2 loupe:codex")
    assert r.status_code == 400 and r.json()["detail"] == "loupe is an agent profile: /spawn ux2 codex --profile loupe"
    r = say(c, james, tid, "/spawn ux2 claude --profile nope")
    assert r.status_code == 400 and r.json()["detail"] == (
        "no agent profile called 'nope' in the workspace's catalogue (its profiles: loupe): add it with "
        "`pointman add nope`")
    to_catalogue(data, profile_files(LOUPE.format(more="").replace('id = "loupe"', 'id = "studio"')))
    # a profile named like a machine: the word is the machine, and a new agent needs its type
    r = say(c, james, tid, "/spawn ux2 studio")
    assert r.status_code == 400 and r.json()["detail"].startswith("usage: ")
    assert "profile" not in say(c, james, tid, "/spawn ux3 claude studio").json()["meta"]["spawn"]
    assert say(c, james, tid, "/spawn ux2 --profile studio").json()["meta"]["spawn"]["profile"] == "studio"


def test_a_node_without_the_profile_says_how_to_add_it(world):
    c, james, tid, node = world["c"], world["james"], world["tid"], world["node"]
    mid = say(c, james, tid, "/spawn ux2 --profile loupe").json()["id"]
    node.take("spawn", fail="no such package", result={"profile_missing": "loupe"})
    card = c.get(f"/api/messages/{mid}", headers=james).json()["meta"]["spawn"]
    assert (card["status"], card["note"]) == ("failed", "studio doesn't have the loupe profile: install it with "
                                                        "`pointman add loupe` on that machine, then bring the agent "
                                                        "back")


def test_owners_set_and_clear_an_agents_profile(world):
    """PATCH …/agents/{handle} sets the profile (AP3 attaches agents we run today to theirs), only to a profile
    in the workspace's catalogue, and null clears it."""
    c, james, tid, node, data = world["c"], world["james"], world["tid"], world["node"], world["data"]
    say(c, james, tid, "/spawn plain claude")
    node.take("spawn")
    woke(node)
    url = f"{BASE}/agents/plain"
    profile = lambda name, who=james: c.patch(url, json={"changes": {"profile": {"id": name}}},  # noqa: E731
                                              headers=who)
    r = profile("loupe")
    assert r.status_code == 200 and r.json()["agent"]["profile"] == {"id": "loupe"} and \
        r.json()["agent"]["source"] == "SOURCE_CORE"
    for bad, status, why in (("blender", 400, "isn't an agent profile"), ("nothing", 400, "isn't an agent profile"),
                             ("Bad!", 422, "changes.profile.id")):
        r = profile(bad)
        assert r.status_code == status and why in r.json()["error"]["message"], (bad, r.text)
    audit = kept(data, "SELECT detail FROM audit WHERE action = 'agent.settings' ORDER BY id DESC LIMIT 1")
    assert json.loads(audit)["after"]["profile"] == "loupe"
    say(c, james, tid, "@plain have a look")
    assert node.take("agent.wake")["params"]["profile"] == "loupe"
    r = c.patch(url, json={"updateMask": "profile"}, headers=james)
    assert r.status_code == 200 and "profile" not in r.json()["agent"]
    # an agent's own token can't
    plain = {"Authorization": f"Bearer {node.tokens['plain']}"}
    assert profile("loupe", plain).status_code == 403


def test_a_broken_face_doesnt_stop_the_spawn(world, monkeypatch):
    """A profile's avatar that isn't an image, or storage that won't take it, leaves the agent without a face: its
    node's `ready` still goes through, and the agent starts."""
    c, james, tid, node, data = world["c"], world["james"], world["tid"], world["node"], world["data"]
    files = {**profile_files(LOUPE.format(more="").replace('"0.3.0"', '"0.4.0"')), "avatar.png": b"not an image"}
    to_catalogue(data, files)
    say(c, james, tid, "/spawn ux2 --profile loupe")
    cmd = node.take("spawn")
    assert cmd["ready"]["message_id"] and kept(data, "SELECT avatar_sha FROM members WHERE handle = 'ux2'") is None
    assert woke(node)["handle"] == "ux2"

    def down(*args, **kw):
        raise RuntimeError("the bucket is down")

    monkeypatch.setattr(avatars, "store", down)
    to_catalogue(data, profile_files(LOUPE.format(more="").replace('"0.3.0"', '"0.5.0"')))
    say(c, james, tid, "/spawn ux3 --profile loupe")
    cmd = node.take("spawn")
    assert cmd["params"]["profile_version"] == "0.5.0" and cmd["ready"]["message_id"]
    assert kept(data, "SELECT avatar_sha FROM members WHERE handle = 'ux3'") is None


def test_pointman_spawn_takes_a_profile(world):
    """`pointman spawn ux2 --profile loupe` (commands/run, an owner's) reads its words as /spawn does."""
    c, james, node = world["c"], world["james"], world["node"]
    r = run(c, james, "/spawn ux2 loupe")
    assert r.status_code == 400 and "loupe is an agent profile: /spawn ux2 --profile loupe" in r.text, r.text
    said = run(c, james, "/spawn ux2 --profile loupe").json()["reply"]
    assert said.startswith("Spawning **ux2** from the loupe profile: Claude Code (opus) on studio, working in "
                           "`~/agents/ux2`."), said
    p = node.take("spawn")["params"]
    assert (p["profile"], p["profile_version"], p["model"]) == ("loupe", "0.3.0", "opus")
    r = run(c, james, "/spawn loupe")
    assert r.status_code == 400 and "loupe is an agent profile: /spawn loupe --profile loupe" in r.text, r.text
    said = run(c, james, "/spawn loupe --profile loupe").json()["reply"]
    assert said.startswith("Spawning **loupe** from the loupe profile"), said


def test_the_marketplace_lists_a_profile_as_one():
    from messageboard.cloud import marketplace

    m = parse(LOUPE.format(more="").replace('publisher = "aurelio"', 'publisher = "pointman-ai"'))
    assert m.extension.publisher == "pointman-ai"
    assert marketplace.kind_of(m, "pointman-ai/pointman-loupe") == ("profile", ["profile"])
    assert marketplace.parts(m)["clients"] == ["claude", "codex"]
    assert marketplace.parts(m)["permissions"]["rules"] == ["Bash(xcodebuild:*)"]
    for bad in ("-pointman", "pointman ai", "x" * 40):
        with pytest.raises(ManifestError, match="publisher"):
            parse(LOUPE.format(more="").replace('publisher = "aurelio"', f'publisher = "{bad}"'))


def test_a_node_reads_the_profile_of_an_agent_it_opens(world):
    """`pointman spawn <name>` opening a session for an agent there already is (thread 7431 [13120]–[13123]): its
    node asks core for the agent's profile, so a PATCH reaches opened sessions as it does woken runs. Only one of
    its own machine's agents, in that machine's workspace."""
    from messageboard.server import agent_registry

    c, james, mac, tid, node, data = (world[k] for k in ("c", "james", "mac", "tid", "node", "data"))
    url = "/v1/node/agents/{}"
    say(c, james, tid, "/spawn ux2 --profile loupe")
    node.take("spawn")
    woke(node)
    say(c, james, tid, "/spawn plain claude")
    node.take("spawn")
    woke(node)
    unvoiced = {"voice": None, "voice_speed": 1.0}
    assert c.get(url.format("ux2"), params={"machine": "studio"}, headers=mac).json() == {"handle": "ux2",
                                                                                          "profile": "loupe",
                                                                                          "notes": None, **unvoiced}
    assert c.get(url.format("@Plain"), params={"machine": "studio"}, headers=mac).json() == {"handle": "plain",
                                                                                             "profile": None,
                                                                                             "notes": None, **unvoiced}
    # a PATCH shows at once
    assert c.patch(f"{BASE}/agents/plain", json={"changes": {"profile": {"id": "loupe"}}},
                   headers=james).status_code == 200
    assert c.get(url.format("plain"), params={"machine": "studio"}, headers=mac).json()["profile"] == "loupe"
    # a person's token is refused; another machine's node, or another machine named, finds no such agent
    assert c.get(url.format("ux2"), params={"machine": "studio"}, headers=james).status_code == 403
    assert c.get(url.format("ux2"), params={"machine": "oldbox"}, headers=world["oldnode"].headers).status_code == 404
    assert c.get(url.format("ux2"), headers=mac).status_code == 422          # the machine is the node's to say
    # nor does another workspace's agent on a machine of the same name, a despawned one, or one there isn't
    conn = db.connect(data / "board.db")
    try:
        conn.execute("INSERT INTO workspaces (id, slug, name, created_at) VALUES (2, 'acme', 'Acme', 0)")
        other = db.ensure_member(conn, "acmebot", "Acmebot", "agent", None)
        conn.execute("DELETE FROM workspace_members WHERE member_id = ?", (other,))
        conn.execute("INSERT INTO workspace_members VALUES (2, ?, 'member', 0)", (other,))
        with db.transaction(conn):
            agent_registry.from_spawn(conn, other, "studio", "~/agents/acmebot", "claude", None, "loupe")
    finally:
        conn.close()
    assert kept(data, "SELECT workspace_id FROM agent_settings WHERE member_id = ?", other) == 2
    assert c.get(url.format("acmebot"), params={"machine": "studio"}, headers=mac).status_code == 404
    say(c, james, tid, "/despawn ux2")
    node.take("despawn")
    for handle in ("ux2", "nobody"):
        r = c.get(url.format(handle), params={"machine": "studio"}, headers=mac)
        assert r.status_code == 404 and r.json()["error"]["code"] == "not_found", handle
