"""Secrets (share_secret, save_secret, the vault): a machine's node reads a file, seals it for the machines
that may open it, and opens it for a recipient's session, and no agent (nor the board) ever sees a value. The tools
are the typed calls (ShareSecret, StoreSecret, SaveSecret, UseSecret: secrets_service.proto), answering in
typed/text.py's `field: value` lines.
Core's side, with tests/fake_vault_node.py making the node's calls; the node's own reads, writes and seals
are pointman-vault's (crates/pointman-vault), tested there."""

import base64
import json
import re
import threading

import pytest
from fastapi.testclient import TestClient

from messageboard.server import db, names, vault
from messageboard.server.app import create_app
from tests import sealing
from tests.fake_vault_node import Node, Pump
from tests.fake_waker import channel, kept, open_run, posts_in
from tests.test_board import call
from tests.test_server import make_token
from tests.test_typed_mcp import line
from tests.test_v1 import text_of

KEY = "sk-live-0123456789abcdef"
ENV = f"OPENAI_API_KEY={KEY}\n"
SHARED = {"kind": "env", "vars": {"OPENAI_API_KEY": KEY}}
WS = "/v1/workspaces/ws_1"


def whole(text: str, name: str = ".env") -> dict:
    """A whole-file payload, as a node reads one."""
    return {"kind": "file", "name": name, "data": base64.b64encode(text.encode()).decode()}


# ---------------------------------------------------------------- end to end, through the board


@pytest.fixture
def board(tmp_path, monkeypatch):
    """A board, studio's node, and three woken sessions on it: @scene (shares), @editor (saves) and
    @thumbs."""
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_AGENT_REST", "1")
    data = tmp_path / "server"
    app = create_app(data)
    c = TestClient(app)
    c.__enter__()
    mac = make_token(data, "mac", "agent")
    t = {h: make_token(data, h, "member", "agent") for h in ("scene", "editor", "thumbs")}
    james = make_token(data, "james", "member", "human")
    ch = channel(data, "Keys", "james", "@scene @editor")
    first = kept(data, "SELECT MIN(id) FROM messages WHERE channel_id = ?", ch)
    as_session = {}
    for n, h in enumerate(("scene", "editor", "thumbs")):
        open_run(data, h, first, f"S{n}")
        # as `pointman mcp` sends them: the session, and the node vouching for it (whose machine is studio)
        as_session[h] = {**t[h], "X-MB-Session": f"S{n}", "X-MB-Machine": "studio",
                         "X-MB-Node": mac["Authorization"].split()[1]}

    def node(name="studio", approve=True, token=mac, opens=("v1",)):
        """A machine's node, its key sent and approved by James (as he would in the app)."""
        n = Node(app, token, name, opens=opens)
        n.announce()
        if approve:
            assert c.post(f"{WS}/machines/{name}:approve", headers=james,
                          json={"fingerprint": vault.fingerprint(n.public)}).status_code == 200
        return n

    yield {"c": c, "app": app, "data": data, "ch": ch, "channel": f"ch_{ch}", "s": as_session, "t": t, "james": james,
           "mac": mac, "node": node}
    c.__exit__(None, None, None)


def test_a_key_goes_from_one_session_to_another_unseen(board):
    c, s, ch = board["c"], board["s"], board["ch"]
    studio = board["node"]()
    studio.files["~/a/.env"] = ENV
    text, err = call(c, s["scene"], "share_secret", path="~/a/.env", keys=["OPENAI_API_KEY"],
                     to=["editor"], channel=board["channel"], text="For the TTS test", wait="0")
    # the Mac hasn't read it yet: its job, and no post
    assert not err and line(text, "share") == "sec_1" and line(text, "job").startswith("job_"), text
    assert "post:" not in text
    studio.poll()
    post = posts_in(c, board["data"], board["james"], ch)[-1]
    assert post["author"]["handle"] == "scene" and "🔑 Secret 1: **OPENAI_API_KEY**, for @editor" in post["body"]
    assert post["body"].startswith("For the TTS test") and KEY not in post["body"]
    # the board keeps only the seal
    conn = db.connect(board["data"] / "board.db")
    stored = "".join(str(r) for t in ("secrets", "secret_seals", "requests")
                     for r in conn.execute(f"SELECT * FROM {t}").fetchall())
    assert KEY not in stored and KEY.encode().hex() not in stored
    # @editor saves it: studio's node opens its seal
    text, err = call(c, s["editor"], "save_secret", share="sec_1", path="~/b", wait="0")
    assert not err and line(text, "job").startswith("job_") and "saved:" not in text, text   # still saving
    studio.poll()
    assert studio.saved == {"~/b": SHARED}
    req = c.get("/api/requests", params={"status": "done"}, headers=board["mac"]).json()[0]
    assert req["kind"] == "secret_save" and KEY not in json.dumps(req)


