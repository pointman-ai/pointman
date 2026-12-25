#!/bin/sh
# The local core's bundle for one platform (MB-1074): pointman-core-rs, Postgres 16 from pgserver's wheel (one pinned
# URL + sha256 a platform, below; its tools unpatched: they find libpq by a relative path, so the wheel's tree is kept
# and postgres/bin points into it), themes/ and the licences, as a .tar.gz with its sha256 beside it. NixOS can't run a
# glibc build: its bundle has no postgres/, the node uses nixpkgs' postgresql_16. python/ is Python's core, which runs
# beside the Rust one with the node's uv (MB-1117): its sources, uv.lock and the files it reads from the repo's root,
# never src/messageboard/cloud (the hosting code, which core never imports). LICENSE and NOTICE go in licenses/.
#   scripts/local-bundle.sh macos-arm64|linux-x86_64|nixos-x86_64 <pointman-core-rs> <out folder> [sha or version]
#   scripts/local-bundle.sh check <tarball>: its sha256, then unpacked in a scratch folder: initdb (C collation) and
#   Postgres started on a socket only, then stopped
set -eu
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
if [ "$1" = check ]; then
    (cd "$(dirname "$2")" && shasum -a 256 -c "$(basename "$2").sha256")
    tar -xzf "$2" -C "$tmp"
    grep -q 'usage: pointman-core-rs' "$tmp/pointman-core-rs" && [ -d "$tmp/themes" ]
    [ -f "$tmp/python/pyproject.toml" ] && [ -f "$tmp/python/src/messageboard/server/schema.sql" ]
    [ ! -e "$tmp/python/src/messageboard/cloud" ] || { echo "the hosting code is in the bundle" >&2; exit 1; }
    [ -f "$tmp/licenses/LICENSE" ] && [ -f "$tmp/licenses/NOTICE" ]
    [ -d "$tmp/postgres" ] || { echo "no postgres/ (nixos): core and themes only"; exit 0; }
    pg=$tmp/postgres/bin
    "$pg/initdb" -D "$tmp/data" -U postgres --locale=C -E UTF8 -A trust >/dev/null
    "$pg/pg_ctl" -D "$tmp/data" -o "-c listen_addresses='' -k $tmp" -l "$tmp/log" -w start >/dev/null
    trap '"$pg/pg_ctl" -D "$tmp/data" -m fast stop >/dev/null; rm -rf "$tmp"' EXIT
    "$pg/psql" -h "$tmp" -U postgres -Atc "select version(), datcollate from pg_database where datname = 'postgres'"
    "$pg/pg_dump" -h "$tmp" -U postgres -Fc postgres >/dev/null
    exit 0
fi
platform=$1 core=$2 out=$3
root=$(cd "$(dirname "$0")/.." && pwd)
sha=${4:-$(git -C "$root" rev-parse HEAD)}
pg_version=16.2 copyright_sha=9bf20ee493926a7e17a74bc7f05089fbc014269667b1540bc35a6b194a40c9de
w=https://files.pythonhosted.org/packages
case $platform in
    macos-arm64) pg_url=$w/23/57/94b5f05a23d0fa683c01bfc2d785224057a9eaf0eb00cbfd6da19547012f/pgserver-0.1.4-cp312-cp312-macosx_11_0_arm64.whl
        pg_sha=780fa89f26a960cca0215caf471e70848dd8597bd8ceaeba7faf42170278980c ;;
    linux-x86_64) pg_url=$w/cf/f1/c9d717f66d2e4a27801577e1ae233c25aa88db875c586ac3ebe7d73b6b75/pgserver-0.1.4-cp312-cp312-manylinux_2_17_x86_64.manylinux2014_x86_64.whl
        pg_sha=1a5d07c61d51f2abfef4ef61e2ef5cd014b994f7e09de8d3c140d2cf370e84a8 ;;
    nixos-x86_64) pg_url= ;;
    *) echo "platform: macos-arm64, linux-x86_64 or nixos-x86_64" >&2; exit 2 ;;
esac
b=$tmp/bundle
mkdir -p "$b/licenses" "$out"
cp "$core" "$b/pointman-core-rs"
cp -R "$root/themes" "$b/themes"
mkdir "$b/python"
git -C "$root" archive HEAD pyproject.toml uv.lock src ':(exclude)src/messageboard/cloud' extensions settings \
    docs/dev/commands.json | tar -x -C "$b/python"
git -C "$root" archive HEAD LICENSE NOTICE | tar -x -C "$b/licenses"
ln -s ../themes "$b/python/themes"
if [ -n "$pg_url" ]; then
    mkdir -p "$b/postgres/pgserver"
    curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 "$pg_url" -o "$tmp/pg.whl"
    echo "$pg_sha  $tmp/pg.whl" | shasum -a 256 -c - >/dev/null
    echo "$pg_version" > "$b/postgres/VERSION"
    # (its tag's COPYRIGHT, kept here: raw.githubusercontent.com answered CI's Macs 503 for hours)
    cp "$root/scripts/postgresql-$pg_version-COPYRIGHT" "$b/licenses/postgresql-COPYRIGHT"
    echo "$copyright_sha  $b/licenses/postgresql-COPYRIGHT" | shasum -a 256 -c - >/dev/null
    unzip -q "$tmp/pg.whl" -d "$tmp/w"
    cp "$tmp"/w/pgserver-*.dist-info/LICENSE "$b/licenses/pgserver-LICENSE"
    rm -rf "$tmp/w/pgserver/pginstall/include" "$tmp/w/pgserver/pginstall/lib/pkgconfig" "$tmp"/w/pgserver/pginstall/lib/*.a
    mv "$tmp/w/pgserver/pginstall" "$b/postgres/pgserver/"
    for libs in pgserver/.dylibs pgserver.libs; do [ ! -d "$tmp/w/$libs" ] || mv "$tmp/w/$libs" "$b/postgres/$libs"; done
    ln -s pgserver/pginstall/bin "$b/postgres/bin"
fi
name=pointman-local-$platform-$(echo "$sha" | cut -c1-12).tar.gz
tar -czf "$out/$name" -C "$b" .
(cd "$out" && shasum -a 256 "$name" > "$name.sha256")
echo "$out/$name $(wc -c < "$out/$name" | tr -d ' ') bytes, $(du -sk "$b" | cut -f1) KB unpacked"
