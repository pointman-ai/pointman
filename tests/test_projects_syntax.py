"""The projects syntax (docs/dev/projects.md): parsing project and workspace files, errors with their
place, writing files back with comments kept, and the three-way diff into core's operations."""

import datetime as dt
import re
from pathlib import Path

import pytest

from messageboard.projects import (Cadence, ProjectFile, ProjectFileError, diff, from_api, parse_project,
                                   parse_workspace, render_project, render_workspace)
from messageboard.projects.model import parse_rule

SPEC = Path(__file__).resolve().parents[1] / "docs" / "dev" / "projects.md"
BLOCKS = re.findall(r"```toml\n(.*?)```", SPEC.read_text(), re.S)
WORKSPACE, MB, SPARK, KINDS = BLOCKS[:4]


def problems(text, workspace=False):
    with pytest.raises(ProjectFileError) as e:
        (parse_workspace if workspace else parse_project)(text)
    return [(p.line, p.column, p.message) for p in e.value.problems]


# ---- the spec's own examples -------------------------------------------------------------------

def test_spec_examples_parse():
    ws = parse_workspace(WORKSPACE)
    assert ws["teams"]["spark"]["led_by"] == "linear"
    assert ws["initiatives"]["engine-first"]["owner"] == "@james"
    mb = parse_project(MB, ws["kinds"])
    assert mb.project["key"] == "MB"
    assert mb.mirrors["github"]["repo"] == "jamescalam/message-board"
    assert mb.milestones["projects-v1"]["target"] == "2026-10-31"
    items = {i["slug"]: i for i in mb.items}
    assert items["projects"]["level"] == "epic" and items["projects"]["ref"] == "MB-12"
    assert items["syntax-spec"]["state"] == "In review"
    assert items["label-sync-bug"] == {
        "slug": "label-sync-bug", "level": "task", "kind": "bug",
        "title": "Linear sync drops labels the other side doesn't have", "parent": "tracker-maps",
        "owner": "@patchbay", "priority": "high"}
    spark = parse_project(SPARK, ws["kinds"])
    assert spark.items[1]["x"] == {"linear": {"estimate_scale": "fibonacci"}}
    kinds = parse_workspace(KINDS)["kinds"]
    assert kinds["bug"]["states"] == kinds["task"]["states"]
    assert kinds["feature"]["done_when"] == ["pr.merged", "deploy.succeeded"]


@pytest.mark.parametrize("text", [MB, SPARK])
def test_round_trips(text):
    pf = parse_project(text)
    assert render_project(pf, text) == text          # nothing changed: the file comes back as written
    again = parse_project(render_project(pf))         # a fresh file carries the same items
    assert (again.project, again.mirrors, again.milestones, again.items) == \
           (pf.project, pf.mirrors, pf.milestones, pf.items)


# ---- writing back -------------------------------------------------------------------------------

def test_render_adds_refs_and_keeps_comments():
    text = '''# our plan
[project]
key = "MB"
title = "Message Board"

[task.a]
title = "First"   # keep me
# and me

[task.b]
title = "Second"
needs = ["a"]
'''
    pf = parse_project(text)
    pf.items[0]["ref"], pf.items[1]["ref"] = "MB-1", "MB-2"
    pf.items[1]["state"] = "In progress"
    out = render_project(pf, text)
    assert "# our plan" in out and 'title = "First"   # keep me' in out and "# and me" in out
    again = parse_project(out)
    assert [i["ref"] for i in again.items] == ["MB-1", "MB-2"]
    assert again.items[1]["state"] == "In progress"


def test_render_takes_out_items_and_fields_no_longer_there():
    pf = parse_project(MB)
    pf.items = [i for i in pf.items if i["slug"] != "label-sync-bug"]
    del next(i for i in pf.items if i["slug"] == "core-model")["done_when"]
    out = render_project(pf, MB)
    assert "label-sync-bug" not in out
    assert "done_when" not in out.split("[task.core-model]")[1].split("[task.")[0]
    assert "# The Message Board's own engineering" in out


def test_long_bodies_are_multiline_strings():
    pf = parse_project('[project]\nkey = "MB"\ntitle = "x"\n[task.a]\ntitle = "A"\n')
    pf.items[0]["body"] = "Line one.\nLine two."
    out = render_project(pf)
    assert '"""' in out
    assert parse_project(out).items[0]["body"] == "Line one.\nLine two."


