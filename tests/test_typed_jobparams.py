"""Each built-in job kind's params and result typed (TYPES-6, jobs.proto), against proto/fixtures/jobs/: one job of
each kind in today's JSON and in its message's standard JSON. node/src/jobparams.rs reads the same files, so core and
the node agree on both."""

import json
from pathlib import Path

import protovalidate
import pytest
from google.protobuf import json_format

from messageboard.typed import jobparams
from pointman.v1 import jobs_pb2

FIXTURES = Path(__file__).parent.parent / "proto" / "fixtures" / "jobs"
JOBS = {p.stem: json.loads(p.read_text()) for p in sorted(FIXTURES.glob("*.json"))}
KINDS = sorted(JOBS)


def test_one_fixture_for_every_built_in_kind():
    members = {f.name for f in jobparams.PARAMS.fields} - {jobparams.EXTENSION}
    assert len(members) == 45
    assert {jobparams.member(k) for k in KINDS} == members                       # one each, none left over
    assert all(JOBS[k]["kind"] == k for k in KINDS)
    results = {f.name for f in jobparams.RESULTS.fields} - {jobparams.EXTENSION}
    assert {jobparams.member(k) for k in KINDS if "result" in JOBS[k]} == results
    assert results <= members and all(jobparams.RESULTS.containing_type.fields_by_name[m].number
                                      == jobparams.PARAMS.containing_type.fields_by_name[m].number for m in results)


@pytest.mark.parametrize("kind", KINDS)
def test_params_both_ways(kind):
    job = JOBS[kind]
    typed = jobparams.params_pb(kind, job["params"])
    assert json_format.MessageToDict(typed) == job["typed"]
    protovalidate.validate(typed)
    back = json_format.ParseDict(job["typed"], jobs_pb2.JobParams())
    assert jobparams.bare(jobparams.params_dict(back)) == jobparams.bare(job["params"])
    # what core builds is today's JSON as it was
    assert jobparams.params(kind, job["params"]) is job["params"]


@pytest.mark.parametrize("kind", [k for k in KINDS if "result" in JOBS[k]])
def test_results_both_ways(kind):
    job = JOBS[kind]
    typed = jobparams.result_pb(kind, job["result"])
    assert json_format.MessageToDict(typed) == job["typedResult"]
    protovalidate.validate(typed)
    back = json_format.ParseDict(job["typedResult"], jobs_pb2.JobResult())
    assert jobparams.bare(jobparams.result_dict(back)) == jobparams.bare(job["result"])


def test_kinds_without_a_result():
    for kind in ("despawn", "rename_agent", "extension.install", "extension.remove"):
        assert jobparams.result_pb(kind, {"anything": 1}) is None
    assert jobparams.result_pb("node_ping", None) is None


def test_today_has_what_the_types_dont_say():
    wake = jobparams.params_pb("agent.wake", JOBS["agent.wake"]["params"]).agent_wake
    assert (wake.run.id, wake.thread.id) == ("run_3301", "thr_18120")                  # core's numbers, as ids
    assert wake.agent.name == "scene" and not wake.agent.id                           # a stored handle, its name
    assert wake.mcp_records[0].secrets["docs_token"].secret_version.id == "sec_77"
    assert not wake.mcp_records[0].secrets["spare"].ListFields()                      # null: no seal here
    term = jobparams.params_pb("terminal.open", JOBS["terminal.open"]["params"]).terminal_open
    assert term.terminal.id == "term_88" and term.driver_until.seconds == 1792753860  # unix seconds, a Timestamp
    assert jobparams.params_dict(jobparams.params_pb("terminal.open", JOBS["terminal.open"]["params"]))[
        "driver_until"] == 1792753860
    ping = jobparams.params_pb("node_ping", {"delay_ms": 1500}).node_ping
    assert ping.delay_ms.ToMilliseconds() == 1500
    part = jobparams.result_pb("health.check", JOBS["health.check"]["result"]).health_check.parts[1]
    assert part.person.name == "james" and json_format.MessageToDict(part)["person"] == {"name": "james"}
    assert jobparams.result_dict(jobparams.result_pb("health.check", JOBS["health.check"]["result"]))[
        "parts"][1]["for"] == "james"                                                    # today's key, its v1_key
    # the node takes a secret's text too (secret.reveal), and the apps' ids come as doubles
    assert jobparams.params_pb("secret.reveal", {"secret": "sec_9"}).secret_reveal.secret_version.id == "sec_9"
    assert jobparams.params_pb("publish", {"path": "a", "channel_id": 61.0}).publish.channel.id == "ch_61"


