"""`pointman projects check` (docs/dev/projects.md): files checked without a server. Export and apply
are the Rust `pointman`'s (node/src/cli/board.rs), which passes check on to the Python one."""

import pytest

from messageboard import cli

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


def test_check_needs_no_server(tmp_path, capsys):
    good, bad = tmp_path / "mb.toml", tmp_path / "bad.toml"
    good.write_text(FILE)
    bad.write_text(FILE.replace('needs = ["spec"]', 'needs = ["nope"]'))
    with pytest.raises(SystemExit) as e:
        cli.main(["projects", "check", str(good), str(bad)])
    assert e.value.code == 1
    out = capsys.readouterr().out
    assert f"{good}: ok" in out and f"{bad}:20:1: needs: 'nope' isn't in this file" in out
    # an exported file's lines are counted with its revision line; projects.toml is the workspace file
    exported, workspace = tmp_path / "exported.toml", tmp_path / "projects.toml"
    exported.write_text("# pointman: MB revision 7 (pointman projects apply sends it back; keep this line)\n"
                        + bad.read_text())
    workspace.write_text('[team.mb]\ntitle = "Message Board"\nmembers = ["@james"]\n')
    with pytest.raises(SystemExit) as e:
        cli.main(["projects", "check", str(exported), str(workspace)])
    out = capsys.readouterr().out
    assert e.value.code == 1 and f"{exported}:21:1: needs: 'nope'" in out and f"{workspace}: ok" in out


def test_a_file_exported_before_the_rename_still_applies():
    """MB-114: exports now start "# pointman: …"; ones from before say "# mb: …" and still read."""
    for line in ("# mb: MB revision 7 (mb projects apply sends it back; keep this line)\n",
                 "# pointman: MB revision 7 (pointman projects apply sends it back; keep this line)\n"):
        m = cli._REVISION_LINE.match(line)
        assert m and m.group(1) == "MB" and m.group(2) == "7", line
