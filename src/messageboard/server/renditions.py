"""Images resized for the screen they're shown on.

From far away, bytes cost time: a new connection starts slowly, so a 4 MB PNG shown in a
phone's 1170-pixel-wide view takes seconds, while the same picture at that size as WebP is a
few hundred KB. /media/...?w=1280 asks for one; the server makes it once and keeps it on disk.
Sizes are snapped to a fixed set so the cache can't be flooded, and an image that's already
small enough is sent as it is."""

from __future__ import annotations

import os
import threading
import uuid
from contextlib import AbstractContextManager
from pathlib import Path
from typing import Callable

WIDTHS = (160, 320, 640, 1280, 1920, 2560)
RESIZABLE = {"image/png", "image/jpeg", "image/webp", "image/gif", "image/tiff", "image/bmp"}


def snap(width: int) -> int:
    """The smallest standard size at least this wide (the largest if it's bigger than all)."""
    return next((w for w in WIDTHS if w >= width), WIDTHS[-1])


class Renditions:
    def __init__(self, root: Path, max_bytes: int):
        self.root = root
        self.max_bytes = max_bytes
        self.root.mkdir(parents=True, exist_ok=True)
        self._size: int | None = None
        self._locks: dict[str, threading.Lock] = {}
        self._guard = threading.Lock()

    def path(self, sha: str, width: int) -> Path:
        return self.root / sha[:2] / f"{sha}-{width}.webp"

    def _as_is(self, sha: str, width: int) -> Path:
        """Marker: at this width the original is sent as it is (already small, or not decodable)."""
        return self.root / sha[:2] / f"{sha}-{width}.orig"

    def _lock(self, key: str) -> threading.Lock:
        with self._guard:
            return self._locks.setdefault(key, threading.Lock())

    def get(self, sha: str, width: int, original: Callable[[], AbstractContextManager[Path]]) -> Path | None:
        """The rendition, made now if needed; None means send the original. original() gives
        the original's path on this disk for as long as it's open (fetched only when needed)."""
        out, as_is = self.path(sha, width), self._as_is(sha, width)
        if hit := self._hit(out, as_is):
            return hit if hit is out else None
        key = f"{sha}-{width}"
        with self._lock(key):                     # a prefetch and a view of the same image: make it once
            if hit := self._hit(out, as_is):
                return hit if hit is out else None
            try:
                made = self._make(original, out, width)
            finally:
                with self._guard:
                    self._locks.pop(key, None)
            if not made:
                as_is.parent.mkdir(parents=True, exist_ok=True)
                as_is.touch()
                return None
        self._size = (self._size if self._size is not None else self._scan()) + out.stat().st_size
        if self._size > self.max_bytes:
            self.evict()
        return out

    @staticmethod
    def _hit(out: Path, as_is: Path) -> Path | None:
        for p in (out, as_is):
            if p.exists():
                try:
                    os.utime(p)
                except OSError:
                    pass
                return p
        return None

    @staticmethod
    def _make(original, out: Path, width: int) -> bool:
        from PIL import Image, ImageOps

        try:
            with original() as src, Image.open(src) as im:
                if max(im.size) <= width:
                    return False
                im.draft("RGB", (width, width))          # JPEGs decode straight at a smaller size
                im = ImageOps.exif_transpose(im)
                im.thumbnail((width, width), Image.Resampling.LANCZOS)
                if im.mode not in ("RGB", "RGBA"):
                    im = im.convert("RGBA" if "A" in im.getbands() or "transparency" in im.info else "RGB")
                out.parent.mkdir(parents=True, exist_ok=True)
                tmp = out.with_name(f"{out.name}.{uuid.uuid4().hex}.tmp")
                im.save(tmp, "WEBP", quality=80, method=4)
        except Exception:  # noqa: BLE001 - not an image Pillow can read: the original will do
            return False
        os.replace(tmp, out)
        return True

    def _scan(self) -> int:
        return sum(p.stat().st_size for p in self.root.glob("*/*.webp"))

    def evict(self) -> None:
        files = sorted(self.root.glob("*/*.webp"), key=lambda p: p.stat().st_mtime)
        total = sum(p.stat().st_size for p in files)
        for p in files:
            if total <= self.max_bytes * 0.8:
                break
            total -= p.stat().st_size
            p.unlink(missing_ok=True)
        self._size = total
