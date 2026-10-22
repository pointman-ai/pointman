"""Workflows, the file (docs/dev/workflows.md; MB-604): what a workflow says, checked whole, every problem with
where it is; the schema the editor reads; cron fields."""

import pytest

from messageboard.server import workflows as wf

CANARY = """
name = "Canary fired"
on = true

[trigger]
kind = "canary"

[[step]]
id = "say"
post = { channel = "#security", thread = "Canary", text = "Decoy {{ event.memo }} used from {{ event.src_ip }}" }

[[step]]
id = "check"
wake = { agent = "shipwright", instructions = "A decoy fired. Check the machine its memo names, and report." }

[[step]]
id = "ask"
ask = { person = "james", text = "Canary {{ event.memo }}: real or a test?", options = ["Real", "A test"] }

[[step]]
if = [{ field = "steps.ask.choice", is = 1 }]
needs_you = { person = "james", title = "Rotate the keys {{ event.memo }} names" }
"""


def problems(text: str) -> list[str]:
    with pytest.raises(wf.Problems) as e:
        wf.parse(text)
    return [f"{p.get('at', '')}: {p['message']}" for p in e.value.problems]


def test_the_specs_canary_workflow_parses():
    w = wf.parse(CANARY)
    assert (w.name, w.on, w.trigger, w.where) == ("Canary fired", True, {"kind": "canary"}, [])
    assert [(s.id, s.kind) for s in w.steps] == [("say", "post"), ("check", "wake"), ("ask", "ask"),
                                                 ("step4", "needs_you")]
    assert w.steps[3].when == [{"field": "steps.ask.choice", "is": 1}]


def test_each_trigger_and_its_fields_are_checked():
    base = '[[step]]\nstop = {}\n'
    assert wf.parse('name = "x"\n[trigger]\nkind = "schedule"\ncron = "0 8 * * 1-5"\nzone = "Asia/Makassar"\n' + base)
    assert wf.parse('name = "x"\n[trigger]\nkind = "event"\nevent = "item.moved"\n'
                    'where = [{ field = "event.to", is = "In review" }]\n' + base).where == [
        {"field": "event.to", "is": "In review"}]
    assert wf.parse('name = "x"\n[trigger]\nkind = "webhook"\nverify = "hmac-sha256"\nheader = "X-Sig"\n'
                    'secret = "CI_HOOK"\n' + base)
    for trigger, says in [
        ('kind = "extension"', "trigger.kind: an extension's events start workflows in version 2"),
        ('kind = "email"', "trigger.kind: one of webhook, canary, schedule, event"),
        ('kind = "schedule"\ncron = "0 25 * * *"', "trigger.cron: hour: '25' isn't 0–23"),
        ('kind = "schedule"\ncron = "every day"', "trigger.cron: five fields"),
        ('kind = "schedule"\ncron = "0 8 * * *"\nzone = "Mars/Olympus"', "trigger.zone: an IANA time zone"),
        ('kind = "event"\nevent = "post.liked"', "trigger.event: one of post.created"),
        ('kind = "webhook"\nverify = "basic"', "trigger.verify: one of secret-url"),
        ('kind = "webhook"\nverify = "hmac-sha256"', "trigger: hmac-sha256 names the header"),
        ('kind = "canary"\ncron = "* * * * *"', "trigger.cron: not a canary trigger's field"),
        ('kind = "event"\nevent = "post.created"\nwhere = [{ field = "steps.x.post", is = 1 }]',
         "trigger.where[1].field: 'steps.x.post': a trigger's conditions read the event only"),
    ]:
        got = problems(f'name = "x"\n[trigger]\n{trigger}\n{base}')
        assert any(g.startswith(says) for g in got), f"{trigger}: {got}"


