"""Secrets (share_secret, save_secret, the vault): a machine's node reads a file, seals it for the machines
that may open it, and opens it for a recipient's session, and no agent (nor the board) ever sees a value.
Core's side, with tests/fake_vault_node.py making the node's calls; the node's own reads, writes and seals
are pointman-vault's (crates/pointman-vault), tested there."""

import base64
import json
import threading

import pytest
from fastapi.testclient import TestClient

from messageboard.server import db, vault
from messageboard.server.app import create_app
from tests import sealing
from tests.fake_vault_node import Node, Pump
from tests.test_board import call, channel_id
from tests.test_server import make_token

KEY = "sk-live-0123456789abcdef"
ENV = f"OPENAI_API_KEY={KEY}\n"
SHARED = {"kind": "env", "vars": {"OPENAI_API_KEY": KEY}}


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
    general = channel_id(c, james, "general")
    tid = c.post(f"/api/channels/{general}/threads", json={"title": "Keys", "body": "@scene @editor"},
                 headers=james).json()["id"]
    as_session = {}
    for n, h in enumerate(("scene", "editor", "thumbs")):
        c.post("/api/runs", headers=mac, json={"handle": h, "message_id": tid, "session_id": f"S{n}"})
        # as `pointman mcp` sends them: the session, and the node vouching for it (whose machine is studio)
        as_session[h] = {**t[h], "X-MB-Session": f"S{n}", "X-MB-Machine": "studio",
                         "X-MB-Node": mac["Authorization"].split()[1]}

    def node(name="studio", approve=True, token=mac, opens=("v1",)):
        """A machine's node, its key sent and approved by James (as he would in the app)."""
        n = Node(app, token, name, opens=opens)
        n.announce()
        if approve:
            assert c.post("/api/machines/approve", headers=james, json={"machine": name}).status_code == 200
        return n

    yield {"c": c, "app": app, "data": data, "tid": tid, "s": as_session, "t": t, "james": james, "mac": mac,
           "node": node}
    c.__exit__(None, None, None)


def test_a_key_goes_from_one_session_to_another_unseen(board):
    c, s, tid = board["c"], board["s"], board["tid"]
    studio = board["node"]()
    studio.files["~/a/.env"] = ENV
    text, err = call(c, s["scene"], "share_secret", path="~/a/.env", keys=["OPENAI_API_KEY"],
                     to=["@editor"], thread_id=tid, text="For the TTS test", wait_seconds=0)
    assert not err and "hasn't read it yet" in text
    studio.poll()
    post = c.get(f"/api/threads/{tid}", headers=board["james"]).json()["posts"][-1]
    assert post["author"]["handle"] == "scene" and "🔑 Secret 1: **OPENAI_API_KEY**, for @editor" in post["body"]
    assert post["body"].startswith("For the TTS test") and KEY not in post["body"]
    # the board keeps only the seal
    conn = db.connect(board["data"] / "board.db")
    stored = "".join(str(r) for t in ("secrets", "secret_seals", "requests")
                     for r in conn.execute(f"SELECT * FROM {t}").fetchall())
    assert KEY not in stored and KEY.encode().hex() not in stored
    # @editor saves it: studio's node opens its seal
    text, err = call(c, s["editor"], "save_secret", secret_id=1, path="~/b", wait_seconds=0)
    assert not err and "Still saving" in text
    studio.poll()
    assert studio.saved == {"~/b": SHARED}
    req = c.get("/api/requests", params={"status": "done"}, headers=board["mac"]).json()[0]
    assert req["kind"] == "secret_save" and KEY not in json.dumps(req)


def test_the_tools_wait_for_the_mac(board):
    """With the node answering while the tool waits, the tools say what happened (still no value)."""
    c, s, tid = board["c"], board["s"], board["tid"]
    studio = board["node"]()
    studio.files["~/a/keys.env"] = ENV
    timer = threading.Timer(0.5, studio.poll)
    timer.start()
    text, err = call(c, s["scene"], "share_secret", path="~/a/keys.env", keys=["OPENAI_API_KEY"], to=["@editor"],
                     thread_id=tid, wait_seconds=15)
    timer.join()
    assert not err and text.startswith("Shared secret 1 (OPENAI_API_KEY)") and "@editor can save it" in text
    timer = threading.Timer(0.5, studio.poll)
    timer.start()
    text, err = call(c, s["editor"], "save_secret", secret_id=1, path="~/b/.env", wait_seconds=15)
    timer.join()
    assert not err and text == "Saved to ~/b/.env. Use the file as it is; don't print it."
    assert studio.saved == {"~/b/.env": SHARED}


