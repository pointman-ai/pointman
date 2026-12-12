# The review server, for Hetzner (or anywhere with Docker). See docs/dev/operations.md. Built in GitHub Actions
# (.github/workflows/core-image.yml), never on the server: its own build ran it out of memory (9 Oct).

# `pointman` for Linux, which core serves to nodes (GET /v1/node/binary/{platform}; MB-191): static
# (musl), so it runs on any Linux, NixOS too. Rebuilt only when node/, crates/, themes/, keys/, settings/, the
# extensions' SDK or the API's descriptors change; its dependencies only when node's Cargo.toml, Cargo.lock
# or those descriptors do.
# Compiled on the builder's own platform for the image's, with zig as its musl C compiler and linker, by Debian's
# rustc: on an Apple silicon Mac, Alpine's rustc (musl's allocator) under Rosetta spent 3 h 28 min on the pointman
# crate alone, mostly in the VM's kernel; the whole image takes 8-10 min on Actions' 4 cores (FLOW-93).
FROM --platform=$BUILDPLATFORM rust:1.98 AS chef
ARG TARGETARCH
# zig's own build, checked against ziglang.org's sums for aarch64 and x86_64
RUN cargo install --locked cargo-chef@0.1.78 cargo-zigbuild@0.24.1 \
    && wget -qO /tmp/zig.tar.xz "https://ziglang.org/download/0.17.1/zig-$(uname -m)-linux-0.17.1.tar.xz" \
    && sha256sum /tmp/zig.tar.xz | grep -qE '^(a1546d5646eb184437918d6635ca6b762a0e889eac09cef720ee7a1ed3fe7795|3581863e3cbcfd0fce0efc682ce7e9e93da96668a977791d356a26d2a7e9b17a) ' \
    && tar -xf /tmp/zig.tar.xz -C /opt && rm /tmp/zig.tar.xz && ln -s /opt/zig-*/zig /usr/local/bin/zig \
    && case "$TARGETARCH" in amd64) arch=x86_64 ;; arm64) arch=aarch64 ;; *) exit 1 ;; esac \
    && echo "$arch-unknown-linux-musl" > /target && rustup target add "$(cat /target)"
WORKDIR /build

# node's dependencies as a recipe (cargo-chef): the same while its manifests and lock are
FROM chef AS planner
COPY crates ./crates
COPY node ./node
RUN cd node && cargo chef prepare --recipe-path /build/recipe.json \
    && cd ../crates/pointman-core && cargo chef prepare --recipe-path /build/core-recipe.json

FROM chef AS pointman
# its codegen over the runner's 4 cores, not node/Cargo.toml's one unit: the pointman crate alone took 15 of the image's
# 17 min (boardsmith, thread 2800 [21390]); a few % slower for a daemon, which nobody notices. Set before the cook, as
# the dependencies' fingerprints hold the profile. The Mac's node and every other build keep the profile as it is
ENV CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
# static-pie, as gcc linked it (zig ignores rustc's `-static-pie` and takes `-pie`), and at most 8 jobs, so a Mac that
# builds it keeps half its cores for whoever is working at it (FLOW-93)
ENV RUSTFLAGS="-C link-arg=-pie" CARGO_BUILD_JOBS=8
# every dependency built in a layer of its own, so a release that changes keys, settings, themes or node's code
# finds it in the cache and builds only the pointman crate (MB-640: 33 min on Actions' 4 cores, rebuilding all 570)
COPY crates ./crates
# the API's descriptors, which the types and the commands from the .proto files come from (TYPES-4). Before the cook:
# it builds crates/pointman-types, whose build.rs reads them, so a change to them builds the dependencies again
COPY src/pointman/descriptors.pb ./src/pointman/descriptors.pb
COPY --from=planner /build/recipe.json /build/core-recipe.json /build/
RUN mkdir -p node && cd node && cargo chef cook --release --locked --zigbuild --target "$(cat /target)" \
    --recipe-path /build/recipe.json \
    && cd ../crates/pointman-core && cargo chef cook --release --locked --zigbuild --target "$(cat /target)" \
    --recipe-path /build/core-recipe.json
