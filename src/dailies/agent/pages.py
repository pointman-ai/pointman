"""HTML review pages (the A/B audio pages, edit reviews, ...) load their media by
relative path. Publishing one means bundling the page with every local file it
mentions, and rewriting paths that point outside its folder so they still
resolve under the page's signed URL on the server."""

import re
import subprocess
from pathlib import Path

from . import media
from .media import Build, OutFile, Progress

REF = re.compile(
    r"""["'`(=]\s*([^"'`()<>\s]+?\.(?:wav|mp3|m4a|aac|flac|ogg|opus|mp4|mov|m4v|webm|png|jpe?g|gif|webp|svg|"""
    r"""json|css|js|txt|vtt|csv|pdf))(?:[?#][^"'`()<>\s]*)?\s*["'`)]""",
    re.IGNORECASE,
)
HEAVY_AUDIO = 20 * 1024 * 1024
HEAVY_VIDEO = 50 * 1024 * 1024


def references(html: str) -> list[str]:
    refs = []
    for m in REF.finditer(html):
        ref = m.group(1)
        if ref.startswith(("http:", "https:", "data:", "//", "blob:", "mailto:")):
            continue
        if ref not in refs:
            refs.append(ref)
    return refs


def owned_files(page: Path) -> set[Path]:
    """The local files a page uses (so they aren't also published on their own)."""
    try:
        html = page.read_text(errors="replace")
    except OSError:
        return set()
    out = set()
    for ref in references(html):
        target = (page.parent / ref.split("?")[0]).resolve()
        if target.is_file():
            out.add(target)
    return out


def build_page(src: Path, root: Path, work: Path, progress: Progress) -> Build:
    progress("page", None)
    html = src.read_text(errors="replace")
    root = root.resolve()
    files: list[OutFile] = []
    rewrites: dict[str, str] = {}
    total = 0
    for ref in references(html):
        target = (src.parent / ref.split("?")[0]).resolve()
        if not target.is_file() or not target.is_relative_to(root):
            continue
        if target.is_relative_to(src.parent.resolve()):
            bundle = target.relative_to(src.parent.resolve()).as_posix()
        else:
            bundle = "_up/" + target.relative_to(root).as_posix()
        size = target.stat().st_size
        kind = media.kind_of_ext(target)
        path = target
        if kind == "audio" and size > HEAVY_AUDIO and target.suffix.lower() in (".wav", ".aif", ".aiff", ".flac"):
            path = work / (target.stem + ".m4a")
            subprocess.run(["ffmpeg", "-hide_banner", "-y", "-i", str(target), "-c:a", "aac_at", "-b:a", "192k",
                            str(path)], capture_output=True, check=True)
            bundle = bundle.rsplit(".", 1)[0] + ".m4a"
        elif kind == "video" and size > HEAVY_VIDEO:
            proxy = media.build_video(target, _subdir(work, target.stem), progress, height=720, bitrate="2500k")
            path = proxy.files[0].path
            bundle = bundle.rsplit(".", 1)[0] + ".mp4"
        if bundle != ref.split("?")[0]:
            rewrites[ref] = bundle
        files.append(OutFile("page_file", path, path.name, media.mime_of(path), rel=bundle))
        total += path.stat().st_size
    for old in sorted(rewrites, key=len, reverse=True):
        html = html.replace(old, rewrites[old])
    page = work / src.name
    page.write_text(html)
    files.insert(0, OutFile("page", page, src.name, "text/html", rel=src.name))
    thumb = _snapshot(page, work)
    if thumb:
        files.append(thumb)
    title = re.search(r"<title>(.*?)</title>", html, re.IGNORECASE | re.DOTALL)
    meta = {"title": title.group(1).strip() if title else None, "files": len(files) - 1, "bytes": total}
    return Build("page", files, meta)


def _subdir(work: Path, name: str) -> Path:
    d = work / f"_{name}"
    d.mkdir(exist_ok=True)
    return d


def _snapshot(page: Path, work: Path) -> OutFile | None:
    """Quick Look renders HTML with WebKit; good enough for a thumbnail."""
    try:
        subprocess.run(["qlmanage", "-t", "-s", "1200", "-o", str(work), str(page)], capture_output=True,
                       timeout=60)
    except subprocess.TimeoutExpired:
        return None
    png = work / (page.name + ".png")
    if not png.exists():
        return None
    from PIL import Image

    with Image.open(png) as im:
        # Quick Look renders a square; the top of a page is what identifies it
        top = im.crop((0, 0, im.width, min(im.height, int(im.width * 0.625))))
        return media.save_thumb(top, work / "thumb.jpg")
