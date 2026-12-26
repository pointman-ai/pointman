#!/bin/sh
# Pointman in one line (MB-1117): this machine's node, and a board of its own beside it, on macOS (Apple silicon) or
# Linux x86_64. No Rust, no clone:
#   curl -fsSL <the release>/install.sh | sh
# On a machine that joins a board you have on another one, the node alone: no `up`, so no board here (MB-1212):
#   curl -fsSL <the release>/install.sh | POINTMAN_NODE_ONLY=1 sh
# The release workflow (.github/workflows/local-release.yml) fills in the version and each binary's sha256 below, so
# this script is the only thing taken on trust; the node it installs pins its board's bundle in turn.
# What it writes: ~/.local/bin/pointman-node (the node) and ~/.local/bin/pointman (a link to it), and the folder the
# node may publish from (~/pointman). Then `pointman up` writes the board's data, its bundle and its uv under
# ~/.local/share/message-board, core.toml and agent.toml under ~/.config/pointman, and two login services: launchd's
# ai.pointman.core and the node's in ~/Library/LaunchAgents, or systemd user units on Linux. `pointman down` stops the
# board; its data stays.
#   POINTMAN_NODE_ONLY 1: the node and that folder, no `up`; `pointman join '<link>'` then puts it on your board
#   POINTMAN_ROOT     the folder the node may publish from [~/pointman]
#   POINTMAN_RELEASES where the release's files are [its GitHub release]: https only, or http:// on this machine
set -eu
version=@VERSION@
releases=${POINTMAN_RELEASES:-https://github.com/pointman-ai/pointman-releases/releases/download/pointman-$version}
case "$(uname -s) $(uname -m)" in
    "Darwin arm64") platform=macos-arm64 want=@SHA256_MACOS_ARM64@ ;;
    "Linux x86_64") platform=linux-x86_64 want=@SHA256_LINUX_X86_64@ ;;
    *) echo "pointman: there's no build for $(uname -s) $(uname -m) yet: macOS on Apple silicon, or Linux x86_64" >&2
        exit 1 ;;
esac
bin=$HOME/.local/bin
if [ -e "$HOME/.config/pointman/agent.toml" ]; then
    echo "pointman: this machine has a node already ($HOME/.config/pointman/agent.toml): \`pointman upgrade\` updates it" >&2
    exit 1
fi
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
name=pointman-$version-$platform.tar.gz
echo "fetching $releases/$name"
curl -fsSL "$releases/$name" -o "$tmp/$name"
if command -v sha256sum >/dev/null; then got=$(sha256sum "$tmp/$name"); else got=$(shasum -a 256 "$tmp/$name"); fi
if [ "${got%% *}" != "$want" ]; then
    echo "pointman: $name's sha256 is ${got%% *}, not $want: not installed" >&2
    exit 1
fi
tar -xzf "$tmp/$name" -C "$tmp"
mkdir -p "$bin"
mv "$tmp/pointman" "$bin/pointman-node"
chmod 755 "$bin/pointman-node"
ln -sf pointman-node "$bin/pointman"
echo "installed $bin/pointman-node ($version)"
root=${POINTMAN_ROOT:-$HOME/pointman}
mkdir -p "$root"
[ -n "${POINTMAN_NODE_ONLY:-}" ] || POINTMAN_RELEASES=$releases "$bin/pointman" up --root "$root" </dev/null
# bash's login reads ~/.profile unless one of the other two is there, and Ubuntu's puts ~/.local/bin on the PATH once
# that folder exists
later=
case "${SHELL:-}" in
    */bash)
        [ -e "$HOME/.bash_profile" ] || [ -e "$HOME/.bash_login" ] \
            || ! grep -qs '^[^#]*PATH=.*\.local/bin' "$HOME/.profile" || later=1 ;;
esac
case ":$PATH:" in
    *":$bin:"*) ;;
    *)
        if [ -n "$later" ]; then
            echo "\`pointman\` is on your PATH from your next login. To use it in this terminal now:"
        else
            echo "add $bin to your PATH to run \`pointman\`. For this terminal:"
        fi
        echo "  export PATH=\"$bin:\$PATH\"" ;;
esac
if [ -n "${POINTMAN_NODE_ONLY:-}" ]; then
    echo "no board made here. \`sudo ~/.local/bin/pointman pair --machine\` on your board's machine prints a link; then, here:"
    echo "  $bin/pointman join '<link>'"
else
    echo "try it: post in #general, whose id is ch_1"
    echo "  $bin/pointman post ch_1 \"Hello\""
fi
