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
import hmac
import html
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


# A sign-in opened in the person's own browser (MB-1051): OpenSignIn gives its person, and only them, a one-time key
# for its go link (`/oauth/go/<h>?k=<key>`). go uses the key up and gives that browser a fresh random cookie, so the
# callback knows the browser is the person's and finishes the sign-in itself. Both are memory only, kept as hashes,
# single use, and never derived from the state or its hash. A sign-in lives at most OPEN_SECONDS (sign_ins'
# GIVE_UP_WAITING, oauth's STATE_SECONDS), and go and the callback refuse one that's over anyway.
OPEN_SECONDS = 900
COOKIE = "pm_sign_in_"          # + the go hash's first 16: one per sign-in, path /oauth

_keys: dict[str, tuple[str, float]] = {}        # a key's hash -> (its go hash, until)
_browsers: dict[str, tuple[str, float]] = {}    # a go hash -> (its cookie's hash, until)
_went: dict[str, tuple[bool, float]] = {}       # a go hash -> (whether its provider's page went out with a key, until)


def _put(d: dict, k: str, v: tuple) -> None:
    t = time.time()
    with _lock:
        for x, y in list(d.items()):
            if y[1] < t:
                d.pop(x, None)
        d[k] = v


def open_key(h: str) -> str:
    """A one-time key for the go link of sign-in `h` (its state's hash)."""
    key = secrets.token_urlsafe(24)
    _put(_keys, _hash(key), (h, time.time() + OPEN_SECONDS))
    return key


def use_key(h: str, key: str) -> str | None:
    """go's `k`, used up: a fresh cookie value for this browser, or None for a key that's wrong, used or old."""
    with _lock:
        got = _keys.pop(_hash(key or ""), None)
    if got is None or got[1] < time.time() or not hmac.compare_digest(got[0], h) or not may_go(h, keyed=True):
        return None
    cookie = secrets.token_urlsafe(24)
    _put(_browsers, h, (_hash(cookie), time.time() + OPEN_SECONDS))
    return cookie


def may_go(h: str, keyed: bool) -> bool:
    """Whether go may hand sign-in `h`'s provider's page out, and notes that it did. Once a key is used, the page goes
    to that one browser only: a key after any go is refused, and a plain go after a key's. Else someone with a leaked
    go link could sign in as themselves with the state and get the person to click the callback (login CSRF). Plain
    gos (the app's own sign-in window) go on as before."""
    t = time.time()
    with _lock:
        for x, y in list(_went.items()):
            if y[1] < t:
                _went.pop(x, None)
        if (was := _went.get(h)) is not None and (keyed or was[0]):
            return False
        _went[h] = (keyed, t + OPEN_SECONDS)
    return True


def cookie_name(h: str) -> str:
    return COOKIE + h[:16]


def is_browser(h: str, cookie: str) -> bool:
    """Whether the callback's cookie is the one go gave for sign-in `h`: once."""
    with _lock:
        got = _browsers.pop(h, None)
    return got is not None and got[1] >= time.time() and hmac.compare_digest(got[0], _hash(cookie))


def page(ok: bool | None, title: str, lines: list[str]) -> str:
    """The callback's page in the person's browser: done (ok), failed (False) or still saving (None). Self-contained,
    light and dark, no scripts."""
    mark = {True: ("#218358", "&#10003;"), False: ("#CE2C31", "!"), None: ("#8b8d98", "&#8230;")}[ok]
    rows = "".join(f"<p>{html.escape(x, quote=False)}</p>" for x in lines)
    return f"""<!doctype html><html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1"><meta name="color-scheme" content="light dark">
<title>{html.escape(title, quote=False)}</title><style>
body{{margin:0;min-height:100vh;display:flex;align-items:center;justify-content:center;background:#fff;color:#000;
font:16px/1.5 -apple-system,BlinkMacSystemFont,"Segoe UI",system-ui,sans-serif;text-align:center}}
main{{max-width:28rem;padding:2rem}}
.mark{{width:64px;height:64px;border-radius:50%;margin:0 auto 1.25rem;display:flex;align-items:center;
justify-content:center;color:#fff;font-size:32px;font-weight:600;background:{mark[0]}}}
h1{{font-size:1.75rem;line-height:1.25;margin:0 0 .75rem}}p{{margin:.5rem 0;color:#60646c}}
p:last-child{{font-size:.9375rem}}
@media (prefers-color-scheme:dark){{body{{background:#000;color:#fff}}p{{color:#b0b4ba}}}}
</style></head><body><main><div class="mark">{mark[1]}</div><h1>{html.escape(title, quote=False)}</h1>{rows}</main>
</body></html>"""
