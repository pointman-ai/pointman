# The review server, for Hetzner (or anywhere with Docker). See deploy/README.md. Built in GitHub Actions
# (.github/workflows/core-image.yml), never on the server: its own build ran it out of memory (9 Oct).

# `pointman` for Linux, which core serves to nodes (GET /v1/node/binary/{platform}; MB-191): static
# (musl), so it runs on any Linux, NixOS too. Rebuilt only when node/, crates/, themes/, keys/, settings/, the
# extensions' SDK or the API's descriptors change; its dependencies only when node's Cargo.toml or Cargo.lock do.
FROM rust:1.98-alpine AS chef
RUN apk add --no-cache musl-dev && cargo install --locked cargo-chef@0.1.78
WORKDIR /build

# node's dependencies as a recipe (cargo-chef): the same while its manifests and lock are
FROM chef AS planner
COPY crates ./crates
COPY node ./node
RUN cd node && cargo chef prepare --recipe-path /build/recipe.json

FROM chef AS pointman
# its codegen over the runner's 4 cores, not node/Cargo.toml's one unit: the pointman crate alone took 15 of the image's
# 17 min (boardsmith, thread 2800 [21390]); a few % slower for a daemon, which nobody notices. Set before the cook, as
# the dependencies' fingerprints hold the profile. The Mac's node and every other build keep the profile as it is
ENV CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
# every dependency built in a layer of its own, so a release that changes keys, settings, themes or node's code
# finds it in the cache and builds only the pointman crate (MB-640: 33 min on Actions' 4 cores, rebuilding all 570)
COPY crates ./crates
COPY --from=planner /build/recipe.json /build/recipe.json
RUN mkdir -p node && cd node && cargo chef cook --release --locked --recipe-path /build/recipe.json
# the built-in themes and their schema, which the binary builds in (node/build.rs, node/src/themes.rs)
COPY themes ./themes
# the list of every app setting and the apps' keys, which the binary builds in and checks against
# (node/src/appconfig.rs): core keeps app.* as they come (thread 649 [7053])
COPY keys ./keys
COPY settings ./settings
# the Python extensions' SDK, which the binary builds in and writes out for them (node/src/extensions/sdk.rs)
COPY src/messageboard/extensions/sdk ./src/messageboard/extensions/sdk
# the API's descriptors, which the binary's types and its commands from the .proto files come from (node/build.rs,
# TYPES-4)
COPY src/pointman/descriptors.pb ./src/pointman/descriptors.pb
COPY node ./node
RUN cd node && cargo build --release --locked \
    && mkdir -p /out && cp target/release/pointman "/out/pointman-$(uname -m)-linux"

FROM python:3.12-slim
# uv before 0.13.4 trusts emSign ECC Root CA - G3 in its own bundled roots (GHSA-hq85-5cpj-mr62)
COPY --from=ghcr.io/astral-sh/uv:0.13.5 /uv /usr/local/bin/uv
ENV PYTHONUNBUFFERED=1 UV_COMPILE_BYTECODE=1 UV_LINK_MODE=copy MB_DATA=/data
WORKDIR /app
COPY pyproject.toml uv.lock ./
RUN uv sync --frozen --no-dev --extra s3 --extra postgres --no-install-project
COPY src ./src
# core's own services (registry.py: GitHub's extension.toml) and the mirrors' tracker maps, from extensions/
COPY extensions ./extensions
# the built-in themes and their schema (themes.py checks a person's own against them)
COPY themes ./themes
RUN uv sync --frozen --no-dev --extra s3 --extra postgres --no-editable
COPY --from=pointman /out/ /app/node-dist/
ENV PATH="/app/.venv/bin:$PATH"
# the system store distrusts what certifi 2026.10.19 (Mozilla's list) no longer has, until Debian's ca-certificates
# drops them too (MB-588): emSign ECC Root CA - G3, whose intermediate's key was compromised, and Comodo's AAA root,
# which one of the bad chains is cross-signed to (irohnix, thread 17856 [17895]). Python's ssl defaults and curl read
# this store; httpx reads certifi. The build fails if either is still there
RUN sed -i -e 's|^mozilla/emSign_ECC_Root_CA_-_G3.crt$|!&|' -e 's|^mozilla/Comodo_AAA_Services_root.crt$|!&|' \
        /etc/ca-certificates.conf \
    && update-ca-certificates --fresh >/dev/null \
    && ! ls /etc/ssl/certs | grep -q -e emSign_ECC_Root_CA_-_G3 -e Comodo_AAA_Services_root
# not root (Pod Security `restricted` in the cluster, deploy/cluster): uid and gid 10001 own /data, so a new volume or
# emptyDir starts writable. The board and the cloud service on the server keep their root-owned volumes, so compose
# runs them as `user: "0:0"`; the cells (deploy/cells) have no volume and run as 10001.
RUN groupadd -g 10001 core && useradd -u 10001 -g 10001 -M -d /tmp -s /usr/sbin/nologin core \
    && mkdir -p /data && chown 10001:10001 /data
USER 10001:10001
VOLUME /data
EXPOSE 8787
HEALTHCHECK --interval=30s --timeout=5s CMD python -c "import urllib.request; urllib.request.urlopen('http://127.0.0.1:8787/v1/health')"
CMD ["pointman", "core", "serve", "--host", "0.0.0.0", "--port", "8787"]
