"""The numbers core takes in free-form JSON and passes on to the apps (loupe's ask, thread 7376): each
one finite, and within ±2^53.

Python's json reads NaN, Infinity, 1e400 (as inf) and whole numbers of any size. Starlette then won't
send NaN (a 500 for the whole answer), and the apps can't read any of them: Swift's JSONDecoder refuses
NaN, and Int() traps past 2^63 (iobugs found a pane image 5e18 wide and a frame's seq of 1e20). Every
double past 2^53 is a whole number, so the bound is on every number, however it's written.

This is the bound for what core passes on as it was sent: a frame on the stream, a layout's windows, a
pane's blocks, a chart's rows. Typed fields have their own, tighter ones (an image's size, a duration,
a fraction). Core refuses a number out of bounds and says where it is; it never clamps one.
"""

from __future__ import annotations

import json
import math

MAX_WHOLE = 1 << 53         # 9,007,199,254,740,992: the whole numbers a double (and JavaScript) holds exactly


class Unbounded(ValueError):
    """A frame with a number out of bounds: where it is and why (problem's words), and the frame as plain
    json reads it (`value`), so a call can still be answered."""

    def __init__(self, why: str, value):
        super().__init__(why)
        self.why, self.value = why, value


class _Refused(ValueError):
    pass


def _constant(name: str):
    raise _Refused(name)


def _whole(text: str) -> int:
    n = int(text)
    if -MAX_WHOLE <= n <= MAX_WHOLE:
        return n
    raise _Refused(text)


def _real(text: str) -> float:
    x = float(text)
    if -MAX_WHOLE <= x <= MAX_WHOLE:       # inf (1e400) fails both
        return x
    raise _Refused(text)


def loads(text: str | bytes):
    """json.loads, refusing a number out of bounds anywhere in it (Unbounded, a ValueError). Checked as
    it's read, so a frame that's fine costs no second look."""
    try:
        return json.loads(text, parse_constant=_constant, parse_int=_whole, parse_float=_real)
    except _Refused:
        value = json.loads(text)           # read as it is, to say where (ValueError if the rest isn't JSON)
        raise Unbounded(problem(value) or "a number out of bounds", value) from None


def shown(x) -> str:
    """A number as a problem names it: NaN, Infinity, 1e+20, or a long whole number's first digits."""
    if isinstance(x, float):
        if math.isnan(x):
            return "NaN"
        if math.isinf(x):
            return "Infinity" if x > 0 else "-Infinity"
        return f"{x:g}"
    digits = str(x)
    return digits if len(digits) <= 24 else f"{digits[:12]}… ({len(digits.lstrip('-'))} digits)"


def where(value) -> tuple[str, str] | None:
    """The first number out of bounds in a JSON value: its path (`windows[0].w`, "" for the value itself)
    and why it's refused. None when every number is in bounds."""
    todo = [(value, None)]
    while todo:
        v, trail = todo.pop()
        if isinstance(v, dict):
            todo.extend((x, (k, trail)) for k, x in reversed(v.items()))
        elif isinstance(v, (list, tuple)):
            todo.extend((x, (i, trail)) for i, x in reversed(list(enumerate(v))))
        elif isinstance(v, (int, float)) and not isinstance(v, bool) and not -MAX_WHOLE <= v <= MAX_WHOLE:
            finite = isinstance(v, int) or math.isfinite(v)
            return path(trail), (f"{shown(v)} is past ±2^53, the most a number may be" if finite
                                 else f"{shown(v)} isn't a finite number")
    return None


def problem(value) -> str | None:
    """where's answer in words (`windows[0].w: 1e+20 is past ±2^53, …`), or None."""
    if (found := where(value)) is None:
        return None
    at, why = found
    return f"{at}: {why}" if at else why


def path(trail) -> str:
    """windows[0].tabs[1].w, from where's trail of keys back to the top."""
    parts = []
    while trail is not None:
        key, trail = trail
        parts.append(f"[{key}]" if isinstance(key, int) else f".{key}")
    return "".join(reversed(parts)).lstrip(".")
