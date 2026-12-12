#!/bin/sh
# Pointman in one line (MB-1117): this machine's node, and a board of its own beside it, on macOS (Apple silicon) or
# Linux x86_64. No Rust, no clone:
#   curl -fsSL <the release>/install.sh | sh
# The release workflow (.github/workflows/local-release.yml) fills in the version and each binary's sha256 below, so
# this script is the only thing taken on trust; the node it installs pins its board's bundle in turn.
# What it writes: ~/.local/bin/pointman-node (the node) and ~/.local/bin/pointman (a link to it), and the folder the
# node may publish from (~/pointman). Then `pointman up` writes the board's data, its bundle and its uv under
# ~/.local/share/message-board, core.toml and agent.toml under ~/.config/pointman, and two login services: launchd's
# ai.pointman.core and the node's in ~/Library/LaunchAgents, or systemd user units on Linux. `pointman down` stops the
# board; its data stays.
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
POINTMAN_RELEASES=$releases "$bin/pointman" up --root "$root" </dev/null
case ":$PATH:" in *":$bin:"*) ;; *) echo "add $bin to your PATH to run \`pointman\`" ;; esac
