"""Where blobs live. Content-addressed by sha256, so the same file published
twice is stored once.

- `LocalStorage`: a folder on disk (the local phase, or a Hetzner volume).
- `BrokerStorage`: a hosted cell's blobs, kept in the bucket by the host's broker (deploy/cells/provisioner.py),
  which holds the bucket's only key: the cell's core has a token that reaches its own workspace's objects and
  nothing else. Bytes go through the broker, so no presigned URLs and no direct uploads.
- `S3Storage`: any S3-compatible bucket (Hetzner Object Storage, R2, MinIO).
  Media is handed out as short-lived presigned URLs, so video never streams
  through the API server.
"""

import hashlib
import os
import shutil
import uuid
from collections.abc import Iterator
from pathlib import Path

from ..env import env
from . import settings


class LocalStorage:
    kind = "local"

    def __init__(self, root: Path):
        self.root = root
        self.root.mkdir(parents=True, exist_ok=True)

    def _path(self, sha: str) -> Path:
        return self.root / sha[:2] / sha

    def has(self, sha: str) -> bool:
        return self._path(sha).exists()

    def put_file(self, sha: str, src: Path, mime: str | None) -> None:
        dest = self._path(sha)
        dest.parent.mkdir(parents=True, exist_ok=True)
        if dest.exists():
            src.unlink(missing_ok=True)
            return
        os.replace(src, dest)

    def local_path(self, sha: str) -> Path | None:
        path = self._path(sha)
        return path if path.exists() else None

    def presigned_url(self, sha: str, name: str, mime: str | None, expires: int = 0) -> str | None:
        return None

    def iter_bytes(self, sha: str, chunk: int = 1 << 20) -> Iterator[bytes]:
        with open(self._path(sha), "rb") as f:
            while data := f.read(chunk):
                yield data

    def delete(self, sha: str) -> None:
        self._path(sha).unlink(missing_ok=True)