def test_each_step_and_its_fields_are_checked():
    head = 'name = "x"\n[trigger]\nkind = "canary"\n'
    for steps, says in [
        ('[[step]]\ncall = { machine = "m" }', "step 1 (step1).call: running an extension's command is version 2"),
        ('[[step]]\npost = { text = "x" }', "step 1 (step1).post: where: a channel"),
        ('[[step]]\npost = { channel = "security", text = "x" }', "step 1 (step1).post.channel: a channel, like"),
        ('[[step]]\npost = { channel = "#s" }', "step 1 (step1).post.text: required"),
        ('[[step]]\npost = { channel = "#s", text = "x", colour = "red" }', "step 1 (step1).post.colour: not a post"),
        ('[[step]]\npost = { channel = "#s", text = "x" }\nwake = { agent = "a", instructions = "y" }',
         "step 1 (step1): one kind of step"),
        ('[[step]]\nid = "Say!"\nstop = {}', "step 1.id: a short id"),
        ('[[step]]\nid = "a"\nstop = {}\n[[step]]\nid = "a"\nstop = {}', "step 2.id: 'a' is an earlier step's id too"),
        ('[[step]]\nask = { person = "james", text = "?", options = ["only one"] }',
         "step 1 (step1).ask.options: 2 to 6 answers"),
        ('[[step]]\nwait = { for = "time" }', "step 1 (step1).wait.minutes: a wait for time says how long"),
        ('[[step]]\nwait = { for = "time", minutes = 99999 }', "step 1 (step1).wait.minutes: 1 to 10080"),
        ('[[step]]\nwait = { for = "reply" }', "step 1 (step1).wait.in: steps.<id>.post"),
        ('[[step]]\nwait = { for = "dawn", minutes = 5 }', "step 1 (step1).wait.for: reply or time"),
        ('[[step]]\npanel = { person = "james" }', "step 1 (step1).panel: one of thread, project, page"),
        ('[[step]]\npanel = { person = "james", page = "http://x" }', "step 1 (step1).panel.page: an https:// link"),
        ('[[step]]\npanel = { person = "james", extension = "screen" }', "step 1 (step1).panel.pane: which"),
        ('[[step]]\nstop = { as = "maybe" }', "step 1 (step1).stop.as: done or failed"),
        ('[[step]]\npost = { channel = "#s", text = "{{ steps.ask.choice }}" }',
         "step 1 (step1).post.text: 'steps.ask.choice': no earlier step 'ask'"),
        ('[[step]]\nid = "say"\npost = { channel = "#s", text = "x" }\n'
         '[[step]]\npost = { channel = "#s", text = "{{ steps.say.choice }}" }',
         "step 2 (step2).post.text: 'steps.say.choice': a post step gives post"),
        ('[[step]]\npost = { channel = "#s", text = "{{ memo }}" }', "step 1 (step1).post.text: 'memo': event."),
        ('[[step]]\nif = [{ field = "event.n", above = "ten" }]\nstop = {}', "step 1 (step1).if[1].above: a number"),
        ('[[step]]\nif = [{ field = "event.n", is = 1, has = 2 }]\nstop = {}', "step 1 (step1).if[1]: {field, and one"),
        ('[[step]]\nid = "say"\npost = { channel = "#s", text = "x" }\n'
         '[[step]]\nwake = { agent = "a", instructions = "y", thread = "steps.say.run" }',
         "step 2 (step2).wake.thread: steps.<an earlier step's id>.post"),
    ]:
        got = problems(head + steps)
        assert any(g.startswith(says) for g in got), f"{steps}: {got}"


def test_the_whole_file_is_checked_at_once():
    got = problems('nam = "x"\non = "yes"\n[trigger]\nkind = "email"\n')
    assert got[:4] == ["nam: not a workflow's field: name, on, trigger and step are", "name: a name, up to 80 characters",
                       "on: true or false", "trigger.kind: one of webhook, canary, schedule, event"]
    assert "step: at least one [[step]]" in got
    assert problems("name = ") == [": Invalid value (at end of document)"]            # TOML's own, with where
    assert problems('name = "x"\n' + "#" * (wf.MAX_BYTES + 1)) == [": a workflow is at most 64 KB"]
    many = "".join(f'[[step]]\nid = "s{n}"\nstop = {{}}\n' for n in range(wf.MAX_STEPS + 1))
    assert "step: at most 50 steps" in problems('name = "x"\n[trigger]\nkind = "canary"\n' + many)


def test_cron_fields():
    assert wf.cron_values("*/15", 0, 59) == {0, 15, 30, 45}
    assert wf.cron_values("1-5", 0, 7) == {1, 2, 3, 4, 5}
    assert wf.cron_values("0,30", 0, 59) == {0, 30}
    assert wf.cron_values("5/20", 0, 59) == {5, 25, 45}
    for bad in ("60", "5-1", "*/0", "a", "1-", ""):
        assert wf.cron_values(bad, 0, 59) is None, bad
    assert wf.cron_problem("0 8 * * 1-5") is None


def test_the_schema_names_what_each_step_gives():
    assert wf.SCHEMA["steps"]["ask"]["gives"] == ["choice", "answer", "by", "post"]
    assert set(wf.SCHEMA["triggers"]) == {"webhook", "canary", "schedule", "event"}
    assert "item.moved" in wf.SCHEMA["board_events"]
