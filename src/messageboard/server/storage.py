"""Where blobs live. Content-addressed by sha256, so the same file published
twice is stored once.

- `LocalStorage`: a folder on disk (the local phase, or a Hetzner volume).
- `S3Storage`: any S3-compatible bucket (Hetzner Object Storage, R2, MinIO).
  Media is handed out as short-lived presigned URLs, so video never streams
  through the API server.
"""

import os
import shutil
from collections.abc import Iterator
from pathlib import Path

from ..env import env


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

    def presigned_url(self, sha: str, name: str, mime: str | None) -> str | None:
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
                 access_key: str | None, secret_key: str | None, prefix: str = "blobs/"):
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
            config=Config(signature_version="s3v4", s3={"addressing_style": "virtual"}),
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

    def presigned_url(self, sha: str, name: str, mime: str | None) -> str | None:
        params = {"Bucket": self.bucket, "Key": self._key(sha)}
        if mime:
            params["ResponseContentType"] = mime
        return self.client.generate_presigned_url("get_object", Params=params, ExpiresIn=3 * 3600)

    def iter_bytes(self, sha: str, chunk: int = 1 << 20) -> Iterator[bytes]:
        body = self.client.get_object(Bucket=self.bucket, Key=self._key(sha))["Body"]
        yield from body.iter_chunks(chunk)

    def delete(self, sha: str) -> None:
        self.client.delete_object(Bucket=self.bucket, Key=self._key(sha))


def from_env(data_dir: Path):
    """MB_STORAGE=local (default) keeps blobs in <data>/blobs.
    MB_STORAGE=s3 reads MB_S3_BUCKET, MB_S3_ENDPOINT, MB_S3_REGION,
    MB_S3_ACCESS_KEY, MB_S3_SECRET_KEY (DAILIES_* names still work)."""
    kind = env("STORAGE", "local")
    if kind == "local":
        return LocalStorage(data_dir / "blobs")
    if kind == "s3":
        return S3Storage(
            env("S3_BUCKET"),
            endpoint=env("S3_ENDPOINT"),
            region=env("S3_REGION"),
            access_key=env("S3_ACCESS_KEY"),
            secret_key=env("S3_SECRET_KEY"),
        )
    raise ValueError(f"unknown MB_STORAGE {kind!r}")


def free_bytes(path: Path) -> int:
    return shutil.disk_usage(path).free
