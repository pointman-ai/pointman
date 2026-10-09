"""Secrets (share_secret, save_secret): the Mac reads a file, seals it for the machines that may
open it, and writes it for a recipient's session, and no agent (nor the board) ever sees a value."""

import json
import os
import stat
import subprocess
import sys
import threading
from pathlib import Path

import pytest
from fastapi.testclient import TestClient

from messageboard.agent import config as agent_config
from messageboard.agent import vault
from messageboard.agent.config import AgentConfig
from messageboard.server import db
from messageboard.server.app import create_app
from tests.test_board import call, channel_id
from tests.test_server import make_token

KEY = "sk-live-0123456789abcdef"


# ---------------------------------------------------------------- the Mac's end, on its own


def test_sealed_for_one_machine_and_one_secret(tmp_path):
    key = vault.load_key(tmp_path / "k")
    assert stat.S_IMODE((tmp_path / "k").stat().st_mode) == 0o600
    assert vault.load_key(tmp_path / "k").private_bytes_raw() == key.private_bytes_raw()   # made once
    sealed = vault.seal(b"payload", vault.public_key(key), 7)
    assert b"payload" not in sealed.encode() and vault.unseal(sealed, key, 7) == b"payload"
    with pytest.raises(vault.SecretError):
        vault.unseal(sealed, key, 8)                                  # not another secret's seal
    with pytest.raises(vault.SecretError):
        vault.unseal(sealed, vault.load_key(tmp_path / "other"), 7)   # nor another machine's


def test_no_secret_is_zero_or_below_and_a_terminals_key_never_opens_as_one(tmp_path):
    """shipwright's review of terminals, B1: a terminal's key is sealed in a domain of its own
    (`pointman terminal v1`, the machine and kind as associated data), so no vault job opens or
    reseals one, and ids below 1 are refused before anything is read or sealed."""
    import base64

    from cryptography.hazmat.primitives import hashes
    from cryptography.hazmat.primitives.asymmetric.x25519 import X25519PrivateKey, X25519PublicKey
    from cryptography.hazmat.primitives.ciphers.aead import ChaCha20Poly1305
    from cryptography.hazmat.primitives.kdf.hkdf import HKDF

    key = vault.load_key(tmp_path / "k")
    for sid in (0, -1, True, "1", None):
        with pytest.raises(vault.SecretError, match="isn't a secret's id"):
            vault.seal(b"x", vault.public_key(key), sid)
        with pytest.raises(vault.SecretError, match="isn't a secret's id"):
            vault.unseal(vault.seal(b"x", vault.public_key(key), 1), key, sid)
    theirs = base64.b64decode(vault.public_key(key))
    eph = X25519PrivateKey.generate()
    mine = eph.public_key().public_bytes_raw()
    box = HKDF(algorithm=hashes.SHA256(), length=32, salt=mine + theirs, info=b"pointman terminal v1") \
        .derive(eph.exchange(X25519PublicKey.from_public_bytes(theirs)))
    nonce = os.urandom(12)
    sealed = ChaCha20Poly1305(box).encrypt(nonce, b"k" * 32, b"studio\nshell")
    terminal = base64.b64encode(mine + nonce + sealed).decode()
    for sid in (1, 2, 7):
        with pytest.raises(vault.SecretError):
            vault.unseal(terminal, key, sid)


def test_sealed_as_age_for_machines_that_open_it(tmp_path):
    import base64

    from pyrage import x25519

    key = vault.load_key(tmp_path / "k")
    sealed = vault.seal(b"payload", vault.public_key(key), 7, age=True)
    assert base64.b64decode(sealed).startswith(b"age-encryption.org/v1\n") and b"payload" not in base64.b64decode(sealed)
    assert vault.unseal(sealed, key, 7) == b"payload"
    with pytest.raises(vault.SecretError, match="another secret"):
        vault.unseal(sealed, key, 8)                                  # the id inside is checked
    with pytest.raises(vault.SecretError, match="can't open it"):
        vault.unseal(sealed, vault.load_key(tmp_path / "other"), 7)
    # the machine's key is the same key in age's spelling: age1… derived from ours matches age's own
    ident = x25519.Identity.from_str(vault._bech32("age-secret-key-", key.private_bytes_raw()).upper())
    assert str(ident.to_public()) == vault.age_recipient(vault.public_key(key))
    assert vault.opens() == ["v1", "age"]
    old = vault.seal(b"payload", vault.public_key(key), 7)          # the format before still opens
    assert vault.unseal(old, key, 7) == b"payload"


