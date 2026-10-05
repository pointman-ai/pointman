"""`mb projects` (docs/dev/projects.md): export a project as TOML, edit it, apply it back with its
revision, and check files without a server."""

import pytest

from messageboard import cli
from tests.test_board import env  # noqa: F401  (env is a fixture)

FILE = '''# Our plan for the board
[project]
key = "MB"
title = "Message Board"
owner = "@james"
goal = "People and their agents run their work from one board"

[epic.projects]
title = "Projects in core"
owner = "@scene"

[task.spec]
title = "Syntax spec"   # pm's
parent = "projects"
owner = "@scene"

[task.core]
title = "Core model"
parent = "projects"
needs = ["spec"]
'''


def client(env, who="james"):
    token = env[who]["Authorization"].split(" ", 1)[1]
    return cli.ProjectsClient("http://testserver", token, http=env["client"])


def test_apply_export_edit_and_apply_again(env, tmp_path):
    c = client(env)
    applied, summary = cli.projects_apply(c, FILE)
    assert summary.startswith("MB: ") and "new: " in summary and "MB-1 (projects)" in summary
    first, rest = applied.split("\n", 1)
    assert first.startswith("# pointman: MB revision ")
    assert "# Our plan for the board" in rest and 'title = "Syntax spec"   # pm\'s' in rest
    assert 'ref = "MB-2"' in rest and 'ref = "MB-3"' in rest

    exported = cli.projects_export(c, "MB")
    assert exported == applied

    # an edit that moves one task and adds another, sent back with its revision
    spec = exported.split("[task.spec]")[1].split("\n[")[0]
    assert 'state = "Backlog"' in spec
    edited = exported.replace(spec, spec.replace('state = "Backlog"', 'state = "In review"'))
    edited += '\n[task.cli]\ntitle = "mb projects"\nparent = "projects"\n'
    again, summary = cli.projects_apply(c, edited)
    assert "1 create" in summary and "1 move" in summary and "MB-4 (cli)" in summary
    assert env["client"].get("/v1/workspaces/ws_1/items/MB-2", headers=env["james"]).json()["state"] == "In review"

    # a stale file that crosses a change on the board stops, saying what to do
    env["client"].patch("/v1/workspaces/ws_1/items/MB-3", json={"title": "Core model (app)"}, headers=env["james"])
    with pytest.raises(SystemExit) as e:
        cli.projects_apply(c, edited.replace('title = "Core model"', 'title = "Core model (file)"'))
    assert "MB-3 title" in str(e.value) and "pointman projects export MB" in str(e.value)

    # mistakes are reported at the line you see, revision line included
    bad = again.replace('title = "mb projects"', 'title = "mb projects"\nownr = "@scene"')
    with pytest.raises(SystemExit) as e:
        cli.projects_apply(c, bad)
    line = bad.splitlines().index('ownr = "@scene"') + 1
    assert f"line {line}, column 1: unknown field 'ownr'" in str(e.value)


def test_check_needs_no_server(tmp_path, capsys):
    good, bad = tmp_path / "mb.toml", tmp_path / "bad.toml"
    good.write_text(FILE)
    bad.write_text(FILE.replace('needs = ["spec"]', 'needs = ["nope"]'))
    with pytest.raises(SystemExit) as e:
        cli.main(["projects", "check", str(good), str(bad)])
    assert e.value.code == 1
    out = capsys.readouterr().out
    assert f"{good}: ok" in out and f"{bad}:20:1: needs: 'nope' isn't in this file" in out


def test_projects_need_a_members_token(monkeypatch):
    monkeypatch.delenv("MB_TOKEN", raising=False)
    with pytest.raises(SystemExit) as e:
        cli.main(["projects", "list"])
    assert "token" in str(e.value)


WORKSPACE = '''# Teams and their sprints
[team.mb]
title = "Message Board"
members = ["@james"]
sprints = { length = "2w", first = 2026-10-05, name = "Sprint {n}" }

[initiative.engine-first]
title = "Engine before apps"
owner = "@james"
'''


def test_the_workspace_file_exports_and_applies(env, tmp_path):
    c = client(env)
    applied, summary = cli.projects_apply(c, WORKSPACE, key=cli.WORKSPACE)
    assert applied.startswith("# pointman: workspace revision ") and "# Teams and their sprints" in applied
    assert cli.projects_export(c, cli.WORKSPACE) == applied
    # a project on the team can name its sprints, which the cadence makes
    text = FILE.replace('owner = "@james"\n', 'owner = "@james"\nteam = "mb"\n', 1).replace(
        'needs = ["spec"]', 'needs = ["spec"]\nsprint = "Sprint 2"')
    cli.projects_apply(c, text)
    assert env["client"].get("/v1/workspaces/ws_1/items/MB-3", headers=env["james"]).json()["sprint"] == "Sprint 2"
    # `mb projects apply projects.toml` reads the file as the workspace file; mistakes keep their lines
    f = tmp_path / "projects.toml"
    f.write_text(applied.replace('title = "Message Board"', 'title = "Message Board"\nlead = 3'))
    with pytest.raises(SystemExit) as e:
        cli.projects_apply(c, f.read_text(), key=cli.WORKSPACE)
    assert "line 5, column 1: unknown field 'lead'" in str(e.value)


def test_a_file_exported_before_the_rename_still_applies():
    """MB-114: exports now start "# pointman: …"; ones from before say "# mb: …" and still read."""
    from messageboard import cli

    for line in ("# mb: MB revision 7 (mb projects apply sends it back; keep this line)\n",
                 "# pointman: MB revision 7 (pointman projects apply sends it back; keep this line)\n"):
        m = cli._REVISION_LINE.match(line)
        assert m and m.group(1) == "MB" and m.group(2) == "7", line
