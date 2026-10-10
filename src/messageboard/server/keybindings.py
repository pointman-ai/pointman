"""The apps' keys (James, thread 5827 [6735], [6746], [6771]): every action you can bind is in keys/keys.toml,
with what it does and its keys by default, and each is a setting of yours, `app.keys.<id>` (person_config.KEYS).
A key is written as its modifiers and then the key itself, joined by "+", and a sequence's keys by ">" as in
Ghostty ("ctrl+w>h"); keys.toml's header has the format. Core keeps each one canonical, its modifiers in the
order ctrl, opt, shift, cmd, so the apps, app.toml and a clash compare them as they are."""

from __future__ import annotations

import functools
import tomllib
from dataclasses import dataclass
from pathlib import Path

MODIFIERS = ("ctrl", "opt", "shift", "cmd")
NAMED = ("up", "down", "left", "right", "enter", "escape", "tab", "space", "delete", "home", "end",
         "pageup", "pagedown", *(f"f{n}" for n in range(1, 13)))
PUNCTUATION = "`-=[]\\;',./"
MOST = 4                    # keys an action can have
STEPS = 3                   # keys in a sequence
PLACES = ("list", "post", "sidebar", "files")   # actions taken only there (their ids' first part), not while typing
FUNCTION = {f"f{n}" for n in range(1, 13)}


@dataclass(frozen=True)
class Action:
    id: str
    name: str
    keys: tuple[str, ...]
    doc: str
    on: tuple[str, ...]
    several: bool           # acts only with two or more panels open


def folder() -> Path:
    """keys/ where core runs (the image's /app), else the repo's. Core doesn't start without it."""
    for p in (Path.cwd() / "keys", Path(__file__).resolve().parents[3] / "keys"):
        if (p / "keys.toml").is_file():
            return p
    raise RuntimeError("keys/keys.toml isn't there: core needs it for the apps' keys (app.keys.*)")


@functools.cache
def actions() -> tuple[Action, ...]:
    doc = tomllib.loads((folder() / "keys.toml").read_text())
    return tuple(Action(a["id"], a["name"], tuple(a["keys"]), a["doc"], tuple(a["on"]), a.get("several", False))
                 for a in doc["action"])


def place(action_id: str) -> str | None:
    """Where an action's keys are taken, if only in one place (the thread list, a selected post, the sidebar, a
    file open full size)."""
    first = action_id.split(".", 1)[0]
    return first if first in PLACES else None


def normalize(trigger: str, alone: bool = False) -> str:
    """A key or a sequence as core keeps it ("shift+cmd+d" for "cmd+shift+d"; "ctrl+w>h"), or ValueError saying
    what's wrong. `alone`: a place's, whose first key may be one on its own or with shift."""
    if not isinstance(trigger, str) or not trigger.strip():
        raise ValueError("a key, like cmd+d")
    t = trigger.strip()
    steps = t.split(">")
    if len(steps) > STEPS:
        raise ValueError(f"{t}: at most {STEPS} keys one after the other")
    out = [_step(t, step, alone or i > 0) for i, step in enumerate(steps)]
    return ">".join(out)


def _step(t: str, step: str, alone: bool) -> str:
    if not step:
        raise ValueError(f"{t}: > joins the keys of a sequence, with a key on each side")
    if step.endswith("+"):
        raise ValueError(f"{t}: + joins a key's parts; for the key + is on, write shift and =")
    *mods, key = step.split("+")
    seen = set()
    for m in mods:
        if m not in MODIFIERS:
            raise ValueError(f"{t}: {m or 'nothing'} isn't a modifier (ctrl, opt, shift or cmd)")
        if m in seen:
            raise ValueError(f"{t}: {m} is there twice")
        seen.add(m)
    if not (key in NAMED or (len(key) == 1 and (key.isascii() and (key.islower() or key.isdigit())
                                                 or key in PUNCTUATION))):
        if len(key) == 1 and key.isupper():
            raise ValueError(f"{t}: a letter is lowercase; add shift for a capital")
        raise ValueError(f"{t}: {key or 'nothing'} isn't a key (a letter, a digit, one of {PUNCTUATION} or a name "
                         f"like up, enter, escape, f1)")
    if not alone and not seen & {"ctrl", "opt", "cmd"} and key not in FUNCTION:
        raise ValueError(f"{t}: a key starts with ctrl, opt or cmd (or is f1 to f12), so it never takes what you "
                         f"type (only the keys of the thread list, a post, the sidebar or a file can be one on its own)")
    return "+".join([m for m in MODIFIERS if m in seen] + [key])


def check(value, alone: bool = False) -> list[str]:
    """An action's keys as core keeps them: a list of up to MOST, each canonical, none twice."""
    if not isinstance(value, list) or not all(isinstance(k, str) for k in value):
        raise ValueError("a list of keys, like [\"cmd+d\"] ([] for none)")
    if len(value) > MOST:
        raise ValueError(f"at most {MOST} keys")
    out: list[str] = []
    for k in value:
        n = normalize(k, alone)
        if n not in out:
            out.append(n)
    return out


def clash(bound: dict[str, list[str]]) -> str | None:
    """What's wrong with these keys (action id: its keys, every action's), if two actions have one key, or one's
    key starts another's ("g" and "g>g": the second could never be pressed): but for one of the `several` ones
    (they act only with two or more panels open) and one that isn't, and for two that act in different places
    (list.*, post.*, sidebar.*, files.*)."""
    def kind(a: Action) -> str:
        return "several" if a.several else place(a.id) or "anywhere"

    def share(x: str, y: str) -> bool:
        return {x, y} == {"several", "anywhere"} or (x != y and x in PLACES and y in PLACES)

    def overlap(k: str, j: str) -> bool:
        a, b = k.split(">"), j.split(">")
        return a[:len(b)] == b or b[:len(a)] == a

    seen: list[tuple[str, Action]] = []
    for a in actions():
        for k in bound.get(a.id, list(a.keys)):
            for j, other in seen:
                if other.id != a.id and not share(kind(a), kind(other)) and overlap(k, j):
                    what = "the key of both" if k == j else f"{j} for {other.id} and {k} for"
                    if k == j:
                        return (f"{k} would be {what} {other.id} and {a.id}: a key does one thing, so give one of them "
                                f"another (both can change at once)")
                    return (f"{what} {a.id} would overlap: one starts the other, so the longer could never be "
                            f"pressed; give one of them another (both can change at once)")
            seen.append((k, a))
    return None
