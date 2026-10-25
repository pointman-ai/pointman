"""One thread for the models on a Mac. MLX keeps its streams per thread: an array made on one thread can't be
evaluated on another ("There is no Stream(cpu, 1) in current thread"), and parakeet-mlx and mlx-audio keep arrays
from their first use. So on a Mac every model call (loading, speech to text, the voices) runs on this one thread,
in turn; elsewhere it runs on the caller's thread.
"""

from __future__ import annotations

import queue
import threading
from concurrent.futures import Future

from .models import ON_MAC

_work: queue.Queue = queue.Queue()
_thread: threading.Thread | None = None
_start = threading.Lock()


def _loop() -> None:
    while True:
        f, fn, args, kw = _work.get()
        if not f.set_running_or_notify_cancel():
            continue
        try:
            f.set_result(fn(*args, **kw))
        except BaseException as e:  # noqa: BLE001 - the caller gets it
            f.set_exception(e)


def run(fn, *args, **kw):
    """fn(*args, **kw) on the models' thread, waiting for it."""
    global _thread
    if not ON_MAC or threading.current_thread() is _thread:
        return fn(*args, **kw)
    with _start:
        if _thread is None:
            _thread = threading.Thread(target=_loop, name="models", daemon=True)
            _thread.start()
    f: Future = Future()
    _work.put((f, fn, args, kw))
    return f.result()
