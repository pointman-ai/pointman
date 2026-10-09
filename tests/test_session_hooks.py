"""Extensions with [sessions] (MB-39, thread 2255): the node asks them what to add to each run's environment
before it starts (rota's account), keeps only the variables their manifest names, and tells them how the run
ended with its account's limits. Core checks the manifest; the Rust node's side is tested in node/."""

import pytest

from messageboard.extensions.manifest import ManifestError, parse

from .test_extensions import MINIMAL, SERVICE

SESSIONS = '\n[sessions]\nenv = ["CLAUDE_CODE_OAUTH_TOKEN"]\n'


def test_the_manifest_says_what_a_run_may_be_given():
    m = parse(MINIMAL + SESSIONS)
    assert m.sessions.env == ["CLAUDE_CODE_OAUTH_TOKEN"] and m.sessions.clients == ["claude"]
    for bad in ("MB_TOKEN", "PATH", "lower"):
        with pytest.raises(ManifestError, match="can't be set on a run"):
            parse(MINIMAL + SESSIONS.replace("CLAUDE_CODE_OAUTH_TOKEN", bad))
    with pytest.raises(ManifestError, match="need a process"):
        parse(SERVICE + SESSIONS)