def test_reading_a_file_back_leaves_bodies_as_they_are():
    # The writer puts a newline before a multi-line body's closing """. Read back, it used to count as an
    # edit, so applying the file just read rewrote every multi-line body on the board (MB-177).
    current = [{"ref": "MB-1", "slug": "a", "level": "task", "title": "A", "state": "Todo",
                "body": "Line one.\nLine two."}]
    pf = parse_project('[project]\nkey = "MB"\ntitle = "x"\n')
    pf.items = [dict(current[0])]
    text = render_project(pf)
    assert diff(parse_project(text).items, current, current) == ([], [])


# ---- errors and where they are ------------------------------------------------------------------

HEAD = '[project]\nkey = "MB"\ntitle = "Message Board"\n'


def test_a_toml_syntax_error_has_its_place():
    [(line, col, msg)] = problems(HEAD + '[task.a]\ntitle = "A\n')
    assert (line, col) == (5, 11) and msg == "Illegal character '\\n'"


def test_unknown_fields_and_tables_are_named_with_a_hint():
    found = problems(HEAD + '[taks.a]\ntitle = "A"\n[task.b]\ntitle = "B"\nownr = "@pm"\n')
    assert (4, 1, "unknown table [taks] (did you mean 'task'?); a project file holds [project], "
                  "[milestone.*], [epic.*] and [task.*]") in found
    assert any(line == 8 and "unknown field 'ownr' (did you mean 'owner'?)" in msg
               for line, _, msg in found)


def test_wrong_types_say_what_they_should_be():
    found = problems(HEAD + '[task.a]\ntitle = "A"\ndeadline = "2026-10-20"\nowner = "pm"\n'
                            'doers = "@pm"\nappetite = "3 weeks"\n')
    msgs = {line: msg for line, _, msg in found}
    assert "a date, like 2026-10-31 (no quotes)" in msgs[6]
    assert 'a member, like "@james"' in msgs[7]
    assert "a list of members" in msgs[8]
    assert "duration" in msgs[9]


def test_states_kinds_and_outcomes_are_checked():
    found = problems(HEAD + '[task.a]\ntitle = "A"\nstate = "Doing"\n'
                            '[task.b]\ntitle = "B"\nkind = "epic"\n'
                            '[task.c]\ntitle = "C"\nstate = "In progress"\noutcome = "completed"\n')
    msgs = {line: msg for line, _, msg in found}
    assert msgs[6].startswith("task has no state 'Doing'; its states are Triage, Backlog")
    assert msgs[9] == "kind 'epic' is for a epic, not a task"
    assert msgs[13] == "an outcome needs a done or dropped state"


def test_state_names_are_matched_ignoring_case():
    pf = parse_project(HEAD + '[task.a]\ntitle = "A"\nstate = "in review"\n')
    assert pf.items[0]["state"] == "In review"


def test_references_are_checked():
    found = problems(HEAD + '[epic.e]\ntitle = "E"\nparent = "t"\n'
                            '[task.t]\ntitle = "T"\nneeds = ["nope", "MB-9"]\nmilestone = "v1"\n'
                            '[task.t2]\ntitle = "T2"\nparent = "t"\nneeds = ["t2"]\n')
    msgs = [m for _, _, m in found]
    assert "an epic's parent can't be a task" in " ".join(msgs).replace("a epic", "an epic")
    assert "needs: 'nope' isn't in this file" in msgs
    assert "milestone 'v1' isn't in this file" in msgs
    assert "'t2' can't needs itself" in msgs


def test_slugs_are_unique_across_levels_and_refs_within_the_file():
    found = problems(HEAD + '[epic.a]\ntitle = "E"\nref = "MB-1"\n[task.a]\ntitle = "T"\n'
                            '[task.b]\ntitle = "B"\nref = "MB-1"\n')
    msgs = [m for _, _, m in found]
    assert "'a' is already used by [epic.a]" in msgs
    assert "ref MB-1 is also on 'a'" in msgs


def test_loops_are_caught():
    found = problems(HEAD + '[task.a]\ntitle = "A"\nparent = "b"\n[task.b]\ntitle = "B"\nparent = "a"\n')
    assert any("its own ancestor" in m for _, _, m in found)
    found = problems(HEAD + '[task.a]\ntitle = "A"\nneeds = ["b"]\n[task.b]\ntitle = "B"\nneeds = ["a"]\n')
    assert any(m.startswith("needs go round in a circle: a → b → a") for _, _, m in found)