def test_the_tools_wait_for_the_mac(board):
    """With the node answering while the tool waits, the tools say what happened (still no value)."""
    c, s = board["c"], board["s"]
    studio = board["node"]()
    studio.files["~/a/keys.env"] = ENV
    timer = threading.Timer(0.5, studio.poll)
    timer.start()
    text, err = call(c, s["scene"], "share_secret", path="~/a/keys.env", keys=["OPENAI_API_KEY"], to=["editor"],
                     channel=board["channel"], wait="15s")
    timer.join()
    assert not err and line(text, "share") == "sec_1" and line(text, "post").startswith("post_"), text
    assert re.fullmatch(r"@editor \(mem_\d+\)", line(text, "to")) and "job:" not in text, text   # who can save it
    timer = threading.Timer(0.5, studio.poll)
    timer.start()
    text, err = call(c, s["editor"], "save_secret", share="sec_1", path="~/b/.env", wait="15s")
    timer.join()
    assert not err and line(text, "saved") == "Saved to ~/b/.env" and line(text, "share") == "sec_1", text
    assert studio.saved == {"~/b/.env": SHARED}


def test_who_may_share_and_save(board):
    c, s = board["c"], board["s"]
    studio = board["node"]()
    studio.files["~/a/.env"] = ENV
    # a header alone doesn't put a call on the Mac: it could copy any file anywhere
    text, err = call(c, {**board["t"]["scene"], "X-MB-Machine": "studio"}, "share_secret",
                     path="~/a/.env", to=["editor"], channel=board["channel"], wait="0")
    assert err and "can't tell which machine" in text, text
    # nor a person's token, on no machine at all: ShareSecret is agents' (secrets_service.proto's callers)
    text, err = call(c, board["james"], "share_secret", path="~/a/.env", to=["editor"], channel=board["channel"],
                     wait="0")
    assert err and "share_secret is for agents" in text, text
    text, err = call(c, s["scene"], "share_secret", path="~/a/.env", to=["nobody"], channel=board["channel"])
    assert err and "no member nobody" in text, text
    call(c, s["scene"], "share_secret", path="~/a/.env", to=["editor"], channel=board["channel"], wait="0")
    studio.poll()
    # only whoever it's for (or the sharer) can save it
    text, err = call(c, s["thumbs"], "save_secret", share="sec_1", path="~/b/x.env")
    assert err and "wasn't shared with you" in text, text
    # a whole file, as the node read it
    call(c, s["editor"], "save_secret", share="sec_1", path="~/b", wait="0")
    studio.poll()
    assert studio.saved == {"~/b": whole(ENV)}
    # what the node turns down, the tool says
    studio.files.clear()
    timer = threading.Timer(0.5, studio.poll)
    timer.start()
    text, err = call(c, s["scene"], "share_secret", path="~/a/.env", to=["editor"], channel=board["channel"], wait="15s")
    timer.join()
    assert err and "~/a/.env isn't a file" in text, text
    # expired
    conn = db.connect(board["data"] / "board.db")
    conn.execute("UPDATE secrets SET expires_at = 0")
    conn.commit()
    text, err = call(c, s["editor"], "save_secret", share="sec_1", path="~/b/y")
    assert err and "expired" in text, text


def test_secret_requests_are_for_their_machine_alone(board):
    c, s = board["c"], board["s"]
    studio = board["node"]()
    studio.files["~/a/.env"] = ENV
    call(c, s["scene"], "share_secret", path="~/a/.env", to=["editor"], channel=board["channel"], wait="0")
    # another machine's node doesn't pick it up
    laptop = board["node"]("laptop", token=make_token(board["data"], "laptop", "agent"))
    assert laptop.poll() == 0
    assert c.get("/api/requests", params={"status": "queued"}, headers=board["mac"]).json()
    assert studio.poll() == 1
    assert not c.get("/api/requests", params={"status": "queued"}, headers=board["mac"]).json()
    assert c.get("/api/agent/secrets/1/seal", params={"machine": "laptop"}, headers=board["mac"]).status_code == 404


