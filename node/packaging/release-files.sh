#!/bin/sh
# A release's install.sh, Homebrew formula and SHA256SUMS (MB-1117), from the node's builds in <dist>
# (pointman-<version>-<platform>.tar.gz) and the bundles beside them: each build's sha256 written into install.sh and
# pointman.rb, so what they fetch is what was built.
#   node/packaging/release-files.sh <dist> <version>
set -eu
dist=$1 version=$2
here=$(cd "$(dirname "$0")" && pwd)
sum() { shasum -a 256 "$dist/pointman-$version-$1.tar.gz" | cut -d' ' -f1; }
fill="s/@VERSION@/$version/g; s/@SHA256_MACOS_ARM64@/$(sum macos-arm64)/; s/@SHA256_LINUX_X86_64@/$(sum linux-x86_64)/"
sed "$fill" "$here/install.sh" > "$dist/install.sh"
sed "$fill" "$here/homebrew/pointman.rb" > "$dist/pointman.rb"
(cd "$dist" && rm -f SHA256SUMS && shasum -a 256 -- *.tar.gz install.sh pointman.rb > SHA256SUMS && cat SHA256SUMS)
