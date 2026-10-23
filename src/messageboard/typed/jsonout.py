"""Protobuf's standard JSON as core writes it (TYPES, docs/dev/types.md): a whole number within ±2^53 as an integer.
A Struct, a Value or a double keeps every number as a double, which Python's writer prints as 5.0. It's the same
number to every reader, and blocks keep their numbers within ±2^53 anyway (numbers.py). The node's writer does the
same (typessocket, 5918 [19954])."""

from __future__ import annotations

from google.protobuf import json_format


def ints(x):
    """Plain JSON with its whole numbers as ints."""
    if isinstance(x, float) and x.is_integer() and abs(x) <= 2 ** 53:
        return int(x)
    if isinstance(x, list):
        return [ints(y) for y in x]
    if isinstance(x, dict):
        return {k: ints(y) for k, y in x.items()}
    return x


def as_json(m):
    """A message (or a Struct, ListValue or Value) as core answers it: its standard JSON, whole numbers as ints."""
    return ints(json_format.MessageToDict(m))
