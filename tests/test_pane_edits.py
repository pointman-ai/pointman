"""Pane edits apply in order, all or none (typed/pane_edits.py; TYPES-9): every case in proto/fixtures/panes/edits.json,
which the node, the SDKs' stand-ins and the apps check too."""

import json
from pathlib import Path

import pytest
from google.protobuf import json_format

from messageboard.typed import pane_edits

CASES = json.loads((Path(__file__).resolve().parents[1] / "proto/fixtures/panes/edits.json").read_text())["cases"]


@pytest.mark.parametrize("case", CASES, ids=[c["title"] for c in CASES])
def test_each_case_applies_as_written_or_is_refused_whole(case):
    content, edits = pane_edits.from_json(case["content"], case["edits"])
    if "refused" in case:
        with pytest.raises(ValueError):
            pane_edits.apply(content, edits)
        return
    assert json_format.MessageToDict(pane_edits.apply(content, edits)) == case["after"]
    assert json_format.MessageToDict(content) == case["content"]          # a copy: what it had stays as it was
