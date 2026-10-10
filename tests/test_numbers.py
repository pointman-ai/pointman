"""numbers.py (loupe's ask, thread 7376): the numbers core takes in free-form JSON and passes on to the apps
are finite and within ±2^53, and one that isn't is refused with where it is."""

import json

import pytest

from messageboard.server import numbers


def test_a_number_out_of_bounds_is_refused_with_where_it_is():
    for text, why in [('{"blocks": [{"width": NaN}]}', "blocks[0].width: NaN isn't a finite number"),
                      ('{"a": Infinity}', "a: Infinity isn't a finite number"),
                      ('{"a": -Infinity}', "a: -Infinity isn't a finite number"),
                      ('{"a": 1e400}', "a: Infinity isn't a finite number"),           # json reads it as inf
                      ('{"seq": 1e20}', "seq: 1e+20 is past ±2^53, the most a number may be"),
                      ('{"seq": 100000000000000000000}', "seq: 100000000000000000000 is past ±2^53"),
                      ('[9007199254740993]', "[0]: 9007199254740993 is past ±2^53"),
                      ('{"a": -9007199254740993}', "a: -9007199254740993 is past ±2^53"),
                      ('{"n": ' + "9" * 40 + "}", "n: 999999999999… (40 digits) is past ±2^53"),
                      ('NaN', "NaN isn't a finite number")]:
        with pytest.raises(numbers.Unbounded) as e:
            numbers.loads(text)
        assert e.value.why.startswith(why), (text, e.value.why)
        assert isinstance(e.value, ValueError)
    # the frame as plain json reads it comes with it, so a call can still be answered
    with pytest.raises(numbers.Unbounded) as e:
        numbers.loads('{"t": "call", "id": 7, "body": {"x": NaN}}')
    assert e.value.value["id"] == 7 and e.value.why == "body.x: NaN isn't a finite number"


def test_numbers_in_bounds_read_as_json_reads_them():
    ok = '{"a": 9007199254740992, "b": -9007199254740992, "c": 1.5e15, "d": -0.0, "e": true, "f": "1e400", "g": null}'
    assert numbers.loads(ok) == json.loads(ok)
    assert numbers.problem(json.loads(ok)) is None
    # not JSON is still a plain ValueError, whatever came before
    for text in ('{"a": NaN, ', '{"n": ' + "9" * 5000 + "}"):
        with pytest.raises(ValueError) as e:
            numbers.loads(text)
        assert not isinstance(e.value, numbers.Unbounded)


def test_a_problem_names_the_first_number_out_of_bounds():
    assert numbers.problem({"rows": [[1, 2], [3, 2**60]], "x": float("nan")}) == \
        "rows[1][1]: 1152921504606846976 is past ±2^53, the most a number may be"
    assert numbers.where({"windows": [{"tabs": [{"w": 5e18}]}]}) == \
        ("windows[0].tabs[0].w", "5e+18 is past ±2^53, the most a number may be")
    assert numbers.problem([True, False, None, "NaN", 2**53, -(2**53), 0.1]) is None   # a bool isn't a number
    deep = []
    for _ in range(5000):              # no recursion, however deep
        deep = [deep]
    assert numbers.problem(deep) is None
