"""The admin commands as slash commands (MB-224; James, thread 2318 [3151], [3152]): a workspace's owners
and admins run /member, /token, /machine and /pair from the apps, as themselves, and the answer (a new
token, a pairing link) comes back to them only: nothing is posted. Agents, nodes and other members
can't, and the "/" menu shows these to owners and admins only."""

from messageboard.server import db
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_server import make_token

RUN = "/v1/workspaces/ws_1/commands/run"


def run(c, who, text):
    return c.post(RUN, json={"text": text}, headers=who)


def test_the_menu_shows_them_to_owners_and_admins(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    mine = {x["name"]: x for x in c.get("/v1/workspaces/ws_1/commands", headers=james).json()}
    assert {"member", "token", "machine", "pair"} <= set(mine) and all(mine[n]["private"] for n in ("member", "pair"))
    assert not mine["spawn"]["private"]
    theirs = {x["name"] for x in c.get("/v1/workspaces/ws_1/commands", headers=scene).json()}
    assert not {"member", "token", "machine", "pair"} & theirs


def test_owners_run_them_privately_as_themselves(env, tmp_path):  # noqa: F811
    from messageboard.agent import vault as node_vault

    c, james, mac = env["client"], env["james"], env["mac"]
    conn = db.connect(env["data"] / "board.db")
    posts = conn.execute("SELECT COUNT(*) FROM messages").fetchone()[0]
    # a new agent and its token, shown to James only
    r = run(c, james, '/member add thumbs agent "makes thumbnails"')
    assert r.status_code == 200, r.text
    reply = r.json()["reply"]
    assert reply.startswith("Added @thumbs (agent)") and "`mb_" in reply and "claude mcp add" in reply
    assert "@thumbs · agent · 1 token(s) · makes thumbnails" in run(c, james, "/member list").json()["reply"]
    # tokens
    made = run(c, james, "/token create ci-bot daemon").json()["reply"]
    assert made.startswith("Token ci-bot (daemon)") and "`mb_" in made
    assert "- ci-bot · daemon" in run(c, james, "/token list").json()["reply"]
    assert run(c, james, "/token revoke ci-bot").json()["reply"] == "Revoked ci-bot."
    assert run(c, james, "/token revoke ci-bot").status_code == 400
    assert run(c, james, "/member remove thumbs").json()["reply"].startswith("Revoked 1 token(s) for @thumbs")
    # machines: approved only with the fingerprint the machine shows
    key = node_vault.load_key(tmp_path / "studio.key")
    c.put("/api/agent/machine-key", headers=mac, json={"machine": "studio", "public_key": node_vault.public_key(key)})
    fp = node_vault.fingerprint(node_vault.public_key(key))
    assert "studio · no sessions yet · key pending" in run(c, james, "/machine list").json()["reply"]
    assert run(c, james, "/machine approve studio AAAA-BBBB").status_code == 400
    assert run(c, james, f"/machine approve studio {fp}").json()["reply"].startswith(f"Approved studio ({fp})")
    assert run(c, james, "/machine reject studio").json()["reply"].startswith("Turned down the key studio sent")
    # a pairing link for a new device
    pair = run(c, james, "/pair iPad").json()["reply"]
    assert "dailies://pair?url=" in pair and "&code=" in pair
    # nothing was posted, and each change is James's in the audit
    # (the one post is the node's key asking to be approved, which names the command)
    new = [r["body"] for r in conn.execute("SELECT body FROM messages ORDER BY id OFFSET ?", (posts,)).fetchall()]
    assert len(new) == 1 and new[0].startswith("🔑 **studio** wants to join the vault") and \
        f"/machine approve studio {fp}" in new[0]
    actions = [(a["action"], a["by"]) for a in c.get("/v1/workspaces/ws_1/audit", headers=james).json()["items"]]
    for action in ("token.create", "token.revoke", "member.tokens_revoked", "machine.approve", "machine.reject"):
        assert (action, "james") in actions, action


def test_only_owners_and_admins_from_an_app(env):  # noqa: F811
    c, james = env["client"], env["james"]
    olive = make_token(env["data"], "olive", "member", "human")
    for who in (env["scene"], env["mac"], olive):
        assert run(c, who, "/token create sneaky admin").status_code == 403, who
    for bad in ("/nonsense", "member list", "/member frob x", '/member add "unclosed'):
        assert run(c, james, bad).status_code == 400, bad