def test_every_problem_is_reported_at_once():
    found = problems('[project]\ntitle = "No key"\n[task.a]\nowner = "@pm"\n[task.b]\ntitle = 3\n')
    assert len(found) == 3


def test_sub_epics_and_subtasks():
    pf = parse_project(HEAD + '[epic.umbrella]\ntitle = "U"\n[epic.part]\ntitle = "P"\nparent = "umbrella"\n'
                              '[task.t]\ntitle = "T"\nparent = "part"\n[task.sub]\ntitle = "S"\nparent = "t"\n')
    assert [(i["slug"], i.get("parent")) for i in pf.items] == [
        ("umbrella", None), ("part", "umbrella"), ("t", "part"), ("sub", "t")]


# ---- the workspace file -------------------------------------------------------------------------

def test_workspace_kinds_start_from_others_and_are_checked():
    ws = parse_workspace('[kind.chore]\nlike = "task"\nstale_after = "10d"\n')
    assert ws["kinds"]["chore"]["level"] == "task" and ws["kinds"]["chore"]["stale_after"] == "10d"
    found = problems('[kind.odd]\nlevel = "task"\nstates = [{ name = "Doing", category = "busy" }]\n',
                     workspace=True)
    assert any("category from triage · backlog" in m for _, _, m in found)
    found = problems('[team.mb]\ntitle = "MB"\nsprints = { length = "2w", first = 2026-10-05, name = "S" }\n',
                     workspace=True)
    assert found == [(3, 1, 'a sprint name needs {n} for its number, like "Sprint {n}"')]


def test_sprint_cadence_names_and_dates():
    c = Cadence.from_table({"length": "2w", "first": dt.date(2026, 10, 5), "name": "Sprint {n}"})
    assert c.sprint(1) == {"number": 1, "name": "Sprint 1", "start": "2026-10-05", "end": "2026-10-18"}
    assert c.sprint(3)["start"] == "2026-11-02"
    assert c.number_on(dt.date(2026, 10, 18)) == 1 and c.number_on(dt.date(2026, 10, 19)) == 2
    assert c.number_on(dt.date(2026, 10, 1)) is None


def test_done_when_rules():
    assert parse_rule("link.added host=youtube.com") == ("link.added", {"host": "youtube.com"})
    with pytest.raises(ValueError):
        parse_rule("pr.landed")
    found = problems(HEAD + '[task.a]\ntitle = "A"\ndone_when = ["pr.merged", "pr.landed"]\n')
    assert found == [(6, 1, "done_when 'pr.landed': unknown event 'pr.landed'")]


# ---- the diff -----------------------------------------------------------------------------------

def items(text):
    return parse_project(HEAD + text).items


CURRENT = items('[epic.e]\ntitle = "E"\nref = "MB-1"\nstate = "Building"\n'
                '[task.a]\ntitle = "A"\nparent = "e"\nref = "MB-2"\nstate = "Todo"\n'
                '[task.b]\ntitle = "B"\nref = "MB-3"\nstate = "Done"\n')


def test_diff_creates_new_items_parents_first():
    parsed = items('[task.sub]\ntitle = "Sub"\nparent = "new"\n[task.new]\ntitle = "New"\nparent = "e2"\n'
                   '[epic.e2]\ntitle = "E2"\n')
    ops, conflicts = diff(parsed, [])
    assert conflicts == []
    assert [(o["op"], o["slug"]) for o in ops] == [("create", "e2"), ("create", "new"), ("create", "sub")]
    assert ops[1]["fields"] == {"title": "New", "parent": "e2", "kind": "task"}


def test_diff_updates_moves_and_renames_by_ref():
    parsed = items('[epic.e]\ntitle = "E"\nref = "MB-1"\nstate = "Building"\n'
                   '[task.renamed]\ntitle = "A, clearer"\nparent = "e"\nref = "MB-2"\nstate = "In progress"\n'
                   'priority = "high"\n'
                   '[task.b]\ntitle = "B"\nref = "MB-3"\nstate = "Done"\n')
    ops, conflicts = diff(parsed, CURRENT, base=CURRENT)
    assert conflicts == []
    assert ops == [
        {"op": "update", "ref": "MB-2", "fields": {"title": "A, clearer", "priority": "high", "slug": "renamed"}},
        {"op": "move", "ref": "MB-2", "to": "In progress", "reason": "file"},
    ]


