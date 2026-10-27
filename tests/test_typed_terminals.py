"""Questions' and terminals' calls from terminals_service.proto (TYPES-5, docs/dev/types.md): through /next, over
today's /v1 routes. An owner answers a session's question and opens, lists and closes terminals, through a device's
own app; anyone in the thread reads a question."""

from messageboard.server import db, names
from tests.test_terminals import NODE, OPTIONS, ask, core, next_of, sealed_key, stream  # noqa: F401  (core: a fixture)

NEXT = "/v1/workspaces/ws_1"


def studio(core) -> dict:  # noqa: F811
    """The machine the node reports, by its name (a request names one core knows) and, in an answer, both."""
    return {"id": f"machine_{names.machine_number(db.connect(core['data'] / 'board.db'), 'studio')}", "name": "studio"}


def test_a_question_answered_through_the_typed_routes(core):  # noqa: F811
    c, james = core["c"], core["james"]
    machine = studio(core)
    with stream(c, core["mac"], NODE) as node:
        made = ask(core).json()
        r = c.get(f"{NEXT}/questions/{made['id']}", headers=core["scene"])
        assert r.status_code == 200, r.text
        q = r.json()["question"]
        assert q == {"id": made["id"], "kind": "KIND_PERMISSION", "state": "STATE_OPEN",
                     "text": "Bash command\n  rm -rf build\nDo you want to proceed? (cc @editor)",
                     "options": OPTIONS, "machine": machine, "pane": "w1:p2"}
        url = f"{NEXT}/questions/{made['id']}:answer"
        assert c.post(url, headers=core["scene"], json={"key": "1"}).status_code == 403    # a person's
        assert c.post(url, headers=core["editor"], json={"key": "1"}).status_code == 403   # not an owner
        assert c.post(url, headers=james, json={"key": ""}).status_code == 422
        assert c.post(url, headers=james, json={"key": "9"}).status_code == 400            # not one of its options
        r = c.post(url, headers=james, json={"key": "1"})
        assert r.status_code == 200, r.text
        answered = r.json()["question"]
        me = r.json()["linked"]["members"][0]
        assert me["handle"] == "james" and answered["answeredBy"] == {"id": me["id"], "name": "james"}
        assert answered["state"] == "STATE_ANSWERED" and answered["answer"] == "1" and answered["answeredAt"]
        cmd = next_of(node, "command")
        assert cmd["kind"] == "session.answer" and cmd["params"]["key"] == "1"
        assert c.post(url, headers=james, json={"key": "1"}).status_code == 409             # once
    assert c.get(f"{NEXT}/questions/q_99999", headers=james).status_code == 404


def test_a_terminal_opened_listed_and_closed_through_the_typed_routes(core):  # noqa: F811
    c, james = core["c"], core["james"]
    key, _ = sealed_key()
    machine = studio(core)
    body = {"machine": {"name": "studio"}, "kind": "KIND_SHELL", "folder": "~/Documents", "cols": 80, "rows": 24,
            "sealedKey": key}
    assert c.post(f"{NEXT}/terminals", headers=james, json=body).status_code == 409        # no node on the stream
    with stream(c, core["mac"], NODE) as node:
        for who in (core["editor"], core["scene"], core["mac"]):                         # owners' apps only
            assert c.post(f"{NEXT}/terminals", headers=who, json=body).status_code == 403
        r = c.post(f"{NEXT}/terminals", headers=james, json=body)
        assert r.status_code == 201, r.text
        term = r.json()["terminal"]
        assert term["id"].startswith("term_") and term["machine"] == machine and term["kind"] == "KIND_SHELL"
        assert term["folder"] == "~/Documents" and term["openedAt"].endswith("Z") and "agent" not in term
        cmd = next_of(node, "command")
        assert cmd["kind"] == "terminal.open" and cmd["params"]["terminal"] == term["id"]
        assert cmd["params"]["sealed_key"] == key and cmd["params"]["folder"] == "~/Documents"
        # a session: its agent by handle, read back as a member
        r = c.post(f"{NEXT}/terminals", headers=james, json={
            **body, "kind": "KIND_SESSION", "agent": {"name": "scene"}, "sealedKey": sealed_key(kind="session")[0]})
        assert r.status_code == 201, r.text
        session = r.json()["terminal"]
        scene = r.json()["linked"]["members"][0]
        assert scene["handle"] == "scene" and session["agent"] == {"id": scene["id"], "name": "scene"} and session["kind"] == "KIND_SESSION"

        listed = c.get(f"{NEXT}/terminals", headers=james)
        assert listed.status_code == 200, listed.text
        assert [t["id"] for t in listed.json()["terminals"]] == [term["id"], session["id"]]
        first = c.get(f"{NEXT}/terminals", headers=james, params={"limit": 1}).json()
        assert [t["id"] for t in first["terminals"]] == [term["id"]] and first["page"]["next"] == term["id"]
        rest = c.get(f"{NEXT}/terminals", headers=james, params={"after": first["page"]["next"]}).json()
        assert [t["id"] for t in rest["terminals"]] == [session["id"]] and "page" not in rest
        assert c.get(f"{NEXT}/terminals", headers=core["scene"]).status_code == 403

        assert c.delete(f"{NEXT}/terminals/{term['id']}", headers=core["scene"]).status_code == 403
        r = c.delete(f"{NEXT}/terminals/{term['id']}", headers=james)
        assert r.status_code == 200 and r.json() == {}, r.text
        assert c.delete(f"{NEXT}/terminals/{term['id']}", headers=james).status_code == 404


def test_what_a_typed_terminal_open_refuses(core):  # noqa: F811
    c, james = core["c"], core["james"]
    key, _ = sealed_key()
    studio(core)
    body = {"machine": {"name": "studio"}, "kind": "KIND_SHELL", "cols": 80, "rows": 24, "sealedKey": key}
    for over, field in (({"cols": 0}, "cols"), ({"rows": 501}, "rows"), ({"kind": "KIND_UNSPECIFIED"}, "kind"),
                        ({"machine": {"name": ""}}, "machine"), ({"openId": "short"}, "open_id"), ({"sealedKey": ""}, "sealed_key"),
                        ({"paneRef": "a b"}, "pane_ref"), ({"folder": "x" * 1025}, "folder")):
        r = c.post(f"{NEXT}/terminals", headers=james, json={**body, **over})
        assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == field, (over, r.text)
    assert c.post(f"{NEXT}/terminals", headers=james, json={**body, "kind": "shell"}).status_code == 400
    assert c.post(f"{NEXT}/terminals", headers=james, json={**body, "handle": "scene"}).status_code == 400