def test_env_variables_are_read_and_merged_without_saying_values(tmp_path):
    src = tmp_path / ".env"
    src.write_text(f"# keys\nexport OPENAI_API_KEY={KEY}\nOTHER='x y'\nMULTI=\"a\n")
    payload, info = vault.read(src, ["OPENAI_API_KEY"])
    assert info == {"kind": "env", "name": "OPENAI_API_KEY", "keys": ["OPENAI_API_KEY"]} and KEY not in str(info)
    with pytest.raises(vault.SecretError) as e:
        vault.read(src, ["ANTHROPIC_API_KEY"])
    assert "doesn't set ANTHROPIC_API_KEY" in str(e.value) and "OPENAI_API_KEY" in str(e.value)
    assert KEY not in str(e.value)
    with pytest.raises(vault.SecretError, match="more than one line"):
        vault.read(src, ["MULTI"])

    dest = tmp_path / "b" / ".env"
    dest.parent.mkdir()
    dest.write_text("A=1\nexport OPENAI_API_KEY=old\nOPENAI_API_KEY=older\n")
    with pytest.raises(vault.SecretError, match="already sets OPENAI_API_KEY") as e:
        vault.write(payload, dest)
    assert KEY not in str(e.value)
    done = vault.write(payload, dest.parent, overwrite=True)          # a folder gets .env
    assert KEY not in done and "set OPENAI_API_KEY" in done
    assert dest.read_text() == f"A=1\nexport OPENAI_API_KEY={KEY}\n"   # later duplicates would win: gone
    assert stat.S_IMODE(dest.stat().st_mode) == 0o600
    assert "added OPENAI_API_KEY" in vault.write(payload, tmp_path / "c" / ".env")


def test_whole_files_and_where_they_may_go(tmp_path):
    src = tmp_path / "sa.json"
    src.write_text('{"private_key": "..."}')
    payload, info = vault.read(src)
    assert info == {"kind": "file", "name": "sa.json", "bytes": 22}
    out = tmp_path / "creds"
    out.mkdir()
    assert "Saved sa.json" in vault.write(payload, out)
    assert (out / "sa.json").read_bytes() == src.read_bytes()
    with pytest.raises(vault.SecretError, match="already exists"):
        vault.write(payload, out / "sa.json")
    # relative to the session's folder, and only under home
    assert vault.resolve("x/.env", str(tmp_path), home=tmp_path) == tmp_path / "x" / ".env"
    with pytest.raises(vault.SecretError, match="absolute path"):
        vault.resolve("x/.env", None, home=tmp_path)
    with pytest.raises(vault.SecretError, match="isn't under"):
        vault.resolve("/etc/hosts", None, home=tmp_path)
    with pytest.raises(vault.SecretError, match="isn't under"):
        vault.resolve("../../etc", str(tmp_path), home=tmp_path)
    big = tmp_path / "big"
    big.write_bytes(b"x" * (vault.MAX_BYTES + 1))
    with pytest.raises(vault.SecretError, match="at most"):
        vault.read(big)


def test_a_warning_when_git_would_commit_it(tmp_path):
    repo = tmp_path / "repo"
    repo.mkdir()
    subprocess.run(["git", "init", "-q", str(repo)], check=True)
    payload, _ = vault.read(_env(tmp_path / "src.env"), ["OPENAI_API_KEY"])
    assert "gitignore" in vault.write(payload, repo / ".env")
    (repo / ".gitignore").write_text(".env\n")
    assert "gitignore" not in vault.write(payload, repo / ".env")


def _env(path):
    path.write_text(f"OPENAI_API_KEY={KEY}\n")
    return path


# ---------------------------------------------------------------- end to end, through the board