def test_diff_never_undoes_what_happened_since_the_file_was_read():
    now = [dict(i) for i in CURRENT]
    now[1]["state"] = "In review"              # evidence moved it while the file was being edited
    parsed = items('[epic.e]\ntitle = "E"\nref = "MB-1"\nstate = "Building"\n'
                   '[task.a]\ntitle = "A"\nparent = "e"\nref = "MB-2"\nstate = "Todo"\nlabels = ["ui"]\n'
                   '[task.b]\ntitle = "B"\nref = "MB-3"\nstate = "Done"\n')
    ops, conflicts = diff(parsed, now, base=CURRENT)
    assert conflicts == []
    assert ops == [{"op": "update", "ref": "MB-2", "fields": {"labels": ["ui"]}}]


def test_diff_reports_a_field_changed_on_both_sides():
    now = [dict(i) for i in CURRENT]
    now[1]["title"] = "A (from the app)"
    now[1]["state"] = "In progress"
    parsed = items('[epic.e]\ntitle = "E"\nref = "MB-1"\nstate = "Building"\n'
                   '[task.a]\ntitle = "A (from the file)"\nparent = "e"\nref = "MB-2"\nstate = "Canceled"\n'
                   '[task.b]\ntitle = "B"\nref = "MB-3"\nstate = "Done"\n')
    ops, conflicts = diff(parsed, now, base=CURRENT)
    assert ops == []
    assert {(c["field"], c["file"], c["current"]) for c in conflicts} == {
        ("title", "A (from the file)", "A (from the app)"), ("state", "Canceled", "In progress")}


def test_diff_drops_open_items_taken_out_but_only_with_a_base():
    parsed = items('[epic.e]\ntitle = "E"\nref = "MB-1"\nstate = "Building"\n')
    ops, _ = diff(parsed, CURRENT, base=CURRENT)
    assert ops == [{"op": "drop", "ref": "MB-2"}]          # MB-3 is done already: nothing to do
    ops, _ = diff(parsed, CURRENT)                          # no base: nothing is dropped
    assert ops == []


def test_diff_leaves_state_alone_when_the_file_has_none():
    parsed = items('[epic.e]\ntitle = "E"\nref = "MB-1"\n'
                   '[task.a]\ntitle = "A"\nparent = "e"\nref = "MB-2"\n'
                   '[task.b]\ntitle = "B"\nref = "MB-3"\n')
    assert diff(parsed, CURRENT, base=CURRENT) == ([], [])


def test_diff_matches_by_slug_before_refs_are_written_back():
    parsed = items('[epic.e]\ntitle = "E"\n[task.a]\ntitle = "A"\nparent = "e"\n[task.b]\ntitle = "B"\n')
    ops, conflicts = diff(parsed, CURRENT, base=CURRENT)
    assert (ops, conflicts) == ([], [])


def test_diff_x_merges_per_tool_refs_resolve_and_unknown_refs_conflict():
    now = [dict(i) for i in CURRENT]
    now[1]["x"] = {"linear": {"cycle": 87}, "github": {"number": 4}}
    parsed = items('[epic.e]\ntitle = "E"\nref = "MB-1"\nstate = "Building"\n'
                   '[task.a]\ntitle = "A"\nparent = "MB-1"\nref = "MB-2"\nstate = "Todo"\n'
                   'x.linear.cycle = 88\n'
                   '[task.z]\ntitle = "Z"\nref = "MB-99"\n')
    ops, conflicts = diff(parsed, now, base=now)
    # parent "MB-1" is the same item as "e"; x.github is left alone; MB-3 is done, so not dropped
    assert ops == [{"op": "update", "ref": "MB-2", "fields": {"x.linear": {"cycle": 88}}}]
    assert conflicts == [{"ref": "MB-99", "field": "ref", "message": "MB-99 isn't an item in this project"}]


