"""The Resolve extension's process: `python -m pointman_resolve`, started and spoken to by the node."""

import time

try:
    from pointman_extension import Cancelled, Extension, Retry
except ImportError:                 # a node from before the rename (thread 2255 [3561])
    from mb_extension import Cancelled, Extension, Retry  # type: ignore[no-redef]

from .bridge import ResolveBridge, ResolveUnavailable, snapshot_digest

ext = Extension()
bridge = ResolveBridge()
# the open timeline's digest is a full read of its clips, so it's refreshed at most once a minute,
# and only when something wants it (auto renders)
last_digest: dict = {"at": 0.0, "key": None, "digest": None}


def poll_status() -> None:
    try:
        st = bridge.status()
    except Exception as e:  # noqa: BLE001 - a status is never worth crashing over
        st = {"connected": False, "reason": str(e)}
    tl = st.get("timeline")
    if tl and (ext.settings.get("auto_render_idle_minutes") or 0) > 0:
        key = f"{st.get('project')}/{tl['name']}"
        if key != last_digest["key"] or time.monotonic() - last_digest["at"] > 60:
            sig = bridge.signature()
            last_digest.update(at=time.monotonic(), key=key, digest=sig[2] if sig else None)
        tl["digest"] = last_digest["digest"]
    ext.event("resolve.status", st)


@ext.command("resolve.render")
def render(job):
    height = int(job.params.get("height") or ext.settings.get("preview_height") or 720)
    try:
        path, snap = bridge.render(job.work, timeline=job.params.get("timeline"), height=height,
                                   progress=lambda f: job.progress(f, "render"),
                                   cancelled=lambda: job.cancelled)
    except ResolveUnavailable as e:
        raise Retry(str(e)) from None
    except RuntimeError:
        if job.cancelled:
            raise Cancelled("cancelled") from None
        raise
    job.output(path, kind="video", meta={"timeline": snap})
    poll_status()
    return {"project": snap["project"], "timeline": snap["name"], "digest": snapshot_digest(snap)}


@ext.command("resolve.still")
def still(job):
    try:
        path, info = bridge.still(job.work)
    except ResolveUnavailable as e:
        raise Retry(str(e)) from None
    job.output(path, kind="image", meta=info)
    return info


@ext.command("resolve.marker")
def marker(job):
    """The note mirrored as a marker; null when its project isn't the one open (try later)."""
    if not ext.settings.get("markers", True):
        return {"marker": "off"}
    p = job.params
    try:
        return bridge.apply_note(p["note"], p["project"], p["timeline"])
    except ResolveUnavailable as e:
        raise Retry(str(e)) from None


ext.every(10, poll_status, lane="resolve")

if __name__ == "__main__":
    ext.run()