# ---------------------------------------------------------------- machines join with a person's approval


def test_a_new_machine_waits_for_a_person_to_approve_its_key(board):
    c, s, james = board["c"], board["s"], board["james"]
    linux_token = make_token(board["data"], "linux", "agent")
    linux = board["node"]("linux", approve=False, token=linux_token)
    fp = vault.fingerprint(linux.public)
    machines = {m["name"]: m for m in c.get(f"{WS}/machines", headers=james).json()["machines"]}
    assert machines["linux"]["state"] == "STATE_PENDING" and machines["linux"]["fingerprint"] == fp
    # James hears about it in a DM, with the fingerprint to compare
    dm = c.get("/v1/workspaces/ws_1/inbox", headers=james).json()["items"][0]
    assert dm["why"] == "WHY_DM" and fp in text_of(dm["post"]) and "linux" in text_of(dm["post"])
    # nothing is sealed to it yet: a share for a session on linux says so
    c.post("/api/agent/sessions", headers=linux_token, json={"machine": "linux", "sessions": []})
    conn = db.connect(board["data"] / "board.db")
    editor_id = conn.execute("SELECT id FROM members WHERE handle = 'editor'").fetchone()[0]
    conn.execute(f"UPDATE members SET machine_id = {names.machine_number(conn, 'linux')} WHERE id = ?", (editor_id,))
    conn.commit()
    studio = board["node"]()
    studio.files["~/a/.env"] = ENV
    timer = threading.Timer(0.5, studio.poll)
    timer.start()
    text, err = call(c, s["scene"], "share_secret", path="~/a/.env", keys=["OPENAI_API_KEY"],
                     to=["editor"], channel=board["channel"], wait="15s")
    timer.join()
    assert not err and line(text, "unsealed").startswith("linux"), text   # not approved for secrets yet
    assert c.get("/api/agent/secrets/1/seal", params={"machine": "linux"}, headers=linux_token).status_code == 404
    # agents can't approve machines; a person can, if the fingerprint is the one they compared
    approve = f"{WS}/machines/linux:approve"
    assert c.post(approve, headers=board["t"]["scene"], json={"fingerprint": fp}).status_code == 403
    r = c.post(approve, headers=james, json={"fingerprint": "0000-0000-0000-0000"})
    assert r.status_code == 400 and "don't approve it" in r.json()["error"]["message"]
    r = c.post(approve, headers=james, json={"fingerprint": fp.lower()})
    got = r.json()["machine"]
    assert r.status_code == 200 and got["state"] == "STATE_APPROVED" and got["approvedBy"]["name"] == "james"
    # now a share reaches it
    timer = threading.Timer(0.5, studio.poll)
    timer.start()
    text, _ = call(c, s["scene"], "share_secret", path="~/a/.env", keys=["OPENAI_API_KEY"],
                   to=["editor"], channel=board["channel"], wait="15s")
    timer.join()
    assert line(text, "post").startswith("post_") and "unsealed" not in text, text
    got = c.get("/api/agent/secrets/2/seal", params={"machine": "linux"}, headers=linux_token)
    assert got.status_code == 200 and json.loads(sealing.unseal(got.json()["sealed"], linux.key, 2)) == SHARED


def test_core_says_which_sealed_formats_each_machine_opens(board):
    c, s = board["c"], board["s"]
    studio = board["node"](opens=("v1", "age"))                       # today's nodes open age too
    # a node from before formats says nothing, so it gets v1
    old = board["node"]("old", token=make_token(board["data"], "old", "agent"), opens=())
    keys = c.get("/api/agent/machine-keys", params={"machines": "studio,old", "formats": "true"},
                 headers=board["mac"]).json()
    assert keys["studio"] == {"key": studio.public, "opens": ["v1", "age"]}
    assert keys["old"] == {"key": old.public, "opens": ["v1"]}
    assert c.get("/api/agent/machine-keys", params={"machines": "old"},
                 headers=board["mac"]).json() == {"old": old.public}   # without formats, bare keys
    conn = db.connect(board["data"] / "board.db")
    editor_id = conn.execute("SELECT id FROM members WHERE handle = 'editor'").fetchone()[0]
    conn.execute(f"UPDATE members SET machine_id = {names.machine_number(conn, 'old')} WHERE id = ?", (editor_id,))
    conn.commit()
    studio.files["~/a/.env"] = ENV
    timer = threading.Timer(0.5, studio.poll)
    timer.start()
    call(c, s["scene"], "share_secret", path="~/a/.env", keys=["OPENAI_API_KEY"], to=["editor"],
         channel=board["channel"], wait="15s")
    timer.join()
    seals = dict(conn.execute("SELECT mc.name, x.sealed FROM secret_seals x JOIN machines mc ON mc.id = x.machine_id WHERE x.secret_id = 1").fetchall())
    assert set(seals) == {"studio", "old"} and json.loads(sealing.unseal(seals["old"], old.key, 1)) == SHARED


