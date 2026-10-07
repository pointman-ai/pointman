"""Turn a file on disk into what the phone needs: small, streamable proxies,
posters and thumbnails. Everything is written into a scratch folder; the
caller uploads it and deletes the folder."""

import json
import logging
import mimetypes
import shutil
import subprocess
from collections.abc import Callable
from dataclasses import dataclass, field
from functools import cache
from pathlib import Path

from PIL import Image, ImageOps

# renders and plates can be huge (16k wide); they're our own files, not untrusted input
Image.MAX_IMAGE_PIXELS = None

log = logging.getLogger(__name__)
Progress = Callable[[str, float | None], None]

THUMB = 640
POSTER = 1600
IMAGE_MAX = 4096
IMAGE_PASSTHROUGH_BYTES = 15 * 1024 * 1024
DARK = (28, 28, 33)


@dataclass
class OutFile:
    role: str
    path: Path
    name: str
    mime: str
    rel: str | None = None          # page files: path relative to the page
    width: int | None = None
    height: int | None = None
    duration: float | None = None


@dataclass
class Build:
    kind: str
    files: list[OutFile]
    meta: dict = field(default_factory=dict)


def mime_of(path: Path | str) -> str:
    ext = Path(path).suffix.lower()
    return {".m4a": "audio/mp4", ".usdz": "model/vnd.usdz+zip", ".md": "text/markdown",
            ".wav": "audio/wav", ".mov": "video/quicktime", ".mp4": "video/mp4", ".glb": "model/gltf-binary",
            ".heic": "image/heic", ".webp": "image/webp", ".psd": "image/vnd.adobe.photoshop",
            }.get(ext) or mimetypes.guess_type(str(path))[0] or "application/octet-stream"


def run(cmd: list[str], *, timeout: float | None = None) -> subprocess.CompletedProcess:
    r = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=timeout)
    if r.returncode != 0:
        tail = (r.stderr or r.stdout).strip().splitlines()[-6:]
        raise RuntimeError(f"{Path(cmd[0]).name} failed: " + " | ".join(tail))
    return r


@cache
def encoders() -> str:
    return subprocess.run(["ffmpeg", "-hide_banner", "-encoders"], capture_output=True, text=True, encoding="utf-8", errors="replace").stdout


def probe(path: Path) -> dict:
    r = run(["ffprobe", "-v", "error", "-print_format", "json", "-show_format", "-show_streams", str(path)])
    return json.loads(r.stdout)


def _fps(stream: dict) -> float | None:
    num, _, den = (stream.get("avg_frame_rate") or stream.get("r_frame_rate") or "0/0").partition("/")
    try:
        return round(float(num) / float(den), 3) if float(den) else None
    except ValueError:
        return None


def _rotation(stream: dict) -> int:
    for sd in stream.get("side_data_list", []) or []:
        if "rotation" in sd:
            return abs(int(float(sd["rotation"]))) % 180
    return abs(int(stream.get("tags", {}).get("rotate", 0))) % 180


def _bitrate_bps(value: str) -> int:
    value = value.strip().lower()
    mult = {"k": 1_000, "m": 1_000_000}.get(value[-1], 1)
    return int(float(value.rstrip("km")) * mult)


def ffmpeg_with_progress(cmd: list[str], duration: float | None, progress: Progress, stage: str) -> None:
    """Run ffmpeg, reporting how far through the source it is."""
    full = ["ffmpeg", "-hide_banner", "-nostats", "-y", "-progress", "pipe:1", *cmd]
    proc = subprocess.Popen(full, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding="utf-8", errors="replace")
    last = -1.0
    assert proc.stdout
    for line in proc.stdout:
        if line.startswith("out_time_us=") and duration:
            try:
                frac = min(1.0, int(line.split("=", 1)[1]) / 1e6 / duration)
            except ValueError:
                continue
            if frac - last >= 0.01:
                last = frac
                progress(stage, frac)
    err = proc.stderr.read() if proc.stderr else ""
    if proc.wait() != 0:
        raise RuntimeError("ffmpeg failed: " + " | ".join(err.strip().splitlines()[-6:]))


