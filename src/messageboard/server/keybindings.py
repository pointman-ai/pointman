"""The apps' keys (James, thread 5827 [6735]): every action you can bind is in keys/keys.toml, with what it
does and its keys by default, and each is a setting of yours, `app.keys.<id>` (person_config.KEYS). A key is
written as its modifiers and then the key itself, joined by "+" (keys.toml's header has the format); core keeps
each one canonical, its modifiers in the order ctrl, opt, shift, cmd, so the apps, app.toml and a clash
compare them as they are."""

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
PLACES = ("list", "post", "files")      # actions taken only there (their ids' first part), never while typing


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
    """Where an action's keys are taken, if only in one place (the thread list, a selected post, a file)."""
    first = action_id.split(".", 1)[0]
    return first if first in PLACES else None


def normalize(trigger: str, alone: bool = False) -> str:
    """A key as core keeps it ("shift+cmd+d" for "cmd+shift+d"'s order), or ValueError saying what's wrong.
    `alone`: a place's key, which may be a key on its own or with shift."""
    if not isinstance(trigger, str) or not trigger.strip():
        raise ValueError("a key, like cmd+d")
    t = trigger.strip()
    if t.endswith("+"):
        raise ValueError(f"{t}: + joins a key's parts; for the key + is on, write shift and =")
    *mods, key = t.split("+")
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
    if not alone and not seen & {"ctrl", "opt", "cmd"}:
        raise ValueError(f"{t}: a key takes ctrl, opt or cmd, so it never takes what you type (only the keys of "
                         f"the thread list, a post or a file can be one on its own)")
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
    """What's wrong with these keys (action id: its keys, every action's), if two actions have one key: but
    for one of the `several` ones (they act only with two or more panels open) and one that isn't, and for
    two that act in different places (list.*, post.*, files.*)."""
    def kind(a: Action) -> str:
        return "several" if a.several else place(a.id) or "anywhere"

    def share(x: str, y: str) -> bool:
        return {x, y} == {"several", "anywhere"} or (x != y and x in PLACES and y in PLACES)

    taken: dict[str, list[Action]] = {}
    for a in actions():
        for k in bound.get(a.id, list(a.keys)):
            for other in taken.setdefault(k, []):
                if not share(kind(a), kind(other)):
                    return (f"{k} would be the key of both {other.id} and {a.id}: a key does one thing, so give "
                            f"one of them another (both can change at once)")
            taken[k].append(a)
    return None
