# The review server, for Hetzner (or anywhere with Docker). See deploy/README.md.

# `pointman` for Linux, which core serves to nodes (GET /v1/node/binary/{platform}; MB-191): static
# (musl), so it runs on any Linux, NixOS too. Rebuilt only when node/ or crates/ change.
FROM rust:1.89-alpine AS pointman
RUN apk add --no-cache musl-dev
WORKDIR /build
COPY crates ./crates
COPY node ./node
# on one CPU at the lowest priority: the server has two, and core keeps serving from the other while
# this builds (a full build on both starved it, and push.sh's SSH timed out waiting on 6 Oct). Without
# the release profile's LTO and single codegen unit, too: their final link outgrew the server's 3.8 GB
# beside core and Postgres, and it swapped until it rebooted (9 Oct, 07:44–08:02 UTC)
RUN cd node && CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 \
    nice -n 19 cargo build --release --locked -j 1 \
    && mkdir -p /out && cp target/release/pointman "/out/pointman-$(uname -m)-linux"

FROM python:3.12-slim
COPY --from=ghcr.io/astral-sh/uv:0.7 /uv /usr/local/bin/uv
ENV PYTHONUNBUFFERED=1 UV_COMPILE_BYTECODE=1 UV_LINK_MODE=copy MB_DATA=/data
WORKDIR /app
COPY pyproject.toml uv.lock ./
RUN uv sync --frozen --no-dev --extra s3 --extra postgres --no-install-project
COPY src ./src
# the extensions core knows (registry.py): their manifests, from extensions/*/extension.toml
COPY extensions ./extensions
RUN uv sync --frozen --no-dev --extra s3 --extra postgres --no-editable
# the node package core serves (GET /v1/node/package): nodes update from it rather than from git
RUN uv build --wheel --out-dir /app/dist
COPY --from=pointman /out/ /app/node-dist/
ENV PATH="/app/.venv/bin:$PATH"
VOLUME /data
EXPOSE 8787
HEALTHCHECK --interval=30s --timeout=5s CMD python -c "import urllib.request; urllib.request.urlopen('http://127.0.0.1:8787/v1/health')"
CMD ["pointman", "core", "serve", "--host", "0.0.0.0", "--port", "8787"]