def test_a_new_key_for_a_known_machine_needs_approving_again(board):
    c, james = board["c"], board["james"]
    board["node"]()
    approved = c.get(f"{WS}/machines", headers=james).json()["machines"][0]
    # someone else's token sends a key for studio: it waits, and studio's approved key is still the one used
    other = make_token(board["data"], "mac2", "agent")
    bogus = sealing.public_key(sealing.new_key())
    r = c.put("/api/agent/machine-key", headers=other, json={"machine": "studio", "public_key": bogus}).json()
    assert r["status"] == "changed" and r["approved_fingerprint"] == approved["fingerprint"]
    keys = c.get("/api/agent/machine-keys", params={"machines": "studio"}, headers=board["mac"]).json()
    assert vault.fingerprint(keys["studio"]) == approved["fingerprint"]
    # turned down: back to the approved key; a machine never approved is forgotten
    assert c.post(f"{WS}/machines/studio:reject", headers=james, json={}).status_code == 200
    assert c.get(f"{WS}/machines", headers=james).json()["machines"][0]["state"] == "STATE_APPROVED"
    assert c.put("/api/agent/machine-key", headers=other, json={"machine": "x", "public_key": "AAAA"}).status_code == 400


def test_secrets_last_until_revoked_unless_stored_with_an_expiry(board):
    c, s, ch = board["c"], board["s"], board["ch"]
    studio = board["node"]()
    studio.files["~/a/.env"] = ENV
    for expires_in in (None, "1h"):
        call(c, s["scene"], "share_secret", path="~/a/.env", keys=["OPENAI_API_KEY"], to=["editor"],
             channel=board["channel"], wait="0", **({"expires_in": expires_in} if expires_in else {}))
        studio.poll()
    posts = posts_in(c, board["data"], board["james"], ch)
    assert "Expires" not in posts[-2]["body"] and posts[-1]["body"].endswith("Expires in 60 min.")
    conn = db.connect(board["data"] / "board.db")
    conn.execute("UPDATE secrets SET expires_at = 1 WHERE id = 2")
    conn.commit()
    assert "expired" in call(c, s["editor"], "save_secret", share="sec_2", path="~/b")[0]
    text, err = call(c, s["editor"], "save_secret", share="sec_1", path="~/b", wait="0")
    assert not err and line(text, "job").startswith("job_") and "saved:" not in text, text   # still saving


# ---------------------------------------------------------------- the vault (phase 2)

KEY2 = "sk-live-rotated-fedcba9876543210"


@pytest.fixture
def two_machines(board):
    """studio (where @scene works) and laptop (where @editor works), both approved."""
    studio = board["node"]("studio")
    mac2 = make_token(board["data"], "mac2", "agent")
    laptop = board["node"]("laptop", token=mac2)
    s = dict(board["s"])
    # editor's session is on the laptop: vouched for by the laptop's node (its machine is the node's)
    s["editor"] = {**s["editor"], "X-MB-Machine": "laptop", "X-MB-Node": mac2["Authorization"].split()[1]}
    return {**board, "studio": studio, "laptop": laptop, "s": s}


