"""Signing an extension's account in from the apps (MB-216; James, thread 2850 [3021], shape in 2255
[3156], [3158]): the person taps Sign in on a form, signs in on any device, pastes the code the page
shows, and the value goes into the vault without anyone seeing it. Core's part:

- **A sign-in** (`sgn_N`) is two jobs for the machine's node: `credential.sign_in` (the extension starts
  and gives the link: its result is {url, prompt, item}) and, once the person pastes the code,
  `credential.code`. Its state comes from those: starting → code → storing → done, or failed.
- **The code** is kept in memory only, 5 minutes, and given once to the node of that machine.
- **The store:** that node may make one new version of exactly the item its start named, while the
  code job runs, within those 5 minutes. The version is the person's (they're on its access list, it's
  stored as them), and its log and the audit say it came through the node.
- A sign-in nobody finishes fails after 10 minutes.
- **One that waits** (EXT-69; James, thread 17421 [19057]: GitHub's code was easy to miss, and nothing comes back
  from its page to paste): the extension's start answers `waits` with the `code` the person enters on the page.
  Its state is then `waiting`, which shows that code, and core asks the node for `credential.wait` at once, in
  the code job's place: the node gets the value when the page says yes and stores it as `credential.code` does.
  Nothing is pasted, so there's no 5-minute code window; it fails after 15 minutes, as GitHub's codes do.
- **One that comes back by redirect** (MB-816; James, #extensions thread 32338: Google's Gmail and Calendar scopes need
  the authorization-code flow, whose page shows no code): the node sends the extension `redirect_uri`, core's
  /oauth/callback, and its start answers a `state` too. That state comes out of the job's result before it's kept
  (`took_state`): core holds it in memory only, until the sign-in ends, and the result keeps only `redirects`. Its state
  is `waiting`, with its link and no code. The provider sends the browser back with the state and a code
  (`came_back`). A state is taken once; a core restart forgets it, and the sign-in has failed then.
- **Finished by its person** (MB-820): the callback doesn't know whose browser came back, so it holds the code under a
  one-time token for that browser (finishes.py), and the person's app redeems it (`finish`). Only the sign-in's own
  person finishes it; then the code goes as a pasted one does, in memory 5 minutes and `credential.code` for its node.
  Anyone else ends the sign-in, which says who tried.
- **Through Pointman's shared client** (MB-840; oauth_shared.py): a provider link whose redirect_uri is the cloud's
  callback has its state's hash registered there as the start is taken, so the cloud sends the browser back to this
  core's /oauth/callback; from there it goes as above. When the cloud won't take it, the start fails saying why.
- **Signed in in a pane** (EXT-156; James, thread 40337 [56874], [56907]): the form's Sign-in page goes to the start
  as `start` (https only), and the extension may answer `pane` ({open, target}: one of its own panes) in place of a
  link. The apps open that pane on the sign-in's machine beside the form, the person signs in there and taps Save,
  which sends the code "save" as a pasted code goes. It has 15 minutes, as one that waits does.
"""

from __future__ import annotations

import hashlib
import re
import threading
import time
from urllib.parse import urlsplit

from ..typed import jobparams
from . import audit, board, db, finishes, names, oauth, oauth_shared, text_refs, vault

CODE_SECONDS = 300
GIVE_UP = 600
GIVE_UP_WAITING = 900           # one that waits for its page (GitHub's device codes last 15 minutes)
START = "credential.sign_in"
WAIT = "credential.wait"
LABEL = re.compile(r"[a-z0-9][a-z0-9._-]{0,31}")
FORM = re.compile(r"[a-z][a-z0-9_-]{0,63}")
EXT = re.compile(r"[a-z][a-z0-9_]{1,31}")
STATE = re.compile(r"[A-Za-z0-9._~-]{16,128}")   # a redirect's state: URL-safe, and too long to guess (as oauth.py's)
STOPPED = "This sign-in has already finished or was stopped. Start it again from Pointman."

_codes: dict[int, tuple[str, float]] = {}       # sign-in -> (code, until): memory only, never the database
# a redirect's state, hashed -> (its sign-in, until, taken, the provider's link its go link 302s to): memory only
_states: dict[str, tuple[int, float, bool, str | None]] = {}
_lock = threading.Lock()


def _hash(state: str) -> str:
    return hashlib.sha256(state.encode()).hexdigest()


class SignInError(Exception):
    def __init__(self, status: int, message: str):
        super().__init__(message)
        self.status = status


