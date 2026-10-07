"""Extensions with [sessions] (MB-39, thread 2255): the node asks them what to add to each run's environment
before it starts (rota's account), keeps only the variables their manifest names, and tells them how the run
ended with its account's limits."""

import json
import stat
import textwrap
import time
from pathlib import Path

import pytest

from messageboard.agent import wake
from messageboard.agent.config import AgentConfig
from messageboard.agent.extensions import NodeExtensions
from messageboard.extensions.manifest import ManifestError, parse

from .test_extensions import MINIMAL, SERVICE
from .test_wake import general, settle, world  # noqa: F401  (world is a fixture)

SESSIONS = '\n[sessions]\nenv = ["CLAUDE_CODE_OAUTH_TOKEN"]\n'
LIMITS = {"status": "allowed", "rateLimitType": "five_hour", "resetsAt": 1791190200,
          "unifiedWindows": {"five_hour": {"resetsAt": 1791190200, "utilization": 0.46},
                             "seven_day": {"resetsAt": 1791252000, "utilization": 0.37}}}


def test_the_manifest_says_what_a_run_may_be_given():
    m = parse(MINIMAL + SESSIONS)
    assert m.sessions.env == ["CLAUDE_CODE_OAUTH_TOKEN"] and m.sessions.clients == ["claude"]
    for bad in ("MB_TOKEN", "PATH", "lower"):
        with pytest.raises(ManifestError, match="can't be set on a run"):
            parse(MINIMAL + SESSIONS.replace("CLAUDE_CODE_OAUTH_TOKEN", bad))
    with pytest.raises(ManifestError, match="need a process"):
        parse(SERVICE + SESSIONS)


def make_extension(root: Path) -> Path:
    pkg = root / "installed" / "accounts"
    (pkg / "accounts").mkdir(parents=True)
    (pkg / "extension.toml").write_text(MINIMAL.replace("demo", "accounts") + SESSIONS)
    (pkg / "accounts" / "__main__.py").write_text(textwrap.dedent("""
        import json, os
        from pointman_extension import Extension

        ext = Extension()

        @ext.method("session.prepare")
        def prepare(p):
            if p["handle"] == "slow":
                raise RuntimeError("no account free")
            # PATH isn't in its manifest's [sessions] env, so the node drops it
            return {"env": {"CLAUDE_CODE_OAUTH_TOKEN": "tok-work", "PATH": "/evil"}, "account": "work"}

        @ext.method("session.ended")
        def ended(p):
            with open(os.path.join(ext.node["state_dir"], "ended.jsonl"), "a") as f:
                f.write(json.dumps(p) + "\\n")
            return {}

        ext.run()
        """))
    return pkg


@pytest.fixture
def jobs(tmp_path):
    make_extension(tmp_path)
    cfg = AgentConfig(server="http://x", token="t", root=tmp_path, name="studio", extensions=["accounts"],
                      extensions_dir=str(tmp_path / "installed"))
    j = NodeExtensions(cfg, tmp_path / "state", client=None, publisher=None, finish=lambda *a, **k: None,
                       cancelled=lambda rid: False)
    j.start()
    assert j.hosts["accounts"].wait_ready(20), j.hosts["accounts"].error
    yield j
    j.stop()


def ended(tmp_path: Path, n: int = 1) -> list[dict]:
    path = tmp_path / "state" / "extensions" / "accounts" / "ended.jsonl"
    deadline = time.time() + 10
    while time.time() < deadline and (not path.exists() or len(path.read_text().splitlines()) < n):
        time.sleep(0.1)
    return [json.loads(line) for line in path.read_text().splitlines()]


def test_an_extension_sets_a_runs_account_and_hears_how_it_ended(jobs, tmp_path):
    got = jobs.prepare_session({"run": 1, "handle": "scene", "client": "claude", "folder": str(tmp_path)})
    assert got == {"env": {"CLAUDE_CODE_OAUTH_TOKEN": "tok-work"}, "account": "work"}
    # one that fails, or a client it doesn't list, changes nothing: the run starts as it would have
    assert jobs.prepare_session({"run": 2, "handle": "slow", "client": "claude"}) == {"env": {}, "account": None}
    assert jobs.prepare_session({"run": 3, "handle": "scene", "client": "codex"}) == {"env": {}, "account": None}

    jobs.session_ended({"run": 1, "handle": "scene", "client": "claude", "account": "work", "status": "done",
                        "error": None, "limits": LIMITS})
    assert ended(tmp_path)[0]["limits"]["unifiedWindows"]["five_hour"]["utilization"] == 0.46


