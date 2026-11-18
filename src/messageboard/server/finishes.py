"""Finishing a sign-in that came back by redirect (MB-820; shipwright and boardsmith, #extensions thread 32338).

Core's /oauth/callback can't know whose browser came back: a sign-in link sent to someone else would finish with their
account (login CSRF), into the starter's vault item or tokens. So the callback finishes nothing. It holds the
provider's code here, in memory, under a fresh one-time token that only that browser is shown
(the callback's redirect to `pointman://finish-sign-in#<token>`), which only the app's own sign-in window catches
(ASWebAuthenticationSession: a link that leaked and came back in someone else's browser never reaches it), and the app
redeems it with FinishSignIn, as its signed-in person. Core finishes only for the sign-in's own person (sign_ins.finish, oauth.finish); anyone else is
refused, and the code is dropped either way.

A token is random (192 bits), single use, good for FINISH_SECONDS (about as long as a provider's code), kept only as
its hash, never stored or logged, and a core restart forgets it: the person starts again."""

from __future__ import annotations

import hashlib
import secrets
import threading
import time
from dataclasses import dataclass

FINISH_SECONDS = 600
ACCOUNT, MCP = "account", "mcp"     # an extension's account (sign_ins.py), or an MCP server's (oauth.py)


@dataclass(frozen=True)
class Held:
    kind: str           # ACCOUNT or MCP
    key: int | str      # the account sign-in's number, or the MCP sign-in's state
    code: str
    iss: str | None
    until: float
    extension: str      # for the audit of a refused finish: the extension,
    label: str | None   # an account's label,
    person: str         # and whose sign-in it is (a handle): only they finish it


_held: dict[str, Held] = {}     # token's hash -> what the callback held: memory only
_lock = threading.Lock()


def _hash(token: str) -> str:
    return hashlib.sha256(token.encode()).hexdigest()


def hold(kind: str, key: int | str, code: str, iss: str | None = None, *, extension: str, label: str | None,
         person: str) -> str:
    """The provider's code, held for whoever redeems the token this returns."""
    token = secrets.token_urlsafe(24)
    t = time.time()
    with _lock:
        for k, v in list(_held.items()):
            if v.until < t:
                _held.pop(k, None)
        _held[_hash(token)] = Held(kind, key, code, iss, t + FINISH_SECONDS, extension, label, person)
    return token


def take(token: str) -> Held | None:
    """What a token holds, once, while it's fresh; None for one that's used, out of time or unknown."""
    with _lock:
        got = _held.pop(_hash(token or ""), None)
    return got if got is not None and got.until >= time.time() else None