def test_references_one_word_today_both_halves_typed():
    """refsnode's rule [24537], jobparams.rs's twin: today's word is a number (the id, prefix_N), id-shaped text or any
    text for a kind with no name (the id), or other text (the name); back, a v1_form NUMBER gives the number, a named
    kind its name when it has one, else its id, under its v1_key when it has one."""
    def typed(kind, d):
        return json_format.MessageToDict(jobparams.params_pb(kind, d))[jobparams._camel(jobparams.member(kind))]
    assert typed("agent.stop", {"handle": "scene"}) == {"agent": {"name": "scene"}}           # a name
    assert typed("agent.stop", {"handle": "mem_7"}) == {"agent": {"id": "mem_7"}}            # id-shaped: the id
    assert typed("spawn", {"handle": "scene", "dir": "~/a", "thread_id": 5918})["thread"] == {"id": "thr_5918"}
    assert typed("extension.install", {"id": "jamesedit"}) == {"extension": {"id": "jamesedit"}}  # no name: the id
    assert typed("secret.reveal", {"name": "openai_key", "secret": 415})["secret"] == {"name": "openai_key"}
    # back to today's: what core fills in both halves goes as the node reads it
    stop = jobs_pb2.JobParams()
    stop.agent_stop.agent.id, stop.agent_stop.agent.name = "mem_7", "scene"
    assert jobparams.params_dict(stop) == {"handle": "scene"}                                 # the name, at v1_key
    stop.agent_stop.agent.name = ""
    assert jobparams.params_dict(stop) == {"handle": "mem_7"}                                 # no name: the id
    spawn = jobs_pb2.JobParams()
    spawn.spawn.thread.id = "thr_5918"
    spawn.spawn.channel.id, spawn.spawn.channel.name = "ch_2", "general"
    assert jobparams.params_dict(spawn) == {"thread_id": 5918, "channel_id": 2}                # v1_form NUMBER
    # a stored handle with its @ (a pane's context, as /v1 keeps it): the wire's name has none, and it still fits
    ctx = {"pane": "pane_3", "extension": "resolve", "open": "timeline",
           "context": {"agent": "@scene", "thread": "thr_5"}}
    assert typed("pane.open", ctx)["context"]["agent"] == {"name": "scene"}
    assert jobparams.params("pane.open", ctx) is ctx
    # already typed (a test's job, a later core's) is taken as it is
    assert typed("agent.stop", {"handle": {"id": "mem_7", "name": "scene"}}) == {"agent": {"id": "mem_7",
                                                                                           "name": "scene"}}


def test_open_lists_skip_the_unknown():
    # an extension's own kind is kept whole, never refused
    got = jobparams.params_pb("rota.status", {"week": 43, "who": ["scene"]})
    assert got.WhichOneof("kind") == "extension"
    assert jobparams.params_dict(got) == {"week": 43, "who": ["scene"]}
    empty = jobparams.params_pb("rota.status", {})                                  # set even when it's empty
    assert json_format.MessageToDict(empty) == {"extension": {}} and jobparams.params_dict(empty) == {}
    assert not jobparams.built_in("rota.status") and not jobparams.built_in("extension")
    # a field or a word a later core may send is skipped by a reader
    got = jobparams.params_pb("terminal.drive", {"terminal": "term_1", "op": "scroll", "lines": 5, "colour": "red"})
    assert jobparams.params_dict(got) == {"terminal": "term_1", "lines": 5}
    # and a value of the wrong type is left out, not the job refused
    got = jobparams.params_pb("agent.wake", {"handle": "scene", "mcp": "none", "notes": 4, "thread": [1]})
    assert jobparams.params_dict(got) == {"handle": "scene"}
    # a later node's result (types.md's rule 4): a state, an action and fields core doesn't know are left out, the
    # rest of the part kept
    got = jobparams.result_pb("health.check", {"parts": [{"id": "node", "kind": "node", "version": "0.48.0",
                                                           "state": "degraded", "needs": ["reinstall", "update"],
                                                           "glow": 1}], "later": 2})
    assert jobparams.result_dict(got) == {"parts": [{"id": "node", "kind": "node", "version": "0.48.0",
                                                     "needs": ["update"]}]}


def test_core_builds_only_what_fits():
    with pytest.raises(jobparams.Unfit, match="agent_stop"):
        jobparams.params("agent.stop", {"handle": "scene", "reason": "renewed"})       # a field it hasn't got
    with pytest.raises(jobparams.Unfit, match="spawn"):
        jobparams.params("spawn", {"handle": "scene", "dir": "~/a", "thread_id": "five"})  # a wrong type
    with pytest.raises(jobparams.Unfit, match="extension.s command"):
        jobparams.params("rota.status", {})
    # nulls and empties are as good as left out, and come back as they were
    p = {"secret_id": 7, "path": "a", "cwd": None, "keys": [], "machines": ["m"]}
    assert jobparams.params("secret_read", p) is p
