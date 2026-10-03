"""Build a file's proxies, upload them and publish a new version."""

import shutil
import tempfile
import threading
import time
from collections.abc import Callable
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from . import media, pages, sequences
from .blender import build_model
from .client import Client
from .config import CACHE_DIR, AgentConfig, kind_of
from .media import Build
from .state import State

Report = Callable[[str, float | None], None]


def _quiet(stage: str, frac: float | None) -> None:
    pass


class Publisher:
    def __init__(self, cfg: AgentConfig, client: Client, state: State):
        self.cfg, self.client, self.state = cfg, client, state
        (CACHE_DIR / "work").mkdir(parents=True, exist_ok=True)

    # ------------------------------------------------------------ naming

    def project_for(self, rel: str) -> dict:
        parts = rel.split("/")
        slug = parts[0] if len(parts) > 1 else "misc"
        return {"slug": slug, "name": slug}

    def project_for_resolve(self, resolve_project: str) -> dict:
        """Resolve projects are usually named after the video's folder."""
        target = resolve_project.strip().lower().replace(" ", "-")
        for child in self.cfg.root.iterdir():
            if child.is_dir() and child.name.lower() == target:
                return {"slug": child.name, "name": child.name}
        return {"slug": "resolve", "name": "Resolve"}

    def workdir(self) -> Path:
        return Path(tempfile.mkdtemp(prefix="job-", dir=CACHE_DIR / "work"))

    def check_disk(self) -> None:
        free = shutil.disk_usage(CACHE_DIR).free / 1e9
        if free < self.cfg.min_free_gb:
            raise RuntimeError(f"only {free:.0f} GB free on the Mac (min_free_gb = {self.cfg.min_free_gb:g}); "
                               "skipping so the disk doesn't fill")

    # ------------------------------------------------------------ building

    def build(self, src: Path, rel: str, work: Path, report: Report) -> Build:
        kind = kind_of(src)
        if kind == "video":
            self.check_disk()
            p = self.cfg.video_profile(rel)
            return media.build_video(src, work, report, height=p.height, bitrate=p.bitrate,
                                     audio_bitrate=p.audio_bitrate)
        if kind == "image":
            return media.build_image(src, work, report)
        if kind == "audio":
            return media.build_audio(src, work, report)
        if kind == "page":
            return pages.build_page(src, self.cfg.root, work, report)
        if kind == "model":
            return build_model(src, work, report, blender=self.cfg.blender)
        if kind == "document":
            return media.build_document(src, work, report)
        raise RuntimeError(f"don't know how to publish {src.suffix} files")

    def upload_and_publish(self, build: Build, *, project: dict, asset_path: str, title: str,
                           kind: str | None = None, caption: str | None = None, by: str | None = None,
                           source: dict | None = None, report: Report = _quiet, post: dict | None = None) -> dict:
        unique = list({f.path: f for f in build.files}.values())
        total = sum(f.path.stat().st_size for f in unique) or 1
        sent: dict[Path, float] = {}
        lock = threading.Lock()

        def upload(f) -> str:
            size = f.path.stat().st_size

            def progress(frac: float) -> None:
                with lock:
                    sent[f.path] = frac * size
                    report("upload", sum(sent.values()) / total)
            return self.client.upload(f.path, f.mime, progress)

        # a video's proxy, poster, thumbnail and waveform go up side by side (the big one in parts)
        with ThreadPoolExecutor(max(1, min(4, len(unique)))) as pool:
            shas = dict(zip([f.path for f in unique], pool.map(upload, unique)))
        files = []
        for f in build.files:
            files.append({"role": f.role, "sha256": shas[f.path], "name": f.name, "path": f.rel,
                          "mime": f.mime, "size": f.path.stat().st_size, "width": f.width,
                          "height": f.height, "duration": f.duration})
        report("publish", None)
        return self.client.publish({
            "project": project, "asset": {"path": asset_path, "title": title, "kind": kind or build.kind},
            "caption": caption, "source": source, "meta": build.meta, "files": files, "by": by, "post": post,
        })

    # ------------------------------------------------------------ files under root

    def publish_file(self, rel: str, *, caption: str | None = None, by: str | None = None,
                     report: Report = _quiet, post: dict | None = None, as_is: bool = False) -> dict:
        """post: {"request_id": n} for a file someone shared on the board, so the server posts
        it where they asked, as them."""
        src = self.cfg.root / rel
        st = src.stat()
        self.state.mark(rel, st.st_size, st.st_mtime, "processing")
        work = self.workdir()
        try:
            build = media.build_file(src, report, work) if as_is else self.build(src, rel, work, report)
            out = self.upload_and_publish(
                build, project=self.project_for(rel), asset_path=rel, title=src.name, caption=caption, by=by,
                source={"path": rel, "size": st.st_size, "mtime": st.st_mtime, "host": self.cfg.name},
                report=report, post=post)
        except Exception as e:
            self.state.mark(rel, st.st_size, st.st_mtime, "failed", error=str(e)[:500], bump_attempts=True)
            raise
        finally:
            shutil.rmtree(work, ignore_errors=True)
        self.state.mark(rel, st.st_size, st.st_mtime, "published", asset_id=out["asset_id"],
                        version_id=out["version_id"])
        return out

    # ------------------------------------------------------------ image sequences

    def publish_sequence(self, key: str, *, caption: str | None = None, by: str | None = None,
                         report: Report = _quiet, post: dict | None = None) -> dict | None:
        """Publish a numbered frame sequence as one video. None if nothing changed
        since the last time (several frames settling at once all point here)."""
        frames = sequences.frames(self.cfg.root, key)
        if not frames:
            return None
        count, newest = len(frames), max(p.stat().st_mtime for p in frames)
        row = self.state.file(key)
        if row and row["status"] == "published" and (row["size"], row["mtime"]) == (count, newest):
            return None
        self.state.mark(key, count, newest, "processing")
        work = self.workdir()
        try:
            self.check_disk()
            p = self.cfg.video_profile(key)
            build = sequences.build_sequence(self.cfg.root, key, work, report, height=p.height)
            out = self.upload_and_publish(
                build, project=self.project_for(key), asset_path=key, title=key.rsplit("/", 1)[-1],
                caption=caption, by=by, source={"path": key, "frames": count, "mtime": newest, "host": self.cfg.name},
                report=report, post=post)
        except Exception as e:
            self.state.mark(key, count, newest, "failed", error=str(e)[:500], bump_attempts=True)
            raise
        finally:
            shutil.rmtree(work, ignore_errors=True)
        self.state.mark(key, count, newest, "published", asset_id=out["asset_id"], version_id=out["version_id"])
        # frames published one by one before the sequence formed: remove them from the review server
        for frame in frames:
            rel = frame.relative_to(self.cfg.root).as_posix()
            row = self.state.file(rel)
            if row and row["status"] == "published" and row["asset_id"]:
                try:
                    self.client.delete_asset(row["asset_id"])
                except Exception:  # noqa: BLE001 - leaving a stray frame is harmless
                    continue
            if row:
                self.state.mark(rel, row["size"], row["mtime"], "skipped", error=f"frame of {key}")
        return out

    # ------------------------------------------------------------ Resolve

    def publish_render(self, rendered: Path, snapshot: dict, work: Path, report: Report,
                       caption: str | None = None, post: dict | None = None) -> dict:
        build = media.build_video(rendered, work, report, height=720, bitrate="2500k",
                                  name=f"{snapshot['name']}.mp4")
        build.meta["timeline"] = snapshot
        build.meta["resolve_project"] = snapshot["project"]
        build.meta["rendered_at"] = time.time()
        return self.upload_and_publish(
            build, project=self.project_for_resolve(snapshot["project"]), kind="timeline",
            asset_path=f"resolve/{snapshot['project']}/{snapshot['name']}", title=snapshot["name"],
            caption=caption or f"Preview render of {snapshot['name']}", by="resolve", report=report, post=post)

    def publish_still(self, png: Path, info: dict, work: Path, report: Report, post: dict | None = None) -> dict:
        build = media.build_image(png, work, report)
        build.meta.update(info)
        return self.upload_and_publish(
            build, project=self.project_for_resolve(info["project"]),
            asset_path=f"resolve/{info['project']}/{info['timeline']}/frame", title=f"{info['timeline']} frame",
            caption=f"Frame at {info['timecode']}", by="resolve", report=report, post=post)
