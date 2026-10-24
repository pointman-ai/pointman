"""Workflows on /v1 (docs/dev/workflows.md; FLOW-3): files with revisions, switched on only by a person, the schema,
a webhook's secret shown once, and deliveries at the secret address: checked, kept as what the trigger saw, and a
run queued when it's on and matches."""

import hashlib
import hmac
import json
import textwrap
import time

import pytest
from fastapi.testclient import TestClient

from messageboard.server import db
from messageboard.server.app import create_app
from tests.test_server import make_token
from tests.test_workflows import CANARY

URL = "/v1/workspaces/ws_1/workflows"
HOOK = '''name = "CI"
on = true
[trigger]
kind = "webhook"
verify = "VERIFY"
where = [{ field = "event.status", is = "failed" }]
[[step]]
post = { channel = "#general", text = "CI failed on {{ event.branch }}" }
'''


@pytest.fixture
def env(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    with TestClient(create_app(tmp_path)) as c:
        yield {"c": c, "data": tmp_path, "james": make_token(tmp_path, "james", "admin"),
               "scene": make_token(tmp_path, "scene", "member", "agent")}


def put(env, who, name, text, **headers):
    return env["c"].put(f"{URL}/{name}/toml", headers={**env[who], **headers}, json={"text": text})


def rows(env, sql, args=()):
    cx = db.connect(env["data"] / "board.db")
    try:
        return [dict(r) for r in cx.execute(sql, args).fetchall()]
    finally:
        cx.close()


def test_a_persons_save_switches_it_on_and_an_agents_is_a_draft(env):
    c = env["c"]
    r = put(env, "scene", "canary", CANARY)
    assert r.status_code == 200 and r.json() == {"name": "canary", "revision": 1, "on": False, "draft": True,
                                                 "live_revision": None, "saved": True}
    r = put(env, "james", "canary", CANARY, **{"If-Match": "1"})
    assert r.json() == {"name": "canary", "revision": 2, "on": True, "draft": False, "live_revision": 2, "saved": True}
    assert r.headers["ETag"] == "2"
    # an agent's edit of one that's on is a draft beside it: revision 2 still runs, and its person hears
    out = put(env, "scene", "canary", CANARY.replace("Canary fired", "Canary!")).json()
    assert (out["on"], out["draft"], out["live_revision"]) == (True, True, 2)
    got = c.get(f"{URL}/canary/toml", headers=env["james"]).json()
    assert (got["revision"], got["on"], got["live_revision"], "Canary!" in got["text"]) == (3, True, 2, True)
    [need] = rows(env, "SELECT * FROM needs_records WHERE id = 'workflows/canary/draft'")
    assert "revision 2 still runs" in need["msg"]
    # the live revision beside the draft, for the editor's diff, each with who saved it
    live = c.get(f"{URL}/canary/toml", headers=env["james"], params={"revision": 2}).json()
    assert (live["revision"], live["saved_by"], "Canary!" in live["text"]) == (2, "james", False)
    assert got["saved_by"] == "scene"
    assert c.get(f"{URL}/canary/toml", headers=env["james"], params={"revision": 99}).status_code == 404
    # nor can an agent switch it off
    assert put(env, "scene", "canary", CANARY.replace("on = true", "on = false")).json()["on"] is True
    # stale: refused, with the revision now
    r = put(env, "james", "canary", CANARY, **{"If-Match": "2"})
    assert r.status_code == 409 and r.json()["error"]["revision"] == 4
    # a dry run checks it and saves nothing
    r = c.put(f"{URL}/canary/toml?dry_run=true", headers=env["james"], json={"text": CANARY})
    assert r.json()["saved"] is False and c.get(f"{URL}/canary/toml", headers=env["james"]).json()["revision"] == 4
    # a person's save runs the draft, and the notice goes
    assert put(env, "james", "canary", CANARY.replace("Canary fired", "Canary!")).json()["live_revision"] == 5
    assert rows(env, "SELECT * FROM needs_records WHERE id = 'workflows/canary/draft'") == []
    listed = c.get(URL, headers=env["scene"]).json()
    assert [(w["name"], w["title"], w["on"], w["trigger"], w["revision"], w["live_revision"]) for w in listed] == [
        ("canary", "Canary!", True, "canary", 5, 5)]
    assert len(rows(env, "SELECT * FROM workflow_revisions")) == 5


def test_another_members_edit_runs_as_them(env):
    # patchbay's review (#security 18010 [18471]): it read events as the first person, after someone else's edit
    put(env, "james", "ci", HOOK.replace("VERIFY", "secret-url"))
    env["ana"] = make_token(env["data"], "ana", "member")
    assert put(env, "ana", "ci", HOOK.replace("VERIFY", "secret-url").replace("CI failed", "edited")).status_code == 200
    row = rows(env, "SELECT w.enabled, p.handle FROM workflows w JOIN members p ON p.id = w.enabled_by")[0]
    assert (row["enabled"], row["handle"]) == (1, "ana")


def test_a_guest_cannot_save_delete_or_rotate(env):
    put(env, "james", "canary", CANARY)
    env["guest"] = make_token(env["data"], "visitor", "member")
    env["c"].get(URL, headers=env["guest"])
    cx = db.connect(env["data"] / "board.db")
    cx.execute("""UPDATE workspace_members SET role = 'guest'
                  WHERE member_id = (SELECT id FROM members WHERE handle = 'visitor')""")
    cx.close()
    assert put(env, "guest", "canary", CANARY).status_code == 403
    assert env["c"].delete(f"{URL}/canary", headers=env["guest"]).status_code == 403
    assert env["c"].post(f"{URL}/canary/secret", headers=env["guest"]).status_code == 403
    assert env["c"].put(f"{URL}/canary/sender-key", headers=env["guest"], json={"key": "whsec_abcdefgh"}).status_code == 403


def test_a_file_with_mistakes_is_a_422_listing_them(env):
    r = put(env, "james", "ci", 'name = "x"\n[trigger]\nkind = "email"\n')
    assert r.status_code == 422
    assert {"at": "trigger.kind", "message": "one of webhook, canary, schedule, event"} in r.json()["error"]["problems"]
    assert put(env, "james", "Bad Name", CANARY).status_code == 422
    assert env["c"].get(f"{URL}/nope/toml", headers=env["james"]).status_code == 404
    schema = env["c"].get(f"{URL}/schema", headers=env["scene"]).json()
    assert schema["steps"]["ask"]["gives"] == ["choice", "answer", "by", "post"]


def test_a_webhook_at_its_secret_address_queues_a_run_when_it_matches(env):
    c = env["c"]
    put(env, "james", "ci", HOOK.replace("VERIFY", "secret-url"))
    made = c.post(f"{URL}/ci/secret", headers=env["james"]).json()
    assert c.post(f"{URL}/ci/secret", headers=env["scene"]).status_code == 403       # a new one is a member's
    url = made["url"].split("testserver", 1)[1]
    wid = rows(env, "SELECT id FROM workflows")[0]["id"]
    assert url == f"/v1/hooks/w/{wid}/{made['secret']}"
    assert c.post(f"/v1/hooks/w/{wid}/wrong", json={"status": "failed"}).status_code == 404
    assert c.post(f"/v1/hooks/w/{wid + 1}/{made['secret']}", json={}).status_code == 404

    r = c.post(url, json={"status": "failed", "branch": "main"})
    assert r.status_code == 202 and r.json()["run"]
    assert c.post(url, json={"status": "passed"}).json() == {"run": None}            # its where doesn't hold
    seen = c.get(f"{URL}/ci/events", headers=env["james"]).json()
    assert [(e["matched"], e["event"].get("status")) for e in seen] == [(False, "passed"), (True, "failed")]
    [run] = c.get(f"{URL}/ci/runs", headers=env["james"]).json()
    assert (run["state"], run["event"]["branch"], run["revision"]) == ("queued", "main", 1)

    # five a minute: more are counted on the newest run, not started
    for _ in range(6):
        c.post(url, json={"status": "failed"})
    runs = c.get(f"{URL}/ci/runs", headers=env["james"]).json()
    assert len(runs) == 5 and runs[0]["skipped"] == 2

    # a new secret: the old address stops working
    again = c.post(f"{URL}/ci/secret", headers=env["james"]).json()
    assert c.post(url, json={"status": "failed"}).status_code == 404
    assert again["secret"] != made["secret"]


def test_signed_deliveries_are_checked_with_the_workflows_secret(env):
    c = env["c"]
    put(env, "james", "gh", HOOK.replace("VERIFY", "github"))
    made = c.post(f"{URL}/gh/secret", headers=env["james"]).json()
    url = made["url"].split("testserver", 1)[1]
    body = json.dumps({"status": "failed", "branch": "main"}).encode()
    sig = "sha256=" + hmac.new(made["secret"].encode(), body, hashlib.sha256).hexdigest()
    assert c.post(url, content=body, headers={"X-Hub-Signature-256": "sha256=00"}).status_code == 401
    assert c.post(url, content=body, headers={"X-Hub-Signature-256": sig}).status_code == 202

    # Stripe makes its endpoint's key: a person gives it, and it's kept encrypted
    put(env, "james", "stripe", HOOK.replace("VERIFY", "stripe"))
    made = c.post(f"{URL}/stripe/secret", headers=env["james"]).json()
    url = made["url"].split("testserver", 1)[1]
    assert c.put(f"{URL}/stripe/sender-key", headers=env["scene"], json={"key": "whsec_x1y2z3w4"}).status_code == 403
    assert c.put(f"{URL}/stripe/sender-key", headers=env["james"], json={"key": "whsec_x1y2z3w4"}).status_code == 204
    assert "whsec_x1y2z3w4" not in json.dumps(rows(env, "SELECT * FROM workflows WHERE name = 'stripe'"))
    now = int(time.time())

    def stripe(key: str, t: int) -> str:
        return hmac.new(key.encode(), f"{t}.".encode() + body, hashlib.sha256).hexdigest()
    ok = f"t={now},v1={stripe('whsec_x1y2z3w4', now)}"
    assert c.post(url, content=body, headers={"Stripe-Signature": ok}).status_code == 202
    # any of its v1s (Stripe sends two while a key rolls); our own secret no longer checks
    both = f"t={now},v1={stripe('whsec_old', now)},v1={stripe('whsec_x1y2z3w4', now)}"
    assert c.post(url, content=body, headers={"Stripe-Signature": both}).status_code == 202
    assert c.post(url, content=body, headers={"Stripe-Signature": f"t={now},v1={stripe(made['secret'], now)}"}
                  ).status_code == 401
    # a replay from more than five minutes ago doesn't check
    old = now - 400
    assert c.post(url, content=body, headers={"Stripe-Signature": f"t={old},v1={stripe('whsec_x1y2z3w4', old)}"}
                  ).status_code == 401
    # taken away: the workflow's own secret again
    assert c.put(f"{URL}/stripe/sender-key", headers=env["james"], json={"key": None}).status_code == 204
    assert c.post(url, content=body, headers={"Stripe-Signature": f"t={now},v1={stripe(made['secret'], now)}"}
                  ).status_code == 202


def test_hook_intake_is_capped_and_wrong_addresses_are_limited(env):
    c = env["c"]
    put(env, "james", "ci", HOOK.replace("VERIFY", "secret-url"))
    made = c.post(f"{URL}/ci/secret", headers=env["james"]).json()
    url = made["url"].split("testserver", 1)[1]
    big = b'{"x": "' + b"a" * (64 * 1024) + b'"}'
    assert c.post(url, content=big).status_code == 413
    wid = rows(env, "SELECT id FROM workflows")[0]["id"]
    codes = [c.post(f"/v1/hooks/w/{wid}/wrong-{n}", json={}).status_code for n in range(12)]
    assert codes[0] == 404 and 429 in codes, codes


def test_only_a_person_deletes_one(env):
    put(env, "james", "canary", CANARY)
    assert env["c"].delete(f"{URL}/canary", headers=env["scene"]).status_code == 403
    assert env["c"].delete(f"{URL}/canary", headers=env["james"]).status_code == 204
    assert rows(env, "SELECT * FROM workflows") == [] and rows(env, "SELECT * FROM workflow_revisions") == []


def test_a_dry_run_says_what_each_step_would_do_and_does_nothing(env):
    c = env["c"]
    put(env, "james", "canary", CANARY)
    got = c.post(f"{URL}/canary/test", headers=env["scene"], json={}).json()
    assert got["event"]["memo"] == "aws keys on mac-m4"                     # a sample: nothing's fired yet
    assert [s["would"] for s in got["steps"]] == [
        "post in #security › Canary: Decoy aws keys on mac-m4 used from 203.0.113.7",
        "wake @shipwright: A decoy fired. Check the machine its memo names, and report.",
        "ask @james: Canary aws keys on mac-m4: real or a test? (Real / A test), then wait for the answer",
        "runs if steps.ask.choice hold(s), once known: put in @james's Needs you: Rotate the keys aws keys on mac-m4 "
        "names"]
    # an unsaved file, with its own event; an if that doesn't hold is skipped
    text = HOOK.replace("VERIFY", "secret-url") + '[[step]]\nif = [{ field = "event.branch", is = "main" }]\nstop = {}\n'
    got = c.post(f"{URL}/canary/test", headers=env["james"], json={"text": text, "event": {"branch": "dev"}}).json()
    assert [s["would"] for s in got["steps"]] == ["post in #general: CI failed on dev", "skipped: its if doesn't hold"]
    assert rows(env, "SELECT * FROM workflow_runs") == [] and rows(env, "SELECT * FROM messages WHERE body LIKE '%Decoy%'") == []


def test_agents_use_workflows_through_mcp(env):
    from tests.test_board import call
    from tests.test_typed_mcp import line

    c, scene = env["c"], env["scene"]
    text, err = call(c, scene, "save_workflow", workflow="canary", text=CANARY)
    assert not err and (line(text, "revision"), line(text, "draft")) == ("1", "true") and " on: " not in text, text
    text, err = call(c, scene, "get_workflow", workflow="canary")
    assert line(text, "revision") == "1" and " on: " not in text, text
    assert textwrap.indent(CANARY.strip(), "    ") in text, text                 # the file, as it was saved
    # read back and saved again, at the revision read
    again, err = call(c, scene, "save_workflow", workflow="canary", text=CANARY.replace("Canary fired", "Canary!"),
                      revision=1)
    assert not err and line(again, "revision") == "2", again
    assert '\n    name = "Canary!"\n' in call(c, scene, "get_workflow", workflow="canary")[0]
    text, err = call(c, scene, "save_workflow", workflow="bad", text='name = "x"\n[trigger]\nkind = "email"\n')
    assert err and "- trigger.kind: one of webhook, canary, schedule, event" in text
    text, _ = call(c, scene, "list_workflows")
    assert text == "id: flow_1\nname: canary\ntitle: Canary!\ntrigger: canary\nrevision: 2\n" \
                   f"updated_at: {line(text, 'updated_at')}", text           # off: no on
    text, _ = call(c, scene, "test_workflow", workflow="canary")
    assert "- step: say\n    kind: post\n    would: post in #security › Canary: Decoy aws keys on mac-m4 used from " \
           "203.0.113.7\n" in text, text
    # an agent drafts one and asks a person to switch it on
    text, err = call(c, scene, "save_workflow", workflow="canary2", text=CANARY)
    assert not err and line(text, "draft") == "true", text
    text, err = call(c, scene, "propose_workflow", workflow="canary2", person="james")
    assert not err and line(text, "post").startswith("post_") and line(text, "person").startswith("@james"), text


def test_an_agent_makes_only_a_workflows_first_secret(env):
    c = env["c"]
    put(env, "scene", "canary", CANARY)
    assert c.get(f"{URL}/canary/toml", headers=env["james"]).json()["has_secret"] is False
    first = c.post(f"{URL}/canary/secret", headers=env["scene"])
    assert first.status_code == 200 and first.json()["secret"]
    assert c.get(f"{URL}/canary/toml", headers=env["james"]).json()["has_secret"] is True
    assert c.post(f"{URL}/canary/secret", headers=env["scene"]).status_code == 403    # it'd cut the sender off
    assert c.post(f"{URL}/canary/secret", headers=env["james"]).status_code == 200
