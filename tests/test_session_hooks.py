"""Extensions with [sessions] (MB-39, thread 2255): the node asks them what to add to each run's environment
before it starts (rota's account), keeps only the variables their manifest names, and tells them how the run
ended with its account's limits. Core checks the manifest; the Rust node's side is tested in node/."""

import pytest

from messageboard.extensions.manifest import ManifestError, parse

from .test_extensions import MINIMAL, SERVICE

SESSIONS = '\n[sessions]\nenv = ["CLAUDE_CODE_OAUTH_TOKEN"]\n'


def test_the_manifest_says_what_a_run_may_be_given():
    m = parse(MINIMAL + SESSIONS)
    assert m.sessions.env == ["CLAUDE_CODE_OAUTH_TOKEN"] and m.sessions.harnesses == ["claude"]
    for bad in ("MB_TOKEN", "PATH", "lower"):
        with pytest.raises(ManifestError, match="can't be set on a run"):
            parse(MINIMAL + SESSIONS.replace("CLAUDE_CODE_OAUTH_TOKEN", bad))
    with pytest.raises(ManifestError, match="need a process"):
        parse(SERVICE + SESSIONS)


def test_a_folder_of_its_own_goes_first_on_a_runs_path_never_path_itself():
    """MB-708 (James, thread 8446 [27013]): github's `gh` shim goes first on a run's PATH through `path`, folders
    inside the extension's own state folder, so no extension sets PATH and a second one can't silently win."""
    assert parse(MINIMAL + SESSIONS).sessions.path == []
    m = parse(MINIMAL + SESSIONS + 'path = ["app/bin", "tools"]\n')
    assert m.sessions.path == ["app/bin", "tools"]
    for bad in ("/usr/local/bin", "../bin", "app/../../bin", "./bin", "app//bin", "", "bin dir", "a\\b"):
        with pytest.raises(ManifestError, match="sessions.path"):
            parse(MINIMAL + SESSIONS + f'path = ["{bad}"]\n')
    with pytest.raises(ManifestError, match="appears twice"):
        parse(MINIMAL + SESSIONS + 'path = ["bin", "bin"]\n')