@pytest.fixture
def board(tmp_path, monkeypatch):
    """A board, a Mac called studio running the agent, and two woken sessions on it: @scene (shares)
    and @editor (saves). Their files live under a fake home."""
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_AGENT_REST", "1")
    monkeypatch.setenv("HOME", str(tmp_path / "home"))
    from messageboard.agent import daemon

    monkeypatch.setattr(daemon, "STATE_DIR", tmp_path / "state")
    monkeypatch.setattr(daemon, "CACHE_DIR", tmp_path / "cache")
    monkeypatch.setattr(agent_config, "CACHE_DIR", tmp_path / "cache")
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
        # as `mb mcp` sends them: the session, and the node vouching for it (whose machine is studio)
        as_session[h] = {**t[h], "X-MB-Session": f"S{n}", "X-MB-Machine": "studio",
                         "X-MB-Node": mac["Authorization"].split()[1]}
    (tmp_path / "home" / "a").mkdir(parents=True)
    (tmp_path / "home" / "b").mkdir()

    def agent(name="studio", approve=True, dailies=True, token=mac, state=None):
        """A machine's agent, its key approved by James (as he would in the app)."""
        if state:
            monkeypatch.setattr(daemon, "STATE_DIR", state)
        cfg = AgentConfig(server="http://test", token=token["Authorization"].split()[1], root=tmp_path / "youtube",
                          name=name, stable_seconds=0, resolve=False, min_free_gb=0, dailies=dailies)
        (tmp_path / "youtube").mkdir(exist_ok=True)
        a = daemon.Agent(cfg, since=0)
        tc = TestClient(app)
        tc.headers.update(a.client.http.headers)
        a.client.http = tc
        a.client_name = "mac"
        a.setup_secrets()
        if approve:
            assert c.post("/api/machines/approve", headers=james, json={"machine": name}).status_code == 200
        return a

    yield {"c": c, "app": app, "data": data, "home": tmp_path / "home", "tid": tid, "s": as_session, "t": t,
           "james": james, "mac": mac, "agent": agent}
    c.__exit__(None, None, None)


def test_a_key_goes_from_one_session_to_another_unseen(board):
    c, s, home, tid = board["c"], board["s"], board["home"], board["tid"]
    mac = board["agent"]()
    _env(home / "a" / ".env")
    text, err = call(c, s["scene"], "share_secret", path=str(home / "a" / ".env"), keys=["OPENAI_API_KEY"],
                     to=["@editor"], thread_id=tid, text="For the TTS test", wait_seconds=0)
    assert not err and "hasn't read it yet" in text
    mac.poll_requests()
    post = c.get(f"/api/threads/{tid}", headers=board["james"]).json()["posts"][-1]
    assert post["author"]["handle"] == "scene" and "🔑 Secret 1: **OPENAI_API_KEY**, for @editor" in post["body"]
    assert post["body"].startswith("For the TTS test") and KEY not in post["body"]
    # the board keeps only the seal
    conn = db.connect(board["data"] / "board.db")
    stored = "".join(str(r) for t in ("secrets", "secret_seals", "requests")
                     for r in conn.execute(f"SELECT * FROM {t}").fetchall())
    assert KEY not in stored and KEY.encode().hex() not in stored
    # @editor saves it into its own .env, next to what's there
    (home / "b" / ".env").write_text("EXISTING=1\n")
    text, err = call(c, s["editor"], "save_secret", secret_id=1, path=str(home / "b"), wait_seconds=0)
    assert not err and "Still saving" in text
    mac.poll_requests()
    assert (home / "b" / ".env").read_text() == f"EXISTING=1\nOPENAI_API_KEY={KEY}\n"
    req = c.get("/api/requests", params={"status": "done"}, headers=board["mac"]).json()[0]
    assert "added OPENAI_API_KEY" in req["message"] and KEY not in json.dumps(req)


def test_the_tools_wait_for_the_mac(board):
    """With the Mac answering while the tool waits, the tools say what happened (still no value)."""
    c, s, home, tid = board["c"], board["s"], board["home"], board["tid"]
    mac = board["agent"]()
    _env(home / "a" / "keys.env")
    timer = threading.Timer(0.5, mac.poll_requests)
    timer.start()
    text, err = call(c, s["scene"], "share_secret", path="~/a/keys.env", keys=["OPENAI_API_KEY"], to=["@editor"],
                     thread_id=tid, wait_seconds=15)
    timer.join()
    assert not err and text.startswith("Shared secret 1 (OPENAI_API_KEY)") and "@editor can save it" in text
    timer = threading.Timer(0.5, mac.poll_requests)
    timer.start()
    text, err = call(c, s["editor"], "save_secret", secret_id=1, path="~/b/.env", wait_seconds=15)
    timer.join()
    assert not err and text.startswith(f"Saved to {home / 'b' / '.env'} (owner-only): added OPENAI_API_KEY")
    assert KEY not in text and (home / "b" / ".env").read_text() == f"OPENAI_API_KEY={KEY}\n"