def test_the_vault_keeps_a_secret_by_name_for_whoever_may_use_it(two_machines):
    b = two_machines
    c, s, studio, laptop = b["c"], b["s"], b["studio"], b["laptop"]
    studio.files["~/a/.env"] = ENV
    with Pump(studio, laptop):
        text, err = call(c, s["scene"], "store_secret", secret="OPENAI_API_KEY", path="~/a/.env",
                         keys=["OPENAI_API_KEY"], access=["editor"], wait="15s")
        # stored in the vault as v1, for @scene and @editor
        assert not err and line(text, "stored") == "sec_1" and line(text, "version") == "1", text
        assert re.fullmatch(r"@scene \(mem_\d+\), @editor \(mem_\d+\)", line(text, "access")), text
        # @editor works on the laptop, which it wasn't sealed for: studio seals it for the laptop first
        text, err = call(c, s["editor"], "save_secret", item="OPENAI_API_KEY", path="~/b", wait="15s")
        assert not err and line(text, "share") == "sec_1" and KEY not in text, text   # v1 it wrote
    assert laptop.saved == {"~/b": SHARED}
    # nobody else, and nothing about it says the value
    text, err = call(c, s["thumbs"], "save_secret", item="OPENAI_API_KEY", path="~/b/x")
    assert err and "isn't shared with you" in text, text
    listed, _ = call(c, s["editor"], "list_secrets")
    assert (line(listed, "name"), line(listed, "version"), line(listed, "keys")) == ("OPENAI_API_KEY", "1",
                                                                                      "OPENAI_API_KEY"), listed
    assert re.fullmatch(r"@scene \(mem_\d+\), @editor \(mem_\d+\)", line(listed, "access")), listed
    assert re.search(r"- action: saved\n +version: 1\n +by: @editor \(mem_\d+\)\n +machine: laptop \(machine_\d+\)\n +detail: ~/b\n",
                     listed), listed                                       # the last save: where, and by whom
    assert call(c, s["thumbs"], "list_secrets")[0] == "None."

    # rotating it: a new version, and where the old one went
    studio.files["~/a/.env"] = f"OPENAI_API_KEY={KEY2}\n"
    with Pump(studio, laptop):
        text, err = call(c, s["scene"], "store_secret", secret="OPENAI_API_KEY", path="~/a/.env",
                         keys=["OPENAI_API_KEY"], wait="15s")
        assert not err and line(text, "stored") == "sec_2" and line(text, "version") == "2", text
        assert line(text, "saved_before") == "~/b on laptop (v1)", text   # where v1 was saved
        # one command gets it, without a file: a ticket for `pointman secrets run`
        text, err = call(c, s["editor"], "use_secret", item="OPENAI_API_KEY", wait="15s")
    assert not err and line(text, "sets") == "OPENAI_API_KEY" and KEY2 not in text, text
    assert line(text, "machine").startswith("laptop") and line(text, "expires_at"), text
    ticket = line(text, "ticket")
    assert laptop.redeem(ticket) == {"kind": "env", "vars": {"OPENAI_API_KEY": KEY2}}
    assert laptop.redeem(ticket) is None                                             # one use only

    # the log has every use (and never the value)
    james = b["james"]
    page = c.get(f"{WS}/secrets/OPENAI_API_KEY", headers=james).json()["secret"]
    names = lambda refs: [m["name"] for m in refs]  # noqa: E731
    assert page["version"] == 2 and names(page["access"]) == ["scene", "editor"]
    assert names(page["machines"]) == ["laptop", "studio"]
    assert [e["action"].removeprefix("ACTION_").lower() for e in reversed(page["log"])] == [
        "granted", "stored", "resealed", "saved", "stored", "resealed", "run"]
    run = page["log"][0]
    assert run["by"]["name"] == "editor" and run["machine"]["name"] == "laptop" and run["detail"] == "python"
    assert KEY not in json.dumps(page) and KEY2 not in json.dumps(page)
    stored = "".join(str(r) for t in ("secrets", "secret_seals", "requests", "vault_log", "vault_tickets")
                     for r in db.connect(b["data"] / "board.db").execute(f"SELECT * FROM {t}"))
    assert KEY not in stored and KEY2 not in stored and ticket not in stored

    # revoking: only whoever stored it (or a person); then nothing works, and it says where it was saved
    text, err = call(c, s["editor"], "revoke_secret", secret="OPENAI_API_KEY")
    assert err and "only @scene" in text, text
    text, err = call(c, s["scene"], "revoke_secret", secret="OPENAI_API_KEY")
    assert not err and line(text, "saved") == "~/b on laptop (v1)", text
    text, err = call(c, s["editor"], "save_secret", item="OPENAI_API_KEY", path="~/b/y")
    assert err and "was revoked" in text, text
    assert not db.connect(b["data"] / "board.db").execute("SELECT * FROM secret_seals "
                                                          "WHERE secret_id IN (1, 2)").fetchall()


