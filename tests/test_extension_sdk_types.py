"""The Python SDK's own types (TYPES-9; proto/tools/sdk_types.py): every message the extension protocol reaches, as
standard-library dataclasses, read and written in protobuf's standard JSON exactly as core's protobuf classes do it,
from the same fixtures (proto/fixtures/extension/<method>.json, proto/fixtures/panes/edits.json)."""

from __future__ import annotations

import ast
import datetime
import json
import sys
from pathlib import Path

import pytest

from messageboard.extensions import protocol
from messageboard.typed.jsonout import ints

ROOT = Path(__file__).resolve().parents[1]
SDK = ROOT / "src" / "messageboard" / "extensions" / "sdk"
sys.path.insert(0, str(SDK))

import pointman_extension_types as t  # noqa: E402

FIXTURES = ROOT / "proto/fixtures/extension"


def test_the_sdks_methods_are_cores():
    assert set(t.METHODS) == set(protocol.METHODS)
    for name, m in t.METHODS.items():
        core = protocol.METHODS[name]
        assert (m.rpc, m.answers, m.params.__name__) == (core.rpc, core.answers, core.params.__name__)
        assert (m.result and m.result.__name__) == (core.result and core.result.__name__)
    assert t.METHOD_OF[t.PaneOpenRequest] == "pane.open"


@pytest.mark.parametrize("name", sorted(protocol.METHODS))
def test_each_fixture_round_trips_through_the_stdlib_types(name):
    doc, m = json.loads((FIXTURES / f"{name}.json").read_text()), t.METHODS[name]
    for part, cls in (("params", m.params), ("result", m.result)):
        if cls is None:
            continue
        got = cls.from_json(doc[part])
        assert isinstance(got, cls)
        assert got.to_json() == doc[part]
        # and what it writes is what core's own classes write, whole numbers as integers
        core = getattr(protocol.METHODS[name], part if part == "params" else "result")
        assert ints(got.to_json()) == ints(protocol.write(protocol.read(core, got.to_json())))


def test_a_pane_edits_cases_round_trip():
    for case in json.loads((ROOT / "proto/fixtures/panes/edits.json").read_text())["cases"]:
        for key in ("content", "after"):
            if key in case:
                assert t.PaneContent.from_json(case[key]).to_json() == case[key]
        for e in case["edits"]:
            assert t.PaneEdit.from_json(e).to_json() == e


def test_values_as_python_has_them():
    req = t.PaneMicRequest.from_json({"pane": {"value": "pane_1"}, "seq": "12", "capturedMs": 5, "opus": "/A=="})
    assert (req.pane.value, req.seq, req.captured_ms, req.opus) == ("pane_1", 12, 5, b"\xfc")
    assert req.to_json() == {"pane": {"value": "pane_1"}, "seq": "12", "capturedMs": "5", "opus": "/A=="}
    at = t.PaneControlRequest.from_json({"until": "2026-10-24T07:29:00.250Z"}).until
    assert at == datetime.datetime(2026, 10, 24, 7, 29, 0, 250000, tzinfo=datetime.timezone.utc)
    assert t.PaneControlRequest(until=at).to_json() == {"until": "2026-10-24T07:29:00.250Z"}
    # the .proto's own names are read too, and a oneof says which member is set
    first = t.PaneOpenResponse.from_json({"page": {"path": "index.html"}, "format": "PANE_FORMAT_PAGE"})
    assert first.which("first") == "page" and first.format == t.PaneFormat.PANE_FORMAT_PAGE
    assert t.CommandStartRequest.from_json({"work_dir": "x", "work": "/w"}).work == "/w"
    # an optional scalar's zero is said; an implicit one's is left out
    assert t.ProgressRequest(fraction=0.0).to_json() == {"fraction": 0.0}
    assert t.FailedRequest(retry=False, error="").to_json() == {}


def test_lists_stay_open():
    """An unknown field or enum name is skipped, never refused, so a newer node and an older extension still
    talk; an unknown enum number is kept."""
    got = t.OutputRequest.from_json({"path": "a", "role": "ROLE_FROM_LATER", "later": {"x": 1}})
    assert (got.path, got.role) == ("a", 0)
    assert t.OutputRequest.from_json({"role": 9}).to_json() == {"role": 9}
    part = t.Health.Part.from_json({"id": "x", "needs": ["ACTION_AUTH", "ACTION_LATER"]})
    assert part.needs == [t.Health.Action.ACTION_AUTH]
    # a map's value it doesn't know is left out, as a list's item is (types.md's rule 4)
    chart = t.Chart.from_json({"title": "Runs", "valence": {"up": "VALENCE_POSITIVE", "odd": "VALENCE_LATER"},
                               "type": "TYPE_LATER", "later": 1})
    assert (chart.title, chart.valence, chart.type) == ("Runs", {"up": t.Chart.Valence.VALENCE_POSITIVE}, 0)
    with pytest.raises(ValueError, match="PaneTitleRequest.title"):
        t.PaneTitleRequest.from_json({"title": 5})


def test_the_types_are_standard_library_only():
    tree = ast.parse((SDK / "pointman_extension_types.py").read_text())
    imported = {a.name.split(".")[0] for n in ast.walk(tree) if isinstance(n, ast.Import) for a in n.names}
    imported |= {n.module.split(".")[0] for n in ast.walk(tree) if isinstance(n, ast.ImportFrom) and n.module}
    assert imported <= set(sys.stdlib_module_names) | {"__future__"}, imported
    for f in ("pointman_extension.py", "pointman_extension_testing.py"):
        tree = ast.parse((SDK / f).read_text())
        mods = {a.name.split(".")[0] for n in ast.walk(tree) if isinstance(n, ast.Import) for a in n.names}
        mods |= {n.module.split(".")[0] for n in ast.walk(tree) if isinstance(n, ast.ImportFrom) and n.module}
        assert mods <= set(sys.stdlib_module_names) | {"__future__", "pointman_extension",
                                                        "pointman_extension_types"}, (f, mods)