def test_from_api_turns_core_items_into_file_items():
    api = [
        {"id": "item_1", "ref": "MB", "level": "project", "kind": "project", "title": "MB", "state": "Active",
         "category": "active", "rank": "a"},
        {"id": "item_2", "ref": "MB-1", "slug": "e", "level": "epic", "kind": "epic", "title": "E",
         "state": "Building", "category": "active", "parent": "item_1", "doers": [], "x": {}, "rank": "b",
         "revision": 3, "ready": True, "attention": []},
        {"id": "item_3", "ref": "MB-2", "level": "task", "kind": "bug", "title": "Write the parser",
         "state": "Todo", "category": "todo", "parent": "item_2", "needs": ["MB-1", "ALA-7"],
         "done_when": ["pr.merged"], "lead": "pm", "project": "MB",
         "owner": "pm", "doers": ["scene"], "rank": "c", "revision": 1, "ready": False, "attention": ["blocked"]},
    ]
    assert from_api(api) == [
        {"ref": "MB-1", "slug": "e", "level": "epic", "kind": "epic", "title": "E", "state": "Building"},
        {"ref": "MB-2", "slug": "write-the-parser", "level": "task", "kind": "bug", "title": "Write the parser",
         "state": "Todo", "parent": "e", "needs": ["e", "ALA-7"], "owner": "@pm", "doers": ["@scene"]},
    ]
    pf = parse_project(render_project(ProjectFile(project={"key": "MB", "title": "MB"}, items=from_api(api))))
    assert diff(pf.items, from_api(api), base=from_api(api)) == ([], [])


def test_workspace_file_round_trips():
    ws = parse_workspace(WORKSPACE)
    assert render_workspace(ws, WORKSPACE) == WORKSPACE
    assert parse_workspace(render_workspace(ws)) == ws
    # the built-in kinds aren't written out; changed or new ones are, states and all
    assert "[kind." not in render_workspace(parse_workspace(KINDS))
    text = ('[kind.chore]\nlike = "task"\nstale_after = "10d"\n'
            '[kind.video]\nlevel = "project"\ndone_when = ["link.added host=youtube.com"]\nstates = [\n'
            '  { name = "Script", category = "active" },\n  { name = "Cut review", category = "review" },\n'
            '  { name = "Published", category = "done" },\n]\n')
    ws = parse_workspace(text)
    out = render_workspace(ws)
    assert '{name = "Cut review", category = "review"}' in out
    assert parse_workspace(out) == ws
    ws["teams"]["film"] = {"title": "Film", "members": ["@james"], "mirrors": {}}
    out = render_workspace(ws, text)
    assert out.startswith('[kind.chore]\nlike = "task"') and "[team.film]" in out
    assert parse_workspace(out)["teams"]["film"]["members"] == ["@james"]


def test_a_sprint_number_from_its_name():
    c = Cadence.from_table({"length": "1w", "first": "2026-10-05", "name": "Week {n} build"})
    assert c.number_in("Week 3 build") == 3 and c.sprint(3)["name"] == "Week 3 build"
    assert c.number_in("Week 3") is None and c.number_in("Week 03 build") is None
    assert c.number_in("Sprint 3") is None


def test_a_projects_goal_and_its_outcome():
    pf = parse_project(HEAD + 'goal = "Run our work from one board"\n')
    assert pf.project["goal"] == "Run our work from one board"
    found = problems(HEAD + 'outcome = "Run our work from one board"\n')
    assert found == [(4, 1, "outcome is how a project closed: one of completed, not_planned, duplicate; "
                            "what it's for goes in goal")]
    pf = parse_project(HEAD + 'state = "Done"\noutcome = "completed"\n')
    assert pf.project["outcome"] == "completed"


def test_every_field_has_a_doc():
    """The Settings page documents the files from model.FIELD_DOCS (MB-384): one for each field, none for a field
    that's gone. A kind's own keys are the ones parse_workspace reads, not kept under its x."""
    from messageboard.projects import model, syntax

    fields = {"project": model.PROJECT_FIELDS, "milestone": model.MILESTONE_FIELDS, "item": model.ITEM_FIELDS,
              "team": syntax.TEAM_FIELDS, "initiative": syntax.INITIATIVE_FIELDS, "kind": syntax.KIND_FIELDS}
    assert set(model.FIELD_DOCS) == set(fields)
    for table, names in fields.items():
        assert set(model.FIELD_DOCS[table]) == set(names), table
        assert all(doc.endswith(".") for doc in model.FIELD_DOCS[table].values()), table
    kinds = syntax.parse_workspace('[kind.chore]\nlike = "task"\nstale_after = "3d"\ndone_when = ["pr.merged"]\n'
                                   'level = "task"\nstates = [{ name = "Todo", category = "todo" }]\nsize = 3\n')["kinds"]
    assert kinds["chore"]["x"] == {"size": 3}