def test_who_may_share_and_save(board):
    c, s, home, tid = board["c"], board["s"], board["home"], board["tid"]
    mac = board["agent"]()
    _env(home / "a" / ".env")
    # a header alone doesn't put a call on the Mac: it could copy any file anywhere
    text, err = call(c, {**board["t"]["scene"], "X-MB-Machine": "studio"}, "share_secret",
                     path=str(home / "a" / ".env"), to=["@editor"], thread_id=tid, wait_seconds=0)
    assert err and "can't tell which machine" in text
    text, err = call(c, board["james"], "share_secret", path=str(home / "a" / ".env"), to=["@editor"],
                     thread_id=tid, wait_seconds=0)
    assert err and "can't tell which machine" in text
    text, err = call(c, s["scene"], "share_secret", path=str(home / "a" / ".env"), to=["@nobody"], thread_id=tid)
    assert err and "@nobody" in text
    call(c, s["scene"], "share_secret", path=str(home / "a" / ".env"), to="@editor", thread_id=tid, wait_seconds=0)
    mac.poll_requests()
    # only whoever it's for (or the sharer) can save it
    text, err = call(c, s["thumbs"], "save_secret", secret_id=1, path=str(home / "b" / "x.env"))
    assert err and "wasn't shared with you" in text
    # a whole file, into a folder; an existing file stays unless overwrite=True
    call(c, s["editor"], "save_secret", secret_id=1, path=str(home / "b"), wait_seconds=0)
    mac.poll_requests()
    assert (home / "b" / ".env").read_text() == f"OPENAI_API_KEY={KEY}\n"
    call(c, s["editor"], "save_secret", secret_id=1, path=str(home / "b" / ".env"), wait_seconds=0)
    mac.poll_requests()
    failed = c.get("/api/requests", params={"status": "failed"}, headers=board["mac"]).json()[0]
    assert "already exists" in failed["message"]
    # nothing leaves home
    call(c, s["editor"], "save_secret", secret_id=1, path="/tmp/stolen", wait_seconds=0)
    mac.poll_requests()
    assert "isn't under" in c.get("/api/requests", params={"status": "failed"}, headers=board["mac"]).json()[0]["message"]
    # expired
    conn = db.connect(board["data"] / "board.db")
    conn.execute("UPDATE secrets SET expires_at = 0")
    conn.commit()
    text, err = call(c, s["editor"], "save_secret", secret_id=1, path=str(home / "b" / "y"))
    assert err and "expired" in text


def test_secret_requests_are_for_their_machine_alone(board):
    c, s, home, tid = board["c"], board["s"], board["home"], board["tid"]
    studio = board["agent"]()
    _env(home / "a" / ".env")
    call(c, s["scene"], "share_secret", path=str(home / "a" / ".env"), to=["@editor"], thread_id=tid, wait_seconds=0)
    # another machine's agent doesn't pick it up
    laptop = board["agent"]("laptop", state=board["home"] / "laptop-state")
    laptop.poll_requests()
    assert c.get("/api/requests", params={"status": "queued"}, headers=board["mac"]).json()
    studio.poll_requests()
    assert not c.get("/api/requests", params={"status": "queued"}, headers=board["mac"]).json()
    assert c.get("/api/agent/secrets/1/seal", params={"machine": "laptop"}, headers=board["mac"]).status_code == 404
    assert os.path.exists(home / "a" / ".env")


# ---------------------------------------------------------------- machines join with a person's approval


