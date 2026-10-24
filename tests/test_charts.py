"""Charts: the chart/v1 spec, chart posts and live updates, and the MCP tools."""

import pytest

from messageboard.server import board, charts, db
from messageboard.typed import blockrows
from tests.test_board import call, channel_id, env  # noqa: F401  (env is a fixture)


def loss_spec(rows=None):
    return {"type": "line", "title": "Loss by step",
            "data": {"columns": ["step", "loss", "run"],
                     "rows": rows if rows is not None else [[0, 2.31, "a"], [100, 1.87, "a"], [0, 2.4, "b"]]},
            "encoding": {"x": {"field": "step", "type": "quantitative"},
                         "y": {"field": "loss", "type": "quantitative"},
                         "series": {"field": "run", "type": "nominal"}}}


def test_spec_validation():
    spec, warnings = charts.validate_spec(loss_spec())
    assert spec.type is charts.ChartType.LINE and warnings == []

    bad = loss_spec()
    bad["encoding"]["series"]["field"] = "rn"
    with pytest.raises(charts.ChartError) as e:
        charts.validate_spec(bad)
    assert e.value.code is charts.ChartErrorCode.UNKNOWN_FIELD and "Did you mean 'run'?" in e.value.message

    for field, value, code in [("title", "Loss #ff0000", charts.ChartErrorCode.LITERAL_COLOR),
                               ("title", "Loss at 12px", charts.ChartErrorCode.LITERAL_DIMENSION),
                               ("type", "donut", charts.ChartErrorCode.UNKNOWN_TYPE),
                               ("focus", "c", charts.ChartErrorCode.MARK_NO_MATCH)]:
        with pytest.raises(charts.ChartError) as e:
            charts.validate_spec({**loss_spec(), field: value})
        assert e.value.code is code, field

    with pytest.raises(charts.ChartError) as e:
        charts.validate_spec(loss_spec([[0, "high", "a"]]))
    assert e.value.code is charts.ChartErrorCode.TYPE_MISMATCH

    _, warnings = charts.validate_spec(loss_spec([]))
    assert [w.code for w in warnings] == [charts.ChartWarningCode.EMPTY_DATA]



def test_a_chart_holds_numbers_and_sizes_the_apps_can_draw():
    """iobugs' audit (thread 7376): a chart row the apps couldn't draw crashed them, and a NaN was kept (so
    every answer holding the post failed). Every number is finite and within ±2^53, and a chart has at most
    64 columns and 64 series."""
    for rows, path in [([[0, float("nan"), "a"]], "data.rows[0][1]"),
                       ([[0, 1.0, "a"], [10**20, 1.0, "a"]], "data.rows[1][0]"),
                       ([[0, float("-inf"), "a"]], "data.rows[0][1]")]:
        with pytest.raises(charts.ChartError) as e:
            charts.validate_spec(loss_spec(rows))
        assert e.value.code is charts.ChartErrorCode.NUMBER_OUT_OF_RANGE and e.value.path == path, e.value
    wider = loss_spec([[0, 1.0, "a", 2**53 + 1]])
    wider["data"]["columns"].append("seed")                       # a column no channel draws, too
    with pytest.raises(charts.ChartError) as e:
        charts.validate_spec(wider)
    assert e.value.path == "data.rows[0][3]" and "is past ±2^53" in e.value.message
    with pytest.raises(charts.ChartError) as e:
        charts.validate_spec({**loss_spec(), "annotations": [{"label": "target", "y": float("inf")}]})
    assert e.value.path == "annotations[0].y" and "Infinity isn't a finite number" in e.value.message

    _, warnings = charts.validate_spec(loss_spec([[0, 1.0, f"run {i}"] for i in range(64)]))
    assert [w.code for w in warnings] == [charts.ChartWarningCode.SERIES_EXCEED_PALETTE]
    with pytest.raises(charts.ChartError) as e:
        charts.validate_spec(loss_spec([[0, 1.0, f"run {i}"] for i in range(65)]))
    assert e.value.code is charts.ChartErrorCode.SERIES_LIMIT_EXCEEDED and e.value.path == "encoding.series"
    wide = {"type": "table", "title": "Wide", "data": {"columns": [f"c{i}" for i in range(65)], "rows": []}}
    with pytest.raises(charts.ChartError) as e:
        charts.validate_spec(wide)
    assert e.value.code is charts.ChartErrorCode.COLUMN_LIMIT_EXCEEDED

def drawn(env, mid: int) -> tuple[str, dict]:
    """A chart post's chart, as its block row keeps it: the row's id and the spec."""
    with db.connect(env["data"] / "board.db") as conn:
        shown = blockrows.shown_of(conn, mid)
        at, spec = blockrows.chart_of(shown)
        return shown[at].id.value, spec


def test_chart_posts_and_live_updates(env):
    c, james, scene = env["client"], env["james"], env["scene"]
    general = channel_id(c, james, "general")
    text, err = call(c, scene, "post_chart", spec=loss_spec(), channel="#general")
    assert not err and "“Loss by step”" in text, text           # a new thread is titled after the chart
    mid = int(text.split("[")[1].split("]")[0])

    posts = c.get(f"/api/channels/{general}/messages", headers=james).json()
    post = next(p for p in (posts["messages"] if isinstance(posts, dict) else posts) if p["id"] == mid)
    assert post["kind"] == "chart" and post["body"] == "Loss by step"
    block, spec = drawn(env, mid)                                   # its chart is a block row, after its words
    assert spec["data"]["rows"][1] == [100, 1.87, "a"]
    assert spec["options"]["stacked"] is False                      # every field is filled in for the apps
    assert "chart" not in (post.get("meta") or {})

    text, _ = call(c, james, "read_thread", thread_id=mid)
    assert "📊 line chart “Loss by step” · 3 rows · x=step (quantitative)" in text and "100 | 1.87 | a" in text

    text, err = call(c, scene, "post_chart", spec={**loss_spec(), "title": "Loss #f00"}, thread_id=mid)
    assert err and "CHART_LITERAL_COLOR at title" in text

    rev = lambda: next(ch["rev"] for ch in c.get("/api/changes", params={"wait": 0}, headers=james)
                       .json()["channels"] if ch["id"] == general)
    before = rev()
    text, err = call(c, scene, "update_chart", message_id=mid, append_rows=[[200, 1.52, "a"]])
    assert not err and "4 rows" in text, text
    assert rev() != before                                          # open apps reload the thread

    with db.connect(env["data"] / "board.db") as conn:
        m = board.message(conn, mid)
    assert m["edited_at"] is None and m["updated_at"]               # redrawn, not "edited"
    assert drawn(env, mid)[0] == block and drawn(env, mid)[1]["data"]["rows"][-1] == [200, 1.52, "a"]   # in place

    text, err = call(c, james, "update_chart", message_id=mid, append_rows=[[300, 1.4, "a"]])
    assert err and "your own charts" in text
    text, err = call(c, scene, "update_chart", message_id=mid, append_rows=[[300, "x", "a"]])
    assert err and "CHART_TYPE_MISMATCH" in text
    text, err = call(c, scene, "update_chart", message_id=mid, append_rows=[[300, 10**20, "a"]])
    assert err and "CHART_NUMBER_OUT_OF_RANGE at data.rows[4][1]" in text, text
