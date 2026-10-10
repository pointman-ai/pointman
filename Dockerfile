# The review server, for Hetzner (or anywhere with Docker). See deploy/README.md. Built in GitHub Actions
# (.github/workflows/core-image.yml), never on the server: its own build ran it out of memory (9 Oct).

# `pointman` for Linux, which core serves to nodes (GET /v1/node/binary/{platform}; MB-191): static
# (musl), so it runs on any Linux, NixOS too. Rebuilt only when node/, crates/, themes/, keys/, settings/ or the
# extensions' SDK change.
FROM rust:1.98-alpine AS pointman
RUN apk add --no-cache musl-dev
WORKDIR /build
COPY crates ./crates
# the built-in themes and their schema, which the binary builds in (node/build.rs, node/src/themes.rs)
COPY themes ./themes
# the list of every app setting and the apps' keys, which the binary builds in and checks against
# (node/src/appconfig.rs): core keeps app.* as they come (thread 649 [7053])
COPY keys ./keys
COPY settings ./settings
# the Python extensions' SDK, which the binary builds in and writes out for them (node/src/extensions/sdk.rs)
COPY src/messageboard/extensions/sdk ./src/messageboard/extensions/sdk
COPY node ./node
RUN cd node && cargo build --release --locked \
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
# the built-in themes and their schema (themes.py checks a person's own against them)
COPY themes ./themes
RUN uv sync --frozen --no-dev --extra s3 --extra postgres --no-editable
COPY --from=pointman /out/ /app/node-dist/
ENV PATH="/app/.venv/bin:$PATH"
VOLUME /data
EXPOSE 8787
HEALTHCHECK --interval=30s --timeout=5s CMD python -c "import urllib.request; urllib.request.urlopen('http://127.0.0.1:8787/v1/health')"
CMD ["pointman", "core", "serve", "--host", "0.0.0.0", "--port", "8787"]
