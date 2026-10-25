"""`python -m pointman_voice_engine`: the engine on stdin and stdout, as the node runs it (server.py)."""

from .libpaths import ensure

ensure()  # before anything loads a native library

from .server import Server  # noqa: E402

if __name__ == "__main__":
    Server().run()