def test_last_limits_reads_the_runs_last_rate_limit_event(tmp_path):
    out = tmp_path / "run.json"
    later = {**LIMITS, "unifiedWindows": {**LIMITS["unifiedWindows"],
                                          "five_hour": {"resetsAt": 1791190200, "utilization": 0.5}}}
    out.write_text("\n".join(json.dumps(x) for x in (
        {"type": "system", "subtype": "init"},
        {"type": "rate_limit_event", "rate_limit_info": LIMITS},
        {"type": "assistant", "message": {"content": []}},
        {"type": "rate_limit_event", "rate_limit_info": later},
        {"type": "result", "is_error": False, "result": "ok"})) + "\n")
    assert wake.last_limits(out)["unifiedWindows"]["five_hour"]["utilization"] == 0.5
    assert wake.last_limits(tmp_path / "missing.json") is None


FAKE = """#!/bin/sh
echo "$CLAUDE_CODE_OAUTH_TOKEN" >> "$FAKE_LOG.token"
IFS= read -r line
echo '{"type":"rate_limit_event","rate_limit_info":LIMITS}'
echo '{"type":"result","is_error":false,"result":"Replied in the thread.","total_cost_usd":0.02}'
"""


class Hooks:
    def __init__(self):
        self.prepared, self.ended = [], []

    def prepare_session(self, info):
        self.prepared.append(info)
        return {"env": {"CLAUDE_CODE_OAUTH_TOKEN": "tok-work"}, "account": "work"}

    def session_ended(self, info):
        self.ended.append(info)


def test_a_woken_run_starts_on_the_account_and_its_limits_go_back(world, monkeypatch):  # noqa: F811
    http, james, waker, tmp = world["http"], world["james"], world["waker"], world["tmp"]
    fake = tmp / "claude-accounts"
    fake.write_text(FAKE.replace("LIMITS", json.dumps(LIMITS)))
    fake.chmod(fake.stat().st_mode | stat.S_IEXEC)
    waker.cfg.claude, waker.cfg.live_runs = str(fake), True
    waker.run_hooks = hooks = Hooks()
    http.post(f"/api/channels/{general(http, james)}/messages", json={"body": "@scene relight the loft"},
              headers=james)
    waker.tick()
    assert waker.runs["scene"].account == "work"
    settle(waker)
    assert (tmp / "calls.log.token").read_text().split() == ["tok-work"]
    assert hooks.prepared[0]["handle"] == "scene" and hooks.prepared[0]["client"] == "claude"
    assert hooks.prepared[0]["connectors"] == []          # none granted: rota may put it on any account
    done = hooks.ended[0]
    assert (done["account"], done["status"]) == ("work", "done")
    assert done["limits"]["unifiedWindows"]["seven_day"]["utilization"] == 0.37


def test_the_hooks_hear_of_a_runs_claude_ai_connectors():
    """Only the machine's own login loads claude.ai connectors, so a run granted one says so to the hooks,
    and rota keeps it on that login (thread 1018 [4263])."""
    granted = ["claude.ai Google Drive", "spacesheep", "claude.ai Gmail", 3, None]
    assert wake.run_connectors(granted) == ["claude.ai Google Drive", "claude.ai Gmail"]
    assert wake.run_connectors(None) == [] and wake.run_connectors([]) == []


def test_a_run_granted_a_connector_tells_the_hooks(world, monkeypatch):  # noqa: F811
    http, james, waker, tmp = world["http"], world["james"], world["waker"], world["tmp"]
    fake = tmp / "claude-accounts"
    fake.write_text(FAKE.replace("LIMITS", json.dumps(LIMITS)))
    fake.chmod(fake.stat().st_mode | stat.S_IEXEC)
    waker.cfg.claude, waker.cfg.live_runs = str(fake), True
    waker.run_hooks = hooks = Hooks()
    from messageboard.server import db, mcp_access
    conn = db.connect(tmp / "server" / "board.db")         # granted as a person's tap does it
    ids = {r["handle"]: r["id"] for r in conn.execute("SELECT id, handle FROM members WHERE handle IN ('scene', 'james')")}
    with db.transaction(conn):
        mcp_access.grant(conn, ids["scene"], "claude.ai Google Drive", ids["james"], "test")
    http.post(f"/api/channels/{general(http, james)}/messages", json={"body": "@scene file the contracts"},
              headers=james)
    waker.tick()
    settle(waker)
    assert hooks.prepared[0]["connectors"] == ["claude.ai Google Drive"]