def test_who_may_share_and_save(board):
    c, s, tid = board["c"], board["s"], board["tid"]
    studio = board["node"]()
    studio.files["~/a/.env"] = ENV
    # a header alone doesn't put a call on the Mac: it could copy any file anywhere
    text, err = call(c, {**board["t"]["scene"], "X-MB-Machine": "studio"}, "share_secret",
                     path="~/a/.env", to=["@editor"], thread_id=tid, wait_seconds=0)
    assert err and "can't tell which machine" in text
    text, err = call(c, board["james"], "share_secret", path="~/a/.env", to=["@editor"], thread_id=tid,
                     wait_seconds=0)
    assert err and "can't tell which machine" in text
    text, err = call(c, s["scene"], "share_secret", path="~/a/.env", to=["@nobody"], thread_id=tid)
    assert err and "@nobody" in text
    call(c, s["scene"], "share_secret", path="~/a/.env", to="@editor", thread_id=tid, wait_seconds=0)
    studio.poll()
    # only whoever it's for (or the sharer) can save it
    text, err = call(c, s["thumbs"], "save_secret", secret_id=1, path="~/b/x.env")
    assert err and "wasn't shared with you" in text
    # a whole file, as the node read it
    call(c, s["editor"], "save_secret", secret_id=1, path="~/b", wait_seconds=0)
    studio.poll()
    assert studio.saved == {"~/b": whole(ENV)}
    # what the node turns down, the tool says
    studio.files.clear()
    timer = threading.Timer(0.5, studio.poll)
    timer.start()
    text, err = call(c, s["scene"], "share_secret", path="~/a/.env", to=["@editor"], thread_id=tid, wait_seconds=15)
    timer.join()
    assert err and "~/a/.env isn't a file" in text
    # expired
    conn = db.connect(board["data"] / "board.db")
    conn.execute("UPDATE secrets SET expires_at = 0")
    conn.commit()
    text, err = call(c, s["editor"], "save_secret", secret_id=1, path="~/b/y")
    assert err and "expired" in text


def test_secret_requests_are_for_their_machine_alone(board):
    c, s, tid = board["c"], board["s"], board["tid"]
    studio = board["node"]()
    studio.files["~/a/.env"] = ENV
    call(c, s["scene"], "share_secret", path="~/a/.env", to=["@editor"], thread_id=tid, wait_seconds=0)
    # another machine's node doesn't pick it up
    laptop = board["node"]("laptop", token=make_token(board["data"], "laptop", "agent"))
    assert laptop.poll() == 0
    assert c.get("/api/requests", params={"status": "queued"}, headers=board["mac"]).json()
    assert studio.poll() == 1
    assert not c.get("/api/requests", params={"status": "queued"}, headers=board["mac"]).json()
    assert c.get("/api/agent/secrets/1/seal", params={"machine": "laptop"}, headers=board["mac"]).status_code == 404


# ---------------------------------------------------------------- machines join with a person's approval


def test_a_new_machine_waits_for_a_person_to_approve_its_key(board):
    c, s, tid, james = board["c"], board["s"], board["tid"], board["james"]
    linux_token = make_token(board["data"], "linux", "agent")
    linux = board["node"]("linux", approve=False, token=linux_token)
    fp = vault.fingerprint(linux.public)
    machines = {m["machine"]: m for m in c.get("/api/machines", headers=james).json()}
    assert machines["linux"]["status"] == "pending" and machines["linux"]["fingerprint"] == fp
    # James hears about it in a DM, with the fingerprint to compare
    dm = c.get("/api/inbox", headers=james).json()["items"][0]
    assert dm["why"] == "dm" and fp in dm["message"]["body"] and "linux" in dm["message"]["body"]
    # nothing is sealed to it yet: a share for a session on linux says so
    c.post("/api/agent/sessions", headers=linux_token, json={"machine": "linux", "sessions": []})
    conn = db.connect(board["data"] / "board.db")
    editor_id = conn.execute("SELECT id FROM members WHERE handle = 'editor'").fetchone()[0]
    conn.execute("UPDATE members SET machine = 'linux' WHERE id = ?", (editor_id,))
    conn.commit()
    studio = board["node"]()
    studio.files["~/a/.env"] = ENV
    timer = threading.Timer(0.5, studio.poll)
    timer.start()
    text, err = call(c, s["scene"], "share_secret", path="~/a/.env", keys=["OPENAI_API_KEY"],
                     to=["@editor"], thread_id=tid, wait_seconds=15)
    timer.join()
    assert not err and "Not sealed for linux: not approved for secrets yet (@james approves" in text
    assert c.get("/api/agent/secrets/1/seal", params={"machine": "linux"}, headers=linux_token).status_code == 404
    # agents can't approve machines; a person can, if the fingerprint is the one they compared
    assert c.post("/api/machines/approve", headers=board["t"]["scene"], json={"machine": "linux"}).status_code == 403
    r = c.post("/api/machines/approve", headers=james, json={"machine": "linux", "fingerprint": "0000-0000-0000-0000"})
    assert r.status_code == 400 and "don't approve it" in r.json()["detail"]
    r = c.post("/api/machines/approve", headers=james, json={"machine": "linux", "fingerprint": fp.lower()})
    assert r.status_code == 200 and r.json()["status"] == "approved" and r.json()["approved_by"] == "james"
    # now a share reaches it
    timer = threading.Timer(0.5, studio.poll)
    timer.start()
    text, _ = call(c, s["scene"], "share_secret", path="~/a/.env", keys=["OPENAI_API_KEY"],
                   to=["@editor"], thread_id=tid, wait_seconds=15)
    timer.join()
    assert "Not sealed" not in text
    got = c.get("/api/agent/secrets/2/seal", params={"machine": "linux"}, headers=linux_token)
    assert got.status_code == 200 and json.loads(sealing.unseal(got.json()["sealed"], linux.key, 2)) == SHARED


