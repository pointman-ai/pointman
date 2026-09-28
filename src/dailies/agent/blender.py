"""3D files: headless Blender renders a preview and exports a USDZ."""

import json
import subprocess
from pathlib import Path

from PIL import Image

from .media import Build, OutFile, Progress, mime_of, save_thumb

JOB = Path(__file__).with_name("blender_job.py")


def build_model(src: Path, work: Path, progress: Progress, *, blender: str, timeout: float = 900) -> Build:
    if not Path(blender).exists():
        raise RuntimeError(f"Blender not found at {blender}")
    progress("blender", None)
    out = work / "blender"
    ext = src.suffix.lower()
    if ext == ".blend":
        cmd = [blender, "-b", "--factory-startup", str(src), "--python", str(JOB), "--", "--out", str(out)]
    else:
        cmd = [blender, "-b", "--factory-startup", "--python", str(JOB), "--", "--out", str(out),
               "--import", str(src)]
        if ext == ".usdz":
            cmd.append("--no-usdz")   # the original is already what the phone wants
    r = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=timeout)
    info_path = out / "info.json"
    if r.returncode != 0 or not info_path.exists():
        tail = (r.stderr or r.stdout).strip().splitlines()[-8:]
        raise RuntimeError("Blender failed: " + " | ".join(tail))
    info = json.loads(info_path.read_text(encoding="utf-8"))
    files = []
    preview = out / "preview.png"
    if preview.exists():
        with Image.open(preview) as im:
            jpg = work / "preview.jpg"
            im.convert("RGB").save(jpg, "JPEG", quality=90)
            files.append(OutFile("preview", jpg, "preview.jpg", "image/jpeg", width=im.width, height=im.height))
            files.append(save_thumb(im, work / "thumb.jpg"))
    usdz = out / "model.usdz"
    if ext == ".usdz":
        files.insert(0, OutFile("usdz", src, src.name, mime_of(src)))
    elif usdz.exists():
        files.insert(0, OutFile("usdz", usdz, f"{src.stem}.usdz", mime_of(usdz)))
    if not files:
        raise RuntimeError("Blender produced nothing to publish")
    info["bytes"] = src.stat().st_size
    info["format"] = ext.lstrip(".")
    return Build("model", files, info)
