#!/bin/sh
# MB-359: check that the Rust node (and crates/) builds for Windows, from Linux: `cargo check --target
# x86_64-pc-windows-gnu`, tests included. Needs the target (`rustup target add x86_64-pc-windows-gnu`) and a mingw-w64 C
# compiler for ring's and zstd's build scripts: on Debian/Ubuntu `apt install gcc-mingw-w64-x86-64`, on NixOS
# `nix shell nixpkgs#rustup nixpkgs#pkgsCross.mingwW64.stdenv.cc`. node-windows.yml runs it on every push to node/ or crates/.
# Arguments replace `check` (`check-windows.sh clippy -- -D warnings`).
set -e
cd "$(dirname "$0")/.."
export CC_x86_64_pc_windows_gnu="${CC_x86_64_pc_windows_gnu:-x86_64-w64-mingw32-gcc}"
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER="${CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER:-x86_64-w64-mingw32-gcc}"
[ $# -gt 0 ] || set -- check
cmd=$1
shift
# the node itself first (what a Windows install runs), then its tests and crates/'s
cargo "$cmd" --target x86_64-pc-windows-gnu --bins --locked "$@"
cargo "$cmd" --target x86_64-pc-windows-gnu --all-targets --keep-going --locked "$@"
cargo "$cmd" --manifest-path ../crates/pointman-vault/Cargo.toml --target x86_64-pc-windows-gnu --all-targets --keep-going \
    --locked "$@"