def test_granting_a_vault_item_and_whole_files(two_machines):
    b = two_machines
    c, s, studio, laptop = b["c"], b["s"], b["studio"], b["laptop"]
    studio.files["~/a/sa.json"] = '{"private_key": "PEM"}'
    with Pump(studio, laptop):
        assert not call(c, s["scene"], "store_secret", secret="gcp-sa", path="~/a/sa.json", wait="15s")[1]
        # @editor has no access until someone who has it says so, with no new version
        assert call(c, s["editor"], "use_secret", item="gcp-sa")[1]
        text, err = call(c, s["thumbs"], "store_secret", secret="gcp-sa", access=["thumbs"])
        assert err and "Only someone with access" in text, text
        text, err = call(c, s["scene"], "store_secret", secret="gcp-sa", access=["editor"])
        assert not err and "stored:" not in text and "job:" not in text, text            # no new version
        assert re.fullmatch(r"@scene \(mem_\d+\), @editor \(mem_\d+\)", line(text, "access")), text
        text, err = call(c, s["editor"], "use_secret", item="gcp-sa", wait="15s")
    assert not err and "sets:" not in text, text      # a whole file: its path in $MB_SECRET_FILE, no variables
    ticket = line(text, "ticket")
    assert laptop.redeem(ticket) == whole('{"private_key": "PEM"}', "sa.json")
    assert c.get(f"{WS}/secrets/gcp-sa", headers=b["james"]).json()["secret"]["version"] == 1
    # someone can give up their own access; a person revokes it all from the app
    assert c.post(f"{WS}/secrets/gcp-sa:revoke", headers=b["t"]["editor"], json={}).status_code == 403  # not theirs
    assert not call(c, s["editor"], "revoke_secret", secret="gcp-sa", member="@editor")[1]
    assert c.post(f"{WS}/secrets/gcp-sa:revoke", headers=b["james"], json={}).status_code == 200
    assert "secrets" not in c.get(f"{WS}/secrets", headers=b["james"]).json()


def test_a_one_off_share_reaches_a_machine_approved_later(two_machines):
    """Shared before the laptop could have it: the first save there has studio seal it for the laptop."""
    b = two_machines
    c, s, studio, laptop = b["c"], b["s"], b["studio"], b["laptop"]
    studio.files["~/a/.env"] = ENV
    conn = db.connect(b["data"] / "board.db")
    conn.execute("UPDATE machine_keys SET approved_key = NULL WHERE machine_id = (SELECT id FROM machines WHERE name = 'laptop')")
    conn.commit()
    with Pump(studio, laptop):
        call(c, s["scene"], "share_secret", path="~/a/.env", to=["editor"], channel=b["channel"], wait="15s")
        text, err = call(c, s["editor"], "save_secret", share="sec_1", path="~/b", wait="15s")
        assert err and "laptop isn't approved" in text, text
        assert c.post(f"{WS}/machines/laptop:approve", headers=b["james"],
                      json={"fingerprint": vault.fingerprint(laptop.public)}).status_code == 200
        text, err = call(c, s["editor"], "save_secret", share="sec_1", path="~/b", wait="15s")
    assert not err, text
    assert laptop.saved == {"~/b": whole(ENV)}


def test_a_session_cant_point_a_share_at_another_machine(board):
    """Security review (4 October, H4): the machine a secret moves on is the vouching node's, never
    the X-MB-Machine header, which an agent could set to any machine."""
    c, s = board["c"], board["s"]
    board["node"]()                                      # studio's node, bound to studio
    lying = {**s["scene"], "X-MB-Machine": "laptop"}     # studio's node vouches; the header says laptop
    call(c, lying, "share_secret", path="~/a/.env", keys=["OPENAI_API_KEY"], to=["editor"],
         channel=board["channel"], wait="0")
    machines = [r[0] for r in db.connect(board["data"] / "board.db").execute(
        "SELECT (SELECT name FROM machines WHERE id = requests.machine_id) AS machine FROM requests WHERE kind = 'secret_read'")]
    assert machines == ["studio"]


def test_a_ticket_never_starts_with_a_hyphen(monkeypatch):
    """`mb vault run -cqHi…` read a ticket as a flag (6 Oct): core makes another instead."""
    made = iter(["-cqHicJSWrlgPSmckKUamvQA", "-x", "OMXY0WayXRcDaqBcnPvXmtA0"])
    monkeypatch.setattr(vault.tokens, "token_urlsafe", lambda n: next(made))

    class Conn:
        def execute(self, sql, params=()):
            return self

        def fetchone(self):           # the machine's number (TYPES-19)
            return (1,)
    assert vault.ticket(Conn(), 1, 1, "studio") == "OMXY0WayXRcDaqBcnPvXmtA0"
