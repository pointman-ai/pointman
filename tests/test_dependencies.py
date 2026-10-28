"""Extension dependencies and the profile setup card (AP4, MB-402; patchbay's interface, thread 7431 [13370]):
core checks an extension's [dependencies] against a machine's node health, the catalogue and the marketplace; a spawn
from a profile whose required ones aren't in place waits behind one setup card, whose calls core runs once an owner
allows it, and goes when the machine's health says they're `ok`; an agent's optional ones still missing reach its
wake; and `pointman add` adds and installs an extension's required ones with it. What the node does with them (the
prompt's line, the CLI's print) is tested in node/."""

import json
from types import SimpleNamespace

import httpx
import pytest
from fastapi.testclient import TestClient

from messageboard.extensions.manifest import parse
from messageboard.server import approvals, db, dependencies, extension_releases, names, spawning
from messageboard.server.app import create_app
from tests.conftest import put_in_catalogue
from tests.fake_waker import KINDS, FakeNode, kept
from tests.test_agent_profiles import LOUPE, profile_files, say, to_catalogue, woke
from tests.test_approvals import audit
from tests.test_board import channel_id
from tests.test_device_network import pin
from tests.test_server import make_token
from tests.test_terminals import device, device_key, sign

V1 = "/v1/workspaces/ws_1"
NEEDY = """[extension]
id = "needy"
name = "Needy"
version = "0.1.0"
publisher = "pointman-ai"
summary = "Needs things."

[behavior]

[dependencies]
{deps}
"""


def needy(deps: str):
    return parse(NEEDY.format(deps=deps))


class Index:
    """The marketplace's index as core asks it: a search by words (`?q=`) and a repo's card."""

    def __init__(self):
        self.cards: list[dict] = []
        self.down = False

    def list(self, repo: str, tier: str, kind: str = "process", name: str | None = None) -> None:
        owner, rest = repo.split("/")
        self.cards.append({"id": rest.removeprefix("pointman-"), "publisher": owner, "repo": repo, "tier": tier,
                           "kind": kind, "name": name or rest.removeprefix("pointman-").title()})

    def __call__(self, request: httpx.Request) -> httpx.Response:
        if self.down:
            raise httpx.ConnectError("down", request=request)
        path = request.url.path
        if path == "/v1/marketplace/extensions":
            q = request.url.params.get("q", "")
            return httpx.Response(200, json={"items": [c for c in self.cards if q in c["id"]], "next": None})
        card = next((c for c in self.cards if path == f"/v1/marketplace/repos/{c['repo']}".lower()), None)
        return httpx.Response(200, json=card) if card else httpx.Response(404, json={})


@pytest.fixture
def index(monkeypatch):
    got = Index()
    monkeypatch.setattr(extension_releases, "index_http",
                        lambda: httpx.Client(transport=httpx.MockTransport(got), timeout=5))
    monkeypatch.setenv("MB_MARKETPLACE_URL", "https://index.test")
    extension_releases._listings.clear()
    return got


def released(monkeypatch, *packages: dict) -> list[tuple]:
    """GitHub, as core fetches a release from it: each package's files as its repo's newest release. What was
    fetched, (repo, tag)."""
    fetched = []
    by_id = {parse(f["extension.toml"]).extension.id: f for f in packages}

    def fetch(installation, repo, tag=None):
        files = by_id[repo.split("/pointman-")[1]]
        m = parse(files["extension.toml"])
        fetched.append((repo, tag))
        raw = {k: v.encode() if isinstance(v, str) else v for k, v in files.items()}
        return extension_releases.Release(m.extension.id, repo, f"v{m.extension.version}", "1" * 40,
                                          m.extension.version, files["extension.toml"],
                                          {"": extension_releases.pack(raw)})

    monkeypatch.setattr(extension_releases, "fetch", fetch)
    return fetched


def tool(ext: str, version: str = "0.2.0", platforms='["macos-arm64", "linux-x86_64"]', more: str = "") -> dict:
    """A process extension's package, as its repo releases it."""
    return {"extension.toml": f"""[extension]
id = "{ext}"
name = "{ext.title()}"
version = "{version}"
publisher = "someone"
summary = "Does {ext} things."
platforms = {platforms}

[run]
command = ["python3", "main.py"]
runtime = "python3.12"
{more}""", "main.py": "print('hi')\n"}


def health(c, headers, machine: str, *parts: dict, platform: str | None = "macos-arm64", profile: str | None = "loupe"):
    """A node's report: its own part (with the machine's platform), the loupe profile installed unless `profile` is
    None, then each part given."""
    node = {"id": "node", "kind": "node", "version": "0.1.0", "state": "ok",
            **({"platform": platform} if platform else {})}
    mine = [ext_part(profile, "0.3.0", kind="profile")] if profile else []
    r = c.post("/v1/node/health", headers=headers, json={"machine": machine, "parts": [node, *mine, *parts]})
    assert r.status_code == 200, r.text


def ext_part(ext: str, version: str = "0.1.1", state: str = "ok", kind: str = "extension") -> dict:
    return {"id": f"extension/{ext}", "kind": kind, "version": version, "state": state}


# ---------------------------------------------------------------- checking