# ---------------------------------------------------------------- images


def _flatten(img: Image.Image) -> Image.Image:
    if img.mode in ("RGBA", "LA") or (img.mode == "P" and "transparency" in img.info):
        img = img.convert("RGBA")
        bg = Image.new("RGB", img.size, DARK)
        bg.paste(img, mask=img.getchannel("A"))
        return bg
    return img.convert("RGB")


def save_thumb(img: Image.Image, dest: Path, size: int = THUMB) -> OutFile:
    t = _flatten(img.copy())
    t.thumbnail((size, size), Image.LANCZOS)
    t.save(dest, "JPEG", quality=82, optimize=True)
    return OutFile("thumb", dest, dest.name, "image/jpeg", width=t.width, height=t.height)


def rasterize(src: Path, work: Path) -> Path:
    """Formats Pillow can't open (PSD, HEIC, EXR, AI, SVG) go through macOS's own converters."""
    ext = src.suffix.lower()
    if ext in (".psd", ".heic", ".heif", ".tif", ".tiff", ".bmp", ".exr"):
        out = work / (src.stem + "-flat.png")
        run(["sips", "-s", "format", "png", str(src), "--out", str(out)], timeout=300)
        return out
    if ext in (".ai", ".svg", ".pdf"):
        run(["qlmanage", "-t", "-s", str(IMAGE_MAX // 2), "-o", str(work), str(src)], timeout=120)
        out = work / (src.name + ".png")
        if not out.exists():
            raise RuntimeError(f"Quick Look couldn't render {src.name}")
        return out
    return src


def build_image(src: Path, work: Path, progress: Progress) -> Build:
    progress("image", None)
    raster = rasterize(src, work)
    with Image.open(raster) as im:
        im = ImageOps.exif_transpose(im)
        w, h = im.size
        files = []
        passthrough = (raster == src and src.suffix.lower() in (".png", ".jpg", ".jpeg", ".webp", ".gif")
                       and src.stat().st_size <= IMAGE_PASSTHROUGH_BYTES and max(w, h) <= IMAGE_MAX)
        if passthrough:
            files.append(OutFile("image", src, src.name, mime_of(src), width=w, height=h))
        else:
            big = im.copy()
            big.thumbnail((IMAGE_MAX, IMAGE_MAX), Image.LANCZOS)
            has_alpha = big.mode in ("RGBA", "LA") or "transparency" in big.info
            # a fixed name, so a source called thumb.* can't collide with the thumbnail
            if has_alpha:
                dest = work / "display.png"
                big.save(dest, "PNG", optimize=True)
            else:
                dest = work / "display.jpg"
                big.convert("RGB").save(dest, "JPEG", quality=90)
            files.append(OutFile("image", dest, src.stem + dest.suffix, mime_of(dest), width=big.width,
                                 height=big.height))
        files.append(save_thumb(im, work / "thumb.jpg"))
    meta = {"width": w, "height": h, "format": src.suffix.lower().lstrip("."), "bytes": src.stat().st_size}
    return Build("image", files, meta)


# ---------------------------------------------------------------- video


def frame_at(src: Path, t: float, dest: Path, width: int) -> OutFile:
    run(["ffmpeg", "-hide_banner", "-y", "-ss", f"{t:.3f}", "-i", str(src), "-frames:v", "1",
         "-vf", f"scale='min({width},iw)':-2", "-q:v", "3", str(dest)], timeout=120)
    with Image.open(dest) as im:
        return OutFile("poster", dest, dest.name, "image/jpeg", width=im.width, height=im.height)


def build_video(src: Path, work: Path, progress: Progress, *, height: int = 1080, bitrate: str = "4M",
                audio_bitrate: str = "160k", name: str | None = None) -> Build:
    info = probe(src)
    v = next((s for s in info["streams"] if s["codec_type"] == "video"), None)
    a = next((s for s in info["streams"] if s["codec_type"] == "audio"), None)
    if v is None:
        raise RuntimeError("no video stream")
    duration = float(info["format"].get("duration") or v.get("duration") or 0)
    w, h = int(v["width"]), int(v["height"])
    if _rotation(v) == 90:
        w, h = h, w
    fps = _fps(v)
    total_bps = int(info["format"].get("bit_rate") or 0)
    meta = {"duration": duration, "width": w, "height": h, "fps": fps, "codec": v.get("codec_name"),
            "bitrate": total_bps, "bytes": src.stat().st_size, "audio": bool(a),
            "container": src.suffix.lower().lstrip(".")}

    # poster from a tenth of the way in, capped, so it's past any black intro
    t = min(duration * 0.1, 30.0) if duration > 1 else 0
    poster = frame_at(src, t, work / "poster.jpg", POSTER)
    with Image.open(poster.path) as im:
        thumb = save_thumb(im, work / "thumb.jpg")

    out = work / f"{Path(name or src.name).stem}.mp4"
    target = _bitrate_bps(bitrate)
    short_side = min(w, h)
    light = (v.get("codec_name") in ("h264", "hevc") and v.get("pix_fmt") in ("yuv420p", "yuvj420p")
             and total_bps and total_bps <= target * 1.25 and short_side <= 2160
             and (a is None or a.get("codec_name") in ("aac", "mp3")))
    if light:
        # already phone-friendly: just move the index to the front so it streams
        tag = ["-tag:v", "hvc1"] if v.get("codec_name") == "hevc" else []
        ffmpeg_with_progress(["-i", str(src), "-map", "0:v:0", "-map", "0:a:0?", "-c", "copy", *tag,
                              "-movflags", "+faststart", str(out)], duration, progress, "remux")
        meta["proxy"] = "remux"
    else:
        if short_side > height:
            scale = f"scale=-2:{height}" if w >= h else f"scale={height}:-2"
        else:
            scale = "scale=trunc(iw/2)*2:trunc(ih/2)*2"
        vf = f"{scale},format=yuv420p"
        if fps and fps > 60:
            vf += ",fps=60"
        if "hevc_videotoolbox" in encoders():
            vcodec = ["-c:v", "hevc_videotoolbox", "-b:v", bitrate, "-tag:v", "hvc1", "-allow_sw", "1"]
        else:
            vcodec = ["-c:v", "libx264", "-preset", "veryfast", "-b:v", bitrate]
        acodec = ["-c:a", "aac_at" if "aac_at" in encoders() else "aac", "-b:a", audio_bitrate, "-ac", "2"]
        ffmpeg_with_progress(["-i", str(src), "-map", "0:v:0", "-map", "0:a:0?", "-vf", vf, *vcodec, *acodec,
                              "-movflags", "+faststart", str(out)], duration, progress, "proxy")
        meta["proxy"] = f"hevc {height}p {bitrate}"
    pinfo = probe(out)
    pv = next(s for s in pinfo["streams"] if s["codec_type"] == "video")
    proxy = OutFile("video", out, out.name, "video/mp4", width=int(pv["width"]), height=int(pv["height"]),
                    duration=float(pinfo["format"].get("duration") or duration))
    return Build("video", [proxy, poster, thumb], meta)


# ---------------------------------------------------------------- audio


def waveform(src: Path, dest: Path, width: int = 1600, height: int = 240) -> OutFile:
    run(["ffmpeg", "-hide_banner", "-y", "-i", str(src), "-filter_complex",
         f"aformat=channel_layouts=mono,showwavespic=s={width}x{height}:colors=#9f8bff:scale=sqrt",
         "-frames:v", "1", str(dest)], timeout=600)
    return OutFile("waveform", dest, dest.name, "image/png", width=width, height=height)


def build_audio(src: Path, work: Path, progress: Progress, *, name: str | None = None) -> Build:
    info = probe(src)
    a = next((s for s in info["streams"] if s["codec_type"] == "audio"), None)
    if a is None:
        raise RuntimeError("no audio stream")
    duration = float(info["format"].get("duration") or 0)
    meta = {"duration": duration, "codec": a.get("codec_name"), "sample_rate": int(a.get("sample_rate") or 0),
            "channels": a.get("channels"), "bytes": src.stat().st_size,
            "container": src.suffix.lower().lstrip(".")}
    progress("waveform", None)
    wave = waveform(src, work / "waveform.png")
    files = [wave, OutFile("thumb", wave.path, "waveform.png", "image/png", width=wave.width, height=wave.height)]
    if a.get("codec_name") in ("aac", "mp3") and src.stat().st_size < 60 * 1024 * 1024:
        files.insert(0, OutFile("audio", src, src.name, mime_of(src), duration=duration))
    else:
        out = work / f"{Path(name or src.name).stem}.m4a"
        codec = "aac_at" if "aac_at" in encoders() else "aac"
        ffmpeg_with_progress(["-i", str(src), "-map", "0:a:0", "-c:a", codec, "-b:a", "192k",
                              "-movflags", "+faststart", str(out)], duration, progress, "audio")
        files.insert(0, OutFile("audio", out, out.name, "audio/mp4", duration=duration))
    return Build("audio", files, meta)


# ---------------------------------------------------------------- documents


def build_document(src: Path, work: Path, progress: Progress) -> Build:
    progress("document", None)
    files = [OutFile("document", src, src.name, mime_of(src))]
    meta = {"bytes": src.stat().st_size, "format": src.suffix.lower().lstrip(".")}
    if src.suffix.lower() == ".pdf":
        try:
            raster = rasterize(src, work)
            with Image.open(raster) as im:
                files.append(save_thumb(im, work / "thumb.jpg"))
        except RuntimeError:
            pass
    return Build("document", files, meta)


def build_file(src: Path, progress: Progress, work: Path | None = None) -> Build:
    """Any file exactly as it is (share_file as_is): the original bytes, e.g. camera footage or an
    archive for another machine. Big ones go to the bucket in parallel parts and come back as a
    presigned link that takes parallel range requests. A video also gets what the phone plays (a
    proxy, poster and thumb, as build_video makes) when there's a work folder, beside the original:
    otherwise a ProRes render shared as it is shows as a file nobody can watch. A PDF is a document,
    the original with a page's thumb, so the apps preview it."""
    from .config import kind_of

    original = OutFile("file", src, src.name, mime_of(src))
    meta = {"bytes": src.stat().st_size, "format": src.suffix.lower().lstrip(".")}
    if work is not None and kind_of(src) == "video":
        try:
            video = build_video(src, work, progress)
            return Build("video", [*video.files, original], {**video.meta, "as_is": True})
        except Exception as e:  # noqa: BLE001 - no playable copy (no video stream, a codec ffmpeg can't read): the original alone
            log.warning("as_is %s: no playable copy (%s); sharing the original alone", src.name, e)
    if work is not None and src.suffix.lower() == ".pdf":
        # a PDF is posted as it is anyway (a document's file is the original, plus a page's thumb), so
        # as_is costs it nothing, and as "other" the apps couldn't show it (James, thread 649 [4352]: the W-9)
        doc = build_document(src, work, progress)
        return Build("document", doc.files, {**doc.meta, "as_is": True})
    progress("file", None)
    return Build("other", [original], meta)


def copy_into(src: Path, work: Path) -> Path:
    dest = work / src.name
    shutil.copy2(src, dest)
    return dest


def kind_of_ext(path: Path) -> str | None:
    from .config import kind_of

    return kind_of(path)
