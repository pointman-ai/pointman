"""Workflows, the file (docs/dev/workflows.md; MB-604): what a workflow says, checked whole, every problem with
where it is; the schema the editor reads; cron fields."""

import pytest

from messageboard.server import db
from messageboard.server import workflows as wf

# the channels the tests' workflows post in: a post step names its channel by id (ch_N), so where a workflow runs,
# made_channels makes them with these ids
CHANNELS = {"security": 9101, "eng": 9102, "tasks": 9103, "alerts": 9104, "deploys": 9105, "ops": 9106, "ci": 9107,
            "releases": 9108, "random": 9109}


def ch(name: str) -> str:
    """A test channel's ref: ch_N."""
    return f"ch_{CHANNELS[name]}"


def made_channels(conn, by: int, workspace_id: int = 1) -> None:
    """The CHANNELS, made by member `by` in the caller's transaction, with their fixed ids, so a file can name them (a
    channel's id comes from the posts' sequence otherwise; these are well past it)."""
    for name, cid in CHANNELS.items():
        conn.execute("""INSERT INTO channels (id, workspace_id, kind, name, created_by, created_at)
                        VALUES (?, ?, 'channel', ?, ?, ?)""", (cid, workspace_id, name, by, db.now()))


CANARY = """
name = "Canary fired"
on = true

[trigger]
kind = "canary"

[[step]]
id = "say"
post = { channel = "ch_9101", text = "Decoy {{ event.memo }} used from {{ event.src_ip }}" }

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


def sent(text: str) -> wf.Workflow:
    """A file sent to be saved or tried, which may be a step list (a kept one is a graph)."""
    return wf.parse(text, sent=True)


def problems(text: str) -> list[tuple[str, str, str]]:
    """Every problem with `text`, as (code, at, message): codes and places as docs/dev/workflow-graph.md, section 9."""
    with pytest.raises(wf.Problems) as e:
        sent(text)
    return [(p["code"], p["at"], p["message"]) for p in e.value.problems]


def has(got: list[tuple[str, str, str]], code: str, at: str, words: str = "") -> bool:
    return any(c == code and a == at and words in m for c, a, m in got)


def test_the_specs_canary_workflow_parses():
    w = sent(CANARY)
    assert (w.name, w.on, w.trigger, w.where) == ("Canary fired", True, {"kind": "canary"}, [])
    assert [(s.id, s.kind) for s in w.steps] == [("say", "post"), ("check", "wake"), ("ask", "ask"),
                                                 ("step4", "needs_you")]
    assert w.steps[3].when == [{"field": "steps.ask.choice", "is": 1}]


def test_each_trigger_and_its_fields_are_checked():
    base = '[[step]]\nstop = {}\n'
    assert sent('name = "x"\n[trigger]\nkind = "schedule"\ncron = "0 8 * * 1-5"\nzone = "Asia/Makassar"\n' + base)
    assert sent('name = "x"\n[trigger]\nkind = "event"\nevent = "item.moved"\n'
                    'where = [{ field = "event.to", is = "In review" }]\n' + base).where == [
        {"field": "event.to", "is": "In review"}]
    assert sent('name = "x"\n[trigger]\nkind = "webhook"\nverify = "hmac-sha256"\nheader = "X-Sig"\n' + base)
    # a step list's trigger is node t
    for trigger, code, at, says in [
        ('kind = "extension"', "E_UNKNOWN_KIND", "t", "an extension's events start workflows in version 2"),
        ('kind = "email"', "E_UNKNOWN_KIND", "t", "Unknown kind trigger.email"),
        ('kind = "schedule"\ncron = "0 25 * * *"', "E_LITERAL", "t.cron", "hour: '25' isn't 0–23"),
        ('kind = "schedule"\ncron = "every day"', "E_LITERAL", "t.cron", "five fields"),
        ('kind = "schedule"\ncron = "0 8 * * *"\nzone = "Mars/Olympus"', "E_LITERAL", "t.zone", "IANA time zone"),
        ('kind = "event"\nevent = "post.liked"', "E_LITERAL", "t.event", "isn't one of the board's events"),
        ('kind = "webhook"\nverify = "basic"', "E_LITERAL", "t.verify", "isn't a way to sign"),
        ('kind = "webhook"\nverify = "hmac-sha256"', "E_MISSING_INPUT", "t.header", "hmac-sha256 names the header"),
        ('kind = "canary"\ncron = "* * * * *"', "E_FIELD", "t.cron", "trigger.canary has no field cron"),
        ('kind = "event"\nevent = "post.created"\nwhere = [{ field = "steps.x.post", is = 1 }]',
         "E_LITERAL", "t.where", "'steps.x.post': a trigger's conditions read the event only"),
    ]:
        got = problems(f'name = "x"\n[trigger]\n{trigger}\n{base}')
        assert has(got, code, at, says), f"{trigger}: {got}"


def test_each_step_and_its_fields_are_checked():
    head = 'name = "x"\n[trigger]\nkind = "canary"\n'
    # a post that says only its text saves, as the spec's fixtures do; its run says where it's missing
    assert sent(head + '[[step]]\npost = { text = "x" }')
    for steps, code, at, says in [
        ('[[step]]\ncall = { machine = "m" }', "E_MISSING_INPUT", "step1.kind", "Required text input kind"),
        ('[[step]]\ncall = { kind = "scan" }', "E_LITERAL", "step1.kind", "isn't an extension's command"),
        ('[[step]]\ncall = { kind = "cve.scan", timeout_minutes = 0 }', "E_LITERAL", "step1.timeout_minutes",
         "0 minutes"),
        ('[[step]]\ncall = { kind = "cve.scan", host = "m" }', "E_FIELD", "step1.host", "call has no field host"),
        ('[[step]]\npost = { channel = "security", text = "x" }', "E_LITERAL", "step1.channel", "isn't a channel"),
        ('[[step]]\npost = { channel = "#security", text = "x" }', "E_LITERAL", "step1.channel", "named by its id"),
        ('[[step]]\npost = { channel = "ch_9101", thread = "Canary", text = "x" }', "E_LITERAL", "step1.thread",
         "isn't a post"),
        ('[[step]]\npost = { channel = "ch_9101" }', "E_MISSING_INPUT", "step1.text", "Required text input text"),
        ('[[step]]\npost = { channel = "ch_9101", text = "x", colour = "red" }', "E_FIELD", "step1.colour",
         "post has no field colour"),
        ('[[step]]\npost = { channel = "ch_9101", text = "x" }\nwake = { agent = "a", instructions = "y" }',
         "E_UNKNOWN_KIND", "step 1", "A step is one kind"),
        ('[[step]]\nid = "Say!"\nstop = {}', "E_LITERAL", "step 1.id", "lowercase letters, digits and _"),
        ('[[step]]\nid = "a"\nstop = {}\n[[step]]\nid = "a"\nstop = {}', "E_DUP_ID", "a", "Two nodes share the id a"),
        ('[[step]]\nask = { person = "james", text = "?", options = ["only one"] }', "E_LITERAL", "step1.options",
         "1 options"),
        ('[[step]]\nwait = { for = "time" }', "E_MISSING_INPUT", "step1.minutes", "A wait for time says how long"),
        ('[[step]]\nwait = { for = "time", minutes = 99999 }', "E_LITERAL", "step1.minutes", "99999 minutes"),
        ('[[step]]\nwait = { for = "reply" }', "E_MISSING_INPUT", "step1.reply_in", "A wait for a reply"),
        ('[[step]]\nwait = { for = "dawn", minutes = 5 }', "E_LITERAL", "step1.for", "a reply or a time"),
        ('[[step]]\npanel = { person = "james" }', "E_MISSING_INPUT", "step1", "a post's thread, a project, a page"),
        ('[[step]]\npanel = { person = "james", page = "http://x" }', "E_LITERAL", "step1.page", "https:// link"),
        ('[[step]]\npanel = { person = "james", extension = "screen" }', "E_MISSING_INPUT", "step1.pane",
         "Which of the extension's panes"),
        ('[[step]]\nstop = { as = "maybe" }', "E_LITERAL", "step1.as", "done or failed"),
        ('[[step]]\npost = { channel = "ch_9101", text = "{{ steps.ask.choice }}" }', "E_UNKNOWN_NODE",
         "ask.choice -> step1.text", "No node ask"),
        ('[[step]]\nid = "say"\npost = { channel = "ch_9101", text = "x" }\n'
         '[[step]]\npost = { channel = "ch_9101", text = "{{ steps.say.choice }}" }', "E_UNKNOWN_PORT",
         "say.choice -> step2.text", "post has no output choice"),
        ('[[step]]\npost = { channel = "ch_9101", text = "{{ memo }}" }', "E_UNKNOWN_NODE", "step1.text",
         "{{ memo }} names no node's port"),
        ('[[step]]\nif = [{ field = "event.n", above = "ten" }]\nstop = {}', "E_LITERAL", "if_step1.b",
         "above tests against a number"),
        ('[[step]]\nif = [{ field = "event.n", is = 1, has = 2 }]\nstop = {}', "E_LITERAL", "step1.if",
         "{field, and one test"),
        ('[[step]]\nid = "say"\npost = { channel = "ch_9101", text = "x" }\n'
         '[[step]]\nwake = { agent = "a", instructions = "y", thread = "steps.say.run" }', "E_UNKNOWN_PORT",
         "say.run", "post has no output run"),
        ('[[step]]\nid = "w"\nwake = { agent = "a", instructions = "y" }\n'
         '[[step]]\nask = { person = "james", text = "?", options = ["a", "b"], thread = "steps.w.run" }', "E_TYPE",
         "w.run -> step2.thread", "A text cannot feed a post"),
    ]:
        got = problems(head + steps)
        assert has(got, code, at, says), f"{steps}: {got}"
    # each problem says how to fix it
    assert all(p["fix"] for p in pytest.raises(wf.Problems, sent, head + '[[step]]\nstop = { as = "x" }')
               .value.problems)


def test_the_whole_file_is_checked_at_once():
    got = problems('nam = "x"\non = "yes"\n[trigger]\nkind = "email"\n')
    assert [(c, a) for c, a, _ in got[:4]] == [("E_FIELD", "nam"), ("E_MISSING_INPUT", "name"), ("E_LITERAL", "on"),
                                               ("E_MISSING_INPUT", "step")]
    assert has(got, "E_UNKNOWN_KIND", "t", "Unknown kind trigger.email")
    assert problems("name = ") == [("E_PARSE", "", "Not TOML: Invalid value (at end of document).")]
    assert problems('name = "x"\n' + "#" * (wf.MAX_BYTES + 1)) == [("E_PARSE", "", "A workflow is at most 64 KB.")]
    many = "".join(f'[[step]]\nid = "s{n}"\nstop = {{}}\n' for n in range(wf.MAX_STEPS + 1))
    assert has(problems('name = "x"\n[trigger]\nkind = "canary"\n' + many), "E_LIMIT", "", "the limit is 50")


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
    assert set(wf.SCHEMA["triggers"]) == {"webhook", "canary", "schedule", "event", "manual"}
    assert "item.moved" in wf.SCHEMA["board_events"]
