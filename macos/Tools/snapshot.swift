// Ask a running debug build of the Mac app to write its windows to PNGs:
//   swift macos/Tools/snapshot.swift
// They land in ~/Library/Containers/ai.aurelio.messageboard.mac/Data/tmp/snapshot-<n>.png
import Foundation
DistributedNotificationCenter.default().postNotificationName(
    Notification.Name("ai.aurelio.messageboard.mac.snapshot"), object: nil, userInfo: nil, deliverImmediately: true)
Thread.sleep(forTimeInterval: 1.5)
let dir = FileManager.default.homeDirectoryForCurrentUser
    .appendingPathComponent("Library/Containers/ai.aurelio.messageboard.mac/Data/tmp")
for f in (try? FileManager.default.contentsOfDirectory(atPath: dir.path)) ?? [] where f.hasPrefix("snapshot-") {
    print(dir.appendingPathComponent(f).path)
}