@pytest.fixture
def core(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_STREAM", "1")
    with TestClient(create_app(tmp_path)) as c:
        mac, lin = make_token(tmp_path, "mac", "agent"), make_token(tmp_path, "lin", "agent")
        james = make_token(tmp_path, "james", "admin")            # the first person: the workspace's owner
        yield SimpleNamespace(c=c, mac=mac, lin=lin, james=james, data=tmp_path)


def check(core, m, machine, agent=None, index=True) -> dict[str, dict]:
    conn = db.connect(core.data / "board.db")
    try:
        return {n["id"]: n for n in dependencies.check(conn, 1, m, machine, agent, index=index)}
    finally:
        conn.close()


def test_a_node_dependency_installed_in_range_is_ok_else_missing_or_outdated(core):
    m = needy('opendesign = { version = ">=0.1,<1", why = "Makes the designs." }')
    # its node never reported: nothing's in place
    assert check(core, m, "studio")["opendesign"] == {
        "id": "opendesign", "kind": "node", "required": True, "why": "Makes the designs.", "version": ">=0.1,<1",
        "state": "missing", "tier": None, "action": "install", "name": "Open Design"}
    health(core.c, core.mac, "studio")
    assert check(core, m, "studio")["opendesign"]["state"] == "missing"
    health(core.c, core.mac, "studio", ext_part("opendesign", "0.1.1"))
    got = check(core, m, "studio")["opendesign"]
    assert (got["state"], got["action"]) == ("ok", None)
    # behind the range: an upgrade; turned off there (`pointman remove`): missing, as `pointman add` turns it on
    health(core.c, core.mac, "studio", ext_part("opendesign", "0.0.9"))
    assert [check(core, m, "studio")["opendesign"][k] for k in ("state", "action")] == ["outdated", "upgrade"]
    health(core.c, core.mac, "studio", ext_part("opendesign", "0.1.1", state="stopped"))
    assert check(core, m, "studio")["opendesign"]["state"] == "missing"
    # one that can't start is still installed: its health says so, not the check
    health(core.c, core.mac, "studio", ext_part("opendesign", "0.1.1", state="failing"))
    assert check(core, m, "studio")["opendesign"]["state"] == "ok"
    # a behaviour (kind behavior in health) and no range: any version
    m = needy("spacesheep = { optional = true }")
    health(core.c, core.mac, "studio", ext_part("spacesheep", "", kind="behavior"))
    got = check(core, m, "studio")["spacesheep"]
    assert (got["kind"], got["required"], got["state"]) == ("node", False, "ok")
    # no machine yet: nothing on one is in place
    assert check(core, m, None)["spacesheep"]["state"] == "missing"


def test_one_not_in_the_catalogue_has_the_marketplaces_tier_and_repo(core, index):
    index.list("acme/pointman-tickets", "verified", name="Tickets")
    index.list("pointman-ai/pointman-tickety", "official")           # another id: never taken for it
    m = needy('tickets = { why = "Files the bugs." }\nmissing = { optional = true }')
    got = check(core, m, "studio")
    assert got["tickets"] == {"id": "tickets", "kind": "node", "required": True, "why": "Files the bugs.",
                              "version": None, "state": "not_in_catalogue", "tier": "verified", "action": "add",
                              "name": "Tickets", "repo": "acme/pointman-tickets"}
    assert (got["missing"]["state"], got["missing"]["tier"], "repo" in got["missing"]) == ("not_in_catalogue", None,
                                                                                            False)
    # official before verified before community; two of the best tier can't say which
    index.list("pointman-ai/pointman-tickets", "official")
    index.list("spammer/pointman-tickets", "community")
    extension_releases._listings.clear()
    assert check(core, m, "studio")["tickets"]["repo"] == "pointman-ai/pointman-tickets"
    index.cards = [c for c in index.cards if c["publisher"] != "pointman-ai"] + [
        {**index.cards[0], "publisher": "other", "repo": "other/pointman-tickets"}]
    extension_releases._listings.clear()
    assert "repo" not in check(core, m, "studio")["tickets"]
    # the index down: no tier, still to add; a wake never asks it
    index.down = True
    extension_releases._listings.clear()
    assert check(core, m, "studio")["tickets"]["tier"] is None
    assert check(core, needy('tickets = {}'), "studio", index=False)["tickets"]["state"] == "not_in_catalogue"
    # in the catalogue, but no version there fits the range: a newer release to add
    got = check(core, needy('opendesign = { version = ">=2" }'), "studio", index=False)["opendesign"]
    assert (got["state"], got["action"]) == ("not_in_catalogue", "add")


def test_one_its_machine_cant_run_is_unsupported(core):
    m = needy("resolve = {}\nopendesign = {}")
    health(core.c, core.lin, "linbox", platform="linux-x86_64")
    got = check(core, m, "linbox")
    assert (got["resolve"]["state"], got["resolve"]["action"]) == ("unsupported", None)
    assert got["opendesign"]["state"] == "missing"                  # Open Design runs on Linux
    # with no platform in its health, the OS its node's heartbeat says
    health(core.c, core.lin, "linbox", platform=None)
    assert check(core, m, "linbox")["resolve"]["state"] == "missing"     # nothing says: its node decides
    core.c.post("/api/agent/heartbeat", headers=core.lin, json={"info": {"hostname": "linbox",
                                                                         "platform": "Linux-6.6.52"}})
    assert check(core, m, "linbox")["resolve"]["state"] == "unsupported"
    core.c.post("/api/agent/heartbeat", headers=core.lin, json={"info": {"hostname": "linbox",
                                                                         "platform": "macOS-26.5"}})
    assert check(core, m, "linbox")["resolve"]["state"] == "missing"


def test_a_core_service_unconnected_and_an_mcp_server_to_grant(core):
    m = needy('github = { optional = true }\nlinear = { why = "Projects." }')
    got = check(core, m, "studio", "scene")
    assert (got["github"]["kind"], got["github"]["state"], got["github"]["action"]) == ("core", "unconnected",
                                                                                         "connect")
    # one of the workspace's MCP servers: granted to the agent, or to grant
    make_token(core.data, "scene", "member", "agent")
    assert core.c.post(f"{V1}/mcp-servers", headers=core.james, json={"name": "linear", "mcpServer": {
        "transport": "TRANSPORT_HTTP", "url": "https://mcp.linear.app/mcp"}}).status_code == 201     # CreateMcpServer
    got = check(core, m, "studio", "scene")["linear"]
    assert (got["kind"], got["state"], got["action"]) == ("mcp", "ok", "grant")
    assert core.c.post(f"{V1}/agents/scene/extensions:grant", headers=core.james,                     # GrantAgentExtension
                       json={"name": "linear"}).status_code == 200
    assert check(core, m, "studio", "scene")["linear"]["action"] is None
    assert check(core, m, "studio")["linear"]["action"] is None         # no agent: nothing to grant


def test_kinds_from_each_dependencys_own_manifest(core, monkeypatch):
    put_in_catalogue(core.data / "board.db", tool("sheep", more='[mcp]\nurl = "https://sheep.dev/mcp"\n'))
    m = needy("sheep = {}\ncodex = {}\nblender = {}\nwalkthrough = {}")
    got = check(core, m, "studio")
    assert {i: n["kind"] for i, n in got.items()} == {"sheep": "mcp", "codex": "client", "blender": "node",
                                                      "walkthrough": "node"}
    # a client: as the machine's stream node says, else its health
    monkeypatch.setattr(dependencies, "stream_clients", lambda machine: [{"id": "codex", "version": "0.50.0"}])
    assert check(core, m, "studio")["codex"]["state"] == "ok"
    # a client's range is npm's, as its node says it, not its extension's in the catalogue
    assert [check(core, needy('codex = { version = ">=1" }'), "studio")["codex"][k] for k in ("state", "action")] \
        == ["outdated", "upgrade"]
    monkeypatch.setattr(dependencies, "stream_clients", lambda machine: [])
    assert check(core, m, "studio")["codex"]["state"] == "missing"
    monkeypatch.setattr(dependencies, "stream_clients", lambda machine: None)
    health(core.c, core.mac, "studio", {"id": "client/codex", "kind": "client", "version": "0.50.0", "state": "ok"})
    assert check(core, m, "studio")["codex"]["state"] == "ok"


def test_the_calls_that_put_required_ones_in_place():
    needs = [
        {"id": "tickets", "kind": "node", "required": True, "state": "not_in_catalogue", "tier": "community",
         "action": "add", "repo": "acme/pointman-tickets"},
        {"id": "opendesign", "kind": "node", "required": True, "state": "outdated", "tier": None, "action": "upgrade"},
        {"id": "linear", "kind": "mcp", "required": True, "state": "ok", "tier": None, "action": "grant"},
        {"id": "github", "kind": "core", "required": True, "state": "unconnected", "tier": None, "action": "connect"},
        {"id": "karpathy", "kind": "node", "required": False, "state": "missing", "tier": None, "action": "install"},
    ]
    # the typed calls (TYPES-12): CreateExtension, InstallExtension, GrantAgentExtension
    assert dependencies.plan(needs, "ws_1", "studio", "ux2") == [
        {"method": "POST", "path": "/v1/workspaces/ws_1/extensions",
         "body": {"repo": "acme/pointman-tickets", "allowUnverified": True}},
        {"method": "POST", "path": "/v1/workspaces/ws_1/extensions/tickets:install",
         "body": {"nodes": [{"name": "studio"}]}},
        {"method": "POST", "path": "/v1/workspaces/ws_1/extensions/opendesign:install",
         "body": {"nodes": [{"name": "studio"}]}},
        {"method": "POST", "path": "/v1/workspaces/ws_1/agents/ux2/extensions:grant", "body": {"name": "linear"}}]
    assert dependencies.plan([n for n in needs if n["action"] == "connect"], "ws_1", "studio", "ux2") == []


def test_a_setup_card_core_asks_for(core):
    """approvals.ask_setup: a card for a person with the same hash as any (and `setup` in it), exact routes and
    one call each; nodes never see it."""
    plan = [{"method": "POST", "path": f"{V1}/extensions/opendesign:install", "body": {"nodes": [{"name": "studio"}]}},
            {"method": "POST", "path": f"{V1}/extensions/karpathy:install", "body": None}]     # every node: no body
    setup = {"profile": "loupe", "version": "0.3.0", "agent": "ux2", "machine": "studio", "rules": [],
             "capabilities": [], "needs": [{"id": "opendesign", "kind": "node", "required": True, "state": "missing",
                                            "action": "install"}]}
    conn = db.connect(core.data / "board.db")
    try:
        with db.transaction(conn):
            names.machine_number(conn, "studio")       # a machine core knows, as its node's report made it
            a = approvals.ask_setup(conn, workspace_id=1, person_id=conn.execute(
                "SELECT id FROM members WHERE handle = 'james'").fetchone()[0], machine="studio", asked_by="james",
                command="/spawn ux2 studio ~/agents/ux2 --profile loupe", summary="Set up @ux2", plan=plan, setup=setup)
        with pytest.raises(approvals.Refused):            # never a route that makes trust
            approvals.ask_setup(conn, workspace_id=1, person_id=1, machine="studio", asked_by="james", command="x",
                                summary="x", setup=setup, plan=[{"method": "POST", "path": "/v1/me/tokens"}])
    finally:
        conn.close()
    got = core.c.get(f"{V1}/approvals/apr_{a['id']}", headers=core.james).json()["approval"]
    assert (got["kind"], got["routes"], got["limit"]) == (
        "KIND_SETUP", [{"method": "POST", "path": f"{V1}/extensions/opendesign:install"},
                       {"method": "POST", "path": f"{V1}/extensions/karpathy:install"}], 2)
    assert got["setup"] == {"profile": {"id": "loupe"}, "version": "0.3.0", "agent": {"name": "ux2"},
                            "machine": machine_ref(core, "studio"),
                            "needs": [{"id": "opendesign", "kind": "NEED_KIND_NODE", "required": True,
                                       "state": "NEED_STATE_MISSING", "action": "NEED_ACTION_INSTALL"}]}
    # the plan as served: each call with its body, and none for one that sends none (never null)
    assert got["plan"] == [plan[0], {"method": "POST", "path": f"{V1}/extensions/karpathy:install"}]
    assert got["requestSha256"] == approvals.canonical_sha256(
        {"command": got["command"], "routes": got["routes"], "limit": 2, "machine": "studio",
         "expires_at": got["expiresAt"], "setup": setup, "plan": got["plan"]})
    assert a["expires_at"] - a["created_at"] == approvals.SETUP_SECONDS
    assert core.c.get(f"/v1/node/approvals/apr_{a['id']}?machine=studio", headers=core.mac).status_code == 404
    # a node's card is kind command, as before, its hash without `setup`
    r = core.c.post("/v1/node/approvals", headers=core.mac, json={
        "machine": "studio", "command": "pm grant", "summary": "Grant", "limit": 1, "person": "james",
        "routes": [{"method": "POST", "path": "/v1/workspaces/ws_1/agents/{agent}/extensions:grant"}]})
    assert r.status_code == 201 and (r.json()["kind"], r.json()["setup"], r.json()["plan"]) == ("command", None, None)


# ---------------------------------------------------------------- spawning from a profile


@pytest.fixture
def world(tmp_path, monkeypatch, index):
    """Core waking agents, with two owners (james, with his phone, and kim), a member (sam) and an agent (scene).
    studio (macOS, seen last) and linbox (Linux) run profiles. The loupe profile, which needs Open Design and
    would like karpathy, is in the catalogue."""
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_STREAM", "1")
    monkeypatch.setenv("MB_CORE_WAKES", "1")
    data = tmp_path / "server"
    with TestClient(create_app(data)) as c:
        james = make_token(data, "james", "admin")
        device(data, "james")
        kim, sam = make_token(data, "kim", "member", "human"), make_token(data, "sam", "member", "human")
        scene = make_token(data, "scene", "member", "agent")
        mac, lin = make_token(data, "mac", "agent"), make_token(data, "lin", "agent")
        conn = db.connect(data / "board.db")
        try:
            conn.execute("UPDATE workspace_members SET role = 'owner' WHERE member_id = "
                         "(SELECT id FROM members WHERE handle = 'kim')")
        finally:
            conn.close()
        for headers, machine in ((lin, "linbox"), (mac, "studio")):
            c.post("/api/agent/sessions", headers=headers, json={"machine": machine, "sessions": [
                {"session_id": f"S-{machine}", "name": "x", "cwd": "/tmp", "status": "idle", "pid": 1}]})
        health(c, mac, "studio")
        health(c, lin, "linbox", platform="linux-x86_64")
        tid = c.post(f"/api/channels/{channel_id(c, james, 'general')}/threads",
                     json={"title": "Agents", "body": "More hands"}, headers=james).json()["id"]
        to_catalogue(data, profile_files())
        k, public = device_key()
        fp = c.post("/v1/me/devices", headers=james, json={"device": {"label": "iPhone", "key": public,
                                                                      "kind": "KIND_MOBILE"}}).json()["device"]["fingerprint"]
        pin(c, mac, fp)
        kinds = [*KINDS, spawning.PROFILE_KIND]
        with FakeNode(c, mac, data, kinds=kinds) as node, FakeNode(c, lin, data, machine="linbox", kinds=kinds) as ln:
            yield SimpleNamespace(c=c, james=james, kim=kim, sam=sam, scene=scene, mac=mac, lin=lin, tid=tid,
                                  node=node, lin_node=ln, data=data, key=k, fp=fp, index=index)


def machine_ref(w, name: str) -> dict:
    """A machine as an answer names it: its id (the number core gave it when it first heard of it) and its name."""
    conn = db.connect(w.data / "board.db")
    try:
        return {"id": f"machine_{names.machine_number(conn, name, make=False)}", "name": name}
    finally:
        conn.close()


def cards(w, who=None, state="pending") -> list[dict]:
    """ListApprovals' cards (typed Approvals), in `state` (every state when it's empty)."""
    return w.c.get("/v1/workspaces/ws_1/approvals", params={"state": f"STATE_{state.upper()}"} if state else {},
                   headers=who or w.james).json().get("approvals", [])


def allow(w, a):
    """James's phone allows a card (one of `cards`): ApproveApproval's response."""
    fields = {"op": "approval", "id": a["id"], "request_sha256": a["requestSha256"], "ws": "ws_1",
              "machine": ", ".join(m["name"] for m in a["machines"])}   # the card's machines as text, as signed
    return w.c.post(f"/v1/workspaces/ws_1/approvals/{a['id']}:approve", headers=w.james,
                    json={"signed": sign(w.key, w.fp, **fields)})


def approved(w, version: str) -> None:
    """loupe's newer version allowed (ApproveExtension), as an owner's Allow on its upgrade card does: one that adds
    a required dependency waits for that (AP6, MB-404; tests/test_profile_upgrades.py)."""
    r = w.c.post(f"{V1}/extensions/loupe:approve", headers=w.james, json={"version": version})
    assert r.status_code == 200 and r.json()["was"] == "pending", r.text


def person(w, a, who=None) -> str:
    """Whose card it is: its person's handle (GetApproval's linked)."""
    got = w.c.get(f"{V1}/approvals/{a['id']}", headers=who or w.james).json()
    return {m["id"]: m["handle"] for m in got["linked"]["members"]}[a["person"]["id"]]


def held(w, a, column: str):
    """What core keeps of a card (its setup, its plan), as it keeps it."""
    return json.loads(kept(w.data, f"SELECT {column} FROM approvals WHERE id = ?", int(a["id"][4:])))


def spawn_card(w, mid) -> dict:
    return w.c.get(f"/api/messages/{mid}", headers=w.james).json()


def test_a_missing_required_dependency_gives_a_setup_card_and_allow_installs_it(world):
    w = world
    post = say(w.c, w.james, w.tid, "/spawn ux2 --profile loupe\nReview the settings screen.").json()
    assert post["body"] == ("⏳ Spawning **ux2** from the loupe profile (0.3.0): Claude Code (opus) on studio, working "
                            "in `~/agents/ux2`.\n\n🧩 Its setup waits for @james to approve it: install opendesign.")
    spawn = post["meta"]["spawn"]
    assert (spawn["status"], spawn["setup"]["for"]) == ("setup", ["@james"])
    assert spawn["note"] == "Waiting for @james to approve its setup: install opendesign"
    assert kept(w.data, "SELECT status FROM requests WHERE kind = 'spawn'") == "setup"
    w.node.quiet(0.5)                                      # nothing installed or spawned before Allow
    [a] = cards(w)
    assert spawn["setup"]["approvals"] == [a["id"]]
    assert (a["kind"], person(w, a), a["machines"], a["askedBy"], a["limit"]) == (
        "KIND_SETUP", "james", [machine_ref(w, "studio")], "james", 1)
    assert a["command"] == "/spawn ux2 studio ~/agents/ux2 --profile loupe"
    assert a["summary"] == "Set up @ux2 from loupe 0.3.0 on studio: install opendesign"
    install = {"method": "POST", "path": f"{V1}/extensions/opendesign:install"}         # InstallExtension
    assert a["routes"] == [install]
    assert a["setup"] == {
        "profile": {"id": "loupe"}, "version": "0.3.0",
        "agent": {"id": f"mem_{kept(w.data, 'SELECT id FROM members WHERE handle = ?', 'ux2')}", "name": "ux2"},
        "machine": machine_ref(w, "studio"),
        "needs": [{"id": "loupe", "kind": "NEED_KIND_NODE", "required": True, "why": "the profile @ux2 is made from",
                   "state": "NEED_STATE_OK", "name": "Loupe"},
                  {"id": "opendesign", "kind": "NEED_KIND_NODE", "required": True, "why": "Makes the designs.",
                   "version": ">=0.1,<1", "state": "NEED_STATE_MISSING", "action": "NEED_ACTION_INSTALL",
                   "name": "Open Design"},
                  {"id": "karpathy", "kind": "NEED_KIND_NODE", "version": ">=0.3",
                   "state": "NEED_STATE_NOT_IN_CATALOGUE", "action": "NEED_ACTION_ADD"}],
        "rules": ["Bash(xcodebuild:*)"]}
    assert a["plan"] == [{**install, "body": {"nodes": [{"name": "studio"}]}}]
    # what the device signs covers each of these, the setup as core keeps it
    assert a["requestSha256"] == approvals.canonical_sha256(
        {"command": a["command"], "routes": a["routes"], "limit": a["limit"],
         "machine": ", ".join(m["name"] for m in a["machines"]), "expires_at": a["expiresAt"],
         "setup": held(w, a, "setup"), "plan": a["plan"]})
    # nobody else's: kim isn't asked when the spawner is an owner
    assert cards(w, w.kim) == []
    # Allow, signed: core installs Open Design on studio as James, and the spawn waits for studio to have it
    r = allow(w, a)
    assert r.status_code == 200, r.text
    got = r.json()["approval"]
    assert got["state"] == "STATE_DONE" and [(x["method"], x["path"], x["status"]) for x in got["calls"]] == [
        ("POST", install["path"], 200)]
    job = json.loads(kept(w.data, "SELECT params FROM requests WHERE kind = 'extension.install' AND machine_id = (SELECT id FROM machines WHERE name = 'studio')"))
    assert job["id"] == "opendesign"
    assert next(x for x in audit(w.c, w.james) if x["action"] == "extension.install")["by"] == "james"
    spawn = spawn_card(w, post["id"])["meta"]["spawn"]
    assert (spawn["status"], spawn["note"]) == ("setup", "Setting up on studio: waiting for its node to install what "
                                                         "it needs")
    w.node.quiet(0.5)
    # studio's health has it now: the spawn job goes, and the agent starts on its task
    health(w.c, w.mac, "studio", ext_part("opendesign", "0.1.1"))
    cmd = w.node.take("spawn")
    assert (cmd["params"]["handle"], cmd["params"]["profile"]) == ("ux2", "loupe")
    card = spawn_card(w, post["id"])
    assert card["meta"]["spawn"]["status"] == "ready" and card["body"].startswith("✅ **ux2** is ready")
    assert "Review the settings screen." in woke(w.node)["prompt"]


def test_a_machine_without_the_profile_installs_it_first(world):
    """depnode's end to end (thread 7431 [13432]): the profile's own package is the card's first install, and the
    spawn waits for it in health as for its dependencies; with no machine named, one that has it is preferred."""
    w = world
    health(w.c, w.mac, "studio", profile=None)
    post = say(w.c, w.james, w.tid, "/spawn ux4 studio --profile loupe").json()
    assert post["meta"]["spawn"]["note"] == "Waiting for @james to approve its setup: install loupe, install opendesign"
    [a] = cards(w)
    assert a["routes"] == [{"method": "POST", "path": f"{V1}/extensions/loupe:install"},
                           {"method": "POST", "path": f"{V1}/extensions/opendesign:install"}]
    assert a["setup"]["needs"][0] == {"id": "loupe", "kind": "NEED_KIND_NODE", "required": True,
                                      "state": "NEED_STATE_MISSING", "action": "NEED_ACTION_INSTALL",
                                      "why": "the profile @ux4 is made from", "name": "Loupe"}
    got = allow(w, a).json()["approval"]
    assert [(x["path"].rsplit("/", 1)[-1], x["status"]) for x in got["calls"]] == [("loupe:install", 200),
                                                                                  ("opendesign:install", 200)]
    # loupe's install sends its dependency first, and the card's own install of Open Design finds that job
    assert [json.loads(r["params"])["id"] for r in _rows(
        w.data, "SELECT params FROM requests WHERE kind = 'extension.install' ORDER BY id")] == ["opendesign", "loupe"]
    # Open Design alone isn't enough: the spawn waits for the profile too
    health(w.c, w.mac, "studio", ext_part("opendesign"), profile=None)
    w.node.quiet(0.5)
    health(w.c, w.mac, "studio", ext_part("opendesign"))
    assert w.node.take("spawn")["params"]["handle"] == "ux4"
    assert spawn_card(w, post["id"])["meta"]["spawn"]["status"] == "ready"
    # the profile alone missing is a card too: installing it is a call
    health(w.c, w.mac, "studio", ext_part("opendesign"), profile=None)
    assert say(w.c, w.james, w.tid, "/spawn ux5 studio --profile loupe").json()["meta"]["spawn"]["note"] == (
        "Waiting for @james to approve its setup: install loupe")
    # with no machine named, where it is: linbox has the profile and Open Design, studio has Open Design only
    health(w.c, w.lin, "linbox", ext_part("opendesign"), platform="linux-x86_64")
    assert say(w.c, w.james, w.tid, "/spawn ux6 --profile loupe").json()["meta"]["spawn"]["machine"] == "linbox"


def test_a_changed_body_fails_the_signature(world):
    """The hash covers each planned call's body (shipwright's review, patchbay [13452]): a card whose plan changes
    after the device signed it (an install sent to another machine) isn't approved, and nothing runs."""
    w = world
    say(w.c, w.james, w.tid, "/spawn ux2 --profile loupe")
    [a] = cards(w)
    conn = db.connect(w.data / "board.db")
    try:
        conn.execute("UPDATE approvals SET plan = ? WHERE id = ?", (json.dumps([
            {"method": "POST", "path": f"{V1}/extensions/opendesign:install",
             "body": {"nodes": [{"name": "linbox"}]}}]), int(a["id"][4:])))
    finally:
        conn.close()
    r = allow(w, a)                                    # signed over the card as it was
    assert r.status_code == 400, r.text
    assert kept(w.data, "SELECT COUNT(*) FROM requests WHERE kind = 'extension.install'") == 0
    [now] = cards(w)
    assert now["plan"][0]["body"] == {"nodes": [{"name": "linbox"}]} and now["requestSha256"] != a["requestSha256"]
    assert now["routes"] == a["routes"]                # the routes alone didn't change: the body did


def test_with_everything_in_place_it_spawns_at_once(world):
    w = world
    health(w.c, w.mac, "studio", ext_part("opendesign", "0.1.1"))
    post = say(w.c, w.james, w.tid, "/spawn ux2 --profile loupe").json()
    assert "🧩" not in post["body"] and post["meta"]["spawn"]["status"] == "spawning"
    assert w.node.take("spawn")["params"]["handle"] == "ux2"
    assert cards(w, state=None) == []


def test_deny_ends_the_spawn(world):
    w = world
    mid = say(w.c, w.james, w.tid, "/spawn ux3 --profile loupe").json()["id"]
    [a] = cards(w)
    r = w.c.post(f"{V1}/approvals/{a['id']}:deny", headers=w.james)
    assert r.status_code == 200, r.text
    assert r.json()["approval"]["state"] == "STATE_DENIED" and r.json()["approval"].get("calls", []) == []
    card = spawn_card(w, mid)
    assert (card["meta"]["spawn"]["status"], card["meta"]["spawn"]["note"]) == ("failed", "@james turned down its setup")
    assert card["body"] == "⚠️ Couldn't start **ux3**: @james turned down its setup"
    assert kept(w.data, "SELECT status FROM requests WHERE kind = 'spawn'") == "failed"
    assert kept(w.data, "SELECT COUNT(*) FROM requests WHERE kind = 'extension.install'") == 0
    w.node.quiet(0.5)
    # it's off the lists, so the same /spawn brings it back, with a card of its own
    again = say(w.c, w.james, w.tid, "/spawn ux3 --profile loupe").json()
    assert again["body"].startswith("⏳ Bringing **ux3** back from the loupe profile")
    assert len(cards(w)) == 1
    # and a card nobody decides in time ends it too
    conn = db.connect(w.data / "board.db")
    try:
        conn.execute("UPDATE approvals SET expires_at = ? WHERE state = 'pending'", (db.now() - 1,))
    finally:
        conn.close()
    assert cards(w) == [] and cards(w, state="expired")
    assert spawn_card(w, again["id"])["meta"]["spawn"]["note"] == "nobody approved its setup in time"


def test_a_non_owners_spawn_asks_the_owners(world):
    """sam (a member) and scene (an agent) can spawn, but a setup is an owner's to allow: a card for each owner,
    and the first to decide closes the others."""
    w = world
    mid = say(w.c, w.sam, w.tid, "/spawn ux4 --profile loupe").json()["id"]
    spawn = spawn_card(w, mid)["meta"]["spawn"]
    assert spawn["setup"]["for"] == ["@james", "@kim"] and spawn["status"] == "setup"
    [mine], [kims] = cards(w), cards(w, w.kim)
    assert mine["setup"] == kims["setup"] and mine["askedBy"] == "sam" and cards(w, w.sam) == []
    assert (person(w, mine), person(w, kims, w.kim)) == ("james", "kim")
    assert allow(w, mine).json()["approval"]["state"] == "STATE_DONE"
    assert w.c.get(f"{V1}/approvals/{kims['id']}", headers=w.kim).json()["approval"]["state"] == "STATE_DONE"
    # an agent's too (its /spawn comes through the board's MCP tools, which run it so)
    conn = db.connect(w.data / "board.db")
    try:
        with db.transaction(conn):
            scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
            mid = spawning.run(conn, scene, "/spawn ux5 --profile loupe", thread_id=w.tid)
    finally:
        conn.close()
    assert spawn_card(w, mid)["meta"]["spawn"]["setup"]["for"] == ["@james", "@kim"]
    # and `pointman spawn` says whose card it waits on
    r = w.c.post(f"{V1}/commands/spawn:run", json={"args": "ux6 --profile loupe"}, headers=w.james)    # RunCommand
    assert r.status_code == 200, r.text
    said = r.json()
    james = kept(w.data, "SELECT id FROM members WHERE handle = 'james'")
    assert said["setup"]["decides"] == [{"id": f"mem_{james}", "name": "james"}]
    assert said["setup"]["approval"]["id"].startswith("apr_")
    assert said["reply"].endswith("First, its setup waits for @james to approve it: install opendesign.")


def test_an_optional_one_missing_reaches_the_wake(world):
    w = world
    health(w.c, w.mac, "studio", ext_part("opendesign", "0.1.1"))
    say(w.c, w.james, w.tid, "/spawn ux2 --profile loupe")
    w.node.take("spawn")
    assert woke(w.node)["missing"] == [                              # no why: left out on the stream
        {"id": "karpathy", "how": "ask an owner to run `pointman add karpathy --nodes studio`"}]
    # in the catalogue and installed there: nothing missing
    put_in_catalogue(w.data / "board.db", {"extension.toml": NEEDY.format(deps="").replace(
        'id = "needy"', 'id = "karpathy"').replace('version = "0.1.0"', 'version = "0.3.1"'), "SKILL.md": "# Do"})
    health(w.c, w.mac, "studio", ext_part("opendesign"), ext_part("karpathy", "0.3.1", kind="behavior"))
    say(w.c, w.james, w.tid, "@ux2 again")
    assert woke(w.node).get("missing", []) == []                    # none: left out on the stream
    # a plain agent has none
    say(w.c, w.james, w.tid, "/spawn plain claude")
    w.node.take("spawn")
    assert woke(w.node).get("missing", []) == []


def test_a_community_dependency_needs_the_warning(world, monkeypatch):
    """A required one the marketplace lists as a community publisher's: the card says so, and its add sends
    allow_unverified, as an owner's confirm does."""
    w = world
    w.index.list("someone/pointman-tickets", "community", name="Tickets")
    fetched = released(monkeypatch, tool("tickets"))
    to_catalogue(w.data, profile_files(LOUPE.format(more="").replace('version = "0.3.0"', 'version = "0.4.0"')
                                       .replace("[permissions]", 'tickets = { why = "Files bugs." }\n[permissions]')))
    approved(w, "0.4.0")
    health(w.c, w.mac, "studio", ext_part("opendesign"))
    mid = say(w.c, w.james, w.tid, "/spawn ux2 --profile loupe").json()["id"]
    [a] = cards(w)
    assert a["summary"] == ("Set up @ux2 from loupe 0.4.0 on studio: add someone/pointman-tickets (an unverified "
                            "publisher's), install tickets")
    need = next(n for n in a["setup"]["needs"] if n["id"] == "tickets")
    assert (need["state"], need["tier"], need["repo"], need["action"]) == (
        "NEED_STATE_NOT_IN_CATALOGUE", "TIER_COMMUNITY", "someone/pointman-tickets", "NEED_ACTION_ADD")
    assert held(w, a, "plan")[0] == {"method": "POST", "path": f"{V1}/extensions",                  # CreateExtension
                                     "body": {"repo": "someone/pointman-tickets", "allowUnverified": True}}
    got = allow(w, a).json()["approval"]
    assert [x["status"] for x in got["calls"]] == [201, 200] and fetched == [("someone/pointman-tickets", None)]
    assert [x["action"] for x in audit(w.c, w.james)
            if x["action"] == "extension.unverified_added"] == ["extension.unverified_added"]
    health(w.c, w.mac, "studio", ext_part("opendesign"), ext_part("tickets", "0.2.0"))
    assert w.node.take("spawn")["params"]["profile_version"] == "0.4.0"
    assert spawn_card(w, mid)["meta"]["spawn"]["status"] == "ready"


def test_a_failed_setup_call_or_install_ends_the_spawn(world, monkeypatch):
    w = world
    w.index.list("acme/pointman-tickets", "verified")
    to_catalogue(w.data, profile_files(LOUPE.format(more="").replace('version = "0.3.0"', 'version = "0.4.0"')
                                       .replace("[permissions]", "tickets = {}\n[permissions]")))
    approved(w, "0.4.0")

    def no_release(*args, **kw):
        raise extension_releases.ReleaseError("acme/pointman-tickets has no releases", 404)

    monkeypatch.setattr(extension_releases, "fetch", no_release)
    mid = say(w.c, w.james, w.tid, "/spawn ux2 --profile loupe").json()["id"]
    got = allow(w, cards(w)[0]).json()["approval"]
    assert [x["status"] for x in got["calls"]] == [404]       # the first refused stops the rest
    note = spawn_card(w, mid)["meta"]["spawn"]["note"]
    assert note == ("its setup failed: POST /v1/workspaces/ws_1/extensions answered 404: acme/pointman-tickets has "
                    "no releases")
    # an install its node fails ends a spawn waiting for it
    to_catalogue(w.data, profile_files(LOUPE.format(more="").replace('version = "0.3.0"', 'version = "0.5.0"')))
    mid = say(w.c, w.james, w.tid, "/spawn ux4 --profile loupe").json()["id"]
    a = next(x for x in cards(w) if x["setup"]["agent"]["name"] == "ux4")
    assert allow(w, a).json()["approval"]["state"] == "STATE_DONE"
    rid = kept(w.data, "SELECT id FROM requests WHERE kind = 'extension.install' ORDER BY id DESC LIMIT 1")
    w.node.report(rid, "failed", "the package's hash didn't match")
    assert spawn_card(w, mid)["meta"]["spawn"]["note"] == ("installing opendesign on studio failed: the package's hash "
                                                           "didn't match")


def test_unsupported_refuses_naming_machines_that_can(world):
    w = world
    to_catalogue(w.data, profile_files(LOUPE.format(more="").replace('version = "0.3.0"', 'version = "0.4.0"')
                                       .replace("[permissions]", "resolve = {}\n[permissions]")))
    approved(w, "0.4.0")
    r = say(w.c, w.james, w.tid, "/spawn ux2 linbox --profile loupe")
    assert r.status_code == 400 and r.json()["detail"] == (
        "linbox can't run what the loupe profile needs (resolve runs on macos-arm64, macos-x86_64): spawn it on studio")
    # none named: never there, even when it's the machine seen last
    w.c.post("/api/agent/sessions", headers=w.lin, json={"machine": "linbox", "sessions": [
        {"session_id": "S-linbox-2", "name": "x", "cwd": "/tmp", "status": "idle", "pid": 1}]})
    assert say(w.c, w.james, w.tid, "/spawn ux3 --profile loupe").json()["meta"]["spawn"]["machine"] == "studio"


def test_with_no_machine_named_it_goes_where_its_dependencies_are(world):
    w = world
    health(w.c, w.lin, "linbox", ext_part("opendesign", "0.1.1"), platform="linux-x86_64")
    post = say(w.c, w.james, w.tid, "/spawn ux2 --profile loupe").json()
    assert post["meta"]["spawn"]["machine"] == "linbox" and post["meta"]["spawn"]["status"] == "spawning"
    assert w.lin_node.take("spawn")["params"]["handle"] == "ux2"
    # named, it goes there, setup and all
    assert say(w.c, w.james, w.tid, "/spawn ux3 studio --profile loupe").json()["meta"]["spawn"]["status"] == "setup"


# ---------------------------------------------------------------- `pointman add`, and the workspace's list


def test_pointman_add_adds_and_installs_the_required_ones(world, monkeypatch):
    w = world
    w.index.list("acme/pointman-tickets", "verified")
    w.index.list("someone/pointman-notes", "community")
    fetched = released(monkeypatch, tool("tickets"), tool("notes"))
    put_in_catalogue(w.data / "board.db", {"extension.toml": NEEDY.format(deps=(
        'opendesign = { why = "Designs." }\ntickets = {}\nkarpathy = { optional = true }')), "SKILL.md": "# Do"})
    studio = [{"name": "studio"}]
    r = w.c.post(f"{V1}/extensions/needy:install", headers=w.james, json={"nodes": studio})      # InstallExtension
    assert r.status_code == 200, r.text
    out = r.json()
    needs = {n["id"]: n for n in out["needs"]}
    assert (needs["opendesign"]["state"], needs["opendesign"]["machines"], needs["opendesign"].get("added", False)) \
        == ("STATE_MISSING", [machine_ref(w, "studio")], False)
    assert (needs["tickets"]["state"], needs["tickets"]["added"]) == ("STATE_MISSING", True)
    assert fetched == [("acme/pointman-tickets", None)]
    assert (needs["karpathy"].get("required", False), needs["karpathy"]["state"], needs["karpathy"].get("jobs", [])) \
        == (False, "STATE_NOT_IN_CATALOGUE", [])
    jobs = {json.loads(p)["id"]: j for j, p in [(r_["id"], r_["params"]) for r_ in _rows(
        w.data, "SELECT id, params FROM requests WHERE kind = 'extension.install' ORDER BY id")]}
    assert list(jobs) == ["opendesign", "tickets", "needy"]          # its dependencies first
    on = machine_ref(w, "studio")
    assert needs["opendesign"]["jobs"] == [{"machine": on, "job": {"id": f"job_{jobs['opendesign']}"}}]
    assert out["jobs"] == [{"machine": on, "job": {"id": f"job_{jobs['needy']}"}}]
    assert json.loads(kept(w.data, "SELECT nodes FROM extension_scopes WHERE extension = 'tickets'")) == ["studio"]
    # a community publisher's needs the warning confirmed: a node's confirm is enough, as an agent's `pointman add`
    # sends it (James, 21796 [21893], EXT-88)
    put_in_catalogue(w.data / "board.db", {"extension.toml": NEEDY.format(deps="notes = {}").replace(
        'id = "needy"', 'id = "needier"'), "SKILL.md": "# Do"})
    r = w.c.post(f"{V1}/extensions/needier:install", headers=w.mac, json={"nodes": studio})
    [need] = r.json()["needs"]
    assert (need["state"], need["tier"], need.get("added", False)) == ("STATE_NOT_IN_CATALOGUE", "community", False)
    assert "unverified publisher" in need["error"] and len(fetched) == 1
    r = w.c.post(f"{V1}/extensions/needier:install", headers=w.mac, json={"nodes": studio, "allowUnverified": True})
    [need] = r.json()["needs"]
    assert (need["state"], need["added"], len(need["jobs"])) == ("STATE_MISSING", True, 1)
    assert fetched[-1] == ("someone/pointman-notes", None)


def test_the_slash_add_confirms_a_community_dependency_with_unverified(world, monkeypatch):
    """`/add <ext> --unverified` is a person's confirm, as `pointman add --unverified` is (shipwright, thread 21796
    [22007], EXT-88): without it the reply says which wasn't added and how it's added."""
    w = world
    w.index.list("someone/pointman-notes", "community")
    fetched = released(monkeypatch, tool("notes"))
    put_in_catalogue(w.data / "board.db", {"extension.toml": NEEDY.format(deps="notes = {}"), "SKILL.md": "# Do"})

    def run(args):
        r = w.c.post(f"{V1}/commands/add:run", headers=w.james, json={"args": args})       # RunCommand
        assert r.status_code == 200, r.text
        return r.json()["reply"]
    out = run("needy --nodes studio")
    assert "- Not added: notes, which it needs, is from a community publisher Pointman hasn't checked: `/add needy " \
           "--nodes studio --unverified` adds it too" in out and fetched == []
    out = run("needy --nodes studio --unverified")
    assert "- Also added: notes, which it needs" in out and fetched == [("someone/pointman-notes", None)]


def test_a_profile_entry_says_what_its_agents_are(world):
    """apapps and patchbay, thread 7431 [13379]: `detail.agent` on kind `profile` entries only."""
    r = world.c.get(f"{V1}/extensions", headers=world.james, params={"limit": 200})                    # ListExtensions
    assert r.status_code == 200 and not r.json().get("page", {}).get("next"), r.text
    exts = {e["id"]: e for e in r.json()["extensions"]}
    a = parse(LOUPE.format(more="")).agent
    assert exts["loupe"]["profile"] == {"description": a.description, "clients": [{"id": "claude"}, {"id": "codex"}],
                                        "client": {"id": "claude"}, "model": "opus"}
    assert all("profile" not in e for i, e in exts.items() if e["kind"] != "KIND_PROFILE")


def _rows(data, sql: str, *args) -> list:
    conn = db.connect(data / "board.db")
    try:
        return [dict(r) for r in conn.execute(sql, args)]
    finally:
        conn.close()
