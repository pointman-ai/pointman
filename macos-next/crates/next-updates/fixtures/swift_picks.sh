#!/bin/sh
# What the Mac app's own updater picks from each releases list given: MacUpdates.swift as it is, compiled with a
# stand-in for LoadFailure (the one thing it names from elsewhere), its newest(in:) reading each file. Writes
# swift_picks.txt beside this script, one line a file: its name, then the tag Swift would offer (or none). next-updates'
# tests check that Next, reading the same files for the Mac's channel, picks the same, and never a next- tag.
# Run from anywhere: sh macos-next/crates/next-updates/fixtures/swift_picks.sh
set -eu
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cat > "$work/stubs.swift" <<'SWIFT'
import Foundation
struct LoadFailure {
    let message: String
    init(_ error: Error) { message = (error as? LocalizedError)?.errorDescription ?? "\(error)" }
    static func line(_ failed: String, _ error: Error) -> String { "\(failed): \(LoadFailure(error).message)" }
}
SWIFT
cat > "$work/main.swift" <<'SWIFT'
import Foundation
for path in CommandLine.arguments.dropFirst() {
    let name = URL(filePath: path).lastPathComponent
    do {
        let newest = try MacUpdates.newest(in: Data(contentsOf: URL(filePath: path)))
        print("\(name) \(newest?.tag ?? "none")")
    } catch {
        print("\(name) error")
    }
}
SWIFT
swiftc -O -o "$work/picks" "$repo/macos/MessageBoardMac/Support/MacUpdates.swift" "$work/stubs.swift" "$work/main.swift"
cd "$here"
"$work/picks" releases*.json > swift_picks.txt
cat swift_picks.txt
