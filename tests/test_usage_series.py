"""Pure chart regressions: runnable without Postgres via pytest --noconftest."""

import protovalidate
import pytest
from google.protobuf import json_format
from starlette.datastructures import QueryParams

from messageboard.server import usage
from messageboard.typed.blocks import chart_pb
from messageboard.typed.routes import from_query
from pointman.v1 import usage_service_pb2


def summary(group_by="agent", names=("a", "b", "c", "d", "e", "f", "g")):
    grouped = {}
    for day in ("2026-10-27", "2026-10-28"):
        grouped[day] = {
            name: {"output": (100 - i * 10) if day.endswith("27") else (200 if i == 6 else 0),
                   "active_seconds": (i + 1) * 600,
                   "api_usd": (i + 1) * 0.000123 if i != 6 else 0}
            for i, name in enumerate(names)}
    by_day = [{"day": day, **{metric: sum(tally[metric] for tally in groups.values())
                              for metric in ("output", "active_seconds", "api_usd")}}
              for day, groups in grouped.items()]
    total = {**dict.fromkeys(usage.TOKENS + ("turns",), 0),
             **{metric: sum(row[metric] for row in by_day) for metric in ("output", "active_seconds", "api_usd")}}
    return {"days": 7, "group_by": group_by, "runs": [], "messages": {"flows": {}},
            "tokens": {"total": total, "by_day": by_day, "grouped": grouped,
                       "by_agent": [], "by_model": [], "by_machine": [], "prices_as_of": "test", "unpriced": []}}


@pytest.mark.parametrize("group_by", usage.GROUPS)
def test_top_five_ranks_the_period_per_metric_and_keeps_every_days_total(group_by):
    s = summary(group_by)
    specs = usage.panels(s)
    for pid, metric, divisor, expected in (
            ("tokens_by_day", "output", 1, ["g", "a", "b", "c", "d", "Other"]),
            ("working_time_by_day", "active_seconds", 3600, ["g", "f", "e", "d", "c", "Other"]),
            ("api_cost_by_day", "api_usd", 1, ["f", "e", "d", "c", "b", "Other"])):
        spec = usage.validated(specs[pid])
        typed = json_format.MessageToDict(chart_pb(spec))
        assert len(typed["data"]["rows"]) == len(spec["data"]["rows"])
        if group_by == "total":
            assert not spec["encoding"].get("series") and not spec["options"]["legend"]
        else:
            assert spec["encoding"]["series"]["field"] == group_by and spec["options"]["stacked"]
            for day in s["tokens"]["by_day"]:
                rows = [r for r in spec["data"]["rows"] if r[0] == day["day"]]
                assert [r[1] for r in rows] == expected
                for row in rows[:-1]:
                    assert row[-1] == pytest.approx(s["tokens"]["grouped"][day["day"]][row[1]][metric] / divisor)
        for day in s["tokens"]["by_day"]:
            assert sum(r[-1] for r in spec["data"]["rows"] if r[0] == day["day"]) == pytest.approx(day[metric] / divisor)
    note = specs["working_time_by_day"]["description"]
    assert ("per-model attribution" in note) == (group_by == "model")


def test_other_label_is_distinct_even_when_two_other_labels_are_real_groups():
    s = summary("client", ("Other", "Other (remaining)", "b", "c", "d", "e", "g"))
    spec = usage.validated(usage.panels(s)["tokens_by_day"])
    rows = spec["data"]["rows"][:6]
    assert [r[1] for r in rows] == ["g", "Other", "Other (remaining)", "b", "c", "Other (remaining) (remaining)"]
    assert rows[-1][-1] == 110  # d + e: 60 + 50
    assert sum(r[-1] for r in rows) == 490


def test_tied_totals_have_a_stable_name_order():
    s = summary("client", ("z", "e", "d", "c", "b", "a", "Other"))
    for groups in s["tokens"]["grouped"].values():
        for tally in groups.values():
            tally["output"] = 1
    rows = usage.panels(s)["tokens_by_day"]["data"]["rows"][:6]
    assert [r[1] for r in rows] == ["Other", "a", "b", "c", "d", "Other (remaining)"]
    assert rows[-1][-1] == 2


@pytest.mark.parametrize("count", [0, 1, 5])
def test_up_to_five_groups_do_not_add_other(count):
    s = summary("model", tuple("abcde"[:count]))
    for spec in usage.panels(s).values():
        usage.validated(spec)
    rows = usage.panels(s)["tokens_by_day"]["data"]["rows"]
    assert len(rows) == 2 * count
    assert all(row[1] != "Other" for row in rows)


@pytest.mark.parametrize("query", ["group_by", "groupBy"])
def test_proto_optional_field_four_and_both_query_spellings(query):
    cls = usage_service_pb2.GetTelemetryRequest
    field = cls.DESCRIPTOR.fields_by_name["group_by"]
    assert field.number == 4 and field.has_presence and field.json_name == "groupBy"
    assert not cls().HasField("group_by")
    for group in usage.GROUPS:
        given = from_query(cls.DESCRIPTOR.fields_by_name, QueryParams({query: group}))
        req = json_format.ParseDict(given, cls())
        protovalidate.validate(req)
        assert req.group_by == group
    for invalid in ("", "tool", "bad"):
        given = from_query(cls.DESCRIPTOR.fields_by_name, QueryParams({query: invalid}))
        with pytest.raises(protovalidate.ValidationError):
            protovalidate.validate(json_format.ParseDict(given, cls()))
