"""Secrets (share_secret, save_secret): the Mac reads a file, seals it for the machines that may
open it, and writes it for a recipient's session, and no agent (nor the board) ever sees a value."""

import json
import os
import stat
import subprocess
import threading

import pytest
from fastapi.testclient import TestClient

from messageboard.agent import config as agent_config
from messageboard.agent import vault
from messageboard.agent.config import AgentConfig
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
        as_session[h] = {**t[h], "X-MB-Session": f"S{n}", "X-MB-Machine": "studio"}
    (tmp_path / "home" / "a").mkdir(parents=True)
    (tmp_path / "home" / "b").mkdir()

    def agent(name="studio"):
        cfg = AgentConfig(server="http://test", token=mac["Authorization"].split()[1], root=tmp_path / "youtube",
                          name=name, stable_seconds=0, resolve=False, min_free_gb=0)
        (tmp_path / "youtube").mkdir(exist_ok=True)
        a = daemon.Agent(cfg, since=0)
        tc = TestClient(app)
        tc.headers.update(a.client.http.headers)
        a.client.http = tc
        a.client_name = "mac"
        a.setup_secrets()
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
    conn = __import__("sqlite3").connect(board["data"] / "board.db")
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
    assert err and "can't tell which Mac" in text
    text, err = call(c, board["james"], "share_secret", path=str(home / "a" / ".env"), to=["@editor"],
                     thread_id=tid, wait_seconds=0)
    assert err and "can't tell which Mac" in text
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
    conn = __import__("sqlite3").connect(board["data"] / "board.db")
    conn.execute("UPDATE secrets SET expires_at = 0")
    conn.commit()
    text, err = call(c, s["editor"], "save_secret", secret_id=1, path=str(home / "b" / "y"))
    assert err and "expired" in text


def test_secret_requests_are_for_their_machine_alone(board):
    c, s, home, tid = board["c"], board["s"], board["home"], board["tid"]
    studio = board["agent"]()
    _env(home / "a" / ".env")
    call(c, s["scene"], "share_secret", path=str(home / "a" / ".env"), to=["@editor"], thread_id=tid, wait_seconds=0)
    # another Mac agent doesn't pick it up (and can't take over studio's key)
    laptop = board["agent"]("laptop")
    laptop.poll_requests()
    assert c.get("/api/requests", params={"status": "queued"}, headers=board["mac"]).json()
    other = make_token(board["data"], "mac2", "agent")
    r = c.put("/api/agent/machine-key", headers=other, json={"machine": "studio", "public_key": "AAAA"})
    assert r.status_code == 409
    studio.poll_requests()
    assert not c.get("/api/requests", params={"status": "queued"}, headers=board["mac"]).json()
    assert c.get("/api/agent/secrets/1/seal", params={"machine": "laptop"}, headers=board["mac"]).status_code == 404
    assert os.path.exists(home / "a" / ".env")