def test_core_says_which_sealed_formats_each_machine_opens(board):
    c, s, tid = board["c"], board["s"], board["tid"]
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
    conn.execute("UPDATE members SET machine = 'old' WHERE id = ?", (editor_id,))
    conn.commit()
    studio.files["~/a/.env"] = ENV
    timer = threading.Timer(0.5, studio.poll)
    timer.start()
    call(c, s["scene"], "share_secret", path="~/a/.env", keys=["OPENAI_API_KEY"], to=["@editor"],
         thread_id=tid, wait_seconds=15)
    timer.join()
    seals = dict(conn.execute("SELECT machine, sealed FROM secret_seals WHERE secret_id = 1").fetchall())
    assert set(seals) == {"studio", "old"} and json.loads(sealing.unseal(seals["old"], old.key, 1)) == SHARED


def test_a_new_key_for_a_known_machine_needs_approving_again(board):
    c, james = board["c"], board["james"]
    board["node"]()
    approved = c.get("/api/machines", headers=james).json()[0]
    # someone else's token sends a key for studio: it waits, and studio's approved key is still the one used
    other = make_token(board["data"], "mac2", "agent")
    bogus = sealing.public_key(sealing.new_key())
    r = c.put("/api/agent/machine-key", headers=other, json={"machine": "studio", "public_key": bogus}).json()
    assert r["status"] == "changed" and r["approved_fingerprint"] == approved["fingerprint"]
    keys = c.get("/api/agent/machine-keys", params={"machines": "studio"}, headers=board["mac"]).json()
    assert vault.fingerprint(keys["studio"]) == approved["fingerprint"]
    # turned down: back to the approved key; a machine never approved is forgotten
    assert c.post("/api/machines/reject", headers=james, json={"machine": "studio"}).status_code == 200
    assert c.get("/api/machines", headers=james).json()[0]["status"] == "approved"
    assert c.put("/api/agent/machine-key", headers=other, json={"machine": "x", "public_key": "AAAA"}).status_code == 400


def test_secrets_last_until_revoked_unless_stored_with_an_expiry(board):
    c, s, tid = board["c"], board["s"], board["tid"]
    studio = board["node"]()
    studio.files["~/a/.env"] = ENV
    for hours in (None, 1):
        call(c, s["scene"], "share_secret", path="~/a/.env", keys=["OPENAI_API_KEY"], to=["@editor"],
             thread_id=tid, wait_seconds=0, **({"expires_hours": hours} if hours else {}))
        studio.poll()
    posts = c.get(f"/api/threads/{tid}", headers=board["james"]).json()["posts"]
    assert "Expires" not in posts[-2]["body"] and posts[-1]["body"].endswith("Expires in 60 min.")
    conn = db.connect(board["data"] / "board.db")
    conn.execute("UPDATE secrets SET expires_at = 1 WHERE id = 2")
    conn.commit()
    assert "expired" in call(c, s["editor"], "save_secret", secret_id=2, path="~/b")[0]
    assert "Still saving" in call(c, s["editor"], "save_secret", secret_id=1, path="~/b", wait_seconds=0)[0]