# the built-in themes and their schema, which the binary builds in (node/build.rs, node/src/themes.rs)
COPY themes ./themes
# the list of every app setting and the apps' keys, which the binary builds in and checks against
# (node/src/appconfig.rs): core keeps app.* as they come (thread 649 [7053])
COPY keys ./keys
COPY settings ./settings
# the Python extensions' SDK, which the binary builds in and writes out for them (node/src/extensions/sdk.rs)
COPY src/messageboard/extensions/sdk ./src/messageboard/extensions/sdk
COPY node ./node
RUN cd node && cargo zigbuild --release --locked --target "$(cat /target)" \
    && mkdir -p /out && cp "target/$(cat /target)/release/pointman" "/out/pointman-$(cut -d- -f1 /target)-linux"
# the Rust core (crates/pointman-core, docs/dev/rust-core.md), which compose runs beside Python's as board-rs: it builds
# in the kinds core takes beside extensions' commands (server/request_kinds.json) and the board's schema (schema.sql)
COPY src/messageboard/server/request_kinds.json src/messageboard/server/schema.sql ./src/messageboard/server/
# its own sources again: the cook above wrote cargo-chef's skeleton (`fn main() {}`) over them, as it does for the crate
# it cooks, and touched so cargo builds them rather than taking the skeleton's build as fresh (MB-1024)
COPY crates/pointman-core/src ./crates/pointman-core/src
RUN cd crates/pointman-core && find src -name '*.rs' -exec touch {} + \
    && cargo zigbuild --release --locked --target "$(cat /target)" --bin pointman-core-rs \
    && bin="target/$(cat /target)/release/pointman-core-rs" \
    && { grep -q 'usage: pointman-core-rs' "$bin" || { echo "pointman-core-rs is cargo-chef's skeleton, not the Rust core" >&2; exit 1; }; } \
    && mkdir -p /core && cp "$bin" /core/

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
# every app.* setting, which a manifest's [settings_page] names (manifest.py)
COPY settings ./settings
# the calls and stream frames the Rust core answers (rust-calls, rust-stream): a hosted deploy copies them out of the
# image for its edge and cores, so they ship with the core they describe
COPY crates/pointman-core/rust-calls crates/pointman-core/rust-stream ./rust-routes/
RUN uv sync --frozen --no-dev --extra s3 --extra postgres --no-editable
COPY --from=pointman /out/ /app/node-dist/
COPY --from=pointman /core/pointman-core-rs /usr/local/bin/pointman-core-rs
ENV PATH="/app/.venv/bin:$PATH"
# the system store distrusts what certifi 2026.10.19 (Mozilla's list) no longer has, until Debian's ca-certificates
# drops them too (MB-588): emSign ECC Root CA - G3, whose intermediate's key was compromised, and Comodo's AAA root,
# which one of the bad chains is cross-signed to (irohnix, thread 17856 [17895]). Python's ssl defaults and curl read
# this store; httpx reads certifi. The build fails if either is still there
RUN sed -i -e 's|^mozilla/emSign_ECC_Root_CA_-_G3.crt$|!&|' -e 's|^mozilla/Comodo_AAA_Services_root.crt$|!&|' \
        /etc/ca-certificates.conf \
    && update-ca-certificates --fresh >/dev/null \
    && ! ls /etc/ssl/certs | grep -q -e emSign_ECC_Root_CA_-_G3 -e Comodo_AAA_Services_root
# not root (Pod Security `restricted` in the hosted cluster): uid and gid 10001 own /data, so a new volume or
# emptyDir starts writable. The board and the cloud service on the server keep their root-owned volumes, so compose
# runs them as `user: "0:0"`; the hosted workspaces' cores have no volume and run as 10001.
RUN groupadd -g 10001 core && useradd -u 10001 -g 10001 -M -d /tmp -s /usr/sbin/nologin core \
    && mkdir -p /data && chown 10001:10001 /data
USER 10001:10001
VOLUME /data
EXPOSE 8787
HEALTHCHECK --interval=30s --timeout=5s CMD python -c "import urllib.request; urllib.request.urlopen('http://127.0.0.1:8787/v1/health')"
CMD ["pointman", "core", "serve", "--host", "0.0.0.0", "--port", "8787"]
