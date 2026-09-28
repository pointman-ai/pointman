"""Talks to the review server. Uploads are chunked and resumable, so a big proxy
survives a flaky connection or the laptop sleeping halfway through."""

import gzip
import hashlib
import json
import time
from collections.abc import Callable
from pathlib import Path

import httpx

CHUNK = 8 * 1024 * 1024


class ServerError(RuntimeError):
    pass


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        while data := f.read(1 << 22):
            h.update(data)
    return h.hexdigest()


class Client:
    def __init__(self, server: str, token: str, *, timeout: float = 60):
        self.server = server.rstrip("/")
        self.http = httpx.Client(base_url=self.server, timeout=timeout,
                                 headers={"Authorization": f"Bearer {token}"})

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

    def upload(self, path: Path, mime: str | None, progress: Callable[[float], None] = lambda f: None) -> str:
        sha = sha256_file(path)
        size = path.stat().st_size
        start = self._call("POST", "/api/uploads", json={"sha256": sha, "size": size, "mime": mime})
        if start["exists"]:
            return sha
        uid, offset = start["id"], start["received"]
        with open(path, "rb") as f:
            while offset < size:
                f.seek(offset)
                chunk = f.read(CHUNK)
                try:
                    r = self.http.put(f"/api/uploads/{uid}", params={"offset": offset}, content=chunk,
                                      timeout=300)
                except httpx.TransportError:
                    time.sleep(3)
                    offset = self._call("POST", "/api/uploads",
                                        json={"sha256": sha, "size": size, "mime": mime}).get("received", 0)
                    continue
                if r.status_code == 409:   # server has a different idea of the offset: resume from there
                    offset = r.json()["received"]
                    continue
                if r.status_code >= 400:
                    raise ServerError(f"upload chunk -> {r.status_code}: {r.text[:200]}")
                offset = r.json()["received"]
                progress(offset / size if size else 1.0)
        self._call("POST", f"/api/uploads/{uid}/complete", timeout=600)
        return sha

    # ------------------------------------------------------------ everything else

    def health(self) -> dict:
        return self._call("GET", "/api/health", retries=1)

    def me(self) -> dict:
        return self._call("GET", "/api/me", retries=1)

    def publish(self, payload: dict) -> dict:
        return self._call("POST", "/api/publish", json=payload)

    def heartbeat(self, info: dict) -> dict:
        return self._call("POST", "/api/agent/heartbeat", json={"info": info}, retries=1)

    def put_index(self, root: str, files: list[dict]) -> dict:
        body = gzip.compress(json.dumps({"root": root, "files": files}).encode())
        return self._call("PUT", "/api/agent/index", content=body, headers={"Content-Type": "application/gzip"})

    def claim(self, kinds: list[str]) -> dict | None:
        return self._call("POST", "/api/requests/claim", json={"kinds": kinds}, retries=1)

    def update_request(self, rid: int, **fields) -> dict:
        return self._call("PATCH", f"/api/requests/{rid}", json=fields)

    def requests(self, status: str | None = None) -> list[dict]:
        return self._call("GET", "/api/requests", params={"status": status} if status else None)

    def notes_since(self, since: float) -> list[dict]:
        return self._call("GET", "/api/notes", params={"since": since, "include_deleted": True, "limit": 5000})

    def all_notes(self) -> list[dict]:
        return self._call("GET", "/api/notes", params={"limit": 5000})

    def note_synced(self, note_id: int, info: dict) -> None:
        self._call("POST", f"/api/notes/{note_id}/synced", json={"info": info})

    def delete_asset(self, asset_id: int) -> None:
        self._call("DELETE", f"/api/assets/{asset_id}")

    def status(self) -> dict:
        return self._call("GET", "/api/status")