def test_each_machine_has_its_own_wake_list(board):
    c, mac = board["c"], board["mac"]
    c.put("/api/wake/agents", headers=mac, json={"handles": ["scene", "editor"], "machine": "studio"})
    c.put("/api/wake/agents", headers=mac, json={"handles": ["thumbs"], "machine": "linux"})
    conn = db.connect(board["data"] / "board.db")
    woken = dict(conn.execute("SELECT handle, wake_machine FROM members WHERE wake = 1").fetchall())
    assert woken == {"scene": "studio", "editor": "studio", "thumbs": "linux"}
    c.put("/api/wake/agents", headers=mac, json={"handles": ["scene"], "machine": "studio"})
    woken = dict(conn.execute("SELECT handle, wake_machine FROM members WHERE wake = 1").fetchall())
    assert woken == {"scene": "studio", "thumbs": "linux"}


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
        text, err = call(c, s["scene"], "store_secret", name="OPENAI_API_KEY", path="~/a/.env",
                         keys=["OPENAI_API_KEY"], access=["@editor"], wait_seconds=15)
        assert not err and text.startswith("Stored OPENAI_API_KEY v1 in the vault, for @scene, @editor"), text
        # @editor works on the laptop, which it wasn't sealed for: studio seals it for the laptop first
        text, err = call(c, s["editor"], "save_secret", secret_id="OPENAI_API_KEY", path="~/b", wait_seconds=15)
        assert not err and "(v1)" in text and KEY not in text, text
    assert laptop.saved == {"~/b": SHARED}
    # nobody else, and nothing about it says the value
    text, err = call(c, s["thumbs"], "save_secret", secret_id="OPENAI_API_KEY", path="~/b/x")
    assert err and "isn't shared with you" in text
    listed, _ = call(c, s["editor"], "list_secrets")
    assert ("**OPENAI_API_KEY** v1: OPENAI_API_KEY; access @scene, @editor; last saved to ~/b on laptop (v1); "
            "last saved by @editor on laptop") in listed
    assert "Nothing in the vault" in call(c, s["thumbs"], "list_secrets")[0]

    # rotating it: a new version, and where the old one went
    studio.files["~/a/.env"] = f"OPENAI_API_KEY={KEY2}\n"
    with Pump(studio, laptop):
        text, err = call(c, s["scene"], "store_secret", name="OPENAI_API_KEY", path="~/a/.env",
                         keys=["OPENAI_API_KEY"], wait_seconds=15)
        assert not err and "Stored OPENAI_API_KEY v2" in text
        assert "v1 was saved at: ~/b on laptop" in text
        # one command gets it, without a file: a ticket for `pointman secrets run`
        text, err = call(c, s["editor"], "use_secret", secret_id="OPENAI_API_KEY", wait_seconds=15)
    assert not err and "pointman secrets run " in text and "sets OPENAI_API_KEY" in text and KEY2 not in text
    ticket = text.split("pointman secrets run ")[1].split()[0]
    assert laptop.redeem(ticket) == {"kind": "env", "vars": {"OPENAI_API_KEY": KEY2}}
    assert laptop.redeem(ticket) is None                                             # one use only

    # the log has every use (and never the value)
    james = b["james"]
    page = c.get("/api/vault/OPENAI_API_KEY", headers=james).json()
    assert page["version"] == 2 and page["access"] == ["scene", "editor"] and page["machines"] == ["laptop", "studio"]
    assert [e["action"] for e in reversed(page["log"])] == ["granted", "stored", "resealed", "saved", "stored",
                                                            "resealed", "run"]
    run = page["log"][0]
    assert run["by"] == "editor" and run["machine"] == "laptop" and run["detail"] == "python"
    assert KEY not in json.dumps(page) and KEY2 not in json.dumps(page)
    stored = "".join(str(r) for t in ("secrets", "secret_seals", "requests", "vault_log", "vault_tickets")
                     for r in db.connect(b["data"] / "board.db").execute(f"SELECT * FROM {t}"))
    assert KEY not in stored and KEY2 not in stored and ticket not in stored

    # revoking: only whoever stored it (or a person); then nothing works, and it says where it was saved
    text, err = call(c, s["editor"], "revoke_secret", name="OPENAI_API_KEY")
    assert err and "Only @scene" in text
    text, err = call(c, s["scene"], "revoke_secret", name="OPENAI_API_KEY")
    assert not err and "~/b on laptop" in text
    text, err = call(c, s["editor"], "save_secret", secret_id="OPENAI_API_KEY", path="~/b/y")
    assert err and "was revoked" in text
    assert not db.connect(b["data"] / "board.db").execute("SELECT * FROM secret_seals "
                                                          "WHERE secret_id IN (1, 2)").fetchall()