def _queue(conn, kind: str, params: dict, machine: str, member_id: int, handle: str, ws: int) -> int:
    t = db.now()
    return conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine_id, workspace_id,
                                                 created_at, updated_at)
                           VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                        (kind, db.dumps(jobparams.params(kind, params)), handle, member_id,
                         names.known_machine(conn, machine), ws, t, t)).fetchone()[0]


def start_page(url: str) -> bool:
    """A sign-in's start (EXT-156): an https link with a host, at most 2,048 characters, no spaces or control
    characters (the node's start_page)."""
    if not isinstance(url, str) or len(url) > 2048 or any(c.isspace() or ord(c) < 32 or ord(c) == 127 for c in url):
        return False
    try:
        parts = urlsplit(url)
    except ValueError:
        return False
    return url.startswith("https://") and bool(parts.hostname)


def pane_of(got) -> dict | None:
    """A start's pane to sign in in (EXT-156), as the node gave it: {open, target}, or None."""
    pane = got.get("pane") if isinstance(got, dict) else None
    if not isinstance(pane, dict) or not isinstance(pane.get("open"), str) or not FORM.fullmatch(pane["open"]):
        return None
    return {"open": pane["open"], "target": pane["target"] if isinstance(pane.get("target"), dict) else {}}


def start(conn, ws: int, member_id: int, ext: str, form: str, label: str, machine: str,
          page: str | None = None, channel: int | None = None) -> int:
    """A sign-in, and its first job for the machine's node (inside the caller's transaction). `page`: where it
    starts, the https page the person typed (EXT-156). `channel`: where it was started, which a post names it in once
    it's done (MB-1056, sign_in_cards.py)."""
    if not EXT.fullmatch(ext or ""):
        raise SignInError(400, "an extension's id, like rota")
    if not FORM.fullmatch(form or ""):
        raise SignInError(400, "form: the form's id, from the node's credentials")
    label = (label or "").strip().lower()
    if label and not LABEL.fullmatch(label):
        raise SignInError(400, "label: lowercase letters, digits, . _ -")
    if not machine:
        raise SignInError(400, "machine: where the extension runs")
    page = (page or "").strip() or None
    if page is not None and not start_page(page):
        raise SignInError(400, "start: the sign-in page's https link")
    who = board.member(conn, member_id)
    sid = conn.execute("""INSERT INTO sign_ins (workspace_id, member_id, machine_id, ext, form, label, created_at,
                                                channel_id)
                          VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                       (ws, member_id, names.known_machine(conn, machine), ext, form, label, db.now(),
                        channel)).fetchone()[0]
    rid = _queue(conn, START, {"ext": ext, "form": form, "label": label, "person": who["handle"],
                               "sign_in": f"sgn_{sid}", **({"start": page} if page else {})},
                 machine, member_id, who["handle"], ws)
    conn.execute("UPDATE sign_ins SET start_request = ? WHERE id = ?", (rid, sid))
    return sid


# a sign-in as the code reads it: its machine by name beside its number (TYPES-19)
ROW = "SELECT s.*, mc.name AS machine FROM sign_ins s JOIN machines mc ON mc.id = s.machine_id"


def row(conn, sid: int):
    return conn.execute(f"{ROW} WHERE s.id = ?", (sid,)).fetchone()


def _req(conn, rid: int | None):
    return conn.execute("SELECT status, message, result FROM requests WHERE id = ?", (rid,)).fetchone() if rid else None


def _started(conn, s) -> dict:
    """What the extension's start answered, once its job is done: {} before."""
    first = _req(conn, s["start_request"])
    return (db.loads(first["result"], {}) or {}) if first is not None and first["status"] == "done" else {}


def waits(conn, s) -> bool:
    """Whether it finishes by itself once the person has been to the page (nothing to paste)."""
    return bool(_started(conn, s).get("waits"))


def redirects(conn, s) -> bool:
    """Whether it comes back by redirect, to core's /oauth/callback (MB-816): nothing to paste either."""
    return bool(_started(conn, s).get("redirects"))


def _awaited(sid: int) -> bool:
    """Whether core still holds the state its redirect brings back (not after a restart)."""
    with _lock:
        return any(v[0] == sid for v in _states.values())


def came_back_for(sid: int) -> bool:
    """Whether its redirect came back, its code held for its person's app to finish (finishes.py)."""
    with _lock:
        return any(v[0] == sid and v[2] for v in _states.values())


def state(conn, s) -> dict:
    """{state, url, prompt, code, waits, item, version, error, pane, note} from its jobs."""
    out = {"state": "starting", "url": None, "prompt": None, "code": None, "waits": False, "item": None,
           "version": None, "error": None, "pane": None, "note": None}
    first, second = _req(conn, s["start_request"]), _req(conn, s["code_request"])
    back = False
    if first is not None and first["status"] == "done":
        got = db.loads(first["result"], {}) or {}
        back = bool(got.get("redirects"))
        waiting = bool(got.get("waits")) or back
        out.update(url=got.get("url"), prompt=got.get("prompt"), item=got.get("item"), waits=waiting,
                   code=str(got.get("code") or "")[:64] or None, state="waiting" if waiting else "code",
                   pane=pane_of(got))
    for r in (first, second):
        if r is not None and r["status"] in ("failed", "cancelled"):
            return {**out, "state": "failed", "error": (r["message"] or r["status"])[:300]}
    if second is not None:
        if second["status"] == "done":
            got = db.loads(second["result"], {}) or {}
            note = got.get("note") if isinstance(got.get("note"), str) else None     # what it kept (EXT-156)
            return {**out, "state": "done", "item": got.get("item") or out["item"], "version": got.get("version"),
                    "note": (note or "").strip()[:300] or None}
        if not out["waits"] or back:        # a pasted code, or the one its redirect brought: its node stores it now
            out["state"] = "storing"
    give_up = GIVE_UP_WAITING if out["waits"] or out["pane"] else GIVE_UP     # a pane's person signs in there
    if out["state"] != "done" and db.now() - s["created_at"] > give_up:
        return {**out, "state": "failed", "error": f"it took more than {give_up // 60} minutes: start again",
                "expired": True}
    if back and second is None and not _awaited(s["id"]):
        return {**out, "state": "failed", "error": "the board restarted before the sign-in came back: start again"}
    return out


def took_state(conn, request_id: int, result: dict | None, done: bool) -> None:
    """Its start's answer, before it's kept (PATCH …/requests/{id}): a redirect's `state` comes out of `result`, so
    it's never stored. Once the start is done, core holds it in memory for the sign-in, and the result says
    `redirects`."""
    said = result.pop("state", None) if isinstance(result, dict) else None
    page = result.pop("provider_url", None) if isinstance(result, dict) else None     # never kept either (MB-820)
    if said is None or not done:
        return
    if not isinstance(said, str) or not STATE.fullmatch(said):
        raise SignInError(400, "the extension's state isn't 16 to 128 URL-safe characters (A-Z a-z 0-9 . _ ~ -)")
    s = conn.execute(f"{ROW} WHERE s.start_request = ?", (request_id,)).fetchone()
    if s is None:
        return
    page = page if isinstance(page, str) and oauth.provider_link(page) else None
    if (provider := oauth_shared.provider_of(page)) is not None:
        # through Pointman's shared client (MB-840): the cloud's callback sends the browser back here only once it
        # knows the state, so that's before anyone can open the go link
        try:
            oauth_shared.register(provider, said)
        except oauth_shared.SharedError as e:
            raise SignInError(502, f"Pointman's {provider.capitalize()} sign-in couldn't start: {e}") from None
    t = db.now()
    with _lock:
        for k, v in list(_states.items()):
            if v[1] < t:
                _states.pop(k, None)
        _states[_hash(said)] = (s["id"], s["created_at"] + GIVE_UP_WAITING, False, page)
    # its go link's hash (public: the link shows it), so a post naming the link names this sign-in (MB-1056)
    conn.execute("UPDATE sign_ins SET state_hash = ? WHERE id = ?", (_hash(said), s["id"]))
    result["redirects"] = True


def page(conn, h: str) -> str | None:
    """The provider's page a go link (`/oauth/go/<h>`, h the state's hash) opens, while its sign-in waits for it
    (MB-820): None once it came back, ended or ran out of time, after a restart, or for a hash that isn't a sign-in's."""
    with _lock:
        got = _states.get(h)
    if got is None or got[2] or got[3] is None or got[1] < db.now():
        return None
    s = row(conn, got[0])
    if s is None or s["code_request"] is not None or not redirects(conn, s) or state(conn, s)["state"] != "waiting":
        return None
    return got[3]


def waiting_for(conn, h: str, member_id: int, workspace_id: int) -> bool:
    """Whether a go link's hash is a sign-in of this person's, in this workspace, that waits for its page (MB-832):
    its starter's."""
    with _lock:
        got = _states.get(h)
    if got is None:
        return False
    s = row(conn, got[0])
    return s is not None and s["member_id"] == member_id and s["workspace_id"] == workspace_id and \
        page(conn, h) is not None


def came_back(conn, state_: str, code: str, error: str | None = None) -> dict | None:
    """The provider sent a browser back to /oauth/callback (inside the caller's transaction): None if the state isn't a
    sign-in's (it may be an MCP server's, oauth.py). Else it's taken, once, and its code is held for the sign-in's
    person to finish (finishes.py): {extension, machine, item, token, error}. The provider's error (or no code) ends
    the sign-in with its words, in `error`, and holds nothing."""
    h = _hash(state_ or "")
    with _lock:
        got = _states.get(h)
        if got is None or got[2]:
            return None
        _states[h] = (got[0], got[1], True, None)    # (kept, taken, till it's old: it isn't "restarted" meanwhile)
    s = row(conn, got[0])
    if s is None or s["code_request"] is not None or not redirects(conn, s):
        raise SignInError(409, STOPPED)
    if got[1] < db.now() or db.now() - s["created_at"] > GIVE_UP_WAITING:
        raise SignInError(409, "This sign-in link has expired. Start it again from Pointman.")
    code = (code or "").strip()
    why = error or ("the sign-in came back without a code" if not code or len(code) > 4096 else None)
    token = None
    if why:
        _end(conn, s, why)
    else:
        token = finishes.hold(finishes.ACCOUNT, s["id"], code, extension=s["ext"], label=s["label"] or None,
                              person=board.member(conn, s["member_id"])["handle"])
        text_refs.touch(conn, "sign_in", str(s["id"]))     # finishing, on the posts that name it (MB-1056)
        _card_touch(conn, s["id"])                          # and on its card (MB-1190)
    return {"extension": s["ext"], "machine": s["machine"], "item": _started(conn, s).get("item"), "token": token,
            "error": why}


def finish(conn, s, code: str, member_id: int) -> tuple[int | None, str | None]:
    """The person's app redeemed the callback's token (inside the caller's transaction): the code goes as a pasted one
    does, if `member_id` is the sign-in's person (who started it: sign-ins are a person's). Anyone else ends it, saying
    who tried. (the code job, or None) and why it was refused."""
    if s["member_id"] != member_id:
        whose, who = board.member(conn, s["member_id"])["handle"], board.member(conn, member_id)["handle"]
        _end(conn, s, f"@{who} tried to finish this sign-in, but @{whose} started it. Start it again from Pointman.")
        return None, f"@{whose} started this sign-in, so only they can finish it. Nothing was saved."
    if state(conn, s)["state"] != "waiting" or s["code_request"] is not None or not redirects(conn, s):
        return None, STOPPED
    with _lock:
        _codes[s["id"]] = (code, time.time() + CODE_SECONDS)
    return _code_job(conn, s), None


def _end(conn, s, why: str) -> None:
    """It fails, saying why: its code job, ended before its node saw it. Its card says so (MB-1190)."""
    from . import sign_in_cards

    rid = _code_job(conn, s)
    conn.execute("UPDATE requests SET status = 'failed', message = ?, updated_at = ? WHERE id = ?",
                 (why[:300], db.now(), rid))
    sign_in_cards.job_ended(conn, rid)


def cancel(conn, s) -> None:
    """Stopped by its person (MB-1190: CancelCommand on its card, or Try again starting another), inside the caller's
    transaction: its open jobs are cancelled, so its node stops and a late store is refused (`store`). One waiting
    with no job open (for a code, or a redirect) gets its code job cancelled before any node sees it, so a late
    redirect or finish is refused too. Nothing held for it in memory stays. One that's over is left as it is."""
    if state(conn, s)["state"] in ("done", "failed"):
        return
    t, why = db.now(), "cancelled by its person"
    conn.execute("""UPDATE requests SET status = 'cancelled', message = ?, updated_at = ?
                    WHERE id IN (?, ?) AND status IN ('queued', 'running')""",
                 (why, t, s["start_request"] or 0, s["code_request"] or 0))
    if s["code_request"] is None and _req(conn, s["start_request"])["status"] == "done":
        rid = _code_job(conn, s)
        conn.execute("UPDATE requests SET status = 'cancelled', message = ?, updated_at = ? WHERE id = ?",
                     (why, t, rid))
    with _lock:
        _codes.pop(s["id"], None)
        for k in [k for k, v in _states.items() if v[0] == s["id"]]:
            _states.pop(k, None)
    text_refs.touch(conn, "sign_in", str(s["id"]))


def started(conn, request_id: int) -> None:
    """Its start's job is done (inside the caller's transaction): one that waits gets its node's
    `credential.wait` now, in the code job's place, since nothing will be pasted."""
    s = conn.execute(f"{ROW} WHERE s.start_request = ?", (request_id,)).fetchone()
    if s is None or s["code_request"] is not None or not waits(conn, s) or redirects(conn, s):
        return
    who = board.member(conn, s["member_id"])
    rid = _queue(conn, WAIT, {"ext": s["ext"], "form": s["form"], "label": s["label"], "sign_in": f"sgn_{s['id']}"},
                 s["machine"], s["member_id"], who["handle"], s["workspace_id"])
    conn.execute("UPDATE sign_ins SET code_request = ?, code_at = ? WHERE id = ?", (rid, db.now(), s["id"]))


def give_code(conn, s, code: str) -> None:
    """The code the person pasted: kept in memory for its node, which is asked to finish."""
    code = (code or "").strip()
    if not code or len(code) > 4096:
        raise SignInError(400, "code: what the sign-in page showed")
    now = state(conn, s)
    if now["state"] != "code":
        said = "it finishes by itself once the page says yes" if now["state"] == "waiting" else f"it's {now['state']}"
        raise SignInError(409, f"this sign-in isn't waiting for a code ({said})")
    with _lock:
        _codes[s["id"]] = (code, time.time() + CODE_SECONDS)
    _code_job(conn, s)


def _code_job(conn, s) -> int:
    """`credential.code` for the sign-in's node: it takes the code and finishes."""
    who = board.member(conn, s["member_id"])
    rid = _queue(conn, "credential.code", {"ext": s["ext"], "form": s["form"], "label": s["label"],
                                           "sign_in": f"sgn_{s['id']}"},
                 s["machine"], s["member_id"], who["handle"], s["workspace_id"])
    conn.execute("UPDATE sign_ins SET code_request = ?, code_at = ? WHERE id = ?", (rid, db.now(), s["id"]))
    text_refs.touch(conn, "sign_in", str(s["id"]))
    _card_touch(conn, s["id"])
    return rid


def _card_touch(conn, sid: int) -> None:
    from . import form_cards     # (it imports this module)

    form_cards.touch(conn, sid)


def take_code(s) -> str | None:
    """The code, once, to the sign-in's own node, while it's fresh."""
    with _lock:
        got = _codes.pop(s["id"], None)
    if got is None or got[1] < time.time():
        return None
    return got[0]


def store(conn, s, name: str, machine: str) -> int:
    """The node's one new version of the sign-in's item (inside the caller's transaction): the person's,
    sealed to every approved machine. Returns its secret id."""
    now = state(conn, s)
    second = _req(conn, s["code_request"])
    if s["machine"] != machine:
        raise SignInError(403, f"that sign-in is {s['machine']}'s")
    if now["state"] not in ("storing", "waiting") or second is None or second["status"] not in ("queued", "running"):
        raise SignInError(409, "that sign-in isn't storing now")
    if s["secret_id"] is not None:
        raise SignInError(409, "that sign-in stored its value already")
    pasted = not now["waits"] or redirects(conn, s)     # (a redirect's code is as fresh as a pasted one)
    if pasted and (s["code_at"] is None or db.now() - s["code_at"] > CODE_SECONDS):
        raise SignInError(409, "the code was given more than 5 minutes ago: start again")
    if not now["item"] or name != now["item"]:
        raise SignInError(403, f"that sign-in stores {now['item'] or 'nothing yet'}, not {name}")
    sid = vault.store(conn, name=name, member_id=s["member_id"], machine=vault.APP, grant=[], hours=None,
                      note="", channel_id=None, text="")
    conn.execute("UPDATE vault_items SET workspace_id = ? WHERE name = ?", (s["workspace_id"], name))
    conn.execute("UPDATE sign_ins SET secret_id = ? WHERE id = ?", (sid, s["id"]))
    audit.record(conn, s["member_id"], "secret.store", name,
                 {"via": f"node {machine}", "sign_in": f"sgn_{s['id']}", "version": vault.get(conn, sid)["version"]},
                 workspace_id=s["workspace_id"])
    return sid


def made_by(conn, secret_id: int):
    """The sign-in a version came from, if one did."""
    return conn.execute(f"{ROW} WHERE s.secret_id = ?", (secret_id,)).fetchone()
