"""Talks to the review server. Uploads are resumable, so a big proxy survives a
flaky connection or the laptop sleeping halfway through. With S3 storage they go
straight to the bucket as parallel parts, which is several times faster over a
long-distance link than one stream through the server."""

import gzip
import hashlib
import json
import threading
import time
from collections.abc import Callable
from concurrent.futures import ThreadPoolExecutor, as_completed
from pathlib import Path
from urllib.parse import quote

import httpx

CHUNK = 8 * 1024 * 1024
# direct uploads: from Bali each connection to Nuremberg tops out near 0.2 MB/s, so
# throughput comes from parts in flight; 16 filled the line (bench/results/upload.jsonl)
PARALLEL = 16
PART_SIZE = 8 * 1024 * 1024
SMALL = 8 * 1024 * 1024    # up to this, one PUT to the server (1 round trip instead of 3)
MAX_INFLIGHT = 32          # parts in flight to the bucket across every upload at once


class ServerError(RuntimeError):
    pass


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        while data := f.read(1 << 22):
            h.update(data)
    return h.hexdigest()


class Client:
    def __init__(self, server: str, token: str, *, timeout: float = 60, parallel: int = PARALLEL,
                 part_size: int = PART_SIZE):
        self.server = server.rstrip("/")
        self.http = httpx.Client(base_url=self.server, timeout=timeout,
                                 headers={"Authorization": f"Bearer {token}"})
        self.parallel = max(1, parallel)
        self.part_size = part_size
        self._one_shot: bool | None = None
        # set when the agent is stopping: queued parts give up at once (the upload resumes from the
        # parts already in the bucket next time) instead of holding up the exit until it's all sent
        self.stopping = threading.Event()
        # the bucket: presigned URLs carry their own auth, so no token header. The daemon shares one
        # Client between its workers, so parts in flight are capped across all uploads together
        # (Hetzner refused some past ~100 connections); each waits its turn instead of timing out.
        self.inflight = threading.BoundedSemaphore(max(self.parallel, MAX_INFLIGHT))
        self.s3 = httpx.Client(timeout=httpx.Timeout(30, read=300, write=300, pool=None),
                               limits=httpx.Limits(max_connections=max(self.parallel, MAX_INFLIGHT),
                                                   max_keepalive_connections=self.parallel))

    def _call(self, method: str, url: str, *, retries: int = 3, **kw):
        delay = 2.0
        for attempt in range(retries):
            try:
                r = self.http.request(method, url, **kw)
            except httpx.TransportError as e:
                if attempt == retries - 1:
                    raise ServerError(f"can't reach {self.server}: {e}") from e
                time.sleep(delay)
                delay *= 2
                continue
            if r.status_code >= 500 and attempt < retries - 1:
                time.sleep(delay)
                delay *= 2
                continue
            if r.status_code >= 400:
                raise ServerError(f"{method} {url} -> {r.status_code}: {r.text[:300]}")
            return r.json() if r.content else None
        raise ServerError("unreachable")

    # ------------------------------------------------------------ uploads

    def upload(self, path: Path, mime: str | None, progress: Callable[[float], None] = lambda f: None, *,
               direct: bool = True) -> str:
        sha = sha256_file(path)
        size = path.stat().st_size
        if size <= SMALL and self._one_shot is not False:
            r = self._put_small(path, sha, mime)
            if r:
                progress(1.0)
                return sha
        ask = {"sha256": sha, "size": size, "mime": mime, "direct": direct, "part_size": self.part_size}
        start = self._call("POST", "/v1/node/uploads", json=ask)
        if start["exists"]:
            return sha
        if start.get("mode") == "s3":
            self._upload_parts(path, ask, start, progress)
            return sha
        uid, offset = start["id"], start["received"]
        with open(path, "rb") as f:
            while offset < size:
                f.seek(offset)
                chunk = f.read(CHUNK)
                try:
                    r = self.http.put(f"/v1/node/uploads/{uid}", params={"offset": offset}, content=chunk,
                                      timeout=300)
                except httpx.TransportError:
                    time.sleep(3)
                    offset = self._call("POST", "/v1/node/uploads",
                                        json={"sha256": sha, "size": size, "mime": mime}).get("received", 0)
                    continue
                if r.status_code == 409:   # server has a different idea of the offset: resume from there
                    offset = r.json()["received"]
                    continue
                if r.status_code >= 400:
                    raise ServerError(f"upload chunk -> {r.status_code}: {r.text[:200]}")
                offset = r.json()["received"]
                progress(offset / size if size else 1.0)
        self._call("POST", f"/v1/node/uploads/{uid}/complete", timeout=600)
        return sha

    def _put_small(self, path: Path, sha: str, mime: str | None) -> bool:
        """PUT /v1/node/blobs/<sha>; False if the server doesn't have it (older) or it didn't work."""
        for attempt in range(3):
            try:
                r = self.http.put(f"/v1/node/blobs/{sha}", params={"mime": mime} if mime else None,
                                  content=path.read_bytes(), timeout=120)
            except httpx.TransportError:
                time.sleep(2 * (attempt + 1))
                continue
            if r.status_code in (404, 405):
                self._one_shot = False     # an older server: use the resumable protocol from now on
                return False
            if r.status_code < 300:
                return True
            if r.status_code < 500:
                raise ServerError(f"upload {path.name} -> {r.status_code}: {r.text[:200]}")
            time.sleep(2 * (attempt + 1))
        return False

    def _upload_parts(self, path: Path, ask: dict, start: dict, progress: Callable[[float], None]) -> None:
        """PUT the missing parts to their presigned URLs, `parallel` at a time, then
        have the server stitch and verify them. Failed or expired parts are retried
        by asking the server again, which hands out fresh URLs for what's missing."""
        size = ask["size"]
        for _ in range(6):
            if self.stopping.is_set():
                raise ServerError(f"stopped uploading {path.name} (it resumes next time)")
            part_size, sent, lock = start["part_size"], start["received"], threading.Lock()
            progress(sent / size)

            def put(part: dict) -> int:
                if self.stopping.is_set():
                    raise ServerError("stopping")
                offset = (part["number"] - 1) * part_size
                length = min(part_size, size - offset)
                with open(path, "rb") as f:
                    f.seek(offset)
                    data = f.read(length)
                delay = 2.0
                for attempt in range(4):
                    try:
                        with self.inflight:
                            r = self.s3.put(part["url"], content=data)
                    except httpx.TransportError:
                        r = None
                    if r is not None and r.status_code == 200:
                        return length
                    if r is not None and r.status_code in (400, 403, 404):
                        break   # expired URL or aborted upload: the server will sort it out
                    time.sleep(delay)
                    delay *= 2
                raise ServerError(f"part {part['number']} -> {r.status_code if r is not None else 'no connection'}")

            failed = False
            with ThreadPoolExecutor(self.parallel) as pool:
                for fut in as_completed([pool.submit(put, part) for part in start["parts"]]):
                    try:
                        n = fut.result()
                    except ServerError:
                        failed = True
                        continue
                    with lock:
                        sent += n
                    progress(sent / size)
            if not failed:
                r = self.http.post(f"/v1/node/uploads/{start['id']}/complete", timeout=900)
                if r.status_code < 300:
                    return
                if r.status_code != 409:   # 409: some parts never arrived; anything else is final
                    raise ServerError(f"completing upload -> {r.status_code}: {r.text[:300]}")
            time.sleep(2)
            start = self._call("POST", "/v1/node/uploads", json=ask)
            if start["exists"]:
                return
        raise ServerError(f"gave up uploading {path.name}")

    # ------------------------------------------------------------ everything else

    def health(self) -> dict:
        return self._call("GET", "/v1/node/health", retries=1)

    def me(self) -> dict:
        return self._call("GET", "/v1/node/me", retries=1)

    def publish(self, payload: dict) -> dict:
        return self._call("POST", "/v1/node/publish", json=payload)

    def report_health(self, machine: str, parts: list[dict]) -> dict:
        """What this node runs and what each part needs (node health); it replaces the last report."""
        return self._call("POST", "/v1/node/health", json={"machine": machine, "parts": parts}, retries=1)

    def heartbeat(self, info: dict) -> dict:
        return self._call("POST", "/v1/node/agent/heartbeat", json={"info": info}, retries=1)

    def put_index(self, root: str, files: list[dict]) -> dict:
        body = gzip.compress(json.dumps({"root": root, "files": files}).encode())
        return self._call("PUT", "/v1/node/agent/index", content=body, headers={"Content-Type": "application/gzip"})

    def claim(self, kinds: list[str], machine: str | None = None) -> dict | None:
        """The next queued request of these kinds: for this machine (secrets) or for any Mac."""
        return self._call("POST", "/v1/node/requests/claim", json={"kinds": kinds, "machine": machine}, retries=1)

    # secrets (vault.py): the board only ever sees them sealed

    def put_machine_key(self, machine: str, public_key: str, opens: list[str] | None = None) -> dict:
        return self._call("PUT", "/v1/node/agent/machine-key", retries=1,
                          json={"machine": machine, "public_key": public_key, "opens": opens or []})

    def machine_keys(self, machines: list[str]) -> dict[str, dict]:
        """{machine: {"key": …, "opens": [...]}}; a board from before formats sends bare keys (v1)."""
        got = self._call("GET", "/v1/node/agent/machine-keys", params={"machines": ",".join(machines), "formats": "true"})
        return {m: v if isinstance(v, dict) else {"key": v, "opens": ["v1"]} for m, v in got.items()}

    def put_secret(self, secret_id: int, seals: dict[str, str], info: dict) -> dict:
        return self._call("PUT", f"/v1/node/agent/secrets/{secret_id}", json={"seals": seals, "info": info})

    def add_seals(self, secret_id: int, seals: dict[str, str]) -> dict:
        return self._call("PUT", f"/v1/node/agent/secrets/{secret_id}/seals", json={"seals": seals, "info": {}})

    def redeem(self, ticket: str, machine: str, command: str) -> dict:
        return self._call("POST", "/v1/node/agent/vault/redeem", json={"ticket": ticket, "machine": machine,
                                                                    "command": command}, retries=1)

    def secret_seal(self, secret_id: int, machine: str) -> dict:
        return self._call("GET", f"/v1/node/agent/secrets/{secret_id}/seal", params={"machine": machine})

    # OAuth sign-in for integrations (server/oauth.py): codes once, tokens only sealed

    def oauth_person(self, token: str) -> dict:
        return self._call("POST", "/v1/node/agent/oauth/person", json={"token": token}, retries=2)

    def oauth_state(self, *, state: str, extension: str, person: str, machine: str,
                    started_by: str | None = None) -> dict:
        return self._call("POST", "/v1/node/agent/oauth/states", json={"state": state, "extension": extension,
                                                                   "person": person, "machine": machine,
                                                                   "started_by": started_by})

    def oauth_code(self, state: str, machine: str) -> dict:
        return self._call("POST", "/v1/node/agent/oauth/code", json={"state": state, "machine": machine}, retries=1)

    # Signing an extension's account in from the apps (MB-216): the code once, the value only sealed

    def sign_in_code(self, sign_in: str, machine: str) -> str:
        """The code the person pasted in the app: core keeps it in memory and gives it out once."""
        got = self._call("GET", f"/v1/node/sign-ins/{quote(sign_in, safe='')}/code", params={"machine": machine},
                         retries=1)
        return str((got or {}).get("code") or "")

    def sign_in_secret(self, sign_in: str, name: str) -> dict:
        """A new version of the sign-in's vault item: {id, item, version, seal_to: [{machine, key}]}."""
        return self._call("POST", "/v1/node/secrets", json={"sign_in": sign_in, "name": name}, retries=1)

    def sign_in_seals(self, secret: str, seals: dict[str, str]) -> dict:
        return self._call("PUT", f"/v1/node/secrets/{quote(secret, safe='')}/seals",
                          json={"seals": [{"machine": m, "sealed": v} for m, v in seals.items()]}, retries=1)

    def vault_names(self, prefix: str, machine: str) -> list[str]:
        """An extension's vault items this machine holds a seal for, under its prefix ("rota."), for its
        secret.list. Core answers only for an extension the node's last health report has installed."""
        got = self._call("GET", "/v1/node/vault", params={"prefix": prefix, "machine": machine}, retries=1)
        items = got.get("items", []) if isinstance(got, dict) else got or []
        return [i if isinstance(i, str) else str(i.get("name")) for i in items if isinstance(i, (str, dict))]

    def vault_item(self, name: str, machine: str) -> dict | None:
        """This machine's seal of an extension's vault item, newest version: {secret, version, sealed}, or None."""
        try:
            r = self.http.get(f"/v1/node/vault/{quote(name, safe='')}", params={"machine": machine})
        except httpx.TransportError as e:
            raise ServerError(f"can't reach {self.server}: {e}") from e
        if r.status_code == 404:
            return None
        if r.status_code >= 400:
            raise ServerError(f"GET /v1/node/vault/{name} -> {r.status_code}: {r.text[:300]}")
        return r.json()

    def oauth_tokens(self, extension: str, person: str, machine: str) -> dict | None:
        """This machine's seal of the person's tokens, or None when they haven't signed in here."""
        try:
            r = self.http.get("/v1/node/agent/oauth/tokens", params={"extension": extension, "person": person,
                                                                 "machine": machine})
        except httpx.TransportError as e:
            raise ServerError(f"can't reach {self.server}: {e}") from e
        if r.status_code == 404:
            return None
        if r.status_code >= 400:
            raise ServerError(f"GET /v1/node/agent/oauth/tokens -> {r.status_code}: {r.text[:300]}")
        return r.json()

    def oauth_new_tokens(self, extension: str, person: str, machine: str) -> dict:
        return self._call("POST", "/v1/node/agent/oauth/tokens", json={"extension": extension, "person": person,
                                                                   "machine": machine})

    def update_request(self, rid: int, **fields) -> dict:
        return self._call("PATCH", f"/v1/node/requests/{rid}", json=fields)

    def requests(self, status: str | None = None) -> list[dict]:
        return self._call("GET", "/v1/node/requests", params={"status": status} if status else None)

    def notes_since(self, since: float) -> list[dict]:
        return self._call("GET", "/v1/node/notes", params={"since": since, "include_deleted": True, "limit": 5000})

    def all_notes(self) -> list[dict]:
        return self._call("GET", "/v1/node/notes", params={"limit": 5000})

    def note_synced(self, note_id: int, info: dict) -> None:
        self._call("POST", f"/v1/node/notes/{note_id}/synced", json={"info": info})

    def delete_asset(self, asset_id: int) -> None:
        self._call("DELETE", f"/v1/node/assets/{asset_id}")

    def status(self) -> dict:
        return self._call("GET", "/v1/node/status")
