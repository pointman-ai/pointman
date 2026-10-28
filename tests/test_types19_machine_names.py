"""TYPES-19: a machine is made only where its own node says which it is (its binding, its reports). A name a person,
a workflow file or a request gives is looked up, and one no machine has fails plainly, "no machine called X", rather
than make an empty machine whose jobs no node ever takes (shipwright, thread 24392 [25179])."""

import ast
from pathlib import Path

import pytest

from messageboard.server import agent_registry, db, names, sessions
from tests.test_node_sessions import STUDIO_M, core, register  # noqa: F401  (core: a fixture)
from tests.test_oauth import node  # noqa: F401  (a fixture)
from tests.test_secrets import board  # noqa: F401  (node's fixture)
from tests.test_workflow_engine import (  # noqa: F401  (fixtures)
    G,
    T,
    cve,
    env,
    fire,
    run_of,
    save,
    waits,
)
from tests.test_workflow_script import gtm, node_up, refresh, store

SRC = Path(__file__).resolve().parent.parent / "src" / "messageboard"


def machines(conn) -> set[str]:
    return {r[0] for r in conn.execute("SELECT name FROM machines")}


def test_core_says_at_every_lookup_whether_it_may_make_a_machine():
    """machine_number's default (make) is the tests' own: core's every call says make=True (its node's own word) or
    make=False (a probe), and a name a person or a request gives goes through known_machine."""
    unsaid = []
    for path in sorted(SRC.rglob("*.py")):
        for n in ast.walk(ast.parse(path.read_text(), str(path))):
            if isinstance(n, ast.ImportFrom) and (n.module or "").endswith("names") and \
                    "machine_number" in [a.name for a in n.names]:
                unsaid.append(f"{path.relative_to(SRC)}:{n.lineno} imports it bare")
            elif isinstance(n, ast.Call) and isinstance(n.func, ast.Attribute) and n.func.attr == "machine_number" \
                    and isinstance(n.func.value, ast.Name) and n.func.value.id.endswith("names") \
                    and not any(k.arg == "make" for k in n.keywords):
                unsaid.append(f"{path.relative_to(SRC)}:{n.lineno}")
    assert unsaid == []


@pytest.fixture
def conn(tmp_path):
    path = tmp_path / "board.db"
    db.init(path)
    c = db.connect(path)
    yield c
    c.close()


def test_a_name_no_machine_has_is_refused_and_makes_none(conn):
    with pytest.raises(names.NotFound) as e:
        names.known_machine(conn, "studoi")
    assert str(e.value) == "no machine called studoi" and machines(conn) == set()
    assert names.known_machine(conn, None) is None and names.known_machine(conn, "") is None
    assert names.machine_number(conn, "studoi", make=False) is None and machines(conn) == set()
    studio = names.machine_number(conn, "studio", make=True)            # its node's own report makes it
    assert names.known_machine(conn, "studio") == studio and machines(conn) == {"studio"}


def test_a_workflow_step_naming_a_machine_none_has_fails_and_queues_nothing(cve):  # noqa: F811
    conn = cve["conn"]
    before = machines(conn)
    queued = lambda: conn.execute("SELECT COUNT(*) FROM requests").fetchone()[0]       # noqa: E731
    jobs = queued()
    # a call step: before any of its other checks
    save(cve, "scan", G([T, ("scan", "call", {"kind": "cve.scan", "machine": "studoi"})], [["t.fire", "scan.in"]]))
    run = run_of(cve, fire(cve, "scan", {}))
    assert (run["state"], run["error"]) == ("failed", "scan: no machine called studoi"), run["log"]
    assert waits(cve, run["id"]) == [] and queued() == jobs
    # a run step: the same, before its "isn't on now"
    store(cve)
    node_up(cve)
    gtm(cve, refresh(machine="studoi"))
    rid = fire(cve, "refresh", {})
    assert run_of(cve, rid)["gave"]["refresh"] == {"why": "no machine called studoi"}
    assert conn.execute("SELECT COUNT(*) FROM requests WHERE kind = 'workflow.run'").fetchone()[0] == 0
    assert machines(conn) == before | {"studio"}                        # (studio: its node's report made it)


def test_a_machines_name_from_before_its_rename_fails_a_step(cve):  # noqa: F811
    conn = cve["conn"]
    save(cve, "scan", G([T, ("scan", "call", {"kind": "cve.scan", "params": {"project": "MB"}, "machine": "studio"})],
                        [["t.fire", "scan.in"]]))
    assert run_of(cve, fire(cve, "scan", {}))["state"] == "waiting"                    # the studio is on
    sessions.rename_machine(conn, "studio", "atelier")
    run = run_of(cve, fire(cve, "scan", {}))
    assert (run["state"], run["error"]) == ("failed", "scan: no machine called studio"), run["log"]
    assert "studio" not in machines(conn)


def test_a_request_naming_a_machine_none_has_is_404_and_makes_none(node):  # noqa: F811
    c, conn = node["c"], db.connect(node["data"] / "board.db")
    before = machines(conn)
    r = c.post("/api/integrations/sheep/sign-in", headers=node["james"], json={"machine": "studoi", "wait": 0})
    assert (r.status_code, r.json()) == (404, {"detail": "no machine called studoi"})
    assert machines(conn) == before and "studoi" not in before
    assert conn.execute("SELECT COUNT(*) FROM requests WHERE kind = 'oauth_start'").fetchone()[0] == 0
    conn.close()


def test_a_person_registering_an_agent_on_a_machine_none_has_is_404_and_makes_none(core):  # noqa: F811
    """RegisterAgent makes a machine only on its node's own route, from the node that vouches for it; a person naming
    one core never met is told so (shipwright, thread 24392 [25253])."""
    c, conn, james = core["c"], core["conn"], core["james"]
    before = machines(conn)
    r = register(c, james, "scene", machine={"name": "studoi"}, folder="/Users/j/scene")
    assert (r.status_code, r.json()["error"]["message"]) == (404, "machine: no machine studoi"), r.text
    scene, me = (conn.execute("SELECT id FROM members WHERE handle = ?", (h,)).fetchone()[0] for h in ("scene", "james"))
    with pytest.raises(names.NotFound, match="^no machine called studoi$"):     # the store's own, under the route
        agent_registry.register(conn, scene, 1, me, "studoi", "/Users/j/scene")
    assert machines(conn) == before and conn.execute(
        "SELECT COUNT(*) FROM agent_settings s JOIN members m ON m.id = s.member_id WHERE m.handle = 'scene'"
    ).fetchone()[0] == 0
    r = register(c, james, "scene", machine={"name": "studio"}, folder="/Users/j/scene")     # one core knows
    assert r.status_code == 200 and r.json()["agent"]["machine"] == STUDIO_M, r.text
