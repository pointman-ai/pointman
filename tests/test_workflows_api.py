"""Workflows on /v1 (docs/dev/workflows.md; FLOW-3): files with revisions, switched on only by a person, the schema,
a webhook's secret shown once, and deliveries at the secret address: checked, kept as what the trigger saw, and a
run queued when it's on and matches."""

import hashlib
import hmac
import json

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
                                                 "saved": True}
    r = put(env, "james", "canary", CANARY, **{"If-Match": "1"})
    assert r.json() == {"name": "canary", "revision": 2, "on": True, "draft": False, "saved": True}
    assert r.headers["ETag"] == "2"
    # an agent's edit of one that's on turns it off until a person saves it on again
    assert put(env, "scene", "canary", CANARY.replace("Canary fired", "Canary!")).json()["on"] is False
    got = c.get(f"{URL}/canary/toml", headers=env["james"]).json()
    assert (got["revision"], got["on"], "Canary!" in got["text"]) == (3, False, True)
    # stale: refused, with the revision now
    r = put(env, "james", "canary", CANARY, **{"If-Match": "2"})
    assert r.status_code == 409 and r.json()["error"]["revision"] == 3
    # a dry run checks it and saves nothing
    r = c.put(f"{URL}/canary/toml?dry_run=true", headers=env["james"], json={"text": CANARY})
    assert r.json()["saved"] is False and c.get(f"{URL}/canary/toml", headers=env["james"]).json()["revision"] == 3
    listed = c.get(URL, headers=env["scene"]).json()
    assert [(w["name"], w["title"], w["on"], w["trigger"], w["revision"]) for w in listed] == [
        ("canary", "Canary!", False, "canary", 3)]
    assert len(rows(env, "SELECT * FROM workflow_revisions")) == 3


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
    assert c.post(f"{URL}/ci/secret", headers=env["scene"]).status_code == 403       # shown once, to a person
    made = c.post(f"{URL}/ci/secret", headers=env["james"]).json()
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

    put(env, "james", "stripe", HOOK.replace("VERIFY", "stripe"))
    made = c.post(f"{URL}/stripe/secret", headers=env["james"]).json()
    url = made["url"].split("testserver", 1)[1]
    v1 = hmac.new(made["secret"].encode(), b"1792700000." + body, hashlib.sha256).hexdigest()
    assert c.post(url, content=body, headers={"Stripe-Signature": f"t=1792700000,v1={v1}"}).status_code == 202
    assert c.post(url, content=body, headers={"Stripe-Signature": "t=1,v1=00"}).status_code == 401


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

    c, scene = env["c"], env["scene"]
    text, err = call(c, scene, "save_workflow", name="canary", text=CANARY)
    assert not err and text == "Saved canary, revision 1: a draft, off until a person saves it on.", text
    text, err = call(c, scene, "read_workflow", name="canary")
    assert text.startswith("# canary · revision 1 · off\n\nname = \"Canary fired\"")
    # read back whole, its first line and all: the line isn't kept
    again, err = call(c, scene, "save_workflow", name="canary", text=text.replace("Canary fired", "Canary!"), revision=1)
    assert not err and "revision 2" in again
    assert not call(c, scene, "read_workflow", name="canary")[0].split("\n", 1)[1].lstrip().startswith("#")
    text, err = call(c, scene, "save_workflow", name="bad", text='name = "x"\n[trigger]\nkind = "email"\n')
    assert err and "- trigger.kind: one of webhook, canary, schedule, event" in text
    text, _ = call(c, scene, "list_workflows")
    assert text == "- canary (Canary!): off, canary trigger, revision 2"
    text, _ = call(c, scene, "test_workflow", name="canary")
    assert "1. say (post): post in #security › Canary: Decoy aws keys on mac-m4 used from 203.0.113.7" in text