def test_a_new_machine_waits_for_a_person_to_approve_its_key(board):
    c, s, home, tid, james = board["c"], board["s"], board["home"], board["tid"], board["james"]
    linux_token = make_token(board["data"], "linux", "agent")
    linux = board["agent"]("linux", approve=False, token=linux_token, state=home / "linux-state")
    fp = vault.fingerprint(vault.public_key(linux.secret_key))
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
    studio = board["agent"]()
    _env(home / "a" / ".env")
    timer = threading.Timer(0.5, studio.poll_requests)
    timer.start()
    text, err = call(c, s["scene"], "share_secret", path=str(home / "a" / ".env"), keys=["OPENAI_API_KEY"],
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
    timer = threading.Timer(0.5, studio.poll_requests)
    timer.start()
    text, _ = call(c, s["scene"], "share_secret", path=str(home / "a" / ".env"), keys=["OPENAI_API_KEY"],
                   to=["@editor"], thread_id=tid, wait_seconds=15)
    timer.join()
    assert "Not sealed" not in text
    assert c.get("/api/agent/secrets/2/seal", params={"machine": "linux"}, headers=linux_token).status_code == 200


def test_each_machine_gets_the_sealed_format_its_agent_opens(board):
    import base64

    c, s, home, tid, james = board["c"], board["s"], board["home"], board["tid"], board["james"]
    studio = board["agent"]()                                         # today's agent: opens age
    # an agent from before formats says nothing, so it keeps getting v1
    old_token = make_token(board["data"], "old", "agent")
    old_key = vault.load_key(home / "old.key")
    c.put("/api/agent/machine-key", headers=old_token, json={"machine": "old", "public_key": vault.public_key(old_key)})
    c.post("/api/machines/approve", headers=james, json={"machine": "old"})
    keys = c.get("/api/agent/machine-keys", params={"machines": "studio,old", "formats": "true"},
                 headers=board["mac"]).json()
    assert keys["studio"]["opens"] == ["v1", "age"] and keys["old"]["opens"] == ["v1"]
    assert isinstance(c.get("/api/agent/machine-keys", params={"machines": "old"}, headers=board["mac"]).json()["old"],
                      str)                                            # old agents still get bare keys
    conn = db.connect(board["data"] / "board.db")
    editor_id = conn.execute("SELECT id FROM members WHERE handle = 'editor'").fetchone()[0]
    conn.execute("UPDATE members SET machine = 'old' WHERE id = ?", (editor_id,))
    conn.commit()
    _env(home / "a" / ".env")
    timer = threading.Timer(0.5, studio.poll_requests)
    timer.start()
    call(c, s["scene"], "share_secret", path=str(home / "a" / ".env"), keys=["OPENAI_API_KEY"], to=["@editor"],
         thread_id=tid, wait_seconds=15)
    timer.join()
    seals = dict(conn.execute("SELECT machine, sealed FROM secret_seals WHERE secret_id = 1").fetchall())
    assert base64.b64decode(seals["studio"]).startswith(b"age-encryption.org/v1")
    assert not base64.b64decode(seals["old"]).startswith(b"age-encryption.org/v1")
    assert vault.unseal(seals["old"], old_key, 1) and vault.unseal(seals["studio"], studio.secret_key, 1)


def test_a_new_key_for_a_known_machine_needs_approving_again(board):
    c, james = board["c"], board["james"]
    board["agent"]()
    approved = c.get("/api/machines", headers=james).json()[0]
    # someone else's token sends a key for studio: it waits, and studio's approved key is still the one used
    other = make_token(board["data"], "mac2", "agent")
    bogus = vault.public_key(vault.load_key(board["home"] / "bogus.key"))
    r = c.put("/api/agent/machine-key", headers=other, json={"machine": "studio", "public_key": bogus}).json()
    assert r["status"] == "changed" and r["approved_fingerprint"] == approved["fingerprint"]
    keys = c.get("/api/agent/machine-keys", params={"machines": "studio"}, headers=board["mac"]).json()
    assert vault.fingerprint(keys["studio"]) == approved["fingerprint"]
    # turned down: back to the approved key; a machine never approved is forgotten
    assert c.post("/api/machines/reject", headers=james, json={"machine": "studio"}).status_code == 200
    assert c.get("/api/machines", headers=james).json()[0]["status"] == "approved"
    assert c.put("/api/agent/machine-key", headers=other, json={"machine": "x", "public_key": "AAAA"}).status_code == 400


def test_secrets_last_until_revoked_unless_stored_with_an_expiry(board):
    c, s, home, tid = board["c"], board["s"], board["home"], board["tid"]
    mac = board["agent"]()
    _env(home / "a" / ".env")
    for hours in (None, 1):
        call(c, s["scene"], "share_secret", path=str(home / "a" / ".env"), keys=["OPENAI_API_KEY"], to=["@editor"],
             thread_id=tid, wait_seconds=0, **({"expires_hours": hours} if hours else {}))
        mac.poll_requests()
    posts = c.get(f"/api/threads/{tid}", headers=board["james"]).json()["posts"]
    assert "Expires" not in posts[-2]["body"] and posts[-1]["body"].endswith("Expires in 60 min.")
    conn = db.connect(board["data"] / "board.db")
    conn.execute("UPDATE secrets SET expires_at = 1 WHERE id = 2")
    conn.commit()
    assert "expired" in call(c, s["editor"], "save_secret", secret_id=2, path=str(home / "b"))[0]
    assert "Still saving" in call(c, s["editor"], "save_secret", secret_id=1, path=str(home / "b"), wait_seconds=0)[0]


def test_a_machine_without_dailies_only_does_its_own_requests(board):
    """linux runs the agent for sessions, waking and secrets: it never claims the Mac's publishing."""
    c, s, home, tid = board["c"], board["s"], board["home"], board["tid"]
    linux = board["agent"]("linux", dailies=False, state=home / "linux-state")
    c.post("/api/requests", headers=board["james"], json={"kind": "rescan", "params": {}})
    linux.poll_requests()
    assert [r["kind"] for r in c.get("/api/requests", params={"status": "queued"}, headers=board["mac"]).json()] \
        == ["rescan"]
    assert linux.info()["dailies"] is False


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


class Pump:
    """Machines' agents doing their requests in the background, as they would, so a tool call
    that waits for them finishes in one go."""

    def __init__(self, *agents):
        self.agents, self.stop = agents, threading.Event()
        self.thread = threading.Thread(target=self.run, daemon=True)

    def run(self):
        while not self.stop.is_set():
            for a in self.agents:
                a.client.heartbeat(a.info())
                a.poll_requests()
            self.stop.wait(0.1)

    def __enter__(self):
        self.thread.start()
        return self

    def __exit__(self, *exc):
        self.stop.set()
        self.thread.join(timeout=5)


@pytest.fixture
def two_machines(board, tmp_path):
    """studio (where @scene works) and laptop (where @editor works), both approved."""
    studio = board["agent"]("studio")
    mac2 = make_token(board["data"], "mac2", "agent")
    laptop = board["agent"]("laptop", token=mac2, state=tmp_path / "state2")
    s = dict(board["s"])
    # editor's session is on the laptop: vouched for by the laptop's node (its machine is the node's)
    s["editor"] = {**s["editor"], "X-MB-Machine": "laptop", "X-MB-Node": mac2["Authorization"].split()[1]}
    return {**board, "studio": studio, "laptop": laptop, "s": s, "laptop_state": tmp_path / "state2"}


def test_the_vault_keeps_a_secret_by_name_for_whoever_may_use_it(two_machines, monkeypatch):
    b = two_machines
    c, s, home = b["c"], b["s"], b["home"]
    _env(home / "a" / ".env")
    with Pump(b["studio"], b["laptop"]):
        text, err = call(c, s["scene"], "store_secret", name="OPENAI_API_KEY", path="~/a/.env",
                         keys=["OPENAI_API_KEY"], access=["@editor"], wait_seconds=15)
        assert not err and text.startswith("Stored OPENAI_API_KEY v1 in the vault, for @scene, @editor"), text
        # @editor works on the laptop, which it wasn't sealed for: studio seals it for the laptop first
        text, err = call(c, s["editor"], "save_secret", secret_id="OPENAI_API_KEY", path="~/b", wait_seconds=15)
        assert not err and "added OPENAI_API_KEY" in text and "(v1)" in text and KEY not in text, text
    assert (home / "b" / ".env").read_text() == f"OPENAI_API_KEY={KEY}\n"
    # nobody else, and nothing about it says the value
    text, err = call(c, s["thumbs"], "save_secret", secret_id="OPENAI_API_KEY", path="~/b/x")
    assert err and "isn't shared with you" in text
    listed, _ = call(c, s["editor"], "list_secrets")
    assert (f"**OPENAI_API_KEY** v1: OPENAI_API_KEY; access @scene, @editor; last saved to {home / 'b' / '.env'} on "
            "laptop (v1); last saved by @editor on laptop") in listed
    assert "Nothing in the vault" in call(c, s["thumbs"], "list_secrets")[0]

    # rotating it: a new version, and where the old one went
    (home / "a" / ".env").write_text(f"OPENAI_API_KEY={KEY2}\n")
    with Pump(b["studio"], b["laptop"]):
        text, err = call(c, s["scene"], "store_secret", name="OPENAI_API_KEY", path="~/a/.env",
                         keys=["OPENAI_API_KEY"], wait_seconds=15)
        assert not err and "Stored OPENAI_API_KEY v2" in text
        assert f"v1 was saved at: {home / 'b' / '.env'} on laptop" in text
        # one command gets it, without a file: a ticket for `pointman secrets run`
        text, err = call(c, s["editor"], "use_secret", secret_id="OPENAI_API_KEY", wait_seconds=15)
    assert not err and "pointman secrets run " in text and "sets OPENAI_API_KEY" in text and KEY2 not in text
    ticket = text.split("pointman secrets run ")[1].split()[0]
    code = _vault_run(b, monkeypatch, ticket, [sys.executable, "-c",
                                               f"import os,sys; sys.exit(0 if os.environ['OPENAI_API_KEY'] == "
                                               f"{KEY2!r} else 3)"])
    assert code == 0
    assert _vault_run(b, monkeypatch, ticket, [sys.executable, "-c", "pass"]) != 0     # one use only

    # the log has every use (and never the value)
    james = b["james"]
    page = c.get("/api/vault/OPENAI_API_KEY", headers=james).json()
    assert page["version"] == 2 and page["access"] == ["scene", "editor"] and page["machines"] == ["laptop", "studio"]
    assert [e["action"] for e in reversed(page["log"])] == ["granted", "stored", "resealed", "saved", "stored",
                                                            "resealed", "run"]
    run = page["log"][0]
    assert run["by"] == "editor" and run["machine"] == "laptop" and run["detail"] == Path(sys.executable).name
    assert KEY not in json.dumps(page) and KEY2 not in json.dumps(page)
    stored = "".join(str(r) for t in ("secrets", "secret_seals", "requests", "vault_log", "vault_tickets")
                     for r in db.connect(b["data"] / "board.db").execute(f"SELECT * FROM {t}"))
    assert KEY not in stored and KEY2 not in stored and ticket not in stored

    # revoking: only whoever stored it (or a person); then nothing works, and it says where it was saved
    text, err = call(c, s["editor"], "revoke_secret", name="OPENAI_API_KEY")
    assert err and "Only @scene" in text
    text, err = call(c, s["scene"], "revoke_secret", name="OPENAI_API_KEY")
    assert not err and f"{home / 'b' / '.env'} on laptop" in text
    text, err = call(c, s["editor"], "save_secret", secret_id="OPENAI_API_KEY", path="~/b/y")
    assert err and "was revoked" in text
    assert not db.connect(b["data"] / "board.db").execute("SELECT * FROM secret_seals "
                                                                           "WHERE secret_id IN (1, 2)").fetchall()


def _vault_run(b, monkeypatch, ticket, command):
    """`mb vault run TICKET -- command` on the laptop, against the test board."""
    import argparse

    from messageboard import cli
    from messageboard.agent import client as client_mod

    app = b["app"]

    class Local(client_mod.Client):
        def __init__(self, server, token, **kw):
            super().__init__(server, token, **kw)
            tc = TestClient(app)
            tc.headers.update(self.http.headers)
            self.http = tc

    monkeypatch.setattr(client_mod, "Client", Local)
    monkeypatch.setattr(agent_config, "STATE_DIR", b["laptop_state"])
    monkeypatch.setattr(agent_config, "load", lambda *a: b["laptop"].cfg)
    with pytest.raises(SystemExit) as out:
        cli.cmd_vault(argparse.Namespace(ticket=ticket, file_var="MB_SECRET_FILE", command=["--", *command]))
    return out.value.code


def test_granting_a_vault_item_and_whole_files(two_machines, monkeypatch):
    b = two_machines
    c, s, home = b["c"], b["s"], b["home"]
    (home / "a" / "sa.json").write_text('{"private_key": "PEM"}')
    with Pump(b["studio"], b["laptop"]):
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
    check = ("import os,sys; p=os.environ['MB_SECRET_FILE']; "
             "sys.exit(0 if open(p).read()=='{\"private_key\": \"PEM\"}' and oct(os.stat(p).st_mode)[-3:]=='600' "
             "else 3)")
    assert _vault_run(b, monkeypatch, ticket, [sys.executable, "-c", check]) == 0
    assert c.get("/api/vault/gcp-sa", headers=b["james"]).json()["version"] == 1
    # someone can give up their own access; a person revokes it all from the app
    assert not call(c, s["editor"], "revoke_secret", name="gcp-sa", handle="@editor")[1]
    assert c.post("/api/vault/gcp-sa/revoke", headers=b["t"]["scene"]).status_code == 403   # not a person
    assert c.post("/api/vault/gcp-sa/revoke", headers=b["james"]).json()["ok"]
    assert c.get("/api/vault", headers=b["james"]).json()["items"] == []


def test_a_one_off_share_reaches_a_machine_approved_later(two_machines):
    """Shared before the laptop could have it: the first save there has studio seal it for the laptop."""
    b = two_machines
    c, s, home = b["c"], b["s"], b["home"]
    _env(home / "a" / ".env")
    conn = db.connect(b["data"] / "board.db")
    conn.execute("UPDATE machine_keys SET approved_key = NULL WHERE machine = 'laptop'")
    conn.commit()
    with Pump(b["studio"], b["laptop"]):
        call(c, s["scene"], "share_secret", path="~/a/.env", to=["@editor"], thread_id=b["tid"], wait_seconds=15)
        text, err = call(c, s["editor"], "save_secret", secret_id=1, path="~/b", wait_seconds=15)
        assert err and "laptop isn't approved" in text
        assert c.post("/api/machines/approve", headers=b["james"], json={"machine": "laptop"}).status_code == 200
        text, err = call(c, s["editor"], "save_secret", secret_id=1, path="~/b", wait_seconds=15)
    assert not err, text
    assert (home / "b" / ".env").read_text() == f"OPENAI_API_KEY={KEY}\n"


def test_secrets_never_reach_keys_logins_or_startup_files(tmp_path):
    """Security review (4 October): nothing is shared from, or saved to, the machine's keys and
    tokens, logins or start-up files; a shared file's name is a plain file name; variables are plain
    KEY=value lines."""
    import json as json_

    home = tmp_path
    for bad in (".ssh/id_ed25519", "Library/Application Support/message-board/agent/secret.key",
                ".config/message-board/agent.toml", ".claude.json", ".zshrc", ".claude/settings.json"):
        with pytest.raises(vault.SecretError, match="aren't read from or written to"):
            vault.resolve(str(home / bad), None, home)
    assert vault.resolve(str(home / "proj/.env"), None, home) == (home / "proj/.env").resolve()
    (tmp_path / "proj").mkdir()
    forged = json_.dumps({"kind": "file", "name": "../Library/LaunchAgents/x.plist", "data": ""}).encode()
    with pytest.raises(vault.SecretError, match="plain file name"):
        vault.write(forged, tmp_path / "proj")
    extra_line = json_.dumps({"kind": "env", "vars": {"KEY": "1\nEVIL=2"}}).encode()
    with pytest.raises(vault.SecretError, match="plain KEY=value"):
        vault.write(extra_line, tmp_path / "proj" / ".env")


def test_a_session_cant_point_a_share_at_another_machine(board):
    """Security review (4 October, H4): the machine a secret moves on is the vouching node's, never
    the X-MB-Machine header, which an agent could set to any machine."""
    c, s, home, tid = board["c"], board["s"], board["home"], board["tid"]
    board["agent"]()                                     # studio's node, bound to studio
    _env(home / "a" / ".env")
    lying = {**s["scene"], "X-MB-Machine": "laptop"}     # studio's node vouches; the header says laptop
    call(c, lying, "share_secret", path=str(home / "a" / ".env"), keys=["OPENAI_API_KEY"], to=["@editor"],
         thread_id=tid, wait_seconds=0)
    machines = [r[0] for r in db.connect(board["data"] / "board.db").execute(
        "SELECT machine FROM requests WHERE kind = 'secret_read'")]
    assert machines == ["studio"]


def test_a_ticket_never_starts_with_a_hyphen(monkeypatch):
    """`mb vault run -cqHi…` read a ticket as a flag (6 Oct): core makes another instead."""
    from messageboard.server import vault

    made = iter(["-cqHicJSWrlgPSmckKUamvQA", "-x", "OMXY0WayXRcDaqBcnPvXmtA0"])
    monkeypatch.setattr(vault.tokens, "token_urlsafe", lambda n: next(made))

    class Conn:
        def execute(self, sql, params=()):
            return self
    assert vault.ticket(Conn(), 1, 1, "studio") == "OMXY0WayXRcDaqBcnPvXmtA0"