class S3Storage:
    kind = "s3"

    def __init__(self, bucket: str, *, endpoint: str | None, region: str | None,
                 access_key: str | None, secret_key: str | None, prefix: str = "blobs/", path_style: bool = False):
        import boto3
        from botocore.config import Config

        self.bucket = bucket
        self.prefix = prefix
        self.client = boto3.client(
            "s3",
            endpoint_url=endpoint,
            region_name=region,
            aws_access_key_id=access_key,
            aws_secret_access_key=secret_key,
            config=Config(signature_version="s3v4", s3={"addressing_style": "path" if path_style else "virtual"},
                          max_pool_connections=32, retries={"max_attempts": 5, "mode": "standard"}),
        )

    def _key(self, sha: str) -> str:
        return f"{self.prefix}{sha[:2]}/{sha}"

    def has(self, sha: str) -> bool:
        from botocore.exceptions import ClientError

        try:
            self.client.head_object(Bucket=self.bucket, Key=self._key(sha))
            return True
        except ClientError:
            return False

    def put_file(self, sha: str, src: Path, mime: str | None) -> None:
        self.upload(sha, src, mime)
        src.unlink(missing_ok=True)

    def upload(self, sha: str, src: Path, mime: str | None) -> None:
        """Copy a file into the bucket, leaving the file where it is."""
        extra = {"ContentType": mime} if mime else {}
        self.client.upload_file(str(src), self.bucket, self._key(sha), ExtraArgs=extra)

    # ---- direct uploads: the client PUTs parts straight to the bucket with presigned URLs

    # (key: a staged upload's own key, API v1's; without one, the parts go straight to the blob)

    def start_multipart(self, sha: str, mime: str | None, key: str | None = None) -> str:
        extra = {"ContentType": mime} if mime else {}
        return self.client.create_multipart_upload(Bucket=self.bucket, Key=key or self._key(sha), **extra)["UploadId"]

    def part_urls(self, sha: str, upload_id: str, numbers: list[int], expires: int,
                  key: str | None = None) -> dict[int, str]:
        return {n: self.client.generate_presigned_url(
                    "upload_part", ExpiresIn=expires,
                    Params={"Bucket": self.bucket, "Key": key or self._key(sha), "UploadId": upload_id,
                            "PartNumber": n})
                for n in numbers}

    def uploaded_parts(self, sha: str, upload_id: str, key: str | None = None) -> list[dict]:
        """[{PartNumber, ETag, Size}] received so far; raises if the upload is gone."""
        parts = []
        for page in self.client.get_paginator("list_parts").paginate(Bucket=self.bucket, Key=key or self._key(sha),
                                                                      UploadId=upload_id):
            parts.extend(page.get("Parts", []))
        return parts

    def finish_multipart(self, sha: str, upload_id: str, parts: list[dict], key: str | None = None) -> None:
        self.client.complete_multipart_upload(
            Bucket=self.bucket, Key=key or self._key(sha), UploadId=upload_id,
            MultipartUpload={"Parts": [{"PartNumber": p["PartNumber"], "ETag": p["ETag"]}
                                       for p in sorted(parts, key=lambda p: p["PartNumber"])]})

    def abort_multipart(self, sha: str, upload_id: str, key: str | None = None) -> None:
        from botocore.exceptions import ClientError

        try:
            self.client.abort_multipart_upload(Bucket=self.bucket, Key=key or self._key(sha), UploadId=upload_id)
        except ClientError:
            pass

    # ---- staged uploads (API v1): an upload's parts go to a key of its own, and only bytes that
    # match their sha256 become the blob, so no upload can overwrite or delete a stored blob

    def staging_key(self, upload_id: str) -> str:
        return f"staging/{upload_id}"

    def key_sha256(self, key: str) -> str:
        h = hashlib.sha256()
        for chunk in self.client.get_object(Bucket=self.bucket, Key=key)["Body"].iter_chunks(8 << 20):
            h.update(chunk)
        return h.hexdigest()

    def adopt(self, key: str, sha: str) -> None:
        """A staged upload that matched its sha256 becomes the blob (copied inside the bucket),
        unless the blob is stored already; the staged copy goes either way."""
        if not self.has(sha):
            self.client.copy({"Bucket": self.bucket, "Key": key}, self.bucket, self._key(sha))
        self.delete_key(key)

    def sha256_of(self, sha: str) -> str:
        """Hash what's actually stored (fast: the server sits next to the bucket)."""
        h = hashlib.sha256()
        for chunk in self.iter_bytes(sha, chunk=8 << 20):
            h.update(chunk)
        return h.hexdigest()

    def put_key(self, key: str, src: Path) -> None:
        """A file outside the blob store (backups), under its own key."""
        self.client.upload_file(str(src), self.bucket, key)

    def keys(self, prefix: str) -> list[str]:
        out = []
        for page in self.client.get_paginator("list_objects_v2").paginate(Bucket=self.bucket, Prefix=prefix):
            out.extend(o["Key"] for o in page.get("Contents", []))
        return sorted(out)

    def delete_key(self, key: str) -> None:
        self.client.delete_object(Bucket=self.bucket, Key=key)

    def stored(self) -> set[str]:
        """Every blob already in the bucket (one listing instead of a HEAD per blob)."""
        found = set()
        for page in self.client.get_paginator("list_objects_v2").paginate(Bucket=self.bucket, Prefix=self.prefix):
            found.update(o["Key"].rsplit("/", 1)[-1] for o in page.get("Contents", []))
        return found

    def local_path(self, sha: str) -> Path | None:
        return None

    def presigned_url(self, sha: str, name: str, mime: str | None, expires: int = 3 * 3600) -> str | None:
        params = {"Bucket": self.bucket, "Key": self._key(sha)}
        if mime:
            params["ResponseContentType"] = mime
        return self.client.generate_presigned_url("get_object", Params=params, ExpiresIn=expires)

    def iter_bytes(self, sha: str, chunk: int = 1 << 20) -> Iterator[bytes]:
        body = self.client.get_object(Bucket=self.bucket, Key=self._key(sha))["Body"]
        yield from body.iter_chunks(chunk)

    def delete(self, sha: str) -> None:
        self.client.delete_object(Bucket=self.bucket, Key=self._key(sha))


