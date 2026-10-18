"""Profile pictures. An agent describes itself and the server has gpt-image-2 draw it (the key is
the server's, so no agent needs one); a person uploads a photo. Either way it's kept as a 512 px
square WebP blob, and member JSON carries it for the apps."""

import base64
import hashlib
import io
import os
import tempfile
from pathlib import Path

import httpx
from PIL import Image, ImageOps

from . import db

SIZE = 512
STYLE = ("A profile avatar in the style of a PlayStation Network avatar: one bold, fun character or emblem, "
         "centred and filling the frame, vivid colours and clean shapes on a plain solid background. No text, "
         "letters, numbers, logos or real people. Memorable even when shown small. The subject: ")


class AvatarError(Exception):
    pass


def generate(description: str) -> bytes:
    """A new avatar from a description of who it's for, as a 512 px WebP."""
    key = os.environ.get("OPENAI_API_KEY")
    if not key:
        raise AvatarError("image generation isn't set up on the board (no OPENAI_API_KEY)")
    description = " ".join(description.split())[:1000]
    if not description:
        raise AvatarError("describe what to draw: who you are and what you do, as a character")
    r = httpx.post("https://api.openai.com/v1/images/generations", timeout=180,
                   headers={"Authorization": f"Bearer {key}"},
                   json={"model": "gpt-image-2", "prompt": STYLE + description, "size": "1024x1024", "n": 1})
    if r.status_code >= 400:
        try:
            why = r.json()["error"]["message"]
        except (ValueError, KeyError, TypeError):
            why = r.text
        raise AvatarError(f"the image model said: {why[:300]}")
    return square(base64.b64decode(r.json()["data"][0]["b64_json"]))


def square(data: bytes) -> bytes:
    """Any image as a 512 px square WebP: turned upright, cropped to the centre."""
    try:
        img = ImageOps.exif_transpose(Image.open(io.BytesIO(data)))
    except Exception as e:  # noqa: BLE001 - Pillow raises many kinds for bad input
        raise AvatarError("that isn't an image") from e
    img = ImageOps.fit(img.convert("RGB"), (SIZE, SIZE), Image.LANCZOS)
    out = io.BytesIO()
    img.save(out, "WEBP", quality=88)
    return out.getvalue()


def store(conn, storage, member_id: int, webp: bytes) -> None:
    """Keep the picture as a blob and make it the member's."""
    sha = hashlib.sha256(webp).hexdigest()
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "avatar.webp"
        path.write_bytes(webp)
        storage.put_file(sha, path, "image/webp")
    with db.transaction(conn):
        conn.execute("""INSERT INTO blobs (sha256, size, mime, created_at) VALUES (?, ?, ?, ?)
                        ON CONFLICT (sha256) DO UPDATE SET held_on = NULL""",      # stored: held nowhere else
                     (sha, len(webp), "image/webp", db.now()))
        conn.execute("UPDATE members SET avatar_sha = ? WHERE id = ?", (sha, member_id))
