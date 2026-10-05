# The review server, for Hetzner (or anywhere with Docker). See deploy/README.md.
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
ENV PATH="/app/.venv/bin:$PATH"
VOLUME /data
EXPOSE 8787
HEALTHCHECK --interval=30s --timeout=5s CMD python -c "import urllib.request; urllib.request.urlopen('http://127.0.0.1:8787/api/health')"
CMD ["mb", "serve", "--host", "0.0.0.0", "--port", "8787"]