class BrokerStorage:
    """Blobs behind the host's broker: PUT, GET, HEAD and DELETE of /o/<sha256>, with this cell's bearer token.
    The broker knows whose token it is and keeps the objects under that workspace's prefix, so the core names
    only a hash and can't ask for anything else. It checks that bytes put under a hash have that hash."""

    kind = "broker"

    def __init__(self, url: str, token: str):
        import httpx

        self.client = httpx.Client(base_url=url.rstrip("/"), headers={"Authorization": f"Bearer {token}"},
                                   timeout=httpx.Timeout(60.0, read=300.0))

    @staticmethod
    def _path(sha: str) -> str:
        if len(sha) != 64 or any(c not in "0123456789abcdef" for c in sha):
            raise ValueError(f"{sha!r} isn't a sha256")
        return f"/o/{sha}"

    def has(self, sha: str) -> bool:
        return self.client.head(self._path(sha)).status_code == 200

    def put_file(self, sha: str, src: Path, mime: str | None, waits: int = 30) -> None:
        """Upload it; a broker taking as many large uploads as it holds at once says 503 with Retry-After, and this
        waits and sends it again (up to `waits` times)."""
        import time

        for _ in range(waits + 1):
            with open(src, "rb") as f:
                r = self.client.put(self._path(sha), content=iter(lambda: f.read(1 << 20), b""),
                                    headers={"Content-Length": str(src.stat().st_size),
                                             **({"Content-Type": mime} if mime else {})})
            if r.status_code != 503:
                break
            time.sleep(min(60.0, float(r.headers.get("Retry-After") or 10)))
        r.raise_for_status()
        src.unlink(missing_ok=True)

    def local_path(self, sha: str) -> Path | None:
        return None

    def presigned_url(self, sha: str, name: str, mime: str | None, expires: int = 0) -> str | None:
        return None

    def iter_bytes(self, sha: str, chunk: int = 1 << 20, start: int | None = None,
                   end: int | None = None) -> Iterator[bytes]:
        """The blob, or bytes start..end inclusive of it (a ranged GET through the broker to the bucket)."""
        headers = {"Range": f"bytes={start or 0}-{'' if end is None else end}"} if start is not None or end is not None else {}
        with self.client.stream("GET", self._path(sha), headers=headers) as r:
            r.raise_for_status()
            yield from r.iter_bytes(chunk)

    def delete(self, sha: str) -> None:
        self.client.delete(self._path(sha)).raise_for_status()


class BlobCache:
    """Small blobs kept on the server's disk when media lives in a bucket, so the board
    can serve thumbnails, posters and images itself. The app then gets them over the
    connection it already has, instead of a redirect and a new TLS connection to the
    bucket for each one, which costs about a second from far away. Least recently used
    files go first once the cache is over its size."""

    def __init__(self, root: Path, max_bytes: int, max_blob: int):
        self.root = root
        self.max_bytes = max_bytes
        self.max_blob = max_blob
        self.root.mkdir(parents=True, exist_ok=True)
        self._size: int | None = None

    def _path(self, sha: str) -> Path:
        return self.root / sha[:2] / sha

    def get(self, sha: str, fetch) -> Path:
        """The cached file, fetched with fetch(sha) -> Iterator[bytes] on a miss (and checked)."""
        path = self._path(sha)
        if path.exists():
            try:
                os.utime(path)          # recently used
            except OSError:
                pass
            return path
        path.parent.mkdir(parents=True, exist_ok=True)
        tmp = path.with_name(f"{sha}.{uuid.uuid4().hex}.tmp")      # two requests may fill it at once
        h = hashlib.sha256()
        size = 0
        with open(tmp, "wb") as f:
            for chunk in fetch(sha):
                h.update(chunk)
                size += len(chunk)
                f.write(chunk)
        if h.hexdigest() != sha:
            tmp.unlink(missing_ok=True)
            raise ValueError(f"blob {sha[:12]} doesn't match its hash")
        os.replace(tmp, path)
        self._size = (self._size or self._scan()) + size
        if self._size > self.max_bytes:
            self.evict()
        return path

    def _scan(self) -> int:
        return sum(p.stat().st_size for p in self.root.glob("*/*") if p.is_file())

    def evict(self) -> None:
        files = sorted((p for p in self.root.glob("*/*") if p.is_file() and not p.name.endswith(".tmp")),
                       key=lambda p: p.stat().st_mtime)
        total = sum(p.stat().st_size for p in files)
        target = self.max_bytes * 0.8
        for p in files:
            if total <= target:
                break
            total -= p.stat().st_size
            p.unlink(missing_ok=True)
        self._size = total


def from_env(data_dir: Path, kind: str | None = None):
    """MB_STORAGE=local (default) keeps blobs in <data>/blobs.
    MB_STORAGE=broker reads MB_BROKER_URL and MB_BROKER_TOKEN (a hosted cell).
    MB_STORAGE=s3 reads MB_S3_BUCKET, MB_S3_ENDPOINT, MB_S3_REGION,
    MB_S3_ACCESS_KEY, MB_S3_SECRET_KEY (DAILIES_* names still work)."""
    kind = kind or env("STORAGE", "local")
    if kind == "local":
        return LocalStorage(data_dir / "blobs")
    if kind == "broker":
        return BrokerStorage(env("BROKER_URL"), env("BROKER_TOKEN"))
    if kind == "s3":
        return S3Storage(
            env("S3_BUCKET"),
            endpoint=env("S3_ENDPOINT"),
            region=env("S3_REGION"),
            access_key=env("S3_ACCESS_KEY"),
            secret_key=env("S3_SECRET_KEY"),
            path_style=settings.on("S3_PATH_STYLE"),   # MinIO, local test servers
        )
    raise ValueError(f"unknown MB_STORAGE {kind!r}")


def free_bytes(path: Path) -> int:
    return shutil.disk_usage(path).free
