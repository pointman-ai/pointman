"""`python -m pointman_voice_engine`: the engine on stdin and stdout, as the node runs it (server.py).

stdout is the wire's alone. Its file is kept for the wire and fd 1 pointed at stderr, so whatever a library prints
(Kokoro's pipeline does) goes to the log, never into the node's JSON.
"""

import os
import sys

from .libpaths import ensure

ensure()  # before anything loads a native library


def main() -> None:
    wire = os.fdopen(os.dup(1), "w", buffering=1, encoding="utf-8")
    os.dup2(2, 1)
    sys.stdout = sys.stderr

    from .server import Server

    server = Server(stdout=wire)
    server.warm()
    server.run()


if __name__ == "__main__":
    main()