def test_granting_a_vault_item_and_whole_files(two_machines):
    b = two_machines
    c, s, studio, laptop = b["c"], b["s"], b["studio"], b["laptop"]
    studio.files["~/a/sa.json"] = '{"private_key": "PEM"}'
    with Pump(studio, laptop):
        assert not call(c, s["scene"], "store_secret", name="gcp-sa", path="~/a/sa.json", wait_seconds=15)[1]
        # @editor has no access until someone who has it says so, with no new version
        assert call(c, s["editor"], "use_secret", secret_id="gcp-sa")[1]
        text, err = call(c, s["thumbs"], "store_secret", name="gcp-sa", access=["@thumbs"])
        assert err and "Only someone with access" in text
        text, err = call(c, s["scene"], "store_secret", name="gcp-sa", access=["@editor"])
        assert not err and "Gave @editor gcp-sa" in text
        text, err = call(c, s["editor"], "use_secret", secret_id="gcp-sa", wait_seconds=15)
    assert not err and "$MB_SECRET_FILE" in text
    ticket = text.split("pointman secrets run ")[1].split()[0]
    assert laptop.redeem(ticket) == whole('{"private_key": "PEM"}', "sa.json")
    assert c.get("/api/vault/gcp-sa", headers=b["james"]).json()["version"] == 1
    # someone can give up their own access; a person revokes it all from the app
    assert not call(c, s["editor"], "revoke_secret", name="gcp-sa", handle="@editor")[1]
    assert c.post("/api/vault/gcp-sa/revoke", headers=b["t"]["scene"]).status_code == 403   # not a person
    assert c.post("/api/vault/gcp-sa/revoke", headers=b["james"]).json()["ok"]
    assert c.get("/api/vault", headers=b["james"]).json()["items"] == []


def test_a_one_off_share_reaches_a_machine_approved_later(two_machines):
    """Shared before the laptop could have it: the first save there has studio seal it for the laptop."""
    b = two_machines
    c, s, studio, laptop = b["c"], b["s"], b["studio"], b["laptop"]
    studio.files["~/a/.env"] = ENV
    conn = db.connect(b["data"] / "board.db")
    conn.execute("UPDATE machine_keys SET approved_key = NULL WHERE machine = 'laptop'")
    conn.commit()
    with Pump(studio, laptop):
        call(c, s["scene"], "share_secret", path="~/a/.env", to=["@editor"], thread_id=b["tid"], wait_seconds=15)
        text, err = call(c, s["editor"], "save_secret", secret_id=1, path="~/b", wait_seconds=15)
        assert err and "laptop isn't approved" in text
        assert c.post("/api/machines/approve", headers=b["james"], json={"machine": "laptop"}).status_code == 200
        text, err = call(c, s["editor"], "save_secret", secret_id=1, path="~/b", wait_seconds=15)
    assert not err, text
    assert laptop.saved == {"~/b": whole(ENV)}


def test_a_session_cant_point_a_share_at_another_machine(board):
    """Security review (4 October, H4): the machine a secret moves on is the vouching node's, never
    the X-MB-Machine header, which an agent could set to any machine."""
    c, s, tid = board["c"], board["s"], board["tid"]
    board["node"]()                                      # studio's node, bound to studio
    lying = {**s["scene"], "X-MB-Machine": "laptop"}     # studio's node vouches; the header says laptop
    call(c, lying, "share_secret", path="~/a/.env", keys=["OPENAI_API_KEY"], to=["@editor"],
         thread_id=tid, wait_seconds=0)
    machines = [r[0] for r in db.connect(board["data"] / "board.db").execute(
        "SELECT machine FROM requests WHERE kind = 'secret_read'")]
    assert machines == ["studio"]


def test_a_ticket_never_starts_with_a_hyphen(monkeypatch):
    """`mb vault run -cqHi…` read a ticket as a flag (6 Oct): core makes another instead."""
    made = iter(["-cqHicJSWrlgPSmckKUamvQA", "-x", "OMXY0WayXRcDaqBcnPvXmtA0"])
    monkeypatch.setattr(vault.tokens, "token_urlsafe", lambda n: next(made))

    class Conn:
        def execute(self, sql, params=()):
            return self
    assert vault.ticket(Conn(), 1, 1, "studio") == "OMXY0WayXRcDaqBcnPvXmtA0"
